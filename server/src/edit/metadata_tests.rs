use super::*;
use tempfile::tempdir;

fn task() -> TargetEntry {
    TargetEntry::Id { id: "task".into() }
}

#[tokio::test]
async fn insert_keeps_id_and_planning_attached() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let header =
        "* Task\r\n  CLOSED: [2026-01-02 Fri]\r\n  :properties:\r\n  :ID: task\r\n  :end:\r\n";
    fs::write(&file, format!("{header}old")).await?;
    do_insert_content(&file, &task(), "new").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        format!("{header}new\r\nold")
    );
    do_update_todo_status(&file, &task(), "TODO").await?;
    Ok(())
}

#[tokio::test]
async fn replace_body_keeps_metadata_verbatim_and_preserves_children() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let meta = "  DEADLINE: <2030-01-01>--<2030-01-02>\n:PROPERTIES:\r\n:ID: task\n:OWNER: 太郎\r\n:END:\r\n";
    fs::write(
        &file,
        format!("* Task\r\n{meta}old\n:PROPERTIES:\n:ID: example\n:END:\n** Child"),
    )
    .await?;
    do_update_headline(&file, &task(), "New", "text").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        format!("* New\r\n{meta}text\n** Child")
    );
    do_update_headline(&file, &task(), "New", "").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        format!("* New\r\n{meta}** Child")
    );
    Ok(())
}

#[tokio::test]
async fn add_planning_keyword_keeps_one_line_and_reusable_id() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let drawer = ":PROPERTIES:\n:ID: task\n:END:";
    fs::write(
        &file,
        format!("* Task\n  scheduled: <2030-01-01 火>\n{drawer}"),
    )
    .await?;
    do_update_scheduling(&file, &task(), "deadline", "<2030-01-02>").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        format!("* Task\n  scheduled: <2030-01-01 火> DEADLINE: <2030-01-02>\n{drawer}")
    );
    do_update_scheduling(&file, &task(), "scheduled", "<2030-01-03>").await?;
    Ok(())
}

#[tokio::test]
async fn replace_full_range_and_leave_body_examples_alone() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let input = "* Task\nCLOSED: [2025-01-01] DEADLINE: <2030-01-01>--<2030-01-02>\n:PROPERTIES:\n:ID: task\n:END:\nExample:\nSCHEDULED: <2020-01-02>\n";
    fs::write(&file, input).await?;
    do_update_scheduling(&file, &task(), "deadline", "<2030-02-01>").await?;
    do_update_scheduling(&file, &task(), "scheduled", "<2030-01-15>").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        input.replace(
            "<2030-01-01>--<2030-01-02>",
            "<2030-02-01> SCHEDULED: <2030-01-15>"
        )
    );
    Ok(())
}

#[tokio::test]
async fn invalid_and_ambiguous_updates_do_not_write() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let input = "* Task\n:PROPERTIES:\n:ID: task\n:END:";
    fs::write(&file, input).await?;
    for stamp in [
        "2030-01-01",
        "<2030-02-30>",
        "<2030-01-01>\n* Other",
        "<2030-01-01> DEADLINE: <2030-01-01>",
    ] {
        assert!(
            do_update_scheduling(&file, &task(), "scheduled", stamp)
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(&file).await?, input);
    }
    let duplicate = input.replace(
        "* Task",
        "* Task\nDEADLINE: <2030-01-01> deadline: <2030-01-02>",
    );
    fs::write(&file, &duplicate).await?;
    let err = do_update_scheduling(&file, &task(), "deadline", "<2030-03-01>")
        .await
        .unwrap_err();
    assert!(matches!(
        err.downcast_ref::<TargetError>(),
        Some(TargetError::Ambiguous(_))
    ));
    assert_eq!(fs::read_to_string(&file).await?, duplicate);
    Ok(())
}

#[tokio::test]
async fn only_first_planning_line_is_heading_metadata() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let target = TargetEntry::Line {
        line_number: 1,
        expected_title: None,
    };
    fs::write(
        &file,
        "* Task\nSCHEDULED: <2030-01-01>\nDEADLINE: <2020-01-01>\n",
    )
    .await?;
    do_update_scheduling(&file, &target, "deadline", "<2030-02-02>").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        "* Task\nSCHEDULED: <2030-01-01> DEADLINE: <2030-02-02>\nDEADLINE: <2020-01-01>\n"
    );
    do_update_headline(&file, &target, "New", "body").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        "* New\nSCHEDULED: <2030-01-01> DEADLINE: <2030-02-02>\nbody\n"
    );
    Ok(())
}

#[tokio::test]
async fn invalid_input_cannot_move_id_or_overwrite_schedule() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let input = "* Task\nDEADLINE: <2030-01-01>\n:PROPERTIES:\n:ID: task\n:END:";
    fs::write(&file, input).await?;
    assert!(
        do_update_headline(&file, &task(), "New\n* Other", "")
            .await
            .is_err()
    );
    assert!(
        do_update_todo_status(&file, &task(), "TODO\r* Other")
            .await
            .is_err()
    );
    assert!(
        do_update_scheduling(&file, &task(), "deadline", "<2030-01-01 10:00-99:99>")
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&file).await?, input);
    Ok(())
}

#[tokio::test]
async fn planning_word_in_prose_is_body_text() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let target = TargetEntry::Line {
        line_number: 1,
        expected_title: None,
    };
    fs::write(&file, "* Task\nCLOSED: 店休日\n").await?;
    do_update_scheduling(&file, &target, "scheduled", "<2030-01-01>").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        "* Task\nSCHEDULED: <2030-01-01>\nCLOSED: 店休日\n"
    );
    fs::write(&file, "* Task\nCLOSED: 店休日\n").await?;
    do_insert_content(&file, &target, "new").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        "* Task\nnew\nCLOSED: 店休日\n"
    );
    do_update_headline(&file, &target, "New", "body").await?;
    assert_eq!(fs::read_to_string(&file).await?, "* New\nbody\n");
    Ok(())
}

#[tokio::test]
async fn unclosed_drawer_does_not_expand_edit_into_next_heading() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let second = "* Second\r\n:PROPERTIES:\r\n:ID: task\r\n:END:\r\n本文";
    let first = TargetEntry::Line {
        line_number: 1,
        expected_title: Some("First".into()),
    };
    let original = format!("* First\r\n:LOGBOOK:\r\n{second}");
    fs::write(&file, &original).await?;
    do_delete_headline(&file, &first).await?;
    assert_eq!(fs::read_to_string(&file).await?, second);
    fs::write(&file, &original).await?;
    do_update_headline(&file, &first, "New", "body").await?;
    assert_eq!(
        fs::read_to_string(&file).await?,
        format!("* New\r\nbody\r\n{second}")
    );
    do_update_todo_status(&file, &task(), "DONE").await?;
    Ok(())
}

#[tokio::test]
async fn incomplete_source_cannot_borrow_the_next_tasks_end_marker() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("notes.org");
    let second = "* Second\n#+BEGIN_SRC sh\necho ok\n#+END_SRC\n";
    let first = TargetEntry::Line {
        line_number: 1,
        expected_title: Some("First".into()),
    };
    for prefix in [":LOGBOOK:\n#+BEGIN_SRC text\n:END:\n", "#+BEGIN_SRC text\n"] {
        fs::write(&file, format!("* First\n{prefix}{second}")).await?;
        do_delete_headline(&file, &first).await?;
        assert_eq!(fs::read_to_string(&file).await?, second);
    }
    Ok(())
}
