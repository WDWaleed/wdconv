use std::fs;
use std::path::Path;
use tempfile::tempdir;
use wdconv::{
    ConvertOptions, Error, Report, SanitizeOptions, WarningKind, build_book, sanitize_html,
    scan_dir,
};

#[test]
fn test_options_validation_zero_limits() {
    let base = || ConvertOptions::builder().title("Title").author("Author");

    assert!(matches!(
        base().max_file_size(0).build(),
        Err(Error::Validation(msg)) if msg.contains("max_file_size")
    ));

    assert!(matches!(
        base().max_image_size(0).build(),
        Err(Error::Validation(msg)) if msg.contains("max_image_size")
    ));

    assert!(matches!(
        base().max_depth(0).build(),
        Err(Error::Validation(msg)) if msg.contains("max_depth")
    ));

    assert!(matches!(
        base().max_dom_depth(0).build(),
        Err(Error::Validation(msg)) if msg.contains("max_dom_depth")
    ));

    assert!(matches!(
        base().max_file_count(0).build(),
        Err(Error::Validation(msg)) if msg.contains("max_file_count")
    ));
}

#[test]
fn test_max_file_size_scan_limit() {
    let temp = tempdir().unwrap();
    let content = "<html><body><h1>Big Chapter</h1><p>Some padding content to exceed limit.</p></body></html>";
    fs::write(temp.path().join("ch1.html"), content).unwrap();

    let opts = ConvertOptions::builder()
        .title("Book")
        .author("Author")
        .max_file_size(20) // 20 bytes limit, content is > 50 bytes
        .build()
        .unwrap();

    let mut report = Report::new();
    let err = scan_dir(temp.path(), &opts, &mut report).unwrap_err();
    match err {
        Error::ResourceLimitExceeded(msg) => {
            assert!(msg.contains("exceeded limit"));
            assert!(msg.contains("20 bytes"));
        }
        other => panic!("expected ResourceLimitExceeded, got {other:?}"),
    }
}

#[test]
fn test_max_file_size_build_book_limit() {
    let temp = tempdir().unwrap();
    let content = "<html><body><h1>Chapter</h1><p>Padding</p></body></html>";
    fs::write(temp.path().join("ch1.html"), content).unwrap();

    let opts = ConvertOptions::builder()
        .title("Book")
        .author("Author")
        .max_file_size(25)
        .build()
        .unwrap();

    let err = build_book(temp.path(), &opts).unwrap_err();
    assert!(matches!(err, Error::ResourceLimitExceeded(_)));
}

#[test]
fn test_max_file_count_limit() {
    let temp = tempdir().unwrap();
    for i in 1..=5 {
        fs::write(
            temp.path().join(format!("ch_{i}.html")),
            format!("<h1>Ch {i}</h1>"),
        )
        .unwrap();
    }

    let opts = ConvertOptions::builder()
        .title("Book")
        .author("Author")
        .max_file_count(3)
        .build()
        .unwrap();

    let mut report = Report::new();
    let err = scan_dir(temp.path(), &opts, &mut report).unwrap_err();
    match err {
        Error::ResourceLimitExceeded(msg) => {
            assert!(msg.contains("file count exceeded limit of 3"));
        }
        other => panic!("expected ResourceLimitExceeded, got {other:?}"),
    }
}

#[test]
fn test_max_depth_exceeded_error_names_path() {
    let temp = tempdir().unwrap();
    let nested_dir = temp.path().join("level1").join("level2").join("level3");
    fs::create_dir_all(&nested_dir).unwrap();
    fs::write(nested_dir.join("ch.html"), "<h1>Deep</h1>").unwrap();

    let opts = ConvertOptions::builder()
        .title("Book")
        .author("Author")
        .max_depth(2)
        .build()
        .unwrap();

    let mut report = Report::new();
    let err = scan_dir(temp.path(), &opts, &mut report).unwrap_err();
    match err {
        Error::MaxDepthExceeded { max_depth, path } => {
            assert_eq!(max_depth, 2);
            assert!(path.ends_with("level3") || path.to_string_lossy().contains("level3"));
        }
        other => panic!("expected MaxDepthExceeded, got {other:?}"),
    }
}

#[test]
fn test_deep_nesting_summary_warning_emitted_once() {
    let temp = tempdir().unwrap();
    let deep_dir = temp
        .path()
        .join("l1")
        .join("l2")
        .join("l3")
        .join("l4")
        .join("l5");
    fs::create_dir_all(&deep_dir).unwrap();
    fs::write(deep_dir.join("ch1.html"), "<h1>Chapter 1</h1>").unwrap();
    fs::write(deep_dir.join("ch2.html"), "<h1>Chapter 2</h1>").unwrap();

    let opts = ConvertOptions::builder()
        .title("Deep Nesting")
        .author("Author")
        .max_depth(32)
        .build()
        .unwrap();

    let mut report = Report::new();
    let tree = scan_dir(temp.path(), &opts, &mut report).unwrap();
    assert_eq!(tree.max_depth_seen, 5);

    let deep_warnings: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.kind == WarningKind::DeepNesting)
        .collect();
    assert_eq!(deep_warnings.len(), 1);
    assert!(deep_warnings[0].message.contains("depth 5"));
}

#[test]
fn test_dom_depth_cap_guard() {
    let mut raw_html = String::from("<html><body><h1>DOM Depth</h1>");
    for _ in 0..15 {
        raw_html.push_str("<div>");
    }
    raw_html.push_str("<p>Deep Hidden Text</p>");
    for _ in 0..15 {
        raw_html.push_str("</div>");
    }
    raw_html.push_str("</body></html>");

    let opts = SanitizeOptions {
        max_dom_depth: 4,
        ..Default::default()
    };
    let mut report = Report::new();
    let doc = sanitize_html(
        &raw_html,
        "dom_depth",
        Some(Path::new("dom_depth.html")),
        &opts,
        &mut report,
    );

    // Deep text should be truncated
    assert!(!doc.xhtml.contains("Deep Hidden Text"));
    // DomDepthCapHit warning should be present
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.kind == WarningKind::DomDepthCapHit)
    );
    // Document must remain valid XML
    let mut reader = quick_xml::reader::Reader::from_str(&doc.xhtml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => buf.clear(),
            Err(e) => panic!("malformed XML: {e}"),
        }
    }
}

#[test]
fn test_max_image_size_guard() {
    let temp = tempdir().unwrap();
    let image_bytes = vec![0u8; 1024]; // 1024 bytes
    let img_path = temp.path().join("big_pic.png");
    fs::write(&img_path, &image_bytes).unwrap();

    let html = r#"<html><body><h1>Image Test</h1><p><img src="big_pic.png" alt="Big Pic Alt" /></p></body></html>"#;
    let store = std::sync::Arc::new(std::sync::Mutex::new(wdconv::AssetStore::new()));

    let opts = SanitizeOptions {
        max_image_size: 512, // 512 bytes limit < 1024 bytes
        asset_store: Some(store),
        input_root: Some(temp.path().to_path_buf()),
        ..Default::default()
    };

    let mut report = Report::new();
    let doc = sanitize_html(
        html,
        "img_test",
        Some(&temp.path().join("doc.html")),
        &opts,
        &mut report,
    );

    // Image tag should be stripped/replaced with alt text
    assert!(!doc.xhtml.contains("<img"));
    assert!(doc.xhtml.contains("Big Pic Alt"));

    // Warning emitted
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.kind == WarningKind::OversizedAsset)
    );
}
