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

fn book(tag: &str) -> std::path::PathBuf {
    let d = tmpdir(tag);
    write(&d, "01_intro/01_welcome.md", "---\ntitle: Welcome\n---\n# Welcome\n\nSee [core](../02_core/01_core.md#c) and ![pic](pic.png).\n\n- a\n- b\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\nNote[^1].\n\n[^1]: n\n");
    write(&d, "01_intro/pic.png", png(1));
    write(&d, "02_core/01_core.md", "# Core {#c}\n\nText.\n");
    write(&d, "02_core/deep/page.html", "<html><head><title>Deep</title></head><body><h2 id=\"x\">Deep</h2><p>para <em>em</em></p></body></html>");
    d
}

fn opts(input: &std::path::Path, out: &std::path::Path) -> ConvertOptions {
    ConvertOptions { input: input.to_path_buf(), output: out.to_path_buf(), ..Default::default() }
}

#[test]
fn container_is_structurally_valid_and_deterministic() {
    set_epoch();
    let d = book("struct");
    let (a, b) = (d.join("out/a.epub"), d.join("out/b.epub"));
    let s = convert(&opts(&d, &a)).unwrap();
    assert_eq!((s.chapters, s.assets), (3, 1));
    convert(&opts(&d, &b)).unwrap();
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap(), "same input must give identical bytes");

    let bytes = std::fs::read(&a).unwrap();
    assert_eq!(&bytes[30..38], b"mimetype", "mimetype must be first, name at offset 30");
    assert_eq!(&bytes[38..58], b"application/epub+zip", "no extra field: content at offset 38");

    let mut z = zip::ZipArchive::new(std::fs::File::open(&a).unwrap()).unwrap();
    assert_eq!(z.by_index(0).unwrap().compression(), zip::CompressionMethod::Stored);
    let names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().to_string()).collect();
    let mut sorted_assets: Vec<&String> = names.iter().filter(|n| n.starts_with("OEBPS/images/")).collect();
    let before = sorted_assets.clone();
    sorted_assets.sort();
    assert_eq!(before, sorted_assets);

    // every XML part is well-formed
    for n in &names {
        if n.ends_with(".xhtml") || n.ends_with(".opf") || n.ends_with(".ncx") || n.ends_with(".xml") {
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
    z.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
    for n in names.iter().filter(|n| n.starts_with("OEBPS/") && *n != "OEBPS/content.opf") {
        let href = n.trim_start_matches("OEBPS/");
        assert!(opf.contains(&format!("href=\"{href}\"")), "{href} missing from manifest");
    }
    assert!(opf.contains("dcterms:modified\">2023-11-14T22:13:20Z<"), "SOURCE_DATE_EPOCH must drive dcterms:modified");
    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml").unwrap().read_to_string(&mut ch1).unwrap();
    assert!(ch1.contains("href=\"ch0002.xhtml#c\""), "cross-chapter link must be rewritten: {ch1}");
}

#[test]
fn hostile_input_is_neutralized_even_with_raw_allow() {
    set_epoch();
    let d = tmpdir("hostile");
    write(&d, "a.md", "---\ntitle: \"</title><script>alert(1)</script>\"\n---\n# T {#dup}\n\n## U {#dup}\n\n<script>alert(2)</script>\n\n<b>fine</b> and <img src=x onerror=alert(3)>\n\n[x](javascript:alert(4)) ![y](../../../../etc/passwd)\n\n<div onclick=\"x\">hi</div>\n\n[z](#nowhere)\n");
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
            let name = f.name().to_string();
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
                    Ok(quick_xml::events::Event::Start(e)) | Ok(quick_xml::events::Event::Empty(e)) => {
                        let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                        assert!(!["script", "style", "iframe", "object", "embed", "form"].contains(&tag.as_str()), "forbidden tag {tag}");
                        for attr in e.attributes() {
                            let a = attr.unwrap();
                            let key = String::from_utf8_lossy(a.key.as_ref()).to_string();
                            assert!(!key.starts_with("on"), "event handler attribute `{key}` found in {name}");
                        }
                    }
                    Ok(_) => {}
                    Err(e) => panic!("{name} not well formed: {e}"),
                }
            }
        }
    }
}
