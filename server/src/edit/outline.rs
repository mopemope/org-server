use super::TargetEntry;
use anyhow::{Result, anyhow, bail};
use org_parser::{Org, Section};

/// Section order and boundaries come from the same parse used for ID and path targeting.
/// A line beginning with stars inside a source block is ordinary body text.
pub(super) struct Selection<'a> {
    pub section: &'a Section,
    pub index: usize,
    pub next: usize,
    pub subtree_end: usize,
}

impl TargetEntry {
    pub(super) fn select<'a>(&self, org: &'a Org, line_count: usize) -> Result<Selection<'a>> {
        let mut ordered = Vec::new();
        collect(&org.sections, &mut ordered);
        let section = match self {
            Self::Id { id } => ordered
                .iter()
                .copied()
                .find(|s| s.id == *id)
                .ok_or_else(|| anyhow!("Entry with id {id} not found"))?,
            Self::Path { path } => ordered
                .iter()
                .copied()
                .find_map(|s| match_path(s, path))
                .ok_or_else(|| anyhow!("Entry with path {path:?} not found"))?,
            Self::Line {
                line_number,
                expected_title,
            } => {
                if *line_number == 0 || *line_number > line_count {
                    bail!("Line {line_number} out of bounds");
                }
                let section = ordered
                    .iter()
                    .copied()
                    .find(|s| s.pos.line == *line_number && s.pos.col == 1)
                    .ok_or_else(|| anyhow!("Line {line_number} is not a headline"))?;
                if let Some(expected) = expected_title
                    && expected.trim() != section.title.trim()
                {
                    bail!(
                        "Headline title mismatch. Expected '{}', got '{}'",
                        expected,
                        section.title.trim()
                    );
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
    pub fn resolve(&self, content: &str) -> Result<usize> {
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

fn match_path<'a>(section: &'a Section, path: &[String]) -> Option<&'a Section> {
    let (name, rest) = path.split_first()?;
    if section.title.trim() != name.trim() {
        return None;
    }
    if rest.is_empty() {
        return Some(section);
    }
    section
        .sections
        .iter()
        .find_map(|child| match_path(child, rest))
}
