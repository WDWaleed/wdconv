use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("fixtures")
        .join(name)
}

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
        .stdout(predicate::str::contains(format!(
            "wdconv {}",
            env!("CARGO_PKG_VERSION")
        )));
}

#[test]
fn test_missing_title_gives_clear_error() {
    let temp = tempdir().unwrap();
    fs::write(temp.path().join("ch1.html"), "<p>hello</p>").unwrap();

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
    fs::write(temp.path().join("ch1.html"), "<p>hello</p>").unwrap();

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
fn test_invalid_flag_exits_2() {
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg("--non-existent-flag")
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("unexpected argument"));
}

#[test]
fn test_dry_run_flat_fixture() {
    let fixture = fixture_path("flat");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Flat Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--dry-run")
        .assert()
        .success()
        .stdout(predicate::str::contains("Plan for 'Flat Book':"))
        .stdout(predicate::str::contains("├── ch 1 [text/0001_ch-1.xhtml]"))
        .stdout(predicate::str::contains(
            "└── ch 10 [text/0010_ch-10.xhtml]",
        ))
        .stderr(predicate::str::contains("Planned 10 chapters, 0 sections"));
}

#[test]
fn test_dry_run_volumes_fixture() {
    let fixture = fixture_path("volumes");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Two Volumes")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--dry-run")
        .assert()
        .success()
        .stdout(predicate::str::contains("Plan for 'Two Volumes':"))
        .stdout(predicate::str::contains(
            "vol 1 [text/0001_vol-1.xhtml] (section)",
        ))
        .stdout(predicate::str::contains(
            "vol 2 [text/0004_vol-2.xhtml] (section)",
        ))
        .stderr(predicate::str::contains("Planned 3 chapters, 2 sections"));
}

#[test]
fn test_dry_run_nested_fixture() {
    let fixture = fixture_path("nested");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Nested Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--dry-run")
        .assert()
        .success()
        .stdout(predicate::str::contains("Plan for 'Nested Book':"))
        .stdout(predicate::str::contains(
            "preface [text/0001_preface.xhtml]",
        ))
        .stdout(predicate::str::contains(
            "vol 1 [text/0002_vol-1.xhtml] (section)",
        ))
        .stdout(predicate::str::contains(
            "arc 1 [text/0004_arc-1.xhtml] (section)",
        ))
        .stderr(predicate::str::contains("Planned 6 chapters, 4 sections"));
}

#[test]
fn test_dry_run_mixed_fixture() {
    let fixture = fixture_path("mixed");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Mixed Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--dry-run")
        .assert()
        .success()
        .stdout(predicate::str::contains("Plan for 'Mixed Book':"))
        .stdout(predicate::str::contains(
            "preface [text/0001_preface.xhtml]",
        ))
        .stdout(predicate::str::contains(
            "afterword [text/0006_afterword.xhtml]",
        ));
}

#[test]
fn test_dry_run_too_deep_fixture_errors() {
    let fixture = fixture_path("too_deep");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Too Deep")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--dry-run")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("exceeded limit"));
}

#[test]
fn test_cli_convert_fixture_flat() {
    let fixture = fixture_path("flat");
    let temp = tempdir().unwrap();
    let out = temp.path().join("flat_cli.epub");

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Flat Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("-o")
        .arg(&out)
        .assert()
        .success()
        .stderr(predicate::str::contains("Wrote"))
        .stderr(predicate::str::contains("10 chapters"));

    assert!(out.exists());
    assert!(fs::metadata(&out).unwrap().len() > 100);
}

#[test]
fn test_cli_convert_overwrite_flag() {
    let fixture = fixture_path("flat");
    let temp = tempdir().unwrap();
    let out = temp.path().join("force_test.epub");

    fs::write(&out, b"dummy").unwrap();

    // Without --force, it should fail
    let mut cmd1 = Command::cargo_bin("wdconv").unwrap();
    cmd1.arg(&fixture)
        .arg("--title")
        .arg("Flat Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("-o")
        .arg(&out)
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("already exists"));

    // With --force, it should succeed
    let mut cmd2 = Command::cargo_bin("wdconv").unwrap();
    cmd2.arg(&fixture)
        .arg("--title")
        .arg("Flat Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("-o")
        .arg(&out)
        .arg("--force")
        .assert()
        .success()
        .stderr(predicate::str::contains("Wrote"));
}

#[test]
fn test_cli_max_depth_flag() {
    let fixture = fixture_path("nested");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Nested Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--max-depth")
        .arg("1")
        .arg("--dry-run")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("exceeded limit of 1"));
}

#[test]
fn test_cli_max_file_count_flag() {
    let fixture = fixture_path("flat");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Flat Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--max-file-count")
        .arg("5")
        .arg("--dry-run")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("file count exceeded limit of 5"));
}

#[test]
fn test_cli_max_file_size_flag() {
    let fixture = fixture_path("flat");
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&fixture)
        .arg("--title")
        .arg("Flat Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--max-file-size")
        .arg("10")
        .arg("--dry-run")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("exceeded limit of 10 bytes"));
}

#[test]
fn test_cli_direction_flag_and_arabic_auto_rtl() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(in_dir.join("01_test.html"), "<h1>مرحبا</h1>").unwrap();

    let out_epub = temp.path().join("out.epub");

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("Arabic")
        .arg("--author")
        .arg("Jane Doe")
        .arg("-l")
        .arg("ar")
        .arg("--direction")
        .arg("rtl")
        .arg("-o")
        .arg(&out_epub)
        .assert()
        .success()
        .stderr(predicate::str::contains("Wrote"));

    assert!(out_epub.exists());
}

#[test]
fn test_cli_invalid_language_warns_but_succeeds() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(in_dir.join("01_test.html"), "<h1>Test</h1>").unwrap();

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("Test Book")
        .arg("--author")
        .arg("Jane Doe")
        .arg("-l")
        .arg("en_US") // Invalid BCP 47
        .arg("-v")
        .arg("--dry-run")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "does not conform to standard BCP 47 formatting",
        ));
}

#[test]
fn test_cli_missing_alt_warning() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(
        in_dir.join("01_test.html"),
        "<h1>Image Test</h1><p><img src=\"pic.png\" /></p>",
    )
    .unwrap();
    fs::write(in_dir.join("pic.png"), [0u8; 10]).unwrap();

    let out_epub = temp.path().join("missing_alt.epub");

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("Alt Test")
        .arg("--author")
        .arg("Jane Doe")
        .arg("-o")
        .arg(&out_epub)
        .arg("-v")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Image tag is missing required 'alt' accessibility attribute",
        ));

    assert!(out_epub.exists());
}

#[test]
fn test_cli_cover_flag() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(
        in_dir.join("01_test.html"),
        "<h1>Cover Test</h1><p>Content</p>",
    )
    .unwrap();
    let cover_file = temp.path().join("my_cover.png");
    let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00];
    fs::write(&cover_file, png).unwrap();

    let out_epub = temp.path().join("cover.epub");

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("Cover Test")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--cover")
        .arg(&cover_file)
        .arg("-o")
        .arg(&out_epub)
        .assert()
        .success()
        .stderr(predicate::str::contains("Wrote"));

    assert!(out_epub.exists());
}

#[test]
fn test_cli_css_flag() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(
        in_dir.join("01_test.html"),
        "<h1>CSS Test</h1><p>Content</p>",
    )
    .unwrap();

    let css_file = temp.path().join("custom.css");
    fs::write(&css_file, "h1 { color: red; font-size: 2em; }").unwrap();

    let out_epub = temp.path().join("custom_css.epub");

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("CSS Test")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--css")
        .arg(&css_file)
        .arg("-o")
        .arg(&out_epub)
        .assert()
        .success()
        .stderr(predicate::str::contains("Wrote"));

    assert!(out_epub.exists());
}

#[test]
fn test_cli_identifier_flags() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(
        in_dir.join("01_test.html"),
        "<h1>Identifier Test</h1><p>Content</p>",
    )
    .unwrap();

    let out_epub = temp.path().join("id_test.epub");

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("ID Test")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--identifier")
        .arg("urn:isbn:978-0-123456-47-2")
        .arg("-o")
        .arg(&out_epub)
        .assert()
        .success()
        .stderr(predicate::str::contains("Wrote"));

    assert!(out_epub.exists());

    let file = fs::File::open(&out_epub).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    let mut opf_file = zip.by_name("OEBPS/content.opf").unwrap();
    let mut opf_content = String::new();
    std::io::Read::read_to_string(&mut opf_file, &mut opf_content).unwrap();
    assert!(
        opf_content
            .contains("<dc:identifier id=\"book-id\">urn:isbn:978-0-123456-47-2</dc:identifier>")
    );
}

#[test]
fn test_cli_identifier_seed_flag() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(
        in_dir.join("01_test.html"),
        "<h1>Seed Test</h1><p>Content</p>",
    )
    .unwrap();

    let out1 = temp.path().join("seed1.epub");
    let out2 = temp.path().join("seed2.epub");

    let mut cmd1 = Command::cargo_bin("wdconv").unwrap();
    cmd1.env("SOURCE_DATE_EPOCH", "1700000000")
        .arg(&in_dir)
        .arg("--title")
        .arg("Seed Test")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--identifier-seed")
        .arg("consistent-seed-42")
        .arg("-o")
        .arg(&out1)
        .assert()
        .success();

    let mut cmd2 = Command::cargo_bin("wdconv").unwrap();
    cmd2.env("SOURCE_DATE_EPOCH", "1700000000")
        .arg(&in_dir)
        .arg("--title")
        .arg("Seed Test")
        .arg("--author")
        .arg("Jane Doe")
        .arg("--identifier-seed")
        .arg("consistent-seed-42")
        .arg("-o")
        .arg(&out2)
        .assert()
        .success();

    let mut zip1 = zip::ZipArchive::new(fs::File::open(&out1).unwrap()).unwrap();
    let mut opf1 = String::new();
    std::io::Read::read_to_string(&mut zip1.by_name("OEBPS/content.opf").unwrap(), &mut opf1)
        .unwrap();

    let mut zip2 = zip::ZipArchive::new(fs::File::open(&out2).unwrap()).unwrap();
    let mut opf2 = String::new();
    std::io::Read::read_to_string(&mut zip2.by_name("OEBPS/content.opf").unwrap(), &mut opf2)
        .unwrap();

    assert!(opf1.contains("<dc:identifier id=\"book-id\">urn:uuid:"));
    assert_eq!(opf1, opf2);
}

#[test]
fn test_cli_typst_output_and_flags() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(
        in_dir.join("01_test.md"),
        "# Typst CLI Test\n\nHello from CLI test.",
    )
    .unwrap();

    let out = temp.path().join("book.typ");

    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("Typst CLI Book")
        .arg("--author")
        .arg("Test Author")
        .arg("--to")
        .arg("typst")
        .arg("--toc")
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let content = fs::read_to_string(&out).unwrap();
    assert!(
        content.contains("#set document(title: \"Typst CLI Book\", author: (\"Test Author\",))")
    );
    assert!(content.contains("#outline()"));
    assert!(content.contains("#heading(level: 1)[Typst CLI Test]"));
}

#[test]
fn test_cli_typst_extension_inference() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    fs::write(
        in_dir.join("01_test.html"),
        "<h1>Inferred Typst</h1><p>Paragraph content.</p>",
    )
    .unwrap();

    let out = temp.path().join("inferred.typ");

    // Pass -o with .typ extension without --to or --v2
    let mut cmd = Command::cargo_bin("wdconv").unwrap();
    cmd.arg(&in_dir)
        .arg("--title")
        .arg("Inferred Book")
        .arg("--author")
        .arg("Inferred Author")
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let content = fs::read_to_string(&out).unwrap();
    assert!(
        content.contains("#set document(title: \"Inferred Book\", author: (\"Inferred Author\",))")
    );
    assert!(content.contains("#heading(level: 1)[Inferred Typst]"));
}

#[test]
fn test_cli_jobs_flag_determinism() {
    let temp = tempdir().unwrap();
    let in_dir = temp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    for i in 0..8 {
        fs::write(
            in_dir.join(format!("{:02}_ch.md", i)),
            format!("# Chapter {i}\n\nParallel CLI test chapter {i}."),
        )
        .unwrap();
    }

    let out1 = temp.path().join("out_j1.epub");
    let out2 = temp.path().join("out_j4.epub");

    let mut cmd1 = Command::cargo_bin("wdconv").unwrap();
    cmd1.env("SOURCE_DATE_EPOCH", "1700000000")
        .arg(&in_dir)
        .arg("--title")
        .arg("Jobs Test")
        .arg("--author")
        .arg("Author")
        .arg("-j")
        .arg("1")
        .arg("--v2")
        .arg("-o")
        .arg(&out1)
        .assert()
        .success();

    let mut cmd2 = Command::cargo_bin("wdconv").unwrap();
    cmd2.env("SOURCE_DATE_EPOCH", "1700000000")
        .arg(&in_dir)
        .arg("--title")
        .arg("Jobs Test")
        .arg("--author")
        .arg("Author")
        .arg("-j")
        .arg("4")
        .arg("--v2")
        .arg("-o")
        .arg(&out2)
        .assert()
        .success();

    let b1 = fs::read(&out1).unwrap();
    let b2 = fs::read(&out2).unwrap();
    assert_eq!(b1, b2, "-j 1 and -j 4 must produce byte-identical output");
}

// ---------------------------------------------------------------------------
// M07b: PDF output tests (only compiled when the `pdf` feature is active)
// ---------------------------------------------------------------------------

#[cfg(feature = "pdf")]
mod pdf_tests {
    use super::*;

    fn write_chapter(dir: &std::path::Path, name: &str, html: &str) {
        fs::write(dir.join(name), html).unwrap();
    }

    /// CLI smoke test: `wdconv <dir> --title T --author A -o out.pdf` produces a PDF.
    #[test]
    fn test_cli_pdf_basic_output() {
        let tmp = tempdir().unwrap();
        write_chapter(
            tmp.path(),
            "ch01.html",
            "<h1>Chapter</h1><p>Hello from CLI PDF test.</p>",
        );
        let out = tmp.path().join("out.pdf");

        Command::cargo_bin("wdconv")
            .unwrap()
            .arg(tmp.path())
            .arg("--title")
            .arg("CLI PDF Test")
            .arg("--author")
            .arg("Tester")
            .arg("--v2")
            .arg("-o")
            .arg(&out)
            .assert()
            .success();

        let bytes = fs::read(&out).expect("PDF file must exist");
        assert!(bytes.starts_with(b"%PDF-"), "output must be a PDF");
    }

    /// `--to pdf` explicit flag produces a PDF even when the extension is different.
    #[test]
    fn test_cli_to_pdf_explicit_flag() {
        let tmp = tempdir().unwrap();
        write_chapter(
            tmp.path(),
            "ch01.html",
            "<h1>Explicit</h1><p>--to pdf flag test.</p>",
        );
        // Use `.out` extension — format comes from --to
        let out = tmp.path().join("book.out");

        Command::cargo_bin("wdconv")
            .unwrap()
            .arg(tmp.path())
            .arg("--title")
            .arg("Explicit PDF")
            .arg("--author")
            .arg("Tester")
            .arg("--to")
            .arg("pdf")
            .arg("--v2")
            .arg("-o")
            .arg(&out)
            .assert()
            .success();

        let bytes = fs::read(&out).expect("output file must exist");
        assert!(bytes.starts_with(b"%PDF-"), "output must be a PDF");
    }

    /// Determinism: two runs with the same SOURCE_DATE_EPOCH produce byte-identical PDFs.
    #[test]
    fn test_cli_pdf_output_determinism() {
        let tmp = tempdir().unwrap();
        write_chapter(
            tmp.path(),
            "ch01.html",
            "<h1>Determinism</h1><p>Same epoch → same bytes.</p>",
        );
        let out1 = tmp.path().join("run1.pdf");
        let out2 = tmp.path().join("run2.pdf");

        for out in [&out1, &out2] {
            Command::cargo_bin("wdconv")
                .unwrap()
                .env("SOURCE_DATE_EPOCH", "1700000000")
                .arg(tmp.path())
                .arg("--title")
                .arg("Determinism Test")
                .arg("--author")
                .arg("Tester")
                .arg("--v2")
                .arg("-o")
                .arg(out)
                .assert()
                .success();
        }

        let b1 = fs::read(&out1).unwrap();
        let b2 = fs::read(&out2).unwrap();
        assert_eq!(
            b1, b2,
            "PDF output must be byte-identical across runs with the same SOURCE_DATE_EPOCH"
        );
    }
}
