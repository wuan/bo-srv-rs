# kg/: authored project knowledge

Knowledge that no tool can derive from the code, the OpenSpec specs, the docs
or git: domain **concepts** that span several files, and the links that make
"what does changing X affect?" answerable. Everything derivable stays where it
is and is extracted (see `doc/planning/knowledge-graph.md`, §3 and §7.2).

Status: **experiment E1**. The format is a draft; no tool reads these files
yet.

## Files

One node per Markdown file, YAML front matter for the typed links, prose body
for what an agent should know before touching the concept.

```text
kg/
  concepts/<slug>.md    # id: con:<slug>
```

Decisions are **not** authored here: they already live in each change's
`design.md` and are referenced by anchor (`dec:`, below).

## References

Every reference carries a kind prefix, so each one can be resolved and
linted.

| Prefix | Target | Example |
| --- | --- | --- |
| `spec:` | OpenSpec requirement or scenario; the rest is exactly the `#[verifies]` ID | `spec:servicelog/the-access-metric-key-tags-the-query-type` |
| `con:` | concept in `kg/concepts/` | `con:servicelog-row` |
| `chg:` | OpenSpec change (active or archived) | `chg:2026-10-30-servicelog-query-type` |
| `dec:` | decision paragraph in a change's `design.md`: `<change>/<slug of the bold lead>` | `dec:2026-10-30-servicelog-query-type/query-type-as-column-6-not-appended-at-the-end` |
| `fn:` / `type:` / `const:` | Rust item by module path below `src/` (`Type::method` for methods) | `fn:stats::parse::parse_row` |
| `bin:` | binary target from `Cargo.toml` | `bin:bo-servicelog-stats` |
| `file:` | repository-relative path | `file:src/map/svg.rs` |
| `doc:` | Markdown file plus optional heading anchor | `doc:README.md#file-format` |
| `py:` | Python origin in [bo-python](https://github.com/wuan/bo-python), `path` or `path:Name` (`Class.member` for members) | `py:blitzortung/service/base.py:Blitzortung.current_data` |

## Link fields

| Field | Meaning |
| --- | --- |
| `specified_by` | requirements or scenarios that pin the concept's behaviour |
| `defined_by` | the code item that implements the concept's rule |
| `produced_by` / `consumed_by` | code items or binaries that write / read the concept |
| `documented_in` | docs that must be updated when the concept changes |
| `fixtures_in` | files with literal examples (test data) that break when the concept changes |
| `decided_in` | decisions that shaped the concept |
| `related` | other concepts an impact analysis should also visit |
| `ported_from` | Python origin |
| `capability` | planned: the OpenSpec capability the concept belongs to, from which `specified_by` is derived (see `doc/planning/knowledge-graph.md` §3.3) |

Not authored, because they can be derived: the changes that touched a concept
(from OpenSpec deltas of its `specified_by` requirements and from git), the
tests verifying it (from `#[verifies]`), and the callers of its code items
(from a code graph).
