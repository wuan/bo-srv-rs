//! Decisions recorded in an OpenSpec change's `design.md`.
//!
//! Three forms are addressable as `dec:<change>/<slug>`:
//!
//! - a paragraph under `## Decisions` that starts with a bold lead
//!   (`**Query type as column 6, not appended at the end.** …`); the slug is
//!   the lead's text;
//! - a `### Heading` under `## Decisions` (`### The platform marker gains I`);
//! - a `Non-Goals` list item that records a decision
//!   (`- A separate interval_count column (decided: …)`); the slug is the
//!   text before `(decided`.
//!
//! Slugs use the same rule as spec IDs ([`spec_model::slugify`]).

use spec_model::slugify;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionForm {
    /// Bold-lead paragraph or `###` heading under `## Decisions`.
    Decision,
    /// `(decided: …)` item under `Non-Goals`.
    NonGoal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub slug: String,
    /// The lead or item text, without Markdown emphasis.
    pub title: String,
    /// 1-based line in `design.md`.
    pub line: usize,
    pub form: DecisionForm,
}

/// Extracts the decisions of one `design.md`.
pub fn parse_design(text: &str) -> Vec<Decision> {
    let mut decisions = Vec::new();
    let mut section = String::new();
    let mut in_non_goals = false;
    let mut in_fence = false;
    let mut paragraph_start = true;

    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("## ") {
            section = heading.trim().to_string();
            in_non_goals = false;
            paragraph_start = true;
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("### ") {
            if section == "Decisions" {
                let title = strip_emphasis(heading.trim());
                decisions.push(Decision {
                    slug: slugify(&title),
                    title,
                    line: index + 1,
                    form: DecisionForm::Decision,
                });
            }
            paragraph_start = true;
            continue;
        }
        if trimmed.starts_with('#') {
            paragraph_start = true;
            continue;
        }
        // `**Goals:**` / `**Non-Goals:**` switch the list being read.
        if trimmed.starts_with("**") && trimmed.ends_with(":**") {
            in_non_goals = trimmed.eq_ignore_ascii_case("**Non-Goals:**");
            paragraph_start = true;
            continue;
        }
        if trimmed.is_empty() {
            paragraph_start = true;
            continue;
        }

        if section == "Decisions" && paragraph_start {
            if let Some(lead) = bold_lead(trimmed) {
                decisions.push(Decision {
                    slug: slugify(&lead),
                    title: lead,
                    line: index + 1,
                    form: DecisionForm::Decision,
                });
            }
        }
        if in_non_goals {
            if let Some(item) = trimmed.strip_prefix("- ") {
                if let Some(at) = item.find("(decided") {
                    let title = strip_emphasis(item[..at].trim());
                    decisions.push(Decision {
                        slug: slugify(&title),
                        title,
                        line: index + 1,
                        form: DecisionForm::NonGoal,
                    });
                }
            }
        }
        paragraph_start = false;
    }
    decisions
}

/// `**Lead text.** rest` -> `Lead text`.
fn bold_lead(line: &str) -> Option<String> {
    let rest = line.strip_prefix("**")?;
    let end = rest.find("**")?;
    let lead = rest[..end].trim().trim_end_matches('.').trim();
    (!lead.is_empty()).then(|| strip_emphasis(lead))
}

fn strip_emphasis(text: &str) -> String {
    text.replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESIGN: &str = "# Design

## Goals / Non-Goals

**Goals:**

- Add a column. (decided: not a decision, wrong list)

**Non-Goals:**

- Backwards compatibility with 14-field rows (decided: clean break, the stats
  tool is updated in the same change).
- A separate `interval_count` column (decided: cluster rows log
  `minute_length = interval_count * 10` instead).
- Changing what blocks a request.

## Decisions

**Query type as column 6, not appended at the end.** Placing it next to the
other request-identity fields keeps the row readable. **Not a lead** mid-paragraph.

**Cluster `minute_length` logged as `interval_count * 10`.** Cluster producers
store clusters in 10-minute intervals.

```text
**Not a decision inside a fence.**
```

## Risks / Trade-offs

**Bold outside the Decisions section.** Ignored.
";

    #[test]
    fn extracts_bold_leads_and_decided_non_goals() {
        let found: Vec<_> = parse_design(DESIGN)
            .into_iter()
            .map(|d| (d.form, d.slug, d.line))
            .collect();
        assert_eq!(
            found,
            vec![
                (
                    DecisionForm::NonGoal,
                    "backwards-compatibility-with-14-field-rows".to_string(),
                    11
                ),
                (
                    DecisionForm::NonGoal,
                    "a-separate-interval-count-column".to_string(),
                    13
                ),
                (
                    DecisionForm::Decision,
                    "query-type-as-column-6-not-appended-at-the-end".to_string(),
                    19
                ),
                (
                    DecisionForm::Decision,
                    "cluster-minute-length-logged-as-interval-count-10".to_string(),
                    22
                ),
            ]
        );
    }

    #[test]
    fn headings_under_decisions_are_decisions() {
        let design = "## Decisions

### Represent a client as a kind plus a version

Text.

### The platform marker gains `I`

## Risks

### Not a decision
";
        let found: Vec<_> = parse_design(design)
            .into_iter()
            .map(|d| (d.slug, d.line))
            .collect();
        assert_eq!(
            found,
            vec![
                ("represent-a-client-as-a-kind-plus-a-version".to_string(), 3),
                ("the-platform-marker-gains-i".to_string(), 7),
            ]
        );
    }

    #[test]
    fn titles_drop_code_spans() {
        let decisions = parse_design(DESIGN);
        assert_eq!(
            decisions[3].title,
            "Cluster minute_length logged as interval_count * 10"
        );
    }
}
