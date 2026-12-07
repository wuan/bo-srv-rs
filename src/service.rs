//! Service layer, ported from `blitzortung/service/base.py`,
//! `blitzortung/service/strike_grid.py`, `blitzortung/service/histogram.py`
//! and `blitzortung/service/general.py` on `origin/main`.
//!
//! The `jsonrpc_*` methods mirror the JSON-RPC method handlers; the `get_*`
//! methods are the cached producers (their Python counterparts become the
//! cache key via `creator.name + args + kwargs`).  The cache stores the
//! *result value* only — the envelope (pre-1.0 array / v1 / v2 dict) is
//! re-rendered per request by the JSON-RPC layer.

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Map, Value};

use crate::cache::ServiceCache;
use crate::data::StrikeCluster;
use crate::db::StrikeClusterDb;
use crate::executor::{QueryExecutor, Row};
use crate::geom::{Envelope, Grid, GridFactory, LocalGrid};
use crate::metrics::Metrics;
use crate::query::{global_grid_query, grid_query, histogram_query, Area, TimeInterval};
use crate::service_log::{epoch_microseconds, UsageLogSender};

pub const SRID: i64 = 4326;
/// `JSON_CONTENT_TYPE` in `base.py`.
pub const JSON_CONTENT_TYPE: &str = "text/json";
/// `USER_AGENT_PREFIX` in `base.py`.
pub const USER_AGENT_PREFIX: &str = "bo-android-";
/// The versioned first-party iOS client user agent prefix.
pub const IOS_USER_AGENT_PREFIX: &str = "bo-ios-";

/// A first-party Blitzortung client recognised from the `User-Agent` header.
///
/// Both clients identify themselves with a **versioned** user agent
/// (`bo-android-<int>`, `bo-ios-<int>`); the version suffix is required and
/// must parse as a non-zero integer (see [`Request::user_agent_client`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAgentClient {
    Android(i64),
    Ios(i64),
}

impl UserAgentClient {
    /// The integer version carried by a recognised client.
    pub fn version(self) -> i64 {
        match self {
            UserAgentClient::Android(version) | UserAgentClient::Ios(version) => version,
        }
    }
}

// Grid validation constants (`Blitzortung` class attributes).
pub const MIN_GRID_BASE_LENGTH: i64 = 5000;
pub const GLOBAL_MIN_GRID_BASE_LENGTH: i64 = 25000;
pub const VALID_GRID_BASE_LENGTHS: [i64; 5] = [5000, 10_000, 25_000, 50_000, 100_000];
pub const MAX_REGION: i64 = 7;

// Time validation constants.
pub const MAX_MINUTES_PER_DAY: i64 = 24 * 60;
pub const DEFAULT_MINUTE_LENGTH: i64 = 60;
pub const HISTOGRAM_MINUTE_THRESHOLD: i64 = 10;

/// User agent validation constant: clients at or below this version get their
/// `Accept-Encoding` header stripped (`fix_bad_accept_header`).
pub const MAX_COMPATIBLE_ANDROID_VERSION: i64 = 177;

/// Histogram bucket size in minutes (`service/histogram.py`).
pub const HISTOGRAM_BIN_SIZE: i64 = 5;

/// Errors that abort a request (the Python counterparts errback the Twisted
/// deferred; the JSON-RPC layer renders them as a fault envelope).
///
/// `Clone` so a cached error can be handed to every waiting request.
#[derive(Debug, Clone)]
pub enum ServiceError {
    /// A database (or mock) query failed.
    Database(String),
    /// A row was missing columns or had an unexpected type.
    MissingColumn(&'static str),
    /// The histogram bin index was out of range (analogue of the Python
    /// `IndexError` that would abort the request).
    HistogramIndex(i64),
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServiceError::Database(msg) => write!(f, "database error: {msg}"),
            ServiceError::MissingColumn(col) => write!(f, "missing column: {col}"),
            ServiceError::HistogramIndex(idx) => write!(f, "histogram index out of range: {idx}"),
        }
    }
}

impl std::error::Error for ServiceError {}

/// Request metadata the service layer reads — the port of the Twisted
/// `request` object attributes that `base.py` accesses (`getHeader`,
/// `getClientIP`).
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub user_agent: Option<String>,
    pub client_ip: Option<String>,
    pub x_forwarded_for: Option<String>,
    pub content_type: Option<String>,
    pub referer: Option<String>,
    /// Raw `Accept-Encoding` request header (the txjsonrpc renderer reads it
    /// per response via `getHeader('Accept-encoding')`).
    pub accept_encoding: Option<String>,
    /// `fix_bad_accept_header` stripped the `Accept-Encoding` header because
    /// the client is at or below `MAX_COMPATIBLE_ANDROID_VERSION`.
    pub accept_encoding_removed: bool,
    /// Set by the data handlers when `is_forbidden` rejects the request; the
    /// reason is surfaced in the access log (`BLOCKED`).  `None` for requests
    /// that were not blocked.
    pub blocked_reason: Option<String>,
}

impl Request {
    /// `base.Blitzortung.get_request_client`: the first X-Forwarded-For
    /// component, or the client IP when no X-Forwarded-For header is present.
    /// An empty header value is falsy in Python and falls through.
    pub fn request_client(&self) -> Option<String> {
        match &self.x_forwarded_for {
            Some(forward) if !forward.is_empty() => {
                Some(forward.split(',').next().unwrap_or("").trim().to_string())
            }
            _ => self.client_ip.clone(),
        }
    }

    /// `base.parse_user_agent`: the recognised `bo-android-<int>` /
    /// `bo-ios-<int>` client parsed from the first whitespace-separated word of
    /// the user agent, or `None` when the header is missing or the client is not
    /// recognised.
    ///
    /// The version suffix is required for both clients and must parse as a
    /// non-zero integer, so bare `bo-ios`, `bo-ios-`, `bo-ios-abc`, `bo-ios-0`
    /// and their Android counterparts are all `None`.
    pub fn user_agent_client(&self) -> Option<UserAgentClient> {
        let user_agent = self.user_agent.as_deref()?;
        let first = user_agent.split(' ').next().unwrap_or("");
        let (prefix, version) = first.rsplit_once('-')?;
        let version = version
            .parse::<i64>()
            .ok()
            .filter(|version| *version != 0)?;
        match prefix {
            "bo-android" => Some(UserAgentClient::Android(version)),
            "bo-ios" => Some(UserAgentClient::Ios(version)),
            _ => None,
        }
    }

    /// `base.fix_bad_accept_header`: old Android clients (< version 178) have
    /// gzip bugs; their `Accept-Encoding` header is removed.  Returns whether
    /// the header was stripped.
    ///
    /// The downgrade is Android-only: an iOS client's `Accept-Encoding` is never
    /// stripped.
    pub fn fix_bad_accept_header(&mut self) -> bool {
        match self.user_agent_client() {
            Some(UserAgentClient::Android(version))
                if version <= MAX_COMPATIBLE_ANDROID_VERSION =>
            {
                self.accept_encoding_removed = true;
                true
            }
            _ => false,
        }
    }

    /// Whether the response may be gzip-compressed for this request.
    ///
    /// Mirrors `txjsonrpc_ng.web.render.Renderer.handle_compression`: the
    /// `Accept-Encoding` header must list `gzip` (case-insensitively, comma
    /// separated) and `fix_bad_accept_header` must not have stripped it for an
    /// old Android client.  The size threshold (>= 1000 bytes) is applied by
    /// the caller where the rendered body length is known.
    pub fn accepts_gzip(&self) -> bool {
        if self.accept_encoding_removed {
            return false;
        }
        self.accept_encoding.as_deref().is_some_and(|value| {
            value
                .split(',')
                .any(|encoding| encoding.trim().eq_ignore_ascii_case("gzip"))
        })
    }
}

/// `blitzortung.util.TimeConstraint`.
struct TimeConstraint {
    default_minute_length: i64,
    max_minute_length: i64,
}

impl TimeConstraint {
    fn new(default_minute_length: i64, max_minute_length: i64) -> Self {
        TimeConstraint {
            default_minute_length,
            max_minute_length,
        }
    }

    /// `TimeConstraint.enforce(minute_length, minute_offset)`.
    fn enforce(&self, minute_length: i64, minute_offset: i64) -> (i64, i64) {
        let minute_length = force_range(0, minute_length, self.max_minute_length);
        let minute_length = if minute_length == 0 {
            self.default_minute_length
        } else {
            minute_length
        };
        let minute_offset = force_range(-self.max_minute_length + minute_length, minute_offset, 0);
        (minute_length, minute_offset)
    }
}

/// The JSON-RPC service (`blitzortung.service.base.Blitzortung`).
pub struct Service<M: Metrics = crate::metrics::NoopMetrics> {
    executor: Arc<dyn QueryExecutor>,
    cache: ServiceCache,
    metrics: M,
    forbidden_ips: HashSet<String>,
    /// `check_count`: a monotonically increasing counter for `jsonrpc_check`.
    check_count: AtomicI64,
    minute_constraints: TimeConstraint,
    /// Per-request usage logging.  `None` disables the aggregation entirely
    /// (no queue, no consumer thread, no file writes).
    service_log: Option<UsageLogSender>,
}

impl<M: Metrics> Service<M> {
    pub fn with_parts(
        executor: Arc<dyn QueryExecutor>,
        cache: ServiceCache,
        metrics: M,
        forbidden_ips: HashSet<String>,
    ) -> Self {
        Service {
            executor,
            cache,
            metrics,
            forbidden_ips,
            check_count: AtomicI64::new(0),
            minute_constraints: TimeConstraint::new(DEFAULT_MINUTE_LENGTH, MAX_MINUTES_PER_DAY),
            service_log: None,
        }
    }

    /// Attach the usage-log pipeline (`base.Blitzortung(log_directory=..)`).
    /// Consumes `self` for the builder chain used by the `bo-webservice` bin.
    pub fn with_service_log(mut self, service_log: UsageLogSender) -> Self {
        self.service_log = Some(service_log);
        self
    }

    /// Record one successful grid request
    /// (`base.current_data['get_strikes_grid'].append(...)`).
    ///
    /// Non-blocking: the entry is pushed onto the bounded queue with
    /// `try_send`.  A missing handle silently does nothing; a full queue drops
    /// the entry (the consumer logs a single warning), so usage logging can
    /// never change a response, block or abort a request.
    fn record_usage(&self, entry: crate::service_log::ServiceLogEntry) {
        if let Some(log) = &self.service_log {
            log.record(entry);
        }
    }

    pub fn executor(&self) -> &dyn QueryExecutor {
        self.executor.as_ref()
    }

    pub fn cache(&self) -> &ServiceCache {
        &self.cache
    }

    pub fn forbidden_ips(&self) -> &HashSet<String> {
        &self.forbidden_ips
    }

    // -----------------------------------------------------------------------
    // handlers
    // -----------------------------------------------------------------------

    /// `jsonrpc_check` -> `{"count": n}`.
    pub fn check(&self) -> Value {
        let count = self.check_count.fetch_add(1, Ordering::SeqCst) + 1;
        json!({"count": count})
    }

    /// `jsonrpc_get_strikes` — currently blocked for all requests.
    ///
    /// Returns `None` when the parameters fail the `__to_int` coercion, which
    /// the JSON-RPC layer renders as a `null` result.
    pub fn get_strikes(
        &self,
        request: &Request,
        minute_length: &Value,
        id_or_offset: &Value,
    ) -> Option<Value> {
        let minute_length = to_int(minute_length)?;
        let _id_or_offset = to_int(id_or_offset)?;
        let _minute_length = force_range(0, minute_length, MAX_MINUTES_PER_DAY);
        let _client = request.request_client();
        let _user_agent = request.user_agent.clone();
        None
    }

    /// `get_strikes_grid` producer (cached inside `strikes_grid`).
    async fn get_strikes_grid(
        &self,
        minute_length: i64,
        grid_baselength: i64,
        minute_offset: i64,
        region: i64,
        count_threshold: i64,
    ) -> Result<Value, ServiceError> {
        let started = std::time::Instant::now();
        let grid = match GridFactory::for_region(region as u32) {
            Some(factory) => factory.get_for(grid_baselength as f64),
            None => GridFactory::global().get_for(grid_baselength as f64),
        };
        let time_interval = create_time_interval(minute_length, minute_offset);
        let (grid_data, histogram) = self
            .run_grid_with_histogram(
                &grid,
                &time_interval,
                Some(region),
                count_threshold,
                false,
                minute_length,
                Some(&grid),
                &histogram_cache_key(minute_length, minute_offset, Some(&grid)),
            )
            .await?;
        let response = Self::build_grid_response(grid_data, histogram, &grid, &time_interval);
        // `StrikeGridQuery.build_grid_response` records the total grid time
        // once the response is fully built (a cache miss only).
        self.metrics.for_grid_total(
            crate::metrics::name::STRIKES_GRID,
            started.elapsed().as_secs_f64(),
        );
        Ok(response)
    }

    /// `get_global_strikes_grid` producer (cached inside `global_strikes_grid`).
    async fn get_global_strikes_grid(
        &self,
        minute_length: i64,
        grid_baselength: i64,
        minute_offset: i64,
        count_threshold: i64,
    ) -> Result<Value, ServiceError> {
        let started = std::time::Instant::now();
        let grid = GridFactory::global().get_for(grid_baselength as f64);
        let time_interval = create_time_interval(minute_length, minute_offset);
        let (grid_data, histogram) = self
            .run_grid_with_histogram(
                &grid,
                &time_interval,
                None,
                count_threshold,
                true,
                minute_length,
                None,
                &histogram_cache_key(minute_length, minute_offset, None),
            )
            .await?;
        let response = Self::build_grid_response(grid_data, histogram, &grid, &time_interval);
        // `GlobalStrikeGridQuery.build_grid_response` records the total grid
        // time once the response is fully built (a cache miss only).
        self.metrics.for_grid_total(
            crate::metrics::name::GLOBAL_STRIKES_GRID,
            started.elapsed().as_secs_f64(),
        );
        Ok(response)
    }

    /// `get_local_strikes_grid` producer (cached inside `local_strikes_grid`).
    #[allow(clippy::too_many_arguments)]
    async fn get_local_strikes_grid(
        &self,
        x: i64,
        y: i64,
        grid_baselength: i64,
        minute_length: i64,
        minute_offset: i64,
        count_threshold: i64,
        data_area: i64,
    ) -> Result<Value, ServiceError> {
        let started = std::time::Instant::now();
        let local_grid = LocalGrid { data_area, x, y };
        let grid = local_grid.grid_factory().get_for(grid_baselength as f64);
        let time_interval = create_time_interval(minute_length, minute_offset);
        let (grid_data, histogram) = self
            .run_grid_with_histogram(
                &grid,
                &time_interval,
                None,
                count_threshold,
                false,
                minute_length,
                Some(&grid),
                &histogram_cache_key(minute_length, minute_offset, Some(&grid)),
            )
            .await?;
        let response = Self::build_grid_response(grid_data, histogram, &grid, &time_interval);
        // `StrikeGridQuery.build_grid_response` records the total grid time
        // once the response is fully built (a cache miss only); local grids
        // share the `strikes_grid` metric name.
        self.metrics.for_grid_total(
            crate::metrics::name::STRIKES_GRID,
            started.elapsed().as_secs_f64(),
        );
        Ok(response)
    }

    /// `get_global_clusters` producer (cached inside `global_clusters`).
    ///
    /// Whole world: no area filter.  The interval end is the newest slot; the
    /// `interval_count - 1` earlier slots step back by `minute_length`.
    async fn get_global_clusters(
        &self,
        minute_length: i64,
        minute_offset: i64,
        interval_count: i64,
    ) -> Result<Value, ServiceError> {
        let started = std::time::Instant::now();
        let time_interval = create_cluster_time_interval(minute_length, minute_offset);
        let (anchor, clusters) = self
            .select_clusters(&time_interval, interval_count, None, minute_offset == 0)
            .await?;
        let response =
            Self::build_clusters_response(&clusters, &reanchor_interval(&time_interval, anchor));
        // Mirror the grid producers: record the total time once the response
        // is fully built (a cache miss only).
        self.metrics.for_grid_total(
            crate::metrics::name::GLOBAL_CLUSTERS,
            started.elapsed().as_secs_f64(),
        );
        Ok(response)
    }

    /// `get_local_clusters` producer (cached inside `local_clusters`).
    ///
    /// The area filter is the `LocalGrid { data_area, x, y }` neighbourhood
    /// envelope, matching the local grid endpoint's footprint (no grid
    /// baseline is involved).
    async fn get_local_clusters(
        &self,
        x: i64,
        y: i64,
        minute_length: i64,
        minute_offset: i64,
        data_area: i64,
        interval_count: i64,
    ) -> Result<Value, ServiceError> {
        let started = std::time::Instant::now();
        let local_grid = LocalGrid { data_area, x, y };
        let area = local_grid_area(&local_grid);
        let time_interval = create_cluster_time_interval(minute_length, minute_offset);
        let (anchor, clusters) = self
            .select_clusters(
                &time_interval,
                interval_count,
                Some(&area),
                minute_offset == 0,
            )
            .await?;
        let response =
            Self::build_clusters_response(&clusters, &reanchor_interval(&time_interval, anchor));
        // Local cluster queries share the `clusters` metric name, like the
        // local grid shares `strikes_grid`.
        self.metrics.for_grid_total(
            crate::metrics::name::CLUSTERS,
            started.elapsed().as_secs_f64(),
        );
        Ok(response)
    }

    /// Run [`StrikeClusterDb::select`] for the resolved interval and return the
    /// stored clusters together with the interval end actually used.
    ///
    /// Interval mapping: `select`'s `timestamp` is the interval **end**;
    /// `interval_duration` is `minute_length` minutes (the value stored in the
    /// `interval_seconds` column); `interval_count` selects the number of slots
    /// and `interval_offset` defaults to `interval_duration`, so earlier slots
    /// step back by `minute_length` minutes each (see
    /// [`crate::query::cluster_select_query`]).
    ///
    /// The newest interval is **snapped** to the most recent stored cluster
    /// timestamp in the requested window, so a producer that has not stored a
    /// cluster for the current minute still yields its latest series.  Snapping
    /// only applies when the request asks for "now" (`minute_offset == 0`) —
    /// with a non-zero offset the client explicitly wants a specific past
    /// interval, so the requested end is used as-is.  The search is bounded by
    /// `minute_length * interval_count` capped at one day; when nothing matches,
    /// the requested end is kept.  The returned end is the resolved (possibly
    /// shifted) anchor, so the response's `t` reports the interval actually
    /// returned.
    async fn select_clusters(
        &self,
        time_interval: &TimeInterval,
        interval_count: i64,
        area: Option<&Area>,
        snap_anchor: bool,
    ) -> Result<(DateTime<Utc>, Vec<StrikeCluster>), ServiceError> {
        let interval_seconds = time_interval.duration_seconds();
        let interval_duration = Duration::seconds(interval_seconds);
        let db = StrikeClusterDb::new(self.executor.as_ref(), SRID);

        let anchor = if snap_anchor {
            // Snap the anchor: the latest stored cluster at or before the
            // requested end, but no further back than the requested window (at
            // most one day).
            let lookback_seconds = interval_seconds
                .saturating_mul(interval_count)
                .min(MAX_MINUTES_PER_DAY * 60);
            let lookback = Duration::seconds(lookback_seconds);
            self.metrics.for_clusters_query();
            db.latest_timestamp_at_or_before(
                time_interval.end,
                time_interval.end - lookback,
                interval_seconds,
                area,
            )
            .await
            .map_err(|e| ServiceError::Database(e.to_string()))?
            .unwrap_or(time_interval.end)
        } else {
            time_interval.end
        };

        self.metrics.for_clusters_query();
        let clusters = db
            .select(anchor, interval_duration, interval_count, None, area)
            .await
            .map_err(|e| ServiceError::Database(e.to_string()))?;
        Ok((anchor, clusters))
    }

    /// Shape the cluster response
    /// (`{"t": <end>, "dt": <interval seconds>, "clusters": [...]}`).
    ///
    /// `t`/`dt` follow the same conventions as the grid response; each cluster
    /// is `{id, timestamp, interval_seconds, strike_count, area, shape}` with
    /// `shape` a list of `[lon, lat]` pairs (empty when the stored shape is
    /// missing).
    fn build_clusters_response(clusters: &[StrikeCluster], time_interval: &TimeInterval) -> Value {
        let items: Vec<Value> = clusters.iter().map(cluster_to_json).collect();
        let mut response = Map::new();
        response.insert("t".into(), json!(strftime_yyyymmddthms(time_interval.end)));
        response.insert("dt".into(), json!(time_interval.duration_seconds()));
        response.insert("clusters".into(), Value::Array(items));
        Value::Object(response)
    }

    /// Run a grid query together with its histogram and return both results.
    ///
    /// The two queries are independent, so they are joined before the caller
    /// shapes the response.  `base.get_histogram`: the histogram is empty
    /// below [`HISTOGRAM_MINUTE_THRESHOLD`].  The histogram envelope and cache
    /// key are passed in because the global grid has neither.
    #[allow(clippy::too_many_arguments)]
    async fn run_grid_with_histogram(
        &self,
        grid: &Grid,
        time_interval: &TimeInterval,
        region: Option<i64>,
        count_threshold: i64,
        global: bool,
        minute_length: i64,
        histogram_envelope: Option<&Grid>,
        histogram_key: &str,
    ) -> Result<(Vec<Value>, Vec<Value>), ServiceError> {
        tokio::try_join!(
            self.run_grid_query(grid, time_interval, region, count_threshold, global),
            async {
                if minute_length > HISTOGRAM_MINUTE_THRESHOLD {
                    self.get_histogram(time_interval, None, histogram_envelope, histogram_key)
                        .await
                } else {
                    Ok(vec![])
                }
            },
        )
    }

    /// Run the grid SQL and shape the rows (`StrikeGridQuery.create` /
    /// `GlobalStrikeGridQuery.create` plus `db.grid_result.build_grid_result`).
    async fn run_grid_query(
        &self,
        grid: &Grid,
        time_interval: &TimeInterval,
        region: Option<i64>,
        count_threshold: i64,
        global: bool,
    ) -> Result<Vec<Value>, ServiceError> {
        let query = if global {
            global_grid_query(grid, time_interval, count_threshold)
        } else {
            grid_query(grid, time_interval, region, count_threshold)
        };
        self.metrics.for_grid_query();
        let rows = self
            .executor
            .query(&query.to_postgres(), &query.parameters())
            .await
            .map_err(|e| ServiceError::Database(e.to_string()))?;
        Ok(build_grid_rows(&rows, grid, time_interval.end, global))
    }

    /// `base.get_histogram`: run (or fetch from the histogram cache) the
    /// histogram bins for `time_interval`.
    async fn get_histogram(
        &self,
        time_interval: &TimeInterval,
        region: Option<i64>,
        envelope: Option<&Grid>,
        cache_key: &str,
    ) -> Result<Vec<Value>, ServiceError> {
        let key = format!("histogram_query|{cache_key}");
        // The producer is async and may be shared with concurrent callers; the
        // cache stores the in-flight computation (single-flight).
        let result = self
            .cache
            .histogram
            .get_result(&key, || async {
                let query = histogram_query(time_interval, HISTOGRAM_BIN_SIZE, region, envelope);
                let rows = self
                    .executor
                    .query(&query.to_postgres(), &query.parameters())
                    .await
                    .map_err(|e| cache_error(ServiceError::Database(e.to_string())))?;
                build_histogram(&rows, time_interval.minutes(), HISTOGRAM_BIN_SIZE)
                    .map(Value::Array)
                    .map_err(cache_error)
            })
            .await;
        self.metrics.for_histogram(
            self.cache.histogram.get_ratio(),
            self.cache.histogram.get_size(),
        );
        match result {
            Ok(Value::Array(bins)) => Ok(bins),
            // The histogram cache only ever stores arrays.
            Ok(_) => Ok(vec![]),
            Err(error) => Err(service_error(error)),
        }
    }

    /// `StrikeGridQuery.build_grid_response` / `GlobalStrikeGridQuery.build_grid_response`
    /// (both produce the same ten keys, including `x0`/`y1`/`xc`/`yc`).
    fn build_grid_response(
        grid_data: Vec<Value>,
        histogram_data: Vec<Value>,
        grid: &Grid,
        time_interval: &TimeInterval,
    ) -> Value {
        let mut response = Map::new();
        response.insert("r".into(), json!(grid_data));
        response.insert("xd".into(), json!(crate::round::py_round(grid.x_div, 6)));
        response.insert("yd".into(), json!(crate::round::py_round(grid.y_div, 6)));
        response.insert("x0".into(), json!(crate::round::py_round(grid.x_min, 4)));
        response.insert(
            "y1".into(),
            json!(crate::round::py_round(grid.y_max + grid.y_div, 4)),
        );
        response.insert("xc".into(), json!(grid.x_bin_count()));
        response.insert("yc".into(), json!(grid.y_bin_count()));
        response.insert("t".into(), json!(strftime_yyyymmddthms(time_interval.end)));
        response.insert("dt".into(), json!(time_interval.duration_seconds()));
        response.insert("h".into(), json!(histogram_data));
        Value::Object(response)
    }

    /// `base.is_forbidden`: a data request is rejected when the client IP is
    /// blocked, the user agent is not a recognised `bo-android-<int>` /
    /// `bo-ios-<int>` client, the content type is not `text/json`, a referer is
    /// set, or the grid baseline is below the endpoint minimum or not one of the
    /// supported sizes.
    ///
    /// Returns the human-readable reason when forbidden (`None` when allowed),
    /// matching the `FORBIDDEN - client: .., user agent: ..` diagnostic of
    /// `base.py` and driving the access log's `BLOCKED` line.
    fn forbidden_reason(
        &self,
        request: &Request,
        client: Option<&str>,
        client_kind: Option<UserAgentClient>,
        grid_base_length: i64,
        min_grid_base_length: i64,
    ) -> Option<String> {
        if let Some(reason) = self.forbidden_client_reason(request, client, client_kind) {
            return Some(reason);
        }
        if grid_base_length < min_grid_base_length {
            Some(format!(
                "grid_base_length {grid_base_length} below minimum {min_grid_base_length}"
            ))
        } else if !VALID_GRID_BASE_LENGTHS.contains(&grid_base_length) {
            Some(format!("invalid grid_base_length {grid_base_length}"))
        } else {
            None
        }
    }

    /// The client-side half of [`Service::forbidden_reason`]: blocked IP,
    /// invalid user agent, bad content type or non-empty referer.  Shared by
    /// the grid endpoints (which add the `grid_base_length` rules) and the
    /// cluster endpoints (which have no grid baseline).
    fn forbidden_client_reason(
        &self,
        request: &Request,
        client: Option<&str>,
        client_kind: Option<UserAgentClient>,
    ) -> Option<String> {
        let content_type = request.content_type.as_deref();
        let referer = request.referer.as_deref();
        if client.is_some_and(|client| self.forbidden_ips.contains(client)) {
            Some(format!("blocked ip {client:?}"))
        } else if client_kind.is_none() {
            Some(format!(
                "invalid user agent {:?}",
                request.user_agent.as_deref().unwrap_or("")
            ))
        } else if content_type != Some(JSON_CONTENT_TYPE) {
            Some(format!("bad content type {content_type:?}"))
        } else if referer.is_some_and(|referer| !referer.is_empty()) {
            Some(format!("referer {referer:?}"))
        } else {
            None
        }
    }
}

impl Service<crate::metrics::NoopMetrics> {
    /// A ready-to-use service with a no-op metrics implementation.
    pub fn new(executor: Arc<dyn QueryExecutor>) -> Self {
        Service::with_parts(
            executor,
            ServiceCache::new(),
            crate::metrics::NoopMetrics,
            HashSet::new(),
        )
    }
}

// ---------------------------------------------------------------------------
// jsonrpc_* method pipelines (validation + cache + metrics, mirroring base.py)
// ---------------------------------------------------------------------------

impl<M: Metrics> Service<M> {
    /// `jsonrpc_get_strikes_grid` (also the target of the ``*_raster`` aliases).
    #[allow(clippy::too_many_arguments)]
    pub async fn jsonrpc_get_strikes_grid(
        &self,
        request: &mut Request,
        minute_length: &Value,
        grid_base_length: &Value,
        minute_offset: &Value,
        region: &Value,
        count_threshold: &Value,
    ) -> Result<Value, ServiceError> {
        let (
            Some(minute_length),
            Some(grid_base_length),
            Some(minute_offset),
            Some(region),
            Some(count_threshold),
        ) = (
            to_int(minute_length),
            to_int(grid_base_length),
            to_int(minute_offset),
            to_int(region),
            to_int(count_threshold),
        )
        else {
            request.blocked_reason = Some(uncoercible(&[
                ("minute_length", minute_length),
                ("grid_base_length", grid_base_length),
                ("minute_offset", minute_offset),
                ("region", region),
                ("count_threshold", count_threshold),
            ]));
            return Ok(json!({}));
        };

        let client = request.request_client();
        let client_kind = request.user_agent_client();

        if let Some(reason) = self.forbidden_reason(
            request,
            client.as_deref(),
            client_kind,
            grid_base_length,
            MIN_GRID_BASE_LENGTH,
        ) {
            request.blocked_reason = Some(reason);
            return Ok(json!({}));
        }

        let original_grid_base_length = grid_base_length;
        let grid_base_length = i64::max(MIN_GRID_BASE_LENGTH, grid_base_length);
        let (minute_length, minute_offset) = self
            .minute_constraints
            .enforce(minute_length, minute_offset);
        let region = force_range(1, region, MAX_REGION);
        let count_threshold = i64::max(0, count_threshold);

        let cache_key = format!(
            "get_strikes_grid|minute_length={minute_length}|grid_baselength={grid_base_length}|\
             minute_offset={minute_offset}|region={region}|count_threshold={count_threshold}"
        );
        // A database failure is surfaced as a per-request JSON-RPC fault (the
        // caller renders `Err(ServiceError::Database)`), not as a null result.
        let response = self
            .cache
            .strikes(minute_offset)
            .get_result(&cache_key, || async {
                self.get_strikes_grid(
                    minute_length,
                    grid_base_length,
                    minute_offset,
                    region,
                    count_threshold,
                )
                .await
                .map_err(cache_error)
            })
            .await
            .map_err(service_error)?;
        let _ = request.fix_bad_accept_header();

        // `base.jsonrpc_get_strikes_grid`: record the request (pre-clamp
        // `original_grid_base_length`, clamped `region`).
        let fill = grid_fill_percent(&response).unwrap_or(0.0);
        let now = Utc::now();
        self.record_usage(crate::service_log::region_entry(
            epoch_microseconds(now),
            minute_length,
            original_grid_base_length,
            minute_offset,
            region,
            count_threshold,
            fill,
            client.clone(),
            request.user_agent.clone(),
        ));

        self.metrics.for_strikes(
            minute_length,
            region,
            self.cache.strikes(minute_offset).get_ratio(),
        );
        Ok(response)
    }

    /// `jsonrpc_get_strikes_raster` / `jsonrpc_get_strokes_raster`.
    pub async fn jsonrpc_get_strikes_raster(
        &self,
        request: &mut Request,
        minute_length: &Value,
        grid_base_length: &Value,
        minute_offset: &Value,
        region: &Value,
    ) -> Result<Value, ServiceError> {
        self.jsonrpc_get_strikes_grid(
            request,
            minute_length,
            grid_base_length,
            minute_offset,
            region,
            &json!(0),
        )
        .await
    }

    /// `jsonrpc_get_global_strikes_grid`.
    pub async fn jsonrpc_get_global_strikes_grid(
        &self,
        request: &mut Request,
        minute_length: &Value,
        grid_base_length: &Value,
        minute_offset: &Value,
        count_threshold: &Value,
    ) -> Result<Value, ServiceError> {
        let (
            Some(minute_length),
            Some(grid_base_length),
            Some(minute_offset),
            Some(count_threshold),
        ) = (
            to_int(minute_length),
            to_int(grid_base_length),
            to_int(minute_offset),
            to_int(count_threshold),
        )
        else {
            request.blocked_reason = Some(uncoercible(&[
                ("minute_length", minute_length),
                ("grid_base_length", grid_base_length),
                ("minute_offset", minute_offset),
                ("count_threshold", count_threshold),
            ]));
            return Ok(json!({}));
        };

        let client = request.request_client();
        let client_kind = request.user_agent_client();

        if let Some(reason) = self.forbidden_reason(
            request,
            client.as_deref(),
            client_kind,
            grid_base_length,
            GLOBAL_MIN_GRID_BASE_LENGTH,
        ) {
            request.blocked_reason = Some(reason);
            return Ok(json!({}));
        }

        let original_grid_base_length = grid_base_length;
        let grid_base_length = i64::max(GLOBAL_MIN_GRID_BASE_LENGTH, grid_base_length);
        let (minute_length, minute_offset) = self
            .minute_constraints
            .enforce(minute_length, minute_offset);
        let count_threshold = i64::max(0, count_threshold);

        let cache_key = format!(
            "get_global_strikes_grid|minute_length={minute_length}|grid_baselength={grid_base_length}|\
             minute_offset={minute_offset}|count_threshold={count_threshold}"
        );
        let response = self
            .cache
            .global_strikes(minute_offset)
            .get_result(&cache_key, || async {
                self.get_global_strikes_grid(
                    minute_length,
                    grid_base_length,
                    minute_offset,
                    count_threshold,
                )
                .await
                .map_err(cache_error)
            })
            .await
            .map_err(service_error)?;
        let _ = request.fix_bad_accept_header();

        // `base.jsonrpc_get_global_strikes_grid`: region 0, pre-clamp baselength.
        let fill = grid_fill_percent(&response).unwrap_or(0.0);
        let now = Utc::now();
        self.record_usage(crate::service_log::global_entry(
            epoch_microseconds(now),
            minute_length,
            original_grid_base_length,
            minute_offset,
            count_threshold,
            fill,
            client.clone(),
            request.user_agent.clone(),
        ));

        self.metrics.for_global_strikes(
            minute_length,
            self.cache.global_strikes(minute_offset).get_ratio(),
        );
        Ok(response)
    }

    /// `jsonrpc_get_local_strikes_grid`.
    #[allow(clippy::too_many_arguments)]
    pub async fn jsonrpc_get_local_strikes_grid(
        &self,
        request: &mut Request,
        x: &Value,
        y: &Value,
        grid_base_length: &Value,
        minute_length: &Value,
        minute_offset: &Value,
        count_threshold: &Value,
        data_area: &Value,
    ) -> Result<Value, ServiceError> {
        let (
            Some(x),
            Some(y),
            Some(grid_base_length),
            Some(minute_length),
            Some(minute_offset),
            Some(count_threshold),
            Some(data_area),
        ) = (
            to_int(x),
            to_int(y),
            to_int(grid_base_length),
            to_int(minute_length),
            to_int(minute_offset),
            to_int(count_threshold),
            to_int(data_area),
        )
        else {
            request.blocked_reason = Some(uncoercible(&[
                ("x", x),
                ("y", y),
                ("grid_base_length", grid_base_length),
                ("minute_length", minute_length),
                ("minute_offset", minute_offset),
                ("count_threshold", count_threshold),
                ("data_area", data_area),
            ]));
            return Ok(json!({}));
        };

        let client = request.request_client();
        let client_kind = request.user_agent_client();

        if let Some(reason) = self.forbidden_reason(
            request,
            client.as_deref(),
            client_kind,
            grid_base_length,
            MIN_GRID_BASE_LENGTH,
        ) {
            request.blocked_reason = Some(reason);
            return Ok(json!({}));
        }

        let original_grid_base_length = grid_base_length;
        let grid_base_length = i64::max(MIN_GRID_BASE_LENGTH, grid_base_length);
        let (minute_length, minute_offset) = self
            .minute_constraints
            .enforce(minute_length, minute_offset);
        let data_area = round_max_5(data_area);
        let count_threshold = i64::max(0, count_threshold);

        let cache_key = format!(
            "get_local_strikes_grid|x={x}|y={y}|grid_baselength={grid_base_length}|minute_length={minute_length}|\
             minute_offset={minute_offset}|count_threshold={count_threshold}|data_area={data_area}"
        );
        let response = self
            .cache
            .local_strikes(minute_offset)
            .get_result(&cache_key, || async {
                self.get_local_strikes_grid(
                    x,
                    y,
                    grid_base_length,
                    minute_length,
                    minute_offset,
                    count_threshold,
                    data_area,
                )
                .await
                .map_err(cache_error)
            })
            .await
            .map_err(service_error)?;

        // `base.jsonrpc_get_local_strikes_grid`: region -1 plus x/y/data_area.
        let fill = grid_fill_percent(&response).unwrap_or(0.0);
        let now = Utc::now();
        self.record_usage(crate::service_log::local_entry(
            epoch_microseconds(now),
            minute_length,
            original_grid_base_length,
            minute_offset,
            count_threshold,
            fill,
            client.clone(),
            request.user_agent.clone(),
            x,
            y,
            data_area,
        ));

        self.metrics.for_local_strikes(
            minute_length,
            data_area,
            self.cache.local_strikes(minute_offset).get_ratio(),
        );
        Ok(response)
    }

    /// `jsonrpc_get_global_clusters`.
    ///
    /// Validation mirrors the grid handlers (`__to_int` coercion then
    /// `is_forbidden`) minus the region and `grid_base_length` rules, which do
    /// not apply to clusters.
    pub async fn jsonrpc_get_global_clusters(
        &self,
        request: &mut Request,
        minute_length: &Value,
        minute_offset: &Value,
        interval_count: &Value,
    ) -> Result<Value, ServiceError> {
        let (Some(minute_length), Some(minute_offset), Some(interval_count)) = (
            to_int(minute_length),
            to_int(minute_offset),
            to_int(interval_count),
        ) else {
            request.blocked_reason = Some(uncoercible(&[
                ("minute_length", minute_length),
                ("minute_offset", minute_offset),
                ("interval_count", interval_count),
            ]));
            return Ok(json!({}));
        };

        let client = request.request_client();
        let client_kind = request.user_agent_client();
        if let Some(reason) = self.forbidden_client_reason(request, client.as_deref(), client_kind)
        {
            request.blocked_reason = Some(reason);
            return Ok(json!({}));
        }

        let (minute_length, minute_offset) = self
            .minute_constraints
            .enforce(minute_length, minute_offset);
        let interval_count = i64::max(1, interval_count);

        let cache_key = format!(
            "get_global_clusters|minute_length={minute_length}|minute_offset={minute_offset}|\
             interval_count={interval_count}"
        );
        let response = self
            .cache
            .global_clusters(minute_offset)
            .get_result(&cache_key, || async {
                self.get_global_clusters(minute_length, minute_offset, interval_count)
                    .await
                    .map_err(cache_error)
            })
            .await
            .map_err(service_error)?;
        let _ = request.fix_bad_accept_header();

        // Record the request: clusters are stored in 10-minute detection
        // intervals, so the logged `minute_length` is `interval_count * 10`.
        let now = Utc::now();
        self.record_usage(crate::service_log::global_cluster_entry(
            epoch_microseconds(now),
            minute_offset,
            interval_count,
            client.clone(),
            request.user_agent.clone(),
        ));

        self.metrics.for_global_clusters(
            minute_length,
            self.cache.global_clusters(minute_offset).get_ratio(),
        );
        Ok(response)
    }

    /// `jsonrpc_get_local_clusters`.
    ///
    /// Validation mirrors the grid handlers (`__to_int` coercion then
    /// `is_forbidden`) minus the region and `grid_base_length` rules; the local
    /// `data_area` is clamped with `round(max(5, ..))`.
    #[allow(clippy::too_many_arguments)]
    pub async fn jsonrpc_get_local_clusters(
        &self,
        request: &mut Request,
        x: &Value,
        y: &Value,
        minute_length: &Value,
        minute_offset: &Value,
        data_area: &Value,
        interval_count: &Value,
    ) -> Result<Value, ServiceError> {
        let (
            Some(x),
            Some(y),
            Some(minute_length),
            Some(minute_offset),
            Some(data_area),
            Some(interval_count),
        ) = (
            to_int(x),
            to_int(y),
            to_int(minute_length),
            to_int(minute_offset),
            to_int(data_area),
            to_int(interval_count),
        )
        else {
            request.blocked_reason = Some(uncoercible(&[
                ("x", x),
                ("y", y),
                ("minute_length", minute_length),
                ("minute_offset", minute_offset),
                ("data_area", data_area),
                ("interval_count", interval_count),
            ]));
            return Ok(json!({}));
        };

        let client = request.request_client();
        let client_kind = request.user_agent_client();
        if let Some(reason) = self.forbidden_client_reason(request, client.as_deref(), client_kind)
        {
            request.blocked_reason = Some(reason);
            return Ok(json!({}));
        }

        let (minute_length, minute_offset) = self
            .minute_constraints
            .enforce(minute_length, minute_offset);
        let data_area = round_max_5(data_area);
        let interval_count = i64::max(1, interval_count);

        let cache_key = format!(
            "get_local_clusters|x={x}|y={y}|minute_length={minute_length}|\
             minute_offset={minute_offset}|data_area={data_area}|interval_count={interval_count}"
        );
        let response = self
            .cache
            .local_clusters(minute_offset)
            .get_result(&cache_key, || async {
                self.get_local_clusters(
                    x,
                    y,
                    minute_length,
                    minute_offset,
                    data_area,
                    interval_count,
                )
                .await
                .map_err(cache_error)
            })
            .await
            .map_err(service_error)?;
        let _ = request.fix_bad_accept_header();

        // Record the request: clusters are stored in 10-minute detection
        // intervals, so the logged `minute_length` is `interval_count * 10`.
        let now = Utc::now();
        self.record_usage(crate::service_log::local_cluster_entry(
            epoch_microseconds(now),
            minute_offset,
            interval_count,
            client.clone(),
            request.user_agent.clone(),
            x,
            y,
            data_area,
        ));

        self.metrics.for_local_clusters(
            minute_length,
            data_area,
            self.cache.local_clusters(minute_offset).get_ratio(),
        );
        Ok(response)
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// Erase a [`ServiceError`] into the cache's shared error type.
fn cache_error(error: ServiceError) -> crate::cache::CacheError {
    std::sync::Arc::new(error)
}

/// Recover a [`ServiceError`] from a cached (type-erased) error.
///
/// The cache only ever stores `ServiceError`s produced by this module, so the
/// downcast succeeds; a non-`ServiceError` (impossible in practice) is wrapped
/// as a database error so no error is silently swallowed.
fn service_error(error: crate::cache::CacheError) -> ServiceError {
    match error.downcast_ref::<ServiceError>() {
        Some(service_error) => service_error.clone(),
        None => ServiceError::Database(error.to_string()),
    }
}

/// `blitzortung.util.force_range(lower_limit, value, upper_limit)`.
fn force_range(lower_limit: i64, value: i64, upper_limit: i64) -> i64 {
    if value < lower_limit {
        lower_limit
    } else if value > upper_limit {
        upper_limit
    } else {
        value
    }
}

/// Python `round(max(5, data_area))` for the local grid data area: the value
/// is an integer so `round` is the identity; only the `max(5, ..)` clamping
/// is observable.
fn round_max_5(data_area: i64) -> i64 {
    i64::max(5, data_area)
}

/// The `BLOCKED` reason for a data request whose arguments do not all coerce
/// to integers ([`to_int`]): the first such argument, by name and JSON value.
fn uncoercible(args: &[(&str, &Value)]) -> String {
    match args.iter().find(|(_, value)| to_int(value).is_none()) {
        Some((name, value)) => format!("{name} is not an integer: {value}"),
        None => "arguments are not integers".to_string(),
    }
}

/// `base.Blitzortung.__to_int`: Python `int()` semantics — booleans coerce to
/// 1/0, floats truncate toward zero, strings parse as integers; anything else
/// (including `None`) yields `None`.
fn to_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Bool(true) => Some(1),
        Value::Bool(false) => Some(0),
        _ => None,
    }
}

/// Histogram cache key (`(minute_length, minute_offset[, grid])` as a string).
fn histogram_cache_key(minute_length: i64, minute_offset: i64, grid: Option<&Grid>) -> String {
    let mut key = format!("minute_length={minute_length}|minute_offset={minute_offset}");
    if let Some(grid) = grid {
        // The Python key compares the Grid object; a stable string built from
        // its six parameters is equivalent (the same grid always renders the
        // same signature).
        key.push_str(&format!(
            "|grid={:?},{:?},{:?},{:?},{:?},{:?}",
            grid.x_min, grid.x_max, grid.y_min, grid.y_max, grid.x_div, grid.y_div
        ));
    }
    key
}

/// `blitzortung.service.general.create_time_interval`:
/// end = now (UTC, truncated to seconds) + minute_offset minutes;
/// start = end - minute_length minutes.
pub fn create_time_interval(minute_length: i64, minute_offset: i64) -> TimeInterval {
    create_time_interval_at(minute_length, minute_offset, Utc::now())
}

/// Testable variant of [`create_time_interval`] with an explicit clock.
pub fn create_time_interval_at(
    minute_length: i64,
    minute_offset: i64,
    now: DateTime<Utc>,
) -> TimeInterval {
    let now_secs = now.timestamp();
    let end = DateTime::<Utc>::from_timestamp(now_secs, 0).expect("valid timestamp")
        + Duration::minutes(minute_offset);
    let start = end - Duration::minutes(minute_length);
    TimeInterval::new(start, end)
}

/// The detection interval used by the cluster endpoints
/// (`get_global_clusters` / `get_local_clusters`).
///
/// Unlike the grid endpoints, the cluster query matches stored
/// `strike_clusters."timestamp"` values **exactly** (`"timestamp" IN (...)`,
/// see [`crate::query::cluster_select_query`]), and `bo-cluster` stores each
/// cluster at its interval end aligned to the **last minute start**
/// (`cli::cluster_tool::resolve_cluster_interval`).  Reusing the grid
/// second-precision [`create_time_interval`] here would almost never equal a
/// stored timestamp, so `now` is truncated to the minute instead.
pub fn create_cluster_time_interval(minute_length: i64, minute_offset: i64) -> TimeInterval {
    create_cluster_time_interval_at(minute_length, minute_offset, Utc::now())
}

/// Testable variant of [`create_cluster_time_interval`] with an explicit clock.
pub fn create_cluster_time_interval_at(
    minute_length: i64,
    minute_offset: i64,
    now: DateTime<Utc>,
) -> TimeInterval {
    let now_secs = now.timestamp();
    // Truncate down to the whole minute (rem_euclid keeps pre-epoch instants
    // rounding towards the past minute too).
    let minute_start = now_secs - now_secs.rem_euclid(60);
    let end = DateTime::<Utc>::from_timestamp(minute_start, 0).expect("valid timestamp")
        + Duration::minutes(minute_offset);
    let start = end - Duration::minutes(minute_length);
    TimeInterval::new(start, end)
}

/// Format `%Y%m%dT%H:%M:%S` (UTC).
fn strftime_yyyymmddthms(ts: DateTime<Utc>) -> String {
    ts.format("%Y%m%dT%H:%M:%S").to_string()
}

/// Re-anchor a cluster time interval at the resolved (snapped) end, keeping the
/// requested duration.  Used so the cluster response's `t` reports the interval
/// actually returned rather than the originally requested (possibly empty) end.
fn reanchor_interval(time_interval: &TimeInterval, anchor: DateTime<Utc>) -> TimeInterval {
    TimeInterval::new(
        anchor - Duration::seconds(time_interval.duration_seconds()),
        anchor,
    )
}

/// The `LocalGrid { data_area, x, y }` neighbourhood envelope as a
/// [`query::Area`] geometry filter for the local cluster query.
///
/// The bounds are the local grid factory's own footprint (reference point,
/// `data_area * 3` degrees, plus the longitude extension), so the filter covers
/// exactly the tiles the local grid endpoint is responsible for.
fn local_grid_area(local_grid: &LocalGrid) -> Area {
    let factory = local_grid.grid_factory();
    Area::from_envelope(&Envelope::new(
        factory.min_lon,
        factory.max_lon,
        factory.min_lat,
        factory.max_lat,
    ))
}

/// Shape one stored cluster: `{id, timestamp, interval_seconds, strike_count,
/// area, shape}` with `shape` as `[lon, lat]` pairs.
fn cluster_to_json(cluster: &StrikeCluster) -> Value {
    let shape: Vec<Value> = cluster
        .shape
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|(lon, lat)| json!([lon, lat]))
        .collect();
    json!({
        "id": cluster.id,
        "timestamp": cluster.timestamp.event_string(),
        "interval_seconds": cluster.interval_seconds,
        "strike_count": cluster.strike_count,
        "area": cluster.area,
        "shape": shape,
    })
}

/// `histogram.HistogramQuery.build_result`: bin the per-interval counts.
///
/// `value_count = int(minutes / bin_size)`; index = `interval +
/// value_count - 1` with Python's negative-index wrap; out-of-range indexes
/// abort the request (Python `IndexError`).
pub fn build_histogram(
    rows: &[Row],
    minutes: i64,
    bin_size: i64,
) -> Result<Vec<Value>, ServiceError> {
    let value_count = (minutes / bin_size) as usize;
    let mut result: Vec<Value> = vec![json!(0); value_count];

    for row in rows {
        let interval = row
            .get_i64(0)
            .ok_or(ServiceError::MissingColumn("interval"))?;
        let count = row.get_i64(1).ok_or(ServiceError::MissingColumn("count"))?;
        let mut index = interval + value_count as i64 - 1;
        if index < 0 {
            index = index.rem_euclid(value_count as i64);
        }
        if index < 0 || index >= value_count as i64 {
            return Err(ServiceError::HistogramIndex(interval));
        }
        result[index as usize] = json!(count);
    }

    Ok(result)
}

/// Shape the grid rows (`db.grid_result.build_grid_result` for region grids,
/// `GlobalStrikeGridQuery.build_result` for global grids).
///
/// The strike age is `-int((end_time - timestamp).total_seconds())` with the
/// *total* seconds (no modulo-86400 wrapping), truncated toward zero.
fn build_grid_rows(rows: &[Row], grid: &Grid, end_time: DateTime<Utc>, global: bool) -> Vec<Value> {
    let x_bin_count = grid.x_bin_count();
    let y_bin_count = grid.y_bin_count();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let rx = row.get_i64(0).unwrap_or(0);
        let ry = row.get_i64(1).unwrap_or(0);
        let count = row.get_i64(2).unwrap_or(0);
        let timestamp = row.get_timestamp(3).unwrap_or(end_time);
        let age = -((end_time - timestamp).num_seconds());
        if global {
            out.push(json!([rx, -ry - 1, count, age]));
        } else if (0..x_bin_count).contains(&rx) && (1..=y_bin_count).contains(&ry) {
            out.push(json!([rx, y_bin_count - ry, count, age]));
        }
    }
    out
}

/// The fill percentage of a built grid response: the number of populated
/// raster cells (`r`) divided by the number of available cells (`xc * yc`),
/// scaled to `0..=100`.  `None` when the response is not a grid object, lacks
/// the required fields, or has no available cells.
fn grid_fill_percent(response: &Value) -> Option<f64> {
    let grid = response.as_object()?;
    let filled = grid.get("r")?.as_array()?.len() as f64;
    let available = grid.get("xc")?.as_i64()? as f64 * grid.get("yc")?.as_i64()? as f64;
    if available <= 0.0 {
        return None;
    }
    Some(filled / available * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::Value as DBValue;
    use crate::mock::MockExecutor;
    use spec_link::verifies;

    fn ts(secs: i64) -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(secs, 0).unwrap()
    }

    fn fixed_now() -> DateTime<Utc> {
        ts(1_700_000_000)
    }

    #[test]
    fn cluster_interval_truncates_now_to_the_minute() {
        // `fixed_now` is at second 20 of its minute.
        let now = fixed_now();
        assert_eq!(now.timestamp() % 60, 20);
        let interval = create_cluster_time_interval_at(10, 0, now);
        assert_eq!(interval.end, ts(now.timestamp() - 20));
        assert_eq!(interval.start, ts(now.timestamp() - 20 - 600));
        assert_eq!(interval.duration_seconds(), 600);
    }

    #[test]
    fn cluster_interval_applies_offset_after_truncation() {
        let now = fixed_now();
        let interval = create_cluster_time_interval_at(10, -5, now);
        assert_eq!(interval.end, ts(now.timestamp() - 20 - 300));
    }

    fn req_with(client: &str) -> Request {
        Request {
            user_agent: Some("bo-android-190".to_string()),
            client_ip: Some(client.to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        }
    }

    /// Test shim for the removed `is_forbidden` (now `forbidden_reason`).
    fn is_forbidden(
        service: &Service,
        request: &Request,
        client: Option<&str>,
        client_kind: Option<UserAgentClient>,
        grid_base_length: i64,
        min_grid_base_length: i64,
    ) -> bool {
        service
            .forbidden_reason(
                request,
                client,
                client_kind,
                grid_base_length,
                min_grid_base_length,
            )
            .is_some()
    }

    #[test]
    fn check_counts_monotonically() {
        let service = Service::new(Arc::new(MockExecutor::new()));
        assert_eq!(service.check(), json!({"count": 1}));
        assert_eq!(service.check(), json!({"count": 2}));
        assert_eq!(service.check(), json!({"count": 3}));
    }

    #[test]
    fn get_strikes_is_blocked() {
        let service = Service::new(Arc::new(MockExecutor::new()));
        assert_eq!(
            service.get_strikes(&req_with("1.2.3.4"), &json!(60), &json!(0)),
            None
        );
        // invalid arguments also produce None
        assert_eq!(
            service.get_strikes(&req_with("1.2.3.4"), &json!("x"), &json!(0)),
            None
        );
    }

    #[verifies(
        "client-user-agent/versioned-ios-user-agent-is-allowed",
        "client-user-agent/existing-android-clients-keep-working",
        "client-user-agent/bare-ios-user-agent-is-blocked",
        "client-user-agent/unknown-user-agents-stay-blocked",
        "client-user-agent/malformed-ios-user-agents-stay-blocked"
    )]
    #[test]
    fn user_agent_client_parsing() {
        let mut base = Request {
            user_agent: None,
            client_ip: Some("1.2.3.4".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        };
        assert_eq!(base.user_agent_client(), None);
        // Bare and malformed clients (Android and iOS) are all unknown.
        for ua in [
            "bo-android-0",
            "bo-android--5",
            "bo-android-abc",
            "bo-android",
            "bo-android-",
            "bo-ios-0",
            "bo-ios--5",
            "bo-ios-abc",
            "bo-ios",
            "bo-ios-",
            "bo_android_150",
            "BO-ANDROID-150",
            "BO-IOS-42",
            "python-requests/2.32",
            "Mozilla/5.0 (Linux; Android 13)",
        ] {
            base.user_agent = Some(ua.to_string());
            assert_eq!(base.user_agent_client(), None, "user agent {ua:?}");
        }
        for (ua, client) in [
            ("bo-android-190", UserAgentClient::Android(190)),
            ("bo-android-1", UserAgentClient::Android(1)),
            ("bo-android-178", UserAgentClient::Android(178)),
            ("bo-ios-42", UserAgentClient::Ios(42)),
            ("bo-ios-1", UserAgentClient::Ios(1)),
        ] {
            base.user_agent = Some(ua.to_string());
            assert_eq!(base.user_agent_client(), Some(client), "user agent {ua:?}");
            assert_eq!(
                base.user_agent_client().unwrap().version(),
                client.version()
            );
        }
        // Only the first whitespace-separated word is significant.
        base.user_agent = Some("bo-ios-42 extra".to_string());
        assert_eq!(base.user_agent_client(), Some(UserAgentClient::Ios(42)));
        base.user_agent = Some("bo-android-190 more".to_string());
        assert_eq!(
            base.user_agent_client(),
            Some(UserAgentClient::Android(190))
        );
    }

    #[test]
    fn request_client_uses_forwarded_for_first() {
        let req = Request {
            x_forwarded_for: Some(" 203.0.113.7, 10.0.0.1 ".to_string()),
            client_ip: Some("10.0.0.9".to_string()),
            ..Default::default()
        };
        assert_eq!(req.request_client(), Some("203.0.113.7".to_string()));
        let req = Request {
            x_forwarded_for: Some(String::new()),
            client_ip: Some("10.0.0.9".to_string()),
            ..Default::default()
        };
        assert_eq!(req.request_client(), Some("10.0.0.9".to_string()));
    }

    #[verifies(
        "client-user-agent/old-android-client-is-downgraded",
        "client-user-agent/ios-client-keeps-its-accept-encoding"
    )]
    #[test]
    fn fix_bad_accept_header_only_for_old_clients() {
        let mut req = Request {
            user_agent: Some("bo-android-177".to_string()),
            ..Default::default()
        };
        assert!(req.fix_bad_accept_header());
        assert!(req.accept_encoding_removed);

        let mut req = Request {
            user_agent: Some("bo-android-178".to_string()),
            ..Default::default()
        };
        assert!(!req.fix_bad_accept_header());

        let mut req = Request {
            user_agent: Some("bo-android-abc".to_string()),
            ..Default::default()
        };
        assert!(!req.fix_bad_accept_header());

        // The downgrade is Android-only: an iOS client keeps its header even
        // when its version is within the Android compatibility range.
        let mut req = Request {
            user_agent: Some("bo-ios-177".to_string()),
            ..Default::default()
        };
        assert!(!req.fix_bad_accept_header());
        assert!(!req.accept_encoding_removed);
    }

    /// The compression policy: `gzip` must be advertised, and an old Android
    /// client's stripped header must win over the raw value
    /// (`Renderer.handle_compression` + `fix_bad_accept_header`).
    #[verifies("client-user-agent/old-android-client-is-downgraded")]
    #[test]
    fn accepts_gzip_matches_accept_encoding_and_client_version() {
        let gzip = Request {
            accept_encoding: Some("gzip".to_string()),
            ..Default::default()
        };
        assert!(gzip.accepts_gzip());

        let gzip_mixed = Request {
            accept_encoding: Some("deflate, GZIP".to_string()),
            ..Default::default()
        };
        assert!(gzip_mixed.accepts_gzip());

        // `txjsonrpc_ng` only splits on commas (no q-value parsing), so a
        // quality parameter does not match a bare `gzip` token.
        let gzip_with_qvalue = Request {
            accept_encoding: Some("gzip;q=0.5".to_string()),
            ..Default::default()
        };
        assert!(!gzip_with_qvalue.accepts_gzip());

        let identity = Request {
            accept_encoding: Some("identity".to_string()),
            ..Default::default()
        };
        assert!(!identity.accepts_gzip());

        let missing = Request::default();
        assert!(!missing.accepts_gzip());

        // An old client is downgraded: even with `Accept-Encoding: gzip` the
        // header is treated as removed after `fix_bad_accept_header`.
        let mut old_client = Request {
            user_agent: Some("bo-android-177".to_string()),
            accept_encoding: Some("gzip".to_string()),
            ..Default::default()
        };
        assert!(old_client.fix_bad_accept_header());
        assert!(!old_client.accepts_gzip());

        // A new client keeps it.
        let new_client = Request {
            user_agent: Some("bo-android-178".to_string()),
            accept_encoding: Some("gzip".to_string()),
            ..Default::default()
        };
        assert!(new_client.accepts_gzip());

        // An iOS client is never downgraded, even at a version the Android
        // compatibility rule would strip.
        let ios_client = Request {
            user_agent: Some("bo-ios-177".to_string()),
            accept_encoding: Some("gzip".to_string()),
            ..Default::default()
        };
        assert!(ios_client.accepts_gzip());
    }

    #[verifies("client-user-agent/unknown-user-agents-stay-blocked")]
    #[verifies("rpc-parameters/values-below-the-minimum-or-outside-the-set-are-blocked")]
    #[test]
    fn forbidden_rules_are_checked() {
        let mut forbidden = HashSet::new();
        forbidden.insert("1.2.3.4".to_string());
        let service = Service::with_parts(
            Arc::new(MockExecutor::new()),
            ServiceCache::new(),
            crate::metrics::NoopMetrics,
            forbidden,
        );
        let blocked_ip = Request {
            user_agent: Some("bo-android-190".to_string()),
            client_ip: Some("1.2.3.4".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        };
        assert!(is_forbidden(
            &service,
            &blocked_ip,
            Some("1.2.3.4"),
            Some(UserAgentClient::Android(190)),
            10_000,
            MIN_GRID_BASE_LENGTH
        ));

        let bad_ua = Request {
            user_agent: Some("Mozilla/5.0".to_string()),
            client_ip: Some("5.6.7.8".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        };
        assert!(is_forbidden(
            &service,
            &bad_ua,
            Some("5.6.7.8"),
            None,
            10_000,
            MIN_GRID_BASE_LENGTH
        ));

        let bad_content_type = Request {
            user_agent: Some("bo-android-190".to_string()),
            client_ip: Some("5.6.7.8".to_string()),
            content_type: Some("application/json".to_string()),
            ..Default::default()
        };
        assert!(is_forbidden(
            &service,
            &bad_content_type,
            Some("5.6.7.8"),
            Some(UserAgentClient::Android(190)),
            10_000,
            MIN_GRID_BASE_LENGTH
        ));

        let referer = Request {
            user_agent: Some("bo-android-190".to_string()),
            client_ip: Some("5.6.7.8".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            referer: Some("http://example.com".to_string()),
            ..Default::default()
        };
        assert!(is_forbidden(
            &service,
            &referer,
            Some("5.6.7.8"),
            Some(UserAgentClient::Android(190)),
            10_000,
            MIN_GRID_BASE_LENGTH
        ));

        let low_baseline = Request {
            user_agent: Some("bo-android-190".to_string()),
            client_ip: Some("5.6.7.8".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        };
        assert!(is_forbidden(
            &service,
            &low_baseline,
            Some("5.6.7.8"),
            Some(UserAgentClient::Android(190)),
            1000,
            MIN_GRID_BASE_LENGTH
        ));
        // unsupported size in the valid set
        assert!(is_forbidden(
            &service,
            &low_baseline,
            Some("5.6.7.8"),
            Some(UserAgentClient::Android(190)),
            20_000,
            MIN_GRID_BASE_LENGTH
        ));
        // a valid request is not forbidden
        let valid = Request {
            user_agent: Some("bo-android-190".to_string()),
            client_ip: Some("5.6.7.8".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        };
        assert!(!is_forbidden(
            &service,
            &valid,
            Some("5.6.7.8"),
            Some(UserAgentClient::Android(190)),
            10_000,
            MIN_GRID_BASE_LENGTH
        ));

        // A versioned iOS client is accepted by the same check.
        let ios = Request {
            user_agent: Some("bo-ios-42".to_string()),
            client_ip: Some("5.6.7.8".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        };
        assert!(!is_forbidden(
            &service,
            &ios,
            Some("5.6.7.8"),
            Some(UserAgentClient::Ios(42)),
            10_000,
            MIN_GRID_BASE_LENGTH
        ));
        // Bare `bo-ios` stays forbidden.
        let bare_ios = Request {
            user_agent: Some("bo-ios".to_string()),
            client_ip: Some("5.6.7.8".to_string()),
            content_type: Some(JSON_CONTENT_TYPE.to_string()),
            ..Default::default()
        };
        assert!(is_forbidden(
            &service,
            &bare_ios,
            Some("5.6.7.8"),
            None,
            10_000,
            MIN_GRID_BASE_LENGTH
        ));
    }

    #[verifies("rpc-parameters/numbers-integer-strings-and-booleans-are-converted")]
    #[test]
    fn to_int_coercion_matches_python() {
        assert_eq!(to_int(&json!(190)), Some(190));
        assert_eq!(to_int(&json!(1.7)), Some(1));
        assert_eq!(to_int(&json!(-1.7)), Some(-1));
        assert_eq!(to_int(&json!("12")), Some(12));
        assert_eq!(to_int(&json!(" 12 ")), Some(12));
        assert_eq!(to_int(&json!("12.5")), None);
        assert_eq!(to_int(&json!(true)), Some(1));
        assert_eq!(to_int(&json!(false)), Some(0));
        assert_eq!(to_int(&Value::Null), None);
        assert_eq!(to_int(&json!([1])), None);
    }

    #[verifies("rpc-parameters/out-of-range-windows-are-clamped")]
    #[test]
    fn minute_constraints_enforce() {
        let constraints = TimeConstraint::new(DEFAULT_MINUTE_LENGTH, MAX_MINUTES_PER_DAY);
        // 0 -> default, negative offsets clamped to -1440+ml
        assert_eq!(constraints.enforce(0, 0), (60, 0));
        assert_eq!(constraints.enforce(30, -10000), (30, -1410));
        assert_eq!(constraints.enforce(2000, 500), (1440, 0));
        assert_eq!(constraints.enforce(60, -5), (60, -5));
    }

    #[test]
    fn grid_rows_are_shaped_per_dialect() {
        let grid = Grid::new(-25.0, 27.0, 50.0, 72.0, 0.14, 0.08);
        let end = ts(1_700_000_000);
        let rows = vec![
            Row::new(vec![
                DBValue::Int(0),
                DBValue::Int(1),
                DBValue::Int(4),
                DBValue::Timestamp(ts(1_699_999_500)),
            ]),
            // out-of-range for a region grid: rx negative
            Row::new(vec![
                DBValue::Int(-1),
                DBValue::Int(1),
                DBValue::Int(9),
                DBValue::Timestamp(ts(1_699_999_500)),
            ]),
        ];
        let region_rows = build_grid_rows(&rows, &grid, end, false);
        // filter keeps only the in-range cell; y flipped to y_bin_count - ry
        assert_eq!(region_rows, vec![json!([0, 274, 4, -500])]);
        let global_rows = build_grid_rows(&rows, &grid, end, true);
        assert_eq!(
            global_rows,
            vec![json!([0, -2, 4, -500]), json!([-1, -2, 9, -500])]
        );
    }

    #[test]
    fn grid_fill_percent_is_filled_over_available() {
        // 2 filled cells out of 10 * 20 = 200 -> 1.0 %.
        let response = json!({"r": [[0, 1, 4, -5], [2, 3, 1, -5]], "xc": 10, "yc": 20});
        assert_eq!(grid_fill_percent(&response), Some(1.0));
        // A full matrix -> 100 %.
        assert_eq!(
            grid_fill_percent(&json!({"r": [[0, 1, 1, 0]], "xc": 1, "yc": 1})),
            Some(100.0)
        );
        // Non-grid / empty / no-available responses yield `None`.
        assert_eq!(grid_fill_percent(&json!({})), None);
        assert_eq!(grid_fill_percent(&json!({"r": [], "xc": 0, "yc": 0})), None);
    }

    #[test]
    fn histogram_bins_counts() {
        let rows = vec![
            Row::new(vec![DBValue::Int(-2), DBValue::Int(1)]),
            Row::new(vec![DBValue::Int(0), DBValue::Int(7)]),
        ];
        // value_count = 15 / 5 = 3; interval -2 -> index 0, interval 0 -> index 2
        let h = build_histogram(&rows, 15, 5).unwrap();
        assert_eq!(h, vec![json!(1), json!(0), json!(7)]);
    }

    #[test]
    fn histogram_out_of_range_is_an_error() {
        let rows = vec![Row::new(vec![DBValue::Int(5), DBValue::Int(1)])];
        assert!(matches!(
            build_histogram(&rows, 15, 5),
            Err(ServiceError::HistogramIndex(5))
        ));
    }

    #[test]
    fn strikes_grid_response_is_built_with_all_keys() {
        let grid = Grid::new(
            -25.0,
            27.0,
            50.0,
            72.0,
            0.14017221762500753,
            0.08865376938211966,
        );
        let interval = create_time_interval_at(30, 0, fixed_now());
        let response = Service::<crate::metrics::NoopMetrics>::build_grid_response(
            vec![json!([0, 1, 4, -500])],
            vec![json!(0), json!(0), json!(0), json!(0), json!(0), json!(1)],
            &grid,
            &interval,
        );
        let obj = response.as_object().unwrap();
        let keys: Vec<&String> = obj.keys().collect();
        assert_eq!(
            keys,
            vec!["r", "xd", "yd", "x0", "y1", "xc", "yc", "t", "dt", "h"]
        );
        assert_eq!(obj["xd"].as_f64().unwrap(), 0.140172);
        assert_eq!(obj["yd"].as_f64().unwrap(), 0.088654);
        assert_eq!(obj["x0"].as_f64().unwrap(), -25.0);
        assert_eq!(obj["y1"].as_f64().unwrap(), 72.0887);
        assert_eq!(obj["xc"].as_i64().unwrap(), 371);
        assert_eq!(obj["yc"].as_i64().unwrap(), 249);
        assert_eq!(obj["t"].as_str().unwrap(), "20231114T22:13:20");
        assert_eq!(obj["dt"].as_i64().unwrap(), 1800);
    }

    #[tokio::test]
    async fn jsonrpc_get_strikes_grid_serves_cached_and_reports_ratio() {
        let mut mock = MockExecutor::new();
        // region 1 grid row within range
        mock.add_rows(
            "TRUNC((ST_X",
            vec![Row::new(vec![
                DBValue::Int(0),
                DBValue::Int(1),
                DBValue::Int(4),
                DBValue::Timestamp(ts(1_699_999_500)),
            ])],
        );
        mock.add_rows("-extract( epoch", vec![]);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new());
        let mut req = req_with("5.6.7.8");

        let _response = service
            .jsonrpc_get_strikes_grid(
                &mut req,
                &json!(30),
                &json!(10_000),
                &json!(0),
                &json!(1),
                &json!(0),
            )
            .await;
        let _response = service
            .jsonrpc_get_strikes_grid(
                &mut req,
                &json!(30),
                &json!(10_000),
                &json!(0),
                &json!(1),
                &json!(0),
            )
            .await;
        // second call hits the cache: second query count is 1, ratio 0.5
        assert_eq!(service.cache().strikes(0).get_size(), 1);
        assert!((service.cache().strikes(0).get_ratio() - 0.5).abs() < 1e-9);
        // metrics recorded after each call: the grid-query counter, the
        // histogram of the (30-minute) grid query, the total timing of the
        // cache-miss producer, then the three strikes-grid lines.
        let recorded = service.metrics.lines();
        assert_eq!(
            recorded,
            vec![
                "strikes_grid_query.count:1|c".to_string(),
                "histogram.query.count:1|c".to_string(),
                "histogram.cache_hits:0|g".to_string(),
                "histogram.size:1|g".to_string(),
                "strikes_grid.total:1|ms".to_string(),
                "strikes_grid.total_count:1|c".to_string(),
                "strikes_grid.total_count.1:1|c".to_string(),
                "strikes_grid.cache_hits:0|g".to_string(),
                "strikes_grid.total_count:1|c".to_string(),
                "strikes_grid.total_count.1:1|c".to_string(),
                "strikes_grid.cache_hits:0.5|g".to_string(),
            ]
        );
    }

    fn usage_log_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bo-svc-usage-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read_servicelog(dir: &std::path::Path, day: &str) -> String {
        std::fs::read_to_string(dir.join(format!("servicelog_{day}"))).unwrap_or_default()
    }

    fn today() -> String {
        crate::service_log::entry_day(crate::service_log::epoch_microseconds(Utc::now()))
    }

    /// Recording a region-grid request must not change the response and must
    /// write the Python servicelog row (pre-clamp baselength, clamped region).
    #[verifies(
        "client-user-agent/existing-android-clients-keep-working",
        "client-user-agent/android-client-is-logged-as-a-with-its-version",
        "servicelog/grid-request-is-logged-with-g"
    )]
    #[tokio::test]
    async fn jsonrpc_get_strikes_grid_records_usage_entry() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "TRUNC((ST_X",
            vec![Row::new(vec![
                DBValue::Int(0),
                DBValue::Int(1),
                DBValue::Int(4),
                DBValue::Timestamp(ts(1_699_999_500)),
            ])],
        );
        mock.add_rows("-extract( epoch", vec![]);
        let log_dir = usage_log_dir("region");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);

        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new())
                .with_service_log(tx);
        let mut req = req_with("5.6.7.8");

        let response = service
            .jsonrpc_get_strikes_grid(
                &mut req,
                &json!(30),
                &json!(10_000),
                &json!(0),
                &json!(1),
                &json!(0),
            )
            .await
            .unwrap();
        // The response is unaffected by recording (still the grid object).
        assert!(response.get("r").is_some());
        // Expected fill percentage for the recorded row.
        let obj = response.as_object().unwrap();
        let xc = obj["xc"].as_i64().unwrap() as f64;
        let yc = obj["yc"].as_i64().unwrap() as f64;
        let filled = obj["r"].as_array().unwrap().len() as f64;
        let expected_fill = crate::round::py_format_fixed(filled / (xc * yc) * 100.0, 3);

        // Drop the service (releasing the sender) and join the consumer.
        drop(service);
        consumer.shutdown();

        let lines: Vec<String> = read_servicelog(&log_dir, &today())
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(lines.len(), 1);
        // City padding is made of tabs, so a naive split yields empty
        // segments; ignore them to recover the 15 logical fields.
        let logical: Vec<&str> = lines[0].split('\t').filter(|s| !s.is_empty()).collect();
        assert_eq!(logical.len(), 15);
        // Field 1 is the UTC wall-clock time of day, `HH:MM:SS.nnn`.
        let timestamp = logical[0];
        assert_eq!(timestamp.len(), 12, "got {timestamp}");
        assert_eq!(timestamp.as_bytes()[2], b':');
        assert_eq!(timestamp.as_bytes()[5], b':');
        assert_eq!(timestamp.as_bytes()[8], b'.');
        let (hms, millis) = timestamp.split_once('.').expect("millisecond part");
        assert!(
            hms.parse::<chrono::NaiveTime>().is_ok(),
            "invalid time: {hms}"
        );
        assert_eq!(millis.len(), 3, "got {millis}");
        assert!(millis.chars().all(|c| c.is_ascii_digit()), "got {millis}");
        assert_eq!(logical[1], "-"); // country (no geoip db)
        assert_eq!(logical[2], "-"); // city
        assert_eq!(logical[3], "A"); // platform (bo-android user agent)
        assert_eq!(logical[4], "190"); // user agent version
        assert_eq!(logical[5], "G"); // query type
        assert_eq!(logical[7], "30"); // minute_length
        assert_eq!(logical[8], "10000"); // pre-clamp grid_baselength
        assert_eq!(logical[9], "1"); // region
                                     // The fill is `filled / (xc * yc) * 100` with three decimals.
        assert_eq!(logical[14], expected_fill);
        // The raw client IP is never written.
        assert!(!lines[0].contains("5.6.7.8"));

        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// A local-grid request writes the 14-field row with region `-1` and the
    /// local x/y/data_area values.
    #[tokio::test]
    async fn jsonrpc_get_local_strikes_grid_records_usage_entry() {
        let mut mock = MockExecutor::new();
        mock.add_rows("TRUNC((ST_X", vec![]);
        mock.add_rows("-extract( epoch", vec![]);
        let log_dir = usage_log_dir("local");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new())
                .with_service_log(tx);
        let mut req = req_with("5.6.7.8");

        let _ = service
            .jsonrpc_get_local_strikes_grid(
                &mut req,
                &json!(101),
                &json!(202),
                &json!(10_000),
                &json!(30),
                &json!(0),
                &json!(0),
                &json!(5),
            )
            .await
            .unwrap();

        drop(service);
        consumer.shutdown();
        let content = read_servicelog(&log_dir, &today());
        let line = content.lines().next().unwrap();
        let logical: Vec<&str> = line.split('\t').filter(|s| !s.is_empty()).collect();
        assert_eq!(logical.len(), 15);
        assert_eq!(logical[5], "G"); // query type
        assert_eq!(logical[9], "-1"); // region -1 for local
        assert_eq!(logical[11], "101"); // local x
        assert_eq!(logical[12], "202"); // local y
        assert_eq!(logical[13], "5"); // local data_area
        assert_eq!(logical[14], "0.000"); // no filled cells
                                          // The raw client IP is never written.
        assert!(!line.contains("5.6.7.8"));

        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// A global-grid request writes region `0`.
    #[tokio::test]
    async fn jsonrpc_get_global_strikes_grid_records_usage_entry() {
        let mut mock = MockExecutor::new();
        mock.add_rows("ROUND((ST_X", vec![]);
        mock.add_rows("-extract( epoch", vec![]);
        let log_dir = usage_log_dir("global");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new())
                .with_service_log(tx);
        let mut req = req_with("5.6.7.8");

        let _ = service
            .jsonrpc_get_global_strikes_grid(
                &mut req,
                &json!(30),
                &json!(25_000),
                &json!(0),
                &json!(0),
            )
            .await
            .unwrap();

        drop(service);
        consumer.shutdown();
        let content = read_servicelog(&log_dir, &today());
        let logical: Vec<&str> = content
            .lines()
            .next()
            .unwrap()
            .split('\t')
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(logical.len(), 15);
        assert_eq!(logical[5], "G"); // query type
        assert_eq!(logical[9], "0"); // region 0 for global
        assert_eq!(logical[14], "0.000"); // no filled cells

        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// A global cluster request is recorded with query type `C`,
    /// `minute_length = interval_count * 10`, `region = 0` and `-` for the
    /// grid-only fields.
    #[verifies(
        "servicelog/global-cluster-request-is-logged-with-c",
        "servicelog/successful-global-cluster-request-is-recorded",
        "servicelog/global-cluster-row-records-interval-count-10-as-minute-length"
    )]
    #[tokio::test]
    async fn jsonrpc_get_global_clusters_records_usage_entry() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "SELECT \"timestamp\" FROM strike_clusters",
            vec![Row::new(vec![DBValue::Timestamp(ts(1_700_000_000))])],
        );
        mock.add_rows(
            "FROM strike_clusters",
            vec![cluster_row(42, ts(1_700_000_000))],
        );
        let log_dir = usage_log_dir("global-cluster");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new())
                .with_service_log(tx);
        let mut req = req_with("5.6.7.8");

        let response = service
            .jsonrpc_get_global_clusters(&mut req, &json!(60), &json!(0), &json!(6))
            .await
            .unwrap();
        assert!(response.get("clusters").is_some());

        drop(service);
        consumer.shutdown();
        let content = read_servicelog(&log_dir, &today());
        let line = content.lines().next().unwrap();
        let logical: Vec<&str> = line.split('\t').filter(|s| !s.is_empty()).collect();
        assert_eq!(logical.len(), 15);
        assert_eq!(logical[3], "A"); // platform
        assert_eq!(logical[4], "190"); // version
        assert_eq!(logical[5], "C"); // query type
        assert_eq!(logical[6], "0"); // minute_offset
        assert_eq!(logical[7], "60"); // minute_length = interval_count * 10
        assert_eq!(logical[8], "-"); // grid_baselength
        assert_eq!(logical[9], "0"); // region 0 for global
        assert_eq!(logical[10], "-"); // count_threshold
        assert_eq!(logical[11], "-"); // x
        assert_eq!(logical[12], "-"); // y
        assert_eq!(logical[13], "-"); // data_area
        assert_eq!(logical[14], "-"); // fill
        assert!(!line.contains("5.6.7.8"));

        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// A local cluster request is recorded with query type `C`, `region = -1`
    /// and the request's `x`/`y`/`data_area`.
    #[verifies(
        "servicelog/local-cluster-request-is-logged-with-c",
        "servicelog/successful-local-cluster-request-is-recorded"
    )]
    #[tokio::test]
    async fn jsonrpc_get_local_clusters_records_usage_entry() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "SELECT \"timestamp\" FROM strike_clusters",
            vec![Row::new(vec![DBValue::Timestamp(ts(1_700_000_000))])],
        );
        mock.add_rows(
            "FROM strike_clusters",
            vec![cluster_row(1, ts(1_700_000_000))],
        );
        let log_dir = usage_log_dir("local-cluster");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new())
                .with_service_log(tx);
        let mut req = req_with("5.6.7.8");

        let response = service
            .jsonrpc_get_local_clusters(
                &mut req,
                &json!(101),
                &json!(202),
                &json!(60),
                &json!(0),
                &json!(5),
                &json!(2),
            )
            .await
            .unwrap();
        assert!(response.get("clusters").is_some());

        drop(service);
        consumer.shutdown();
        let content = read_servicelog(&log_dir, &today());
        let line = content.lines().next().unwrap();
        let logical: Vec<&str> = line.split('\t').filter(|s| !s.is_empty()).collect();
        assert_eq!(logical.len(), 15);
        assert_eq!(logical[5], "C"); // query type
        assert_eq!(logical[7], "20"); // minute_length = interval_count * 10
        assert_eq!(logical[8], "-"); // grid_baselength
        assert_eq!(logical[9], "-1"); // region -1 for local
        assert_eq!(logical[10], "-"); // count_threshold
        assert_eq!(logical[11], "101"); // x
        assert_eq!(logical[12], "202"); // y
        assert_eq!(logical[13], "5"); // data_area
        assert_eq!(logical[14], "-"); // fill
        assert!(!line.contains("5.6.7.8"));

        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// A blocked cluster request is not recorded.
    #[verifies("servicelog/blocked-cluster-request-is-not-recorded")]
    #[tokio::test]
    async fn blocked_cluster_requests_are_not_recorded() {
        let log_dir = usage_log_dir("blocked-cluster");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> = Service::with_parts(
            Arc::new(MockExecutor::new()),
            ServiceCache::new(),
            metrics,
            HashSet::new(),
        )
        .with_service_log(tx);
        // No user agent -> forbidden.
        let mut req = Request::default();
        let response = service
            .jsonrpc_get_global_clusters(&mut req, &json!(60), &json!(0), &json!(1))
            .await
            .unwrap();
        assert_eq!(response, json!({}));
        drop(service);
        consumer.shutdown();
        let entries: Vec<_> = std::fs::read_dir(&log_dir).unwrap().flatten().collect();
        assert!(entries.is_empty(), "no servicelog file expected");
        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// Every client block reason (user agent, IP, content type, referer) keeps
    /// both cluster endpoints out of the servicelog.  A final allowed request
    /// proves the usage log was live, so its row must be the only one written.
    #[verifies("servicelog/blocked-cluster-request-is-not-recorded")]
    #[tokio::test]
    async fn cluster_requests_blocked_for_any_reason_are_not_recorded() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "SELECT \"timestamp\" FROM strike_clusters",
            vec![Row::new(vec![DBValue::Timestamp(ts(1_700_000_000))])],
        );
        mock.add_rows(
            "FROM strike_clusters",
            vec![cluster_row(42, ts(1_700_000_000))],
        );
        let log_dir = usage_log_dir("blocked-cluster-reasons");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);
        let mut forbidden_ips = HashSet::new();
        forbidden_ips.insert("1.2.3.4".to_string());
        let service: Service<crate::metrics::RecordingMetrics> = Service::with_parts(
            Arc::new(mock),
            ServiceCache::new(),
            crate::metrics::RecordingMetrics::new(),
            forbidden_ips,
        )
        .with_service_log(tx);

        let blocked = [
            (
                "invalid user agent",
                Request {
                    user_agent: Some("Mozilla/5.0".to_string()),
                    ..req_with("5.6.7.8")
                },
            ),
            ("blocked ip", req_with("1.2.3.4")),
            (
                "bad content type",
                Request {
                    content_type: Some("application/json".to_string()),
                    ..req_with("5.6.7.8")
                },
            ),
            (
                "referer",
                Request {
                    referer: Some("http://example.com".to_string()),
                    ..req_with("5.6.7.8")
                },
            ),
        ];
        for (reason, request) in blocked {
            let mut req = request.clone();
            let response = service
                .jsonrpc_get_global_clusters(&mut req, &json!(60), &json!(0), &json!(1))
                .await
                .unwrap();
            assert_eq!(response, json!({}), "global clusters, {reason}");
            // The intended rule fired, not an unrelated one.
            let blocked_reason = req.blocked_reason.unwrap_or_default();
            assert!(blocked_reason.starts_with(reason), "got {blocked_reason:?}");

            let mut req = request;
            let response = service
                .jsonrpc_get_local_clusters(
                    &mut req,
                    &json!(101),
                    &json!(202),
                    &json!(60),
                    &json!(0),
                    &json!(5),
                    &json!(1),
                )
                .await
                .unwrap();
            assert_eq!(response, json!({}), "local clusters, {reason}");
            let blocked_reason = req.blocked_reason.unwrap_or_default();
            assert!(blocked_reason.starts_with(reason), "got {blocked_reason:?}");
        }

        let mut allowed = req_with("5.6.7.8");
        let response = service
            .jsonrpc_get_global_clusters(&mut allowed, &json!(60), &json!(0), &json!(1))
            .await
            .unwrap();
        assert!(response.get("clusters").is_some());

        drop(service);
        consumer.shutdown();
        let content = read_servicelog(&log_dir, &today());
        assert_eq!(
            content.lines().count(),
            1,
            "only the allowed request is recorded: {content:?}"
        );
        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// A blocked request is not recorded (`base.py` returns before the append).
    #[tokio::test]
    async fn blocked_requests_are_not_recorded() {
        let log_dir = usage_log_dir("blocked");
        let (tx, consumer) = crate::service_log::spawn(log_dir.clone(), None, None);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> = Service::with_parts(
            Arc::new(MockExecutor::new()),
            ServiceCache::new(),
            metrics,
            HashSet::new(),
        )
        .with_service_log(tx);
        // No user agent -> forbidden.
        let mut req = Request::default();
        let _ = service
            .jsonrpc_get_strikes_grid(
                &mut req,
                &json!(60),
                &json!(10_000),
                &json!(0),
                &json!(1),
                &json!(0),
            )
            .await
            .unwrap();
        drop(service);
        consumer.shutdown();
        // No servicelog file is created for a blocked request.
        let entries: Vec<_> = std::fs::read_dir(&log_dir).unwrap().flatten().collect();
        assert!(entries.is_empty(), "no servicelog file expected");
        let _ = std::fs::remove_dir_all(&log_dir);
    }

    /// Requests succeed with usage logging disabled (no consumer, no queue).
    #[tokio::test]
    async fn requests_succeed_without_usage_logging() {
        let mut mock = MockExecutor::new();
        mock.add_rows("TRUNC((ST_X", vec![]);
        mock.add_rows("-extract( epoch", vec![]);
        let service = Service::new(Arc::new(mock));
        let mut req = req_with("5.6.7.8");
        let response = service
            .jsonrpc_get_strikes_grid(
                &mut req,
                &json!(30),
                &json!(10_000),
                &json!(0),
                &json!(1),
                &json!(0),
            )
            .await
            .unwrap();
        assert!(response.get("r").is_some());
    }

    #[tokio::test]
    async fn jsonrpc_get_strikes_grid_blocks_by_default() {
        let service = Service::new(Arc::new(MockExecutor::new()));
        let mut req = Request::default();
        let response = service
            .jsonrpc_get_strikes_grid(
                &mut req,
                &json!(60),
                &json!(10_000),
                &json!(0),
                &json!(1),
                &json!(0),
            )
            .await;
        assert_eq!(response.unwrap(), json!({}));
    }

    #[verifies("rpc-parameters/the-global-grid-requires-at-least-25000")]
    #[tokio::test]
    async fn jsonrpc_get_global_strikes_grid_blocks_below_25000() {
        let service = Service::new(Arc::new(MockExecutor::new()));
        let mut req = req_with("5.6.7.8");
        // gbl 10000 < 25000 is forbidden for the global endpoint
        let response = service
            .jsonrpc_get_global_strikes_grid(
                &mut req,
                &json!(60),
                &json!(10_000),
                &json!(0),
                &json!(0),
            )
            .await;
        assert_eq!(response.unwrap(), json!({}));
    }

    #[verifies("rpc-parameters/the-global-grid-serves-25000")]
    #[tokio::test]
    async fn jsonrpc_get_global_strikes_grid_serves_response() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "ROUND((ST_X",
            vec![Row::new(vec![
                DBValue::Int(0),
                DBValue::Int(1),
                DBValue::Int(4),
                DBValue::Timestamp(ts(1_699_999_500)),
            ])],
        );
        mock.add_rows("-extract( epoch", vec![]);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new());
        let mut req = req_with("5.6.7.8");
        let response = service
            .jsonrpc_get_global_strikes_grid(
                &mut req,
                &json!(30),
                &json!(25_000),
                &json!(0),
                &json!(0),
            )
            .await;
        let obj = response.unwrap();
        let obj = obj.as_object().expect("grid response");
        for key in ["r", "xd", "yd", "x0", "y1", "xc", "yc", "t", "dt", "h"] {
            assert!(obj.contains_key(key), "missing key {key}");
        }
        // global rows are not filtered and use the -ry-1 y translation
        let rows = obj["r"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], json!(0));
        assert_eq!(rows[0][1], json!(-2));
        assert_eq!(rows[0][2], json!(4));
        // the global producer records the global total timing
        assert_eq!(
            service.metrics.lines(),
            vec![
                "strikes_grid_query.count:1|c".to_string(),
                "histogram.query.count:1|c".to_string(),
                "histogram.cache_hits:0|g".to_string(),
                "histogram.size:1|g".to_string(),
                "global_strikes_grid.total:1|ms".to_string(),
                "strikes_grid.total_count:1|c".to_string(),
                "global_strikes_grid.total_count:1|c".to_string(),
                "global_strikes_grid.cache_hits:0|g".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn jsonrpc_get_local_strikes_grid_serves_response() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "TRUNC((ST_X",
            vec![Row::new(vec![
                DBValue::Int(0),
                DBValue::Int(1),
                DBValue::Int(4),
                DBValue::Timestamp(ts(1_699_999_500)),
            ])],
        );
        mock.add_rows("-extract( epoch", vec![]);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(Arc::new(mock), ServiceCache::new(), metrics, HashSet::new());
        let mut req = req_with("5.6.7.8");
        let response = service
            .jsonrpc_get_local_strikes_grid(
                &mut req,
                &json!(5),
                &json!(5),
                &json!(10_000),
                &json!(30),
                &json!(0),
                &json!(0),
                &json!(5),
            )
            .await;
        let obj = response.unwrap();
        let obj = obj.as_object().expect("grid response");
        for key in ["r", "xd", "yd", "x0", "y1", "xc", "yc", "t", "dt", "h"] {
            assert!(obj.contains_key(key), "missing key {key}");
        }
        // region-filtered local rows keep the strike count
        let rows = obj["r"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][2], json!(4));
        // the local producer shares the `strikes_grid` metric name, so it
        // records `strikes_grid.total` as well.
        assert_eq!(
            service.metrics.lines(),
            vec![
                "strikes_grid_query.count:1|c".to_string(),
                "histogram.query.count:1|c".to_string(),
                "histogram.cache_hits:0|g".to_string(),
                "histogram.size:1|g".to_string(),
                "strikes_grid.total:1|ms".to_string(),
                "strikes_grid.total_count:1|c".to_string(),
                "local_strikes_grid.total_count:1|c".to_string(),
                "local_strikes_grid.data_area.5:1|c".to_string(),
                "local_strikes_grid.cache_hits:0|g".to_string(),
            ]
        );
    }

    #[verifies("rpc-parameters/a-non-integer-argument-yields-an-empty-result")]
    #[tokio::test]
    async fn jsonrpc_get_strikes_grid_invalid_params_yields_empty_object() {
        let service = Service::new(Arc::new(MockExecutor::new()));
        let mut req = req_with("5.6.7.8");
        let response = service
            .jsonrpc_get_strikes_grid(
                &mut req,
                &json!("x"),
                &json!(10_000),
                &json!(0),
                &json!(1),
                &json!(0),
            )
            .await;
        assert_eq!(response.unwrap(), json!({}));
        assert_eq!(
            req.blocked_reason.as_deref(),
            Some(r#"minute_length is not an integer: "x""#)
        );
    }

    /// The blocked reason names the first argument that does not coerce.
    #[test]
    fn uncoercible_names_the_first_failing_argument() {
        assert_eq!(
            uncoercible(&[("a", &json!(1)), ("b", &json!([1])), ("c", &json!("x"))]),
            "b is not an integer: [1]"
        );
        assert_eq!(
            uncoercible(&[("a", &json!(1))]),
            "arguments are not integers"
        );
    }

    // -- cluster methods ----------------------------------------------------

    /// A stored-cluster row (`id, timestamp, geom, strike_count`) as
    /// `StrikeClusterDb::select` reads it. `shape` is a tiny closed ring.
    fn cluster_row(id: i64, end: DateTime<Utc>) -> Row {
        let ring = vec![
            (11.0, 51.0),
            (11.1, 51.0),
            (11.1, 51.1),
            (11.0, 51.1),
            (11.0, 51.0),
        ];
        Row::new(vec![
            DBValue::Int(id),
            DBValue::Timestamp(end),
            DBValue::Bytea(crate::wkb::linestring(&ring)),
            DBValue::Int(7),
        ])
    }

    #[tokio::test]
    async fn jsonrpc_get_global_clusters_shapes_response_without_area() {
        let mut mock = MockExecutor::new();
        // The anchor lookup runs first (newest stored timestamp); then the
        // cluster select itself.
        mock.add_rows(
            "SELECT \"timestamp\" FROM strike_clusters",
            vec![Row::new(vec![DBValue::Timestamp(ts(1_700_000_000))])],
        );
        mock.add_rows(
            "FROM strike_clusters",
            vec![cluster_row(42, ts(1_700_000_000))],
        );
        let mock = Arc::new(mock);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(mock.clone(), ServiceCache::new(), metrics, HashSet::new());
        let mut req = req_with("5.6.7.8");

        let response = service
            .jsonrpc_get_global_clusters(&mut req, &json!(60), &json!(0), &json!(1))
            .await
            .unwrap();
        let obj = response.as_object().expect("cluster response");
        assert_eq!(obj["dt"].as_i64().unwrap(), 3600);
        // `t` is the anchor (the newest stored timestamp) in
        // `%Y%m%dT%H:%M:%S`, so only the format is asserted.
        let t = obj["t"].as_str().unwrap();
        assert_eq!(t.len(), 17, "got {t}");
        assert_eq!(t.as_bytes()[8], b'T');
        assert!(chrono::NaiveDateTime::parse_from_str(t, "%Y%m%dT%H:%M:%S").is_ok());
        let clusters = obj["clusters"].as_array().unwrap();
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0]["id"], json!(42));
        assert_eq!(clusters[0]["interval_seconds"], json!(3600));
        assert_eq!(clusters[0]["strike_count"], json!(7));
        assert!(clusters[0]["timestamp"]
            .as_str()
            .unwrap()
            .starts_with("2023-11-14"));
        // The shape round-trips as [lon, lat] pairs.
        assert_eq!(clusters[0]["shape"][0], json!([11.0, 51.0]));

        // Global: two queries (anchor lookup + select), no geometry filter.
        let calls = mock.calls();
        let cluster_calls: Vec<&str> = calls
            .iter()
            .map(|(sql, _)| sql.as_str())
            .filter(|sql| sql.contains("FROM strike_clusters"))
            .collect();
        assert_eq!(cluster_calls.len(), 2, "anchor lookup + select query");
        let select = calls
            .iter()
            .map(|(sql, _)| sql.as_str())
            .find(|sql| sql.contains("strike_count FROM strike_clusters"))
            .expect("select query");
        assert!(
            !select.contains("&& geog"),
            "global query must not filter by geometry"
        );
        // Two DB queries counted, plus the global cluster request metrics.
        let lines = service.metrics.lines();
        assert!(lines.contains(&"clusters_query.count:1|c".to_string()));
        assert!(lines.contains(&"clusters.total_count:1|c".to_string()));
        assert!(lines.contains(&"global_clusters.total_count:1|c".to_string()));
        assert!(lines.contains(&"global_clusters.total:1|ms".to_string()));
    }

    #[verifies("rpc-parameters/a-smaller-data-area-is-raised-to-5")]
    #[tokio::test]
    async fn jsonrpc_get_local_clusters_applies_local_area() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "SELECT \"timestamp\" FROM strike_clusters",
            vec![Row::new(vec![DBValue::Timestamp(ts(1_700_000_000))])],
        );
        mock.add_rows(
            "FROM strike_clusters",
            vec![cluster_row(1, ts(1_700_000_000))],
        );
        let mock = Arc::new(mock);
        let metrics = crate::metrics::RecordingMetrics::new();
        let service: Service<crate::metrics::RecordingMetrics> =
            Service::with_parts(mock.clone(), ServiceCache::new(), metrics, HashSet::new());
        let mut req = req_with("5.6.7.8");

        // data_area 1 is clamped up to 5.
        let response = service
            .jsonrpc_get_local_clusters(
                &mut req,
                &json!(3),
                &json!(10),
                &json!(30),
                &json!(0),
                &json!(1),
                &json!(1),
            )
            .await
            .unwrap();
        assert!(response.get("clusters").is_some());

        // The local query carries the neighbourhood envelope geometry filter.
        let calls = mock.calls();
        assert!(
            calls
                .iter()
                .any(|(sql, _)| sql.contains("FROM strike_clusters") && sql.contains("&& geog")),
            "local query must filter by the local-grid envelope: {:?}",
            calls.iter().map(|(sql, _)| sql).collect::<Vec<_>>()
        );
        let lines = service.metrics.lines();
        assert!(lines.contains(&"clusters.total_count:1|c".to_string()));
        assert!(lines.contains(&"local_clusters.total_count:1|c".to_string()));
        // data_area clamped to 5 for the metric/area.
        assert!(lines.contains(&"local_clusters.data_area.5:1|c".to_string()));
    }

    #[tokio::test]
    async fn select_clusters_snaps_anchor_to_latest_stored_timestamp() {
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "SELECT \"timestamp\" FROM strike_clusters",
            vec![Row::new(vec![DBValue::Timestamp(ts(1_700_000_000))])],
        );
        mock.add_rows(
            "FROM strike_clusters",
            vec![cluster_row(1, ts(1_700_000_000))],
        );
        let mock = Arc::new(mock);
        let service: Service<crate::metrics::NoopMetrics> = Service::with_parts(
            mock.clone(),
            ServiceCache::new(),
            crate::metrics::NoopMetrics,
            HashSet::new(),
        );
        let requested = TimeInterval::new(ts(1_700_000_100), ts(1_700_003_700));

        let (anchor, clusters) = service
            .select_clusters(&requested, 6, None, true)
            .await
            .unwrap();
        // The anchor is the stored timestamp, not the requested end.
        assert_eq!(anchor, ts(1_700_000_000));
        assert_eq!(clusters.len(), 1);
        let select = mock
            .calls()
            .into_iter()
            .find(|(sql, _)| sql.contains("strike_count FROM strike_clusters"))
            .expect("select query");
        assert_eq!(
            select.1[0],
            crate::executor::Param::Timestamp(ts(1_700_000_000))
        );
    }

    #[tokio::test]
    async fn select_clusters_keeps_requested_end_without_stored_clusters() {
        let mut mock = MockExecutor::new();
        mock.add_rows("SELECT \"timestamp\" FROM strike_clusters", vec![]);
        mock.add_rows("FROM strike_clusters", vec![]);
        let mock = Arc::new(mock);
        let service: Service<crate::metrics::NoopMetrics> = Service::with_parts(
            mock.clone(),
            ServiceCache::new(),
            crate::metrics::NoopMetrics,
            HashSet::new(),
        );
        let requested = TimeInterval::new(ts(1_700_000_100), ts(1_700_003_700));

        let (anchor, clusters) = service
            .select_clusters(&requested, 6, None, true)
            .await
            .unwrap();
        assert_eq!(anchor, requested.end);
        assert!(clusters.is_empty());
    }

    #[tokio::test]
    async fn select_clusters_does_not_snap_with_non_zero_offset() {
        // Even when a stored timestamp is available the lookup is skipped
        // (`snap_anchor = false`, i.e. `minute_offset != 0`), so the requested
        // end is used verbatim.
        let mut mock = MockExecutor::new();
        mock.add_rows(
            "FROM strike_clusters",
            vec![cluster_row(1, ts(1_700_000_000))],
        );
        let mock = Arc::new(mock);
        let service: Service<crate::metrics::NoopMetrics> = Service::with_parts(
            mock.clone(),
            ServiceCache::new(),
            crate::metrics::NoopMetrics,
            HashSet::new(),
        );
        let requested = TimeInterval::new(ts(1_700_000_100), ts(1_700_003_700));

        let (anchor, clusters) = service
            .select_clusters(&requested, 6, None, false)
            .await
            .unwrap();
        assert_eq!(anchor, requested.end);
        assert_eq!(clusters.len(), 1);
        let calls = mock.calls();
        let anchor_lookups = calls
            .iter()
            .filter(|(sql, _)| sql.contains("ORDER BY \"timestamp\" DESC LIMIT 1"))
            .count();
        assert_eq!(anchor_lookups, 0, "no anchor lookup with a non-zero offset");
        let select = calls
            .iter()
            .find(|(sql, _)| sql.contains("strike_count FROM strike_clusters"))
            .expect("select query");
        assert_eq!(
            select.1[0],
            crate::executor::Param::Timestamp(requested.end)
        );
    }

    #[verifies("servicelog/blocked-cluster-request-is-not-recorded")]
    #[tokio::test]
    async fn jsonrpc_get_local_clusters_blocks_invalid_client() {
        let service = Service::new(Arc::new(MockExecutor::new()));
        let mut req = Request::default();
        let response = service
            .jsonrpc_get_local_clusters(
                &mut req,
                &json!(1),
                &json!(1),
                &json!(60),
                &json!(0),
                &json!(5),
                &json!(1),
            )
            .await
            .unwrap();
        assert_eq!(response, json!({}));
        assert!(req.blocked_reason.is_some());
    }

    #[verifies("rpc-parameters/a-non-integer-argument-yields-an-empty-result")]
    #[tokio::test]
    async fn jsonrpc_get_clusters_invalid_params_yield_empty_object() {
        let service = Service::new(Arc::new(MockExecutor::new()));
        let mut req = req_with("5.6.7.8");
        let response = service
            .jsonrpc_get_global_clusters(&mut req, &json!("x"), &json!(0), &json!(1))
            .await
            .unwrap();
        assert_eq!(response, json!({}));
        assert_eq!(
            req.blocked_reason.as_deref(),
            Some(r#"minute_length is not an integer: "x""#)
        );
    }
}
