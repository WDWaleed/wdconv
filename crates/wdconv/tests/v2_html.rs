#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use scraper::{Html, Selector};
use std::path::{Path, PathBuf};
use v2_common::*;
use wdconv::v2::{ConvertOptions, convert};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

fn fixture_book(tag: &str) -> PathBuf {
    let d = tmpdir(tag);
    write(
        &d,
        "01_intro/01_welcome.md",
        "---\ntitle: Welcome\n---\n# Welcome\n\nSee [core](../02_core/01_core.md#c) and ![pic](pic.png).\n\n- a\n- b\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\nNote[^1].\n\n[^1]: footnote text\n",
    );
    write(&d, "01_intro/pic.png", png(1));
    write(
        &d,
        "02_core/01_core.md",
        "# Core {#c}\n\nCore chapter text with valuable information.\n",
    );
    write(
        &d,
        "02_core/deep/page.html",
        "<html><head><title>Deep Page</title></head><body><h2 id=\"deep-sec\">Deep Section</h2><p>Deep content with <em>emphasis</em>.</p></body></html>",
    );
    d
}

fn collect_files_recursive(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir.join(rel)) {
        for entry in entries.flatten() {
            let path = entry.path();
            let sub_rel = rel.join(entry.file_name());
            if path.is_dir() {
                collect_files_recursive(dir, &sub_rel, out);
            } else {
                out.push(sub_rel);
            }
        }
    }
}

#[test]
fn docsite_generation_and_link_checker() {
    set_epoch();
    let d = fixture_book("docsite-links");
    let out_d = tmpdir("docsite-links-out");
    let site_dir = out_d.join("site");

    let opts = ConvertOptions {
        input: d.clone(),
        output: site_dir.clone(),
        format: Some("docsite".into()),
        ..Default::default()
    };

    let summary = convert(&opts).expect("docsite convert must succeed");
    assert_eq!((summary.chapters, summary.assets), (3, 1));

    // Verify key files exist
    assert!(site_dir.join("index.html").is_file());
    assert!(site_dir.join("ch0000.html").is_file());
    assert!(site_dir.join("ch0001.html").is_file());
    assert!(site_dir.join("ch0002.html").is_file());
    assert!(site_dir.join("styles/main.css").is_file());
    assert!(site_dir.join("search.js").is_file());
    assert!(site_dir.join("search_index.js").is_file());

    // Verify asset directory contains the registered asset
    let asset_files: Vec<_> = std::fs::read_dir(site_dir.join("assets"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(asset_files.len(), 1);
    assert!(asset_files[0].ends_with(".png"));

    // Link checker: crawl all generated HTML files
    let mut html_files = Vec::new();
    collect_files_recursive(&site_dir, Path::new(""), &mut html_files);
    html_files.retain(|p| p.extension().is_some_and(|e| e == "html" || e == "htm"));

    assert!(
        html_files.len() >= 4,
        "expected at least index and 3 chapters"
    );

    let sel_a = Selector::parse("a").unwrap();
    let sel_img = Selector::parse("img").unwrap();
    let sel_link = Selector::parse("link").unwrap();
    let sel_script = Selector::parse("script").unwrap();

    let mut broken_links = Vec::new();

    for rel_html in &html_files {
        let abs_path = site_dir.join(rel_html);
        let content = std::fs::read_to_string(&abs_path).unwrap();
        let doc = Html::parse_document(&content);
        let current_dir = abs_path.parent().unwrap();

        // 1. Check all <a> links
        for a in doc.select(&sel_a) {
            if let Some(href) = a.value().attr("href") {
                let href = href.trim();
                if href.is_empty() || href.starts_with("http://") || href.starts_with("https://") {
                    continue;
                }

                let (path_part, frag_part) = match href.split_once('#') {
                    Some((p, f)) => (p, Some(f)),
                    None => (href, None),
                };

                let target_file = if path_part.is_empty() {
                    abs_path.clone()
                } else {
                    current_dir.join(path_part)
                };

                if !target_file.is_file() {
                    broken_links.push(format!(
                        "File not found in {}: href=\"{}\" (resolved: {})",
                        rel_html.display(),
                        href,
                        target_file.display()
                    ));
                    continue;
                }

                if let Some(frag) = frag_part {
                    if !frag.is_empty() {
                        let target_content = std::fs::read_to_string(&target_file).unwrap();
                        let target_doc = Html::parse_document(&target_content);
                        let mut found_id = false;
                        for node in target_doc.tree {
                            if let Some(elem) = node.as_element() {
                                if elem.id() == Some(frag) {
                                    found_id = true;
                                    break;
                                }
                            }
                        }
                        if !found_id {
                            broken_links.push(format!(
                                "Anchor #{} not found in target {} from {}",
                                frag,
                                target_file.display(),
                                rel_html.display()
                            ));
                        }
                    }
                }
            }
        }

        // 2. Check all <img> src
        for img in doc.select(&sel_img) {
            if let Some(src) = img.value().attr("src") {
                let src = src.trim();
                if src.is_empty() || src.starts_with("http://") || src.starts_with("https://") {
                    continue;
                }
                let target = current_dir.join(src);
                if !target.is_file() {
                    broken_links.push(format!(
                        "Image not found in {}: src=\"{}\" (resolved: {})",
                        rel_html.display(),
                        src,
                        target.display()
                    ));
                }
            }
        }

        // 3. Check all <link> href
        for link in doc.select(&sel_link) {
            if let Some(href) = link.value().attr("href") {
                let href = href.trim();
                if href.is_empty() || href.starts_with("http://") || href.starts_with("https://") {
                    continue;
                }
                let target = current_dir.join(href);
                if !target.is_file() {
                    broken_links.push(format!(
                        "Stylesheet/link not found in {}: href=\"{}\" (resolved: {})",
                        rel_html.display(),
                        href,
                        target.display()
                    ));
                }
            }
        }

        // 4. Check all <script> src
        for script in doc.select(&sel_script) {
            if let Some(src) = script.value().attr("src") {
                let src = src.trim();
                if src.is_empty() || src.starts_with("http://") || src.starts_with("https://") {
                    continue;
                }
                let target = current_dir.join(src);
                if !target.is_file() {
                    broken_links.push(format!(
                        "Script not found in {}: src=\"{}\" (resolved: {})",
                        rel_html.display(),
                        src,
                        target.display()
                    ));
                }
            }
        }
    }

    assert!(
        broken_links.is_empty(),
        "Automated link checker found {} broken links:\n{}",
        broken_links.len(),
        broken_links.join("\n")
    );
}

#[test]
fn docsite_determinism_cmp() {
    set_epoch();
    let d = fixture_book("docsite-det");
    let out_d = tmpdir("docsite-det-out");
    let site_a = out_d.join("site_a");
    let site_b = out_d.join("site_b");

    let opts_a = ConvertOptions {
        input: d.clone(),
        output: site_a.clone(),
        format: Some("docsite".into()),
        ..Default::default()
    };
    let opts_b = ConvertOptions {
        input: d.clone(),
        output: site_b.clone(),
        format: Some("docsite".into()),
        ..Default::default()
    };

    convert(&opts_a).expect("site_a conversion must succeed");
    convert(&opts_b).expect("site_b conversion must succeed");

    let mut files_a = Vec::new();
    let mut files_b = Vec::new();
    collect_files_recursive(&site_a, Path::new(""), &mut files_a);
    collect_files_recursive(&site_b, Path::new(""), &mut files_b);

    files_a.sort();
    files_b.sort();

    assert_eq!(
        files_a, files_b,
        "both docsite outputs must have identical file lists"
    );

    for rel in &files_a {
        let bytes_a = std::fs::read(site_a.join(rel)).unwrap();
        let bytes_b = std::fs::read(site_b.join(rel)).unwrap();
        assert_eq!(
            bytes_a,
            bytes_b,
            "file {} must be byte-for-byte identical across runs",
            rel.display()
        );
    }
}

#[test]
fn single_html_generation_and_determinism() {
    set_epoch();
    let d = fixture_book("single-html");
    let out_d = tmpdir("single-html-out");
    let out_a = out_d.join("book_a.html");
    let out_b = out_d.join("book_b.html");

    let opts_a = ConvertOptions {
        input: d.clone(),
        output: out_a.clone(),
        format: Some("single-html".into()),
        ..Default::default()
    };
    let opts_b = ConvertOptions {
        input: d.clone(),
        output: out_b.clone(),
        format: Some("single-html".into()),
        ..Default::default()
    };

    let summary = convert(&opts_a).expect("single_html convert must succeed");
    assert_eq!((summary.chapters, summary.assets), (3, 1));
    convert(&opts_b).expect("single_html convert must succeed");

    let bytes_a = std::fs::read(&out_a).unwrap();
    let bytes_b = std::fs::read(&out_b).unwrap();
    assert_eq!(
        bytes_a, bytes_b,
        "single html builds must be byte-identical"
    );

    // Asset copied to out/assets/img_...png
    let asset_files: Vec<_> = std::fs::read_dir(out_d.join("assets"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(asset_files.len(), 1);
    assert!(asset_files[0].ends_with(".png"));

    // Structural inspection
    let content = String::from_utf8(bytes_a).unwrap();
    let doc = Html::parse_document(&content);

    // Assert sections exist
    let sec_sel = Selector::parse("section.chapter-section").unwrap();
    let sections: Vec<_> = doc.select(&sec_sel).collect();
    assert_eq!(sections.len(), 3);
    assert_eq!(sections[0].value().id(), Some("ch0000"));
    assert_eq!(sections[1].value().id(), Some("ch0001"));
    assert_eq!(sections[2].value().id(), Some("ch0002"));

    // Assert TOC exists and links to anchors
    let toc_sel = Selector::parse("nav.single-toc a").unwrap();
    let toc_links: Vec<_> = doc
        .select(&toc_sel)
        .map(|a| a.value().attr("href").unwrap())
        .collect();
    assert_eq!(toc_links, vec!["#ch0000", "#ch0001", "#ch0002"]);

    // Assert inter-chapter link resolved to fragment anchor #c
    let a_sel = Selector::parse("a").unwrap();
    let mut found_c_ref = false;
    for a in doc.select(&a_sel) {
        if a.value().attr("href") == Some("#c") {
            found_c_ref = true;
            break;
        }
    }
    assert!(
        found_c_ref,
        "cross-chapter link to [core](../02_core/01_core.md#c) must resolve to local fragment #c"
    );

    // Assert target #c exists on an element
    let mut found_c_target = false;
    for node in doc.tree {
        if let Some(elem) = node.as_element() {
            if elem.id() == Some("c") {
                found_c_target = true;
                break;
            }
        }
    }
    assert!(
        found_c_target,
        "element with id=\"c\" must exist in the document"
    );
}

#[test]
fn template_injection_safety() {
    set_epoch();
    let d = tmpdir("tmpl-inject");
    write(
        &d,
        "01_intro.md",
        "---\ntitle: Intro {{ 7 * 7 }} <script>alert(1)</script>\n---\n# Chapter One\n\nSafe text.\n",
    );

    let out_d = tmpdir("tmpl-inject-out");
    let docsite_dir = out_d.join("site");
    let opts = ConvertOptions {
        input: d.clone(),
        output: docsite_dir.clone(),
        format: Some("docsite".into()),
        title: Some("Malicious Title {{ 6 * 7 }} <script>alert('xss')</script> {% for x in range(5) %}boom{% endfor %}".into()),
        authors: vec!["Author <img src=x onerror=alert('author')>".into()],
        ..Default::default()
    };

    convert(&opts).expect("convert must succeed with escaped injection attempts");

    let index_html = std::fs::read_to_string(docsite_dir.join("index.html")).unwrap();

    // Verify template expressions were NOT evaluated
    assert!(
        index_html.contains("{{ 6 * 7 }}"),
        "Template expression {{ 6 * 7 }} must remain literal text, not evaluated"
    );
    assert!(
        !index_html.contains("42"),
        "Template expression must not evaluate to 42"
    );
    assert!(
        index_html.contains("{{ 7 * 7 }}"),
        "Chapter title {{ 7 * 7 }} must remain literal text"
    );
    assert!(
        !index_html.contains("49"),
        "Chapter title expression must not evaluate to 49"
    );

    // Verify raw script / onerror injection tags were escaped
    assert!(
        !index_html.contains("<script>alert("),
        "Unescaped <script> tag must NOT be emitted"
    );
    assert!(
        !index_html.contains("<img src=x onerror="),
        "Unescaped <img> onerror tag must NOT be emitted"
    );
    assert!(
        index_html.contains("&lt;script&gt;alert("),
        "Script tag must be HTML-escaped"
    );
    assert!(
        index_html.contains("&lt;img src=x onerror="),
        "Img onerror tag must be HTML-escaped"
    );
}

#[test]
fn search_index_json_and_offline() {
    set_epoch();
    let d = fixture_book("search-index");
    let out_d = tmpdir("search-index-out");
    let site_dir = out_d.join("site");

    let opts = ConvertOptions {
        input: d.clone(),
        output: site_dir.clone(),
        format: Some("docsite".into()),
        ..Default::default()
    };

    convert(&opts).expect("convert must succeed");

    let search_js = std::fs::read_to_string(site_dir.join("search.js")).unwrap();
    assert!(
        !search_js.contains("http://") && !search_js.contains("https://"),
        "search.js must be completely offline with zero CDN references"
    );

    let search_index_js = std::fs::read_to_string(site_dir.join("search_index.js")).unwrap();
    assert!(
        search_index_js.starts_with("window.WDCONV_SEARCH_INDEX = ["),
        "search_index.js must assign array to window.WDCONV_SEARCH_INDEX"
    );

    // Verify JSON validity
    let json_str = search_index_js
        .trim()
        .strip_prefix("window.WDCONV_SEARCH_INDEX = ")
        .and_then(|s| s.strip_suffix(';'))
        .unwrap();

    let docs: serde_json::Value =
        serde_json::from_str(json_str).expect("search index must be valid JSON");
    assert!(docs.is_array());
    let arr = docs.as_array().unwrap();
    assert_eq!(arr.len(), 3);

    // Verify searchable text extracted
    let core_doc = arr
        .iter()
        .find(|d| d["title"] == "Core")
        .expect("Core chapter in search index");
    assert!(
        core_doc["body"]
            .as_str()
            .unwrap()
            .contains("valuable information"),
        "plain text from chapter body must be indexed"
    );
}
