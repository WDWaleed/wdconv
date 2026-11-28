#![allow(unsafe_code)]
use std::io::Write;
use tempfile::NamedTempFile;
use wdconv::v2::config::{Config, expand_env};

fn write_file(content: &str) -> NamedTempFile {
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(content.as_bytes()).unwrap();
    f
}

#[test]
fn config_golden_full_spec_keys() {
    let toml = r#"
[book]
title = "The Full Spec Book"
subtitle = "Comprehensive Test"
authors = ["Alice Smith", "Bob Jones"]
language = "en-US"
identifier = "urn:uuid:12345678-1234-5678-1234-567812345678"
direction = "ltr"
cover = "assets/cover.jpg"
publisher = "Independent Publishing"
description = "A publication with all config keys specified"
publication_date = "2024-06-15"

[build]
jobs = 8
section_pages = true
natural_sort = true
strip_numbering_from_titles = true

[input]
raw = "allow"
max_depth = 12
max_files = 5000
max_file_mib = 128
include = ["src/**/*.md"]
exclude = ["src/drafts/**"]
split_level = 3

[output]
css = "styles/main.css"

[output.epub]
cover = "assets/epub_cover.jpg"
css = "styles/epub.css"
toc_depth = 4

[output.pdf]
paper = "letter"
margin = "1in"
font = "Charis SIL"

[output.html]
theme = "solarized"
search = true

[academic]
bibliography = "refs/papers.bib"
csl = "csl/chicago.csl"

[[filters]]
type = "wasm"
path = "filters/math.wasm"

[[filters]]
type = "lua"
path = "filters/cite.lua"
"#;

    let cfg: Config = toml::from_str(toml).expect("parse full config");
    assert_eq!(cfg.book.title.as_deref(), Some("The Full Spec Book"));
    assert_eq!(cfg.book.subtitle.as_deref(), Some("Comprehensive Test"));
    assert_eq!(cfg.book.authors, ["Alice Smith", "Bob Jones"]);
    assert_eq!(cfg.book.language.as_deref(), Some("en-US"));
    assert_eq!(
        cfg.book.publisher.as_deref(),
        Some("Independent Publishing")
    );
    assert_eq!(cfg.book.publication_date.as_deref(), Some("2024-06-15"));
    assert_eq!(cfg.build.jobs, Some(8));
    assert_eq!(cfg.build.section_pages, Some(true));
    assert_eq!(cfg.build.natural_sort, Some(true));
    assert_eq!(cfg.build.strip_numbering_from_titles, Some(true));
    assert_eq!(cfg.input.raw.as_deref(), Some("allow"));
    assert_eq!(cfg.input.max_depth, Some(12));
    assert_eq!(cfg.input.max_files, Some(5000));
    assert_eq!(cfg.input.max_file_mib, Some(128));
    assert_eq!(cfg.input.include, ["src/**/*.md"]);
    assert_eq!(cfg.input.exclude, ["src/drafts/**"]);
    assert_eq!(cfg.input.split_level, Some(3));
    assert_eq!(cfg.output.epub.toc_depth, Some(4));
    assert_eq!(cfg.output.pdf.paper.as_deref(), Some("letter"));
    assert_eq!(cfg.output.pdf.margin.as_deref(), Some("1in"));
    assert_eq!(cfg.output.pdf.font.as_deref(), Some("Charis SIL"));
    assert_eq!(cfg.output.html.theme.as_deref(), Some("solarized"));
    assert_eq!(cfg.output.html.search, Some(true));
    assert_eq!(
        cfg.academic.bibliography.unwrap().to_str(),
        Some("refs/papers.bib")
    );
    assert_eq!(cfg.academic.csl.unwrap().to_str(), Some("csl/chicago.csl"));
    assert_eq!(cfg.filters.len(), 2);
    assert_eq!(cfg.filters[0].filter_type, "wasm");
    assert_eq!(cfg.filters[1].filter_type, "lua");
}

#[test]
fn config_unknown_key_rejections() {
    // Top-level unknown
    assert!(toml::from_str::<Config>("[unknown_table]\nfoo = 1\n").is_err());
    assert!(toml::from_str::<Config>("extra_key = \"bad\"\n").is_err());

    // Sub-table unknown keys
    assert!(toml::from_str::<Config>("[book]\ntypo_author = \"X\"\n").is_err());
    assert!(toml::from_str::<Config>("[build]\nunknown_flag = true\n").is_err());
    assert!(toml::from_str::<Config>("[input]\nextra_field = 42\n").is_err());
    assert!(toml::from_str::<Config>("[output.epub]\nunknown_epub_key = 1\n").is_err());
    assert!(toml::from_str::<Config>("[output.pdf]\npaper_size = \"A4\"\n").is_err());
    assert!(toml::from_str::<Config>("[academic]\nunknown_academic_key = \"apa\"\n").is_err());
    assert!(
        toml::from_str::<Config>("[[filters]]\ntype = \"lua\"\npath = \"f.lua\"\nextra = 1\n")
            .is_err()
    );
}

#[test]
fn config_multi_level_extends_and_rebasing() {
    // Grandparent config
    let gp_file = write_file(
        r#"
[book]
title = "Grandparent Title"
authors = ["Grandparent Author"]
language = "en"
cover = "gp_cover.png"

[build]
jobs = 2

[output]
css = "gp.css"
"#,
    );

    // Parent config extends grandparent, overrides title
    let gp_path_str = gp_file.path().to_string_lossy().replace('\\', "/");
    let p_content = format!(
        r#"
extends = "{gp_path_str}"

[book]
title = "Parent Title"

[build]
section_pages = true
"#
    );
    let p_file = write_file(&p_content);

    // Child config extends parent, overrides authors
    let p_path_str = p_file.path().to_string_lossy().replace('\\', "/");
    let c_content = format!(
        r#"
extends = "{p_path_str}"

[book]
authors = ["Child Author"]
"#
    );
    let c_file = write_file(&c_content);

    let loaded = Config::load(c_file.path()).expect("load 3-level config hierarchy");

    // Title from parent (overrode grandparent)
    assert_eq!(loaded.book.title.as_deref(), Some("Parent Title"));
    // Authors from child (overrode grandparent)
    assert_eq!(loaded.book.authors, ["Child Author"]);
    // Language inherited from grandparent
    assert_eq!(loaded.book.language.as_deref(), Some("en"));
    // jobs inherited from grandparent
    assert_eq!(loaded.build.jobs, Some(2));
    // section_pages inherited from parent
    assert_eq!(loaded.build.section_pages, Some(true));

    // Cover path re-based to absolute from grandparent directory
    let cover = loaded.book.cover.unwrap();
    assert!(cover.is_absolute());
    assert!(cover.ends_with("gp_cover.png"));

    // CSS path re-based to absolute from grandparent directory
    let css = loaded.output.css.unwrap();
    assert!(css.is_absolute());
    assert!(css.ends_with("gp.css"));
}

#[test]
fn config_env_expansion_comprehensive() {
    // Escaped dollar
    assert_eq!(expand_env("price: $$50").unwrap(), "price: $50");
    assert_eq!(expand_env("$$$$").unwrap(), "$$");

    // Fallbacks
    assert_eq!(
        expand_env("author = \"${WDCONV_MISSING_AUTHOR:-Anonymous}\"").unwrap(),
        "author = \"Anonymous\""
    );
    assert_eq!(
        expand_env("jobs = ${WDCONV_MISSING_JOBS:=4}").unwrap(),
        "jobs = 4"
    );

    // Error on missing without fallback
    let err = expand_env("title = \"${WDCONV_NEVER_SET_VAR_XYZ}\"");
    assert!(err.is_err());
    let err_msg = err.unwrap_err().to_string();
    assert!(err_msg.contains("WDCONV_NEVER_SET_VAR_XYZ"));

    // Syntax errors
    assert!(expand_env("title = \"${UNCLOSED").is_err());
    assert!(expand_env("title = \"${}\"").is_err());
}
