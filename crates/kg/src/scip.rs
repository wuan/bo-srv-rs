//! Imports a rust-analyzer SCIP index (`target/kg/index.scip`, produced by
//! `rust-analyzer scip . --output target/kg/index.scip`) as `REFERENCES`
//! edges between the Rust items it maps to kg's `fn:`/`type:`/`const:` IDs.
//!
//! The symbol→ID mapping is the inverse of [`crate::resolve::Resolver::rust_item`]:
//! document path → module path (`src/stats/parse.rs` → `stats::parse`,
//! `src/stats/mod.rs` → `stats`, `src/lib.rs` → root), then descriptors:
//! `Term`/`Method` → `fn:`, `Type` → `type:`, with `Type::method` rendered as
//! `Type::method`. `local/` symbols and external symbols (std, dependencies)
//! are skipped.

use std::path::{Path, PathBuf};

use protobuf::Message;
use scip::types::{descriptor, Index, Occurrence};
use syn::spanned::Spanned;

use crate::resolve::Location;

/// One edge from the SCIP index: `from_id` references `to_id` at `location`.
/// `is_call` is true when the occurrence is a call site (detected via syn).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub from_id: String,
    pub to_id: String,
    pub location: Location,
    pub is_call: bool,
}

/// Whether `target/kg/index.scip` under `root` exists.
pub fn index_exists(root: &Path) -> bool {
    root.join("target/kg/index.scip").is_file()
}

/// Whether `target/kg/index.scip` is older than the newest file under `src/`.
/// Returns `false` when the index does not exist.
pub fn is_stale(root: &Path) -> bool {
    let index_path = root.join("target/kg/index.scip");
    if !index_path.is_file() {
        return false;
    }
    let Ok(index_mtime) = std::fs::metadata(&index_path).and_then(|m| m.modified()) else {
        return false;
    };
    let Some(newest) = newest_src_mtime(root) else {
        return false;
    };
    newest > index_mtime
}

fn newest_src_mtime(root: &Path) -> Option<std::time::SystemTime> {
    let src = root.join("src");
    let mut newest = None;
    for entry in walkdir(&src) {
        if entry.is_file() {
            if let Ok(m) = std::fs::metadata(&entry).and_then(|m| m.modified()) {
                if newest.is_none_or(|n| m > n) {
                    newest = Some(m);
                }
            }
        }
    }
    newest
}

fn walkdir(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(walkdir(&path));
            } else {
                files.push(path);
            }
        }
    }
    files
}

/// Parses the SCIP index at `path` and returns its `REFERENCES` edges.
/// `root` is the project root; document paths and locations are resolved
/// against it.
pub fn load(path: &Path, root: &Path) -> Result<Vec<Reference>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let index = Index::parse_from_bytes(&bytes)
        .map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    Ok(collect(&index, root))
}

fn collect(index: &Index, root: &Path) -> Vec<Reference> {
    let mut edges = Vec::new();
    for document in &index.documents {
        let Some(module_path) = module_path(&document.relative_path) else {
            continue;
        };
        let file = root.join(&document.relative_path);
        let source = std::fs::read_to_string(&file).ok();
        // Parse the source to build an item-range map for enclosing-symbol
        // detection (rust-analyzer does not populate enclosing_range).
        let item_map = source
            .as_deref()
            .and_then(|text| syn::parse_file(text).ok())
            .map(|syntax| item_ranges(&syntax, &module_path));
        for occurrence in &document.occurrences {
            let Some(to_id) = symbol_to_id(&occurrence.symbol, &module_path) else {
                continue;
            };
            let Some(from_id) = item_map
                .as_ref()
                .and_then(|ranges| enclosing_item(occurrence, ranges))
                .or_else(|| enclosing_symbol_id_scip(occurrence, &document.occurrences, &module_path))
            else {
                continue;
            };
            // Skip self-references (e.g. a definition occurrence enclosed by
            // its own item span).
            if from_id == to_id {
                continue;
            }
            let line = occurrence_line(occurrence);
            let is_call = source
                .as_deref()
                .is_some_and(|text| occurrence_is_call(occurrence, text));
            edges.push(Reference {
                from_id,
                to_id,
                location: Location { file: file.clone(), line },
                is_call,
            });
        }
    }
    edges
}

/// A syn item's span as (start_line_1based, start_col, end_line_1based, end_col)
/// plus its kg ID.
type ItemRange = ((usize, usize, usize, usize), String);

/// Collects all items (fns, impl methods, consts, types) with their spans
/// and kg IDs, using proc-macro2 span-locations (1-based line, 0-based column).
fn item_ranges(syntax: &syn::File, module_path: &[String]) -> Vec<ItemRange> {
    use syn::visit::Visit;
    struct V<'a> {
        module_path: &'a [String],
        ranges: Vec<ItemRange>,
        owner: Option<String>,
    }
    fn span_tuple(span: proc_macro2::Span) -> (usize, usize, usize, usize) {
        let s = span.start();
        let e = span.end();
        (s.line, s.column, e.line, e.column)
    }
    fn make_id(module_path: &[String], name: &str, kind: &str, owner: Option<&str>) -> String {
        let mut parts = module_path.to_vec();
        if let Some(o) = owner {
            parts.push(o.to_string());
        }
        parts.push(name.to_string());
        format!("{kind}:{}", parts.join("::"))
    }
    impl<'a> Visit<'_> for V<'a> {
        fn visit_item_fn(&mut self, node: &syn::ItemFn) {
            let id = make_id(self.module_path, &node.sig.ident.to_string(), "fn", None);
            self.ranges.push((span_tuple(node.span()), id));
            syn::visit::visit_item_fn(self, node);
        }
        fn visit_item_struct(&mut self, node: &syn::ItemStruct) {
            let id = make_id(self.module_path, &node.ident.to_string(), "type", None);
            self.ranges.push((span_tuple(node.span()), id));
            syn::visit::visit_item_struct(self, node);
        }
        fn visit_item_enum(&mut self, node: &syn::ItemEnum) {
            let id = make_id(self.module_path, &node.ident.to_string(), "type", None);
            self.ranges.push((span_tuple(node.span()), id));
            syn::visit::visit_item_enum(self, node);
        }
        fn visit_item_const(&mut self, node: &syn::ItemConst) {
            let id = make_id(self.module_path, &node.ident.to_string(), "const", None);
            self.ranges.push((span_tuple(node.span()), id));
            syn::visit::visit_item_const(self, node);
        }
        fn visit_item_static(&mut self, node: &syn::ItemStatic) {
            let id = make_id(self.module_path, &node.ident.to_string(), "const", None);
            self.ranges.push((span_tuple(node.span()), id));
            syn::visit::visit_item_static(self, node);
        }
        fn visit_item_impl(&mut self, node: &syn::ItemImpl) {
            let owner = if let syn::Type::Path(p) = &*node.self_ty {
                p.path.segments.last().map(|s| s.ident.to_string())
            } else {
                None
            };
            let saved = self.owner.clone();
            self.owner = owner;
            syn::visit::visit_item_impl(self, node);
            self.owner = saved;
        }
        fn visit_impl_item_fn(&mut self, node: &syn::ImplItemFn) {
            let id = make_id(
                self.module_path,
                &node.sig.ident.to_string(),
                "fn",
                self.owner.as_deref(),
            );
            self.ranges.push((span_tuple(node.span()), id));
            syn::visit::visit_impl_item_fn(self, node);
        }
    }
    let mut v = V {
        module_path,
        ranges: Vec::new(),
        owner: None,
    };
    for item in &syntax.items {
        v.visit_item(item);
    }
    v.ranges
}

/// Finds the smallest item whose span contains the occurrence.
/// SCIP ranges are 0-based line, 0-based byte-column; syn spans are 1-based
/// line, 0-based char-column. We compare in (line, col) space after
/// converting the SCIP column from bytes to chars.
fn enclosing_item(occ: &Occurrence, ranges: &[ItemRange]) -> Option<String> {
    let range = occurrence_range(occ);
    if range.len() < 3 {
        return None;
    }
    // SCIP: 0-based line, byte offset. Convert to 1-based line for comparison.
    let occ_line_1 = range[0] as usize + 1;
    let occ_col = range[1] as usize;
    let mut best: Option<&ItemRange> = None;
    for item in ranges {
        let (sl, sc, el, ec) = item.0;
        // Occurrence start must be within [start, end] of the item span.
        let after_start = occ_line_1 > sl || (occ_line_1 == sl && occ_col >= sc);
        let before_end = occ_line_1 < el || (occ_line_1 == el && occ_col <= ec);
        if after_start && before_end {
            // Pick the smallest (innermost) span.
            let item_size = (el - sl, ec);
            let better = match best {
                None => true,
                Some(b) => {
                    let (_, _, bel, bec) = b.0;
                    let best_lines = bel.saturating_sub(sl);
                    let item_lines = el - sl;
                    item_lines < best_lines || (item_lines == best_lines && item_size.1 < bec)
                }
            };
            if better {
                best = Some(item);
            }
        }
    }
    best.map(|(_, id)| id.clone())
}

/// Whether the occurrence is a call site: the character right after the
/// occurrence's end range is `(` (skipping whitespace).
fn occurrence_is_call(occ: &Occurrence, source: &str) -> bool {
    let range = occurrence_range(occ);
    if range.len() < 3 {
        return false;
    }
    let byte_offset = line_char_to_byte(source, range[0] as usize, range[2] as usize);
    let Some(mut pos) = byte_offset else { return false };
    // Skip whitespace after the occurrence.
    let bytes = source.as_bytes();
    while pos < bytes.len() && (bytes[pos] as char).is_whitespace() {
        pos += 1;
    }
    pos < bytes.len() && bytes[pos] == b'('
}

/// Converts a 0-based (line, byte_offset_in_line) pair to a byte offset in `source`.
/// SCIP from rust-analyzer uses UTF-8 byte offsets within the line.
fn line_char_to_byte(source: &str, line: usize, byte_in_line: usize) -> Option<usize> {
    let mut current_line = 0;
    let mut line_start = 0;
    for (i, ch) in source.char_indices() {
        if current_line == line {
            return Some(line_start + byte_in_line.min(source.len() - line_start));
        }
        if ch == '\n' {
            current_line += 1;
            line_start = i + 1;
        }
    }
    if current_line == line {
        Some(line_start + byte_in_line.min(source.len() - line_start))
    } else {
        None
    }
}

/// `src/stats/parse.rs` → `stats::parse`, `src/stats/mod.rs` → `stats`,
/// `src/lib.rs` → `""` (root). Returns `None` for paths outside `src/`.
fn module_path(relative_path: &str) -> Option<Vec<String>> {
    let path = relative_path.replace('\\', "/");
    let rest = path.strip_prefix("src/")?;
    let mut segments: Vec<String> = rest
        .split('/')
        .map(str::to_string)
        .collect();
    if segments.is_empty() {
        return None;
    }
    // Strip `.rs` extension from the last segment.
    let last = segments.last_mut().unwrap();
    if let Some(stem) = last.strip_suffix(".rs") {
        *last = stem.to_string();
    } else {
        return None;
    }
    // `mod.rs` collapses into its parent module.
    if segments.last().is_some_and(|s| s == "mod") {
        segments.pop();
    }
    // `src/lib.rs` is the crate root: empty module path.
    if segments.len() == 1 && segments[0] == "lib" {
        segments.clear();
    }
    Some(segments)
}

/// Maps a SCIP symbol string to a kg ID (`fn:`, `type:`, `const:`).
/// The rust-analyzer SCIP symbols include the full module path as
/// `Package`/`Namespace` descriptors, so no separate module path is needed.
/// Returns `None` for `local/` symbols, external symbols, and symbols that
/// do not map.
fn symbol_to_id(symbol: &str, _module_path: &[String]) -> Option<String> {
    if symbol.starts_with("local ") {
        return None;
    }
    let parsed = scip::symbol::parse_symbol(symbol).ok()?;
    // External symbols have a different scheme; skip them.
    if parsed.scheme != "rust-analyzer" && !parsed.scheme.is_empty() {
        return None;
    }
    descriptors_to_id(&parsed.descriptors)
}

fn descriptors_to_id(descriptors: &[scip::types::Descriptor]) -> Option<String> {
    use descriptor::Suffix;
    if descriptors.is_empty() {
        return None;
    }
    // The descriptors are: [module..., Type?, Term/Method/...]
    let mut path_parts: Vec<String> = Vec::new();
    let mut kind_prefix = String::new();
    let mut item_name = String::new();
    let mut owner_type: Option<String> = None;

    for (i, desc) in descriptors.iter().enumerate() {
        let suffix = desc.suffix.enum_value().ok()?;
        match suffix {
            Suffix::Package | Suffix::Namespace => {
                path_parts.push(desc.name.clone());
            }
            Suffix::Type => {
                if i == descriptors.len() - 1 {
                    kind_prefix = "type:".to_string();
                    item_name = desc.name.clone();
                } else {
                    owner_type = Some(desc.name.clone());
                }
            }
            Suffix::Term => {
                kind_prefix = "fn:".to_string();
                item_name = desc.name.clone();
            }
            Suffix::Method => {
                kind_prefix = "fn:".to_string();
                item_name = desc.name.clone();
            }
            Suffix::Meta => {
                kind_prefix = "const:".to_string();
                item_name = desc.name.clone();
            }
            _ => return None,
        }
    }

    if kind_prefix.is_empty() {
        return None;
    }

    let mut full_path = path_parts.join("::");
    if let Some(owner) = owner_type {
        if !full_path.is_empty() {
            full_path.push_str("::");
        }
        full_path.push_str(&owner);
    }
    if !full_path.is_empty() {
        full_path.push_str("::");
    }
    full_path.push_str(&item_name);
    Some(format!("{kind_prefix}{full_path}"))
}

/// Fallback: finds the enclosing symbol via the SCIP `enclosing_range` field
/// (rust-analyzer only populates it for crate-root symbols).
fn enclosing_symbol_id_scip(
    occurrence: &Occurrence,
    all_occurrences: &[Occurrence],
    module_path: &[String],
) -> Option<String> {
    // The enclosing range is the range that contains this occurrence.
    let enclosing = occurrence_enclosing_range(occurrence)?;
    // Find the occurrence whose range exactly matches the enclosing range
    // and that is a definition (symbol_roles & 1 == 1).
    for other in all_occurrences {
        if other.symbol.is_empty() {
            continue;
        }
        let other_range = occurrence_range(other);
        if other_range == enclosing && (other.symbol_roles & 1) == 1 {
            return symbol_to_id(&other.symbol, module_path);
        }
    }
    // Fallback: if no exact match, try the first occurrence whose range
    // contains this one and is a definition.
    for other in all_occurrences {
        if other.symbol.is_empty() || (other.symbol_roles & 1) != 1 {
            continue;
        }
        let other_range = occurrence_range(other);
        if range_contains(&other_range, &occurrence_range(occurrence)) {
            return symbol_to_id(&other.symbol, module_path);
        }
    }
    None
}

fn occurrence_range(occ: &Occurrence) -> Vec<i32> {
    if !occ.range.is_empty() {
        occ.range.clone()
    } else if let Some(single) = &occ.typed_range {
        match single {
            scip::types::occurrence::Typed_range::SingleLineRange(r) => {
                vec![r.line, r.start_character, r.end_character]
            }
            scip::types::occurrence::Typed_range::MultiLineRange(r) => {
                vec![r.start_line, r.start_character, r.end_line, r.end_character]
            }
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    }
}

fn occurrence_enclosing_range(occ: &Occurrence) -> Option<Vec<i32>> {
    if !occ.enclosing_range.is_empty() {
        Some(occ.enclosing_range.clone())
    } else {
        occ.typed_enclosing_range.as_ref().map(|te| match te {
            scip::types::occurrence::Typed_enclosing_range::SingleLineEnclosingRange(r) => {
                vec![r.line, r.start_character, r.end_character]
            }
            scip::types::occurrence::Typed_enclosing_range::MultiLineEnclosingRange(r) => {
                vec![r.start_line, r.start_character, r.end_line, r.end_character]
            }
            _ => Vec::new(),
        })
    }
}

fn occurrence_line(occ: &Occurrence) -> usize {
    let range = occurrence_range(occ);
    if range.is_empty() {
        0
    } else {
        // SCIP ranges are 0-based; kg locations are 1-based.
        (range[0] + 1) as usize
    }
}

fn range_contains(outer: &[i32], inner: &[i32]) -> bool {
    if outer.len() < 3 || inner.len() < 3 {
        return false;
    }
    let (ol, oc) = (outer[0], outer[1]);
    let (il, ic) = (inner[0], inner[1]);
    if ol < il || (ol == il && oc <= ic) {
        let (oe, mut oend_c) = if outer.len() >= 4 {
            (outer[2], outer[3])
        } else {
            (outer[0], outer[2])
        };
        let (ie, iend_c) = if inner.len() >= 4 {
            (inner[2], inner[3])
        } else {
            (inner[0], inner[2])
        };
        let _ = &mut oend_c;
        oe > ie || (oe == ie && oend_c >= iend_c)
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_path_strips_src_and_extension() {
        assert_eq!(
            module_path("src/stats/parse.rs"),
            Some(vec!["stats".to_string(), "parse".to_string()])
        );
        assert_eq!(
            module_path("src/stats/mod.rs"),
            Some(vec!["stats".to_string()])
        );
        assert_eq!(module_path("src/lib.rs"), Some(vec![]));
        assert_eq!(module_path("src/main.rs"), Some(vec!["main".to_string()]));
        assert_eq!(module_path("tests/foo.rs"), None);
        assert_eq!(module_path("src/foo.txt"), None);
    }

    #[test]
    fn symbol_to_id_maps_descriptors() {
        let module = vec!["stats".to_string(), "parse".to_string()];

        // Term in module → fn:
        assert_eq!(
            symbol_to_id(
                "rust-analyzer cargo blitzortung-srv 0.1.0 stats/parse/parse_row.",
                &module
            ),
            Some("fn:stats::parse::parse_row".to_string())
        );

        // Type in module → type:
        assert_eq!(
            symbol_to_id(
                "rust-analyzer cargo blitzortung-srv 0.1.0 stats/parse/ServiceLogRow#",
                &module
            ),
            Some("type:stats::parse::ServiceLogRow".to_string())
        );

        // Method on a type → fn:Type::method
        assert_eq!(
            symbol_to_id(
                "rust-analyzer cargo blitzortung-srv 0.1.0 stats/parse/ServiceLogRow#method().",
                &module
            ),
            Some("fn:stats::parse::ServiceLogRow::method".to_string())
        );

        // Root-level term (module is empty, e.g. src/lib.rs)
        assert_eq!(
            symbol_to_id("rust-analyzer cargo blitzortung-srv 0.1.0 root_fn.", &[]),
            Some("fn:root_fn".to_string())
        );

        // Local symbols are skipped
        assert_eq!(symbol_to_id("local abc123", &module), None);

        // External symbols (different scheme) are skipped
        assert_eq!(
            symbol_to_id("protobuf cargo protobuf 3.0.0 some/thing.", &module),
            None
        );
    }

    fn make_occurrence(range: Vec<i32>) -> Occurrence {
        Occurrence {
            range,
            symbol: String::new(),
            symbol_roles: 0,
            override_documentation: vec![],
            syntax_kind: Default::default(),
            diagnostics: vec![],
            enclosing_range: vec![],
            typed_range: None,
            typed_enclosing_range: None,
            special_fields: Default::default(),
        }
    }

    #[test]
    fn occurrence_is_call_detects_parenthesis_after_symbol() {
        // `parse_row(x)` — occurrence covers "parse_row" at line 5 (0-based), cols 4-13
        let source = "fn run() {\n    let x = 1;\n    let y = 2;\n    let z = 3;\n    let w = 4;\n    parse_row(data)\n}\n";
        let occ = make_occurrence(vec![5, 4, 13]);
        assert!(occurrence_is_call(&occ, source));

        // `let row = ServiceLogRow::new()` — type reference, not a call of the type itself
        // (followed by `::`, not `(`)
        let source2 = "fn run() {\n    let row = ServiceLogRow::new();\n}\n";
        // occurrence covers "ServiceLogRow" at line 1, cols 13-26
        let occ2 = make_occurrence(vec![1, 13, 26]);
        assert!(!occurrence_is_call(&occ2, source2));

        // `foo (x)` with space — still a call
        let source3 = "fn a() {\n    foo (1);\n}\n";
        let occ3 = make_occurrence(vec![1, 4, 7]);
        assert!(occurrence_is_call(&occ3, source3));

        // Just a reference, no call: `let x = foo;`
        let source4 = "fn a() {\n    let x = foo;\n}\n";
        let occ4 = make_occurrence(vec![1, 13, 16]);
        assert!(!occurrence_is_call(&occ4, source4));
    }
}
