//! Suggests doc sections a concept may be missing from `documented_in`.
//!
//! E4 (§7.5 of `doc/planning/knowledge-graph.md`) showed that agents read a
//! concept's `documented_in` as complete: where it missed a README section,
//! every run missed that file too. This heuristic finds candidates: a section
//! of a Markdown file that some concept already cites, which shares at least
//! [`MIN_SHARED_TERMS`] *distinctive* backticked terms with the sections the
//! concept lists. A term is distinctive when it occurs in at most
//! [`MAX_TERM_SECTIONS`] sections of those files. The result is a suggestion
//! for a human or agent to judge, not an error. A section judged not to
//! belong is listed under the concept's `not_documented_in` and no longer
//! suggested for it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use crate::graph::{EdgeKind, Graph, NodeKind};
use crate::resolve::heading_anchors;

/// Sections sharing fewer distinctive terms with a concept are not suggested.
pub const MIN_SHARED_TERMS: usize = 3;
/// Terms found in more sections than this are too common to count.
pub const MAX_TERM_SECTIONS: usize = 8;
/// Headings of tables of contents, which share terms with everything.
const SKIPPED_ANCHORS: [&str; 2] = ["contents", "table-of-contents"];

/// A Markdown section: from its heading to the next heading of any level.
/// Code fences are left out: their content is examples, not prose, and their
/// backticks would pair up with inline ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub anchor: String,
    /// 1-based line of the heading.
    pub line: usize,
    pub terms: BTreeSet<String>,
}

/// The sections of a Markdown file with their backticked terms.
pub fn sections(text: &str) -> Vec<Section> {
    let lines: Vec<&str> = text.lines().collect();
    let anchors = heading_anchors(text);
    anchors
        .iter()
        .enumerate()
        .map(|(index, (anchor, line))| {
            let end = anchors.get(index + 1).map_or(lines.len(), |(_, l)| l - 1);
            let mut in_fence = false;
            let body: Vec<&str> = lines[*line..end]
                .iter()
                .copied()
                .filter(|l| {
                    if l.trim_start().starts_with("```") {
                        in_fence = !in_fence;
                        return false;
                    }
                    !in_fence
                })
                .collect();
            let body = body.join("\n");
            Section {
                anchor: anchor.clone(),
                line: *line,
                terms: terms(&body),
            }
        })
        .collect()
}

/// Identifiers that open a backtick span: `minute_length`, `BO_CONFIG`,
/// `config::Config`, `servicelog_YYYY-MM-DD` (up to the first character that
/// is not alphanumeric, `_`, `.` or `:`). Terms shorter than four characters
/// are dropped, and so are trailing `.` and `:`. Only compound terms count
/// (with a digit, `_`, `.` or `:`): single words such as `WARN` or `service`
/// are shared by unrelated sections.
pub fn terms(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        rest = &rest[start + 1..];
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | ':')))
            .unwrap_or(rest.len());
        let term = rest[..end].trim_end_matches(['.', ':']);
        let starts_like_identifier = term
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_');
        let compound = term
            .chars()
            .any(|c| c.is_ascii_digit() || matches!(c, '_' | '.' | ':'));
        if starts_like_identifier && compound && term.chars().count() > 3 {
            found.insert(term.to_string());
        }
        // Skip to the closing backtick so its content is not read twice.
        rest = rest.find('`').map_or("", |close| &rest[close + 1..]);
    }
    found
}

/// A section suggested for a concept's `documented_in`.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub concept: String,
    /// `doc:<file>#<anchor>`
    pub reference: String,
    pub file: String,
    pub line: usize,
    /// The distinctive terms it shares with the concept's listed sections.
    pub shared: Vec<String>,
    /// Sum of the shared terms' weights (rarer terms weigh more).
    pub score: f64,
}

/// Suggestions for every concept, by concept and then by descending score.
///
/// `files` maps each Markdown file (relative to the project root) to its
/// text. Only sections of these files are candidates and count for how
/// common a term is.
pub fn suggest(graph: &Graph, files: &BTreeMap<String, String>) -> Vec<Suggestion> {
    let mut all: Vec<(String, Section)> = Vec::new();
    for (file, text) in files {
        all.extend(sections(text).into_iter().map(|s| (file.clone(), s)));
    }
    let mut spread: HashMap<&str, usize> = HashMap::new();
    for (_, section) in &all {
        for term in &section.terms {
            *spread.entry(term.as_str()).or_default() += 1;
        }
    }
    let total = all.len() as f64;
    let reference = |file: &str, section: &Section| format!("doc:{file}#{}", section.anchor);

    let mut suggestions = Vec::new();
    for concept in graph.nodes_of(NodeKind::Concept) {
        let listed: BTreeSet<&str> = graph
            .outgoing_of(&concept.id, EdgeKind::DocumentedIn)
            .map(|e| e.to.as_str())
            .collect();
        let dismissed: BTreeSet<&str> = graph
            .outgoing_of(&concept.id, EdgeKind::NotDocumentedIn)
            .map(|e| e.to.as_str())
            .collect();
        let vocabulary: BTreeMap<&str, f64> = all
            .iter()
            .filter(|(file, section)| listed.contains(reference(file, section).as_str()))
            .flat_map(|(_, section)| section.terms.iter())
            .filter_map(|term| {
                let count = spread[term.as_str()];
                (count <= MAX_TERM_SECTIONS).then(|| (term.as_str(), (total / count as f64).ln()))
            })
            .collect();
        let mut found: Vec<Suggestion> = all
            .iter()
            .filter(|(file, section)| {
                let id = reference(file, section);
                !SKIPPED_ANCHORS.contains(&section.anchor.as_str())
                    && !listed.contains(id.as_str())
                    && !dismissed.contains(id.as_str())
            })
            .filter_map(|(file, section)| {
                let shared: Vec<String> = section
                    .terms
                    .iter()
                    .filter(|t| vocabulary.contains_key(t.as_str()))
                    .cloned()
                    .collect();
                (shared.len() >= MIN_SHARED_TERMS).then(|| Suggestion {
                    concept: concept.id.clone(),
                    reference: reference(file, section),
                    file: file.clone(),
                    line: section.line,
                    score: shared.iter().map(|t| vocabulary[t.as_str()]).sum(),
                    shared,
                })
            })
            .collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        suggestions.extend(found);
    }
    suggestions
}

/// The Markdown files that concepts cite in `documented_in`, read from
/// `root`. Files that cannot be read are skipped; `kg lint` reports them.
pub fn cited_files(graph: &Graph, root: &Path) -> BTreeMap<String, String> {
    graph
        .edges()
        .iter()
        .filter(|e| e.kind == EdgeKind::DocumentedIn)
        .filter_map(|e| e.to.strip_prefix("doc:"))
        .map(|doc| {
            doc.split_once('#')
                .map_or(doc, |(file, _)| file)
                .to_string()
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|file| {
            let text = std::fs::read_to_string(root.join(&file)).ok()?;
            Some((file, text))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Edge, Extractor, Node, Provenance};
    use crate::resolve::Location;

    #[test]
    fn terms_are_backticked_identifiers() {
        let found = terms(
            "Set `BO_CONFIG` or `[statsd] prefix`; `a.b` is short, `config::Config.` \
             and `servicelog_YYYY-MM-DD` count, `--port`, `8125` and `WARN` do not.",
        );
        let found: Vec<&str> = found.iter().map(String::as_str).collect();
        assert_eq!(found, ["BO_CONFIG", "config::Config", "servicelog_YYYY"]);
    }

    #[test]
    fn sections_end_at_the_next_heading_and_skip_fences() {
        let text =
            "# A\n`alpha_term`\n```\n# not a heading `fenced_term`\n```\n## B\n`beta_term`\n";
        let found = sections(text);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].anchor.as_str(), found[0].line), ("a", 1));
        assert!(found[0].terms.contains("alpha_term"));
        assert!(!found[0].terms.contains("fenced_term"));
        assert_eq!((found[1].anchor.as_str(), found[1].line), ("b", 6));
        assert_eq!(found[1].terms.len(), 1);
    }

    fn concept_graph(listed: &[&str]) -> Graph {
        let location = Location {
            file: "kg/concepts/c.md".into(),
            line: 1,
        };
        let mut graph = Graph::default();
        graph.add_node(Node {
            id: "con:c".into(),
            kind: NodeKind::Concept,
            title: None,
            status: None,
            location: Some(location.clone()),
        });
        for target in listed {
            graph.add_edge(Edge {
                from: "con:c".into(),
                kind: EdgeKind::DocumentedIn,
                to: (*target).into(),
                provenance: Provenance {
                    extractor: Extractor::Authored,
                    location: location.clone(),
                },
            });
        }
        graph
    }

    /// "Related" shares three distinctive terms with "Listed", "Weak" two;
    /// `common_term` is in nine sections, so it does not count.
    fn files() -> BTreeMap<String, String> {
        let mut text = String::from(
            "# Listed\n`minute_length` `grid_base_length` `interval_count` `common_term`\n\
             # Related\n`minute_length` `grid_base_length` `interval_count`\n\
             # Contents\n`minute_length` `grid_base_length` `interval_count`\n\
             # Weak\n`minute_length` `grid_base_length` `common_term`\n",
        );
        for i in 0..7 {
            text.push_str(&format!("# Other {i}\n`common_term`\n"));
        }
        BTreeMap::from([("README.md".to_string(), text)])
    }

    #[test]
    fn suggests_sections_sharing_distinctive_terms() {
        let graph = concept_graph(&["doc:README.md#listed"]);
        let found = suggest(&graph, &files());
        // Not the listed section itself, not the table of contents, not
        // "Weak".
        let references: Vec<&str> = found.iter().map(|s| s.reference.as_str()).collect();
        assert_eq!(references, ["doc:README.md#related"]);
        assert_eq!(
            found[0].shared,
            ["grid_base_length", "interval_count", "minute_length"]
        );
        assert_eq!((found[0].concept.as_str(), found[0].line), ("con:c", 3));
    }

    #[test]
    fn dismissed_sections_are_not_suggested() {
        let mut graph = concept_graph(&["doc:README.md#listed"]);
        graph.add_edge(Edge {
            from: "con:c".into(),
            kind: EdgeKind::NotDocumentedIn,
            to: "doc:README.md#related".into(),
            provenance: Provenance {
                extractor: Extractor::Authored,
                location: Location {
                    file: "kg/concepts/c.md".into(),
                    line: 4,
                },
            },
        });
        assert!(suggest(&graph, &files()).is_empty());
    }

    #[test]
    fn a_concept_listing_no_sections_gets_no_suggestions() {
        assert!(suggest(&concept_graph(&[]), &files()).is_empty());
    }

    #[test]
    fn cited_files_are_the_documented_in_targets() {
        let graph = concept_graph(&["doc:Cargo.toml#x", "doc:missing.md#y", "doc:Cargo.toml"]);
        let files = cited_files(&graph, Path::new(env!("CARGO_MANIFEST_DIR")));
        assert_eq!(files.keys().collect::<Vec<_>>(), ["Cargo.toml"]);
    }
}
