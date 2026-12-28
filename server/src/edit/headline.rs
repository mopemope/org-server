use super::TargetError;

pub(super) fn single_line(value: &str) -> Result<(), TargetError> {
    if value.contains(['\r', '\n']) {
        return Err(TargetError::Invalid(
            "Headline fields must be single-line values".into(),
        ));
    }
    Ok(())
}

// Org keywords, priority cookies and trailing tags can change the meaning of
// adjacent fields. Verify the generated line with the same grammar used on read.
pub(super) fn validate(
    line: &str,
    status: Option<&str>,
    priority: Option<&str>,
    title: &str,
    tags: &[String],
) -> Result<(), TargetError> {
    single_line(line)?;
    let org = org_parser::parse(&mut org_parser::Context::new(), line)
        .map_err(|_| TargetError::Invalid("Invalid Org headline".into()))?;
    let [parsed] = org.sections.as_slice() else {
        return Err(TargetError::Invalid("Expected one Org headline".into()));
    };
    if parsed.todo_status.as_deref() != status.filter(|s| !s.is_empty()) {
        return Err(TargetError::Invalid(
            "Unsupported TODO status or title conflicts with a TODO keyword".into(),
        ));
    }
    if parsed.priority.as_deref() != priority
        || parsed.tags != tags
        || parsed.title.trim() != title.trim()
    {
        return Err(TargetError::Invalid(
            "Title, priority or tags would change when parsed as Org".into(),
        ));
    }
    Ok(())
}
