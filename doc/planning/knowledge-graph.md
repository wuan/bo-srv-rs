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

> **Decision (2026-12-01): bo-python is history, not a reference.** The
> project was built from [bo-python](https://github.com/wuan/bo-python), which
> stays archived while this project gets new features. The graph therefore has
> no Python-origin nodes: the `py:` reference kind, the `ported_from` field and
> `kg lint --python` were removed again in Phase 2, and "which Python modules
> are not ported?" is no longer a target question. Python citations in code
> comments stay as history. Python-related findings in §1 and §7 are kept as
> the record of what was analysed at the time.

> **Decision (2026-12-04): CLI, no MCP server.** Agents reach the graph
> through the `kg` CLI, documented in `AGENTS.md`, not through an MCP server.
> Every agent used on this repository has a shell; the index rebuilds in well
> under a second, so a long-running process keeps nothing warm worth keeping;
> and a CLI is usable from CI and by humans, testable without a client, and
> costs no tool definitions in every session's context. MCP is reconsidered
> only if E4 shows that agents do not use the CLI, or a client without a shell
> needs access. The "probably via an MCP server" constraint above is kept as
> the record of the starting point; §5, §6.2 and §9 are updated.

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
2. *Context:* "Give me everything relevant to strike clustering: requirements, decisions taken, modules, tests."
3. *Precedent:* "Has a similar change been made before, and what was decided and why?"

Development:

4. *Traceability:* "Which tests verify scenario *Touching areas do not merge*?" and conversely "Which requirement does this test protect?"
5. *Gaps:* "Which requirements or scenarios have no test?" (The original second half, "which Python modules have no Rust counterpart?", was dropped with the decision above.)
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
6. **Writes go to text.** When an agent records new knowledge (a decision, a link), it edits the structured text files. The index is then rebuilt. The CLI never mutates the DB as the source of truth.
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

### 3.2 Schema (node types)

Revised after E1 (§7.2). The file format of authored nodes, with every
reference kind and link field, is in `kg/README.md`.

| Node | ID scheme | Layer | Notes |
| --- | --- | --- | --- |
| `Capability` | `cap:strike-clustering` | L2 | = OpenSpec spec directory |
| `Requirement`, `Scenario` | `spec:strike-clustering/merged-cluster-shape` | L2 | `spec:` + the `spec-model` ID `<capability>/<slug>`, identical to the `#[verifies]` ID; slug from the `### Requirement:` / `#### Scenario:` heading (see ID stability, §3.4) |
| `Change` | `chg:2026-10-30-servicelog-query-type` | L2 | proposal + design + tasks; status active/archived |
| `Task` | `task:<change>/1.3` | L2 | from `tasks.md` checkbox items |
| `Decision` | `dec:2026-10-30-servicelog-query-type/query-type-as-column-6-not-appended-at-the-end` | L2 | extracted from the bold-lead paragraphs under `## Decisions` in `design.md`, plus the "decided:" items under `Non-Goals`; no authored decision files |
| `Concept` | `con:servicelog-row` | L1 | authored in `kg/concepts/`; the hub nodes that make impact queries work |
| `Setting` | `set:webservice.port` | L1/L3 | with CLI/env/INI spellings and default |
| `RpcMethod` | `rpc:get_local_clusters` | L3/L2 | handler in code + section in `doc/jsonrpc_methods.md` |
| `DbObject` | `db:strike_clusters` | L3 | tables/columns from `tests/schema/*.sql` and SQL in code |
| `Binary` | `bin:bo-cluster` | L3 | from `Cargo.toml` `[[bin]]` |
| `Module` | `mod:clustering::base` | L3 | file-level |
| `Item` | `fn:clustering::base::merge_overlapping`, `type:stats::parse::ServiceLogRow`, `const:stats::parse::SERVICELOG_FIELDS` | L3 | module path below `src/`; public and notable private items only (see §8 granularity) |
| `File` | `file:src/map/svg.rs` | L3 | repository-relative path; for links that are about a whole file (e.g. test fixtures) |
| `Test` | `test:src/clustering/base.rs::tests::merge_overlapping_is_transitive` | L3 | functions with `#[verifies]`: the file relative to the root, then the module path inside it (unique without resolving crate module paths) |
| `Doc` / `DocSection` | `doc:doc/jsonrpc_methods.md#get_local_clusters` | L2 | file plus GitHub heading anchor |
| `Commit` | `git:a418f56` | L4 | optional, maybe only aggregated as co-change edges |

### 3.3 Draft schema (edge types)

| Edge | From → To | Typical source |
| --- | --- | --- |
| `HAS_REQUIREMENT`, `HAS_SCENARIO` | Capability → Requirement → Scenario | OpenSpec structure |
| `MODIFIES` / `REMOVES` | Change → Requirement/Scenario | OpenSpec delta specs; `MODIFIES` covers ADDED and MODIFIED sections (`spec-model` only separates removed entries) |
| `HAS_DECISION` | Change → Decision | `design.md` |
| `HAS_TASK`, `TOUCHES` | Change → Task → Module/Doc | `tasks.md` (paths in backticks) |
| `DECIDED_IN` | Concept → Decision | derived: decisions of changes that modify the concept's requirements; authored only for exceptions |
| `MENTIONS` | Requirement/Scenario/DocSection → Concept/RpcMethod/DbObject/Item | backtick identifiers (extracted, fuzzy) |
| `IMPLEMENTS` | Module/Item → Requirement/RpcMethod | authored or inferred |
| `VERIFIES` | Test → Scenario/Requirement | **the missing link today**, see §4.3 |
| `CONFIGURES` | Setting → Binary/Module | `config.rs` / clap / README table |
| `READS` / `WRITES` | Item/Binary → DbObject | SQL strings in code (extracted) |
| `CALLS`, `CONTAINS`, `DEFINED_IN` | code structure | extracted (rust-analyzer/SCIP or `syn`) |
| `PRODUCED_BY` / `CONSUMED_BY` | Concept → Item/Binary | authored seeds (e.g. `build_row`, `parse_row`), the rest derived via the code graph. This is what links `bo-webservice` to `bo-servicelog-stats`. |
| `DEFINED_BY` | Concept → Item | authored seed: the code that implements the concept's rule (e.g. `LocalQuery::is_offline`) |
| `SPECIFIED_BY` | Concept → Requirement/Scenario | derived from `CAPABILITY`, plus authored links into other capabilities |
| `CAPABILITY` | Concept → Capability | authored, one per concept; derives `SPECIFIED_BY` |
| `DOCUMENTED_IN` | Concept → Doc/DocSection | authored for the primary docs; others by heuristic (Markdown links to them, mentions of the concept's identifiers) |
| `FIXTURES_IN` | Concept → File | heuristic: string literals that look like instances (e.g. ≥ 14 tabs for a servicelog row) |
| `RELATED` | Concept ↔ Concept | authored |
| `CO_CHANGES_WITH` | Module ↔ Module (weight) | git history |

Every edge carries **provenance**: `source_file`, `line`, `extractor`
(`openspec`, `backtick`, `authored`, …) and `confidence`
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
    README.md                     # format reference
    concepts/servicelog-row.md    # one file per concept (E1)
    settings.yaml                 # planned: tabular data stays tabular
  ```

  The format reference is `kg/README.md`; `kg/concepts/servicelog-row.md` is
  the worked example from E1. Link fields are top-level front-matter keys
  (`produced_by:`, `documented_in:`, …), each a list of prefixed references.
  Decisions are not authored files (see §3.2).

- **Tabular facts** (e.g. settings) may use a single YAML file per table instead of one file per row. This is to be decided per type.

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
 kg/** (authored)                ├─► extractors ─► graph model ─► index (file or embedded DB)
 src/**  tests/**  Cargo.toml   ─┤                     │                      ▲
 git history                    ─┘                     ├─► lint report (CI)   │
                                                       └─► CLI: `kg build | lint | search | node | context | impact | trace | gaps | query`
                                                                 ▲
                                                 agents (Bash), CI, humans
```

Components:

- **Extractors** (one per source type): OpenSpec Markdown (heading structure), Markdown docs (headings and backtick identifiers), Rust code, `kg/` front matter, git log. Each emits nodes and edges with provenance.
- **Rust code extraction** options: `syn` (pure Rust, file-level, no type resolution; enough for modules, items, tests and attributes), **rust-analyzer SCIP export** (`rust-analyzer scip .`: precise symbols and references, heavier), or tree-sitter (language-agnostic, which matters if the tool is reused for the Python repository). Proposal: `syn` first, and SCIP only if `CALLS` edges turn out to matter.
- **Graph model + linter**: resolves references, reports dangling links, and reports gap queries (§1, Q5/Q6). It runs in CI and as `kg lint`.
- **CLI only** (decision at the top). Agents call `kg` through their shell, as `AGENTS.md` already tells them to do for `kg impact`. The same commands run in CI, are debuggable by humans, and are tested like any other library code.
- **Freshness**: the corpus is small, so a full rebuild should take well under a second (to verify). Each command compares source mtimes / `git status` with the index and rebuilds it when anything changed. No watcher daemon, no long-running process.
- **Startup cost**: `cargo run -p kg` checks the build on every call. Document `cargo install --path crates/kg` (or a wrapper script) for frequent use.

### 5.1 CLI surface (draft)

| Command | Purpose | Answers |
| --- | --- | --- |
| `kg search <terms> [--kind …]` | find nodes by ID or title; every term must match (exists) | entry point |
| `kg node <id>` | node + direct edges in both directions with provenance; suggests IDs when there is no such node (exists; prose body not yet) | Q2 |
| `kg context <id> [--depth 2]` | curated neighbourhood for planning (requirements, decisions, code, tests, docs) | Q2, Q3 |
| `kg impact <id \| path>` | reverse traversal: what depends on / co-changes with this (exists) | Q1 |
| `kg trace <id>` | requirement → scenario → test chain, plus touching changes and the concepts and code that specify it; starts at a capability, requirement, scenario, test, concept, or anything a concept links to (exists) | Q4 |
| `kg gaps [untested\|dangling]` | untested scenarios, dangling authored and `#[verifies]` refs, as a query; `kg lint` still fails the build (exists) | Q5, Q6 |
| `kg query <q>` | raw read-only query in the index's language | exploration |
| `kg propose-link <from> <rel> <to>` | prints the *text edit* to make (front matter or `#[verifies]` attribute); does not write the index | principle 6 |

Output should be compact, ID-addressed, with file:line references, so that
agents can jump to `Read` directly and token cost stays low. Every command
also takes `--json` for scripts.

If the backend is SQLite, `kg query` may not need to exist: with the schema
documented in `kg/README.md`, agents can run `sqlite3` on the index directly.

Commands are documented in `AGENTS.md` (one short section). A Claude Code
skill is an option if that section grows too long for always-loaded context.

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
primary backend for `kg query` (Cypher), with **SQLite** as the fallback if
the `lbug` build weight or stability is a problem. Experiment E3 decides.

### 6.2 MCP server (deferred)

Not built (decision at the top). If E4 or a shell-less client brings it back,
it would be a thin wrapper over the CLI commands of §5.1:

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
| E4 | **A/B with agents**: replay 3–5 historical tasks (the three archived OpenSpec changes plus 1–2 others) with and without the `kg` CLI (baseline: `AGENTS.md` without the `kg` section) | Does it help? Measure: files missed (vs. the actual diff), tool calls, tokens, wall time, correctness of the plan | Measurable improvement on impact/coverage questions, otherwise stop or shrink scope |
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
hold 42 typed references; a throwaway resolver (not yet part of `kg lint`)
resolves all 42, the two `py:` references against a checkout of
[bo-python](https://github.com/wuan/bo-python). Negative tests confirmed it
reports broken `fn:`, `doc:`, `spec:` and `py:` references.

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

**Q2 (context): answerable for the modelled area.** `con:servicelog-row`
plus its links gives the requirements, all six decisions with their rejected
alternatives, the writer and parser, docs, test fixtures, the Python origin
and the related stats concept. The prose adds the rules no link carries.
Strike clustering and the other areas have no concepts yet, so for them Q2 is
only as good as OpenSpec and a code graph.

**Q3 (precedent): partial; needs git history.** The row format changed in
five commits (`1c3614c`, `eb44a28`, `109d0b4`, `7738e62`, `f60ce37`), but only
the last went through OpenSpec, which the repository adopted on 2026-10-21.
Only that one has a `design.md` with decisions. The four earlier changes are
reachable only through git, as commits touching the concept's writer and
README together. So precedent needs the L4 git extractor (commits per
concept, via its `produced_by`/`documented_in` files), and for older changes
it yields what happened, not why.

**Q5 (gaps): partial.** "Scenarios without tests" is answered by `kg lint`
(none). "Python modules not ported yet" is not reliably answerable from what
the repository records. Rust comments and docs cite 27 bo-python modules,
which fails in both directions:

- 12 of bo-python's 37 modules are never cited, but several of them are ported (e.g. `builder/base.py` → `src/builder.rs`), so "uncited" does not mean "unported".
- Two citations point nowhere: `blitzortung/clustering/base.py` and `pdist.py` do not exist on bo-python's `main`, although `src/clustering/mod.rs` and `Cargo.toml` say the code was ported from `blitzortung.clustering`. Where that source lives is an open question.

Answering Q5 therefore needs an explicit, checkable `ported_from` per Rust
module, linted against a bo-python checkout like the `py:` references here.
(Superseded: bo-python is no longer followed, see the decision at the top, so
this half of Q5 was dropped and the `py:` references were removed.)

**Q6 (consistency): partial.** Broken references in `kg/` are detectable (the
resolver). Stale prose is not, in general: the wrong "which methods are
logged" sentence in `src/service_log.rs` surfaced only because it was read.
One class is cheap to catch, though: the same module doc's "Shutdown"
paragraph linked to a type that never existed, and `cargo doc` reported it as
a broken intra-doc link. Across the crate, `cargo doc` now reports one more
unresolved link (`NoopMetrics` in `src/bin/bo-webservice.rs`; the type exists,
only the path is missing) and seven links to private items. Running `cargo doc`
with `-D rustdoc::broken_intra_doc_links` in CI would keep that class at zero.

**Authored vs. derivable.** Classifying the 42 references by what could
produce them:

| Source | References | Examples |
| --- | --- | --- |
| must be authored | 9 (21%) | the seeds `build_row`, `parse_row`, `LocalQuery::is_offline`; README sections as the primary docs; the `related` concept links; the `client-user-agent` requirement; the Python row writer `write_results` (Rust comments cite only the tool name) |
| derivable exactly | 26 (62%) | the other `servicelog` requirements (from one concept → capability mapping); other producers and consumers (code graph from the seeds); all `decided_in` (decisions of changes that modify the concept's requirements); `ported_from` (comment citing `base.py`); callers of `is_offline` |
| derivable by heuristic | 7 (17%) | docs linking to the README section or mentioning `servicelog_YYYY-MM-DD`; `fixtures_in` from string literals with ≥ 14 tabs |

Derivation would also have been **more complete than authoring**: the
change's sixth decision (metric tag `type=G|C`) concerns `access_metric_key`,
which the concept lists as a producer, but the first version of the concept
missed it in `decided_in`. It is added now and counted above as derivable. So
an authored concept should be small (seeds, primary docs, related concepts,
prose) and the rest derived.

**Schema findings** (folded into §3 and §4.2):

1. **IDs:** use the implemented `spec-model` scheme, `spec:<capability>/<slug>` (identical to the `#[verifies]` ID), instead of the draft `req:`/`scn:` three-level IDs in §3.2.
2. **Decisions need no `kg/` files.** The bold-lead paragraphs under `## Decisions` in `design.md` are addressable as `dec:<change>/<slug>` and extractable. The `Non-Goals` items marked "decided:" are decisions too, which a bold-lead extractor would miss. (Phase 2 found a third form: `###` headings under `## Decisions`, used by `allow-ios-user-agent`.)
3. **New edge types** used here but missing in §3.3: `documented_in`, `fixtures_in`, `defined_by`, and a concept → capability mapping (to derive `specified_by`).
4. **Concepts expose spec gaps.** The full row format is specified only in the README table, and the background/interactive rule only in code. Both are candidates for OpenSpec requirements, which the concepts would then link to.
5. **Concepts carry what no graph holds:** "writer and parser change in the same commit", "compatibility is a per-change decision", "count logical fields, not tabs". That prose is the most valuable part for an agent and has no derivable equivalent.

Side finding: the module doc of `src/service_log.rs` said only the three grid
methods are logged; it went stale in this very change. It is fixed, together
with the "Shutdown" paragraph's link to a non-existent type (see Q6).

Recommended next step (Phase 2): turn the resolver into `kg lint` checks for
`kg/` files (broken references, as errors), then add `kg impact <concept>`,
which combines authored links with derived ones (OpenSpec, `#[verifies]`,
`design.md` decisions). Leave the code-graph part to an external code graph
at first.

### 7.3 Two more concepts, without OpenSpec coverage (2026-12-04)

Built: `kg/concepts/rpc-method-parameters.md` (names, order, required flags
and defaults of the data methods) and `kg/concepts/settings.md` (CLI > env >
INI > default). They replace the last hand-written "Coupled files" bullets in
`AGENTS.md`. All 44 new references resolve.

**The key difference to E1: nothing is derived.** Neither area has an OpenSpec
capability, so `kg impact` finds no requirements, no `#[verifies]` tests, no
changes and no decisions; it shows exactly the authored links. In E1, the
62% "derivable exactly" came from OpenSpec, which `kg` implements. Here the
derivable part needs a code graph, which `kg` does not have:

| Concept | References | must be authored | code graph | heuristic |
| --- | --- | --- | --- | --- |
| `rpc-method-parameters` | 26 | 8 (31%): the seed `method_spec`, the validation constants and `TimeConstraint` (another module, not reachable from the seed by calls), two primary doc sections, `related` | 10 (38%): `method_defaults`, `resolve_args`, `invoke` and the 7 handlers | 8 (31%): three more doc sections naming the parameters; the 5 files with literal positional `"params": [...]` arrays |
| `settings` | 18 | 3 (17%): the seed `Config`, the two primary doc sections | 11 (61%): the rest of `config.rs` and the 8 users of `Config` | 4 (22%): two more README sections naming `BO_*` variables; the two files with inline INI text |

So the authored share (17–31%, 25% combined) is close to E1's 21%, but today
`kg` cannot derive any of the rest for these concepts, so the concept files
carry all of it by hand, and nothing keeps those lists complete.

No usable ground truth exists in history for these two concepts: the commits
that changed parameters (`20d419f`, adding the cluster methods) also touched
the cache, metrics and integration tests, i.e. a broader "add a method"
change, and the settings commits predate the current layout.

Findings:

1. **Spec gaps decide how much `kg` can derive.** An OpenSpec capability for the JSON-RPC methods (parameters, defaults, errors, clamping) and one for settings would bring tests, changes and decisions into `kg impact`, and `#[verifies]` coverage into CI. `AGENTS.md` says wire compatibility "is specified in OpenSpec and `doc/`"; for the parameters it is only in `doc/`. **Closed (2026-12-04)** by the change `specify-rpc-parameters-and-settings`: new capabilities `rpc-parameters` (9 requirements, 17 scenarios) and `settings` (10 requirements, 20 scenarios), all scenarios linked to tests (66/66 overall). With `capability:` in the two concepts, `kg impact` now derives 26 and 30 spec entries, 17 and 27 tests, and the change with its decisions. Writing the specs also corrected nine doc and comment statements that contradicted the code, added four tests where only weak ones existed, and left six questionable behaviours deliberately unspecified (listed in that change's `design.md`).
2. **Without specs, the code graph is the bottleneck.** The `consumed_by` lists (handlers, users of `Config`) are what a call graph produces; written by hand they drift.
3. **Writing a concept is also a review.** It surfaced that out-of-range times are silently clamped (`TimeConstraint::enforce`), that extra positional values are ignored, and that the README's config-file docs had no heading of their own (they sat under "LSP framing mode"; now `### Configuration`).
4. **The `cargo doc` broken-link check is cheap and works.** Making broken intra-doc links an error (now a CI step) found two ambiguous module links (`pdist`, `aggregate`) and the unqualified `NoopMetrics` link. All three are fixed.

### 7.4 E4 pilot: agent A/B on two archived changes (2026-12-07)

Setup:

- **Tasks:** the archived changes `servicelog-query-type` (T1, ground truth `f60ce37`, 14 files) and `allow-ios-user-agent` (T2, `b0d215b`, 7 files). The change before them, `merge-overlapping-same-timestamp-clusters`, predates `openspec/`, so `kg` cannot run on its parent and it was left out.
- **Replay:** one detached worktree per task and arm, at the commit before the change, so the answer is not in the code. Both arms had the same project instructions (`AGENTS.md` without the `kg` sections, adapted to the old tree). Arm B also had the two `kg` sections, the release `kg` binary built from `1755d94`, and `kg/concepts/` copied from HEAD.
- **Prompt:** the proposal's *Why* and *What Changes* sections; the *Impact* section was withheld because it lists files. The deliverable was the list of files to edit (excluding `openspec/`), with a reason for each. Agents had to stay inside their worktree and stay out of git history.
- **Agents:** read-only Explore agents, "very thorough", one run per task and arm.
- **Scoring:** against the non-OpenSpec files of each change's commit.
- **De-leaking the concepts:** the concepts were written later, partly from T1's diff. For arm B, every reference that does not resolve in the old tree was removed mechanically (spec IDs, the change's decisions, capabilities): 11 to 14 per tree. Prose about the changes' own features was rewritten by hand: cluster rows, `query_type`, 15 fields, platform/version, the compatibility sentence, and the grid-only background rule. Code references all still resolved.

| Task | Arm | Recall | Precision | Tool calls | Tokens | Time |
| --- | --- | --- | --- | --- | --- | --- |
| T1 | A (no `kg`) | 11/14 | 11/11 | 14 | 57k | 82 s |
| T1 | B (`kg`) | 10/14 | 10/10 (12 with the two concept files it also proposed) | 13 | 79k | 81 s |
| T2 | A | 6/7 | 6/7 | 7 | 37k | 52 s |
| T2 | B | 6/7 | 6/7 | 6 | 40k | 47 s |

Findings:

1. **No measurable benefit for file discovery.** T2 was identical in both arms: same list, same miss (`src/stats/tests.rs`, where the commit only added an optional test), same defensible extra (a doc comment in `src/stats/mod.rs`). On T1, arm B missed one file more, and used ~40% more tokens.
2. **Arm B's extra miss on T1 was a setup error.** De-leaking dropped `src/map/svg.rs` from `fixtures_in` after a check for literal tab characters. The fixture `ISSUE_SAMPLE` writes them as `\t` escapes, so the link was right before the change. Arm A found that fixture by reading the code.
3. **Both arms missed the same three T1 files.** `src/map/ascii.rs`, `src/bin/bo-servicelog-stats.rs` and `doc/jsonrpc_methods.md` changed because of a design decision ("cluster queries are always interactive") and documentation the change chose to add. Neither is asked for by the task text. Files implied only by decisions made during the change are a limit for any file-prediction task, with or without `kg`.
4. **Where `kg` helped, qualitatively:** arm B took the background rule from `con:background-query` and named the trap the real change resolved (a local cluster request with `interval_count = 1` logs `minute_length = 10` and would count as background). It also proposed updating both concepts, which is the maintenance behaviour the workflow needs. Arm A reached most of the same point from the code.
5. **The pilot is weak evidence:** n = 1 per cell; detailed task texts (*What Changes* almost enumerates the edits) and thorough agents leave little headroom, with the baseline already at 79–86% recall; the old trees have no `#[verifies]` links, so test traceability, the largest part of the graph, was absent; T1's concept is derived from the same diff.

Decision: **shrink**. More extractors, a code-graph source and a DB backend wait until a better E4 shows a benefit. Concretely, that means vaguer, cross-cutting task texts (one sentence, e.g. "also log cluster requests"), at least three runs per cell, trees with `#[verifies]` links (changes after #94), and de-leaking checked with `kg lint` *and* by grepping for the escaped forms. `kg lint` (CI), the concept notes, and `kg trace`/`kg gaps` keep their value independent of this result; they did not need E4 to justify them.

### 7.5 E4 proper: one-sentence tasks, 3 runs per cell (2026-12-07)

Setup, changed from the pilot as §7.4 asked:

- **Tasks:** four of the six fixes in #101, each as one sentence that names the symptom, not the fix. Ground truth is the non-OpenSpec, non-`kg/` files of the matching sub-commit (`9a5b2d8`, `5b61d37`), split by hunk:

  | Task | Text | Ground truth |
  | --- | --- | --- |
  | T1 | When a StatsD prefix is configured, the service's metrics and the importers' metrics end up under the same name; fix this. | `src/metrics.rs`, `src/config.rs`, `src/cli/mod.rs`, `src/bin/bo-webservice.rs`, `README.md`, `doc/service_setup.md` |
  | T2 | Requests refused because an argument is not an integer should be logged as BLOCKED, like other refused requests. | `src/service.rs`, `README.md`, `doc/jsonrpc_methods.md` |
  | T3 | A JSON-RPC request that sends null for an optional parameter should get that parameter's default. | `src/jsonrpc.rs`, `README.md`, `doc/jsonrpc_methods.md` |
  | T4 | If ./blitzortung.conf exists but cannot be read, /etc/blitzortung.conf should still be tried. | `src/config.rs`, `README.md`, `doc/service_setup.md` |

- **Tree:** `d8b74ef` (parent of #101), exported with `git archive`, so there was **no git history** to leak from. It has `#[verifies]` links (66/66) and the concepts as they were before the fix, so **no de-leaking was needed**. Both arms lack `doc/planning/knowledge-graph.md`. Arm A also has no `kg/`, no `crates/kg`, and no `kg` sections in `AGENTS.md` or `README.md`; arm B has everything, with `kg` prebuilt.
- **Agents:** read-only Explore agents, "very thorough", **3 runs per task and arm** (24 runs), identical prompts apart from the directory. Deliverable as in the pilot: files to edit, excluding `openspec/`.
- **Scoring:** recall against the ground truth. Concept files that arm B proposed are counted separately, since arm A has none.

| Task | Recall A (3 runs) | Recall B (3 runs) | Tokens A / B (mean) | Tool calls A / B | Time A / B |
| --- | --- | --- | --- | --- | --- |
| T1 | 3, 3, 3 of 6 | 2, 4, 3 of 6 | 39k / 54k | 8.7 / 13.3 | 65 s / 96 s |
| T2 | 3, 3, 3 of 3 | 3, 2, 3 of 3 | 50k / 56k | 12.0 / 14.7 | 66 s / 84 s |
| T3 | 3, 3, 3 of 3 | 2, 2, 2 of 3 | 41k / 50k | 10.7 / 10.0 | 59 s / 65 s |
| T4 | 2, 2, 3 of 3 | 3, 3, 3 of 3 | 33k / 37k | 7.3 / 10.3 | 44 s / 52 s |
| **All** | **34/45 (76%)** | **32/45 (71%)** | **41k / 49k (+21%)** | **9.7 / 12.1** | **58 s / 74 s** |

Extra files were rare in both arms and always defensible: doc comments and a dispatch test in `src/jsonrpc.rs` and `src/transport.rs` for T2, and an optional test in `src/service.rs` for T3. Arm B proposed updating the concept in 11 of 12 runs. The real change updated the concept in all four tasks.

Findings:

1. **Still no measurable benefit for file discovery.** Overall recall is 71% with `kg` vs. 76% without, at about 21% more tokens and 27% more time. The difference is within noise, but it does not point towards `kg`.
2. **The concepts move recall in both directions, depending on what they list.** On T4, arm B found `README.md` in 3 of 3 runs (arm A in 1 of 3) because `con:settings` lists `README.md#configuration` in `documented_in`. On T3, arm B missed `README.md` in 3 of 3 runs (arm A found it in 3 of 3): `con:rpc-method-parameters` lists only `doc/jsonrpc_methods.md` sections, and the agents read that list as complete and called the README's "Validation" bullet optional. **An incomplete concept is worse than none**, the risk named in §8, now measured. The README's *Validation (base.py order)*, *Logging* and method-table sections belong in that concept's `documented_in`.
3. **T1 measures design choice, not discovery.** 5 of 6 runs per arm chose a new `import_prefix` setting rather than the real design (prefix holds the common part, each tool appends its name). That design does not touch `src/metrics.rs` or `src/bin/bo-webservice.rs`, which no run listed. A vague task with several valid designs does not have one file set to score against. Future tasks should have one obvious fix, or be scored against the agent's own design.
4. **The `kg` CLI was used only part of the time.** In arm B, some runs ran `kg impact`. One was denied by the permission classifier (`cargo run` builds) and two chose not to build, so those three read the concept files by hand. Most of the effect came from the concept *files*, not from the graph queries.
5. **Shared hint in both arms:** the archived `specify-rpc-parameters-and-settings/design.md` lists all four behaviours as "questionable, left unspecified". Most runs in both arms found it, which explains the high baseline on T2–T4 (the baseline is the arm without `kg`). It is historical truth, not a leak, but it leaves little headroom.
6. **Maintenance behaviour is the clearest gain:** arm B proposed the concept update in 11/12 runs, usually citing the `stale-concept` lint. Arm A cannot do this.

Decision: **stay at shrink.** Two runs of E4 now show no benefit for file discovery, so investing in more extractors, a code graph or a DB backend is not justified by E4. Concrete follow-ups:

- Complete `documented_in` of `con:rpc-method-parameters` with the README sections. **Done (2026-12-08):** `README.md#methods`, `#validation-basepy-order` and `#logging`.
- Consider a `kg lint` check that suggests doc sections mentioning a concept's `defined_by` items but not listed. That is cheap, and it addresses the failure mode in finding 2. **Done (2026-12-08), as `kg gaps unlisted-doc` rather than a lint note:**
  - **What it does:** it suggests sections of the Markdown files concepts already cite that share at least three *distinctive* backticked terms with the sections a concept lists (`crates/kg/src/doc_sections.rs`). A term counts when it is compound (it contains `_`, `.`, `:` or a digit) and occurs in at most eight sections.
  - **Why not the code names:** matching `defined_by` names would not have helped. The README's *Validation* section names none of them, only parameters such as `grid_base_length` and helpers such as `__to_int`.
  - **Why `kg gaps`:** precision is about half, too noisy for CI annotations.
  - **Replayed on the E4 tree (`d8b74ef`):** it suggests `README.md#methods` and `#validation-basepy-order` for `con:rpc-method-parameters`, two of the three sections arm B missed. On the current tree it suggests `README.md#metrics` for `con:settings`, which T1's real change edited; that section is now listed.
  - **Caveat:** the cutoff of eight was picked on this replay (six found only `#methods`, ten doubled the noise).
  - **First real triage (2026-12-08):** all 8 suggestions on `main` were read, together with the sections around them.
    - **Precision 3 of 8:** `#get_strikes` and `#get_strikes_grid` for `con:rpc-method-parameters`, and the README's Python-differences section for `con:settings`. The other 5 named the right file but the wrong concept, or shared only method names (`#grid-object`, `README.md#methods`).
    - **Recall is the bigger gap:** reading the suggested sections found 7 more that belonged and were not suggested. These were the other four method sections with parameter tables, plus *Usage logging*, *Metrics (optional)* and the row-format note among the Python differences for `con:servicelog-row`. The suggestions are a reason to read the neighbouring sections, not a list to accept or reject.
    - **Stale docs:** four README lines were wrong: the row as "13-column" (it has 15 fields), the access-metric example (no `type=` tag, and `region=3` with `data_area`), the city as "always followed by two tabs", and the module `service_log_stats` (now `stats`). Three were in sections no concept listed. The fourth was in `#file-format`, listed by `con:servicelog-row` but older than the concept. This is finding 2 again: what a concept does not list is not kept up to date.
    - **Grab-bag sections:** a 120-line section of unrelated bullets, once listed, made the suggestions noisier (8 → 12) and would have widened `stale-concept` notes to the whole section. Splitting it into `###` subsections, so concepts link only their bullet, fixed both.
    - **Dismissals:** rejected suggestions came back on every run, so concepts now record them under `not_documented_in` (`kg/README.md`). `kg gaps unlisted-doc` skips them, `kg impact`, `kg trace` and `stale-concept` ignore them, and `kg lint` resolves them like any reference and warns when a section is both listed and dismissed. With the 6 rejections recorded, the suggestions on `main` are down to 0.
- Make `kg` usable without a build in agent sessions, e.g. a prebuilt binary on `PATH` documented in `AGENTS.md`. **Done (2026-12-08):**
  - **`AGENTS.md`:** it now says `cargo run -q -p kg` only builds the dev tool into `target/` and is fine while planning a change. Two of the E4 runs had skipped `kg` for fear of building.
  - **Permission check, as a per-user setting:** the third run was stopped by Claude Code's permission check, which `AGENTS.md` cannot change. The fix is an allow rule for `cargo run -q -p kg -- *` and `cargo run -p kg -- *` in the user's own Claude Code settings. It is deliberately **not checked in**: the repository stays tool-agnostic and `.claude/` is gitignored. Whoever runs the next E4 has to set the rule up locally first, so the `kg` arm is not blocked again.
  - **Concept lists:** `AGENTS.md` also no longer says a concept lists "everything" that changes with it. It points to `kg gaps unlisted-doc` instead, since agents had taken the lists as complete.

### 7.6 codebase-memory-mcp as a source for `consumed_by` (2026-12-08)

Question: can a code graph derive the `consumed_by` lists that §7.3 found
drifting when written by hand?

- **Setup:** codebase-memory-mcp v0.12.1 again (still the latest stable release), checksum-verified, driven through its CLI with the index in a scratch cache (2.4 s, 3,742 nodes, 17,445 edges). For each concept, the non-test callers and users (`CALLS`/`USAGE` edges, depth 1 to 3) of its `defined_by` and `produced_by` items, compared per file with `consumed_by`. Every surprising hit was checked against the source.
- **Depth 2 is the useful setting.** Depth 1 misses the binaries, which call `Config::from_env` rather than the linked `from_env_with_diagnostics`. Depth 3 is mostly noise.

| Concept | Listed files found (depth 2) | Derived, not listed |
| --- | --- | --- |
| `con:settings` | 7 of 8 | 3, all real: `src/postgres.rs`, `src/dataimport/base.rs`, `src/stats/mod.rs` |
| `con:background-query` | 3 of 4 | 2, real: `src/stats/mod.rs` (`run` → `render_json` → `is_interactive`), `src/stats/day.rs` (through `aggregate` only) |
| `con:rpc-method-parameters` | 2 of 2 | none (4 false ones at depth 3) |
| `con:servicelog-row` | 0 of 2 | 6, all false |

Findings:

1. **It finds what the concepts miss where "consumes" means "calls or uses".** 12 of 16 listed files, plus 5 real consumers no concept listed. One of them, `src/stats/mod.rs`, is the file `kg impact` could not reach in §7.2. It also restates the background rule in its module docs, which is exactly what `con:background-query` says changes with the rule.
2. **It cannot see couplings through a data format.** `parse_row` reads what `build_row` writes, with no call between them. `con:servicelog-row`'s `consumed_by` stays authored.
3. **Name resolution fails in two systematic ways:**
   - **Wrong target:** `bo-servicelog-stats` is missed in every concept that lists it, because its `stats::run` and `stats::ServicelogStatsOptions::from_args` resolve to the functions of the same name in `src/cli/cluster_tool.rs`.
   - **Hubs:** every `.entry()` call, `HashMap::entry` inside `crates/kg` included, resolves to one `entry` in `src/service_log.rs`, which produced all six false `servicelog-row` hits. Generic names (`entry`, `run`, `parse`, `from_args`, `block_on`) are the risk.
4. **The derived lists also correct the prose.** Following them showed that `con:settings` was wrong twice: `bo-servicelog-stats` also has a CLI layer (`--dir`, specified in `settings`), and it reads the configuration silently.

**Done (2026-12-09):** rust-analyzer SCIP index integrated as the code-graph source (change `2026-12-09-scip-code-graph-for-kg`): `kg build` reads `target/kg/index.scip` (produced by `rust-analyzer scip . --output target/kg/index.scip`, ~21 s) and adds type-resolved `REFERENCES` edges, fixing both failure modes of §7.6 finding 3 (no hubs, no wrong targets). `kg impact` walks incoming `REFERENCES` of reached code items. Call sites are detected by checking whether the character after the occurrence in the source is `(`; those occurrences emit `CALLS` edges instead.

Decision (2026-12-08): **apply by hand, build nothing.** This is consistent with the shrink decision of §7.5 and with §7.1 conclusion 3:

- **Concepts updated:** `con:settings` lists `PostgresExecutor::build`, `HttpFileTransport::with_timeout`, `ServicelogStatsOptions::from_args` and `stats::resolve_dir`, and its prose is corrected. `con:background-query` lists `src/stats/mod.rs`. `src/stats/day.rs` is left out: it only calls `aggregate` and does not restate the rule.
- **If a later E4 shows that complete lists pay off:** a `kg gaps unlisted-consumer` like `unlisted-doc`, which calls the codebase-memory-mcp CLI when it is installed (Cypher at depth 2, `src/` only, no tests, generic names ignored) rather than reading its SQLite index. It would suggest, never fail CI.
- **Still not evaluated:** MCP mode in a real agent session.

### 7.7 E4 round 3: plan (draft, 2026-12-08)

Question: now that the concepts' lists are complete (§7.5 follow-ups, §7.6), does `kg` help an agent find what a change touches, and does it make the agent keep docs and concepts up to date? Rounds 1 and 2 could not separate the graph from gaps in the lists.

**Tasks.** Four changes that do not exist yet, one per concept. Each has one obvious fix, so scoring does not depend on a design choice (§7.5, finding 3). The task texts name the symptom or the wish, not the files:

| Task | Text | Concept | Expected reach (to be fixed by the reference implementation) |
| --- | --- | --- | --- |
| T1 | The size of the usage-log queue should be configurable in the config file and the environment, like the other webservice settings. | `con:settings` | `QUEUE_CAPACITY`, `Config`, `from_env_with_diagnostics`, README configuration tables, `doc/service_setup.md` |
| T2 | `get_global_clusters` and `get_local_clusters` should accept a `count_threshold` like the grid methods, dropping clusters whose strike count is not above it. | `con:rpc-method-parameters` | `method_spec`, `method_defaults`, the cluster handlers, the servicelog cluster rows (`count_threshold` is `-` today), both method sections, the method index, the README method table |
| T3 | `bo-servicelog-stats` should also read servicelog files written before the `query_type` column existed. | `con:servicelog-row` | `parse_row`, `SERVICELOG_FIELDS`, stats fixtures and tests, README *File format* |
| T4 | A 10-minute grid request with a non-zero `minute_offset` should count as interactive, not background: the widget always asks for the latest window. | `con:background-query` | `LocalQuery` (it does not carry `minute_offset` yet), `is_offline`, the parser, every doc comment that restates the rule, README statistics section |

- **Optional control, T5:** a change outside every concept, to measure what `kg` costs when it has nothing to say. It adds 6 runs.

**Ground truth.** For each task a reference implementation, written before any run on a throwaway branch and reviewed by the user. It follows the concept's rules (new parameters at the end, every place a setting lives, …).
- **Files:** the non-OpenSpec, non-`kg/` files of the diff, as in round 2.
- **Doc sections:** each heading whose section the diff changes. This is the maintenance score.
- **Acceptable alternatives:** fixed before the runs, for example where a filter may live in SQL or in Rust (T2). An agent's file counts if it matches the reference or a listed alternative.
- **Merging:** the branches are not merged unless the user wants a change for real; then it goes through OpenSpec as usual.

**Trees.** Exported with `git archive` from the commit before the reference implementations, so there is no git history and no reference branch to find.
- **Both arms:** `doc/planning/knowledge-graph.md` is removed.
- **Arm A** also has no `kg/`, no `crates/kg`, and no `kg` sections in `AGENTS.md` and `README.md`. `spec-link` and the `#[verifies]` links stay in both arms.
- **Arm B** has everything, with `kg` prebuilt in the tree's `target/`.
- **Hint check:** before the runs, each task's key terms are grepped in `openspec/changes/archive/` (for example `minute_offset` and `count_threshold` occur in two designs). An archived design that already states the fix disqualifies the task (§7.5, finding 5).

**Agents.** Read-only Explore agents, "very thorough", identical prompts apart from the directory, as in round 2.
- **Deliverable:** the files to edit, excluding `openspec/`. For each doc file, the sections and what changes. Arm B also lists the concept files to update and the `kg` commands it ran.
- **Scope:** agents stay inside their tree.
- **Smoke run first:** one arm-B run on a throwaway task, checking that `kg` runs in the exported tree without a permission prompt. The allow rule lives in the user's own settings (§7.5 follow-ups).

**Runs.** 4 tasks × 2 arms × 3 runs = 24 runs, or 30 with T5. At round 2's 41k to 49k tokens per run, that is about 1.1 to 1.5 million tokens.

**Scores per run:**
- **File recall:** against the ground truth, split into code, tests and docs.
- **Doc-section recall:** the maintenance score.
- **Extras:** judged defensible or not, with the criteria written down before scoring.
- **Concept update (arm B):** whether the run named the right concept file and what changes in it.
- **Cost:** tokens, tool calls, time.
- **`kg` use:** whether the run actually used `kg`. Runs that did not are reported separately, not dropped.

**Decision rule, fixed before the runs:**
- **go:** over all tasks, arm B beats arm A by at least 10 points of file recall or 15 points of doc-section recall, with no more than 35% extra tokens and no task where arm B averages more than one file worse. A "go" unlocks the Phase 2 extractors and the code-graph integration sketched in §7.6.
- **stop:** arm B is no better than arm A in either recall, and it proposes the concept update in fewer than half of its runs. `kg lint`, the concepts and the query commands stay, but no further graph features are built.
- **otherwise: stay at shrink.**

**Order:**
1. The user approves the tasks.
2. Reference implementations and ground truth are written and reviewed.
3. Hint check and tree export.
4. Smoke run.
5. The 24 (or 30) runs.
6. Scoring.
7. Results in §7.8, with the decision in the phase table.

---

## 8. Open questions and risks

Design:

- **Granularity of code nodes:** file/module level only, or items? Item-level makes `VERIFIES` and `IMPLEMENTS` precise but grows the graph and the extraction effort.
- **Python origin:** settled by the decision at the top: bo-python is archived history, so the graph has no Python nodes.
- **Concept nodes** are the hubs that make impact queries work, and they are authored. Who keeps them current? Options: an OpenSpec `tasks.md` rule ("update affected `kg/` concepts"), a check in `kg lint` that flags concepts whose linked code changed in a PR without touching the concept file. **Done (2026-12-07) for the second:** `kg lint --base <rev>` reports a `stale-concept` *note* per concept whose linked files (any link but `related`) changed since the merge-base while the concept file did not; CI passes `--base origin/<base branch>` on pull requests and shows the notes as annotations. Notes never fail the build, because most edits to a linked file (`src/service.rs` is linked by several concepts) leave the concept true. At first the check was file-level, and none of its first four notes (on #101 and #102) needed a concept update. **Done (2026-12-07):** it compares `git diff -U0` hunks with the lines a link points at: a Rust item with its doc comment and attributes (found by parsing from its line until `syn` accepts a complete item, since `syn` gives no lines without `proc-macro2/span-locations`), a Markdown section for doc anchors, requirements and scenarios, a paragraph or list item for decisions. `file:`, `bin:` and `cap:` links stay file-level. Replayed on #101, the notes drop from two to one (`bin:bo-webservice`, a whole-file link).
- **ID stability** for spec headings (§3.4).
- **OpenSpec integration:** add rules to `openspec/config.yaml` (e.g. proposals must name affected concepts; tasks must name the `#[verifies]` test for each new scenario)?
- **Scope of reuse:** bo-srv-rs only, or a generic tool for several repos? This affects the extractor choice (`syn` vs. tree-sitter) and where the tool lives.

Risks:

- **Stale authored knowledge is worse than none.** Mitigation: minimise authored layer, lint in CI, provenance and confidence on every edge.
- **Over-engineering for a repo this size.** At ~26k LOC, grep plus a good `CLAUDE.md` may get most of the way. E4 must show a real benefit before investing beyond E2. Note that E2 (the linter) delivers value even without agents.
- **Build weight of the DB**: LadybugDB's C++ core is a heavy build. It is isolated by principle 7 and the backend trait.
- **Fork maturity**: LadybugDB is a young community fork. This is mitigated because the index is disposable and a SQLite fallback exists.
- **Token cost**: a verbose `kg context` can cost more tokens than targeted reads. Outputs need budgets and truncation.

Also missing today, independent of the graph: the repository has **no
`CLAUDE.md`/`AGENTS.md`**. A short one (build/test commands, OpenSpec
workflow, the Python-port context, pointers to `doc/`) is a cheap baseline.
E4 should compare against it, not against nothing.

---

## 9. Proposed phasing

| Phase | Deliverable | Gate |
| --- | --- | --- |
| 0 | `CLAUDE.md` baseline; E0 (off-the-shelf code graph trial). **Done:** the baseline as a tool-agnostic `AGENTS.md` (Claude Code reads it when no `CLAUDE.md` exists), plus `openspec/config.yaml` task rules that keep `#[verifies]` links complete. **Done:** E0 (§7.1): the code layer is covered off the shelf, the intent layer is not | — |
| 1 | Schema v0 + hand-built `kg/` for one change (E1). **Done** (§7.2): schema revised in §3, `kg/` format plus two concepts. Q1, Q2 (for the modelled area) and Q4 are answerable; Q3 and Q6 are partial and need Phase 2 work (git extractor, `cargo doc` broken-link check); Q5 is answered by `kg lint` now that its Python half is dropped. ~21% of references must be authored, the rest are derivable | schema covers Q1–Q6 for that change |
| 2 | `kg` CLI: extractors + in-memory graph + `kg lint` in CI (E2); `spec-link` macro + bootstrap `#[verifies]` links (E5). **Done:** `spec-link`, all 29 scenarios linked, `kg lint` for spec ↔ test links in CI. **Done (2026-12-01):** `kg lint` checks `kg/concepts/` files: front-matter subset, `id`/`type`, field vocabulary, and resolution of every reference kind; decisions are extracted from `design.md` (bold leads and "decided:" Non-Goals). `kg impact <concept or path>` combines authored links with derived ones (scenarios of linked requirements, `#[verifies]` tests, changes whose delta specs touch them and their decisions, related concepts); on `con:servicelog-row` it reaches 13 of the 14 files of `f60ce37` (all but `src/stats/mod.rs`, which needs a code graph) and derives 7 decisions the concept does not list. Decisions are also `###` headings under `## Decisions` (found in `allow-ios-user-agent`). Concepts for JSON-RPC method parameters and settings (§7.3: nothing derivable without OpenSpec coverage or a code graph); `cargo doc` broken-link check in CI. OpenSpec capabilities `rpc-parameters` and `settings`, all 66 scenarios linked. **Done (2026-12-07):** the six behaviours left unspecified, fixed and specified by `fix-rpc-parameter-defaults-and-logging` and `split-statsd-prefix-and-harden-settings` (#101). **Done (2026-12-08):** codebase-memory-mcp tried as the code-graph source for `consumed_by` (§7.6): found 5 unlisted consumers at depth 2, applied by hand; no integration while at shrink. **Done (2026-12-09):** SCIP code graph integrated (§7.6 result): `kg build` reads `target/kg/index.scip` and adds `REFERENCES` edges; `kg impact` walks them; staleness warning when the index is older than `src/`. **Open:** further extractors (backtick refs, `tasks.md` paths, git co-change). **Done (2026-12-06):** the in-memory graph (`crates/kg/src/graph.rs`, extractors in `build.rs`): nodes and edges with provenance (extractor, file, line), `kg build` writes it to `target/kg/graph.json` (269 nodes, 405 edges, no dangling edges on this repo; under a second in a debug build, so commands build it in memory and the file is only an export). `kg impact` traverses the graph, with output identical to before on all four concepts; `kg lint` still checks the sources directly, since its checks are about the text, not the graph | lint is green and useful on its own |
| 3 | CLI commands from §5.1 on the in-memory graph, documented in `AGENTS.md` (no MCP server, decision at the top). **Done (2026-12-07):** `kg node`, `kg trace`, `kg gaps`, `kg search`, `--json` on every query command and on `kg impact`, and a `Knowledge graph` section in `AGENTS.md`; the graph gained an incoming-edge index and a change status (`active`/`archived`). **Open:** `kg context` (a bounded neighbourhood with an output budget; `kg impact` covers concepts meanwhile), `kg query` (only with a DB backend), `kg propose-link` (Phase 5) | Q1–Q6 answerable from the CLI |
| 4 | Agent A/B evaluation (E4) with the CLI. **Pilot done (2026-12-07, §7.4):** two archived changes, one run per arm; no measurable benefit for file discovery (T1 11/14 vs. 10/14, T2 6/7 vs. 6/7), qualitative help from concept prose. Result: **shrink**: no new extractors or DB until a better-designed E4 (vaguer tasks, ≥ 3 runs per cell, trees with `#[verifies]` links) shows a benefit. **E4 done (2026-12-07, §7.5):** four one-sentence tasks from #101, 3 runs per cell, history-free trees with `#[verifies]` links: recall 76% without `kg` vs. 71% with, +21% tokens; concepts helped where `documented_in` was complete (T4) and hurt where it was not (T3). Result: **stay at shrink**. **Planned:** round 3 with complete concepts and a maintenance score (§7.7) | go / shrink / stop |
| 5 | Only on "go": DB backend spike (E3) if agents need ad-hoc queries; workflow integration: OpenSpec rules, `kg propose-link`, reuse for other repos | backend decision |

---

## 10. References

- OpenSpec in this repo: `openspec/specs/`, `openspec/changes/archive/`
- Kuzu archive and the LadybugDB fork: <https://thedataquarry.com/blog/from-kuzu-to-ladybug/>, <https://gdotv.com/blog/kuzu-legacy-embedded-graph-database-landscape/>
- `lbug` crate (LadybugDB Rust binding): <https://crates.io/crates/lbug>, <https://github.com/LadybugDB/ladybug-rust>
- Embedded and Rust graph DB landscape: <https://gdb-engines.com/compare/embedded-graph-databases/>, <https://gdb-engines.com/compare/rust-graph-databases/>
- Official Rust MCP SDK: <https://github.com/modelcontextprotocol/rust-sdk>
- Code-graph MCP servers: <https://github.com/DeusData/codebase-memory-mcp>, paper <https://arxiv.org/html/2603.27277v1>, CodeGraph overview <https://agentpedia.codes/blog/codegraph-guide>
