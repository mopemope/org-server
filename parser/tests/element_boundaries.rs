use org_parser::{Context, Org, TableRow, parse};

fn read(text: &str) -> Org {
    parse(&mut Context::new(), text).unwrap()
}

#[test]
fn incomplete_drawers_cannot_hide_headings_and_ids() {
    for prefix in [
        ":LOGBOOK:",
        "* First\n:LOGBOOK:",
        "* First\n:END:",
        "* First\n:PROPERTIES:",
    ] {
        let input = format!("{prefix}\n* Second\n:PROPERTIES:\n:ID: second\n:END:\ntext");
        let org = read(&input);
        let last = org.sections.last().unwrap();
        assert_eq!(last.title, "Second", "{prefix}");
        assert_eq!(last.id, "second");
    }
}

#[test]
fn drawer_rows_preserve_timestamps_blank_lines_and_literal_end_text() {
    let input =
        "* Task\n:LOGBOOK:\n[2030-01-01 Tue]\n\n  <2030-02-02 Sat> 本文\ntext :END: here\n:END:\n";
    let org = read(input);
    let drawer = &org.sections[0].drawers[0];
    assert_eq!(drawer.children.len(), 4);
    assert_eq!(drawer.children[2].pos.line, 5);
    let restored = Org::from_json(&org.to_json_with_config(&Default::default()).unwrap()).unwrap();
    assert_eq!(restored.display().to_string(), input);
}

#[test]
fn indented_custom_drawers_do_not_promote_example_dates_to_reminders() {
    let org = read("* Task\n  :MY_LOG-1:\n  SCHEDULED: <2099-01-01>\n  :end:\n");
    assert!(org.get_reminders().is_empty());
    assert_eq!(org.sections[0].drawers[0].name, "MY_LOG-1");
}

#[test]
fn drawer_with_source_block_keeps_literal_markers_and_stars() {
    let input =
        "* First\n:NOTES:\n#+BEGIN_SRC text\n:END:\n* Example\n#+END_SRC\n:END:\n* Second\n";
    let org = read(input);
    assert_eq!(org.sections.len(), 2);
    assert_eq!(org.sections[0].drawers[0].children.len(), 4);
    assert_eq!(org.display().to_string(), input);
}

#[test]
fn final_list_and_table_rows_do_not_require_a_trailing_newline() {
    for ending in ["", "\n", "\r\n"] {
        let list = read(&format!("* Task\n- one\n- [X] two{ending}"));
        assert_eq!(list.sections[0].lists[0].items.len(), 2);
        assert!(list.sections[0].contents.is_empty());
        let table = read(&format!(
            "* Table\n| name |\n|---|\n|+42|\n| last |{ending}"
        ));
        assert_eq!(
            table.sections[0].tables[0].rows,
            [
                TableRow::Standard(vec!["name".into()]),
                TableRow::Rule,
                TableRow::Standard(vec!["+42".into()]),
                TableRow::Standard(vec!["last".into()])
            ]
        );
        assert!(table.sections[0].contents.is_empty());
    }
}

#[test]
fn standalone_markers_cannot_steal_the_following_drawer() {
    for marker in [":END:", ":BROKEN:"] {
        let org = read(&format!(
            "* Task\r\n{marker}\r\n:記録_1:\r\n[2030-01-01]\r\n:end:"
        ));
        let section = &org.sections[0];
        assert_eq!(section.contents[0].display().to_string(), marker);
        assert_eq!(section.drawers.len(), 1);
        assert_eq!(section.drawers[0].name, "記録_1");
        assert_eq!(
            section.drawers[0].children[0].display().to_string(),
            "[2030-01-01]"
        );
    }
}

#[test]
fn indented_drawer_stays_with_its_list_item() {
    for indent in ["  ", "\t", "  \t "] {
        let input = format!("* A\n- item\n{indent}:NOTE:\n{indent}body\n{indent}:END:\n");
        let org = read(&input);
        assert_eq!(org.display().to_string(), input);
        assert_eq!(org.sections[0].drawers[0].pos.col, indent.len() + 1);
        let json = org
            .to_json_with_config(&org_parser::JsonConversionConfig {
                include_position: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(Org::from_json(&json).unwrap().display().to_string(), input);
    }
}
