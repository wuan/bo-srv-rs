---
id: con:rpc-method-parameters
type: Concept
title: JSON-RPC method parameters
capability: rpc-parameters
defined_by:
  - fn:jsonrpc::method_spec
  - fn:jsonrpc::method_defaults
  - fn:jsonrpc::resolve_args
  - const:service::MIN_GRID_BASE_LENGTH
  - const:service::VALID_GRID_BASE_LENGTHS
  - const:service::DEFAULT_MINUTE_LENGTH
  - type:service::TimeConstraint
consumed_by:
  - fn:jsonrpc::invoke
  - fn:service::Service::get_strikes
  - fn:service::Service::jsonrpc_get_strikes_grid
  - fn:service::Service::jsonrpc_get_strikes_raster
  - fn:service::Service::jsonrpc_get_global_strikes_grid
  - fn:service::Service::jsonrpc_get_local_strikes_grid
  - fn:service::Service::jsonrpc_get_global_clusters
  - fn:service::Service::jsonrpc_get_local_clusters
documented_in:
  - doc:doc/jsonrpc_methods.md#parameter-passing
  - doc:doc/jsonrpc_methods.md#common-parameter-concepts
  - doc:doc/jsonrpc_methods.md#minute_length-defaults-per-method
  - doc:doc/jsonrpc_methods.md#validation-rules
  - doc:doc/jsonrpc_methods.md#method-index
  - doc:doc/jsonrpc_methods.md#get_strikes
  - doc:doc/jsonrpc_methods.md#get_strikes_grid
  - doc:doc/jsonrpc_methods.md#get_global_strikes_grid
  - doc:doc/jsonrpc_methods.md#get_local_strikes_grid
  - doc:doc/jsonrpc_methods.md#get_global_clusters
  - doc:doc/jsonrpc_methods.md#get_local_clusters
  - doc:README.md#methods
  - doc:README.md#validation-basepy-order
  - doc:README.md#logging
not_documented_in:
  - doc:doc/jsonrpc_methods.md#grid-object
  - doc:README.md#usage-logging
fixtures_in:
  - file:src/jsonrpc.rs
  - file:tests/http_server.rs
  - file:tests/server.rs
  - file:tests/load.rs
  - file:tests/no_db_resilience.rs
related:
  - con:servicelog-row
---

The parameters of the data methods (`get_strikes_grid`, `get_local_clusters`,
…): their names, order, required flags and defaults. `method_spec` holds the
names and the required flags, `method_defaults` the defaults, and
`resolve_args` turns a request's `params` into one argument list that
`invoke` hands to the handler.

Before changing it:

- **Order is part of the wire format.** Clients (the Android app in particular) send positional arrays such as `[60, 10000, 0, 1, 0]`. `method_spec`, `method_defaults` and the handler's argument list share one order, and `invoke` passes `args[i]` by position. Reordering, removing or inserting a parameter breaks existing clients; add new parameters at the end, as optional, with a default.
- **Names are part of the wire format too.** Named-parameter requests (JSON-RPC 1.0 dict) are resolved by the names in `method_spec`, so renaming one breaks those clients.
- **The defaults are written down in several places, which must agree.** In code: `method_defaults` and the service's fallbacks. In `doc/jsonrpc_methods.md`: each method's parameter table, the method index and the `minute_length` defaults table. In the README: the method table under *Methods*. `TimeConstraint::enforce` replaces a `minute_length` of 0 with `DEFAULT_MINUTE_LENGTH` (60).
- **Out-of-range times are clamped, not rejected.** `TimeConstraint::enforce` clamps `minute_length` to 0…24 h and `minute_offset` to the window before now, so a client asking for too much silently gets less.
- **Errors are deliberate.** A missing required parameter is a `FAILURE` (8002) fault and a `params` value that is neither array nor object is `-32602`. An optional parameter sent as `null` gets its default (`resolve_args`); a required one is passed through, and the handler's coercion decides whether the request is blocked (`{}`, logged as `BLOCKED`). Extra positional values are ignored.
- **Validation lives in the service.** Allowed `grid_base_length` values and per-endpoint minimums are checked when deciding whether a request is blocked, not when resolving the arguments.
- **Parameters end up in the servicelog** (`con:servicelog-row`), so a new or changed parameter may need a new row column or mapping.

The behaviour is specified by the `rpc-parameters` capability, whose
scenarios are linked to their tests. The `null` rule, the global grid's
default and the logging of coercion failures were fixed by
`fix-rpc-parameter-defaults-and-logging`.
