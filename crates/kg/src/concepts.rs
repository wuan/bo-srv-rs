//! Authored concept files: `kg/concepts/<slug>.md`.
//!
//! The YAML front matter is read with a small parser for the subset the
//! format uses (see `kg/README.md`): flat `key: value` scalars and block
//! lists (`key:` followed by `  - item` lines). Anything else (nested
//! mappings, flow lists `[a, b]`, multi-line scalars) is reported as an error
//! instead of being misread. That keeps the format diff-friendly and avoids a
//! YAML dependency.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Concept {
    pub file: PathBuf,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub key: String,
    /// 1-based line of `key:`.
    pub line: usize,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Scalar(String),
    List(Vec<Item>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub text: String,
    /// 1-based line of the `- item`.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub file: PathBuf,
    pub line: usize,
    pub message: String,
}

impl Concept {
    pub fn field(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.key == key)
    }

    pub fn scalar(&self, key: &str) -> Option<&str> {
        match self.field(key).map(|f| &f.value) {
            Some(Value::Scalar(value)) => Some(value),
            _ => None,
        }
    }

    /// `con:<file stem>`, the ID the file must declare.
    pub fn expected_id(&self) -> String {
        expected_id(&self.file)
    }
}

/// `con:<file stem>`: a concept's ID follows from its file name.
pub fn expected_id(file: &Path) -> String {
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("con:{stem}")
}

/// Every `*.md` below `dir` (sorted). A missing directory yields nothing.
pub fn load_dir(dir: &Path) -> io::Result<(Vec<Concept>, Vec<ParseError>)> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(err) => return Err(err),
    };
    let mut paths: Vec<PathBuf> = entries
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "md"));
    paths.sort();

    let mut concepts = Vec::new();
    let mut errors = Vec::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        match parse(&path, &text) {
            Ok(concept) => concepts.push(concept),
            Err(err) => errors.push(err),
        }
    }
    Ok((concepts, errors))
}

/// Parses the front matter of one concept file.
pub fn parse(file: &Path, text: &str) -> Result<Concept, ParseError> {
    let error = |line: usize, message: String| ParseError {
        file: file.to_path_buf(),
        line,
        message,
    };
    let mut lines = text.lines().enumerate();
    match lines.next() {
        Some((_, first)) if first.trim_end() == "---" => {}
        _ => {
            return Err(error(
                1,
                "expected YAML front matter starting with `---`".into(),
            ))
        }
    }

    let mut fields: Vec<Field> = Vec::new();
    for (index, raw) in lines {
        let number = index + 1;
        let line = raw.trim_end();
        if line == "---" {
            return Ok(Concept {
                file: file.to_path_buf(),
                fields,
            });
        }
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            let Some(item) = trimmed
                .strip_prefix("- ")
                .or_else(|| (trimmed == "-").then_some(""))
            else {
                return Err(error(
                    number,
                    "nested mappings are not supported; use `key:` with `- item` lines".into(),
                ));
            };
            let item = unquote(item.trim());
            if item.is_empty() {
                return Err(error(number, "empty list item".into()));
            }
            match fields.last_mut().map(|f| &mut f.value) {
                Some(Value::List(items)) => items.push(Item {
                    text: item.to_string(),
                    line: number,
                }),
                _ => {
                    return Err(error(
                        number,
                        "list item without a preceding `key:` line".into(),
                    ))
                }
            }
            continue;
        }

        let Some((key, value)) = line.split_once(':') else {
            return Err(error(
                number,
                format!("expected `key: value`, got `{line}`"),
            ));
        };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            return Err(error(
                number,
                format!("invalid key `{key}`: use lowercase letters and `_`"),
            ));
        }
        if fields.iter().any(|f| f.key == key) {
            return Err(error(number, format!("duplicate key `{key}`")));
        }
        let value = value.trim();
        if value.starts_with('[') || value.starts_with('{') {
            return Err(error(
                number,
                format!("`{key}`: flow syntax is not supported; write one `- item` per line"),
            ));
        }
        if value == "|" || value == ">" {
            return Err(error(
                number,
                format!("`{key}`: multi-line scalars are not supported; put prose in the body"),
            ));
        }
        fields.push(Field {
            key: key.to_string(),
            line: number,
            value: if value.is_empty() {
                Value::List(Vec::new())
            } else {
                Value::Scalar(unquote(value).to_string())
            },
        });
    }
    Err(error(
        text.lines().count(),
        "front matter is not closed with `---`".into(),
    ))
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return &value[1..value.len() - 1];
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(text: &str) -> Result<Concept, ParseError> {
        parse(Path::new("kg/concepts/demo.md"), text)
    }

    #[test]
    fn parses_scalars_and_block_lists_with_lines() {
        let concept = parse_str(
            "---\nid: con:demo\ntitle: 'Demo concept'\n# a comment\nrelated:\n  - con:other\n\n  - \"con:third\"\nempty:\n---\nBody text.\n",
        )
        .unwrap();
        assert_eq!(concept.scalar("id"), Some("con:demo"));
        assert_eq!(concept.scalar("title"), Some("Demo concept"));
        let related = concept.field("related").unwrap();
        assert_eq!(related.line, 5);
        assert_eq!(
            related.value,
            Value::List(vec![
                Item {
                    text: "con:other".into(),
                    line: 6
                },
                Item {
                    text: "con:third".into(),
                    line: 8
                },
            ])
        );
        assert_eq!(concept.field("empty").unwrap().value, Value::List(vec![]));
        assert_eq!(concept.expected_id(), "con:demo");
    }

    #[test]
    fn rejects_unsupported_yaml_with_line_numbers() {
        let cases = [
            ("id: con:demo\n---\n", 1, "expected YAML front matter"),
            ("---\nid: con:demo\n", 2, "not closed"),
            ("---\nlinks:\n  produced_by: x\n---\n", 3, "nested mappings"),
            ("---\nrelated: [con:a, con:b]\n---\n", 2, "flow syntax"),
            ("---\n  - con:a\n---\n", 2, "without a preceding"),
            ("---\nid: a\nid: b\n---\n", 3, "duplicate key"),
            ("---\nProduced-By:\n---\n", 2, "invalid key"),
            ("---\nnote: |\n---\n", 2, "multi-line scalars"),
            ("---\nrelated:\n  -\n---\n", 3, "empty list item"),
        ];
        for (text, line, message) in cases {
            let err = parse_str(text).unwrap_err();
            assert_eq!(err.line, line, "{text:?}: {err:?}");
            assert!(err.message.contains(message), "{text:?}: {err:?}");
        }
    }
}
