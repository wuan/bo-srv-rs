# AGENTS.md

Rust JSON-RPC service and CLI tools for blitzortung.org data. Build, run,
configuration and wire formats are documented in `README.md` and `doc/`.

## Python origin

The project started as a port of
[bo-python](https://github.com/wuan/bo-python), which is archived and no
longer followed: the OpenSpec specs define behaviour, not the Python code.
Comments citing a Python module (`blitzortung/service/base.py`, …) record
where a behaviour came from; keep them as history, and change that behaviour
like any other, through an OpenSpec change. Wire compatibility with existing
clients still matters; it is specified in OpenSpec and `doc/`, not in Python.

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

Before changing a file, run `cargo run -q -p kg -- impact <path>`. When it
names a concept (`kg/concepts/`), read that file first: it lists what
changes with it (requirements, tests, code, docs, fixtures, past decisions)
and the rules that go with it. Treat the lists as a starting point, not a
complete set: `cargo run -q -p kg -- gaps unlisted-doc` suggests doc sections
a concept may be missing (add each one that fits to `documented_in`, and
list one that does not under `not_documented_in`), and searching the docs for the parameter, setting
or column you change finds the rest. Concepts so far: the servicelog row,
background vs. interactive queries, JSON-RPC method parameters, and settings.

`kg` is a dev-only tool: `cargo run -q -p kg` only builds it into `target/`,
so it is fine to run while planning a change without editing anything.

Before committing, run `cargo run -q -p kg -- lint --base origin/main`: a
`stale-concept` note names each concept whose linked items, sections or
files you changed but whose file you did not. Update the concept when what it says no longer holds.

## Knowledge graph

`kg` links specs, tests, changes, decisions, concepts and the code concepts
name; run it as `cargo run -q -p kg -- <command>`. IDs are typed:
`spec:<capability>/<slug>`, `con:<slug>`, `fn:<module path>`, … (all kinds:
`kg node --help`).

- Which requirements, scenarios and tests belong to code, a test or a spec: `kg trace <id>`.
- What an ID links to, and where each link was found: `kg node <id>`.
- An ID you do not know yet: `kg search <terms>`.
- Scenarios without a test, references that do not resolve, doc sections a concept may be missing: `kg gaps`.

Every command takes `--json`.

`kg build` also reads `target/kg/index.scip` when it exists (export it with
`rust-analyzer scip . --output target/kg/index.scip`) and adds `REFERENCES`
edges from the code graph, so `kg impact` lists callers and other users of
reached code items. `kg` warns when the index is older than the newest file
under `src/`.

## Testing

- `cargo test` covers the main crate; `cargo test --workspace` adds the tooling crates in `crates/`.
- The PostGIS suite needs Docker: `cargo test --features db-integration --test postgres_integration`.
- Coverage counts only `src/` outside `src/bin/`, so put testable logic in the library and keep binaries thin.

## Formatting and commits

- Several existing files are not rustfmt-clean, so format only the files you change (`rustfmt --edition 2021 <file>`) to keep diffs focused.
- Commit messages use Conventional Commits with a scope, e.g. `feat(servicelog): add query_type column`.

## Tooling crates

`crates/spec-model`, `crates/spec-link` (`#[verifies]`) and `crates/kg`
(`kg lint`) are dev-only and never part of the release binaries. `kg lint`
also resolves every reference in `kg/concepts/` (format: `kg/README.md`).
Their design and the knowledge-graph roadmap are in
`doc/planning/knowledge-graph.md`; read it before extending them.
