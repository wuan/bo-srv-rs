//! JSON-RPC message handling and method dispatch, ported from
//! `txjsonrpc_ng.web.jsonrpc.JSONRPC.render` (with
//! `treat_zero_id_as_pre1 = True` as set by `base.py`) and the
//! `jsonrpclib.dumps` envelope rendering.
//!
//! Dialects (matching the live `tests/live/test_endpoint_legacy_protocol.py`):
//!
//! * explicit `jsonrpc` version field -> versioned dict envelope
//!   (`{"jsonrpc": "2.0", "result": .., "id": ..}`);
//! * no version field and id `0` (or missing/falsy) -> pre-1.0 bare array
//!   `[result]`;
//! * no version field and a truthy id -> JSON-RPC 1.0 dict envelope
//!   (`{"result": .., "error": null, "id": ..}`).
//!
//! Faults render dialect-specific: pre-1.0 `{"faultCode": .., "faultString":
//! .., "fault": "Fault"}`, v1 `{"result": null, "error": {...}, "id": ..}`,
//! v2 `{"jsonrpc": "2.0", "error": {"code": .., "message": .., "data": ""},
//! "id": ..}`.

use serde_json::{json, Value};

use crate::metrics::Metrics;
use crate::service::{Request, Service, ServiceError};

/// txjsonrpc's generic failure code (`JSONRPC.FAILURE`), also used for any
/// exception raised by a handler (the Python `TypeError` for a missing
/// required argument lands here via `_ebRender` + `_map_exception`).
pub const FAILURE: i64 = 8002;

/// JSON-RPC / XML-RPC standard error codes (the `xmlrpc.client` values that
/// txjsonrpc_ng re-exports).
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

/// How a dispatched request ended, for access logging
/// (mirrors the `log.msg` lines of `blitzortung/service/base.py`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The handler returned a normal result.
    Success,
    /// A data request was rejected by `is_forbidden` (`BLOCKED` in Python).
    Blocked(String),
    /// A JSON-RPC fault was returned (invalid request/params, missing
    /// argument, parse error, method not found, ...).
    Fault { code: i64, message: String },
}

impl Outcome {
    /// A short label used in access log lines.
    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Success => "ok",
            Outcome::Blocked(_) => "BLOCKED",
            Outcome::Fault { .. } => "fault",
        }
    }
}

/// The method/id/params/outcome of a dispatched request, extracted so the
/// transport can emit exactly one access log line per request without logging
/// inside the dispatch (no double logging).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestMeta {
    /// The requested method, when the request carried a usable one.
    pub method: Option<String>,
    /// The request id rendered compactly (`null` when absent).
    pub id: String,
    /// A concise, size-bounded summary of the raw `params` value.
    pub params: String,
    /// How the request ended.
    pub outcome: Option<Outcome>,
}

/// Max characters kept for the params summary in access logs (bodies can be
/// large/sensitive; keep it bounded).
pub const MAX_PARAMS_SUMMARY: usize = 160;

/// Render a compact, bounded summary of a `params` value.
fn summarize_params(params: &Value) -> String {
    let text = match params {
        Value::Null => "null".to_string(),
        other => other.to_string(),
    };
    if text.chars().count() <= MAX_PARAMS_SUMMARY {
        text
    } else {
        let truncated: String = text.chars().take(MAX_PARAMS_SUMMARY).collect();
        format!("{truncated}…")
    }
}

/// Render a request id compactly.
fn render_id(id: &Value) -> String {
    match id {
        Value::Null => "null".to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The outcome of [`dispatch`]: the serialized response (if any) plus the
/// metadata for the access log.
#[derive(Debug, Clone)]
pub struct DispatchResult {
    pub response: Option<String>,
    pub meta: RequestMeta,
}

impl DispatchResult {
    /// The serialized response body (the dispatch always produces one for the
    /// requests this service answers).
    pub fn expect_response(self) -> String {
        self.response.expect("dispatch always produces a response")
    }
}

/// The response dialect selected for a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Envelope {
    /// `jsonrpclib.VERSION_PRE1`: bare array of one element.
    Pre1,
    /// `jsonrpclib.VERSION_1`.
    V1,
    /// `jsonrpclib.VERSION_2`.
    V2,
}

/// A successful method result rendered into the response envelope.
fn success_envelope(envelope: Envelope, id: &Value, result: &Value) -> Value {
    match envelope {
        // `_cbRender` wraps non-fault results in a tuple -> JSON array.
        Envelope::Pre1 => json!([result]),
        Envelope::V1 => json!({"result": result, "error": Value::Null, "id": id}),
        Envelope::V2 => json!({"jsonrpc": "2.0", "result": result, "id": id}),
    }
}

/// A fault rendered into the response envelope (the analogue of
/// `jsonrpclib.dumps(Fault, id=id, version=version)`).
fn fault_envelope(envelope: Envelope, id: &Value, code: i64, message: &str) -> Value {
    match envelope {
        Envelope::Pre1 => json!({
            "fault": "Fault",
            "faultCode": code,
            "faultString": message,
        }),
        Envelope::V1 => json!({
            "result": Value::Null,
            "error": {"fault": "Fault", "faultCode": code, "faultString": message},
            "id": id,
        }),
        Envelope::V2 => json!({
            "jsonrpc": "2.0",
            "error": {"message": message, "code": code, "data": ""},
            "id": id,
        }),
    }
}

/// Select the response dialect for `req`, mirroring `JSONRPC._select_version`
/// with `treat_zero_id_as_pre1 = True`.  An unparseable `jsonrpc` field makes
/// the Python code raise inside `_select_version` (`int(float(version))`),
/// which surfaces as a pre-1.0 `INVALID_JSONRPC` fault; `Err` signals that.
fn select_version(req: &Value) -> Result<Envelope, ()> {
    // An explicit version field always wins; `int(float(field))` selects the
    // dialect (2.0 -> v2, anything else -> the v1 dict shape).
    if let Some(field) = req.get("jsonrpc").and_then(Value::as_str) {
        let v: f64 = field.parse().map_err(|_| ())?;
        if !v.is_finite() {
            // float("inf"/"nan") parses but `int()` raises.
            return Err(());
        }
        return Ok(if v.trunc() as i64 == 2 {
            Envelope::V2
        } else {
            Envelope::V1
        });
    }
    match req.get("id") {
        // `if id is None` -> pre-1.0; `treat_zero_id_as_pre1 and not id` ->
        // pre-1.0 for 0/""/false.
        None | Some(Value::Null) => Ok(Envelope::Pre1),
        Some(Value::Number(n)) if n.as_i64() == Some(0) => Ok(Envelope::Pre1),
        Some(Value::String(s)) if s.is_empty() => Ok(Envelope::Pre1),
        Some(Value::Bool(false)) => Ok(Envelope::Pre1),
        _ => Ok(Envelope::V1),
    }
}

/// Method parameter spec: (name, required).
fn method_spec(method: &str) -> Option<&'static [(&'static str, bool)]> {
    match method {
        "check" => Some(&[]),
        "get_strikes" => Some(&[("minute_length", true), ("id_or_offset", false)]),
        "get_strikes_grid" | "get_strikes_raster" | "get_strokes_raster" => Some(&[
            ("minute_length", true),
            ("grid_base_length", false),
            ("minute_offset", false),
            ("region", false),
            ("count_threshold", false),
        ]),
        "get_global_strikes_grid" => Some(&[
            ("minute_length", true),
            ("grid_base_length", false),
            ("minute_offset", false),
            ("count_threshold", false),
        ]),
        "get_local_strikes_grid" => Some(&[
            ("x", true),
            ("y", true),
            ("grid_base_length", false),
            ("minute_length", false),
            ("minute_offset", false),
            ("count_threshold", false),
            ("data_area", false),
        ]),
        "get_global_clusters" => Some(&[
            ("minute_length", true),
            ("minute_offset", false),
            ("interval_count", false),
        ]),
        "get_local_clusters" => Some(&[
            ("x", true),
            ("y", true),
            ("minute_length", false),
            ("minute_offset", false),
            ("data_area", false),
            ("interval_count", false),
        ]),
        _ => None,
    }
}

/// Default parameter values (the Python method defaults).
fn method_defaults(method: &str) -> Vec<Value> {
    match method {
        "check" => vec![],
        "get_strikes" => vec![Value::Null, json!(0)],
        "get_strikes_grid" | "get_strikes_raster" | "get_strokes_raster" => {
            vec![Value::Null, json!(10_000), json!(0), json!(1), json!(0)]
        }
        // 25000 is the endpoint's minimum grid base length, so a request that
        // omits it is served rather than blocked.
        "get_global_strikes_grid" => vec![Value::Null, json!(25_000), json!(0), json!(0)],
        "get_local_strikes_grid" => {
            vec![
                Value::Null,
                Value::Null,
                json!(10_000),
                json!(60),
                json!(0),
                json!(0),
                json!(5),
            ]
        }
        "get_global_clusters" => vec![Value::Null, json!(0), json!(1)],
        "get_local_clusters" => vec![
            Value::Null,
            Value::Null,
            json!(60),
            json!(0),
            json!(5),
            json!(1),
        ],
        _ => vec![],
    }
}

/// Resolve the arguments for a request: positional array or named object.
#[derive(Debug, PartialEq, Eq)]
enum ArgError {
    /// `params` is neither an array nor an object ->
    /// `INVALID_METHOD_PARAMS` (-32602).
    InvalidParamsType,
    /// A required argument is missing entirely — the Python handler raises a
    /// `TypeError` here, which txjsonrpc maps to `FAILURE` (8002).  A
    /// parameter that is *present* (even as `null`) is passed through, where
    /// the service's `__to_int` coercion decides whether the request is
    /// blocked.
    MissingRequired(&'static str),
}

fn resolve_args(method: &str, params: &Value) -> Result<Vec<Value>, ArgError> {
    let spec = method_spec(method).expect("checked by caller");
    let defaults = method_defaults(method);
    let mut args = vec![Value::Null; defaults.len()];
    let mut present = vec![false; defaults.len()];

    match params {
        Value::Null => {}
        Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                if index < args.len() {
                    args[index] = value.clone();
                    present[index] = true;
                }
            }
        }
        Value::Object(map) => {
            for (index, (name, _)) in spec.iter().enumerate() {
                if let Some(value) = map.get(*name) {
                    args[index] = value.clone();
                    present[index] = true;
                }
            }
        }
        _ => return Err(ArgError::InvalidParamsType),
    }

    for index in 0..args.len() {
        let (name, required) = spec[index];
        match (present[index], required) {
            // A required argument is passed through even as `null`; the
            // service's integer coercion blocks it.
            (true, true) => {}
            (true, false) if !args[index].is_null() => {}
            (false, true) => return Err(ArgError::MissingRequired(name)),
            // An omitted optional argument, or an explicit `null`, gets the
            // default.
            _ => args[index] = defaults[index].clone(),
        }
    }

    Ok(args)
}

/// Invoke a JSON-RPC method on the service.  Returns the raw result value, or
/// a [`ServiceError`] that the caller renders as a JSON-RPC fault.
async fn invoke<M: Metrics>(
    service: &Service<M>,
    request: &mut Request,
    method: &str,
    args: &[Value],
) -> Result<Value, ServiceError> {
    match method {
        "check" => Ok(service.check()),
        "get_strikes" => Ok(service
            .get_strikes(request, &args[0], args.get(1).unwrap_or(&json!(0)))
            .unwrap_or(Value::Null)),
        "get_strikes_grid" => {
            service
                .jsonrpc_get_strikes_grid(request, &args[0], &args[1], &args[2], &args[3], &args[4])
                .await
        }
        "get_strikes_raster" | "get_strokes_raster" => {
            service
                .jsonrpc_get_strikes_raster(request, &args[0], &args[1], &args[2], &args[3])
                .await
        }
        "get_global_strikes_grid" => {
            service
                .jsonrpc_get_global_strikes_grid(request, &args[0], &args[1], &args[2], &args[3])
                .await
        }
        "get_local_strikes_grid" => {
            service
                .jsonrpc_get_local_strikes_grid(
                    request, &args[0], &args[1], &args[2], &args[3], &args[4], &args[5], &args[6],
                )
                .await
        }
        "get_global_clusters" => {
            service
                .jsonrpc_get_global_clusters(request, &args[0], &args[1], &args[2])
                .await
        }
        "get_local_clusters" => {
            service
                .jsonrpc_get_local_clusters(
                    request, &args[0], &args[1], &args[2], &args[3], &args[4], &args[5],
                )
                .await
        }
        _ => unreachable!("method checked by caller"),
    }
}

/// Process a single parsed JSON-RPC request object, returning the response and
/// the access-log metadata.
async fn process_request<M: Metrics>(
    service: &Service<M>,
    request: &mut Request,
    req: &Value,
) -> DispatchResult {
    let mut meta = RequestMeta::default();

    // A non-object request (e.g. a batch array) is rejected like txjsonrpc's
    // `raise Fault(INVALID_JSONRPC, "Invalid Request: expected a JSON object")`.
    if !req.is_object() {
        let response = request_fault(
            Envelope::Pre1,
            &Value::Null,
            INVALID_REQUEST,
            "Invalid Request: expected a JSON object",
        );
        meta.outcome = Some(Outcome::Fault {
            code: INVALID_REQUEST,
            message: "Invalid Request: expected a JSON object".to_string(),
        });
        return dispatch_result(response, meta);
    }

    let envelope = match select_version(req) {
        Ok(envelope) => envelope,
        Err(()) => {
            // `int(float("abc"))` raises a ValueError inside
            // `_select_version`: pre-1.0 INVALID_JSONRPC fault.
            let response = request_fault(
                Envelope::Pre1,
                &Value::Null,
                INVALID_REQUEST,
                "invalid jsonrpc version field",
            );
            meta.outcome = Some(Outcome::Fault {
                code: INVALID_REQUEST,
                message: "invalid jsonrpc version field".to_string(),
            });
            return dispatch_result(response, meta);
        }
    };
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    meta.id = render_id(&id);
    meta.params = summarize_params(&req.get("params").cloned().unwrap_or(Value::Null));

    let Some(method) = req.get("method").and_then(Value::as_str) else {
        let response = request_fault(
            envelope,
            &id,
            INVALID_REQUEST,
            "Invalid Request: missing method",
        );
        meta.outcome = Some(Outcome::Fault {
            code: INVALID_REQUEST,
            message: "Invalid Request: missing method".to_string(),
        });
        return dispatch_result(response, meta);
    };
    meta.method = Some(method.to_string());

    if method_spec(method).is_none() {
        // txjsonrpc: NoSuchFunction -> Fault(METHOD_NOT_FOUND).
        let message = format!("function {method} not found");
        let response = request_fault(envelope, &id, METHOD_NOT_FOUND, &message);
        meta.outcome = Some(Outcome::Fault {
            code: METHOD_NOT_FOUND,
            message,
        });
        return dispatch_result(response, meta);
    }

    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let args = match resolve_args(method, &params) {
        Ok(args) => args,
        Err(ArgError::InvalidParamsType) => {
            // txjsonrpc raises this Fault *before* reading `id` and selecting
            // the version, so it renders as a bare pre-1.0 fault dict.
            let response = request_fault(
                Envelope::Pre1,
                &Value::Null,
                INVALID_PARAMS,
                "Invalid params: expected an array or object",
            );
            meta.outcome = Some(Outcome::Fault {
                code: INVALID_PARAMS,
                message: "Invalid params: expected an array or object".to_string(),
            });
            return dispatch_result(response, meta);
        }
        Err(ArgError::MissingRequired(name)) => {
            // The Python handler would raise
            // `TypeError: jsonrpc_get_strikes_grid() missing 1 required
            // positional argument: 'minute_length'`, which txjsonrpc maps to
            // a FAILURE fault (message = repr of the exception).
            let message = format!("missing 1 required positional argument: '{name}'");
            let response = request_fault(envelope, &id, FAILURE, &message);
            meta.outcome = Some(Outcome::Fault {
                code: FAILURE,
                message,
            });
            return dispatch_result(response, meta);
        }
    };

    let result = match invoke(service, request, method, &args).await {
        Ok(result) => {
            // The service records a blocked reason on the request when
            // `is_forbidden` rejected a data request (the Python `BLOCKED`
            // lines).
            meta.outcome = Some(match request.blocked_reason.clone() {
                Some(reason) => Outcome::Blocked(reason),
                None => Outcome::Success,
            });
            result
        }
        Err(error) => {
            // A service/database failure is answered with a fault envelope so
            // the client sees an error instead of a hang, a crash or a silent
            // null result.  `ServiceError` is the analogue of the Python
            // handler raising an exception, which txjsonrpc renders as a
            // FAILURE fault (8002).
            let message = error.to_string();
            let response = request_fault(envelope, &id, FAILURE, &message);
            meta.outcome = Some(Outcome::Fault {
                code: FAILURE,
                message,
            });
            return dispatch_result(response, meta);
        }
    };
    let response = success_envelope(envelope, &id, &result);
    dispatch_result(response, meta)
}

/// Wrap a response value together with its access-log metadata.
fn dispatch_result(response: Value, meta: RequestMeta) -> DispatchResult {
    DispatchResult {
        response: Some(serde_json::to_string(&response).expect("serializable")),
        meta,
    }
}

/// Request-level fault (parse error, unknown method, missing parameter).
fn request_fault(envelope: Envelope, id: &Value, code: i64, message: &str) -> Value {
    fault_envelope(envelope, id, code, message)
}

/// Process a JSON-RPC request body and return the serialized response body
/// plus access-log metadata.
pub async fn process<M: Metrics>(
    service: &Service<M>,
    request: &mut Request,
    body: &str,
) -> DispatchResult {
    let parsed: Result<Value, serde_json::Error> = serde_json::from_str(body);
    let request_value = match parsed {
        Ok(v) => v,
        Err(_) => {
            // A JSON parse error surfaces as a `ValueError` in txjsonrpc and
            // is answered with a Fault(INVALID_JSONRPC) in the default
            // pre-1.0 dialect (id/version defaults apply because parsing
            // failed up front).
            let response =
                request_fault(Envelope::Pre1, &Value::Null, INVALID_REQUEST, "parse error");
            return dispatch_result(
                response,
                RequestMeta {
                    outcome: Some(Outcome::Fault {
                        code: INVALID_REQUEST,
                        message: "parse error".to_string(),
                    }),
                    ..Default::default()
                },
            );
        }
    };
    process_request(service, request, &request_value).await
}

/// Dispatch helper used by the transport.
pub async fn dispatch<M: Metrics>(
    service: &Service<M>,
    request: &mut Request,
    body: &str,
) -> DispatchResult {
    process(service, request, body).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::{Row, Value as ExecValue};
    use crate::mock::MockExecutor;
    use spec_link::verifies;

    fn service() -> Service<crate::metrics::NoopMetrics> {
        Service::new(std::sync::Arc::new(MockExecutor::new()))
    }

    fn parse(body: &str) -> Value {
        serde_json::from_str(body).expect("valid JSON response")
    }

    /// Blocking test wrapper around the async [`super::dispatch`]: the tests
    /// below are synchronous assertions over the dispatch result.
    fn dispatch<M: Metrics>(
        service: &Service<M>,
        request: &mut Request,
        body: &str,
    ) -> DispatchResult {
        block_on(super::dispatch(service, request, body))
    }

    /// Blocking test wrapper around the async [`super::process`].
    fn process<M: Metrics>(
        service: &Service<M>,
        request: &mut Request,
        body: &str,
    ) -> DispatchResult {
        block_on(super::process(service, request, body))
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// A request that passes the data-endpoint validation (valid Android UA
    /// and `text/json` content type).
    fn allowed_request() -> Request {
        Request {
            user_agent: Some("bo-android-190".to_string()),
            content_type: Some("text/json".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn meta_success_records_method_id_and_params() {
        let service = service();
        let result = dispatch(
            &service,
            &mut Request::default(),
            r#"{"method":"check","params":[],"id":7}"#,
        );
        assert_eq!(result.meta.method.as_deref(), Some("check"));
        assert_eq!(result.meta.id, "7");
        assert_eq!(result.meta.params, "[]");
        assert_eq!(result.meta.outcome, Some(Outcome::Success));
        assert!(result.response.is_some());
    }

    #[test]
    fn meta_method_not_found_is_a_fault() {
        let service = service();
        let result = dispatch(
            &service,
            &mut Request::default(),
            r#"{"method":"nope","params":[],"id":1}"#,
        );
        assert_eq!(result.meta.method.as_deref(), Some("nope"));
        assert_eq!(
            result.meta.outcome,
            Some(Outcome::Fault {
                code: METHOD_NOT_FOUND,
                message: "function nope not found".to_string(),
            })
        );
    }

    #[test]
    fn meta_parse_error_is_a_fault_without_method() {
        let service = service();
        let result = dispatch(&service, &mut Request::default(), "{not json");
        assert_eq!(result.meta.method, None);
        assert_eq!(
            result.meta.outcome,
            Some(Outcome::Fault {
                code: INVALID_REQUEST,
                message: "parse error".to_string(),
            })
        );
    }

    #[test]
    fn meta_missing_argument_is_a_fault() {
        let service = service();
        // `get_strikes_grid` requires minute_length (else TypeError -> FAILURE).
        let result = dispatch(
            &service,
            &mut allowed_request(),
            r#"{"method":"get_strikes_grid","params":[],"id":1}"#,
        );
        assert_eq!(result.meta.method.as_deref(), Some("get_strikes_grid"));
        assert_eq!(
            result.meta.outcome,
            Some(Outcome::Fault {
                code: FAILURE,
                message: "missing 1 required positional argument: 'minute_length'".to_string(),
            })
        );
    }

    #[test]
    fn meta_blocked_request_records_reason() {
        let service = service();
        // A missing/invalid user agent is forbidden (user_agent_version == 0).
        let result = dispatch(
            &service,
            &mut Request {
                content_type: Some("text/json".to_string()),
                ..Default::default()
            },
            r#"{"method":"get_strikes_grid","params":[60,10000,0,1,0],"id":1}"#,
        );
        match result.meta.outcome {
            Some(Outcome::Blocked(reason)) => {
                assert!(reason.contains("invalid user agent"), "reason: {reason}");
            }
            other => panic!("expected Blocked, got {other:?}"),
        }
        // The blocked path still returns the empty grid object.
        assert!(result.response.is_some());
    }

    #[test]
    fn meta_params_summary_is_bounded() {
        let service = service();
        let big = "x".repeat(1000);
        let body = format!(r#"{{"method":"check","params":["{big}"],"id":1}}"#);
        let result = dispatch(&service, &mut Request::default(), &body);
        assert!(result.meta.params.chars().count() <= MAX_PARAMS_SUMMARY + 1);
    }

    #[test]
    fn legacy_zero_id_gets_bare_array() {
        let service = service();
        let response = process(
            &service,
            &mut Request::default(),
            r#"{"method":"check","params":[],"id":0}"#,
        )
        .expect_response();
        let v = parse(&response);
        assert!(v.is_array(), "expected bare array, got {v}");
        assert_eq!(v[0]["count"], 1);
    }

    #[test]
    fn non_zero_id_gets_v1_object() {
        let service = service();
        let response = process(
            &service,
            &mut Request::default(),
            r#"{"method":"check","params":[],"id":1}"#,
        )
        .expect_response();
        let v = parse(&response);
        assert!(v.is_object());
        assert_eq!(v["id"], 1);
        assert_eq!(v["result"]["count"], 1);
        assert_eq!(v["error"], Value::Null);
    }

    #[test]
    fn explicit_jsonrpc_2_zero_id_gets_v2_object() {
        let service = service();
        let response = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"2.0","method":"check","params":[],"id":0}"#,
        )
        .expect_response();
        let v = parse(&response);
        assert!(v.is_object());
        assert_eq!(v["jsonrpc"], "2.0");
        assert_eq!(v["id"], 0);
        assert_eq!(v["result"]["count"], 1);
    }

    #[test]
    fn missing_id_defaults_to_pre1() {
        let service = service();
        let response = process(
            &service,
            &mut Request::default(),
            r#"{"method":"check","params":[]}"#,
        )
        .expect_response();
        let v = parse(&response);
        assert!(v.is_array());
        assert_eq!(v[0]["count"], 1);
    }

    #[test]
    fn parse_error_returns_legacy_fault() {
        let service = service();
        let body = process(&service, &mut Request::default(), "{not json").expect_response();
        let v = parse(&body);
        // txjsonrpc maps parse errors to Fault(INVALID_JSONRPC).
        assert_eq!(v["faultCode"], INVALID_REQUEST);
    }

    #[test]
    fn non_object_request_is_invalid() {
        let service = service();
        let body = process(&service, &mut Request::default(), "[1, 2]").expect_response();
        let v = parse(&body);
        assert_eq!(v["faultCode"], INVALID_REQUEST);
    }

    #[test]
    fn method_not_found() {
        let service = service();
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"2.0","id":1,"method":"nope"}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert_eq!(v["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(v["id"], 1);
    }

    #[verifies("rpc-parameters/a-missing-positional-required-parameter-is-named")]
    #[test]
    fn missing_required_param_is_a_fault() {
        let service = service();
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"2.0","id":2,"method":"get_strikes_grid"}"#,
        )
        .expect_response();
        let v = parse(&body);
        // Python TypeError -> txjsonrpc FAILURE fault (8002).
        assert_eq!(v["error"]["code"], FAILURE);
        assert_eq!(
            v["error"]["message"],
            "missing 1 required positional argument: 'minute_length'"
        );
    }

    #[verifies("rpc-parameters/params-of-the-wrong-type-are-invalid")]
    #[test]
    fn params_of_wrong_type_is_invalid_params() {
        let service = service();
        // The Fault is raised before id/version selection in txjsonrpc, so
        // the response is a bare pre-1.0 fault dict even for a v2 request.
        for params in ["42", r#""x""#, "true"] {
            let request =
                format!(r#"{{"jsonrpc":"2.0","id":2,"method":"check","params":{params}}}"#);
            let body = process(&service, &mut Request::default(), &request).expect_response();
            let v = parse(&body);
            assert_eq!(v["faultCode"], INVALID_PARAMS, "params {params}");
            assert!(v.get("id").is_none(), "params {params}");
        }
    }

    #[test]
    fn invalid_version_field_is_a_legacy_fault() {
        let service = service();
        // ValueError inside _select_version -> pre-1.0 INVALID_JSONRPC fault.
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"abc","id":5,"method":"check","params":[]}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert_eq!(v["faultCode"], INVALID_REQUEST);
        assert!(v.get("id").is_none());
    }

    #[test]
    fn explicit_null_required_param_is_not_a_fault() {
        let service = service();
        // minute_length is present (null) so no TypeError: the service's
        // __to_int coercion blocks it instead with {}.
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"2.0","id":2,"method":"get_strikes_grid","params":[null,10000,0,1,0]}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert_eq!(v["result"], json!({}));
    }

    #[test]
    fn named_params_are_supported() {
        let service = service();
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"2.0","id":3,"method":"check","params":{}}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert_eq!(v["result"]["count"], 1);
    }

    #[test]
    fn get_strikes_returns_null_result() {
        let service = service();
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"2.0","id":4,"method":"get_strikes","params":[60,0]}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert_eq!(v["result"], Value::Null);
    }

    #[test]
    fn blocked_data_request_pre1_returns_bare_empty_dict() {
        let service = service();
        // No headers -> user agent invalid -> blocked -> {} inside the
        // pre-1.0 array.
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"method":"get_strikes_grid","params":[60,10000,0,1,0],"id":0}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert!(v.is_array());
        assert_eq!(v[0], json!({}));
    }

    #[test]
    fn outcome_labels() {
        assert_eq!(Outcome::Success.label(), "ok");
        assert_eq!(
            Outcome::Blocked("blocked ip".to_string()).label(),
            "BLOCKED"
        );
        assert_eq!(
            Outcome::Fault {
                code: FAILURE,
                message: "boom".to_string(),
            }
            .label(),
            "fault"
        );
    }

    /// A service whose database query fails, to exercise the fault path of
    /// every grid dispatch arm without needing result rows.
    fn service_with_db_error() -> Service<crate::metrics::NoopMetrics> {
        let mut mock = MockExecutor::new();
        mock.add_error("FROM strikes", "database unavailable");
        Service::new(std::sync::Arc::new(mock))
    }

    /// A service that returns one grid row so the success path can be checked.
    fn service_with_grid_row() -> Service<crate::metrics::NoopMetrics> {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "FROM strikes",
            vec![Row::new(vec![
                ExecValue::Int(0),
                ExecValue::Int(1),
                ExecValue::Int(2),
                ExecValue::Timestamp(chrono::Utc::now()),
            ])],
        );
        Service::new(std::sync::Arc::new(mock))
    }

    #[test]
    fn missing_method_is_invalid_request_v2() {
        let service = service();
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"2.0","id":1}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert_eq!(v["error"]["code"], INVALID_REQUEST);
        assert_eq!(v["error"]["message"], "Invalid Request: missing method");
        assert_eq!(v["id"], 1);
    }

    #[test]
    fn missing_method_legacy_is_v1_fault() {
        let service = service();
        // A truthy id selects the 1.0 dialect even without a version field.
        let body = process(&service, &mut Request::default(), r#"{"id":1}"#).expect_response();
        let v = parse(&body);
        assert_eq!(v["error"]["faultCode"], INVALID_REQUEST);
        assert_eq!(v["result"], Value::Null);
        assert_eq!(v["id"], 1);
    }

    #[test]
    fn non_finite_version_field_is_a_legacy_fault() {
        for version in ["inf", "nan", "-inf"] {
            let service = service();
            let body = format!(r#"{{"jsonrpc":"{version}","id":5,"method":"check","params":[]}}"#);
            let v = parse(&process(&service, &mut Request::default(), &body).expect_response());
            // float("inf") parses but `int()` raises -> pre-1.0 INVALID_JSONRPC.
            assert_eq!(v["faultCode"], INVALID_REQUEST, "version {version}");
            assert!(v.get("id").is_none(), "version {version}");
        }
    }

    #[test]
    fn explicit_version_one_gets_v1_object() {
        let service = service();
        let body = process(
            &service,
            &mut Request::default(),
            r#"{"jsonrpc":"1.0","id":5,"method":"check","params":[]}"#,
        )
        .expect_response();
        let v = parse(&body);
        assert_eq!(v["result"]["count"], 1);
        assert_eq!(v["error"], Value::Null);
        assert_eq!(v["id"], 5);
        assert!(v.get("jsonrpc").is_none());
    }

    #[test]
    fn empty_string_id_is_pre1() {
        let service = service();
        let v = parse(
            &process(
                &service,
                &mut Request::default(),
                r#"{"method":"check","params":[],"id":""}"#,
            )
            .expect_response(),
        );
        assert!(v.is_array(), "expected bare array, got {v}");
    }

    #[test]
    fn false_id_is_pre1() {
        let service = service();
        let v = parse(
            &process(
                &service,
                &mut Request::default(),
                r#"{"method":"check","params":[],"id":false}"#,
            )
            .expect_response(),
        );
        assert!(v.is_array(), "expected bare array, got {v}");
    }

    #[test]
    fn string_id_is_v1_and_rendered_in_meta() {
        let service = service();
        let result = process(
            &service,
            &mut Request::default(),
            r#"{"method":"check","params":[],"id":"abc"}"#,
        );
        assert_eq!(result.meta.id, "abc");
        let v = parse(&result.expect_response());
        assert_eq!(v["id"], "abc");
        assert_eq!(v["result"]["count"], 1);
    }

    #[test]
    fn named_params_are_resolved_for_specified_method() {
        let service = service();
        // Object params for a method with a real parameter spec; the missing
        // optional fields fall back to defaults and the request is blocked
        // (no headers) before touching the database.
        let v = parse(
            &process(
                &service,
                &mut Request::default(),
                r#"{"method":"get_strikes_grid","params":{"minute_length":60},"id":1}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["result"], json!({}));
    }

    #[verifies("rpc-parameters/a-missing-named-required-parameter-is-named")]
    #[test]
    fn named_params_missing_required_is_a_fault() {
        let service = service();
        let v = parse(
            &process(
                &service,
                &mut Request::default(),
                r#"{"method":"get_strikes_grid","params":{"region":1},"id":1}"#,
            )
            .expect_response(),
        );
        // Legacy (V1) fault: the code lives in `faultCode`.
        assert_eq!(v["error"]["faultCode"], FAILURE);
        assert_eq!(
            v["error"]["faultString"],
            "missing 1 required positional argument: 'minute_length'"
        );
    }

    #[test]
    fn meta_missing_params_summary_is_null() {
        let service = service();
        let result = dispatch(
            &service,
            &mut Request::default(),
            r#"{"method":"check","id":1}"#,
        );
        assert_eq!(result.meta.id, "1");
        assert_eq!(result.meta.params, "null");
    }

    #[test]
    fn get_strikes_defaults_offset_argument() {
        let service = service();
        // Only the required `minute_length` is given; `id_or_offset` defaults.
        let v = parse(
            &process(
                &service,
                &mut Request::default(),
                r#"{"jsonrpc":"2.0","id":4,"method":"get_strikes","params":[60]}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["result"], Value::Null);
    }

    #[test]
    fn grid_success_returns_result_object() {
        let service = service_with_grid_row();
        let result = process(
            &service,
            &mut allowed_request(),
            r#"{"jsonrpc":"2.0","id":9,"method":"get_strikes_grid","params":[10,10000,0,1,0]}"#,
        );
        assert_eq!(result.meta.outcome, Some(Outcome::Success));
        let v = parse(&result.expect_response());
        assert!(v["result"].is_object(), "expected grid object, got {v}");
        assert!(v.get("error").is_none());
    }

    #[test]
    fn grid_database_failure_is_a_fault() {
        let service = service_with_db_error();
        let v = parse(
            &process(
                &service,
                &mut allowed_request(),
                r#"{"jsonrpc":"2.0","id":9,"method":"get_strikes_grid","params":[10,10000,0,1,0]}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["error"]["code"], FAILURE);
    }

    #[test]
    fn raster_and_strokes_raster_dispatch_and_fault() {
        for method in ["get_strikes_raster", "get_strokes_raster"] {
            let service = service_with_db_error();
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":9,"method":"{method}","params":[10,10000,0,1]}}"#
            );
            let result = process(&service, &mut allowed_request(), &body);
            assert_eq!(result.meta.method.as_deref(), Some(method));
            let v = parse(&result.expect_response());
            assert_eq!(v["error"]["code"], FAILURE, "method {method}");
        }
    }

    #[test]
    fn global_grid_dispatch_and_fault() {
        let service = service_with_db_error();
        let v = parse(
            &process(
                &service,
                &mut allowed_request(),
                r#"{"jsonrpc":"2.0","id":9,"method":"get_global_strikes_grid","params":[10,25000,0,0]}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["error"]["code"], FAILURE);
    }

    #[test]
    fn local_grid_dispatch_and_fault() {
        let service = service_with_db_error();
        let v = parse(
            &process(
                &service,
                &mut allowed_request(),
                r#"{"jsonrpc":"2.0","id":9,"method":"get_local_strikes_grid","params":[1,1,10000,10,0,0,5]}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["error"]["code"], FAILURE);
    }

    // -- cluster methods ----------------------------------------------------

    /// Named parameters reach the handler: `dt` is `minute_length` in
    /// seconds, so 10 minutes must come back as 600.  (Above 10 minutes the
    /// service also runs the histogram query, which this mock does not
    /// answer.)
    #[verifies("rpc-parameters/named-parameters-are-mapped-by-name")]
    #[test]
    fn named_params_reach_the_handler() {
        let service = service_with_grid_row();
        let result = process(
            &service,
            &mut allowed_request(),
            r#"{"jsonrpc":"2.0","id":9,"method":"get_strikes_grid","params":{"minute_length":10,"region":1}}"#,
        );
        assert_eq!(result.meta.outcome, Some(Outcome::Success));
        let v = parse(&result.expect_response());
        assert_eq!(v["result"]["dt"], json!(600), "got {v}");
    }

    /// An optional parameter present as `null` gets its default, by position
    /// and by name.
    #[verifies("rpc-parameters/null-optional-parameters-get-their-defaults")]
    #[test]
    fn null_optional_params_get_their_defaults() {
        assert_eq!(
            resolve_args("get_strikes_grid", &json!([10, null, null, null, null])),
            Ok(vec![json!(10), json!(10_000), json!(0), json!(1), json!(0)])
        );
        assert_eq!(
            resolve_args(
                "get_strikes_grid",
                &json!({"minute_length": 10, "region": null})
            ),
            Ok(vec![json!(10), json!(10_000), json!(0), json!(1), json!(0)])
        );
        let service = service_with_grid_row();
        for params in [
            "[10, null, null, null, null]",
            r#"{"minute_length": 10, "region": null}"#,
        ] {
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":9,"method":"get_strikes_grid","params":{params}}}"#
            );
            let result = process(&service, &mut allowed_request(), &body);
            assert_eq!(result.meta.outcome, Some(Outcome::Success), "{params}");
            let v = parse(&result.expect_response());
            assert_eq!(v["result"]["dt"], json!(600), "{params}: got {v}");
        }
    }

    /// A required parameter present as `null` is passed on and blocked by
    /// the integer coercion; it is not the missing-parameter fault.
    #[verifies("rpc-parameters/a-null-required-parameter-is-blocked")]
    #[test]
    fn null_required_param_is_blocked() {
        assert_eq!(
            resolve_args("get_strikes_grid", &json!([null])),
            Ok(vec![
                Value::Null,
                json!(10_000),
                json!(0),
                json!(1),
                json!(0)
            ])
        );
        let service = service_with_grid_row();
        let result = process(
            &service,
            &mut allowed_request(),
            r#"{"jsonrpc":"2.0","id":9,"method":"get_strikes_grid","params":[null]}"#,
        );
        assert_eq!(
            result.meta.outcome,
            Some(Outcome::Blocked(
                "minute_length is not an integer: null".to_string()
            ))
        );
        let v = parse(&result.expect_response());
        assert_eq!(v["result"], json!({}), "got {v}");
    }

    /// Omitting `grid_base_length` on the global grid serves it for 25000,
    /// the endpoint's minimum, exactly as an explicit 25000 does.
    #[verifies("rpc-parameters/omitting-the-global-grid-base-length-serves-the-global-grid")]
    #[test]
    fn global_grid_without_grid_base_length_is_served() {
        let service = service_with_grid_row();
        let request = |params: &str| {
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":9,"method":"get_global_strikes_grid","params":{params}}}"#
            );
            let result = process(&service, &mut allowed_request(), &body);
            assert_eq!(result.meta.outcome, Some(Outcome::Success), "{params}");
            parse(&result.expect_response())["result"].clone()
        };
        let omitted = request("[10]");
        assert!(omitted["xd"].is_number(), "got {omitted}");
        let mut explicit = request("[10, 25000]");
        let mut omitted = omitted;
        // `t` is the server time of the response.
        omitted["t"] = Value::Null;
        explicit["t"] = Value::Null;
        assert_eq!(omitted, explicit);
    }

    /// Positional values beyond the method's parameter list are ignored.
    #[verifies("rpc-parameters/extra-positional-values-are-ignored")]
    #[test]
    fn extra_positional_values_are_ignored() {
        let service = service_with_grid_row();
        let result = process(
            &service,
            &mut allowed_request(),
            r#"{"jsonrpc":"2.0","id":9,"method":"get_strikes_grid","params":[10,10000,0,1,0,99,"extra"]}"#,
        );
        assert_eq!(result.meta.outcome, Some(Outcome::Success));
        let v = parse(&result.expect_response());
        assert_eq!(v["result"]["dt"], json!(600), "got {v}");
    }

    /// The positional order and defaults of the strike and grid methods are
    /// part of the wire format (clients send positional arrays).
    #[verifies(
        "rpc-parameters/strike-and-grid-methods-keep-their-parameter-order-and-defaults",
        "rpc-parameters/global-and-local-grid-methods-keep-their-parameter-order-and-defaults"
    )]
    #[test]
    fn grid_method_specs_and_defaults() {
        assert_eq!(
            method_spec("get_strikes"),
            Some(&[("minute_length", true), ("id_or_offset", false)][..])
        );
        assert_eq!(method_defaults("get_strikes"), vec![Value::Null, json!(0)]);
        for method in [
            "get_strikes_grid",
            "get_strikes_raster",
            "get_strokes_raster",
        ] {
            assert_eq!(
                method_spec(method),
                Some(
                    &[
                        ("minute_length", true),
                        ("grid_base_length", false),
                        ("minute_offset", false),
                        ("region", false),
                        ("count_threshold", false),
                    ][..]
                ),
                "{method}"
            );
            assert_eq!(
                method_defaults(method),
                vec![Value::Null, json!(10_000), json!(0), json!(1), json!(0)],
                "{method}"
            );
        }
        assert_eq!(
            method_spec("get_global_strikes_grid"),
            Some(
                &[
                    ("minute_length", true),
                    ("grid_base_length", false),
                    ("minute_offset", false),
                    ("count_threshold", false),
                ][..]
            )
        );
        assert_eq!(
            method_defaults("get_global_strikes_grid"),
            vec![Value::Null, json!(25_000), json!(0), json!(0)]
        );
        assert_eq!(
            method_spec("get_local_strikes_grid"),
            Some(
                &[
                    ("x", true),
                    ("y", true),
                    ("grid_base_length", false),
                    ("minute_length", false),
                    ("minute_offset", false),
                    ("count_threshold", false),
                    ("data_area", false),
                ][..]
            )
        );
        assert_eq!(
            method_defaults("get_local_strikes_grid"),
            vec![
                Value::Null,
                Value::Null,
                json!(10_000),
                json!(60),
                json!(0),
                json!(0),
                json!(5),
            ]
        );
    }

    #[verifies("rpc-parameters/cluster-methods-keep-their-parameter-order-and-defaults")]
    #[test]
    fn cluster_method_specs_and_defaults() {
        assert_eq!(
            method_spec("get_global_clusters"),
            Some(
                &[
                    ("minute_length", true),
                    ("minute_offset", false),
                    ("interval_count", false),
                ][..]
            )
        );
        assert_eq!(
            method_spec("get_local_clusters"),
            Some(
                &[
                    ("x", true),
                    ("y", true),
                    ("minute_length", false),
                    ("minute_offset", false),
                    ("data_area", false),
                    ("interval_count", false),
                ][..]
            )
        );
        // Defaults: global (null, 0, 1); local (null, null, 60, 0, 5, 1).
        assert_eq!(
            method_defaults("get_global_clusters"),
            vec![Value::Null, json!(0), json!(1)]
        );
        assert_eq!(
            method_defaults("get_local_clusters"),
            vec![
                Value::Null,
                Value::Null,
                json!(60),
                json!(0),
                json!(5),
                json!(1),
            ]
        );
    }

    #[test]
    fn global_clusters_requires_minute_length() {
        let service = service();
        let v = parse(
            &process(
                &service,
                &mut allowed_request(),
                r#"{"jsonrpc":"2.0","id":2,"method":"get_global_clusters"}"#,
            )
            .expect_response(),
        );
        // Python TypeError -> txjsonrpc FAILURE fault (8002).
        assert_eq!(v["error"]["code"], FAILURE);
        assert_eq!(
            v["error"]["message"],
            "missing 1 required positional argument: 'minute_length'"
        );
    }

    #[verifies("rpc-parameters/the-first-missing-required-parameter-is-reported")]
    #[test]
    fn local_clusters_requires_x_and_y() {
        let service = service();
        let v = parse(
            &process(
                &service,
                &mut allowed_request(),
                r#"{"jsonrpc":"2.0","id":2,"method":"get_local_clusters"}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["error"]["code"], FAILURE);
        assert_eq!(
            v["error"]["message"],
            "missing 1 required positional argument: 'x'"
        );
    }

    #[test]
    fn clusters_coerce_string_and_float_arguments() {
        // Float strings such as "60.9" are not integer strings, so the
        // coercion fails and the result is `{}`, not a fault.  The request
        // has no user agent either, so this only shows that such arguments
        // do not fault; truncation of float *numbers* and the `data_area`
        // clamp are checked in the service tests.
        let service = service();
        let v = parse(
            &process(
                &service,
                &mut Request::default(),
                r#"{"jsonrpc":"2.0","id":1,"method":"get_global_clusters","params":["60.9",0,1]}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["result"], json!({}));

        let v = parse(
            &process(
                &service,
                &mut Request::default(),
                r#"{"jsonrpc":"2.0","id":1,"method":"get_local_clusters","params":[1,1,"30.5",0,"1.2",1]}"#,
            )
            .expect_response(),
        );
        assert_eq!(v["result"], json!({}));
    }

    /// A service whose cluster query fails.
    fn service_with_cluster_db_error() -> Service<crate::metrics::NoopMetrics> {
        let mut mock = MockExecutor::new();
        mock.add_error("FROM strike_clusters", "database unavailable");
        Service::new(std::sync::Arc::new(mock))
    }

    /// A service that returns one cluster row so the success shape can be
    /// checked.
    fn service_with_cluster_row() -> Service<crate::metrics::NoopMetrics> {
        let mut mock = MockExecutor::new();
        // The anchor lookup (newest stored timestamp) runs before the select.
        mock.add_rows(
            "SELECT \"timestamp\" FROM strike_clusters",
            vec![Row::new(vec![ExecValue::Timestamp(chrono::Utc::now())])],
        );
        mock.add_rows(
            "FROM strike_clusters",
            vec![Row::new(vec![
                ExecValue::Int(42),
                ExecValue::Timestamp(chrono::Utc::now()),
                ExecValue::Bytea(crate::wkb::linestring(&[
                    (11.0, 51.0),
                    (11.1, 51.0),
                    (11.1, 51.1),
                    (11.0, 51.0),
                ])),
                ExecValue::Int(3),
            ])],
        );
        Service::new(std::sync::Arc::new(mock))
    }

    #[test]
    fn global_clusters_success_response_shape() {
        let service = service_with_cluster_row();
        let result = process(
            &service,
            &mut allowed_request(),
            r#"{"jsonrpc":"2.0","id":9,"method":"get_global_clusters","params":[60,0,1]}"#,
        );
        assert_eq!(result.meta.outcome, Some(Outcome::Success));
        let v = parse(&result.expect_response());
        let result = &v["result"];
        assert!(result["t"].is_string());
        assert_eq!(result["dt"], json!(3600));
        let clusters = result["clusters"].as_array().unwrap();
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0]["id"], json!(42));
        assert_eq!(clusters[0]["strike_count"], json!(3));
        assert_eq!(clusters[0]["interval_seconds"], json!(3600));
        assert_eq!(clusters[0]["shape"][0], json!([11.0, 51.0]));
    }

    #[test]
    fn cluster_methods_dispatch_and_fault_on_db_error() {
        for body in [
            r#"{"jsonrpc":"2.0","id":9,"method":"get_global_clusters","params":[10,0,1]}"#,
            r#"{"jsonrpc":"2.0","id":9,"method":"get_local_clusters","params":[1,1,10,0,5,1]}"#,
        ] {
            let service = service_with_cluster_db_error();
            let v = parse(&process(&service, &mut allowed_request(), body).expect_response());
            assert_eq!(v["error"]["code"], FAILURE, "body: {body}");
        }
    }
}
