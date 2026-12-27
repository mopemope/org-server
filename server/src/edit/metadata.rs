use super::{TargetError, outline::Selection};
use org_parser::{has_planning_prefix, planning_fields, valid_edit_timestamp};
use std::ops::Range;

impl Selection<'_> {
    /// Only the leading planning line and the attached property drawer precede the body.
    pub(super) fn body_start(&self, content: &str) -> usize {
        let first = self.index + 1;
        let mut lines = content.lines().take(self.next).skip(first).peekable();
        let mut start = first;
        let drawer = self.section.properties.first().map(|props| props.pos.line);
        // Preserve a drawer already associated with this heading by the tolerant reader.
        if lines.peek().is_some_and(|line| {
            has_planning_prefix(line)
                && (drawer == Some(first + 2) || planning_fields(line).is_some())
        }) {
            lines.next();
            start += 1;
        }
        if drawer == Some(start + 1)
            && let Some(end) =
                lines.position(|line| line.trim_matches([' ', '\t']).eq_ignore_ascii_case(":END:"))
        {
            start += end + 1;
        }
        start
    }

    pub(super) fn planning_edit(
        &self,
        content: &str,
        key: &str,
        timestamp: &str,
    ) -> Result<(Range<usize>, String), TargetError> {
        if !matches!(key, "SCHEDULED" | "DEADLINE") {
            return Err(TargetError::Invalid(
                "scheduling_type must be SCHEDULED or DEADLINE".into(),
            ));
        }
        let field = format!("{key}: {timestamp}");
        if !valid_edit_timestamp(timestamp) {
            return Err(TargetError::Invalid(
                "Expected an active Org timestamp or date range".into(),
            ));
        }
        let first = self.index + 1;
        let Some(line) = content
            .lines()
            .nth(first)
            .filter(|line| has_planning_prefix(line))
        else {
            return Ok((first..first, field));
        };
        let Some(fields) = planning_fields(line) else {
            // A bare keyword in prose is body text. Do not displace a recognized
            // drawer or guess at a broken timestamp.
            if line.contains(['<', '[']) || self.body_start(content) != first {
                return Err(TargetError::Invalid(
                    "Cannot edit malformed planning line".into(),
                ));
            }
            return Ok((first..first, field));
        };
        let mut matches = fields
            .into_iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(key));
        let edited = if let Some((_, span)) = matches.next() {
            if matches.next().is_some() {
                return Err(TargetError::Ambiguous(format!("multiple {key} timestamps")));
            }
            let mut edited = line.to_owned();
            edited.replace_range(span, timestamp);
            edited
        } else {
            format!("{line} {field}")
        };
        Ok((first..first + 1, edited))
    }
}
