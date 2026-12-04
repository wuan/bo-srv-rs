//! Collects `#[verifies(...)]` links from Rust sources.
//!
//! The sources are parsed with `syn`, so attributes inside comments or
//! strings are ignored and multi-line attributes are handled.  `syn` spans
//! carry no line numbers outside a proc macro (that would need the
//! `proc-macro2/span-locations` feature), so a function's line is looked up
//! in the source text: the n-th function named `x` in syntax order is the
//! n-th `fn x` in the text.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{LitStr, Token};

/// One function carrying a `#[verifies(...)]` attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub file: PathBuf,
    /// 1-based line of the `fn` (0 if it could not be located).
    pub line: usize,
    /// Module path inside the file plus function name, e.g. `tests::merges`.
    pub function: String,
    pub ids: Vec<String>,
}

/// A source file or attribute that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanProblem {
    pub file: PathBuf,
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub links: Vec<Link>,
    pub problems: Vec<ScanProblem>,
    pub files: usize,
}

/// Scans every `*.rs` file below `dirs` (sorted, recursively; `target` and
/// hidden directories are skipped).  Missing directories are ignored.
pub fn scan_dirs(dirs: &[PathBuf]) -> io::Result<Scan> {
    let mut scan = Scan::default();
    for dir in dirs {
        let mut files = Vec::new();
        collect_rust_files(dir, &mut files)?;
        for file in files {
            scan.files += 1;
            let text = fs::read_to_string(&file)?;
            match scan_source(&file, &text) {
                Ok((links, problems)) => {
                    scan.links.extend(links);
                    scan.problems.extend(problems);
                }
                Err(err) => scan.problems.push(ScanProblem {
                    file: file.clone(),
                    line: 0,
                    message: format!("cannot parse file, links in it are not checked: {err}"),
                }),
            }
        }
    }
    Ok(scan)
}

/// Collects the links of one source file.
pub fn scan_source(file: &Path, text: &str) -> syn::Result<(Vec<Link>, Vec<ScanProblem>)> {
    let syntax = syn::parse_file(text)?;
    let mut visitor = Visitor {
        modules: Vec::new(),
        found: Vec::new(),
        problems: Vec::new(),
    };
    visitor.visit_file(&syntax);

    let mut search_from: HashMap<String, usize> = HashMap::new();
    let mut links = Vec::new();
    for found in visitor.found {
        let start = search_from.get(&found.name).copied().unwrap_or(0);
        let line = find_fn_line(text, &found.name, start);
        if let Some(line) = line {
            search_from.insert(found.name.clone(), line);
        }
        let line = line.unwrap_or(0);
        match found.ids {
            Ok(ids) => links.push(Link {
                file: file.to_path_buf(),
                line,
                function: found.path,
                ids,
            }),
            Err(message) => visitor.problems.push(ScanProblem {
                file: file.to_path_buf(),
                line,
                message: format!("`{}`: {message}", found.path),
            }),
        }
    }
    Ok((links, visitor.problems))
}

struct Found {
    name: String,
    path: String,
    ids: Result<Vec<String>, String>,
}

struct Visitor {
    modules: Vec<String>,
    found: Vec<Found>,
    problems: Vec<ScanProblem>,
}

impl Visitor {
    fn check(&mut self, attrs: &[syn::Attribute], ident: &syn::Ident) {
        let mut ids: Option<Result<Vec<String>, String>> = None;
        for attr in attrs.iter().filter(|attr| is_verifies(attr)) {
            let parsed = attr
                .parse_args_with(Punctuated::<LitStr, Token![,]>::parse_terminated)
                .map(|lits| lits.iter().map(LitStr::value).collect::<Vec<_>>())
                .map_err(|err| format!("invalid #[verifies] attribute: {err}"));
            // Several `#[verifies]` attributes on one function are merged.
            ids = Some(match (ids, parsed) {
                (None, parsed) => parsed,
                (Some(Ok(mut all)), Ok(more)) => {
                    all.extend(more);
                    Ok(all)
                }
                (Some(Err(err)), _) | (_, Err(err)) => Err(err),
            });
        }
        if let Some(ids) = ids {
            let name = ident.to_string();
            let path = self
                .modules
                .iter()
                .cloned()
                .chain(std::iter::once(name.clone()))
                .collect::<Vec<_>>()
                .join("::");
            self.found.push(Found { name, path, ids });
        }
    }
}

impl<'ast> Visit<'ast> for Visitor {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.modules.push(item.ident.to_string());
        syn::visit::visit_item_mod(self, item);
        self.modules.pop();
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.check(&item.attrs, &item.sig.ident);
        syn::visit::visit_item_fn(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.check(&item.attrs, &item.sig.ident);
        syn::visit::visit_impl_item_fn(self, item);
    }
}

/// `#[verifies(..)]`, `#[spec_link::verifies(..)]`, …
fn is_verifies(attr: &syn::Attribute) -> bool {
    attr.path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == "verifies")
}

/// 1-based line of the first `fn <name>` at or after 1-based line `after + 1`.
fn find_fn_line(text: &str, name: &str, after: usize) -> Option<usize> {
    let needle = format!("fn {name}");
    text.lines()
        .enumerate()
        .skip(after)
        .find(|(_, line)| {
            line.match_indices(&needle).any(|(at, _)| {
                let rest = &line[at + needle.len()..];
                let before_ok = at == 0 || !is_ident_char(line[..at].chars().last().unwrap());
                let after_ok = !rest.starts_with(is_ident_char);
                before_ok && after_ok
            })
        })
        .map(|(index, _)| index + 1)
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn collect_rust_files(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut paths: Vec<PathBuf> = entries
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                collect_rust_files(&path, files)?;
            }
        } else if name.ends_with(".rs") {
            files.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r##"
use spec_link::verifies;

#[verifies("demo/two-things-become-one")]
#[test]
fn top_level() {}

/// Not a link: #[verifies("demo/in-a-comment")]
fn helper() { let _ = "#[verifies(\"demo/in-a-string\")]"; }

mod tests {
    #[spec_link::verifies(
        "demo/things-merge",
        "demo/two-things-become-one",
    )]
    #[tokio::test]
    async fn nested() {}

    mod deeper {
        #[verifies("demo/a")]
        #[verifies("demo/b")]
        fn top_level() {}
    }
}

struct S;
impl S {
    #[verifies("demo/method")]
    fn method(&self) {}
}
"##;

    #[test]
    fn collects_links_with_module_paths_and_lines() {
        let (links, problems) = scan_source(Path::new("lib.rs"), SOURCE).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        let summary: Vec<_> = links
            .iter()
            .map(|l| (l.function.as_str(), l.line, l.ids.join(",")))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("top_level", 6, "demo/two-things-become-one".to_string()),
                (
                    "tests::nested",
                    17,
                    "demo/things-merge,demo/two-things-become-one".to_string()
                ),
                ("tests::deeper::top_level", 22, "demo/a,demo/b".to_string()),
                ("method", 29, "demo/method".to_string()),
            ]
        );
    }

    #[test]
    fn reports_invalid_attributes() {
        let source = "#[verifies(42)]\nfn bad() {}\n";
        let (links, problems) = scan_source(Path::new("lib.rs"), source).unwrap();
        assert!(links.is_empty());
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, 2);
        assert!(problems[0]
            .message
            .starts_with("`bad`: invalid #[verifies] attribute"));
    }

    #[test]
    fn fn_line_lookup_matches_whole_names_only() {
        let text = "fn top_level_extra() {}\nfn top_level() {}\nfn top_level<T>() {}\n";
        assert_eq!(find_fn_line(text, "top_level", 0), Some(2));
        assert_eq!(find_fn_line(text, "top_level", 2), Some(3));
        assert_eq!(find_fn_line(text, "missing", 0), None);
    }
}
