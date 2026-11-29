mod v2_common;

use std::io::Read;
use std::time::Duration;
use v2_common::{tmpdir, write};
use wdconv::v2::{ConvertOptions, convert};
use wdconv_ir::{Atom, Event, Tag, build_infallible};
use wdconv_lua::{Filter as _, LuaFilter, LuaFilterError};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

fn sample_doc<'a>(arena: &'a bumpalo::Bump) -> wdconv_ir::Document<'a> {
    build_infallible(
        arena,
        vec![
            Event::Start(Tag::Paragraph),
            Event::Atom(Atom::Text("hello world")),
            Event::End(wdconv_ir::TagKind::Paragraph),
        ],
        64,
    )
    .unwrap()
}

#[test]
fn adversarial_redos_pattern_is_bounded_by_watchdog() {
    let arena = bumpalo::Bump::new();
    let mut doc = sample_doc(&arena);

    // Lua pattern matching with backtracking on a long string is rejected immediately by the
    // sandbox ReDoS guard (preventing C-level hang inside str_find_aux).
    let script = r#"
        return {
            Str = function(el)
                local s = string.rep("a", 5000) .. "b"
                string.find(s, "a*a*a*a*a*a*c")
            end
        }
    "#;
    let filter = LuaFilter::from_source("redos", script).with_timeout(Duration::from_millis(150));
    let err = filter.apply(&arena, &mut doc).unwrap_err();
    assert!(
        matches!(err, LuaFilterError::Runtime(_)),
        "expected ReDoS guard Runtime error, got: {err:?}"
    );
}

#[test]
fn adversarial_memory_bomb_hits_32mb_cap() {
    let arena = bumpalo::Bump::new();
    let mut doc = sample_doc(&arena);

    let script = r#"
        return {
            Str = function(el)
                local bomb = string.rep("X", 64 * 1024 * 1024)
                return pandoc.Str(bomb)
            end
        }
    "#;
    let filter = LuaFilter::from_source("mem_bomb", script);
    let err = filter.apply(&arena, &mut doc).unwrap_err();
    assert!(
        matches!(err, LuaFilterError::Runtime(_)),
        "expected memory limit Runtime error, got: {err:?}"
    );
}

#[test]
fn adversarial_infinite_loop_interrupted_by_watchdog() {
    let arena = bumpalo::Bump::new();
    let mut doc = sample_doc(&arena);

    let script = r#"
        return {
            Str = function(el)
                while true do end
            end
        }
    "#;
    let filter =
        LuaFilter::from_source("inf_loop", script).with_timeout(Duration::from_millis(100));
    let err = filter.apply(&arena, &mut doc).unwrap_err();
    assert!(
        matches!(err, LuaFilterError::Timeout),
        "expected Timeout on infinite loop, got: {err:?}"
    );
}

#[test]
fn adversarial_io_os_package_debug_escape_blocked() {
    let arena = bumpalo::Bump::new();

    for (name, script) in [
        (
            "io_open",
            "return { Str = function() io.open('/etc/passwd', 'r') end }",
        ),
        (
            "os_exec",
            "return { Str = function() os.execute('echo pwn') end }",
        ),
        (
            "require_io",
            "return { Str = function() require('io') end }",
        ),
        (
            "debug_info",
            "return { Str = function() debug.getinfo(1) end }",
        ),
        (
            "dofile",
            "return { Str = function() dofile('evil.lua') end }",
        ),
        (
            "loadfile",
            "return { Str = function() loadfile('evil.lua') end }",
        ),
    ] {
        let mut doc = sample_doc(&arena);
        let filter = LuaFilter::from_source(name, script);
        let err = filter.apply(&arena, &mut doc).unwrap_err();
        assert!(
            matches!(err, LuaFilterError::Runtime(_)),
            "expected sandbox Runtime error for `{name}`, got: {err:?}"
        );
    }
}

#[test]
fn determinism_across_j1_and_jn_with_lua_filter() {
    set_epoch();
    let d = tmpdir("m18_det");
    write(
        &d,
        "filter.lua",
        br#"
return {
    Str = function(el)
        if el.text == "replace_me" then
            return pandoc.Strong({ pandoc.Str("REPLACED") })
        end
    end
}
"#,
    );
    write(
        &d,
        "wdconv.toml",
        b"[[filters]]\ntype = \"lua\"\npath = \"filter.lua\"\n",
    );
    write(&d, "01_ch1.md", "# Chapter 1\n\nHello replace_me world.\n");
    write(&d, "02_ch2.md", "# Chapter 2\n\nAnother replace_me line.\n");

    let cfg = d.join("wdconv.toml");
    let out_dir = tmpdir("m18_det_out");
    let epub_j1 = out_dir.join("j1.epub");
    let epub_j4 = out_dir.join("j4.epub");

    let make_opts = |out: std::path::PathBuf, jobs: usize| ConvertOptions {
        input: d.clone(),
        output: out,
        config: Some(cfg.clone()),
        title: Some("Lua Filter Det".into()),
        authors: vec!["Tester".into()],
        jobs: Some(jobs),
        ..Default::default()
    };

    convert(&make_opts(epub_j1.clone(), 1)).unwrap();
    convert(&make_opts(epub_j4.clone(), 4)).unwrap();

    assert_eq!(
        std::fs::read(&epub_j1).unwrap(),
        std::fs::read(&epub_j4).unwrap(),
        "EPUB output with Lua filter must be byte-identical between -j1 and -j4"
    );
}

#[test]
fn real_pandoc_compatible_filter_in_pipeline() {
    set_epoch();
    let d = tmpdir("m18_pandoc_filter");
    // Pandoc-compatible filter: uppercase Header text, rewrite external links, drop Emph("secret").
    write(
        &d,
        "pandoc_filter.lua",
        br#"
function Emph(el)
    if #el.content == 1 and el.content[1].t == "Str" and el.content[1].text == "secret" then
        return {}
    end
end

function Header(el)
    el.level = math.min(el.level + 1, 6)
    for i, child in ipairs(el.content) do
        if child.t == "Str" then
            child.text = string.upper(child.text)
        end
    end
    return el
end

function Link(el)
    if string.sub(el.target, -4) == ".old" then
        el.target = string.sub(el.target, 1, -5) .. ".html"
        return el
    end
end
"#,
    );
    write(
        &d,
        "wdconv.toml",
        b"[[filters]]\ntype = \"lua\"\npath = \"pandoc_filter.lua\"\n",
    );
    write(
        &d,
        "01_ch1.md",
        "# Chapter One\n\nVisible *secret* text and [next](https://example.com/other.old).\n",
    );

    let cfg = d.join("wdconv.toml");
    let epub_out = tmpdir("m18_pandoc_filter_out").join("book.epub");
    convert(&ConvertOptions {
        input: d.clone(),
        output: epub_out.clone(),
        config: Some(cfg),
        title: Some("Pandoc Filter Test".into()),
        authors: vec!["Tester".into()],
        ..Default::default()
    })
    .unwrap();

    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub_out).unwrap()).unwrap();
    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch1)
        .unwrap();

    assert!(
        ch1.contains("<h2"),
        "Header level should shift 1 -> 2: {ch1}"
    );
    assert!(
        ch1.contains("CHAPTER ONE"),
        "Header text should be uppercased: {ch1}"
    );
    assert!(
        !ch1.contains("secret"),
        "secret Emph should be deleted: {ch1}"
    );
    assert!(
        ch1.contains("https://example.com/other.html"),
        "Link target .old should rewrite to .html: {ch1}"
    );
}
