use org_parser::{Context, JsonConversionConfig, parse, reminder::parse_scheduling_datetime};

#[test]
fn skipped_outline_levels_and_colons_preserve_siblings() {
    let org = parse(
        &mut Context::new(),
        "*** TODAY: notes\n**** Child :work:\n*** TODOist\n*** TODO Last\n",
    )
    .unwrap();
    assert_eq!(org.sections.len(), 3);
    assert_eq!(org.sections[0].title.trim(), "TODAY: notes");
    assert_eq!(org.sections[0].sections[0].tags, ["work"]);
    assert_eq!(org.sections[1].title, "TODOist");
    assert!(org.sections[1].todo_status.is_none());
    assert_eq!(org.sections[2].todo_status.as_deref(), Some("TODO"));
}

#[test]
fn compact_json_keeps_structured_body_and_accepts_exact_depth() {
    let org = parse(
        &mut Context::new(),
        "* 空\n* 予定\nSCHEDULED: <2030-10-01> DEADLINE: <2030-10-02>\n* 買い物\n- パン\n",
    )
    .unwrap();
    let json = org
        .to_json_with_config(&JsonConversionConfig {
            include_empty_sections: false,
            max_depth: 1,
            ..Default::default()
        })
        .unwrap();
    let data: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(data["sections"].as_array().unwrap().len(), 2);
    assert_eq!(
        data["sections"][0]["scheduling"].as_array().unwrap().len(),
        2
    );
    assert_eq!(data["sections"][1]["lists"].as_array().unwrap().len(), 1);
}

#[test]
fn malformed_unicode_time_is_rejected_and_date_only_uses_nine_am() {
    assert!(parse_scheduling_datetime("2035-01-01 12:午前").is_none());
    assert_eq!(
        parse_scheduling_datetime("<2035-01-01 Mon>")
            .unwrap()
            .hour(),
        9
    );
    assert!(parse_scheduling_datetime("2035-02-30").is_none());
}

#[test]
fn preamble_and_empty_blocks_preserve_outline_and_display_order() {
    use org_parser::Org;
    let text = "# note\nIntro\n  * list item\n* Parent :tag:  \n  #+BEGIN_SRC text\n  #+END_SRC\n* Other\n#+BEGIN_SRC text\nexample\n#+END_SRC\n* Last\n";
    let org = parse(&mut Context::new(), text).unwrap();
    assert_eq!(org.sections.len(), 3);
    assert_eq!(org.sections[0].tags, ["tag"]);
    assert_eq!(org.sections[0].code_blocks[0].body, "");
    assert_eq!(org.contents.len(), 3);
    let restored = Org::from_json(&org.to_json_with_config(&Default::default()).unwrap()).unwrap();
    let rendered = restored.display().to_string();
    assert!(rendered.contains("Intro\n  * list item"));
    assert!(rendered.contains("#+END_SRC\n* Other"));
    let malformed = parse(
        &mut Context::new(),
        "* Root\nSCHEDULED: <2030-01-01>* Fake\n* Other\n",
    )
    .unwrap();
    assert_eq!(malformed.sections.len(), 2);
    assert!(malformed.sections[0].sections.is_empty());
}

#[test]
fn positionless_json_preserves_preamble_and_code_ownership() {
    let text = "#+BEGIN_SRC sh :results output\n* Literal\n#+END_SRC\n* Parent\n#+BEGIN_SRC text\nbody\n#+END_SRC\n** Child\n";
    let org = parse(&mut Context::new(), text).unwrap();
    assert_eq!(org.sections.len(), 1);
    assert_eq!(org.contents.len(), 1);
    let config = JsonConversionConfig {
        include_position: false,
        ..Default::default()
    };
    let restored = org_parser::Org::from_json(&org.to_json_with_config(&config).unwrap()).unwrap();
    assert_eq!(restored.display().to_string(), text);
    let limit = JsonConversionConfig {
        max_depth: 1,
        ..config
    };
    assert!(org.to_json_with_config(&limit).is_err());
    assert!(org.section_to_json(&org.sections[0].id, &limit).is_err());
}

#[test]
fn mixed_planning_round_trips_on_one_line_with_the_drawer_attached() {
    let input = "* Task\nCLOSED: [2025-01-01] SCHEDULED: <2099-01-01>--<2099-01-02> DEADLINE: <2099-01-03>\n:PROPERTIES:\n:ID: task\n:END:\n";
    let org = parse(&mut Context::new(), input).unwrap();
    assert_eq!(org.sections[0].scheduling.len(), 2);
    assert_eq!(org.get_reminders().len(), 6);
    let rendered = org.display().to_string();
    assert_eq!(rendered, input);
    assert_eq!(
        parse(&mut Context::new(), &rendered).unwrap().sections[0].id,
        "task"
    );
}

#[test]
fn body_range_examples_are_not_reminders() {
    let input = "* Task\nExample:\nDEADLINE: <2099-01-01>--<2099-01-02>\n";
    let org = parse(&mut Context::new(), input).unwrap();
    assert!(org.sections[0].scheduling.is_empty());
    assert!(org.get_reminders().is_empty());
    assert_eq!(org.display().to_string(), input);
}

#[test]
fn written_timestamps_validate_both_endpoints_and_modifiers() {
    use org_parser::valid_edit_timestamp;
    for value in [
        "<2030-01-01 火 9:00-10:00 ++1w -2d>",
        "<2030-01-01 .+1m/2m>--<2030-01-03>",
    ] {
        assert!(valid_edit_timestamp(value), "{value}");
    }
    for value in [
        "<2030-01-01 25時 99分>",
        "<2030-01-01 <火>",
        "<2030-01-01>--<2030-02-30>",
        "<2030-01-01 09:99>",
        "<2030-01-01 +1w +2w>",
    ] {
        assert!(!valid_edit_timestamp(value), "{value}");
    }
}
