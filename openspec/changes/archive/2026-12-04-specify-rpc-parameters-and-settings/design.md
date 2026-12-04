# Design

## Context

See proposal.md (Why). The behaviour already exists; this change writes it
down and links the tests. Two read-only surveys mapped every relevant
behaviour of `src/jsonrpc.rs`, `src/service.rs`, `src/config.rs`,
`src/bin/bo-webservice.rs`, `src/cli/mod.rs` and `src/stats/mod.rs` to the
tests that assert it. They also found where `doc/` and code comments
disagree with the code, and which behaviour has no test.

## Goals / Non-Goals

**Goals:**

- Every scenario is backed by a test that would fail if the behaviour broke.
- Docs and comments describe what the code does.

**Non-Goals:**

- Changing runtime behaviour (decided: specify as is; questionable behaviour
  goes to follow-up changes, see below).
- Specifying log and stderr message texts, INI parsing details, or the
  handling of empty or invalid values in individual variables (decided: too
  fine-grained for a behaviour contract, and largely untested).

## Decisions

**The specs follow the code, not the docs.** Where `doc/` or a comment
disagreed with the code, the spec states the code's behaviour and the doc is
corrected (list below). Alternative: treat the docs as intended behaviour
and change the code. Rejected for this change: it would turn a specification
into a behaviour change.

**Weak tests do not back scenarios.** Several tests pass for the wrong
reason. For example, a request without a user agent returns `{}` whatever its
parameters. Scenarios are linked only to tests that check the behaviour on
an allowed request or directly. Where none existed, a test was added
(`named_params_reach_the_handler`, `extra_positional_values_are_ignored`,
`grid_method_specs_and_defaults`) or extended (wrong-type `params` now also
covers strings and booleans; the explicit-missing config test now asserts
the defaults).

**Questionable behaviour stays unspecified.** These are observed, but
specifying them would turn probable bugs into requirements:

- An explicit `null` for an optional parameter does not get the default; the method returns `{}`.
- A coercion failure returns `{}` but is not logged as BLOCKED, unlike other blocked requests.
- `get_global_strikes_grid` defaults `grid_base_length` to 10000, below its own minimum of 25000, so omitting it always blocks the request.
- A regular file given as the servicelog directory is reported as "does not exist".
- An explicitly configured StatsD prefix `org.blitzortung.service` is replaced by `org.blitzortung.import` for the importers.
- An existing but unreadable `./blitzortung.conf` stops the search before `/etc/blitzortung.conf`.

**Docs and comments corrected to match the code:**

- `doc/jsonrpc_methods.md`: a missing `method` fault uses the request's dialect (only the bad-`params`-type fault is dialect-independent); the raster aliases accept `count_threshold` and ignore it; coercion failures return `{}` without a BLOCKED log line; the omitted-`grid_base_length` consequence for the global grid; an explicit `null` for an optional parameter.
- `README.md`: the file-to-directory reduction applies to `--servicelog` only; the unusable-directory reasons; `BO_SERVICE_PROTOCOL` in the environment table; no `[db]` key is required; `bo-cluster --metrics` also uses the importer prefix.
- `doc/service_setup.md`: `./blitzortung.conf` is searched before `/etc/blitzortung.conf`.
- Code comments: the `Config.service_log_dir` doc (no `/var/log/blitzortung` fallback), the `resolve_servicelog` doc example, the `bo-import-websocket` `--test` comment (the config is read), and the misleading float-string comment in `clusters_coerce_string_and_float_arguments`.

## Risks / Trade-offs

- [Risk] Two config tests change the process working directory, and the missing-file test fails on a host with `/etc/blitzortung.conf`. → Unchanged here; they are existing tests. Noted as follow-up.
- [Risk] Several clamps (`region` 1..7, `count_threshold` ≥ 0, `interval_count` ≥ 1) and the protocol aliases `https`/`tcp` have no test, so they are not specified. → Follow-up: add tests, then requirements.

## Migration Plan

None: documentation and tests only.
