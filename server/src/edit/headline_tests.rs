use super::*;
use tempfile::tempdir;

fn first() -> TargetEntry {
    TargetEntry::Line {
        line_number: 1,
        expected_title: None,
    }
}

#[tokio::test]
async fn append_cannot_create_extra_entries_or_reinterpret_fields() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("test.org");
    let input = "* Existing\n";
    for (title, status, tag) in [
        ("Task\n* Other", "TODO", "ok"),
        ("Task", "TODO\r* Other", "ok"),
        ("Task", "TODO", "one\n* Other"),
        ("Task", "BLOCKED", "ok"),
        ("Task", "TODO", "one:two"),
        ("Task", "TODO", "two words"),
        ("[#A] Task", "TODO", "ok"),
    ] {
        fs::write(&path, input).await?;
        let err = do_append_task(&path, title, Some(status), Some(&[tag.to_string()]))
            .await
            .unwrap_err();
        assert!(matches!(
            err.downcast_ref::<TargetError>(),
            Some(TargetError::Invalid(_))
        ));
        assert_eq!(fs::read_to_string(&path).await?, input);
    }
    Ok(())
}

#[tokio::test]
async fn status_change_must_not_reinterpret_the_title() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("test.org");
    for (input, status) in [("* TODO Review\n", "BLOCKED"), ("* TODO DONE today\n", "")] {
        fs::write(&path, input).await?;
        assert!(
            do_update_todo_status(&path, &first(), status)
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).await?, input);
    }
    Ok(())
}

#[tokio::test]
async fn a_title_change_cannot_silently_create_status_priority_or_tags() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("test.org");
    let input = "* Initial\nbody\n";
    for title in ["DONE today", "[#A] Title", "New :tag:"] {
        fs::write(&path, input).await?;
        assert!(
            do_update_headline(&path, &first(), title, "changed")
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).await?, input);
    }
    Ok(())
}

#[tokio::test]
async fn supported_fields_survive_append_and_status_update() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("test.org");
    fs::write(&path, "").await?;
    do_append_task(
        &path,
        "DONE today",
        Some("todo"),
        Some(&["重要".into(), "work".into()]),
    )
    .await?;
    do_update_todo_status(&path, &first(), "NEXT").await?;
    assert_eq!(
        fs::read_to_string(&path).await?,
        "* NEXT DONE today :重要:work:\n"
    );
    Ok(())
}
