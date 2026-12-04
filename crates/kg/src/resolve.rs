//! Resolves the prefixed references used in `kg/` files (see `kg/README.md`)
//! against the project: OpenSpec, Rust sources, docs and Cargo targets.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use spec_model::SpecIndex;

use crate::decisions;

/// Every reference kind, i.e. the prefix before the first `:`.
pub const KINDS: &[&str] = &[
    "spec", "con", "chg", "dec", "fn", "type", "const", "bin", "file", "doc",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Resolved,
    Broken(String),
}

/// Where a reference points.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    pub file: PathBuf,
    /// 1-based; 0 when only the file is known.
    pub line: usize,
}

impl Location {
    fn file(file: PathBuf) -> Self {
        Location { file, line: 0 }
    }

    fn at(file: PathBuf, line: usize) -> Self {
        Location { file, line }
    }
}

/// The result of looking a reference up: resolution plus location.
enum Lookup {
    Found(Location),
    Broken(String),
}

/// The kind prefix of `reference`, if it has a known one.
pub fn kind(reference: &str) -> Option<&str> {
    let (kind, _) = reference.split_once(':')?;
    KINDS.contains(&kind).then_some(kind)
}

pub struct Resolver<'a> {
    root: PathBuf,
    specs: &'a SpecIndex,
    concepts: BTreeSet<String>,
    /// Binary name -> source file.
    bins: BTreeMap<String, PathBuf>,
    rust_files: RefCell<HashMap<PathBuf, Option<syn::File>>>,
}

impl<'a> Resolver<'a> {
    /// `concepts` are the declared concept IDs (`con:…`).
    pub fn new(root: &Path, specs: &'a SpecIndex, concepts: BTreeSet<String>) -> Self {
        Resolver {
            root: root.to_path_buf(),
            specs,
            concepts,
            bins: binaries(root),
            rust_files: RefCell::new(HashMap::new()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn specs(&self) -> &SpecIndex {
        self.specs
    }

    pub fn resolve(&self, reference: &str) -> Resolution {
        match self.lookup(reference) {
            Lookup::Found(_) => Resolution::Resolved,
            Lookup::Broken(message) => Resolution::Broken(message),
        }
    }

    /// Where `reference` points, if it resolves.
    pub fn locate(&self, reference: &str) -> Option<Location> {
        match self.lookup(reference) {
            Lookup::Found(location) => Some(location),
            _ => None,
        }
    }

    fn lookup(&self, reference: &str) -> Lookup {
        let Some((kind, rest)) = reference.split_once(':') else {
            return Lookup::Broken(format!(
                "`{reference}` has no kind prefix (one of {})",
                KINDS.join(", ")
            ));
        };
        if rest.is_empty() {
            return Lookup::Broken(format!("`{reference}` is empty after the prefix"));
        }
        match kind {
            "spec" => match self.specs.resolve(rest) {
                Ok(entry) => Lookup::Found(Location::at(entry.source.clone(), entry.line)),
                Err(err) => Lookup::Broken(err.to_string()),
            },
            "con" => {
                let file = self.root.join("kg/concepts").join(format!("{}.md", rest));
                found_if(
                    self.concepts.contains(reference),
                    Location::at(file, 1),
                    || format!("no concept `{reference}` in kg/concepts/"),
                )
            }
            "chg" => match self.change_dir(rest) {
                Some(dir) => {
                    let proposal = dir.join("proposal.md");
                    Lookup::Found(Location::file(if proposal.is_file() {
                        proposal
                    } else {
                        dir
                    }))
                }
                None => Lookup::Broken(format!(
                    "no OpenSpec change `{rest}` in openspec/changes/ or its archive"
                )),
            },
            "dec" => self.decision(rest),
            "fn" | "type" | "const" => self.rust_item(kind, rest),
            "bin" => match self.bins.get(rest) {
                Some(file) => Lookup::Found(Location::file(file.clone())),
                None => Lookup::Broken(format!(
                    "no binary `{rest}`; known: {}",
                    self.bins.keys().cloned().collect::<Vec<_>>().join(", ")
                )),
            },
            "file" => {
                let file = self.root.join(rest);
                let exists = file.is_file();
                found_if(exists, Location::file(file), || format!("no file `{rest}`"))
            }
            "doc" => self.doc(rest),
            _ => Lookup::Broken(format!(
                "unknown kind `{kind}:` (one of {})",
                KINDS.join(", ")
            )),
        }
    }

    /// Whether `name` is a capability (a directory below `openspec/specs/`).
    pub fn is_capability(&self, name: &str) -> bool {
        self.specs.entries().iter().any(|e| e.capability == name)
    }

    /// The directory of an active or archived OpenSpec change.
    pub fn change_dir(&self, name: &str) -> Option<PathBuf> {
        if name.contains('/') || name == "archive" {
            return None;
        }
        let changes = self.root.join("openspec/changes");
        [changes.join(name), changes.join("archive").join(name)]
            .into_iter()
            .find(|dir| dir.is_dir())
    }

    fn decision(&self, rest: &str) -> Lookup {
        let Some((change, slug)) = rest.split_once('/') else {
            return Lookup::Broken(format!(
                "`dec:{rest}`: expected `dec:<change>/<decision-slug>`"
            ));
        };
        let Some(dir) = self.change_dir(change) else {
            return Lookup::Broken(format!("no OpenSpec change `{change}`"));
        };
        let design = dir.join("design.md");
        let Ok(text) = fs::read_to_string(&design) else {
            return Lookup::Broken(format!("change `{change}` has no design.md"));
        };
        let found = decisions::parse_design(&text);
        match found.iter().find(|d| d.slug == slug) {
            Some(decision) => Lookup::Found(Location::at(design, decision.line)),
            None => Lookup::Broken(format!(
                "no decision `{slug}` in {} ({} decisions there)",
                self.relative(&design),
                found.len()
            )),
        }
    }

    fn rust_item(&self, kind: &str, path: &str) -> Lookup {
        let segments: Vec<&str> = path.split("::").collect();
        if segments.iter().any(|s| s.is_empty()) {
            return Lookup::Broken(format!("`{kind}:{path}`: malformed Rust path"));
        }
        // Try the longest module prefix first: `a::b::C::f` may be in
        // src/a/b.rs (`impl C`), src/a.rs (`mod b`), or src/lib.rs.
        for split in (0..segments.len()).rev() {
            let modules = &segments[..split];
            let candidates = if modules.is_empty() {
                vec![self.root.join("src/lib.rs")]
            } else {
                let base = self.root.join("src").join(modules.join("/"));
                vec![base.with_extension("rs"), base.join("mod.rs")]
            };
            for file in candidates.into_iter().filter(|f| f.is_file()) {
                let item = &segments[split..];
                if self.with_rust_file(&file, |syntax| find_item(&syntax.items, item, kind)) {
                    let line = fs::read_to_string(&file)
                        .map(|text| rust_item_line(&text, kind, item))
                        .unwrap_or(0);
                    return Lookup::Found(Location::at(file, line));
                }
            }
        }
        Lookup::Broken(format!("no {kind} `{path}` below src/"))
    }

    fn with_rust_file(&self, file: &Path, f: impl FnOnce(&syn::File) -> bool) -> bool {
        let mut cache = self.rust_files.borrow_mut();
        let parsed = cache.entry(file.to_path_buf()).or_insert_with(|| {
            fs::read_to_string(file)
                .ok()
                .and_then(|text| syn::parse_file(&text).ok())
        });
        parsed.as_ref().is_some_and(f)
    }

    fn doc(&self, rest: &str) -> Lookup {
        let (path, anchor) = rest.split_once('#').unwrap_or((rest, ""));
        let file = self.root.join(path);
        let Ok(text) = fs::read_to_string(&file) else {
            return Lookup::Broken(format!("no doc file `{path}`"));
        };
        if anchor.is_empty() {
            return Lookup::Found(Location::file(file));
        }
        match heading_anchors(&text)
            .into_iter()
            .find(|(a, _)| a == anchor)
        {
            Some((_, line)) => Lookup::Found(Location::at(file, line)),
            None => Lookup::Broken(format!("no heading with anchor `#{anchor}` in `{path}`")),
        }
    }

    /// `path` relative to the project root, for messages and output.
    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}

fn found_if(ok: bool, location: Location, message: impl FnOnce() -> String) -> Lookup {
    if ok {
        Lookup::Found(location)
    } else {
        Lookup::Broken(message())
    }
}

/// Binary name -> source file: `[[bin]]` entries of `Cargo.toml` (with their
/// `path`, default `src/bin/<name>.rs`) plus every `src/bin/*.rs`.
fn binaries(root: &Path) -> BTreeMap<String, PathBuf> {
    let mut bins = BTreeMap::new();
    if let Ok(manifest) = fs::read_to_string(root.join("Cargo.toml")) {
        let mut in_bin = false;
        let mut current: Option<(String, Option<String>)> = None;
        let mut finish = |current: &mut Option<(String, Option<String>)>| {
            if let Some((name, path)) = current.take() {
                let path = path.unwrap_or_else(|| format!("src/bin/{name}.rs"));
                bins.insert(name, root.join(path));
            }
        };
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                finish(&mut current);
                in_bin = line == "[[bin]]";
                continue;
            }
            if !in_bin {
                continue;
            }
            if let Some(value) = toml_string(line, "name") {
                current = Some((value, current.and_then(|c| c.1)));
            } else if let Some(value) = toml_string(line, "path") {
                current = Some(match current {
                    Some((name, _)) => (name, Some(value)),
                    None => (String::new(), Some(value)),
                });
            }
        }
        finish(&mut current);
    }
    bins.remove("");
    if let Ok(entries) = fs::read_dir(root.join("src/bin")) {
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_some_and(|e| e == "rs") {
                if let Some(stem) = path.file_stem() {
                    bins.entry(stem.to_string_lossy().into_owned())
                        .or_insert(path);
                }
            }
        }
    }
    bins
}

/// `key = "value"` -> `value`.
fn toml_string(line: &str, key: &str) -> Option<String> {
    let value = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
    Some(value.trim().trim_matches('"').to_string())
}

/// Best-effort 1-based line of a Rust item (`syn` spans carry no lines
/// outside a proc macro): the declaration after its `impl`/`trait`/`mod`
/// owner, if any. 0 when not found.
fn rust_item_line(text: &str, kind: &str, path: &[&str]) -> usize {
    let Some((name, owners)) = path.split_last() else {
        return 0;
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut start = 0;
    for owner in owners {
        if let Some(at) = (start..lines.len()).find(|&i| {
            let line = lines[i].trim_start();
            (line.starts_with("impl") || line.contains("trait ") || line.contains("mod "))
                && contains_word(line, owner)
        }) {
            start = at;
        }
    }
    let keywords: &[&str] = match kind {
        "fn" => &["fn"],
        "type" => &["struct", "enum", "trait", "type", "union"],
        _ => &["const", "static"],
    };
    (start..lines.len())
        .find(|&i| {
            keywords
                .iter()
                .any(|keyword| contains_word(lines[i], &format!("{keyword} {name}")))
        })
        .map_or(0, |i| i + 1)
}

fn contains_word(line: &str, word: &str) -> bool {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    line.match_indices(word).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

fn find_item(items: &[syn::Item], path: &[&str], kind: &str) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return items.iter().any(|item| item_matches(item, first, kind));
    }
    items.iter().any(|item| match item {
        syn::Item::Mod(module) if module.ident == first => module
            .content
            .as_ref()
            .is_some_and(|(_, inner)| find_item(inner, rest, kind)),
        syn::Item::Impl(block) if rest.len() == 1 && self_type_is(&block.self_ty, first) => block
            .items
            .iter()
            .any(|item| impl_item_matches(item, rest[0], kind)),
        syn::Item::Trait(tr) if rest.len() == 1 && tr.ident == first => tr
            .items
            .iter()
            .any(|item| trait_item_matches(item, rest[0], kind)),
        _ => false,
    })
}

fn item_matches(item: &syn::Item, name: &str, kind: &str) -> bool {
    use syn::Item;
    match (kind, item) {
        ("fn", Item::Fn(f)) => f.sig.ident == name,
        ("type", Item::Struct(s)) => s.ident == name,
        ("type", Item::Enum(e)) => e.ident == name,
        ("type", Item::Trait(t)) => t.ident == name,
        ("type", Item::Type(t)) => t.ident == name,
        ("type", Item::Union(u)) => u.ident == name,
        ("const", Item::Const(c)) => c.ident == name,
        ("const", Item::Static(s)) => s.ident == name,
        _ => false,
    }
}

fn impl_item_matches(item: &syn::ImplItem, name: &str, kind: &str) -> bool {
    use syn::ImplItem;
    match (kind, item) {
        ("fn", ImplItem::Fn(f)) => f.sig.ident == name,
        ("const", ImplItem::Const(c)) => c.ident == name,
        ("type", ImplItem::Type(t)) => t.ident == name,
        _ => false,
    }
}

fn trait_item_matches(item: &syn::TraitItem, name: &str, kind: &str) -> bool {
    use syn::TraitItem;
    match (kind, item) {
        ("fn", TraitItem::Fn(f)) => f.sig.ident == name,
        ("const", TraitItem::Const(c)) => c.ident == name,
        ("type", TraitItem::Type(t)) => t.ident == name,
        _ => false,
    }
}

fn self_type_is(ty: &syn::Type, name: &str) -> bool {
    match ty {
        syn::Type::Path(path) => path.path.segments.last().is_some_and(|s| s.ident == name),
        _ => false,
    }
}

/// GitHub-style anchors of all Markdown headings with their 1-based lines
/// (code fences skipped, duplicates numbered `-1`, `-2`, …).
pub fn heading_anchors(text: &str) -> Vec<(String, usize)> {
    let mut anchors = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut in_fence = false;
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let level = line.chars().take_while(|&c| c == '#').count();
        if level == 0 || !line[level..].starts_with(' ') {
            continue;
        }
        let base = github_anchor(line[level..].trim());
        let count = counts.entry(base.clone()).or_insert(0);
        let anchor = if *count == 0 {
            base.clone()
        } else {
            format!("{base}-{count}")
        };
        anchors.push((anchor, index + 1));
        *count += 1;
    }
    anchors
}

fn github_anchor(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project")
    }

    fn check_all(resolver: &Resolver, cases: &[(&str, bool)]) {
        for (reference, ok) in cases {
            let resolution = resolver.resolve(reference);
            assert_eq!(
                resolution == Resolution::Resolved,
                *ok,
                "{reference}: {resolution:?}"
            );
        }
    }

    fn with_resolver(test: impl FnOnce(&Resolver)) {
        let root = fixture();
        let specs = SpecIndex::load(&root.join("openspec")).unwrap();
        let concepts = ["con:demo".to_string()].into_iter().collect();
        test(&Resolver::new(&root, &specs, concepts));
    }

    #[test]
    fn resolves_openspec_and_concept_references() {
        with_resolver(|r| {
            check_all(
                r,
                &[
                    ("spec:demo/things-merge", true),
                    ("spec:demo/two-things-become-one", true),
                    ("spec:demo/two-things-become-on", false),
                    ("con:demo", true),
                    ("con:missing", false),
                    ("chg:2026-01-01-add-things", true),
                    ("chg:active-change", true),
                    ("chg:archive", false),
                    ("chg:missing", false),
                    ("dec:2026-01-01-add-things/things-merge-eagerly", true),
                    ("dec:2026-01-01-add-things/no-undo-support", true),
                    ("dec:2026-01-01-add-things/missing", false),
                    ("dec:missing/things-merge-eagerly", false),
                    ("dec:2026-01-01-add-things", false),
                ],
            );
            assert!(r.is_capability("demo"));
            assert!(!r.is_capability("missing"));
        });
    }

    #[test]
    fn resolves_rust_items() {
        with_resolver(|r| {
            check_all(
                r,
                &[
                    ("fn:root_fn", true),
                    ("fn:things::build", true),
                    ("type:things::Thing", true),
                    ("fn:things::Thing::method", true),
                    ("const:things::Thing::LIMIT", true),
                    ("const:things::MAX", true),
                    ("fn:things::inner::nested", true),
                    ("fn:things::Shape::area", true),
                    ("fn:stats::stat", true),
                    ("fn:things::missing", false),
                    ("type:things::build", false),
                    ("fn:things::Thing::missing", false),
                    ("fn:nowhere::f", false),
                    ("fn:things::", false),
                ],
            );
        });
    }

    #[test]
    fn resolves_files_docs_and_binaries() {
        with_resolver(|r| {
            check_all(
                r,
                &[
                    ("file:src/things.rs", true),
                    ("file:src/missing.rs", false),
                    ("doc:README.md", true),
                    ("doc:README.md#file-format", true),
                    ("doc:README.md#file-format-1", true),
                    ("doc:README.md#get_things", true),
                    ("doc:README.md#not-a-heading", false),
                    ("doc:missing.md", false),
                    ("bin:demo-tool", true),
                    ("bin:demo-bin", true),
                    ("bin:missing", false),
                ],
            );
        });
    }

    #[test]
    fn rejects_malformed_references() {
        with_resolver(|r| {
            check_all(
                r,
                &[
                    ("no-prefix", false),
                    ("spec:", false),
                    ("url:https://x", false),
                ],
            );
        });
        assert_eq!(kind("spec:a/b"), Some("spec"));
        assert_eq!(kind("url:x"), None);
    }

    #[test]
    fn github_anchors() {
        let text = "# Title\n## `get_things`\n### File format\n### File format\n```\n## Not a heading\n```\n## Ünïcode & Co.\n";
        let expected = [
            ("title", 1),
            ("get_things", 2),
            ("file-format", 3),
            ("file-format-1", 4),
            ("ünïcode--co", 8),
        ];
        assert_eq!(
            heading_anchors(text),
            expected.map(|(a, l)| (a.to_string(), l)).to_vec()
        );
    }
}
