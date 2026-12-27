use super::*;
use crate::edit::TargetEntry;

#[tokio::test]
async fn search_line_targets_the_matching_heading_across_mixed_endings() -> AnyResult<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("notes.org");
    let input = "* TODO First\r* TODO 日本語\r\n\r* TODO Last\n* TODO End";
    fs::write(&file, input).await?;
    let config = build_test_config(dir.path());
    let server = OrgMcpServer::new(
        Arc::new(FileResolver::new(&config)),
        &config,
        OrgCache::default(),
    );
    let hits = server.collect_search_matches("todo", false, 10).await?;
    assert_eq!(
        hits.iter().map(|hit| hit.line).collect::<Vec<_>>(),
        [1, 2, 4, 5]
    );
    assert_eq!(hits[1].snippet, "* TODO 日本語");
    server
        .update_todo_status(Parameters(UpdateTodoStatusParams {
            filepath: hits[1].file.clone(),
            target: TargetEntry::Line {
                line_number: hits[1].line,
                expected_title: Some("日本語".into()),
            },
            new_status: "DONE".into(),
        }))
        .await?;
    assert_eq!(
        fs::read_to_string(file).await?,
        input.replace("TODO 日本語", "DONE 日本語")
    );
    Ok(())
}

#[tokio::test]
async fn overlapping_roots_do_not_consume_the_search_limit_twice() -> AnyResult<()> {
    let dir = tempfile::tempdir()?;
    let nested = dir.path().join("project");
    fs::create_dir(&nested).await?;
    fs::write(nested.join("notes.org"), "* TODO first\n").await?;
    let mut config = build_test_config(dir.path());
    config.org_path.push(nested.display().to_string());
    let server = OrgMcpServer::new(
        Arc::new(FileResolver::new(&config)),
        &config,
        OrgCache::default(),
    );
    let hits = server.collect_search_matches("TODO", true, 2).await?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].file, "project/notes.org");
    Ok(())
}

#[tokio::test]
async fn incomplete_search_results_are_discarded_even_at_the_limit() -> AnyResult<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("invalid.org"), b"* TODO earlier\n\xff").await?;
    let config = build_test_config(dir.path());
    let server = OrgMcpServer::new(
        Arc::new(FileResolver::new(&config)),
        &config,
        OrgCache::default(),
    );
    for limit in [1, 10] {
        assert!(
            server
                .collect_search_matches("TODO", true, limit)
                .await?
                .is_empty()
        );
    }
    Ok(())
}
