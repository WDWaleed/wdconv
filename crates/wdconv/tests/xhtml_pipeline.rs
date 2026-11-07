use proptest::prelude::*;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::fs;
use std::path::{Path, PathBuf};

use wdconv::report::{Report, WarningKind};
use wdconv::xhtml::sanitize::{SanitizeOptions, sanitize_html};

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("fixtures")
}

fn assert_well_formed_xml(xml: &str) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(_) => buf.clear(),
            Err(e) => panic!(
                "malformed XML output at position {}: {e}\nXML:\n{xml}",
                reader.buffer_position()
            ),
        }
    }
}

#[test]
fn test_all_fixture_chapters_sanitize_to_well_formed_xml() {
    let fixtures = ["flat", "volumes", "nested", "mixed"];
    let root = fixture_dir();

    for fix in fixtures {
        let dir = root.join(fix);
        for entry in walkdir(dir) {
            if entry.extension().and_then(|s| s.to_str()) == Some("html") {
                let content = fs::read_to_string(&entry).unwrap();
                let stem = entry.file_stem().unwrap().to_str().unwrap();

                let mut report = Report::new();
                let doc = sanitize_html(
                    &content,
                    stem,
                    Some(&entry),
                    &SanitizeOptions::default(),
                    &mut report,
                );

                assert_well_formed_xml(&doc.xhtml);
                assert!(
                    !doc.title.is_empty(),
                    "title should not be empty for {entry:?}"
                );
            }
        }
    }
}

fn walkdir(dir: PathBuf) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(walkdir(path));
            } else {
                files.push(path);
            }
        }
    }
    files
}

#[test]
fn test_sanitizer_tag_filtering_and_unwrapping() {
    let html = r#"
        <html>
        <head>
            <script>console.log("bad");</script>
            <style>body { color: red; }</style>
        </head>
        <body>
            <center>
                <custom-element id="hoist-me">
                    <p class="drop-class" style="drop: style;">
                        Normal <b>bold</b> and <strike>strikethrough</strike>.
                    </p>
                </custom-element>
            </center>
            <div id="keep-div">
                <canvas>canvas drop</canvas>
                <form><input type="text" value="drop" /></form>
            </div>
        </body>
        </html>
    "#;

    let mut report = Report::new();
    let doc = sanitize_html(html, "test", None, &SanitizeOptions::default(), &mut report);

    assert_well_formed_xml(&doc.xhtml);
    assert!(!doc.xhtml.contains("<script"));
    assert!(!doc.xhtml.contains("<style"));
    assert!(!doc.xhtml.contains("<canvas"));
    assert!(!doc.xhtml.contains("<form"));
    assert!(!doc.xhtml.contains("<input"));
    assert!(!doc.xhtml.contains("console.log"));
    assert!(!doc.xhtml.contains("drop-class"));
    assert!(!doc.xhtml.contains("<strike"));
    assert!(doc.xhtml.contains("<s>strikethrough</s>"));
    assert!(doc.xhtml.contains("<p id=\"hoist-me\">"));
}

#[test]
fn test_empty_containers_dropped() {
    let html = r#"
        <body>
            <p></p>
            <div>   </div>
            <span>&nbsp;&nbsp;</span>
            <p>Keep this</p>
        </body>
    "#;

    let mut report = Report::new();
    let doc = sanitize_html(html, "test", None, &SanitizeOptions::default(), &mut report);

    assert_well_formed_xml(&doc.xhtml);
    assert!(doc.xhtml.contains("<p>Keep this</p>"));
    assert!(!doc.xhtml.contains("<p></p>"));
    assert!(!doc.xhtml.contains("<span>"));
}

#[test]
fn test_illegal_xml_chars_stripped() {
    let html = "<body><p>Hello \x00\x08\x0B\x0C\x1F World</p></body>";
    let mut report = Report::new();
    let doc = sanitize_html(html, "test", None, &SanitizeOptions::default(), &mut report);

    assert_well_formed_xml(&doc.xhtml);
    assert!(doc.xhtml.contains("<p>Hello World</p>"));
}

#[test]
fn test_heading_injection_when_no_headings() {
    let html = "<body><p>Paragraph only</p></body>";
    let mut report = Report::new();
    let doc = sanitize_html(
        html,
        "01_chapter_one",
        None,
        &SanitizeOptions::default(),
        &mut report,
    );

    assert_well_formed_xml(&doc.xhtml);
    assert_eq!(doc.title, "chapter one");
    assert!(doc.xhtml.contains("<h1>chapter one</h1>"));
}

#[test]
fn test_missing_alt_attribute_warning() {
    let temp_dir = tempfile::tempdir().unwrap();
    let img_path = temp_dir.path().join("cover.png");
    std::fs::write(&img_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();

    let asset_store = std::sync::Arc::new(std::sync::Mutex::new(wdconv::AssetStore::new()));
    let options = SanitizeOptions {
        input_root: Some(temp_dir.path().to_path_buf()),
        asset_store: Some(asset_store),
        ..Default::default()
    };

    let html = "<body><h1>Title</h1><img src=\"cover.png\" /></body>";
    let mut report = Report::new();
    let doc = sanitize_html(
        html,
        "test",
        Some(Path::new("test.html")),
        &options,
        &mut report,
    );

    assert_well_formed_xml(&doc.xhtml);
    let alt_warnings: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.kind == WarningKind::MissingAltText)
        .collect();
    assert_eq!(alt_warnings.len(), 1);
    assert_eq!(
        alt_warnings[0].path.as_deref(),
        Some(Path::new("test.html"))
    );
    // Ensure alt="" fallback was injected for XHTML validity
    assert!(doc.xhtml.contains("<img alt=\"\" src=\"../images/"));
}

#[test]
fn test_alt_attribute_present_no_warning() {
    let temp_dir = tempfile::tempdir().unwrap();
    let img_path = temp_dir.path().join("cover.png");
    std::fs::write(&img_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();

    let asset_store = std::sync::Arc::new(std::sync::Mutex::new(wdconv::AssetStore::new()));
    let options = SanitizeOptions {
        input_root: Some(temp_dir.path().to_path_buf()),
        asset_store: Some(asset_store),
        ..Default::default()
    };

    let html = "<body><h1>Title</h1><img src=\"cover.png\" alt=\"Cover image\" /></body>";
    let mut report = Report::new();
    let doc = sanitize_html(
        html,
        "test",
        Some(Path::new("test.html")),
        &options,
        &mut report,
    );

    assert_well_formed_xml(&doc.xhtml);
    assert!(
        !report
            .warnings
            .iter()
            .any(|w| w.kind == WarningKind::MissingAltText)
    );
    assert!(
        doc.xhtml
            .contains("<img alt=\"Cover image\" src=\"../images/")
    );
}

#[test]
fn test_decorative_empty_alt_no_warning() {
    let temp_dir = tempfile::tempdir().unwrap();
    let img_path = temp_dir.path().join("divider.png");
    std::fs::write(&img_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();

    let asset_store = std::sync::Arc::new(std::sync::Mutex::new(wdconv::AssetStore::new()));
    let options = SanitizeOptions {
        input_root: Some(temp_dir.path().to_path_buf()),
        asset_store: Some(asset_store),
        ..Default::default()
    };

    let html = "<body><h1>Title</h1><img src=\"divider.png\" alt=\"\" /></body>";
    let mut report = Report::new();
    let doc = sanitize_html(
        html,
        "test",
        Some(Path::new("test.html")),
        &options,
        &mut report,
    );

    assert_well_formed_xml(&doc.xhtml);
    assert!(
        !report
            .warnings
            .iter()
            .any(|w| w.kind == WarningKind::MissingAltText)
    );
    assert!(doc.xhtml.contains("<img alt=\"\" src=\"../images/"));
}

#[test]
fn test_multiple_images_missing_alt_counted() {
    let html = r#"<body>
        <h1>Gallery</h1>
        <img src="img1.png" />
        <img src="img2.png" alt="Valid alt" />
        <img src="img3.png" />
    </body>"#;
    let mut report = Report::new();
    let doc = sanitize_html(
        html,
        "gallery",
        Some(Path::new("gallery.html")),
        &SanitizeOptions::default(),
        &mut report,
    );

    assert_well_formed_xml(&doc.xhtml);
    let alt_warnings: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.kind == WarningKind::MissingAltText)
        .collect();
    assert_eq!(alt_warnings.len(), 2);
}

#[test]
fn test_missing_alt_warning_without_src_path() {
    let temp_dir = tempfile::tempdir().unwrap();
    let img_path = temp_dir.path().join("pic.png");
    std::fs::write(&img_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();

    let asset_store = std::sync::Arc::new(std::sync::Mutex::new(wdconv::AssetStore::new()));
    let options = SanitizeOptions {
        input_root: Some(temp_dir.path().to_path_buf()),
        asset_store: Some(asset_store),
        ..Default::default()
    };

    let html = "<body><h1>Title</h1><img src=\"pic.png\" /></body>";
    let mut report = Report::new();
    let doc = sanitize_html(html, "test", None, &options, &mut report);

    assert_well_formed_xml(&doc.xhtml);
    let alt_warnings: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.kind == WarningKind::MissingAltText)
        .collect();
    assert_eq!(alt_warnings.len(), 1);
    assert_eq!(alt_warnings[0].path, None);
    assert!(doc.xhtml.contains("<img alt=\"\" src=\"../images/"));
}

#[test]
fn test_empty_body_warning() {
    let html = "<body><script>bad</script></body>";
    let mut report = Report::new();
    let doc = sanitize_html(
        html,
        "empty_test",
        Some(Path::new("empty.html")),
        &SanitizeOptions::default(),
        &mut report,
    );

    assert_well_formed_xml(&doc.xhtml);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.kind == WarningKind::EmptyChapterBody)
    );
    assert!(doc.xhtml.contains("<h1>empty test</h1>"));
}

#[test]
fn test_dom_depth_cap_guard() {
    // Generate 600 deeply nested divs
    let mut deep_html = String::from("<body>");
    for i in 0..600 {
        deep_html.push_str(&format!("<div id=\"d{i}\">"));
    }
    deep_html.push_str("Deep Leaf");
    for _ in 0..600 {
        deep_html.push_str("</div>");
    }
    deep_html.push_str("</body>");

    let mut report = Report::new();
    let options = SanitizeOptions {
        language: "en".to_string(),
        max_dom_depth: 50,
        ..Default::default()
    };
    let doc = sanitize_html(
        &deep_html,
        "deep",
        Some(Path::new("deep.html")),
        &options,
        &mut report,
    );

    assert_well_formed_xml(&doc.xhtml);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.kind == WarningKind::DomDepthCapHit)
    );
}

// ---------------------------------------------------------------------------
// Proptest Property Testing: sanitizer always outputs well-formed XML
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(50))]

    #[test]
    fn prop_sanitizer_output_is_always_well_formed_xml(raw in "\\PC*") {
        let mut report = Report::new();
        let doc = sanitize_html(
            &raw,
            "prop_test",
            None,
            &SanitizeOptions::default(),
            &mut report,
        );

        // 1. Verify XML well-formedness
        assert_well_formed_xml(&doc.xhtml);

        // 2. Disallowed tags must never appear
        assert!(!doc.xhtml.contains("<script"));
        assert!(!doc.xhtml.contains("<style"));
        assert!(!doc.xhtml.contains("<iframe"));
    }
}
