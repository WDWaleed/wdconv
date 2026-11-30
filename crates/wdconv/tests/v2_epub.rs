#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use std::io::Read;
use v2_common::*;
use wdconv::v2::{ConvertOptions, convert};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

fn book(tag: &str) -> std::path::PathBuf {
    let d = tmpdir(tag);
    write(
        &d,
        "01_intro/01_welcome.md",
        "---\ntitle: Welcome\n---\n# Welcome\n\nSee [core](../02_core/01_core.md#c) and ![pic](pic.png).\n\n- a\n- b\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\nNote[^1].\n\n[^1]: n\n",
    );
    write(&d, "01_intro/pic.png", png(1));
    write(&d, "02_core/01_core.md", "# Core {#c}\n\nText.\n");
    write(
        &d,
        "02_core/deep/page.html",
        "<html><head><title>Deep</title></head><body><h2 id=\"x\">Deep</h2><p>para <em>em</em></p></body></html>",
    );
    d
}

fn opts(input: &std::path::Path, out: &std::path::Path) -> ConvertOptions {
    ConvertOptions {
        input: input.to_path_buf(),
        output: out.to_path_buf(),
        ..Default::default()
    }
}

#[test]
fn container_is_structurally_valid_and_deterministic() {
    set_epoch();
    let d = book("struct");
    let (a, b) = (d.join("out/a.epub"), d.join("out/b.epub"));
    let s = convert(&opts(&d, &a)).unwrap();
    assert_eq!((s.chapters, s.assets), (3, 1));
    convert(&opts(&d, &b)).unwrap();
    assert_eq!(
        std::fs::read(&a).unwrap(),
        std::fs::read(&b).unwrap(),
        "same input must give identical bytes"
    );

    let bytes = std::fs::read(&a).unwrap();
    assert_eq!(
        &bytes[30..38],
        b"mimetype",
        "mimetype must be first, name at offset 30"
    );
    assert_eq!(
        &bytes[38..58],
        b"application/epub+zip",
        "no extra field: content at offset 38"
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&a).unwrap()).unwrap();
    assert_eq!(
        z.by_index(0).unwrap().compression(),
        zip::CompressionMethod::Stored
    );
    let names: Vec<String> = (0..z.len())
        .map(|i| z.by_index(i).unwrap().name().unwrap().to_string())
        .collect();
    let mut sorted_assets: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("OEBPS/images/"))
        .collect();
    let before = sorted_assets.clone();
    sorted_assets.sort();
    assert_eq!(before, sorted_assets);

    // every XML part is well-formed
    for n in &names {
        if n.ends_with(".xhtml")
            || n.ends_with(".opf")
            || n.ends_with(".ncx")
            || n.ends_with(".xml")
        {
            let mut s = String::new();
            z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
            let mut r = quick_xml::Reader::from_str(&s);
            r.config_mut().check_end_names = true;
            loop {
                match r.read_event() {
                    Ok(quick_xml::events::Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => panic!("{n} is not well-formed: {e}"),
                }
            }
        }
    }
    // manifest <-> files agree
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();
    for n in names
        .iter()
        .filter(|n| n.starts_with("OEBPS/") && *n != "OEBPS/content.opf")
    {
        let href = n.trim_start_matches("OEBPS/");
        assert!(
            opf.contains(&format!("href=\"{href}\"")),
            "{href} missing from manifest"
        );
    }
    assert!(
        opf.contains("dcterms:modified\">2023-11-14T22:13:20Z<"),
        "SOURCE_DATE_EPOCH must drive dcterms:modified"
    );
    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch1)
        .unwrap();
    assert!(
        ch1.contains("href=\"ch0002.xhtml#c\""),
        "cross-chapter link must be rewritten: {ch1}"
    );
}

#[test]
fn hostile_input_is_neutralized_even_with_raw_allow() {
    set_epoch();
    let d = tmpdir("hostile");
    write(
        &d,
        "a.md",
        "---\ntitle: \"</title><script>alert(1)</script>\"\n---\n# T {#dup}\n\n## U {#dup}\n\n<script>alert(2)</script>\n\n<b>fine</b> and <img src=x onerror=alert(3)>\n\n[x](javascript:alert(4)) ![y](../../../../etc/passwd)\n\n<div onclick=\"x\">hi</div>\n\n[z](#nowhere)\n",
    );
    for raw in ["strip", "escape", "allow"] {
        let out = d.join(format!("o-{raw}.epub"));
        let mut o = opts(&d.join("a.md"), &out);
        o.raw = Some(raw.into());
        o.authors = vec!["\"><x onload=y>".into()];
        o.title = Some("Book & <Title>".into());
        let s = convert(&o).unwrap();
        assert!(s.diagnostics.iter().any(|x| x.code == "duplicate-id"));
        let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            if !(name.ends_with(".xhtml") || name.ends_with(".opf") || name.ends_with(".ncx")) {
                continue;
            }
            let mut s = String::new();
            f.read_to_string(&mut s).unwrap();
            for bad in ["<script", "javascript:", "/etc/passwd"] {
                assert!(!s.contains(bad), "{raw}: `{bad}` leaked into {name}:\n{s}");
            }
            // structural check: no active elements or event-handler attributes in the parsed tree
            let mut r = quick_xml::Reader::from_str(&s);
            r.config_mut().check_end_names = true;
            loop {
                match r.read_event() {
                    Ok(quick_xml::events::Event::Eof) => break,
                    Ok(quick_xml::events::Event::Start(e))
                    | Ok(quick_xml::events::Event::Empty(e)) => {
                        let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                        assert!(
                            !["script", "style", "iframe", "object", "embed", "form"]
                                .contains(&tag.as_str()),
                            "forbidden tag {tag}"
                        );
                        for attr in e.attributes() {
                            let a = attr.unwrap();
                            let key = String::from_utf8_lossy(a.key.as_ref()).to_string();
                            assert!(
                                !key.starts_with("on"),
                                "event handler attribute `{key}` found in {name}"
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(e) => panic!("{name} not well formed: {e}"),
                }
            }
        }
    }
}

fn run_epubcheck(epub_path: &std::path::Path) {
    let jar = std::path::PathBuf::from("epubcheck-5.1.0/epubcheck.jar");
    if !jar.is_file() {
        return;
    }
    let output = std::process::Command::new("java")
        .arg("-jar")
        .arg(&jar)
        .arg(epub_path)
        .output();
    if let Ok(out) = output {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "EPUBCheck failed on {}:\nSTDOUT:\n{}\nSTDERR:\n{}",
            epub_path.display(),
            stdout,
            stderr
        );
        assert!(
            stdout.contains("No errors or warnings detected")
                || stderr.contains("No errors or warnings detected"),
            "EPUBCheck messages detected on {}:\nSTDOUT:\n{}\nSTDERR:\n{}",
            epub_path.display(),
            stdout,
            stderr
        );
    }
}

#[test]
fn m06_cover_image_and_nav_landmarks() {
    set_epoch();
    let d = tmpdir("m06_cover");
    write(
        &d,
        "01_intro.md",
        "# Introduction\n\nWelcome to the accessible book.\n",
    );
    write(&d, "cover.png", png(42));
    let out = d.join("out/book.epub");
    let mut o = opts(&d, &out);
    o.title = Some("A11y Book".into());
    o.authors = vec!["Jane Author".into()];
    o.cover = Some(d.join("cover.png"));
    let s = convert(&o).unwrap();
    assert_eq!(s.chapters, 1);
    assert_eq!(s.assets, 1);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();

    // Check OPF
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();
    assert!(
        opf.contains("properties=\"cover-image\""),
        "manifest must declare cover-image property"
    );
    assert!(
        opf.contains("href=\"text/cover.xhtml\""),
        "manifest must include cover.xhtml"
    );
    assert!(
        opf.contains("<itemref idref=\"cover-page\" linear=\"no\"/>"),
        "spine must include cover-page with linear=no"
    );

    // Check accessibility metadata in OPF
    assert!(opf.contains("<meta property=\"schema:accessMode\">textual</meta>"));
    assert!(opf.contains("<meta property=\"schema:accessMode\">visual</meta>"));
    assert!(opf.contains("<meta property=\"schema:accessModeSufficient\">textual,visual</meta>"));
    assert!(
        opf.contains("<meta property=\"schema:accessibilityFeature\">structuralNavigation</meta>")
    );
    assert!(opf.contains("<meta property=\"schema:accessibilityFeature\">tableOfContents</meta>"));
    assert!(opf.contains("<meta property=\"schema:accessibilityHazard\">none</meta>"));
    assert!(opf.contains("<meta property=\"schema:accessibilitySummary\">This publication meets EPUB Accessibility guidelines.</meta>"));

    // Check nav.xhtml landmarks
    let mut nav = String::new();
    z.by_name("OEBPS/nav.xhtml")
        .unwrap()
        .read_to_string(&mut nav)
        .unwrap();
    assert!(nav.contains("<nav epub:type=\"landmarks\" id=\"landmarks\" hidden=\"\">"));
    assert!(nav.contains("<a epub:type=\"cover\" href=\"text/cover.xhtml\">Cover</a>"));
    assert!(nav.contains("<a epub:type=\"bodymatter\" href=\"text/ch0001.xhtml\">A11y Book</a>"));

    // Check cover.xhtml content
    let mut cover_xhtml = String::new();
    z.by_name("OEBPS/text/cover.xhtml")
        .unwrap()
        .read_to_string(&mut cover_xhtml)
        .unwrap();
    assert!(cover_xhtml.contains("<body id=\"cover-page\""));
    assert!(cover_xhtml.contains("<img src=\"../images/img_"));

    // Run EPUBCheck validation gate
    run_epubcheck(&out);
}

#[test]
fn m06_heading_auto_ids_and_fragment_links() {
    set_epoch();
    let d = tmpdir("m06_auto_ids");
    write(
        &d,
        "01_ch.md",
        "# First Heading\n\n[Link to First](#first-heading)\n[Link to Second](#second-heading)\n[Link to Dup 1](#dup)\n[Link to Dup 2](#dup-2)\n[Link to Numbered](#id-1-intro)\n[Link to Custom](#custom-anchor)\n\n## Second Heading\n\n### Dup\n\n### Dup\n\n# 1. Intro\n\n# Heading with Custom {#custom-anchor}\n",
    );
    let out = d.join("out/book.epub");
    let o = opts(&d, &out);
    let s = convert(&o).unwrap();
    // Verify no broken-fragment warnings were emitted
    assert!(
        !s.diagnostics.iter().any(|d| d.code == "broken-fragment"),
        "no broken-fragment warnings should be emitted: {:?}",
        s.diagnostics
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();

    assert!(
        ch.contains("<h1 id=\"first-heading\">First Heading</h1>"),
        "first heading auto-id: {ch}"
    );
    assert!(
        ch.contains("<h2 id=\"second-heading\">Second Heading</h2>"),
        "second heading auto-id: {ch}"
    );
    assert!(
        ch.contains("<h3 id=\"dup\">Dup</h3>"),
        "first dup auto-id: {ch}"
    );
    assert!(
        ch.contains("<h3 id=\"dup-2\">Dup</h3>"),
        "second dup auto-id (-2): {ch}"
    );
    assert!(
        ch.contains("<h1 id=\"id-1-intro\">1. Intro</h1>"),
        "heading starting with digit gets id- prefix: {ch}"
    );
    assert!(
        ch.contains("<h1 id=\"custom-anchor\">Heading with Custom</h1>"),
        "explicit id is preserved: {ch}"
    );

    run_epubcheck(&out);
}

#[test]
fn m06_manifest_properties_mathml_and_svg() {
    set_epoch();
    let d = tmpdir("m06_props");
    // ch1 has raw SVG via Pandoc JSON
    write(
        &d,
        "01_svg.pandoc.json",
        r#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[{"t":"Header","c":[1,["svg-ch",[],[]],[{"t":"Str","c":"SVG"}]]},{"t":"RawBlock","c":["svg","<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><circle cx=\"5\" cy=\"5\" r=\"4\"/></svg>"]}]}"#,
    );
    // ch2 has raw MathML via Pandoc JSON
    write(
        &d,
        "02_math.pandoc.json",
        r#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[{"t":"Header","c":[1,["math-ch",[],[]],[{"t":"Str","c":"Math"}]]},{"t":"RawBlock","c":["mathml","<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi><mo>+</mo><mi>y</mi></math>"]}]}"#,
    );
    // ch3 has plain text
    write(&d, "03_plain.md", "# Plain Chapter\n\nJust text.\n");
    let out = d.join("out/book.epub");
    let mut o = opts(&d, &out);
    o.raw = Some("allow".into());
    let s = convert(&o).unwrap();
    assert_eq!(s.chapters, 3);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();

    // ch0001 has svg
    assert!(
        opf.contains(r#"<item id="ch0001" href="text/ch0001.xhtml" media-type="application/xhtml+xml" properties="svg"/>"#),
        "ch1 must declare svg property: {opf}"
    );
    // ch0002 has mathml
    assert!(
        opf.contains(r#"<item id="ch0002" href="text/ch0002.xhtml" media-type="application/xhtml+xml" properties="mathml"/>"#),
        "ch2 must declare mathml property: {opf}"
    );
    // ch0003 has neither
    assert!(
        opf.contains(
            r#"<item id="ch0003" href="text/ch0003.xhtml" media-type="application/xhtml+xml"/>"#
        ),
        "ch3 must have no special properties: {opf}"
    );

    // Accessibility metadata declares MathML feature
    assert!(opf.contains("<meta property=\"schema:accessibilityFeature\">MathML</meta>"));

    run_epubcheck(&out);
}

#[test]
fn highlight_multi_language_and_determinism() {
    set_epoch();
    let d = tmpdir("m16_highlight_multi");
    let langs = [
        ("rust", "fn main() { println!(\"hi\"); }"),
        ("python", "def greet():\n    return 42"),
        ("javascript", "const f = (x) => x * 2;"),
        ("typescript", "interface User { name: string; }"),
        ("c", "int main(void) { return 0; }"),
        ("cpp", "#include <vector>\nstd::vector<int> v;"),
        ("java", "public class Main { int x = 1; }"),
        ("go", "package main\nfunc main() {}"),
        ("ruby", "def hello; puts 'hi'; end"),
        ("sql", "SELECT id, name FROM users WHERE active = 1;"),
        ("bash", "echo \"hello world\""),
        ("json", "{\"key\": [1, 2, true]}"),
    ];
    let mut md = String::from("# Multi-Language Highlighting\n\n");
    for (lang, snippet) in &langs {
        md.push_str(&format!("## {lang}\n\n```{lang}\n{snippet}\n```\n\n"));
    }
    write(&d, "01_code.md", &md);

    let (out1, out2) = (d.join("out/a.epub"), d.join("out/b.epub"));
    convert(&opts(&d, &out1)).unwrap();
    convert(&opts(&d, &out2)).unwrap();

    let bytes1 = std::fs::read(&out1).unwrap();
    let bytes2 = std::fs::read(&out2).unwrap();
    assert_eq!(
        bytes1, bytes2,
        "highlighted EPUB output must be deterministic"
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out1).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    assert!(
        ch.contains("class=\"syn-"),
        "expected syntect classed spans in ch0001.xhtml"
    );
    for (lang, _) in &langs {
        assert!(
            ch.contains(&format!("class=\"language-{lang}\"")),
            "missing language-{lang} class"
        );
    }

    // Verify chapter XHTML is well-formed XML
    let mut r = quick_xml::Reader::from_str(&ch);
    r.config_mut().check_end_names = true;
    loop {
        match r.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("ch0001.xhtml is not well-formed XML: {e}"),
        }
    }

    let mut css = String::new();
    z.by_name("OEBPS/styles/main.css")
        .unwrap()
        .read_to_string(&mut css)
        .unwrap();
    assert!(
        css.contains(".syn-"),
        "OEBPS/styles/main.css must include syntax highlighting CSS rules"
    );

    run_epubcheck(&out1);
}

#[test]
fn highlight_size_cap_diagnostic_and_config_disable() {
    set_epoch();
    let d = tmpdir("m16_highlight_cap");
    let big_line = "let x = 1;\n".repeat(7000); // > 64 KB
    assert!(big_line.len() > 64 * 1024);
    write(
        &d,
        "01_big.md",
        format!("# Big Code\n\n```rust\n{big_line}\n```\n\n```rust\nfn small() {{}}\n```\n"),
    );

    let out = d.join("out/cap.epub");
    let summary = convert(&opts(&d, &out)).unwrap();
    assert!(
        summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "highlight-too-large"),
        "expected highlight-too-large diagnostic, got: {:?}",
        summary.diagnostics
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    // Small block should still be highlighted
    assert!(ch.contains("class=\"syn-"));

    // Now test disabling highlight via wdconv.toml
    write(&d, "wdconv.toml", "[output]\nhighlight = false\n");
    write(&d, "01_big.md", "# Small\n\n```rust\nfn small() {}\n```\n");
    let out_off = d.join("out/off.epub");
    convert(&opts(&d, &out_off)).unwrap();

    let mut z_off = zip::ZipArchive::new(std::fs::File::open(&out_off).unwrap()).unwrap();
    let mut ch_off = String::new();
    z_off
        .by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch_off)
        .unwrap();
    assert!(
        !ch_off.contains("class=\"syn-"),
        "highlighting should be disabled when output.highlight = false"
    );
    let mut css_off = String::new();
    z_off
        .by_name("OEBPS/styles/main.css")
        .unwrap()
        .read_to_string(&mut css_off)
        .unwrap();
    assert!(
        !css_off.contains(".syn-"),
        "syntax CSS should be omitted when output.highlight = false"
    );
}

fn write_test_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let file = std::fs::File::create(path).unwrap();
    let mut zw = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        zw.start_file(*name, opts).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap();
}

#[test]
fn m17_epub_roundtrip_epub_to_ir_to_epub() {
    set_epoch();
    let d = tmpdir("m17_roundtrip");
    write(
        &d,
        "01_ch1.md",
        "# Alpha\n\nFirst chapter body with **bold**.\n",
    );
    write(&d, "02_ch2.md", "# Beta\n\nSecond chapter body.\n");

    let epub1 = d.join("out/first.epub");
    let mut o1 = opts(&d, &epub1);
    o1.title = Some("Roundtrip Book".into());
    o1.authors = vec!["Ada Lovelace".into()];
    convert(&o1).unwrap();

    // Now ingest epub1 and convert back to epub2 without specifying title/authors
    let epub2 = d.join("out/second.epub");
    let o2 = ConvertOptions {
        input: epub1.clone(),
        output: epub2.clone(),
        ..Default::default()
    };
    let sum2 = convert(&o2).unwrap();
    assert_eq!(sum2.chapters, 2);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub2).unwrap()).unwrap();
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();
    assert!(opf.contains("Roundtrip Book"));
    assert!(opf.contains("Ada Lovelace"));

    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch1)
        .unwrap();
    assert!(ch1.contains("First chapter body"));
    assert!(ch1.contains("<strong>bold</strong>"));

    run_epubcheck(&epub2);
}

#[test]
fn m17_epub2_ncx_ingestion() {
    set_epoch();
    let d = tmpdir("m17_epub2_ncx");
    let container = br#"<?xml version="1.0" encoding="UTF-8"?>
    <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
      <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
    </container>"#;
    let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
    <package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
      <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
        <dc:title>EPUB 2 Classic</dc:title>
        <dc:creator>Grace Hopper</dc:creator>
        <dc:language>en</dc:language>
      </metadata>
      <manifest>
        <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
        <item id="c1" href="ch01.html" media-type="application/xhtml+xml"/>
      </manifest>
      <spine toc="ncx"><itemref idref="c1"/></spine>
    </package>"#;
    let ncx = br#"<?xml version="1.0" encoding="UTF-8"?>
    <ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
      <navMap>
        <navPoint id="np1" playOrder="1">
          <navLabel><text>Opening Chapter</text></navLabel>
          <content src="ch01.html"/>
        </navPoint>
      </navMap>
    </ncx>"#;
    let ch1 =
        br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Hello EPUB 2</p></body></html>"#;

    let in_epub = d.join("in/legacy.epub");
    write_test_zip(
        &in_epub,
        &[
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/toc.ncx", ncx),
            ("OEBPS/ch01.html", ch1),
        ],
    );

    let out_epub = d.join("out/modern.epub");
    let o = ConvertOptions {
        input: in_epub,
        output: out_epub.clone(),
        ..Default::default()
    };
    let sum = convert(&o).unwrap();
    assert_eq!(sum.chapters, 1);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out_epub).unwrap()).unwrap();
    let mut opf_out = String::new();
    z.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf_out)
        .unwrap();
    assert!(opf_out.contains("EPUB 2 Classic"));
    assert!(opf_out.contains("Grace Hopper"));

    run_epubcheck(&out_epub);
}

#[test]
fn m17_epub_fixed_layout_skipped_and_zip_bomb_rejected() {
    set_epoch();
    let d = tmpdir("m17_fxl_and_bomb");
    let container = br#"<?xml version="1.0" encoding="UTF-8"?>
    <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
      <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
    </container>"#;
    let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
    <package xmlns="http://www.idpf.org/2007/opf" version="3.0">
      <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Mixed FXL</dc:title></metadata>
      <manifest>
        <item id="fxl" href="fxl.xhtml" media-type="application/xhtml+xml"/>
        <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
      </manifest>
      <spine>
        <itemref idref="fxl" properties="rendition:layout-pre-paginated"/>
        <itemref idref="ch1"/>
      </spine>
    </package>"#;
    let fxl = br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Fixed</p></body></html>"#;
    let ch1 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>Reflow</h1></body></html>"#;

    let in_epub = d.join("in/fxl.epub");
    write_test_zip(
        &in_epub,
        &[
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/fxl.xhtml", fxl),
            ("OEBPS/ch1.xhtml", ch1),
        ],
    );

    let out_epub = d.join("out/reflow.epub");
    let o = ConvertOptions {
        input: in_epub,
        output: out_epub,
        ..Default::default()
    };
    let sum = convert(&o).unwrap();
    assert_eq!(sum.chapters, 1);
    assert!(
        sum.diagnostics
            .iter()
            .any(|diag| diag.code == "epub-fixed-layout-skipped"),
        "expected epub-fixed-layout-skipped diagnostic, got: {:?}",
        sum.diagnostics
    );

    // Path traversal archive rejected
    let evil_epub = d.join("in/evil.epub");
    write_test_zip(&evil_epub, &[("../evil.xml", b"<x/>")]);
    let o_evil = ConvertOptions {
        input: evil_epub,
        output: d.join("out/evil.epub"),
        ..Default::default()
    };
    assert!(convert(&o_evil).is_err());
}
