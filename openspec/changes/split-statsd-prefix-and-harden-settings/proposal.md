# Proposal

## Why

`specify-rpc-parameters-and-settings` specified the settings as the code
handled them and left three behaviours as probable bugs:

- The StatsD prefix setting holds the service's full prefix
  (`org.blitzortung.service`). The importers replace exactly that value with
  `org.blitzortung.import`, but use any other configured value unchanged, so
  configuring a prefix puts the service and the importers under the same
  name and their metrics collide.
- A regular file configured as the servicelog directory is reported as
  `does not exist`, which sends the operator looking for a missing path.
- When `./blitzortung.conf` exists but cannot be read, the search stops
  there: `/etc/blitzortung.conf` is never tried, and the warning says no
  configuration file was found.

## What Changes

- **BREAKING** The StatsD prefix is the common part only, default
  `org.blitzortung`. Each tool appends its own name: the service sends under
  `<prefix>.service`, the importers and `bo-cluster --metrics` under
  `<prefix>.import`. An empty prefix leaves only the tool name. The default
  metric names are unchanged; a configured prefix now gets the tool name
  appended.
- A configured or `--servicelog` path that exists but is not a directory is
  reported as `is not a directory`.
- A file in the config search that exists but cannot be read is named in a
  warning, and the search goes on to the next location. An unreadable
  `BO_CONFIG` file is handled as before (warning, built-in defaults).

## Capabilities

### New Capabilities

- (none)

### Modified Capabilities

- `settings`: the StatsD prefix default and how each tool derives its
  prefix, the servicelog reason for a regular file, and the config search
  past unreadable files.

## Impact

- `src/metrics.rs`: `DEFAULT_STATSD_PREFIX` becomes `org.blitzortung`;
  `IMPORT_STATSD_PREFIX` is replaced by `SERVICE_METRICS`, `IMPORT_METRICS`
  and `tool_prefix`.
- `src/config.rs`: the default prefix, `Config::service_statsd_prefix` and
  `Config::import_statsd_prefix`, `search_ini` and
  `ConfigDiagnostics::unreadable_paths` / `unreadable_warnings`.
- `src/cli/mod.rs` (`build_import_metrics`) and `src/bin/bo-webservice.rs`
  (`build_metrics`, `resolve_servicelog`).
- `README.md`, `doc/service_setup.md`, `kg/concepts/settings.md`.
- Deployments that set `[statsd] prefix` or `BO_STATSD_PREFIX`: see the
  migration plan in `design.md`.
