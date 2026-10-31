use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::tempdir;

#[test]
fn test_help_flag() {
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Compiles a folder of source documents",
        ))
        .stdout(predicate::str::contains("--title"))
        .stdout(predicate::str::contains("--author"));
}

#[test]
fn test_version_flag() {
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("wdconv 0.1.0-alpha.1"));
}

#[test]
fn test_missing_title_gives_clear_error() {
    let temp = tempdir().unwrap();
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(temp.path())
        .arg("--author")
        .arg("Jane Doe")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("title missing: pass --title"));
}

#[test]
fn test_missing_author_gives_clear_error() {
    let temp = tempdir().unwrap();
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(temp.path())
        .arg("--title")
        .arg("My Book")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("author missing: pass --author"));
}

#[test]
fn test_nonexistent_input_dir() {
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg("non_existent_folder_12345")
        .arg("--title")
        .arg("My Book")
        .arg("--author")
        .arg("Jane Doe")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("input path does not exist"));
}

#[test]
fn test_valid_dry_run() {
    let temp = tempdir().unwrap();
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(temp.path())
        .arg("--title")
        .arg("My Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--dry-run")
        .assert()
        .success()
        .stdout(predicate::str::contains("Plan for 'My Book'"))
        .stdout(predicate::str::contains("(dry-run: no files written)"))
        .stderr(predicate::str::contains("Scanning"));
}

#[test]
fn test_invalid_flag_exits_2() {
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg("--non-existent-flag")
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("unexpected argument"));
}
