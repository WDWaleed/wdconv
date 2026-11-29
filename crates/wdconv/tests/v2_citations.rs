mod v2_common;

use std::io::Read;
use v2_common::{tmpdir, write};
use wdconv::v2::{ConvertOptions, convert};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

fn opts(
    input: &std::path::Path,
    output: &std::path::Path,
    config: &std::path::Path,
    jobs: usize,
) -> ConvertOptions {
    ConvertOptions {
        input: input.to_path_buf(),
        output: output.to_path_buf(),
        config: Some(config.to_path_buf()),
        title: Some("Citations Test".into()),
        authors: vec!["Tester".into()],
        jobs: Some(jobs),
        ..Default::default()
    }
}

const SAMPLE_BIB: &str = r#"
@book{knuth1984,
  author = {Donald E. Knuth},
  title = {The TeXbook},
  year = {1984},
  publisher = {Addison-Wesley}
}

@article{lamport1994,
  author = {Leslie Lamport},
  title = {LaTeX: A Document Preparation System},
  journal = {Software Practice},
  year = {1994}
}
"#;

#[test]
fn author_date_suppressed_author_and_book_bibliography_across_writers() {
    set_epoch();
    let d = tmpdir("m21_book_bib");
    write(&d, "refs.bib", SAMPLE_BIB.as_bytes());
    write(
        &d,
        "wdconv.toml",
        b"[academic]\nbibliography = \"refs.bib\"\ncitation_style = \"chicago-author-date\"\nplacement = \"book\"\n",
    );
    write(
        &d,
        "01_ch1.md",
        "# Chapter One\n\nKnuth wrote the classic [@knuth1984], and Lamport [-@lamport1994] followed.\n",
    );
    write(
        &d,
        "02_ch2.md",
        "# Chapter Two\n\nBoth works [@knuth1984; @lamport1994] are foundational.\n",
    );

    let cfg = d.join("wdconv.toml");
    let out_dir = tmpdir("m21_book_bib_out");

    // 1. EPUB
    let epub_out = out_dir.join("book.epub");
    let sum = convert(&opts(&d, &epub_out, &cfg, 1)).unwrap();
    assert!(
        !sum.diagnostics
            .iter()
            .any(|diag| diag.code == "citation-unknown"),
        "unexpected unknown-citation diagnostics: {:?}",
        sum.diagnostics
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub_out).unwrap()).unwrap();
    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch1)
        .unwrap();
    assert!(ch1.contains("Knuth 1984"), "ch1: {ch1}");
    assert!(ch1.contains("(1994)"), "ch1 suppressed author: {ch1}");
    assert!(
        !ch1.contains("class=\"bibliography\""),
        "ch1 should not have chapter bib"
    );

    let mut bib_xhtml = String::new();
    z.by_name("OEBPS/text/bibliography.xhtml")
        .unwrap()
        .read_to_string(&mut bib_xhtml)
        .unwrap();
    assert!(bib_xhtml.contains("The Texbook"), "bib: {bib_xhtml}");
    assert!(
        bib_xhtml.contains("Latex: A Document Preparation System"),
        "bib: {bib_xhtml}"
    );
    // Alphabetical order: Knuth before Lamport.
    let knuth_pos = bib_xhtml.find("Knuth").unwrap();
    let lamport_pos = bib_xhtml.find("Lamport").unwrap();
    assert!(
        knuth_pos < lamport_pos,
        "expected Knuth sorted before Lamport"
    );

    let mut opf = String::new();
    z.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();
    assert!(opf.contains("id=\"bibliography\""), "{opf}");
    assert!(opf.contains("<itemref idref=\"bibliography\"/>"), "{opf}");

    // 2. Single-page HTML
    let html_out = out_dir.join("book.html");
    convert(&opts(&d, &html_out, &cfg, 1)).unwrap();
    let html = std::fs::read_to_string(&html_out).unwrap();
    assert!(html.contains("Knuth 1984"), "single html: {html}");
    assert!(
        html.contains("class=\"bibliography\""),
        "single html bib missing"
    );

    // 3. Docsite
    let site_out = out_dir.join("site");
    let mut site_opts = opts(&d, &site_out, &cfg, 1);
    site_opts.format = Some("docsite".into());
    convert(&site_opts).unwrap();
    let site_bib = std::fs::read_to_string(site_out.join("bibliography.html")).unwrap();
    assert!(site_bib.contains("The Texbook"), "docsite bib: {site_bib}");

    // 4. Typst
    let typ_out = out_dir.join("book.typ");
    convert(&opts(&d, &typ_out, &cfg, 1)).unwrap();
    let typ = std::fs::read_to_string(&typ_out).unwrap();
    assert!(typ.contains("Knuth 1984"), "typst: {typ}");
    assert!(
        typ.contains("= References"),
        "typst references heading missing"
    );
}

#[test]
fn disambiguation_and_unknown_key_diagnostics() {
    set_epoch();
    let d = tmpdir("m21_disambig");
    write(
        &d,
        "refs.bib",
        br#"
@book{smith2024a,
  author = {Alice Smith},
  title = {First Paper},
  year = {2024}
}

@book{smith2024b,
  author = {Alice Smith},
  title = {Second Paper},
  year = {2024}
}
"#,
    );
    write(
        &d,
        "wdconv.toml",
        b"[academic]\nbibliography = \"refs.bib\"\ncitation_style = \"apa\"\n",
    );
    write(
        &d,
        "01_ch1.md",
        "# Chapter\n\nCompare [@smith2024a] with [@smith2024b] and missing [@unknown2099].\n",
    );

    let cfg = d.join("wdconv.toml");
    let out = tmpdir("m21_disambig_out").join("book.epub");
    let sum = convert(&opts(&d, &out, &cfg, 1)).unwrap();

    assert!(
        sum.diagnostics
            .iter()
            .any(|diag| diag.code == "citation-unknown" && diag.message.contains("unknown2099")),
        "expected citation-unknown diagnostic, got: {:?}",
        sum.diagnostics
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch1)
        .unwrap();
    assert!(
        ch1.contains("2024a"),
        "expected 2024a disambiguation: {ch1}"
    );
    assert!(
        ch1.contains("2024b"),
        "expected 2024b disambiguation: {ch1}"
    );
    assert!(
        ch1.contains("[unknown2099]"),
        "expected fallback for unknown key: {ch1}"
    );
}

#[test]
fn per_chapter_bibliography_placement() {
    set_epoch();
    let d = tmpdir("m21_chapter_bib");
    write(&d, "refs.bib", SAMPLE_BIB.as_bytes());
    write(
        &d,
        "wdconv.toml",
        b"[academic]\nbibliography = \"refs.bib\"\nplacement = \"chapter\"\n",
    );
    write(
        &d,
        "01_ch1.md",
        "# Chapter One\n\nOnly Knuth [@knuth1984].\n",
    );
    write(
        &d,
        "02_ch2.md",
        "# Chapter Two\n\nOnly Lamport [@lamport1994].\n",
    );

    let cfg = d.join("wdconv.toml");
    let out_dir = tmpdir("m21_chapter_bib_out");
    let epub_out = out_dir.join("book.epub");
    convert(&opts(&d, &epub_out, &cfg, 1)).unwrap();

    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub_out).unwrap()).unwrap();
    assert!(
        z.by_name("OEBPS/text/bibliography.xhtml").is_err(),
        "book-level bibliography.xhtml must not exist when placement = chapter"
    );

    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch1)
        .unwrap();
    assert!(
        ch1.contains("The Texbook"),
        "ch1 should include Knuth bib: {ch1}"
    );
    assert!(
        !ch1.contains("Latex: A Document Preparation System"),
        "ch1 should not include Lamport bib: {ch1}"
    );

    let mut ch2 = String::new();
    z.by_name("OEBPS/text/ch0002.xhtml")
        .unwrap()
        .read_to_string(&mut ch2)
        .unwrap();
    assert!(
        ch2.contains("Latex: A Document Preparation System"),
        "ch2 should include Lamport bib: {ch2}"
    );
    assert!(
        !ch2.contains("The Texbook"),
        "ch2 should not include Knuth bib: {ch2}"
    );
}

#[test]
fn determinism_across_j1_and_jn() {
    set_epoch();
    let d = tmpdir("m21_det");
    write(&d, "refs.bib", SAMPLE_BIB.as_bytes());
    write(
        &d,
        "wdconv.toml",
        b"[academic]\nbibliography = \"refs.bib\"\nplacement = \"book\"\n",
    );
    write(&d, "01_ch1.md", "# One\n\nCite [@knuth1984].\n");
    write(&d, "02_ch2.md", "# Two\n\nCite [@lamport1994].\n");
    write(
        &d,
        "03_ch3.md",
        "# Three\n\nCite [@knuth1984; @lamport1994].\n",
    );

    let cfg = d.join("wdconv.toml");
    let out_dir = tmpdir("m21_det_out");

    let epub_j1 = out_dir.join("j1.epub");
    let epub_j4 = out_dir.join("j4.epub");
    convert(&opts(&d, &epub_j1, &cfg, 1)).unwrap();
    convert(&opts(&d, &epub_j4, &cfg, 4)).unwrap();
    assert_eq!(
        std::fs::read(&epub_j1).unwrap(),
        std::fs::read(&epub_j4).unwrap(),
        "EPUB output must be byte-identical between -j1 and -j4"
    );

    let typ_j1 = out_dir.join("j1.typ");
    let typ_j4 = out_dir.join("j4.typ");
    convert(&opts(&d, &typ_j1, &cfg, 1)).unwrap();
    convert(&opts(&d, &typ_j4, &cfg, 4)).unwrap();
    assert_eq!(
        std::fs::read(&typ_j1).unwrap(),
        std::fs::read(&typ_j4).unwrap(),
        "Typst output must be byte-identical between -j1 and -j4"
    );
}
