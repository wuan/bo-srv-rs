# Proposal

## Why

Two behaviours that clients and operators rely on are specified nowhere in
OpenSpec: how the JSON-RPC data methods take their parameters (order, names,
defaults, errors, clamping), and how settings resolve (CLI > environment >
INI file > default). For the parameters, the positional order is part of the
wire format the deployed Android app depends on, yet only
`doc/jsonrpc_methods.md` describes it, and no test is linked to a
requirement. The knowledge-graph concepts `con:rpc-method-parameters` and
`con:settings` showed the gap: without requirements, `kg impact` cannot
derive their tests, changes or decisions.

## What Changes

- Specify the **existing** behaviour; no runtime behaviour changes.
- New capability `rpc-parameters`: positional and named parameters, the
  per-method parameter order and defaults, the error codes for missing or
  ill-typed parameters, argument coercion, clamping of the time window, and
  the `grid_base_length` rules.
- New capability `settings`: the precedence CLI > environment > INI file >
  default, the config file lookup (`BO_CONFIG`, `./blitzortung.conf`,
  `/etc/blitzortung.conf`), the warning-and-defaults behaviour for a missing
  file, and the servicelog directory rules.
- Link the tests that already verify this behaviour with `#[verifies]`; add
  tests where a requirement has none.
- Link both concepts to their new capability (`kg/concepts/`).

## Capabilities

### New Capabilities

- `rpc-parameters`: how the JSON-RPC data methods accept, default, coerce,
  clamp and validate their parameters, including the positional order that
  is part of the wire format.
- `settings`: how the service and the CLI tools resolve their settings from
  CLI options, environment variables, the INI config file and defaults.

### Modified Capabilities

- (none — `servicelog` and `client-user-agent` keep their requirements)

## Impact

- `openspec/specs/rpc-parameters/spec.md`, `openspec/specs/settings/spec.md`
  (new, on archive).
- Tests in `src/jsonrpc.rs`, `src/service.rs`, `src/config.rs`,
  `src/bin/bo-webservice.rs` and `tests/` gain `#[verifies]` attributes;
  possibly a few new tests.
- `kg/concepts/rpc-method-parameters.md`, `kg/concepts/settings.md`:
  `specified_by` links.
- No production code changes.
