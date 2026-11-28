#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use std::io::Read;
use v2_common::*;
use wdconv::v2::{convert, ConvertOptions};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

fn opts(input: &std::path::Path, out: &std::path::Path) -> ConvertOptions {
    ConvertOptions {
        input: input.to_path_buf(),
        output: out.to_path_buf(),
        ..Default::default()
    }
}

fn read_zip_str(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> String {
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn assert_all_xml_well_formed(path: &std::path::Path) {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let names: Vec<String> = (0..z.len())
        .map(|i| z.by_index(i).unwrap().name().to_string())
        .collect();
    for n in names {
        if n.ends_with(".xml") || n.ends_with(".rels") {
            let s = read_zip_str(&mut z, &n);
            let mut r = quick_xml::Reader::from_str(&s);
            r.config_mut().check_end_names = true;
            loop {
                match r.read_event() {
                    Ok(quick_xml::events::Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => panic!("{n} is not well-formed XML: {e}"),
                }
            }
        }
    }
}

#[test]
fn docx_01_headings_and_02_inline_formatting() {
    set_epoch();
    let d = tmpdir("docx_headings_inline");
    write(
        &d,
        "01.md",
        "# H1\n## H2\n### H3\n#### H4\n##### H5\n###### H6\n\n\
         Text with **bold**, *italic*, ~~strike~~, `code`, H~2~O, x^2^.\n",
    );
    let out = d.join("out/book.docx");
    convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    for lvl in 1..=6 {
        assert!(doc.contains(&format!("w:val=\"Heading{lvl}\"")), "missing Heading{lvl}");
    }
    assert!(doc.contains("<w:b/>"));
    assert!(doc.contains("<w:i/>"));
    assert!(doc.contains("<w:strike/>"));
    assert!(doc.contains("<w:rStyle w:val=\"CodeChar\"/>"));
    assert!(doc.contains("<w:vertAlign w:val=\"subscript\"/>"));
    assert!(doc.contains("<w:vertAlign w:val=\"superscript\"/>"));
}

#[test]
fn docx_03_code_blocks_and_xml_escaping() {
    set_epoch();
    let d = tmpdir("docx_code");
    write(
        &d,
        "01.md",
        "```rust\nfn main() { let a = 1 < 2 && 3 > 0; }\n```\n",
    );
    let out = d.join("out/book.docx");
    convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    assert!(doc.contains("w:val=\"CodeBlock\""));
    assert!(doc.contains("&lt;"));
    assert!(doc.contains("&amp;&amp;"));
    assert!(doc.contains("&gt;"));
}

#[test]
fn docx_04_lists_and_numbering_xml() {
    set_epoch();
    let d = tmpdir("docx_lists");
    write(
        &d,
        "01.md",
        "- bullet 1\n  - nested bullet\n- bullet 2\n\n1. first\n2. second\n\nBreak.\n\n5. custom start\n\n- [x] done\n- [ ] todo\n",
    );
    let out = d.join("out/book.docx");
    convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    let num = read_zip_str(&mut z, "word/numbering.xml");
    assert!(doc.contains("<w:numPr>"));
    assert!(doc.contains("<w:numId w:val=\"1\"/>"));
    assert!(doc.contains("<w:numId w:val=\"2\"/>"));
    assert!(num.contains("<w:numFmt w:val=\"bullet\"/>"));
    assert!(num.contains("<w:numFmt w:val=\"decimal\"/>"));
    assert!(num.contains("<w:startOverride w:val=\"5\"/>"));
    assert!(doc.contains('\u{2611}'));
    assert!(doc.contains('\u{2610}'));
}

#[test]
fn docx_05_tables_with_headers_and_alignment() {
    set_epoch();
    let d = tmpdir("docx_tables");
    write(
        &d,
        "01.md",
        "| Left | Center | Right |\n|:-----|:------:|------:|\n| A | B | C |\n",
    );
    let out = d.join("out/book.docx");
    convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    assert!(doc.contains("<w:tbl>"));
    assert!(doc.contains("<w:tblHeader/>"));
    assert!(doc.contains("<w:tc>"));
    assert!(doc.contains("<w:jc w:val=\"center\"/>"));
    assert!(doc.contains("<w:jc w:val=\"right\"/>"));
}

#[test]
fn docx_06_footnotes() {
    set_epoch();
    let d = tmpdir("docx_footnotes");
    write(
        &d,
        "01.md",
        "Body with footnote[^1].\n\n[^1]: Footnote *body* text.\n",
    );
    let out = d.join("out/book.docx");
    convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    let fns = read_zip_str(&mut z, "word/footnotes.xml");
    let rels = read_zip_str(&mut z, "word/_rels/document.xml.rels");
    let ct = read_zip_str(&mut z, "[Content_Types].xml");
    assert!(doc.contains("<w:footnoteReference w:id=\"1\"/>"));
    assert!(fns.contains("<w:footnote w:id=\"1\">"));
    assert!(fns.contains("Footnote "));
    assert!(rels.contains("footnotes.xml"));
    assert!(ct.contains("/word/footnotes.xml"));
}

#[test]
fn docx_07_omml_math_inline_and_display() {
    set_epoch();
    let d = tmpdir("docx_math");
    write(
        &d,
        "01.md",
        "Inline $\\frac{a}{b}$ and display:\n\n$$x^2 + y^2 = z^2$$\n",
    );
    let out = d.join("out/book.docx");
    convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    assert!(doc.contains("<m:oMath "));
    assert!(doc.contains("<m:oMathPara "));
    assert!(doc.contains("<m:f>"));
    assert!(doc.contains("<m:sSup>"));
}

#[test]
fn docx_08_embedded_images_and_media_rels() {
    set_epoch();
    let d = tmpdir("docx_images");
    write(&d, "pic.png", png(1));
    write(&d, "01.md", "Look at ![Sample Alt](pic.png \"Pic Title\").\n");
    let out = d.join("out/book.docx");
    let summary = convert(&opts(&d, &out)).unwrap();
    assert_eq!(summary.assets, 1);
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    let rels = read_zip_str(&mut z, "word/_rels/document.xml.rels");
    let ct = read_zip_str(&mut z, "[Content_Types].xml");
    assert!(doc.contains("<w:drawing>"));
    assert!(doc.contains("Sample Alt"));
    assert!(rels.contains("media/img_"));
    assert!(ct.contains("Extension=\"png\""));

    let has_media = (0..z.len())
        .any(|i| z.by_index(i).unwrap().name().starts_with("word/media/img_"));
    assert!(has_media, "expected word/media/img_* entry");
}

#[test]
fn docx_09_hyperlinks_external_and_anchor() {
    set_epoch();
    let d = tmpdir("docx_links");
    write(
        &d,
        "01.md",
        "[External](https://example.com) and [Internal](#sec).\n",
    );
    let out = d.join("out/book.docx");
    convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    let rels = read_zip_str(&mut z, "word/_rels/document.xml.rels");
    assert!(doc.contains("<w:hyperlink r:id=\""));
    assert!(doc.contains("<w:hyperlink w:anchor=\"sec\">"));
    assert!(rels.contains("https://example.com"));
    assert!(rels.contains("TargetMode=\"External\""));
}

#[test]
fn docx_10_hostile_input_and_url_neutralization() {
    set_epoch();
    let d = tmpdir("docx_hostile");
    write(
        &d,
        "01.md",
        "<script>alert(1)</script>\n\n\
         [Bad](javascript:alert(1)) and ![BadImg](data:text/html,<script>1</script>).\n\n\
         XML chars: & < > \" '\n",
    );
    let out = d.join("out/book.docx");
    let _summary = convert(&opts(&d, &out)).unwrap();
    assert_all_xml_well_formed(&out);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    let rels = read_zip_str(&mut z, "word/_rels/document.xml.rels");
    assert!(!doc.contains("<script>"));
    assert!(!rels.contains("javascript:"));
    assert!(!rels.contains("data:"));
}

#[test]
fn docx_10b_writer_strips_unsafe_ir_urls() {
    use std::io::Cursor;
    use std::path::PathBuf;
    use wdconv_assets::AssetStore;
    use wdconv_core::{ChapterEntry, Metadata, Report};
    use wdconv_ir::{Atom, ChapterMeta, Event, ReadOutput, Tag, TagKind};
    use wdconv_writers::{write_docx, BookPlan, ChapterProvider, DocxOptions};

    struct HostileIrProvider;
    impl ChapterProvider for HostileIrProvider {
        fn with_chapter(
            &self,
            _entry: &ChapterEntry,
            f: &mut dyn FnMut(ReadOutput<'_>) -> wdconv_core::Result<()>,
        ) -> wdconv_core::Result<()> {
            let events = [
                Ok(Event::Start(Tag::Paragraph)),
                Ok(Event::Start(Tag::Link {
                    url: "javascript:alert(1)",
                    title: "",
                    attr: None,
                })),
                Ok(Event::Atom(Atom::Text("bad"))),
                Ok(Event::End(TagKind::Link)),
                Ok(Event::Start(Tag::Image {
                    url: "data:text/html,<script>1</script>",
                    title: "",
                    attr: None,
                })),
                Ok(Event::Atom(Atom::Text("alt"))),
                Ok(Event::End(TagKind::Image)),
                Ok(Event::End(TagKind::Paragraph)),
            ];
            f(ReadOutput {
                meta: ChapterMeta::default(),
                events: Box::new(events.into_iter()),
            })
        }
    }

    let plan = BookPlan {
        meta: Metadata::default(),
        chapters: vec![ChapterEntry {
            source: PathBuf::from("hostile.md"),
            dirs: vec![],
            stem: "hostile".into(),
            index: 0,
            byte_range: None,
        }],
    };
    let report = Report::new();
    let mut buf = Cursor::new(Vec::new());
    write_docx(
        &HostileIrProvider,
        &plan,
        &AssetStore::new(),
        &DocxOptions::default(),
        &report,
        &mut buf,
    )
    .unwrap();
    let diags = report.into_diagnostics();
    assert!(diags.iter().any(|d| d.code == "unsafe-link-stripped"));
    assert!(diags.iter().any(|d| d.code == "unsafe-image-url"));
}

#[test]
fn docx_11_determinism_and_multi_chapter() {
    set_epoch();
    let d = tmpdir("docx_det");
    write(&d, "01.md", "# Chapter One\n\nAlpha.\n");
    write(&d, "02.md", "# Chapter Two\n\nBeta.\n");
    let (a, b) = (d.join("out/a.docx"), d.join("out/b.docx"));
    convert(&opts(&d, &a)).unwrap();
    convert(&opts(&d, &b)).unwrap();
    assert_eq!(
        std::fs::read(&a).unwrap(),
        std::fs::read(&b).unwrap(),
        "DOCX output must be byte-deterministic across runs"
    );
    let mut z = zip::ZipArchive::new(std::fs::File::open(&a).unwrap()).unwrap();
    let doc = read_zip_str(&mut z, "word/document.xml");
    assert!(doc.contains("<w:br w:type=\"page\"/>"));
}
