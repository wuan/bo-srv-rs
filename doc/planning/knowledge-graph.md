# Planning: a project knowledge graph for agentic planning and development

Status: **exploration / draft** (2026-11-27)
Scope: bo-srv-rs first, designed so it can be reused for other repositories.

This document collects the information and the open design space for adding a
knowledge graph that coding agents (Claude Code and others) can query while
planning and implementing changes. It is deliberately explorative: options are
listed with trade-offs, a direction is proposed, and the parts that must be
validated by experiment are called out explicitly (see
[Experiments](#7-experiments-and-evaluation)).

Constraints given up front:

- The **source of truth is structured text under version control**, which is imported into the graph.
- The graph lives in an **embedded** graph database (no server process to operate).
- Agents access it **locally**, probably via an **MCP server**.

---

## 1. Problem: what do agents actually struggle with here?

A knowledge graph is only worth its maintenance cost if it answers questions
that `grep`, `Read` and a good `CLAUDE.md` answer badly. Observations from this
repository:

| Observation (bo-srv-rs today) | Consequence for an agent |
| --- | --- |
| ~26k lines of Rust, 7 binaries, 610 tests, 3 OpenSpec capabilities, 3 archived changes | Small enough that code navigation is not the bottleneck; *cross-artifact* navigation is. |
| The code is a **port of the Python `blitzortung` package**; ~25 source comments reference Python modules (`blitzortung/service/base.py`, `blitzortung/db/query.py`, …) | "What is the Python counterpart / what is not ported yet / where does behaviour intentionally differ?" can only be answered by grepping prose comments. |
| OpenSpec requirements and scenarios mention code identifiers in backticks (`get_local_clusters` ×6, `data_area` ×4, `strike_clusters`, `bo-servicelog-stats`, …) | Links exist but are implicit text; they are not checked and break silently. |
| **No test references a spec scenario.** Scenario ↔ test correspondence exists only through naming (*"Transitive overlap merges into one cluster"* ↔ `merge_overlapping_is_transitive`) | "Is requirement X covered by tests?" cannot be answered mechanically. |
| The `servicelog-query-type` change touched `service_log.rs`, `service.rs`, `stats/parse.rs`, `README.md`, `doc/service_setup.md`, `doc/jsonrpc_methods.md` | The *blast radius* of a concept (here: the servicelog row format) spans code, a second binary, and three docs. An agent planning such a change must rediscover this each time. |
| Settings resolve as CLI > env > INI > default, documented in a README table | Concept knowledge (a setting and all its spellings) is scattered across `config.rs`, `clap` derives, README and docs. |
| Design rationale lives in `openspec/changes/archive/*/design.md` | Decisions are recorded, but not findable by *the thing they decided about*. |

**Hypothesis:** the valuable part is not a code graph (call graphs and symbol
indexes are commodity, see §6) but a **traceability graph** that links *intent*
(capabilities, requirements, scenarios, decisions, concepts, Python origin) to
*implementation* (modules, functions, tests, binaries, docs) and keeps those
links machine-checked.

### Target questions (acceptance criteria for the whole effort)

Planning:

1. *Impact:* "I want to change the servicelog row format. Which code, tests, docs, binaries and requirements are affected?"
2. *Context:* "Give me everything relevant to strike clustering: requirements, decisions taken, Python origin, modules, tests."
3. *Precedent:* "Has a similar change been made before, and what was decided and why?"

Development:

4. *Traceability:* "Which tests verify scenario *Touching areas do not merge*?" and conversely "Which requirement does this test protect?"
5. *Gaps:* "Which requirements or scenarios have no test? Which Python modules have no Rust counterpart?"
6. *Consistency:* "Which spec or doc references an identifier that no longer exists?"

If the graph cannot answer these better than an agent with `grep` alone, it
fails. §7 turns these questions into a measurable evaluation.

---

## 2. Guiding principles

1. **Text is the truth; the database is a disposable index.** The graph DB is a build artifact (gitignored, rebuilt from text in seconds). Nothing important lives only in the DB. This makes the database choice cheap to revise later.
2. **Derive before you author.** Everything that can be extracted from code, specs, docs or git is extracted, not hand-maintained. Authored knowledge is limited to what no tool can infer (decisions, intent, concept boundaries, intentional deviations from Python).
3. **Links are checked.** A dangling reference is a lint error, in CI as well as for agents. Validation alone may justify the effort even before any agent uses the graph.
4. **Build on OpenSpec, don't compete with it.** OpenSpec already provides capabilities, requirements, scenarios and changes in structured Markdown. The graph indexes and connects them; it does not introduce a second spec format.
5. **Agents get high-level tools first, raw queries second.** Fixed tools (`impact`, `trace`, `context`) are predictable and token-efficient. A raw query escape hatch is for exploration.
6. **Writes go to text.** When an agent records new knowledge (a decision, a link), it edits the structured text files. The index is then rebuilt. The MCP server never mutates the DB as the source of truth.
7. **Keep it out of the product.** The tooling must not add dependencies (especially C++ build dependencies) to the `blitzortung-srv` crate. It is a separate crate, a separate workspace member, or a separate repository.

---

## 3. Information model

### 3.1 Layers (by where the information comes from)

| Layer | Source | Maintained by | Examples |
| --- | --- | --- | --- |
| **L1 Authored knowledge** | new structured text files (`kg/` directory, see §4) | humans + agents, reviewed in PRs | decisions, concepts/glossary, Python-origin mapping and intentional deviations, invariants |
| **L2 Specs and docs** | `openspec/specs/**`, `openspec/changes/**`, `doc/*.md`, `README.md` | existing workflow (OpenSpec) | capabilities, requirements, scenarios, change proposals/designs/tasks, documented JSON-RPC methods and settings |
| **L3 Code facts** | Rust sources, `Cargo.toml` | extracted automatically | crate, binaries, modules, public items, test functions, CLI flags, JSON-RPC handler registrations, SQL tables touched |
| **L4 History** | git | extracted automatically | which commits/changes touched which files; co-change frequency |

The value is in the edges **between** layers. Most of these edges can be
extracted (backtick identifiers in specs → code items, file paths in `tasks.md`
→ modules, Python paths in comments → Python modules). Only the remainder has
to be authored.

### 3.2 Draft schema (node types)

| Node | ID scheme (draft) | Layer | Notes |
| --- | --- | --- | --- |
| `Capability` | `cap:strike-clustering` | L2 | = OpenSpec spec directory |
| `Requirement` | `req:strike-clustering/merged-cluster-shape` | L2 | slug from `### Requirement:` heading (see ID stability, §3.4) |
| `Scenario` | `scn:strike-clustering/merged-cluster-shape/union-without-holes-keeps-the-union-boundary` | L2 | from `#### Scenario:` |
| `Change` | `chg:2026-10-30-servicelog-query-type` | L2 | proposal + design + tasks; status active/archived |
| `Task` | `task:<change>/1.3` | L2 | from `tasks.md` checkbox items |
| `Decision` | `dec:servicelog-cluster-minute-length` | L1/L2 | from `design.md` sections or authored ADR-style files |
| `Concept` | `con:servicelog-row`, `con:minute-offset` | L1 | domain glossary entry; the hub nodes that make impact queries work |
| `Setting` | `set:webservice.port` | L1/L3 | with CLI/env/INI spellings and default |
| `RpcMethod` | `rpc:get_local_clusters` | L3/L2 | handler in code + section in `doc/jsonrpc_methods.md` |
| `DbObject` | `db:strike_clusters` | L3 | tables/columns from `tests/schema/*.sql` and SQL in code |
| `Binary` | `bin:bo-cluster` | L3 | from `Cargo.toml` `[[bin]]` |
| `Module` | `mod:clustering::base` | L3 | file-level |
| `Item` | `fn:clustering::base::merge_overlapping` | L3 | public and notable private items only (see §8 granularity) |
| `Test` | `test:clustering::base::tests::merge_overlapping_is_transitive` | L3 | unit and integration tests |
| `Doc` / `DocSection` | `doc:doc/jsonrpc_methods.md#interval_count-clusters` | L2 | heading-level granularity |
| `PyModule` / `PyItem` | `py:blitzortung/service/base.py` | L1/L3 | the Python origin. Can be extracted from the Python repo if it is available locally. |
| `Commit` | `git:a418f56` | L4 | optional, maybe only aggregated as co-change edges |

### 3.3 Draft schema (edge types)

| Edge | From → To | Typical source |
| --- | --- | --- |
| `HAS_REQUIREMENT`, `HAS_SCENARIO` | Capability → Requirement → Scenario | OpenSpec structure |
| `MODIFIES` / `ADDS` / `REMOVES` | Change → Requirement | OpenSpec delta specs |
| `HAS_TASK`, `TOUCHES` | Change → Task → Module/Doc | `tasks.md` (paths in backticks) |
| `DECIDES` | Decision → Concept/Requirement | `design.md`, authored |
| `MENTIONS` | Requirement/Scenario/DocSection → Concept/RpcMethod/DbObject/Item | backtick identifiers (extracted, fuzzy) |
| `IMPLEMENTS` | Module/Item → Requirement/RpcMethod | authored or inferred |
| `VERIFIES` | Test → Scenario/Requirement | **the missing link today**, see §4.3 |
| `PORTED_FROM` | Module/Item → PyModule/PyItem | source comments (extracted) + authored |
| `DEVIATES_FROM` | Item → PyItem (with reason) | authored. Valuable for a port project. |
| `CONFIGURES` | Setting → Binary/Module | `config.rs` / clap / README table |
| `READS` / `WRITES` | Item/Binary → DbObject | SQL strings in code (extracted) |
| `CALLS`, `CONTAINS`, `DEFINED_IN` | code structure | extracted (rust-analyzer/SCIP or `syn`) |
| `PRODUCES` / `CONSUMES` | Binary/Item → Concept (e.g. servicelog row) | authored. This is what links `bo-webservice` to `bo-servicelog-stats`. |
| `CO_CHANGES_WITH` | Module ↔ Module (weight) | git history |

Every edge carries **provenance**: `source_file`, `line`, `extractor`
(`openspec`, `backtick`, `comment-py`, `authored`, …) and `confidence`
(`exact` | `inferred`). Agents must be able to tell a checked fact from a
heuristic guess.

### 3.4 Identity and stability

- Spec nodes are keyed by heading slugs. **Renaming a requirement heading changes its ID** and breaks inbound authored links. Options: (a) accept it and let the linter report broken links (simplest); (b) optional explicit IDs in headings or HTML comments (`<!-- id: req-merge-overlap -->`), which OpenSpec may or may not tolerate (to check); (c) resolve old→new via git rename detection. Proposal: start with (a).
- Code item IDs use Rust paths. Moves and renames are caught by the linter in the same way.

---

## 4. Structured text format (the source of truth)

### 4.1 Options considered

| Format | + | − |
| --- | --- | --- |
| **Markdown + YAML front matter**, one node per file, typed links in front matter, prose body | human- and agent-readable; good diffs; body doubles as context for the agent; Obsidian/editor friendly | many small files; YAML pitfalls |
| Single/few YAML or TOML files with lists of nodes/edges | compact; easy to parse | merge conflicts; poor for prose; large files are unpleasant for agents to edit |
| JSONL entity/relation log (like the reference MCP "memory" server) | trivially machine-readable | not reviewable as prose; IDs and duplicates drift; append-only invites rot |
| RDF Turtle | standard, directly loadable into a triple store | verbose, unfamiliar to most contributors, noisy diffs |
| Wiki links in existing Markdown (`[[req:…]]`) | zero new files | untyped; pollutes user docs and OpenSpec files |
| Annotations in code (`// kg: verifies scn:…` or `#[doc(alias)]`) | link sits next to the code; survives moves | noise in product code; only works for code-side edges |

### 4.2 Proposal

- **L2 stays as it is.** OpenSpec Markdown, docs and README are parsed in place. No duplication.
- **L1 authored knowledge** goes into `kg/` as Markdown files with YAML front matter, one node per file, grouped by type:

  ```text
  kg/
    concepts/servicelog-row.md
    decisions/servicelog-cluster-minute-length.md
    python/service-base.md        # PyModule + mapping and deviations
    settings.yaml                 # tabular data stays tabular
  ```

  ```markdown
  ---
  id: con:servicelog-row
  type: Concept
  title: Servicelog row
  links:
    produced_by: [fn:service_log::build_row, bin:bo-webservice]
    consumed_by: [fn:stats::parse::parse_row, bin:bo-servicelog-stats]
    specified_by: [req:servicelog/servicelog-row-format]
    documented_in: [doc:README.md#servicelog, doc:doc/service_setup.md]
  ---
  One tab-separated line per recorded JSON-RPC request in
  `servicelog_YYYY-MM-DD`. 15 logical fields since change
  `chg:2026-10-30-servicelog-query-type`. Producer and parser must change
  together.
  ```

- **Tabular facts** (settings, the Python→Rust module map) may use a single YAML file per table instead of one file per row. This is to be decided per type.

### 4.3 The `VERIFIES` link (test ↔ scenario)

This is the highest-value missing edge. Options:

1. **Authored mapping file** (`kg/verification.yaml`: scenario → tests). Keeps product code clean but drifts easily.
2. **Doc comment on the test**: `/// Verifies: scn:strike-clustering/…/transitive-overlap-merges-into-one-cluster`. It sits next to the test, moves with it, and is cheap to extract. It costs one line per test.
3. **Inferred** (name similarity or embeddings, or an LLM pass proposing links), followed by human confirmation. The confirmed result is written back as (1) or (2).

A fourth option came up in discussion: a **proc-macro attribute** on the test
(`#[verifies("…")]`) that is validated at compile time.

**Decision (2026-12-01): attribute macro.** Bootstrapped by (3). The scale is
small: 29 scenarios in total (11 client-user-agent, 10 servicelog,
8 strike-clustering).

#### 4.3.1 `#[verifies]` design

> **Status (2026-12-01): implemented** in `crates/spec-model` (parser + ID
> resolution) and `crates/spec-link` (attribute). All 29 scenarios
> (`client-user-agent`, `servicelog`, `strike-clustering`) are linked from
> 32 tests. One deviation from the sketch below: the `include_bytes!`
> tracking constants are inserted into the function body instead of next to
> the function, so the attribute expands to exactly one item.
>
> The reverse check is implemented in `crates/kg` as `kg lint` (2026-12-01)
> and runs in CI with `--deny-warnings`. Checks: `unknown-link` and
> `invalid-link` (errors), and `unlinked-scenario`, `duplicate-link`,
> `removed-link` (a link to a requirement an active change removes) and
> `unparsed-file` (warnings). `unknown-link` overlaps with the macro on
> purpose: `kg` also sees code the current build does not compile, such as
> the `db-integration` suite. Links are collected with `syn` (already in the
> tree with `full` + `visit`, so no feature-unification rebuilds). Lines are
> looked up in the source text, because spans carry no line numbers without
> `proc-macro2/span-locations`, which would change the shared feature set.
>
> Linking surfaced three scenarios that were only partly verified. Each now
> has a test, checked by breaking the code it protects:
>
> - `servicelog/blocked-cluster-request-is-not-recorded` names four block reasons for both cluster methods; only a missing user agent was tested. Now covered by `cluster_requests_blocked_for_any_reason_are_not_recorded` (all four reasons, both methods, plus an allowed control request proving the log was live).
> - `client-user-agent/malformed-ios-user-agents-stay-blocked` was verified at the parsing level only. Now covered end to end by `malformed_ios_user_agents_are_blocked` (HTTP).
> - `client-user-agent/ios-client-keeps-its-accept-encoding` was verified for the header only. `ios_clients_in_the_android_downgrade_range_receive_gzip` (HTTP) now checks that `bo-ios-177` actually receives gzip.
>
> Takeaway for the knowledge-graph plan: the act of linking was itself a
> useful review. Mapping each scenario to a test exposed the gaps quickly, at
> a scale (29 scenarios) where it took minutes.

```rust
#[cfg(test)]
mod tests {
    use spec_link::verifies;

    #[verifies("strike-clustering/transitive-overlap-merges-into-one-cluster")]
    #[test]
    fn merge_overlapping_is_transitive() { ... }

    #[verifies(
        "client-user-agent/versioned-ios-user-agent-is-allowed",
        "client-user-agent/bare-ios-user-agent-is-blocked",
    )]
    #[test]
    fn user_agent_client_parsing() { ... }
}
```

Behaviour:

- **IDs** are `<capability>/<scenario-slug>`. The slug is derived from the `#### Scenario:` heading: lowercase, with non-alphanumeric runs turned into `-`. All 29 current scenario titles are unique even across capabilities. The macro still reports an error on ambiguity, and it also accepts `<capability>/<requirement-slug>` for requirement-level links.
- **Compile-time validation.** At expansion time the macro reads `openspec/specs/*/spec.md` relative to `CARGO_MANIFEST_DIR` and also the delta specs of **active** changes (`openspec/changes/<name>/specs/**`, not `archive/`). The second part makes test-first work during a change possible before it is archived. Scenarios under `## REMOVED Requirements` do not count. An unknown ID becomes a `compile_error!` that names the closest existing IDs (edit distance). rust-analyzer shows that error inline in the editor.
- **Rebuild tracking.** Cargo does not know that the macro read the spec files, so editing a spec would not invalidate cached expansions. The macro therefore emits `const _: &[u8] = include_bytes!("<abs path>/spec.md");` for every spec file it read. `include_bytes!` registers the files as dependencies with rustc, so editing a spec recompiles and re-validates the tests that link to it. The cost is negligible: the specs are small, the constant is unused, and it only exists in test builds. (`proc_macro::tracked_path` would be the clean API, but it is unstable.)
- **IDE integration.** The macro appends `#[doc = "Verifies **…**: WHEN … THEN …"]` to the test function. Hovering over the test in the editor then shows the scenario text it protects.
- **Pass-through.** Apart from the added doc attribute, the item is emitted unchanged. It works above or below `#[test]` / `#[tokio::test]`, in unit tests in `src/` and in `tests/*.rs`.

Not handled by the macro: the **reverse check** ("every scenario has a test").
A proc macro sees one item at a time, and the unit tests and each
`tests/*.rs` are separate test binaries, so no single compilation sees all
links. Writing side-effect files from the macro is unreliable, because
incremental compilation may skip re-expansion. The reverse check is therefore
a static scan: `#[verifies(...)]` is regular syntax and trivial to collect
with `syn` (in the `kg` CLI) or even with `grep`. It runs in CI as `kg lint`,
as a warning first and an error once the bootstrap is done.

Packaging:

- This turns the repository into a Cargo workspace: the root package `blitzortung-srv` plus `crates/spec-model` (a normal library with the spec parser, slugging and ID resolution) and `crates/spec-link` (`proc-macro = true`, depending on `spec-model`). The `kg` CLI reuses `spec-model`, so the macro and the linter can never disagree about IDs.
- `spec-link` is a **path dev-dependency** of `blitzortung-srv`, so it adds nothing to the release binaries. The crate is not published to crates.io, so the path dependency causes no publishing issue.
- `syn`/`quote`/`proc-macro2` are already in the dependency tree (syn 2 via serde/clap/tokio derives), so the extra compile cost is the small macro crate itself.

Open points:

- **Heading rewording breaks IDs.** This is intended: the build fails and names the replacement candidates. A bulk rename (`kg rename-scenario old new`) would help if it becomes frequent.
- **OpenSpec archive** moves delta scenarios into the main spec. The ID (`capability/scenario`) is independent of the change name, so links survive. For `MODIFIED` requirements whose scenario headings change during the archive, the build failure is the reminder.
- **Should `openspec validate` reject spec edits that orphan tests?** That is out of scope for OpenSpec. `cargo test` and `kg lint` cover it.

---

## 5. Architecture

```text
 structured text (git)                     derived (gitignored)
 ─────────────────────                     ────────────────────
 openspec/**  doc/**  README.md ─┐
 kg/** (authored)                ├─► extractors ─► graph model ─► embedded graph DB ─► MCP server (stdio)
 src/**  tests/**  Cargo.toml   ─┤      │              │                (index)              ▲
 git history                    ─┘      │              └─► lint report (CI)                  │
                                        └─► CLI: `kg build | lint | query | impact | trace` ─┘
```

Components:

- **Extractors** (one per source type): OpenSpec Markdown (heading structure), Markdown docs (headings and backtick identifiers), Rust code, `kg/` front matter, git log. Each emits nodes and edges with provenance.
- **Rust code extraction** options: `syn` (pure Rust, file-level, no type resolution; enough for modules, items, tests and attributes), **rust-analyzer SCIP export** (`rust-analyzer scip .`: precise symbols and references, heavier), or tree-sitter (language-agnostic, which matters if the tool is reused for the Python repository). Proposal: `syn` first, and SCIP only if `CALLS` edges turn out to matter.
- **Graph model + linter**: resolves references, reports dangling links, and reports gap queries (§1, Q5/Q6). It runs in CI and as `kg lint`.
- **CLI first, MCP second.** Every MCP tool is a thin wrapper over a CLI subcommand. Benefits: usable from CI, from Bash by any agent, debuggable by humans, and testable without an MCP client.
- **Freshness**: the corpus is small, so a full rebuild should take well under a second (to verify). The MCP server checks file mtimes / `git status` before each query and rebuilds when anything changed. No watcher daemon.

### 5.1 MCP tool surface (draft)

| Tool | Purpose | Answers |
| --- | --- | --- |
| `kg_search(text, types?)` | find nodes by name or full text | entry point |
| `kg_node(id)` | node + prose body + direct edges with provenance | Q2 |
| `kg_context(id, depth=2)` | curated neighbourhood for planning (requirements, decisions, code, tests, docs) | Q2, Q3 |
| `kg_impact(id \| path)` | reverse traversal: what depends on / co-changes with this | Q1 |
| `kg_trace(id)` | requirement ↔ scenario ↔ test ↔ code chain | Q4 |
| `kg_gaps(kind)` | untested scenarios, unported Python modules, dangling refs | Q5, Q6 |
| `kg_query(q)` | raw query in the DB's language (read-only) | exploration |
| `kg_propose_link(from, rel, to, why)` | returns the *text edit* to make (front matter or `#[verifies]` attribute); does not write the DB | principle 6 |

Output should be compact, ID-addressed, with file:line references, so that
agents can jump to `Read` directly and token cost stays low.

Alternative to MCP: a Claude Code **skill** that documents the CLI and lets
the agent call it via Bash. This is cheaper to build and works without an MCP
config. MCP wins when several different agents or clients should share the
tool. The CLI-first design keeps both open.

---

## 6. Technology options

### 6.1 Embedded graph database

The graph is a derived index of probably a few thousand to tens of thousands
of nodes, so performance is irrelevant at this scale. The relevant criteria
are: query language that LLMs write well, embedding in a Rust CLI, build
weight, maintenance outlook, and licence.

| Option | Query language | Embedding / build | Status (as of 2026-11) | Assessment |
| --- | --- | --- | --- | --- |
| **LadybugDB** (`lbug` crate; community fork of Kuzu) | Cypher | in-process; C++ core via `cxx`, large crate (~40 MB source), slow first build | Kuzu was archived in Oct 2025 after Apple's acquisition; Ladybug is the active community fork, frequent releases, no commercial backing | Best fit if raw Cypher for agents matters (LLMs write Cypher well). Has FTS + vector indexes. Fork-of-archived-project risk is mitigated by principle 1 (index is disposable). |
| **Oxigraph** | SPARQL (RDF) | pure Rust, mature | maintained | Solid and light, but RDF modelling plus SPARQL is less natural for agents and contributors than property graph plus Cypher. |
| **SQLite** (nodes/edges tables, recursive CTEs, FTS5) | SQL | `rusqlite`, bundled, ubiquitous | rock solid | What existing code-graph MCP servers use. Traversals are verbose, but the high-level tools hide that. Lowest risk. |
| **In-memory `petgraph`** (no DB) | none (Rust code) | trivial | — | Fine for fixed tools, but has no raw-query escape hatch. Good for the prototype phase. |
| CozoDB | Datalog | pure Rust | no commits since Dec 2024, considered discontinued | Excluded. |
| DuckDB + DuckPGQ | SQL/PGQ | C++ | extension maturity unclear | Not pursued unless analytics needs appear. |
| Newer Rust-native engines (e.g. Minigraf, Uni, LoraDB) | Datalog / Cypher | various | young; LoraDB is BUSL-1.1 | Watch only. |

Proposal: build the extractors against a small **internal graph model**
(in-memory). The DB backend is a sink behind a trait. Prototype with
`petgraph`/in-memory for the fixed tools, then add **LadybugDB** as the
primary backend for `kg_query` (Cypher), with **SQLite** as the fallback if
the `lbug` build weight or stability is a problem. Experiment E3 decides.

### 6.2 MCP server

- The official Rust SDK `rmcp` (modelcontextprotocol/rust-sdk) with stdio transport. Tokio-based, which matches this project's stack.
- Registered per project in `.mcp.json`, so every contributor's Claude Code picks it up.

### 6.3 Existing tools: build, adopt or combine?

| Tool | What it does | Fit |
| --- | --- | --- |
| CodeGraph, codebase-memory-mcp | tree-sitter → SQLite code graph (symbols, calls, imports) exposed via MCP | Covers L3 code structure well. Does **not** cover specs, decisions, Python origin, or test↔scenario. Could be used *alongside*: our graph does intent and traceability, theirs does call graphs. |
| Reference MCP "memory" server | JSONL entity/relation store written by the agent | Agent-written memory, unreviewed, no extraction. Opposite of principles 1–3. |
| Graphiti / Cognee-style agent memory | LLM-extracted temporal knowledge graphs | Heavy, needs LLM in the loop for ingestion, not source-controlled. |
| OpenSpec itself | specs and changes as structured Markdown, `openspec validate` | The L2 backbone. Our tool is complementary. |

**Before building, run E0 (§7):** evaluate one code-graph MCP server on this
repository for a day. If its code layer is good, the custom tool can skip
`CALLS`-level code extraction entirely and focus on L1/L2 plus cross-links.

---

## 7. Experiments and evaluation

| # | Experiment | Question it answers | Exit criterion |
| --- | --- | --- | --- |
| E0 | Try an existing code-graph MCP server on bo-srv-rs | How much of Q1–Q6 is already covered by off-the-shelf tooling? | List of questions it answers / fails |
| E1 | Hand-write the graph for **one** past change (`servicelog-query-type`) as `kg/` files plus `#[verifies]` attributes | Is the schema expressive enough? How much authoring is needed vs. extractable? | Q1 and Q4 answerable from the hand-built data; % of edges that were extractable |
| E2 | Extractor prototype (OpenSpec + backtick refs + `syn` + Python-path comments) with an in-memory graph and `kg lint` | What is the precision of extracted `MENTIONS`/`PORTED_FROM` edges? How many dangling refs exist today? | Lint report on the current repo; precision of extracted links ≥ ~90% on a sample |
| E3 | Load the same graph into LadybugDB and into SQLite | Build time and weight, binary size, ergonomics of Cypher vs. SQL for the 6 target queries; can agents write correct ad-hoc queries? | Decision on backend |
| E4 | **A/B with agents**: replay 3–5 historical tasks (the three archived OpenSpec changes plus 1–2 others) with and without the MCP server | Does it help? Measure: files missed (vs. the actual diff), tool calls, tokens, wall time, correctness of the plan | Measurable improvement on impact/coverage questions, otherwise stop or shrink scope |
| E5 | Bootstrapping `VERIFIES`: LLM-proposed scenario→test links for existing tests | Effort and precision of the bootstrap | Reviewed PR with links for all current scenarios |

E4 is the decisive experiment. Since the archived changes record exactly which
files were touched (`tasks.md` plus the git diff), they make a ready-made
ground truth for "did the agent find everything it needed to change?".

### 7.1 E0 result: codebase-memory-mcp on bo-srv-rs (2026-12-01)

Setup: codebase-memory-mcp v0.12.1 (MIT), checksum-verified release binary,
driven through its CLI (no MCP client registration), index in a scratch
cache. Indexing the whole repository took **2 s**: 2,930 nodes, 14,066 edges
(Rust code, Markdown sections, SQL, CI files). Evidence came from CLI queries
plus read-only inspection of its SQLite index.

| Question | Verdict | Evidence |
| --- | --- | --- |
| Q1 impact | **partial** | Callers of `build_row` are complete (27, including tests and the path through `main`). Name-based resolution adds false edges, e.g. `kg`'s `scan_source` as a caller of `parse_row` (via `syn::parse_file` vs. `stats::parse_file`), and `str::is_empty` resolved to `Row::is_empty`. The *format coupling* between producer `build_row` and parser `parse_row` is absent: no path connects them. Git co-change edges (`FILE_CHANGES_WITH`) are a real signal (e.g. `README.md` ↔ `src/stats/render.rs`, score 0.80), but none exist for `src/service_log.rs`. Text search over code and docs (`search_code`) finds `SERVICELOG_FIELDS` in the parser, the archived change and `AGENTS.md`. |
| Q2 context | **partial** | Structural and text search work well. Doc→code `MENTIONS` (375) mostly target files or folders; symbol targets come from name matching and are often wrong (section "Architecture" → `from_line`). There is no capability concept. |
| Q3 precedent | **no** | The ADR is one free-form document per project (PURPOSE/STACK/…), not decisions addressable by topic; none exists here. Archived OpenSpec changes are reachable only through text search. |
| Q4 traceability | **partial** | Tests calling `merge_overlapping` are found via `CALLS` (functions carry `is_test`). Test→scenario links are not: the `#[verifies("…")]` strings are stored verbatim in each function's `decorators` property but never resolved. Scenario sections have only structural `DEFINES` edges. |
| Q5 gaps | **no** | "Scenarios without tests" cannot be expressed; there are no Python-origin nodes. |
| Q6 consistency | **partial** | A `doc_link_unresolved` table records doc references that do not resolve: 16 *missing* (e.g. README's `Config.get_username()`, a Python name), 30 *ambiguous*, 19 *external*. Spec ↔ test consistency is not covered (that is `kg lint`). |

Further observations:

- Archived changes and the `spec-model` test fixtures are indexed as peers of the live specs, with no notion of active vs. archived.
- Not evaluated: MCP mode with a real agent session, semantic search quality, and the CBM Lens UI.

Conclusions for this plan:

1. **The code layer (L3) is a commodity.** Call graphs, symbol search and co-change are good enough and fast. `kg` will not extract `CALLS`-level code structure; the `syn` scan stays limited to `#[verifies]` attributes and similar markers.
2. **The intent layer is the gap, as hypothesised in §1.** Capabilities, requirements, scenarios, the test↔scenario links, decisions by topic, concepts such as the servicelog row, and the Python origin are missing or text-only. This is `kg`'s scope.
3. **Use both side by side.** An agent can use codebase-memory-mcp for "who calls X" and `kg` for "which requirement, scenario, decision or concept does X belong to". Reading its SQLite index from `kg` would couple us to an unversioned internal schema, so `kg` does not.
4. **Ideas worth taking over:** recording *unresolved* doc references as a first-class lint result (planned for the backtick extractor in Phase 2), and git co-change as a weighted `CO_CHANGES_WITH` edge (already in §3.3).

### 7.2 E1 result: hand-built `kg/` for `servicelog-query-type` (2026-12-01)

Built: `kg/README.md` (format reference: reference kinds and link fields),
`kg/concepts/servicelog-row.md` and `kg/concepts/background-query.md`. They
hold 40 typed references; a throwaway resolver (not yet part of `kg lint`)
resolves 39 of them against the repo. The remaining one is the Python origin,
which cannot be checked without the Python repository. A negative test
confirmed it reports broken `fn:`, `doc:` and `spec:` references.

**Q1 (impact): answerable.** Starting at `con:servicelog-row` and following
its links, its `related` concept, the `#[verifies]` tests of its
requirements, and code-graph users of its types reaches **all 14 files** that
commit `f60ce37` touched, plus one unchanged file (`src/bin/bo-webservice.rs`,
the producing binary). For comparison, E0's call graph reached only the
producer side, and text search added the parser and some docs. Two caveats:

- The recall is **inflated by hindsight**: the concepts were written knowing the diff. The fair test is E4 (an agent planning an unseen change).
- `src/stats/mod.rs` is reached only through the code layer (it uses `ServiceLogRow`), so the impact walk needs a code graph for completeness. This confirms E0's "use both side by side".

**Q4 (traceability): already answerable** without `kg/`: the change's
requirements and scenarios link to their tests through `#[verifies]`, and
`kg lint` reports 29/29.

**Authored vs. derivable.** Classifying the 40 references by what could
produce them:

| Source | References | Examples |
| --- | --- | --- |
| must be authored | 8 (20%) | the seeds `build_row`, `parse_row`, `LocalQuery::is_offline`; README sections as the primary docs; the `related` concept links; the `client-user-agent` requirement |
| derivable exactly | 25 (62%) | the other `servicelog` requirements (from one concept → capability mapping); other producers and consumers (code graph from the seeds); all `decided_in` (decisions of changes that modify the concept's requirements); `ported_from` (comment citing `base.py`); callers of `is_offline` |
| derivable by heuristic | 7 (18%) | docs linking to the README section or mentioning `servicelog_YYYY-MM-DD`; `fixtures_in` from string literals with ≥ 14 tabs |

Derivation would also have been **more complete than authoring**: the
change's sixth decision (metric tag `type=G|C`) concerns `access_metric_key`,
which the concept lists as a producer, but it was missed in `decided_in`. So
an authored concept should be small (seeds, primary docs, related concepts,
prose) and the rest derived.

**Schema findings** (fold into §3 before Phase 2):

1. **IDs:** use the implemented `spec-model` scheme, `spec:<capability>/<slug>` (identical to the `#[verifies]` ID), instead of the draft `req:`/`scn:` three-level IDs in §3.2.
2. **Decisions need no `kg/` files.** The bold-lead paragraphs under `## Decisions` in `design.md` are addressable as `dec:<change>/<slug>` and extractable. The `Non-Goals` items marked "decided:" are decisions too, which a bold-lead extractor would miss.
3. **New edge types** used here but missing in §3.3: `documented_in`, `fixtures_in`, `defined_by`, and a concept → capability mapping (to derive `specified_by`).
4. **Concepts expose spec gaps.** The full row format is specified only in the README table, and the background/interactive rule only in code. Both are candidates for OpenSpec requirements, which the concepts would then link to.
5. **Concepts carry what no graph holds:** "writer and parser change in the same commit", "compatibility is a per-change decision", "count logical fields, not tabs". That prose is the most valuable part for an agent and has no derivable equivalent.

Side finding: the module doc of `src/service_log.rs` still says only the three
grid methods are logged. That doc went stale in this very change: a
`documented_in` link from the concept to module docs would have flagged it.

Recommended next step (Phase 2): turn the resolver into `kg lint` checks for
`kg/` files (broken references, as errors), then add `kg impact <concept>`,
which combines authored links with derived ones (OpenSpec, `#[verifies]`,
`design.md` decisions). Leave the code-graph part to an external code graph
at first.

---

## 8. Open questions and risks

Design:

- **Granularity of code nodes:** file/module level only, or items? Item-level makes `VERIFIES` and `IMPLEMENTS` precise but grows the graph and the extraction effort.
- **Python origin:** is the Python `blitzortung` repository available locally to extract `PyModule`/`PyItem` nodes, or are they authored stubs?
- **Concept nodes** are the hubs that make impact queries work, and they are authored. Who keeps them current? Options: an OpenSpec `tasks.md` rule ("update affected `kg/` concepts"), a check in `kg lint` that flags concepts whose linked code changed in a PR without touching the concept file.
- **ID stability** for spec headings (§3.4).
- **OpenSpec integration:** add rules to `openspec/config.yaml` (e.g. proposals must name affected concepts; tasks must name the `#[verifies]` test for each new scenario)?
- **Scope of reuse:** bo-srv-rs only, or a generic tool for several repos (e.g. the Python `blitzortung` project too)? This affects the extractor choice (`syn` vs. tree-sitter) and where the tool lives.

Risks:

- **Stale authored knowledge is worse than none.** Mitigation: minimise authored layer, lint in CI, provenance and confidence on every edge.
- **Over-engineering for a repo this size.** At ~26k LOC, grep plus a good `CLAUDE.md` may get most of the way. E4 must show a real benefit before investing beyond E2. Note that E2 (the linter) delivers value even without agents.
- **Build weight of the DB**: LadybugDB's C++ core is a heavy build. It is isolated by principle 7 and the backend trait.
- **Fork maturity**: LadybugDB is a young community fork. This is mitigated because the index is disposable and a SQLite fallback exists.
- **Token cost**: a verbose `kg_context` can cost more tokens than targeted reads. Outputs need budgets and truncation.

Also missing today, independent of the graph: the repository has **no
`CLAUDE.md`/`AGENTS.md`**. A short one (build/test commands, OpenSpec
workflow, the Python-port context, pointers to `doc/`) is a cheap baseline.
E4 should compare against it, not against nothing.

---

## 9. Proposed phasing

| Phase | Deliverable | Gate |
| --- | --- | --- |
| 0 | `CLAUDE.md` baseline; E0 (off-the-shelf code graph trial). **Done:** the baseline as a tool-agnostic `AGENTS.md` (Claude Code reads it when no `CLAUDE.md` exists), plus `openspec/config.yaml` task rules that keep `#[verifies]` links complete. **Done:** E0 (§7.1): the code layer is covered off the shelf, the intent layer is not | — |
| 1 | Schema v0 + hand-built `kg/` for one change (E1). **Done** (§7.2): `kg/` format plus two concepts. Q1 is answerable (14/14 files, hindsight-biased) and Q4 already is; ~20% of references must be authored, the rest are derivable | schema covers Q1–Q6 for that change |
| 2 | `kg` CLI: extractors + in-memory graph + `kg lint` in CI (E2); `spec-link` macro + bootstrap `#[verifies]` links (E5). **Done:** `spec-link`, all 29 scenarios linked, `kg lint` for spec ↔ test links in CI. **Open:** further extractors (backtick refs, Python origin, `tasks.md` paths) and the in-memory graph | lint is green and useful on its own |
| 3 | DB backend spike (E3) + MCP server (`rmcp`, stdio) with the tools from §5.1 | backend decision |
| 4 | Agent A/B evaluation (E4) | go / shrink / stop |
| 5 | Workflow integration: OpenSpec rules, `kg_propose_link`, reuse for other repos | — |

---

## 10. References

- OpenSpec in this repo: `openspec/specs/`, `openspec/changes/archive/`
- Kuzu archive and the LadybugDB fork: <https://thedataquarry.com/blog/from-kuzu-to-ladybug/>, <https://gdotv.com/blog/kuzu-legacy-embedded-graph-database-landscape/>
- `lbug` crate (LadybugDB Rust binding): <https://crates.io/crates/lbug>, <https://github.com/LadybugDB/ladybug-rust>
- Embedded and Rust graph DB landscape: <https://gdb-engines.com/compare/embedded-graph-databases/>, <https://gdb-engines.com/compare/rust-graph-databases/>
- Official Rust MCP SDK: <https://github.com/modelcontextprotocol/rust-sdk>
- Code-graph MCP servers: <https://github.com/DeusData/codebase-memory-mcp>, paper <https://arxiv.org/html/2603.27277v1>, CodeGraph overview <https://agentpedia.codes/blog/codegraph-guide>
