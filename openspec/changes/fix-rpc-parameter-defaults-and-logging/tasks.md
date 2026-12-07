# Tasks

## 1. Null optional parameters

- [x] 1.1 In `src/jsonrpc.rs`, make `resolve_args` fill the default for an optional argument that is present as `null`, and pass required ones through. Add `null_optional_params_get_their_defaults` with `#[verifies("rpc-parameters/null-optional-parameters-get-their-defaults")]` (positional and named, served with `dt` 600). Verify: it passes.
- [x] 1.2 Add `null_required_param_is_blocked` to `src/jsonrpc.rs` with `#[verifies("rpc-parameters/a-null-required-parameter-is-blocked")]`: result `{}`, outcome blocked with a reason naming `minute_length`. Verify: it passes.

## 2. Global grid default

- [x] 2.1 Set the `get_global_strikes_grid` default `grid_base_length` to 25000 in `method_defaults`, and update `grid_method_specs_and_defaults` (`#[verifies("rpc-parameters/global-and-local-grid-methods-keep-their-parameter-order-and-defaults")]`). Verify: it passes.
- [x] 2.2 Add `global_grid_without_grid_base_length_is_served` to `src/jsonrpc.rs` with `#[verifies("rpc-parameters/omitting-the-global-grid-base-length-serves-the-global-grid")]`. Verify: the request succeeds with a 25000 grid.

## 3. Coercion failures are logged as blocked

- [x] 3.1 In `src/service.rs`, set `Request::blocked_reason` from `uncoercible` in the five data handlers when the coercion fails.
- [x] 3.2 Extend `jsonrpc_get_strikes_grid_invalid_params_yields_empty_object` and `jsonrpc_get_clusters_invalid_params_yield_empty_object` (`#[verifies("rpc-parameters/a-non-integer-argument-yields-an-empty-result")]`) to assert the reason `minute_length is not an integer: "x"`, and add a unit test for `uncoercible`. Verify: they pass.

## 4. Docs

- [x] 4.1 Update `doc/jsonrpc_methods.md` (the null rule, the global default, the `BLOCKED` line for coercion failures) and `kg/concepts/rpc-method-parameters.md`. Verify: each statement matches the code.

## 5. Verification

- [x] 5.1 Run `cargo test --workspace`, `cargo run -p kg -- lint --deny-warnings` and `openspec validate fix-rpc-parameter-defaults-and-logging --strict`. Verify: all pass, with every new scenario linked.
