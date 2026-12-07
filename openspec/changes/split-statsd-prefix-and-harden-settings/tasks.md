# Tasks

## 1. StatsD prefix per tool

- [x] 1.1 In `src/metrics.rs`, set `DEFAULT_STATSD_PREFIX` to `org.blitzortung`, replace `IMPORT_STATSD_PREFIX` with `SERVICE_METRICS`, `IMPORT_METRICS` and `tool_prefix`, and make `StatsDMetrics::with_address` use the service prefix. Verify: the metrics tests pass with unchanged default names.
- [x] 1.2 In `src/config.rs`, default `statsd_prefix` to `DEFAULT_STATSD_PREFIX` and add `Config::service_statsd_prefix` and `Config::import_statsd_prefix`; update `statsd_defaults_to_localhost_8125` (`#[verifies("settings/service-defaults")]`). Verify: it passes.
- [x] 1.3 Use `import_statsd_prefix` in `cli::build_import_metrics` and `service_statsd_prefix` in `bo-webservice`'s `build_metrics`; update `build_import_metrics_honours_configured_prefix` (`#[verifies("settings/a-configured-prefix-is-used-by-importers")]`) to expect `my.prefix.import`. Verify: it passes.
- [x] 1.4 Add `service_and_importers_append_their_names_to_the_prefix` and `an_empty_prefix_leaves_only_the_tool_name` to `src/config.rs`, linked to their scenarios. Verify: they pass.

## 2. Servicelog path that is a file

- [x] 2.1 In `resolve_servicelog` (`src/bin/bo-webservice.rs`), report an existing path that is not a directory as `is not a directory`, and assert it in `unwritable_directory_is_unusable` (`#[verifies("settings/a-configured-directory-that-cannot-be-used-leaves-logging-off")]`). Verify: it passes.

## 3. Config search past unreadable files

- [x] 3.1 In `src/config.rs`, replace `find_blitzortung_conf` with `search_ini`, make `read_ini` return the I/O error, record skipped files in `ConfigDiagnostics::unreadable_paths`, and print `unreadable_warnings` in `Config::from_env`.
- [x] 3.2 Add `search_skips_an_unreadable_file_with_a_warning` with `#[verifies("settings/an-unreadable-config-file-in-the-search-is-skipped-with-a-warning")]`. Verify: it passes.

## 4. Docs

- [x] 4.1 Update `README.md` (the `[statsd]` section, the variable table, the metric examples), `doc/service_setup.md` and `kg/concepts/settings.md`. Verify: each statement matches the code.

## 5. Verification

- [x] 5.1 Run `cargo test --workspace`, `cargo run -p kg -- lint --deny-warnings` and `openspec validate split-statsd-prefix-and-harden-settings --strict`. Verify: all pass, with every new scenario linked.
