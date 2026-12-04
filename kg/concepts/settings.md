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
consumed_by:
  - bin:bo-webservice
  - bin:bo-db
  - bin:bo-import
  - bin:bo-import-websocket
  - bin:bo-update
  - bin:bo-cluster
  - bin:bo-servicelog-stats
  - file:src/cli/mod.rs
documented_in:
  - doc:README.md#run
  - doc:README.md#configuration
  - doc:README.md#enabling-and-location
  - doc:doc/service_setup.md#configuration
fixtures_in:
  - file:src/config.rs
  - file:src/bin/bo-webservice.rs
---

Every setting resolves with the precedence **CLI > environment > INI file >
built-in default**. `Config::from_env_with_diagnostics` reads the INI file
(`BO_CONFIG`, else `./blitzortung.conf`, else `/etc/blitzortung.conf`) and
applies the `BO_*` environment variables over it, for every tool. The CLI
layer exists only in `bo-webservice` (port, protocol, servicelog directory,
GeoIP database), in its `effective_*` / `resolve_*` functions.

Before adding or changing a setting:

- **One setting, up to five places:** the `Config` field and its INI key, the `BO_*` variable in `from_env_with_diagnostics`, the clap option and its `effective_*` function (`bo-webservice` only), the README tables (precedence under *Run*, variables under *Configuration*), and the example in `doc/service_setup.md`.
- **A missing config file is not an error.** The tools warn (`ConfigDiagnostics`) and continue with defaults, so a mistyped path or key shows up as default behaviour, not as a failure. Tests cover the diagnostics; keep them in step.
- **Only the INI file is read.** The legacy YAML `config.yml` is ignored on purpose (see the README note).
- **Defaults differ per tool in one place:** the importers (and `bo-cluster --metrics`) use the StatsD prefix `org.blitzortung.import` unless a different prefix is configured; even an explicit `org.blitzortung.service` is replaced for them. The service uses the configured `[statsd] prefix`.
- **Paths are checked, not trusted.** The servicelog directory must exist and be writable; a file-like `--servicelog` path (one with an extension) is reduced to its directory, while environment and config-file values are used as given.

The behaviour is specified by the `settings` capability, whose scenarios are
linked to their tests. Log texts, INI parsing details and some edge cases are
deliberately left unspecified; see the `specify-rpc-parameters-and-settings`
design.
