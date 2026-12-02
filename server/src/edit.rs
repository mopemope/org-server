use anyhow::Result;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
#[cfg(test)]
use tokio::fs;
mod document;
mod outline;
use document::Document;
pub use outline::TargetError;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum TargetEntry {
    Id {
        id: String,
    },
    Path {
        path: Vec<String>,
    },
    Line {
        line_number: usize,
        expected_title: Option<String>,
    },
}

pub async fn do_update_todo_status(
    resolved: &Path,
    target: &TargetEntry,
    new_status: &str,
) -> Result<String> {
    let doc = Document::read(resolved).await?;
    let content = &doc.content;
    let org = org_parser::parse(&mut org_parser::Context::new(), content)?;
    let selected = target.select(&org, content.lines().count())?;
    let section = selected.section;
    let headline_line_number = section.pos.line;
    let target_idx = selected.index;
    let line = content
        .lines()
        .nth(target_idx)
        .expect("selected headline exists")
        .trim_start();
    let mut rest = line[section.headline_symbol.len()..].trim_start();
    let new_status_clean = new_status.trim();
    if let Some(status) = &section.todo_status {
        rest = rest.strip_prefix(status).unwrap_or(rest).trim_start();
    }
    let fields = [new_status_clean, rest];
    let headline = fields
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let new_line = format!("{} {headline}", section.headline_symbol);

    doc.replace_lines(target_idx..target_idx + 1, Some(&new_line))
        .await?;

    Ok(format!(
        "Successfully updated line {} to status '{}'",
        headline_line_number, new_status_clean
    ))
}

pub async fn do_append_task(
    resolved: &Path,
    title: &str,
    status: Option<&str>,
    tags: Option<&[String]>,
) -> Result<String> {
    let mut new_line = "* ".to_string();
    if let Some(st) = status
        && !st.trim().is_empty()
    {
        new_line.push_str(&format!("{} ", st.trim()));
    }
    new_line.push_str(title.trim());

    if let Some(tgs) = tags
        && !tgs.is_empty()
    {
        new_line.push_str(&format!(" :{}:", tgs.join(":")));
    }

    Document::read(resolved)
        .await?
        .append_line(&new_line)
        .await?;

    Ok(format!("Successfully appended task '{}'", title))
}

pub async fn do_update_scheduling(
    resolved: &Path,
    target: &TargetEntry,
    scheduling_type: &str,
    timestamp: &str,
) -> Result<String> {
    let doc = Document::read(resolved).await?;
    let content = &doc.content;
    let org = org_parser::parse(&mut org_parser::Context::new(), content)?;
    let selected = target.select(&org, content.lines().count())?;
    let s_type = scheduling_type.trim().to_uppercase();

    if s_type != "SCHEDULED" && s_type != "DEADLINE" {
        return Err(anyhow::anyhow!(
            "scheduling_type must be SCHEDULED or DEADLINE"
        ));
    }

    let existing = selected
        .section
        .scheduling
        .iter()
        .find_map(|entry| match entry {
            org_parser::Scheduling::Scheduled(pos, _, value) if s_type == "SCHEDULED" => {
                Some((pos, value))
            }
            org_parser::Scheduling::Deadline(pos, _, value) if s_type == "DEADLINE" => {
                Some((pos, value))
            }
            _ => None,
        });
    let (range, replacement) = if let Some((pos, old)) = existing {
        let line = content
            .lines()
            .nth(pos.line - 1)
            .ok_or_else(|| anyhow::anyhow!("Invalid timestamp line"))?;
        // Pest columns count Unicode characters; string replacement uses byte offsets.
        let (start, _) = line
            .char_indices()
            .nth(pos.col - 2)
            .ok_or_else(|| anyhow::anyhow!("Invalid timestamp position"))?;
        let mut changed = line.to_owned();
        changed.replace_range(start..start + old.len() + 2, timestamp);
        (pos.line - 1..pos.line, changed)
    } else {
        let next = selected.index + 1;
        (next..next, format!("{s_type}: {timestamp}"))
    };
    doc.replace_lines(range, Some(&replacement)).await?;

    Ok(format!("Successfully updated {}", s_type))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    async fn run_update_todo_test(content: &str, line_num: usize, new_status: &str) -> String {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "{}", content).unwrap();

        do_update_todo_status(
            file.path(),
            &TargetEntry::Line {
                line_number: line_num,
                expected_title: None,
            },
            new_status,
        )
        .await
        .unwrap();

        fs::read_to_string(file.path()).await.unwrap()
    }

    #[tokio::test]
    async fn test_update_todo_status_priority() {
        let content = "* TODO [#A] Fix this bug\n";
        let out = run_update_todo_test(content, 1, "DONE").await;
        // The expected result should be replacing TODO with DONE
        // even though there is a priority tag.
        assert_eq!(out, "* DONE [#A] Fix this bug\n");
    }

    #[tokio::test]
    async fn test_update_todo_status_simple() {
        let content = "* TODO Fix this bug\n";
        let out = run_update_todo_test(content, 1, "DONE").await;
        assert_eq!(out, "* DONE Fix this bug\n");
    }
}

pub async fn do_insert_content(
    resolved: &Path,
    target: &TargetEntry,
    content_to_insert: &str,
) -> Result<String> {
    let doc = Document::read(resolved).await?;
    let content = &doc.content;
    let org = org_parser::parse(&mut org_parser::Context::new(), content)?;
    let selected = target.select(&org, content.lines().count())?;
    let target_line_number = selected.section.pos.line;
    doc.replace_lines(
        target_line_number..target_line_number,
        Some(content_to_insert),
    )
    .await?;
    Ok(format!(
        "Successfully inserted content after line {}",
        target_line_number
    ))
}

pub async fn do_update_headline(
    resolved: &Path,
    target: &TargetEntry,
    new_title: &str,
    new_body: &str,
) -> Result<String> {
    let doc = Document::read(resolved).await?;
    let content = &doc.content;
    let org = org_parser::parse(&mut org_parser::Context::new(), content)?;
    let selected = target.select(&org, content.lines().count())?;
    let section = selected.section;
    let headline_line_number = section.pos.line;
    let mut headline = section.headline_symbol.clone();
    if let Some(todo) = &section.todo_status {
        headline.push_str(&format!(" {todo}"));
    }
    if let Some(priority) = &section.priority {
        headline.push_str(&format!(" [#{priority}]"));
    }
    headline.push_str(&format!(" {}", new_title.trim()));
    if !section.tags.is_empty() {
        headline.push_str(&format!(" :{}:", section.tags.join(":")));
    }

    if !new_body.is_empty() {
        headline.push('\n');
        headline.push_str(new_body);
    }
    doc.replace_lines(selected.index..selected.next, Some(&headline))
        .await?;

    Ok(format!(
        "Successfully updated headline at line {}",
        headline_line_number
    ))
}

pub async fn do_delete_headline(resolved: &Path, target: &TargetEntry) -> Result<String> {
    let doc = Document::read(resolved).await?;
    let content = &doc.content;
    let org = org_parser::parse(&mut org_parser::Context::new(), content)?;
    let selected = target.select(&org, content.lines().count())?;
    let headline_line_number = selected.section.pos.line;
    doc.replace_lines(selected.index..selected.subtree_end, None)
        .await?;

    Ok(format!(
        "Successfully deleted headline and its subtree at line {}",
        headline_line_number
    ))
}

#[cfg(test)]
mod additional_tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[tokio::test]
    async fn test_do_insert_content() {
        let content = "* Headline 1\n* Headline 2\n";
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "{}", content).unwrap();

        do_insert_content(
            file.path(),
            &TargetEntry::Line {
                line_number: 1,
                expected_title: None,
            },
            "body text",
        )
        .await
        .unwrap();

        let out = fs::read_to_string(file.path()).await.unwrap();
        assert_eq!(out, "* Headline 1\nbody text\n* Headline 2\n");
    }

    #[tokio::test]
    async fn test_do_update_headline() {
        let content = "* TODO [#A] Old Title :tag:\nold body\n** Subhead\n";
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "{}", content).unwrap();

        do_update_headline(
            file.path(),
            &TargetEntry::Line {
                line_number: 1,
                expected_title: None,
            },
            "New Title",
            "new body text",
        )
        .await
        .unwrap();

        let out = fs::read_to_string(file.path()).await.unwrap();
        assert_eq!(
            out,
            "* TODO [#A] New Title :tag:\nnew body text\n** Subhead\n"
        );
    }

    #[tokio::test]
    async fn test_do_delete_headline() {
        let content = "* Head 1\n** Sub 1\n*** SubSub 1\n* Head 2\n";
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "{}", content).unwrap();

        do_delete_headline(
            file.path(),
            &TargetEntry::Line {
                line_number: 1,
                expected_title: None,
            },
        )
        .await
        .unwrap();

        let out = fs::read_to_string(file.path()).await.unwrap();
        assert_eq!(out, "* Head 2\n");
    }

    #[test]
    fn test_target_entry_resolution() {
        let content = "
* Project Alpha
:PROPERTIES:
:ID:       12345
:END:
** Task 1
body
* Project Beta
** Task 1
";
        let mut org_ctx = org_parser::Context::new();
        let _org = org_parser::parse(&mut org_ctx, content).unwrap();

        let target_id = TargetEntry::Id {
            id: "12345".to_string(),
        };
        assert_eq!(target_id.resolve(content).unwrap(), 2);

        let target_path = TargetEntry::Path {
            path: vec!["Project Beta".to_string(), "Task 1".to_string()],
        };
        assert_eq!(target_path.resolve(content).unwrap(), 9);

        let target_line_ok = TargetEntry::Line {
            line_number: 8,
            expected_title: Some("Project Beta".to_string()),
        };
        assert_eq!(target_line_ok.resolve(content).unwrap(), 8);

        let target_line_err = TargetEntry::Line {
            line_number: 8,
            expected_title: Some("Wrong Title".to_string()),
        };
        assert!(target_line_err.resolve(content).is_err());
    }

    #[test]
    fn test_target_entry_edge_cases() {
        let content = "* Root\n** Child 1\n*** Grandchild\n** Child 2\n* Root 2\n";

        // Path resolution for deep nesting where sections are siblings under Root
        let target_deep_path = TargetEntry::Path {
            path: vec![
                "Root".to_string(),
                "Child 1".to_string(),
                "Grandchild".to_string(),
            ],
        };
        assert_eq!(target_deep_path.resolve(content).unwrap(), 3);

        let target_missing_path = TargetEntry::Path {
            path: vec![
                "Root".to_string(),
                "Child 2".to_string(),
                "Grandchild".to_string(),
            ],
        };
        assert!(target_missing_path.resolve(content).is_err());

        // Out of bounds checking
        let target_oob_line = TargetEntry::Line {
            line_number: 100,
            expected_title: Some("Non-existent".to_string()),
        };
        let err = target_oob_line.resolve(content).unwrap_err();
        assert_eq!(err.to_string(), "Line 100 out of bounds");

        // Not a headline checking
        let not_headline_line = TargetEntry::Line {
            line_number: 1,
            expected_title: Some("Not a headline, this is text".to_string()),
        };
        // At line 1 it is "* Root", which doesn't match the title
        let err2 = not_headline_line.resolve(content).unwrap_err();
        assert!(err2.to_string().contains("Headline title mismatch"));
    }

    #[test]
    fn test_helpers() {
        let text = "* H1\nbody\n** H2\n*** H3\n* H4";
        let org = org_parser::parse(&mut org_parser::Context::new(), text).unwrap();
        let select = |line_number| {
            TargetEntry::Line {
                line_number,
                expected_title: None,
            }
            .select(&org, 5)
        };
        assert!(select(2).is_err());
        assert_eq!(select(1).unwrap().subtree_end, 4);
        assert_eq!(select(3).unwrap().subtree_end, 4);
        assert_eq!(select(1).unwrap().next, 2);
    }
}

#[cfg(test)]
mod regressions {
    use super::*;
    use tempfile::tempdir;

    fn line(line_number: usize) -> TargetEntry {
        TargetEntry::Line {
            line_number,
            expected_title: None,
        }
    }

    #[tokio::test]
    async fn concurrent_appends_preserve_both_updates_and_crlf() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("notes.org");
        fs::write(&path, "* original\r\n").await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).await?;
        }
        let (a, b) = tokio::join!(
            do_append_task(&path, "one", None, None),
            do_append_task(&path, "two", None, None)
        );
        a?;
        b?;
        let contents = fs::read_to_string(&path).await?;
        for title in ["original", "one", "two"] {
            assert!(contents.contains(&format!("* {title}\r\n")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata()?.permissions().mode() & 0o777, 0o600);
        }
        Ok(())
    }

    #[tokio::test]
    async fn append_leaves_unreadable_text_intact() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("notes.org");
        fs::write(&path, b"bad: \xff").await?;
        assert!(do_append_task(&path, "new", None, None).await.is_err());
        assert_eq!(fs::read(path).await?, b"bad: \xff");
        Ok(())
    }

    #[tokio::test]
    async fn editing_uses_real_headlines_and_preserves_adjacent_planning() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("notes.org");
        let original = "* 見出し\n  SCHEDULED: <2030-01-01 火> DEADLINE: <2030-02-01>\n#+BEGIN_SRC text\n* example\n#+END_SRC\n* Last\n";
        fs::write(&path, original).await?;
        for n in [0, 2, 4] {
            assert!(do_delete_headline(&path, &line(n)).await.is_err());
        }
        assert_eq!(fs::read_to_string(&path).await?, original);
        do_update_scheduling(&path, &line(1), "deadline", "<2030-02-02>").await?;
        assert_eq!(
            fs::read_to_string(&path).await?,
            original.replace("02-01", "02-02")
        );
        do_delete_headline(&path, &line(6)).await?;
        assert!(fs::read_to_string(&path).await?.ends_with("#+END_SRC\n"));
        Ok(())
    }
}

#[cfg(test)]
mod reviewed_edits {
    use super::*;

    #[tokio::test]
    async fn ambiguous_ids_and_heading_paths_leave_the_file_untouched() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("duplicate.org");
        let input = "* Project\n** Task\nCLOSED: [2026-12-01 Tue] SCHEDULED: <2026-12-02 Wed>\n  :PROPERTIES:\n  :EMPTY:\n  :ID: duplicate  \n  :END:\nbody\n  :PROPERTIES:\n  :ID: example\n  :END:\n** Task\n:PROPERTIES:\n:ID: duplicate\n:END:\n";
        fs::write(&file, input).await?;
        for target in [
            TargetEntry::Id {
                id: "duplicate".into(),
            },
            TargetEntry::Path {
                path: vec!["Project".into(), "Task".into()],
            },
        ] {
            let err = do_delete_headline(&file, &target).await.unwrap_err();
            assert!(err.to_string().contains("ambiguous"), "{err}");
            assert_eq!(fs::read_to_string(&file).await?, input);
        }
        Ok(())
    }

    #[tokio::test]
    async fn inserting_after_a_bare_cr_preserves_leading_blank_lines() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("mixed.org");
        fs::write(&file, "* First\r* Second\n").await?;
        let first = TargetEntry::Line {
            line_number: 1,
            expected_title: None,
        };
        do_insert_content(&file, &first, "\n本文").await?;
        assert_eq!(
            fs::read_to_string(file).await?,
            "* First\r\r本文\r* Second\n"
        );
        Ok(())
    }

    #[tokio::test]
    async fn editing_preserves_mixed_line_endings_outside_the_edit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("mixed.org");
        fs::write(&file, "* First\r\n* Second\n* Third\r").await?;
        let target = TargetEntry::Line {
            line_number: 2,
            expected_title: None,
        };
        do_update_todo_status(&file, &target, "DONE").await?;
        assert_eq!(
            fs::read_to_string(file).await?,
            "* First\r\n* DONE Second\n* Third\r"
        );
        Ok(())
    }

    #[tokio::test]
    async fn cr_only_file_targets_the_correct_physical_line() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("old.org");
        fs::write(&file, "* First\r* Second\r").await?;
        let target = TargetEntry::Path {
            path: vec!["Second".into()],
        };
        do_update_todo_status(&file, &target, "DONE").await?;
        assert_eq!(fs::read_to_string(file).await?, "* First\r* DONE Second\r");
        Ok(())
    }

    #[tokio::test]
    async fn clearing_status_keeps_empty_heading_and_deletion_stops_after_empty_block() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("test.org");
        let target = TargetEntry::Line {
            line_number: 2,
            expected_title: None,
        };
        fs::write(&file, "# preamble\n* TODO\n#+BEGIN_SRC text\n#+END_SRC\n* Other\n#+BEGIN_SRC\nbody\n#+END_SRC\n").await?;
        do_update_todo_status(&file, &target, "").await?;
        assert!(
            fs::read_to_string(&file)
                .await?
                .starts_with("# preamble\n* \n")
        );
        do_delete_headline(&file, &target).await?;
        assert_eq!(
            fs::read_to_string(file).await?,
            "# preamble\n* Other\n#+BEGIN_SRC\nbody\n#+END_SRC\n"
        );
        Ok(())
    }
}
