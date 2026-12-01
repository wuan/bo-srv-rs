# AGENTS.md

Rust port of the Python `blitzortung` JSON-RPC service and CLI tools. Build,
run, configuration and wire formats are documented in `README.md` and `doc/`.

## Python parity

The Python implementation ([bo-python](https://github.com/wuan/bo-python)) is
the reference: keep wire formats, defaults and
edge-case behaviour identical unless an OpenSpec change says otherwise. Code
comments cite the Python origin (`blitzortung/service/base.py`, …); keep that
citation when porting, and state the reason in a comment wherever the port
intentionally deviates.

## Behaviour changes go through OpenSpec

Specs live in `openspec/specs/<capability>/spec.md`; a change is proposed in
`openspec/changes/<name>/` (proposal, design, delta specs, tasks), implemented
task by task, then archived. Task rules are in `openspec/config.yaml`.

## Every scenario has a linked test

Tests name the OpenSpec scenarios they verify:

```rust
#[verifies("strike-clustering/transitive-overlap-merges-into-one-cluster")]
#[test]
fn merge_overlapping_is_transitive() { ... }
```

- ID = `<capability>/<slug>`; the slug is the `#### Scenario:` heading lowercased, with each run of non-alphanumeric characters replaced by `-`. Scenarios of active changes are linkable before archive.
- A wrong ID fails compilation with a suggestion; rewording a heading therefore breaks its tests until they are relinked.
- `cargo run -p kg -- lint --deny-warnings` (run in CI) fails when a scenario has no linked test, and also checks links in code the default build skips (`db-integration`).

## Coupled files

Change these together; nothing but review connects them:

- **Servicelog row**: `build_row` and `access_metric_key` in `src/service_log.rs`, the parser in `src/stats/parse.rs` (`SERVICELOG_FIELDS`), and the format table in `README.md` (*Usage logging*) and `doc/service_setup.md`.
- **JSON-RPC method parameters**: names and defaults in `src/jsonrpc.rs`, the handler in `src/service.rs`, and `doc/jsonrpc_methods.md`.
- **Settings**: `src/config.rs`, the clap options in `src/bin/`, and the precedence table in `README.md` (CLI > env > INI > default).

## Testing

- `cargo test` covers the main crate; `cargo test --workspace` adds the tooling crates in `crates/`.
- The PostGIS suite needs Docker: `cargo test --features db-integration --test postgres_integration`.
- Coverage counts only `src/` outside `src/bin/`, so put testable logic in the library and keep binaries thin.

## Formatting and commits

- Several existing files are not rustfmt-clean, so format only the files you change (`rustfmt --edition 2021 <file>`) to keep diffs focused.
- Commit messages use Conventional Commits with a scope, e.g. `feat(servicelog): add query_type column`.

## Tooling crates

`crates/spec-model`, `crates/spec-link` (`#[verifies]`) and `crates/kg`
(`kg lint`) are dev-only and never part of the release binaries. Their design
and the knowledge-graph roadmap are in `doc/planning/knowledge-graph.md`;
read it before extending them.
