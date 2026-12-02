use std::{fs, process::Command};

#[test]
fn parse_outputs_one_json_document_and_protects_its_input() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("notes.org");
    let original = "* TODO 読書\n";
    fs::write(&input, original).unwrap();
    let parse = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_org-server"));
        cmd.env("RUST_LOG", "org_server=debug")
            .arg("parse")
            .arg(&input);
        cmd
    };
    let output = parse().arg("--max-depth").arg("1").output().unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["sections"][0]["title"], "読書");

    let alias = dir.path().join("alias.json");
    fs::hard_link(&input, &alias).unwrap();
    assert!(
        !parse()
            .arg("--output")
            .arg(alias)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(input).unwrap(), original);
}
