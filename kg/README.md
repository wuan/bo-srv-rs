# kg/: authored project knowledge

Knowledge that no tool can derive from the code, the OpenSpec specs, the docs
or git: domain **concepts** that span several files, and the links that make
"what does changing X affect?" answerable. Everything derivable stays where it
is and is extracted (see `doc/planning/knowledge-graph.md`, §3 and §7.2).

Status: draft format from experiment E1. `kg lint` checks these files: the
front matter must use the subset below (flat keys, block lists), and every
reference must resolve. `kg build` extracts them, with the OpenSpec specs,
changes, decisions and `#[verifies]` tests, into the knowledge graph
(`target/kg/graph.json`); `kg impact <concept or path>` traverses it.
`kg lint --base <rev>` notes concepts whose links point at lines changed
since the merge-base with `<rev>` (the item, the section, or for `file:`,
`bin:` and `cap:` links the whole file) while the concept file did not (CI does this on pull
requests, as annotations that never fail the build).

## Files

One node per Markdown file, YAML front matter for the typed links, prose body
for what an agent should know before touching the concept.

```text
kg/
  concepts/<slug>.md    # id: con:<slug>
```

Decisions are **not** authored here: they already live in each change's
`design.md` (a bold-lead paragraph or a `###` heading under `## Decisions`,
or a "decided:" item under Non-Goals) and are referenced as `dec:`, below.

## References

Every reference carries a kind prefix, so each one can be resolved and
linted.

| Prefix | Target | Example |
| --- | --- | --- |
| `spec:` | OpenSpec requirement or scenario; the rest is exactly the `#[verifies]` ID | `spec:servicelog/the-access-metric-key-tags-the-query-type` |
| `con:` | concept in `kg/concepts/` | `con:servicelog-row` |
| `chg:` | OpenSpec change (active or archived) | `chg:2026-10-30-servicelog-query-type` |
| `dec:` | decision in a change's `design.md`: `<change>/<slug of the bold lead, heading or Non-Goal item>` | `dec:2026-10-30-servicelog-query-type/query-type-as-column-6-not-appended-at-the-end` |
| `fn:` / `type:` / `const:` | Rust item by module path below `src/` (`Type::method` for methods) | `fn:stats::parse::parse_row` |
| `bin:` | binary target from `Cargo.toml` | `bin:bo-servicelog-stats` |
| `file:` | repository-relative path | `file:src/map/svg.rs` |
| `doc:` | Markdown file plus optional heading anchor | `doc:README.md#file-format` |

## Link fields

| Field | Meaning |
| --- | --- |
| `specified_by` | requirements or scenarios that pin the concept's behaviour |
| `defined_by` | the code item that implements the concept's rule |
| `produced_by` / `consumed_by` | code items or binaries that write / read the concept |
| `documented_in` | docs that must be updated when the concept changes |
| `not_documented_in` | doc sections reviewed and found unrelated, so `kg gaps unlisted-doc` stops suggesting them; a dismissal, not a link: `kg impact`, `kg trace` and `stale-concept` ignore it, `kg lint` warns when a section is in both lists |
| `fixtures_in` | files with literal examples (test data) that break when the concept changes |
| `decided_in` | decisions that shaped the concept |
| `related` | other concepts an impact analysis should also visit |
| `capability` | planned: the OpenSpec capability the concept belongs to, from which `specified_by` is derived (see `doc/planning/knowledge-graph.md` §3.3) |

Not authored, because they can be derived: the changes that touched a concept
(from OpenSpec deltas of its `specified_by` requirements and from git), the
tests verifying it (from `#[verifies]`), and the callers of its code items
(from a SCIP code graph, see below).

## Extractors

| Extractor | Source | Nodes | Edges |
| --- | --- | --- | --- |
| `openspec` | `openspec/specs/`, active-change delta specs | Capability, Requirement, Scenario | `HAS_REQUIREMENT`, `HAS_SCENARIO` |
| `openspec` | `openspec/changes/` and its archive | Change | `MODIFIES`, `REMOVES` |
| `design` | each change's `design.md` | Decision | `HAS_DECISION` |
| `verifies` | `#[verifies]` in scanned sources | Test | `VERIFIES` |
| `authored` | `kg/concepts/` | Concept, plus resolving targets | `CAPABILITY`, the link fields |
| `scip` | `target/kg/index.scip` (rust-analyzer SCIP export) | Item nodes for referenced symbols | `REFERENCES`, `CALLS` |

`CALLS` edges are a subset of `REFERENCES`: an occurrence is a call when the
character after the symbol in the source is `(` (skipping whitespace).

The `scip` extractor reads `target/kg/index.scip` when it exists (produced by
`rust-analyzer scip . --output target/kg/index.scip`, ~21 s on this repo) and
adds `REFERENCES` edges from each occurrence's enclosing symbol to the
referenced symbol. `kg` warns when the index is older than the newest file
under `src/` (stale index). `kg lint` does not check `REFERENCES` edges: they
come from the compiler's own resolution, not from human-authored text.
