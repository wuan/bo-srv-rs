---
id: con:settings
type: Concept
title: Settings and their precedence
capability: settings
defined_by:
  - type:config::Config
  - fn:config::Config::from_env_with_diagnostics
  - fn:config::default_config_paths
  - type:config::ConfigDiagnostics
  - fn:config::Config::service_statsd_prefix
  - fn:config::Config::import_statsd_prefix
  - fn:metrics::tool_prefix
consumed_by:
  - bin:bo-webservice
  - bin:bo-db
  - bin:bo-import
  - bin:bo-import-websocket
  - bin:bo-update
  - bin:bo-cluster
  - bin:bo-servicelog-stats
  - file:src/cli/mod.rs
  - fn:postgres::PostgresExecutor::build
  - fn:dataimport::base::HttpFileTransport::with_timeout
  - fn:stats::ServicelogStatsOptions::from_args
  - fn:stats::resolve_dir
documented_in:
  - doc:README.md#run
  - doc:README.md#configuration
  - doc:README.md#enabling-and-location
  - doc:doc/service_setup.md#configuration
  - doc:README.md#metrics
  - doc:README.md#missing-configuration-is-diagnosed
  - doc:README.md#importer-statsd-metrics
  - doc:README.md#usage-log-directory-and-geoip-path
fixtures_in:
  - file:src/config.rs
  - file:src/bin/bo-webservice.rs
---

Every setting resolves with the precedence **CLI > environment > INI file >
built-in default**. `Config::from_env_with_diagnostics` reads the INI file
(`BO_CONFIG`, else the first readable of `./blitzortung.conf` and
`/etc/blitzortung.conf`; an unreadable one is skipped with a warning) and
applies the `BO_*` environment variables over it, for every tool. The CLI
layer exists in `bo-webservice` (port, protocol, servicelog directory,
GeoIP database), in its `effective_*` / `resolve_*` functions, and in
`bo-servicelog-stats` for `--dir` (`stats::resolve_dir`).

Before adding or changing a setting:

- **One setting, up to five places:** the `Config` field and its INI key, the `BO_*` variable in `from_env_with_diagnostics`, the clap option and its `effective_*` function (`bo-webservice` only), the README tables (precedence under *Run*, variables under *Configuration*), and the example in `doc/service_setup.md`.
- **A missing config file is not an error.** The tools warn (`ConfigDiagnostics`) and continue with defaults, so a mistyped path or key shows up as default behaviour, not as a failure. Tests cover the diagnostics; keep them in step. `bo-servicelog-stats` is the exception: it reads the configuration silently (`Config::from_env_with`), and not at all when `--dir` is given.
- **Settings are read where they are used**, not only in the binaries: the database DSN and pool size in `PostgresExecutor::build`, the download credentials in `HttpFileTransport::with_timeout`. Renaming or retyping a `Config` field touches these too.
- **Only the INI file is read.** The legacy YAML `config.yml` is ignored on purpose (see the README note).
- **The StatsD prefix is per tool:** `[statsd] prefix` holds only the common part (default `org.blitzortung`); `Config::service_statsd_prefix` appends `.service` for the service, `Config::import_statsd_prefix` appends `.import` for the importers and `bo-cluster --metrics`. Use those, never `statsd_prefix` directly, when building a sender.
- **Paths are checked, not trusted.** The servicelog directory must exist, be a directory and be writable (each failure has its own startup reason); a file-like `--servicelog` path (one with an extension) is reduced to its directory, while environment and config-file values are used as given.

The behaviour is specified by the `settings` capability, whose scenarios are
linked to their tests. Log texts, INI parsing details and some edge cases are
deliberately left unspecified; see the `specify-rpc-parameters-and-settings`
design. `split-statsd-prefix-and-harden-settings` fixed the prefix, the
servicelog reason for a regular file and the search past unreadable files.
