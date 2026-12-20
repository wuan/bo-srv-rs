# Tasks

## 1. SCIP parsing and symbol mapping

- [x] 1.1 Add `scip = "0.10"` to `crates/kg/Cargo.toml` (dev-only crate; verify `cargo tree -p blitzortung-srv` does not list it). Verify: `cargo check -p kg` passes.
- [x] 1.2 Create `crates/kg/src/scip.rs` with `load(path) -> Vec<(from_id, to_id, Location)>`: parse `index.scip` with the `scip` crate, map document paths to module paths and descriptors to `fn:`/`type:`/`const:` IDs (inverse of `Resolver::rust_item`), skip `local/` and external symbols. Verify: unit tests cover `src/stats/parse.rs` → `stats::parse`, `src/stats/mod.rs` → `stats`, `src/lib.rs` → root, an `impl` method as `Type::method`, and `local/`/external skipping.
- [x] 1.3 Add a synthetic SCIP fixture under `crates/kg/tests/fixtures/` and a test that `load` produces the expected IDs and locations from it. Verify: `cargo test -p kg` passes.

## 2. Graph schema and build

- [x] 2.1 In `crates/kg/src/graph.rs`, add `Extractor::Scip` (name "scip") and `EdgeKind::References` (name "REFERENCES"). Verify: `kg build --json` output includes them.
- [x] 2.2 In `crates/kg/src/build.rs`, add the `scip` extractor row to `build()`: when `target/kg/index.scip` exists, add the REFERENCES edges, creating `Item` nodes for targets that have none yet (same pattern as `concept_edges`). Verify: `kg build` on this repo succeeds and `kg node fn:stats::parse::parse_row --json` lists incoming REFERENCES edges.
- [x] 2.3 Add the stale-index warning: compare `target/kg/index.scip`'s mtime with the newest mtime under `src/`; warn on `kg build`/`kg impact` when stale. Verify: touching a `src/` file triggers the warning, regenerating the index clears it.

## 3. Impact traversal

- [x] 3.1 In `crates/kg/src/impact.rs`, walk `graph.incoming_of(item, EdgeKind::References)` for every code item reached, adding source items/files to the Code section marked `via REFERENCES` (extractor scip). Verify: `kg impact con:servicelog-row` lists `src/stats/mod.rs` as a direct consumer of `type:stats::parse::ServiceLogRow`.
- [x] 3.2 Print the "Not included: callers and other users …" footer only when no SCIP index was loaded. Verify: with the index present the footer is gone; with `target/kg/index.scip` removed it returns.
- [x] 3.3 Add an integration test: with a fixture index, `kg impact con:servicelog-row` reaches `src/stats/mod.rs` through SCIP edges. Verify: `cargo test -p kg` passes.

## 4. Lint and CI

- [x] 4.1 Confirm `kg lint` ignores SCIP edges (only text sources are checked) and add a test pinning that REFERENCES edges never produce lint errors. Verify: `cargo run -p kg -- lint --deny-warnings` passes with an index present.
- [x] 4.2 CI: `rustup component add rust-analyzer` and one `rust-analyzer scip . --output target/kg/index.scip` in jobs that run `kg`. Verify: CI config updated; local run reproduces it.

## 5. Docs

- [x] 5.1 Update `kg/README.md` (extractor table: scip row, REFERENCES edge, staleness), the `AGENTS.md` knowledge-graph section, and `doc/planning/knowledge-graph.md` (§7.6 result, §9 Phase 2). Verify: each statement matches the implementation.

## 6. Verification

- [x] 6.1 Run `cargo test --workspace`, `cargo run -p kg -- lint --deny-warnings` and `openspec validate 2026-12-09-scip-code-graph-for-kg --strict`. Verify: all pass.
