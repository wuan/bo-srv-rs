# Tasks

## 1. Tests for scenarios without a strong test

- [x] 1.1 Add `named_params_reach_the_handler`, `extra_positional_values_are_ignored` and `grid_method_specs_and_defaults` to `src/jsonrpc.rs`. Verify: they pass, and `grid_method_specs_and_defaults` pins every strike and grid method's order and defaults.
- [x] 1.2 Extend `params_of_wrong_type_is_invalid_params` to strings and booleans, and `diagnostics_flag_explicit_but_missing_config` (`src/config.rs`) to assert the defaults. Verify: both pass.

## 2. Link `rpc-parameters` scenarios

- [x] 2.1 Positional, named, extra and wrong-type parameters: `tests/server.rs::get_strikes_grid_over_tcp_with_headers`, `named_params_reach_the_handler`, `extra_positional_values_are_ignored`, `params_of_wrong_type_is_invalid_params`.
- [x] 2.2 Missing required parameters: `missing_required_param_is_a_fault`, `named_params_missing_required_is_a_fault`, `local_clusters_requires_x_and_y`.
- [x] 2.3 Parameter tables: `grid_method_specs_and_defaults` (both strike/grid scenarios), `cluster_method_specs_and_defaults`.
- [x] 2.4 Coercion and clamping (`src/service.rs`): `to_int_coercion_matches_python`, `jsonrpc_get_strikes_grid_invalid_params_yields_empty_object`, `jsonrpc_get_clusters_invalid_params_yield_empty_object`, `minute_constraints_enforce`.
- [x] 2.5 Grid base length and data area (`src/service.rs`): `forbidden_rules_are_checked`, `jsonrpc_get_global_strikes_grid_blocks_below_25000`, `jsonrpc_get_global_strikes_grid_serves_response`, `jsonrpc_get_local_clusters_applies_local_area`.

## 3. Link `settings` scenarios

- [x] 3.1 Precedence (`src/bin/bo-webservice.rs`): `cli_port_overrides_config`, `absent_cli_port_falls_back_to_config`, `cli_protocol_overrides_config`, `effective_geoip_db_precedence`.
- [x] 3.2 Environment variables (`src/config.rs`): `env_overrides_ini`, `env_overrides_statsd_section`, `env_overrides_auth_section`, `protocol_defaults_to_http_and_reads_ini_and_env`, `service_log_directory_from_ini_and_env`, `service_geoip_db_from_ini_and_env`.
- [x] 3.3 Config file lookup and missing file (`src/config.rs`): `ini_file_config`, `diagnostics_report_loaded_config_path`, `searches_blitzortung_conf_in_current_dir_first`, `diagnostics_report_missing_config_file`, `diagnostics_flag_explicit_but_missing_config`.
- [x] 3.4 Defaults: `default_config_port_is_used_when_nothing_set`, `protocol_defaults_to_http`, `statsd_defaults_to_localhost_8125`, `env_only_config`, `diagnostics_report_missing_config_file`.
- [x] 3.5 Usage-log directory: `service_log_directory_is_none_without_explicit_config`, `service_log_directory_requires_a_writable_directory`, `resolve_servicelog_precedence_and_usability`, `unwritable_directory_is_unusable`, `service_log_directory_from_ini_and_env`, `servicelog_directory_strips_file_like_paths`, `src/stats/mod.rs::dir_defaults_from_config_then_builtin`.
- [x] 3.6 Importer prefix (`src/cli/mod.rs`): `build_import_metrics_uses_import_prefix_by_default`, `build_import_metrics_honours_configured_prefix`.

## 4. Docs and comments

- [x] 4.1 Correct `doc/jsonrpc_methods.md`, `README.md`, `doc/service_setup.md` and the code comments listed in design.md. Verify: each statement matches the code it describes.
- [x] 4.2 Link `kg/concepts/rpc-method-parameters.md` and `kg/concepts/settings.md` to their capability (`capability:` / `specified_by:`). Verify: `kg impact` lists the requirements, scenarios and tests.

## 5. Verification

- [x] 5.1 Run `cargo test --workspace`, `cargo run -p kg -- lint --deny-warnings` and `openspec validate --change specify-rpc-parameters-and-settings --strict`. Verify: all pass, with every new scenario linked.
