# Proposal

## Why

`specify-rpc-parameters-and-settings` specified the JSON-RPC parameters as
the code handled them and left three behaviours unspecified as probable bugs:

- An explicit `null` for an optional parameter does not get the default: it
  fails the integer coercion, so the method returns `{}`.
- `get_global_strikes_grid` defaults `grid_base_length` to 10000, below its
  own minimum of 25000, so a request that omits it is always blocked.
- A coercion failure returns `{}` like a blocked request, but is not logged
  as `BLOCKED`, so refused requests are invisible in the access log.

## What Changes

- An explicit `null` for an **optional** parameter is treated like an
  omitted one and gets the default. A `null` for a **required** parameter
  still fails the coercion.
- `get_global_strikes_grid` defaults `grid_base_length` to 25000, the
  endpoint's minimum, so omitting it serves the coarsest allowed global grid.
- A data request whose arguments do not all coerce to integers is logged as
  `BLOCKED`, with a reason naming the first such argument
  (`minute_length is not an integer: "x"`). The result stays `{}`.
- Not a breaking change: requests that were served before are served the
  same way; only requests that were refused before are now served (null
  optionals, omitted global grid size) or logged (coercion failures).

## Capabilities

### New Capabilities

- (none)

### Modified Capabilities

- `rpc-parameters`: null optional parameters get their defaults, the global
  grid's default grid base length, and blocked logging of coercion failures.

## Impact

- `src/jsonrpc.rs`: `resolve_args` applies defaults to `null` optionals;
  `method_defaults` for `get_global_strikes_grid`.
- `src/service.rs`: the five data handlers record a blocked reason when the
  coercion fails (`uncoercible`).
- `doc/jsonrpc_methods.md`, `kg/concepts/rpc-method-parameters.md`: the null
  rule, the global default and the `BLOCKED` line.
- Tests in `src/jsonrpc.rs` and `src/service.rs`.
