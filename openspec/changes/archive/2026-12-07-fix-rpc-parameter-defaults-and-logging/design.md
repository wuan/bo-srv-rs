# Design

## Context

Arguments are resolved in `jsonrpc::resolve_args` (positional or named, with
`method_defaults`) and then coerced to integers in each data handler of
`Service` (`to_int`). A request refused by `is_forbidden` sets
`Request::blocked_reason`, which the JSON-RPC layer turns into the
`BLOCKED` access-log line. Coercion failures returned `{}` before any of
that.

## Goals / Non-Goals

**Goals:**

- Fix the three behaviours listed in the proposal, specify them, and link
  each new or changed scenario to a test.

**Non-Goals:**

- `get_strikes`, which is blocked for every request and answers `null`, is
  left as it is (decided: it has no blocked-reason path and no client uses
  it).
- A `null` for a **required** parameter does not become the `8002`
  missing-parameter fault (decided: it is present, and the fault is
  specified for absent parameters only; it is blocked and now logged).

## Decisions

**Null means omitted for optional parameters only.** `resolve_args` treats a
present `null` optional argument like an absent one and fills the default;
required arguments are passed through as before. Alternative: coerce `null`
to the default inside `to_int`. Rejected: `to_int` does not know the
defaults, and the rule belongs where omitted parameters are handled.

**The global grid defaults to its minimum.** 25000 is the smallest grid base
length the endpoint accepts, so it is the closest valid value to the old
default and the cheapest global grid to compute. Alternative: make the
parameter required (fault `8002` when omitted). Rejected: it would turn a
silent `{}` into a fault for a client that omits it, instead of serving it.

**The blocked reason names the first argument that fails.** The reason is
`<name> is not an integer: <JSON value>`, in the handler's parameter order,
matching how the missing-parameter fault names the first missing one. All
five data handlers share one helper (`uncoercible`).

## Risks / Trade-offs

- [Risk] Access logs gain `BLOCKED` lines for malformed requests that were
  silent before. → Intended; they were refused all along.
- [Risk] A client relying on `null` producing `{}` would now get data. →
  None is known; the deployed clients send integers.

## Migration Plan

None.
