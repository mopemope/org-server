use org_parser::{Content, Context, Org, parse};

#[test]
fn bracket_links_preserve_text_positions_and_document_order() {
    let input = "前 [[preamble]]\n* Parent\n文中の [[file:計画.org][資料[案]の説明]] と [[other]]。\n** Child\n[[nested][]]\n#+BEGIN_SRC text\n[[literal]]\n#+END_SRC\n";
    let org = parse(&mut Context::new(), input).unwrap();
    let expected = vec![
        ("preamble".into(), None),
        ("file:計画.org".into(), Some("資料[案]の説明".into())),
        ("other".into(), None),
        ("nested".into(), Some(String::new())),
    ];
    assert_eq!(org.get_hyperlinks(), expected);
    assert_eq!(org.sections[0].get_hyperlinks(), expected[1..]);
    let row = &org.sections[0].contents[0];
    let Content::Hyperlink(pos, _, _) = &row.contents[1] else {
        panic!("missing inline link")
    };
    assert_eq!((pos.line, pos.col), (3, 5));
    assert_eq!(org.display().to_string(), input);
    let json = org.to_json_with_config(&Default::default()).unwrap();
    let restored = Org::from_json(&json).unwrap();
    assert_eq!(restored.get_hyperlinks(), expected);
    assert_eq!(restored.display().to_string(), input);
}

#[test]
fn incomplete_markup_stays_text_and_does_not_hide_valid_links() {
    let input = "* Test\n[[incomplete before [[good]] after [[bad\n  # [[comment]]\n[[file:report\\[1\\].org]]\n";
    let org = parse(&mut Context::new(), input).unwrap();
    assert_eq!(
        org.get_hyperlinks(),
        vec![
            ("good".into(), None),
            (r"file:report\[1\].org".into(), None)
        ]
    );
    assert_eq!(org.display().to_string(), input);
}

#[test]
fn legacy_json_with_delimiters_restores_org_links() {
    let doc = parse(&mut Context::new(), "* Heading\n[[url][title]]\n").unwrap();
    let mut json: serde_json::Value =
        serde_json::from_str(&doc.to_json_with_config(&Default::default()).unwrap()).unwrap();
    let link = &mut json["sections"][0]["contents"][0]["contents"][0];
    link["link"] = "[url]".into();
    link["description"] = "[title]".into();
    let restored = Org::from_json(&json.to_string()).unwrap();
    assert_eq!(
        restored.display().to_string(),
        "* Heading\n[[url][title]]\n"
    );
}

#[test]
fn description_delimiters_and_verbatim_text_follow_org_syntax() {
    let input = "* Test\n=例 [[literal]]=, ~[[literal]]~ or [[real]].\nTry =[[verbatim]]=\\\\\n[[a][char ] here]] [[b][char [ here]] [[c][end]]]\n: [[literal example]]\n";
    let org = parse(&mut Context::new(), input).unwrap();
    assert_eq!(
        org.get_hyperlinks(),
        vec![
            ("real".into(), None),
            ("a".into(), Some("char ] here".into())),
            ("b".into(), Some("char [ here".into())),
            ("c".into(), Some("end".into())),
        ]
    );
    assert_eq!(org.display().to_string(), input);
}
