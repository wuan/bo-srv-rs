# Proposal

## Why

`kg impact` today stops at the authored links of a concept and prints
"Not included: callers and other users of the code items above; use a code
graph for those." Three recorded gaps come from the missing code layer:

- `kg impact con:servicelog-row` reaches `src/stats/mod.rs` only via the
  `con:background-query` detour, not through its actual use of
  `ServiceLogRow` (knowledge-graph.md §7.2).
- Hand-written `consumed_by` lists in the concept files drift; §7.6 showed
  an external code graph at depth 2 finds 5 real consumers no concept listed.
- §7.6 also showed the two failure modes of name-based resolution: generic
  hubs (`HashMap::entry` collapsing onto one `entry`) and wrong targets
  (`stats::run` resolving to `src/cli/cluster_tool.rs`).

rust-analyzer's SCIP export fixes both failure modes because it is
type-resolved, and it needs no LLM, no server and no unversioned internal
schema (unlike reading codebase-memory-mcp's SQLite index, rejected in
§7.1).

## What Changes

- `crates/kg` gains a SCIP importer: `kg build` reads a cached
  `target/kg/index.scip` (produced by `rust-analyzer scip .`) and adds
  `REFERENCES` edges between the Rust items it maps to kg's `fn:`/`type:`/
  `const:` IDs, with `Extractor::Scip` provenance. Edges to external crates
  are dropped.
- `kg impact` additionally walks incoming `REFERENCES` edges of every code
  item it reaches, so consumers found by the code graph appear in the Code
  section; the "Not included: callers …" footer is printed only when no
  SCIP index was loaded.
- `kg` warns when `target/kg/index.scip` is older than the newest file under
  `src/` (stale index).
- No product behaviour changes; `blitzortung-srv` gains no dependency (the
  `scip` crate is a dependency of the dev-only `kg` crate only).

## Capabilities

### New Capabilities

- (none — `kg` is dev tooling, documented in `kg/README.md`,
  `AGENTS.md` and `doc/planning/knowledge-graph.md`, not in OpenSpec specs)

### Modified Capabilities

- (none)

## Impact

- `crates/kg/Cargo.toml`: add the `scip` crate (protobuf bindings).
- `crates/kg/src/scip.rs` (new): parse `index.scip`, map SCIP symbols to
  `fn:`/`type:`/`const:` IDs (inverse of `Resolver::rust_item`), emit
  `REFERENCES` edges from occurrences.
- `crates/kg/src/graph.rs`: `Extractor::Scip`, `EdgeKind::References`.
- `crates/kg/src/build.rs`: the SCIP extractor step, loaded when the index
  file exists; stale-index warning.
- `crates/kg/src/impact.rs`: incoming-`REFERENCES` walk; footer only
  without SCIP.
- `crates/kg/tests/`: synthetic SCIP fixture (mod.rs vs sibling .rs, impl
  methods, local symbols, external symbols) and an impact test asserting
  `con:servicelog-row` reaches `src/stats/mod.rs` through SCIP edges.
- CI / dev setup: `rustup component add rust-analyzer`; one
  `rust-analyzer scip . --output target/kg/index.scip` per build (~21 s on
  this repo, 6.7 MB).
- Docs: `kg/README.md`, `AGENTS.md` (kg section), `doc/planning/knowledge-graph.md`
  (§7.6 result, §9 Phase 2).
