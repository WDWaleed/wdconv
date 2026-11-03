use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use tempfile::tempdir;
use wdconv::{ConvertOptions, SectionPages, convert_dir};
use zip::ZipArchive;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("fixtures")
        .join(name)
}

fn test_options(title: &str) -> ConvertOptions {
    ConvertOptions::builder()
        .title(title)
        .author("Test Author")
        .language("en")
        .section_pages(SectionPages::All)
        .build()
        .unwrap()
}

fn assert_well_formed_xml(xml: &str, context: &str) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = true;

    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                panic!("XML parsing failure in {context}: {e}\nXML snippet:\n{xml}");
            }
        }
    }
}

fn verify_epub_archive(epub_path: &Path) {
    let file = fs::File::open(epub_path).expect("failed to open generated EPUB");
    let mut archive = ZipArchive::new(file).expect("failed to parse ZIP archive");

    assert!(
        archive.len() >= 4,
        "archive should contain at least mimetype, container, opf, and nav"
    );

    // 1. mimetype check: FIRST entry, stored, exact bytes, no extra field
    {
        let first = archive.by_index(0).expect("mimetype entry missing");
        assert_eq!(first.name(), "mimetype");
        assert_eq!(first.compression(), zip::CompressionMethod::Stored);
        assert_eq!(first.extra_data().map(|d| d.len()).unwrap_or(0), 0);
    }

    // Read full files map
    let mut manifest_items = HashMap::new(); // id -> href
    let mut spine_idrefs = Vec::new();
    let mut xhtml_files = Vec::new();

    // Read content.opf
    {
        let mut opf_file = archive
            .by_name("OEBPS/content.opf")
            .expect("content.opf missing");
        let mut opf_str = String::new();
        opf_file
            .read_to_string(&mut opf_str)
            .expect("read content.opf");
        assert_well_formed_xml(&opf_str, "content.opf");

        let mut reader = Reader::from_str(&opf_str);
        reader.config_mut().check_end_names = true;

        loop {
            match reader.read_event() {
                Ok(Event::Eof) => break,
                Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e)) => {
                    let name = e.name();
                    if name.as_ref() == b"item" {
                        let mut id = None;
                        let mut href = None;
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"id" {
                                id = Some(String::from_utf8_lossy(&attr.value).to_string());
                            } else if attr.key.as_ref() == b"href" {
                                href = Some(String::from_utf8_lossy(&attr.value).to_string());
                            }
                        }
                        if let (Some(i), Some(h)) = (id, href) {
                            manifest_items.insert(i, h);
                        }
                    } else if name.as_ref() == b"itemref" {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"idref" {
                                spine_idrefs.push(String::from_utf8_lossy(&attr.value).to_string());
                            }
                        }
                    }
                }
                Ok(_) => {}
                Err(err) => panic!("error reading opf: {err}"),
            }
        }
    }

    // Verify all spine idrefs exist in manifest
    assert!(!spine_idrefs.is_empty(), "spine must not be empty");
    for idref in &spine_idrefs {
        assert!(
            manifest_items.contains_key(idref),
            "spine itemref '{idref}' not found in manifest"
        );
    }

    // Collect all entry names
    let mut entry_names = HashSet::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).unwrap();
        entry_names.insert(entry.name().to_string());
        if entry.name().ends_with(".xhtml") {
            xhtml_files.push(entry.name().to_string());
        }
    }

    // Verify every manifest href exists in the archive (relative to OEBPS/)
    for (id, href) in &manifest_items {
        let zip_path = format!("OEBPS/{href}");
        assert!(
            entry_names.contains(&zip_path),
            "manifest item '{id}' href '{href}' not found at '{zip_path}' in archive"
        );
    }

    // Verify container.xml
    {
        let mut container_file = archive
            .by_name("META-INF/container.xml")
            .expect("container.xml missing");
        let mut container_str = String::new();
        container_file
            .read_to_string(&mut container_str)
            .expect("read container.xml");
        assert_well_formed_xml(&container_str, "container.xml");
    }

    // Verify all XHTML documents in archive parse as well-formed XML
    assert!(
        !xhtml_files.is_empty(),
        "archive should contain xhtml files"
    );
    for xhtml_path in xhtml_files {
        let mut file = archive.by_name(&xhtml_path).unwrap();
        let mut content = String::new();
        file.read_to_string(&mut content).unwrap();
        assert_well_formed_xml(&content, &xhtml_path);
    }

    // Verify toc.ncx
    {
        let mut ncx_file = archive.by_name("OEBPS/toc.ncx").expect("toc.ncx missing");
        let mut ncx_str = String::new();
        ncx_file.read_to_string(&mut ncx_str).expect("read toc.ncx");
        assert_well_formed_xml(&ncx_str, "toc.ncx");
    }
}

#[test]
fn test_fixture_flat_conversion() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("flat.epub");

    let opts = test_options("Flat Book");
    let report = convert_dir(fixture_path("flat"), &out, &opts).expect("convert flat fixture");

    assert_eq!(report.chapters, 10);
    assert_eq!(report.sections, 0);
    assert!(out.exists());

    verify_epub_archive(&out);
}

#[test]
fn test_fixture_volumes_conversion() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("volumes.epub");

    let opts = test_options("Volumes Book");
    let report =
        convert_dir(fixture_path("volumes"), &out, &opts).expect("convert volumes fixture");

    assert_eq!(report.chapters, 3);
    assert_eq!(report.sections, 2);
    assert!(out.exists());

    verify_epub_archive(&out);
}

#[test]
fn test_fixture_nested_conversion() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("nested.epub");

    let opts = test_options("Nested Book");
    let report = convert_dir(fixture_path("nested"), &out, &opts).expect("convert nested fixture");

    assert_eq!(report.chapters, 6);
    assert_eq!(report.sections, 4);
    assert!(out.exists());

    verify_epub_archive(&out);
}

#[test]
fn test_fixture_mixed_conversion() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("mixed.epub");

    let opts = test_options("Mixed Book");
    let report = convert_dir(fixture_path("mixed"), &out, &opts).expect("convert mixed fixture");

    assert_eq!(report.chapters, 4);
    assert_eq!(report.sections, 2);
    assert!(out.exists());

    verify_epub_archive(&out);
}

#[test]
fn test_reproducible_build_determinism() {
    let dir = tempdir().unwrap();
    let out1 = dir.path().join("build1.epub");
    let out2 = dir.path().join("build2.epub");

    let fixed_time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let fixed_id = "urn:uuid:12345678-1234-5678-1234-567812345678";

    let opts = ConvertOptions::builder()
        .title("Deterministic Book")
        .author("Reproducible Author")
        .language("en")
        .modified(fixed_time)
        .identifier(fixed_id)
        .build()
        .unwrap();

    convert_dir(fixture_path("volumes"), &out1, &opts).expect("build 1");
    convert_dir(fixture_path("volumes"), &out2, &opts).expect("build 2");

    let bytes1 = fs::read(&out1).expect("read build 1");
    let bytes2 = fs::read(&out2).expect("read build 2");

    assert_eq!(
        bytes1, bytes2,
        "two builds with identical inputs, timestamp, and identifier must be byte-identical"
    );
}

#[test]
fn test_overwrite_protection() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("existing.epub");

    fs::write(&out, b"pre-existing content").unwrap();

    let opts = test_options("Fail Book");
    let err = convert_dir(fixture_path("flat"), &out, &opts).unwrap_err();
    assert!(err.to_string().contains("already exists"));

    // With overwrite enabled, it should succeed
    let mut force_opts = opts.clone();
    force_opts.overwrite = true;
    let report = convert_dir(fixture_path("flat"), &out, &force_opts).unwrap();
    assert_eq!(report.chapters, 10);
}

#[test]
fn test_fixture_images_conversion() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("images.epub");

    let opts = test_options("Images Book");
    let report = convert_dir(fixture_path("images"), &out, &opts).expect("convert images fixture");

    assert_eq!(report.chapters, 2);
    // rust_logo.png and photo.jpg stored; logo_copy.png deduplicated!
    assert_eq!(report.assets, 2);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.kind == wdconv::WarningKind::MissingAsset)
    );

    verify_epub_archive(&out);

    // Inspect archive contents
    let file = fs::File::open(&out).unwrap();
    let mut archive = ZipArchive::new(file).unwrap();

    let mut ch1_content = String::new();
    archive
        .by_name("OEBPS/text/0001_ch-1.xhtml")
        .expect("ch1 exists")
        .read_to_string(&mut ch1_content)
        .unwrap();

    let mut ch2_content = String::new();
    archive
        .by_name("OEBPS/text/0002_ch-2.xhtml")
        .expect("ch2 exists")
        .read_to_string(&mut ch2_content)
        .unwrap();

    // Verify rewritten image sources in chapter 1
    assert!(ch1_content.contains("src=\"../images/"));
    assert!(ch1_content.contains("alt=\"Rust Logo\""));
    assert!(ch1_content.contains("alt=\"A photo\""));

    // Verify deduplication in chapter 2: both rust_logo and logo_copy point to identical hash path
    assert!(ch2_content.contains("alt=\"Rust Logo Again\""));
    assert!(ch2_content.contains("alt=\"Duplicate Logo\""));

    // Extract the hash path used for Rust Logo
    let logo_src_start = ch1_content.find("src=\"../images/").unwrap();
    let logo_src = &ch1_content[logo_src_start..logo_src_start + 35];
    // Both logo occurrences in ch2 must point to the same deduplicated hash path
    assert!(ch2_content.contains(logo_src));

    // Missing image was replaced by alt text and has no img tag
    assert!(!ch2_content.contains("nonexistent.png"));
    assert!(ch2_content.contains("Missing Drawing"));
}

#[test]
fn test_fixture_broken_links_conversion() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("broken_links.epub");

    let opts = test_options("Broken Links Book");
    let report = convert_dir(fixture_path("broken_links"), &out, &opts)
        .expect("convert broken_links fixture");

    assert_eq!(report.chapters, 2);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.kind == wdconv::WarningKind::BrokenInternalLink)
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.kind == wdconv::WarningKind::DisallowedScheme)
    );

    verify_epub_archive(&out);

    let file = fs::File::open(&out).unwrap();
    let mut archive = ZipArchive::new(file).unwrap();

    let mut ch1_content = String::new();
    archive
        .by_name("OEBPS/text/0001_ch-1.xhtml")
        .expect("ch1 exists")
        .read_to_string(&mut ch1_content)
        .unwrap();

    // Valid cross-chapter link rewritten to chapter 2 filename
    assert!(ch1_content.contains("href=\"0002_ch-2.xhtml#anchor-one\""));
    assert!(ch1_content.contains("valid cross-chapter link"));

    // Fragment link preserved
    assert!(ch1_content.contains("href=\"#local\""));

    // External link preserved
    assert!(ch1_content.contains("href=\"https://example.com/docs\""));

    // Broken and disallowed links unwrapped: text preserved, dangerous hrefs removed
    assert!(!ch1_content.contains("missing_file.html"));
    assert!(ch1_content.contains("broken link to nowhere"));

    assert!(!ch1_content.contains("outside.html"));
    assert!(ch1_content.contains("escaping root link"));

    assert!(!ch1_content.contains("javascript:"));
    assert!(!ch1_content.contains("alert("));
    assert!(ch1_content.contains("malicious javascript link"));

    assert!(!ch1_content.contains("data:text/html"));
    assert!(ch1_content.contains("data URI link"));

    assert!(!ch1_content.contains("document.pdf"));
    assert!(ch1_content.contains("non-HTML resource link"));
}
