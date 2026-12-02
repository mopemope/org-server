use super::TargetEntry;
use org_parser::{Org, Section};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TargetError {
    #[error("Edit target is ambiguous: {0}")]
    Ambiguous(String),
    #[error("{0}")]
    Invalid(String),
}

fn unique<'a>(
    mut candidates: impl Iterator<Item = &'a Section>,
    description: impl Fn() -> String,
) -> Result<&'a Section, TargetError> {
    let section = candidates
        .next()
        .ok_or_else(|| TargetError::Invalid(format!("Entry with {} not found", description())))?;
    if candidates.next().is_some() {
        return Err(TargetError::Ambiguous(description()));
    }
    Ok(section)
}

/// Section order and boundaries come from the same parse used for ID and path targeting.
/// A line beginning with stars inside a source block is ordinary body text.
pub(super) struct Selection<'a> {
    pub section: &'a Section,
    pub index: usize,
    pub next: usize,
    pub subtree_end: usize,
}

impl TargetEntry {
    pub(super) fn select<'a>(
        &self,
        org: &'a Org,
        line_count: usize,
    ) -> Result<Selection<'a>, TargetError> {
        let mut ordered = Vec::new();
        collect(&org.sections, &mut ordered);
        let section = match self {
            Self::Id { id } => {
                let id = id.trim_matches([' ', '\t']);
                if id.is_empty() {
                    return Err(TargetError::Invalid("Entry ID is empty".into()));
                }
                unique(ordered.iter().copied().filter(|s| s.id == id), || {
                    format!("id {id}")
                })?
            }
            Self::Path { path } => {
                let mut ancestors: Vec<&Section> = Vec::new();
                let candidates = ordered.iter().copied().filter(|section| {
                    while ancestors
                        .last()
                        .is_some_and(|s| s.headline_symbol.len() >= section.headline_symbol.len())
                    {
                        ancestors.pop();
                    }
                    ancestors.push(section);
                    !path.is_empty()
                        && ancestors.len() >= path.len()
                        && ancestors
                            .iter()
                            .rev()
                            .zip(path.iter().rev())
                            .all(|(s, name)| s.title.trim() == name.trim())
                });
                unique(candidates, || format!("path {path:?}"))?
            }
            Self::Line {
                line_number,
                expected_title,
            } => {
                if *line_number == 0 || *line_number > line_count {
                    return Err(TargetError::Invalid(format!(
                        "Line {line_number} out of bounds"
                    )));
                }
                let section = ordered
                    .iter()
                    .copied()
                    .find(|s| s.pos.line == *line_number && s.pos.col == 1)
                    .ok_or_else(|| {
                        TargetError::Invalid(format!("Line {line_number} is not a headline"))
                    })?;
                if let Some(expected) = expected_title
                    && expected.trim() != section.title.trim()
                {
                    return Err(TargetError::Invalid(format!(
                        "Headline title mismatch. Expected '{}', got '{}'",
                        expected,
                        section.title.trim()
                    )));
                }
                section
            }
        };
        let after = ordered.partition_point(|s| s.pos.line <= section.pos.line);
        let following = &ordered[after..];
        Ok(Selection {
            section,
            index: section.pos.line - 1,
            next: following.first().map_or(line_count, |s| s.pos.line - 1),
            subtree_end: following
                .iter()
                .find(|s| s.headline_symbol.len() <= section.headline_symbol.len())
                .map_or(line_count, |s| s.pos.line - 1),
        })
    }

    #[cfg(test)]
    pub fn resolve(&self, content: &str) -> anyhow::Result<usize> {
        let org = org_parser::parse(&mut org_parser::Context::new(), content)?;
        Ok(self.select(&org, content.lines().count())?.section.pos.line)
    }
}

fn collect<'a>(sections: &'a [Section], out: &mut Vec<&'a Section>) {
    for section in sections {
        out.push(section);
        collect(&section.sections, out);
    }
}
