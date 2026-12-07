# Design

## Context

`Config::statsd_prefix` comes from `[statsd] prefix` / `BO_STATSD_PREFIX`.
The service used it as given; `cli::build_import_metrics` replaced the
service default with `org.blitzortung.import` and used anything else as
given. The config file is found by `BO_CONFIG` or by searching
`./blitzortung.conf`, then `/etc/blitzortung.conf`; the search picked the
first path that exists and only then tried to read it. `resolve_servicelog`
in `bo-webservice` reports an unusable servicelog directory with a reason.

## Goals / Non-Goals

**Goals:**

- Fix the three behaviours listed in the proposal, specify them, and link
  each new or changed scenario to a test.

**Non-Goals:**

- No separate prefix setting per tool (decided: one common prefix and a
  fixed tool name keep the service and import metrics apart without a new
  setting).
- An unreadable `BO_CONFIG` file does not fall back to the search (decided:
  an explicit file is what the operator asked for; using another one would
  hide the mistake).

## Decisions

**The tool name is appended to the configured prefix.** `tool_prefix(prefix,
tool)` is `<prefix>.<tool>`, or `<tool>` alone for an empty prefix, and
`Config::service_statsd_prefix` / `Config::import_statsd_prefix` apply it.
Alternative: keep the full prefix in the setting and keep replacing the
service default for the importers. Rejected: any configured prefix makes
the two collide, which is the bug.

**The search skips files it cannot read.** `search_ini` returns the first
readable file in the search and the files before it that exist but could
not be read, with the I/O error; `Config::from_env` prints one warning per
skipped file. Missing files are skipped silently, as before.

**A regular file is "not a directory".** The reasons are `does not exist`,
`is not a directory` (the path exists but is not a directory) and `is not
writable by the service user` (a directory that cannot be written).

## Risks / Trade-offs

- [Risk] A deployment that sets the prefix gets new metric names, e.g.
  `prefix = org.blitzortung.service` now yields
  `org.blitzortung.service.service.…` for the service and
  `org.blitzortung.service.import.…` for the importers. → Migration plan
  below; the default names are unchanged.
- [Risk] An empty prefix now sends `service.…` / `import.…` instead of bare
  metric names. → An empty prefix is not a documented setup.

## Migration Plan

Before deploying, check `[statsd] prefix` in `blitzortung.conf` and
`BO_STATSD_PREFIX` in the service units:

- `org.blitzortung.service` or `org.blitzortung.import`: remove the setting
  (or set it to `org.blitzortung`); the metric names stay as they were.
- Any other value: remove the trailing tool name, if any, or update the
  dashboards to the new `<prefix>.service` / `<prefix>.import` names.
