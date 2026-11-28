use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn test_doctor_prints_markdown_table_and_exits_zero() {
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("| Tool | Status | Version |"))
        .stdout(predicate::str::contains("| EPUBCheck |"))
        .stdout(predicate::str::contains("| Typst |"))
        .stdout(predicate::str::contains("| Pandoc |"))
        .stdout(predicate::str::contains("| LuaLaTeX |"));
}

#[test]
fn test_filter_test_lua_shows_ir_diff() {
    let temp = tempdir().unwrap();
    let lua_path = temp.path().join("upper.lua");
    fs::write(
        &lua_path,
        r#"
function Str(el)
    el.text = string.upper(el.text)
    return el
end
"#,
    )
    .unwrap();

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.args(["filter", "test"])
        .arg(&lua_path)
        .assert()
        .success()
        .stdout(predicate::str::contains("Result: IR modified"))
        .stdout(predicate::str::contains("- Atom(Text(\"Sample Chapter\"))"))
        .stdout(predicate::str::contains("+ Atom(Text(\"SAMPLE CHAPTER\"))"));
}

#[test]
fn test_filter_test_missing_file_fails() {
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.args(["filter", "test", "nonexistent_filter_12345.lua"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("filter file does not exist"));
}

#[test]
fn test_build_subcommand_from_wdconv_toml() {
    let temp = tempdir().unwrap();
    fs::write(
        temp.path().join("wdconv.toml"),
        r#"
[book]
title = "Smoke Test Book"
authors = ["CLI Tester"]
language = "en"
"#,
    )
    .unwrap();
    fs::write(
        temp.path().join("01_intro.md"),
        "# Chapter One\n\nHello from project build mode.\n",
    )
    .unwrap();

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.current_dir(temp.path())
        .arg("build")
        .assert()
        .success()
        .stderr(predicate::str::contains("Compiled 1 chapters"));

    assert!(temp.path().join("smoke-test-book.epub").is_file());
}

#[test]
fn test_build_missing_config_fails_clearly() {
    let temp = tempdir().unwrap();
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.current_dir(temp.path())
        .arg("build")
        .assert()
        .failure()
        .stderr(predicate::str::contains("project config not found"));
}
