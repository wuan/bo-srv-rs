# Design

## Context

`kg` builds an in-memory graph (269 nodes, 405 edges on this repo) from
OpenSpec specs, `design.md` decisions, `#[verifies]` attributes and the
authored `kg/concepts/` files, and exports it as `target/kg/graph.json`.
It deliberately has no code-structure edges (E0 conclusion 1,
knowledge-graph.md §7.1): the `syn` scan is limited to `#[verifies]`
markers. The recorded gaps that a code layer would close are listed in the
proposal's Why; §7.6 measured an external code graph (codebase-memory-mcp)
finding 12 of 16 listed consumers plus 5 real unlisted ones at depth 2,
while failing on generic-name hubs and wrong-target resolution.

This change imports a **rust-analyzer SCIP index** instead of querying an
external tool: SCIP is type-resolved (no hub or wrong-target failures), a
stable Google-published format, LLM-free, server-free, and parseable in
Rust via the official `scip` crate (0.10.0). Verified on this repo:
`rust-analyzer scip .` takes ~21 s and writes a 6.7 MB protobuf
`index.scip`; rust-analyzer 1.100.0 via `rustup component add rust-analyzer`.

## Decisions

**SCIP index is a cached build artifact, not a source of truth.** Like
`target/kg/graph.json`, `target/kg/index.scip` is gitignored, rebuilt from
`src/` by `rust-analyzer scip . --output target/kg/index.scip`, and never
edited by hand. `kg` warns when it is older than the newest file under
`src/`. This follows planning principle 1 (text is the truth; the index is
disposable) and keeps the ~21 s export out of every `kg` invocation.

**SCIP contributes REFERENCES edges, not CALLS.** SCIP occurrences are
symbol references with exact ranges; they do not distinguish call sites
from other uses. For the `consumed_by` semantics the concepts need
("calls or uses"), references are the right edge, and they are exact
(`confidence: exact`, unlike a name-matched call graph). Inferring CALLS
from SCIP (reference inside a call expression) is left out; it can be added
later behind the same edge kind.

**The importer maps SCIP symbols onto kg's existing `fn:`/`type:`/`const:`
IDs, the exact inverse of `Resolver::rust_item`.** Document path → module
path (`src/stats/parse.rs` → `stats::parse`, `src/stats/mod.rs` → `stats`,
`src/lib.rs` → root), then descriptors: `Term`/`Method` → `fn:`,
`Type` → `type:`, `Constant` → `const:`, with `Type::method` rendered as
`Type::method`. Because the IDs collide with authored references, an
authored `consumed_by: [fn:stats::parse::parse_row]` and a SCIP occurrence
of the same symbol land on the same node, and `kg impact` can traverse from
concept → item → incoming references → consumer items/files. `local/`
symbols and `external_symbols` (std, dependencies) are skipped, which also
keeps the graph small.

**SCIP edges never fail `kg lint`.** Authored references are checked
because a human wrote them; SCIP references come from the compiler's own
resolution and dangling external targets are expected. `kg lint` keeps
checking only the text sources.

**Data-format couplings stay authored.** SCIP sees no edge between
`fn:service_log::build_row` and `fn:stats::parse::parse_row` (no call
between them; §7.6 finding 2). `produced_by`/`consumed_by` seeds in the
concept files remain the only source for those edges.

**Build the SCIP import now, ahead of E4 round 3's gate.** §7.7 pre-registered
that code-graph integration unlocks only on a "go" from E4 round 3, after
rounds 1–2 measured no file-discovery benefit. The project owner chose to
proceed with option 5 (SCIP) now, valuing §7.6's measured consumer-discovery
gain and the removal of the impact walk's blind spot over waiting for E4.
This overrides the gate for this change only; E4 round 3 still runs and its
result is still recorded in §7.8.

## Architecture

```
rust-analyzer scip . --output target/kg/index.scip     (CI / dev, ~21 s, cached)
        │
        ▼  parsed by the `scip` crate
crates/kg/src/scip.rs ──► EdgeKind::References edges, Extractor::Scip
        │                (item → item, provenance = occurrence file:line)
        ▼
crates/kg/src/build.rs::build()  (one more extractor row, only when the
        │                         index file exists)
        ▼
kg impact / kg node / kg trace traverse incoming REFERENCES of reached items
```

Changes by file:

- `crates/kg/Cargo.toml`: `scip = "0.10"`.
- `crates/kg/src/scip.rs` (new, ~300 lines): `load(path) -> Vec<(from_id,
  to_id, Location)>`; symbol→ID mapping unit-tested against the tricky
  cases (`mod.rs` vs sibling `.rs`, `impl` methods, `local/` symbols,
  external symbols).
- `crates/kg/src/graph.rs`: `Extractor::Scip` ("scip"), `EdgeKind::References`
  ("REFERENCES").
- `crates/kg/src/build.rs`: `fn scip(graph, root, index)` extractor; stale
  check compares the index's mtime with the newest mtime under `src/`.
- `crates/kg/src/impact.rs`: after collecting code items, walk
  `graph.incoming_of(item, EdgeKind::References)` and add the source items /
  their files to the Code section (marked `via REFERENCES`, extractor scip);
  print the "Not included: callers …" footer only when no index was loaded.
- `crates/kg/tests/`: synthetic SCIP document fixture + an impact test:
  `con:servicelog-row` reaches `src/stats/mod.rs` through a REFERENCES edge
  to `type:stats::parse::ServiceLogRow`.
- CI: install the rust-analyzer component and run the export once per job
  that runs `kg`.
- Docs: `kg/README.md` (extractor table), `AGENTS.md` kg section
  (`kg build --scip` / staleness warning), `doc/planning/knowledge-graph.md`
  (§7.6, §9 Phase 2 marked done for the code-graph source).

## Non-Goals

- No CALLS edge inference from SCIP occurrences.
- No MCP server, no graph DB backend (decisions of 2026-12-01/12-04 stand).
- No reading codebase-memory-mcp's SQLite index (§7.1: unversioned schema).
- No changes to `blitzortung-srv`; the `scip` crate stays out of the release
  binaries (principle 7).
- Data-format edges (`build_row`→`parse_row`) remain authored in concepts.

## Migration plan

None needed: dev-only tooling, no user-facing behaviour. Developers and CI
need the rust-analyzer component installed; without an index file, `kg`
behaves exactly as before (plus the stale-index warning never fires).
