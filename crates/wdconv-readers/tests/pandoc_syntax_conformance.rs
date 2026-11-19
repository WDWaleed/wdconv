//! Syntax conformance test suite for Pandoc Markdown Reader Extensions (M08b).
//! Covers ≥ 60 test cases across:
//! 1. Pandoc Citations syntax -> `Tag::CiteCluster` + `Atom::Citation`
//! 2. Attribute blocks `{#id .class key=val}` on images, code blocks, inline code, display math, and tables
//! 3. Subscripts `~sub~` and Superscripts `^super^` with escaping rules
//! 4. Definition lists with single/multi terms and single/multi definitions

use bumpalo::Bump;
use std::path::PathBuf;
use wdconv_assets::AssetStore;
use wdconv_core::{Limits, RawPolicy, Report};
use wdconv_ir::*;
use wdconv_readers::*;

struct Env {
    assets: AssetStore,
    report: Report,
    limits: Limits,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        Self {
            assets: AssetStore::new(),
            report: Report::new(),
            limits: Limits::default(),
            root: PathBuf::from("."),
        }
    }
}

struct ConformanceHarness<'a> {
    events: Vec<Event<'a>>,
}

fn parse<'a>(env: &'a Env, arena: &'a Bump, src: &'a str) -> ConformanceHarness<'a> {
    let ctx = arena.alloc(ReadCtx {
        assets: &env.assets,
        report: &env.report,
        root: &env.root,
        base_dir: &env.root,
        limits: &env.limits,
        raw: RawPolicy::Strip,
        source: "conformance.md",
    });
    let out = read_markdown(arena, src, ctx);
    let events: Vec<_> = out.events.map(|r| r.expect("event error")).collect();

    // Verify event stream builds a well-formed tree (balanced Start/End tags)
    let out2 = read_markdown(arena, src, ctx);
    let mut it = out2.events;
    let tree = build(arena, std::iter::from_fn(|| it.next()), DEFAULT_MAX_DEPTH);
    assert!(
        tree.is_ok(),
        "unbalanced event stream for {src:?}: {:?}",
        tree.err()
    );

    ConformanceHarness { events }
}

impl<'a> ConformanceHarness<'a> {
    fn citations(&self) -> Vec<CitationData<'a>> {
        let mut cites = Vec::new();
        for e in &self.events {
            if let Event::Atom(Atom::Citation(c)) = e {
                cites.push(**c);
            }
        }
        cites
    }

    fn cite_clusters_count(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(e, Event::Start(Tag::CiteCluster)))
            .count()
    }

    fn image_attr(&self) -> Option<&'a AttrData<'a>> {
        for e in &self.events {
            if let Event::Start(Tag::Image { attr, .. }) = e {
                return *attr;
            }
        }
        None
    }

    fn code_block_info(&self) -> Option<(&'a str, Option<&'a AttrData<'a>>)> {
        for e in &self.events {
            if let Event::Start(Tag::CodeBlock { lang, attr }) = e {
                return Some((*lang, *attr));
            }
        }
        None
    }

    fn inline_code(&self) -> Option<(&'a str, Option<&'a AttrData<'a>>)> {
        for e in &self.events {
            if let Event::Atom(Atom::Code { text, attr }) = e {
                return Some((*text, *attr));
            }
        }
        None
    }

    fn math_span_attr(&self) -> Option<&'a AttrData<'a>> {
        for e in &self.events {
            if let Event::Start(Tag::Span { attr }) = e {
                return *attr;
            }
        }
        None
    }

    fn table_info(&self) -> Option<(Option<&'a AttrData<'a>>, Option<String>)> {
        let mut found_table = false;
        let mut table_attr = None;
        let mut caption_text = String::new();
        let mut in_caption = false;

        for e in &self.events {
            match e {
                Event::Start(Tag::Table { attr, .. }) => {
                    found_table = true;
                    table_attr = *attr;
                }
                Event::Start(Tag::Caption) => in_caption = true,
                Event::End(TagKind::Caption) => in_caption = false,
                Event::Atom(Atom::Text(t)) if in_caption => caption_text.push_str(t),
                _ => {}
            }
        }

        if found_table {
            Some((
                table_attr,
                if caption_text.is_empty() {
                    None
                } else {
                    Some(caption_text)
                },
            ))
        } else {
            None
        }
    }

    fn superscripts(&self) -> Vec<String> {
        let mut res = Vec::new();
        let mut in_s = false;
        let mut cur = String::new();
        for e in &self.events {
            match e {
                Event::Start(Tag::Superscript) => {
                    in_s = true;
                    cur.clear();
                }
                Event::End(TagKind::Superscript) => {
                    in_s = false;
                    res.push(cur.clone());
                }
                Event::Atom(Atom::Text(t)) if in_s => cur.push_str(t),
                _ => {}
            }
        }
        res
    }

    fn subscripts(&self) -> Vec<String> {
        let mut res = Vec::new();
        let mut in_s = false;
        let mut cur = String::new();
        for e in &self.events {
            match e {
                Event::Start(Tag::Subscript) => {
                    in_s = true;
                    cur.clear();
                }
                Event::End(TagKind::Subscript) => {
                    in_s = false;
                    res.push(cur.clone());
                }
                Event::Atom(Atom::Text(t)) if in_s => cur.push_str(t),
                _ => {}
            }
        }
        res
    }

    fn deflist_counts(&self) -> (usize, usize, usize) {
        let mut dl = 0;
        let mut dt = 0;
        let mut dd = 0;
        for e in &self.events {
            match e {
                Event::Start(Tag::DefinitionList) => dl += 1,
                Event::Start(Tag::DefinitionTerm) => dt += 1,
                Event::Start(Tag::DefinitionDef) => dd += 1,
                _ => {}
            }
        }
        (dl, dt, dd)
    }
}

// =========================================================================
// Category 1: Pandoc Citation Syntax (28 cases)
// =========================================================================

#[test]
fn test_cites_01_simple_bracketed() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "See [@doe99].");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].mode, CitationMode::Normal);
    assert_eq!(h.cite_clusters_count(), 1);
}

#[test]
fn test_cites_02_multi_bracketed() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Prior work [@doe99; @smith04].");
    let cites = h.citations();
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[1].key, "smith04");
    assert_eq!(h.cite_clusters_count(), 1);
}

#[test]
fn test_cites_03_bracketed_with_locator() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[@doe99, pp. 33-35]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].locator, "pp. 33-35");
}

#[test]
fn test_cites_04_multi_with_locators() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[@doe99, p. 10; @smith04, ch. 1]");
    let cites = h.citations();
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].locator, "p. 10");
    assert_eq!(cites[1].key, "smith04");
    assert_eq!(cites[1].locator, "ch. 1");
}

#[test]
fn test_cites_05_prefix_and_suffix() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[see @doe99, p. 33, also]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].prefix, "see");
    assert_eq!(cites[0].suffix, ", p. 33, also");
    assert_eq!(cites[0].locator, "p. 33, also");
}

#[test]
fn test_cites_06_multi_prefix_and_suffix() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[see @doe99, p. 33; also @smith04, ch. 1]");
    let cites = h.citations();
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0].prefix, "see");
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[1].prefix, "also");
    assert_eq!(cites[1].key, "smith04");
}

#[test]
fn test_cites_07_suppress_author() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Doe discusses [-@doe99].");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].mode, CitationMode::SuppressAuthor);
}

#[test]
fn test_cites_08_suppress_author_with_locator() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[-@doe99, p. 44]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].locator, "p. 44");
    assert_eq!(cites[0].mode, CitationMode::SuppressAuthor);
}

#[test]
fn test_cites_09_in_text_simple() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "@doe99 says hello.");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].mode, CitationMode::AuthorOnly);
}

#[test]
fn test_cites_10_in_text_with_bracketed_locator() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "@doe99 [p. 30] says hello.");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].locator, "p. 30");
    assert_eq!(cites[0].mode, CitationMode::AuthorOnly);
}

#[test]
fn test_cites_11_in_text_with_bracketed_multi() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "@doe99 [p. 30; -@smith04, p. 5]");
    let cites = h.citations();
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].mode, CitationMode::AuthorOnly);
    assert_eq!(cites[1].key, "smith04");
    assert_eq!(cites[1].mode, CitationMode::SuppressAuthor);
    assert_eq!(cites[1].locator, "p. 5");
}

#[test]
fn test_cites_12_key_grammar_colons() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[@doe_1999:a]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe_1999:a");
}

#[test]
fn test_cites_13_key_grammar_hyphens_slashes_dots() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[@iso-8601/2004.v1]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "iso-8601/2004.v1");
}

#[test]
fn test_cites_14_key_grammar_symbols() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[@c++#1%2]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "c++#1%2");
}

#[test]
fn test_cites_15_key_trailing_punctuation_stripped() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[@doe99.]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

#[test]
fn test_cites_16_key_trailing_colon_stripped() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "[@doe99:]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

#[test]
fn test_cites_17_in_text_ending_at_punctuation() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "@doe99, hello!");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

#[test]
fn test_cites_18_in_text_end_of_sentence() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "According to @doe99.");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

#[test]
fn test_cites_19_multiple_in_text() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "@doe99 and @smith04 agree.");
    let cites = h.citations();
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[1].key, "smith04");
    assert_eq!(h.cite_clusters_count(), 2);
}

#[test]
fn test_cites_20_in_text_with_brackets() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "@doe99 [some note]");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
    assert_eq!(cites[0].locator, "some note");
}

#[test]
fn test_cites_21_negative_email() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Contact user@example.com for info.");
    assert!(h.citations().is_empty());
}

#[test]
fn test_cites_22_negative_escaped() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, r"This is \@notacite in text.");
    assert!(h.citations().is_empty());
}

#[test]
fn test_cites_23_negative_space_after_at() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Price is @ $5.00.");
    assert!(h.citations().is_empty());
}

#[test]
fn test_cites_24_negative_double_at() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Symbol @@var is not cite.");
    assert!(h.citations().is_empty());
}

#[test]
fn test_cites_25_in_heading() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "# Chapter 1 [@doe99]\n\nBody.");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

#[test]
fn test_cites_26_in_blockquote() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "> Wisdom here [@doe99].");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

#[test]
fn test_cites_27_in_list_item() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "- First item [@doe99]\n- Second item");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

#[test]
fn test_cites_28_in_footnote() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Ref[^1].\n\n[^1]: Footnote with @doe99.");
    let cites = h.citations();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].key, "doe99");
}

// =========================================================================
// Category 2: Attribute Blocks (18 cases)
// =========================================================================

#[test]
fn test_attr_29_image_id_class() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "![Alt](fig.png){#fig:1 .wide}");
    let attr = h.image_attr().expect("image must have attr");
    assert_eq!(attr.id, "fig:1");
    assert_eq!(attr.classes, &["wide"]);
}

#[test]
fn test_attr_30_image_kvs() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "![Alt](fig.png){width=50% height=100px}");
    let attr = h.image_attr().expect("image must have attr");
    assert_eq!(attr.kvs, &[("width", "50%"), ("height", "100px")]);
}

#[test]
fn test_attr_31_image_mixed() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        r#"![Alt](fig.png){#fig:main .responsive .bordered caption="My Fig"}"#,
    );
    let attr = h.image_attr().expect("image must have attr");
    assert_eq!(attr.id, "fig:main");
    assert_eq!(attr.classes, &["responsive", "bordered"]);
    assert_eq!(attr.kvs, &[("caption", "My Fig")]);
}

#[test]
fn test_attr_32_fenced_code_info_bracketed() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "```rust {#lst:main .numbered}\nfn main() {}\n```",
    );
    let (lang, attr) = h.code_block_info().expect("code block must exist");
    assert_eq!(lang, "rust");
    let attr = attr.expect("attr must exist");
    assert_eq!(attr.id, "lst:main");
    assert_eq!(attr.classes, &["numbered"]);
}

#[test]
fn test_attr_33_fenced_code_dot_lang_and_id() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "``` {.python #lst:py}\nprint(1)\n```");
    let (lang, attr) = h.code_block_info().expect("code block must exist");
    assert_eq!(lang, "python");
    let attr = attr.expect("attr must exist");
    assert_eq!(attr.id, "lst:py");
}

#[test]
fn test_attr_34_fenced_code_kvs() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "```rust {#lst:ex startFrom=\"10\"}\nx = 1\n```",
    );
    let (lang, attr) = h.code_block_info().expect("code block must exist");
    assert_eq!(lang, "rust");
    let attr = attr.expect("attr must exist");
    assert_eq!(attr.id, "lst:ex");
    assert_eq!(attr.kvs, &[("startFrom", "10")]);
}

#[test]
fn test_attr_35_inline_code_id_class() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "`let x = 1;`{#code:x .rust}");
    let (text, attr) = h.inline_code().expect("inline code must exist");
    assert_eq!(text, "let x = 1;");
    let attr = attr.expect("attr must exist");
    assert_eq!(attr.id, "code:x");
    assert_eq!(attr.classes, &["rust"]);
}

#[test]
fn test_attr_36_inline_code_multiple_classes() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "`cargo test`{.terminal .highlight}");
    let (text, attr) = h.inline_code().expect("inline code must exist");
    assert_eq!(text, "cargo test");
    let attr = attr.expect("attr must exist");
    assert_eq!(attr.classes, &["terminal", "highlight"]);
}

#[test]
fn test_attr_37_inline_code_kvs() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "`SELECT 1`{lang=sql}");
    let (text, attr) = h.inline_code().expect("inline code must exist");
    assert_eq!(text, "SELECT 1");
    let attr = attr.expect("attr must exist");
    assert_eq!(attr.kvs, &[("lang", "sql")]);
}

#[test]
fn test_attr_38_display_math_id() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "$$ E = mc^2 $$ {#eq:einstein}");
    let attr = h.math_span_attr().expect("math span must have attr");
    assert_eq!(attr.id, "eq:einstein");
}

#[test]
fn test_attr_39_display_math_class_and_id() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "$$ \\int x dx $$ {#eq:calc .important}");
    let attr = h.math_span_attr().expect("math span must have attr");
    assert_eq!(attr.id, "eq:calc");
    assert_eq!(attr.classes, &["important"]);
}

#[test]
fn test_attr_40_table_prefix_caption_with_id() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "Table: Population stats {#tbl:pop}\n\n| City | Pop |\n|---|---|\n| NY | 8M |\n",
    );
    let (attr, cap) = h.table_info().expect("table must exist");
    let attr = attr.expect("table attr must exist");
    assert_eq!(attr.id, "tbl:pop");
    assert_eq!(cap.as_deref(), Some("Population stats"));
}

#[test]
fn test_attr_41_table_postfix_caption_with_id() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "| A | B |\n|---|---|\n| 1 | 2 |\n: Results {#tbl:res}",
    );
    let (attr, cap) = h.table_info().expect("table must exist");
    let attr = attr.expect("table attr must exist");
    assert_eq!(attr.id, "tbl:res");
    assert_eq!(cap.as_deref(), Some("Results"));
}

#[test]
fn test_attr_42_table_prefix_caption_no_attr() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "Table: Just a table\n\n| A | B |\n|---|---|\n| 1 | 2 |\n",
    );
    let (attr, cap) = h.table_info().expect("table must exist");
    assert!(attr.is_none());
    assert_eq!(cap.as_deref(), Some("Just a table"));
}

#[test]
fn test_attr_43_table_postfix_caption_no_attr() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "| A | B |\n|---|---|\n| 1 | 2 |\n: Postfix caption",
    );
    let (attr, cap) = h.table_info().expect("table must exist");
    assert!(attr.is_none());
    assert_eq!(cap.as_deref(), Some("Postfix caption"));
}

#[test]
fn test_attr_44_table_caption_classes_and_kvs() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "Table: Complex table {#tbl:comp .striped summary=\"summary text\"}\n\n| A |\n|---|\n| 1 |\n",
    );
    let (attr, cap) = h.table_info().expect("table must exist");
    let attr = attr.expect("table attr must exist");
    assert_eq!(attr.id, "tbl:comp");
    assert_eq!(attr.classes, &["striped"]);
    assert_eq!(attr.kvs, &[("summary", "summary text")]);
    assert_eq!(cap.as_deref(), Some("Complex table"));
}

#[test]
fn test_attr_45_inline_code_negative_non_attr_braces() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "`code`{ not an attr }");
    let (text, attr) = h.inline_code().expect("inline code must exist");
    assert_eq!(text, "code");
    assert!(attr.is_none());
}

#[test]
fn test_attr_46_inline_code_negative_space_before_brace() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "`code` {#id}");
    let (text, attr) = h.inline_code().expect("inline code must exist");
    assert_eq!(text, "code");
    assert!(attr.is_none());
}

// =========================================================================
// Category 3: Subscript and Superscript (18 cases)
// =========================================================================

#[test]
fn test_sub_super_47_simple_superscript() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "2^10^ is 1024.");
    assert_eq!(h.superscripts(), &["10"]);
    assert!(h.subscripts().is_empty());
}

#[test]
fn test_sub_super_48_simple_subscript() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Water is H~2~O.");
    assert_eq!(h.subscripts(), &["2"]);
    assert!(h.superscripts().is_empty());
}

#[test]
fn test_sub_super_49_escaped_space_in_subscript() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, r"Formula P~a\ b~ end.");
    assert_eq!(h.subscripts(), &["a b"]);
}

#[test]
fn test_sub_super_50_escaped_space_in_superscript() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, r"Power x^a\ b\ c^ end.");
    assert_eq!(h.superscripts(), &["a b c"]);
}

#[test]
fn test_sub_super_51_multiple_superscripts() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "x^2^ + y^2^ = z^2^");
    assert_eq!(h.superscripts(), &["2", "2", "2"]);
}

#[test]
fn test_sub_super_52_multiple_subscripts() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Variables A~1~ and B~2~.");
    assert_eq!(h.subscripts(), &["1", "2"]);
}

#[test]
fn test_sub_super_53_consecutive_sub_and_super() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Tensor T~i~^j^ element.");
    assert_eq!(h.subscripts(), &["i"]);
    assert_eq!(h.superscripts(), &["j"]);
}

#[test]
fn test_sub_super_54_formula_symbols() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Index x^i+1^ next.");
    assert_eq!(h.superscripts(), &["i+1"]);
}

#[test]
fn test_sub_super_55_with_punctuation() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Value v~max,initial~.");
    assert_eq!(h.subscripts(), &["max,initial"]);
}

#[test]
fn test_sub_super_56_in_heading() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "# Speed of c^2^\n\nText.");
    assert_eq!(h.superscripts(), &["2"]);
}

#[test]
fn test_sub_super_57_negative_unescaped_space_super() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Not super 2^1 0^ here.");
    assert!(h.superscripts().is_empty());
}

#[test]
fn test_sub_super_58_negative_unescaped_space_sub() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Not sub H~2 O~ here.");
    assert!(h.subscripts().is_empty());
}

#[test]
fn test_sub_super_59_negative_leading_space() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Not super 2^ 10^.");
    assert!(h.superscripts().is_empty());
}

#[test]
fn test_sub_super_60_negative_trailing_space() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Not super 2^10 ^.");
    assert!(h.superscripts().is_empty());
}

#[test]
fn test_sub_super_61_negative_empty_superscript() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Empty x^^y.");
    assert!(h.superscripts().is_empty());
}

#[test]
fn test_sub_super_62_negative_empty_subscript() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Empty x~~y.");
    assert!(h.subscripts().is_empty());
}

#[test]
fn test_sub_super_63_negative_escaped_delimiter_super() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, r"Escaped 2\^10\^.");
    assert!(h.superscripts().is_empty());
}

#[test]
fn test_sub_super_64_negative_escaped_delimiter_sub() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, r"Escaped H\~2\~O.");
    assert!(h.subscripts().is_empty());
}

// =========================================================================
// Category 4: Definition Lists (8 cases)
// =========================================================================

#[test]
fn test_deflist_65_single_term_single_def() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Term 1\n:   Definition 1\n");
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 1, 1));
}

#[test]
fn test_deflist_66_multiple_terms_single_def() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Term 1\nTerm 2\n:   Shared definition\n");
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 2, 1));
}

#[test]
fn test_deflist_67_single_term_multiple_defs() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Term 1\n:   Definition A\n:   Definition B\n");
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 1, 2));
}

#[test]
fn test_deflist_68_multiple_terms_multiple_defs() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "Term 1\n:   Def 1\n\nTerm 2\n:   Def 2\n");
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 2, 2));
}

#[test]
fn test_deflist_69_term_with_emphasis() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "*Emphasized Term*\n:   Definition\n");
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 1, 1));
    assert!(
        h.events
            .iter()
            .any(|e| matches!(e, Event::Start(Tag::Emphasis)))
    );
}

#[test]
fn test_deflist_70_term_with_code() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "`code_term`\n:   Definition\n");
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 1, 1));
    assert!(
        h.events
            .iter()
            .any(|e| matches!(e, Event::Atom(Atom::Code { .. })))
    );
}

#[test]
fn test_deflist_71_def_with_multiple_paragraphs() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(
        &env,
        &arena,
        "Term 1\n:   First paragraph.\n\n    Second paragraph.\n",
    );
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 1, 1));
}

#[test]
fn test_deflist_72_inside_blockquote() {
    let env = Env::new();
    let arena = Bump::new();
    let h = parse(&env, &arena, "> Term\n> :   Def inside quote\n");
    let (dl, dt, dd) = h.deflist_counts();
    assert_eq!((dl, dt, dd), (1, 1, 1));
    assert!(
        h.events
            .iter()
            .any(|e| matches!(e, Event::Start(Tag::BlockQuote)))
    );
}
