//! `kg lint --base <rev>`: concepts that may have gone stale.
//!
//! A concept lists the files that change with it. When a branch changes one
//! of those files but not the concept file, the concept may no longer hold.
//! That is reported as a note, never as an error: most edits to a linked
//! file (`src/service.rs` is linked by several concepts) leave the concept
//! true, and only a reader can tell. The note names the changed files and the
//! links that point into them, so checking it takes one read of the concept.
//!
//! "Changed" means changed in the working tree or in a commit since the
//! merge-base of `<rev>` and `HEAD`, so the check works the same before a
//! commit, on a branch, and in CI on a pull request.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use crate::graph::{relative_file, EdgeKind, Graph, NodeKind};
use crate::lint::{Finding, Severity};

/// Files (relative to `root`) changed between the merge-base of `base` and
/// `HEAD`, and the working tree.
pub fn changed_files(root: &Path, base: &str) -> Result<BTreeSet<String>, String> {
    let merge_base = git(root, &["merge-base", base, "HEAD"])?;
    let merge_base = merge_base.trim();
    let names = git(
        root,
        &["diff", "--name-only", "--relative", merge_base, "--"],
    )?;
    Ok(names.lines().map(str::to_string).collect())
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// How many links per file a note names before it says `+n more`.
const LINKS_PER_FILE: usize = 3;

/// One `stale-concept` note per concept that links a file in `changed` but
/// is not in `changed` itself. `related` links are not followed: a related
/// concept has its own note.
pub fn stale_concepts(
    graph: &Graph,
    root: &Path,
    changed: &BTreeSet<String>,
    base: &str,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for concept in graph.nodes_of(NodeKind::Concept) {
        let Some(location) = &concept.location else {
            continue;
        };
        if changed.contains(&relative_file(location, root)) {
            continue;
        }
        // Changed file -> links into it, in edge order.
        let mut hits: Vec<(String, Vec<String>)> = Vec::new();
        for edge in graph.outgoing(&concept.id) {
            if edge.kind == EdgeKind::Related {
                continue;
            }
            let Some(target) = graph.node(&edge.to).and_then(|n| n.location.as_ref()) else {
                continue;
            };
            let file = relative_file(target, root);
            if !changed.contains(&file) {
                continue;
            }
            let link = format!("{} {}", edge.kind.name(), edge.to);
            match hits.iter_mut().find(|(f, _)| *f == file) {
                Some((_, links)) => {
                    if !links.contains(&link) {
                        links.push(link);
                    }
                }
                None => hits.push((file, vec![link])),
            }
        }
        if hits.is_empty() {
            continue;
        }
        let files: Vec<String> = hits
            .iter()
            .map(|(file, links)| {
                let mut shown: Vec<&str> = links
                    .iter()
                    .take(LINKS_PER_FILE)
                    .map(String::as_str)
                    .collect();
                let more = links.len().saturating_sub(LINKS_PER_FILE);
                let more = format!("+{more} more");
                if links.len() > LINKS_PER_FILE {
                    shown.push(&more);
                }
                format!("{file} ({})", shown.join(", "))
            })
            .collect();
        findings.push(Finding {
            severity: Severity::Note,
            code: "stale-concept",
            file: location.file.clone(),
            line: location.line,
            message: format!(
                "`{}` was not updated, but files it links changed since `{base}`: {}; \
                 check that the concept still holds and update it if not",
                concept.id,
                files.join("; ")
            ),
        });
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project")
    }

    fn graph() -> Graph {
        crate::run_build(&crate::BuildOptions {
            root: fixture(),
            scan: vec!["src".into()],
        })
        .unwrap()
    }

    fn set(files: &[&str]) -> BTreeSet<String> {
        files.iter().map(|f| f.to_string()).collect()
    }

    /// `(concept file name, message)` of each note.
    fn notes(changed: &[&str]) -> Vec<(String, String)> {
        stale_concepts(&graph(), &fixture(), &set(changed), "main")
            .into_iter()
            .map(|f| {
                assert_eq!(
                    (f.severity, f.code, f.line),
                    (Severity::Note, "stale-concept", 1)
                );
                let name = f.file.file_name().unwrap().to_string_lossy().into_owned();
                (name, f.message)
            })
            .collect()
    }

    #[test]
    fn a_changed_linked_file_flags_the_concept() {
        let found = notes(&["src/things.rs"]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "demo.md");
        assert_eq!(
            found[0].1,
            "`con:demo` was not updated, but files it links changed since `main`: \
             src/things.rs (DEFINED_BY fn:things::build, PRODUCED_BY type:things::Thing, \
             FIXTURES_IN file:src/things.rs); check that the concept still holds and update \
             it if not"
        );
    }

    #[test]
    fn updating_the_concept_clears_the_note() {
        assert!(notes(&["src/things.rs", "kg/concepts/demo.md"]).is_empty());
    }

    #[test]
    fn unrelated_files_and_related_concepts_do_not_count() {
        assert!(notes(&["src/lib.rs", "Cargo.toml"]).is_empty());
        // `con:other` is related to `con:demo`, but its own file changing
        // says nothing about `con:demo`.
        assert!(notes(&["kg/concepts/other.md"]).is_empty());
    }

    #[test]
    fn every_changed_file_is_listed_once() {
        let found = notes(&[
            "src/stats/mod.rs",
            "README.md",
            "openspec/specs/demo/spec.md",
        ]);
        let names: Vec<&str> = found.iter().map(|(f, _)| f.as_str()).collect();
        // `con:broken` links `doc:README.md` too.
        assert_eq!(names, ["broken.md", "demo.md", "other.md"]);
        // Files in link order, each once with all its links.
        assert!(
            found[1].1.contains(
                "since `main`: openspec/specs/demo/spec.md (CAPABILITY cap:demo, \
                 SPECIFIED_BY spec:demo/things-merge); README.md (DOCUMENTED_IN \
                 doc:README.md#file-format); check"
            ),
            "{}",
            found[1].1
        );
        assert!(
            found[2]
                .1
                .contains("src/stats/mod.rs (CONSUMED_BY file:src/stats/mod.rs)"),
            "{}",
            found[2].1
        );
    }

    #[test]
    fn long_link_lists_are_cut() {
        use crate::graph::{Edge, Extractor, Node, Provenance};
        use crate::resolve::Location;
        let root = Path::new("/root");
        let at = |file: &str| Location {
            file: root.join(file),
            line: 1,
        };
        let mut graph = Graph::default();
        let mut node = |id: &str, kind, file: &str| {
            graph.add_node(Node {
                id: id.into(),
                kind,
                title: None,
                location: Some(at(file)),
                status: None,
            });
        };
        node("con:c", NodeKind::Concept, "kg/concepts/c.md");
        for i in 0..5 {
            node(&format!("fn:m::f{i}"), NodeKind::Item, "src/m.rs");
        }
        for i in 0..5 {
            graph.add_edge(Edge {
                from: "con:c".into(),
                kind: EdgeKind::ConsumedBy,
                to: format!("fn:m::f{i}"),
                provenance: Provenance {
                    extractor: Extractor::Authored,
                    location: at("kg/concepts/c.md"),
                },
            });
        }
        let found = stale_concepts(&graph, root, &set(&["src/m.rs"]), "main");
        assert!(
            found[0].message.contains(
                "src/m.rs (CONSUMED_BY fn:m::f0, CONSUMED_BY fn:m::f1, CONSUMED_BY fn:m::f2, +2 more)"
            ),
            "{}",
            found[0].message
        );
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=kg", "-c", "user.email=kg@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(status.status.success(), "git {args:?}: {status:?}");
    }

    #[test]
    fn changed_files_covers_commits_and_the_working_tree() {
        let dir = std::env::temp_dir().join(format!(
            "kg-stale-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        run_git(&dir, &["init", "-q", "-b", "main"]);
        for file in ["a.txt", "b.txt", "c.txt"] {
            fs::write(dir.join(file), "1\n").unwrap();
        }
        run_git(&dir, &["add", "."]);
        run_git(&dir, &["commit", "-q", "-m", "base"]);
        run_git(&dir, &["checkout", "-q", "-b", "topic"]);
        fs::write(dir.join("a.txt"), "2\n").unwrap();
        run_git(&dir, &["commit", "-q", "-am", "change a"]);
        // Uncommitted change, and a later commit on main that is not ours.
        fs::write(dir.join("b.txt"), "2\n").unwrap();
        run_git(&dir, &["stash", "-q"]);
        run_git(&dir, &["checkout", "-q", "main"]);
        fs::write(dir.join("c.txt"), "2\n").unwrap();
        run_git(&dir, &["commit", "-q", "-am", "change c on main"]);
        run_git(&dir, &["checkout", "-q", "topic"]);
        run_git(&dir, &["stash", "pop", "-q"]);

        let changed = changed_files(&dir, "main").unwrap();
        assert_eq!(changed, set(&["a.txt", "b.txt"]));
        let err = changed_files(&dir, "no-such-branch").unwrap_err();
        assert!(
            err.starts_with("`git merge-base no-such-branch HEAD` failed"),
            "{err}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
