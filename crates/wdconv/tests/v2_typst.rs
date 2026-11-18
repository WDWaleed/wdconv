#[path = "v2_common/mod.rs"]
mod v2_common;
use v2_common::*;
use wdconv::v2::{convert, ConvertOptions};

/// Remove every `"..."` string literal (honouring backslash escapes) so only markup remains.
fn strip_strings(s: &str) -> String {
    let (mut out, mut in_str, mut esc) = (String::new(), false, false);
    for c in s.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn typst_output_cannot_execute_source_content() {
    let d = tmpdir("typst");
    write(&d, "in/a.md", "# T\n\n#read(\"/etc/passwd\") #import \"x.typ\": * $q$ `c`\n\n```\n#panic() \"quoted\" ```\n```\n\n[l](https://e.com/\"x) ![a #b](p.png)\n\n$$ #exec $$\n");
    write(&d, "in/p.png", png(3));
    let out = d.join("out/book.typ");
    convert(&ConvertOptions { input: d.join("in"), output: out.clone(), ..Default::default() }).unwrap();
    let typ = std::fs::read_to_string(&out).unwrap();
    // After removing string literals, any remaining '#' must start one of the functions we emit.
    let markup = strip_strings(&typ);
    let allowed = [
        "set",
        "align",
        "text",
        "heading",
        "raw",
        "link",
        "image",
        "list",
        "enum",
        "table",
        "block",
        "emph",
        "strong",
        "strike",
        "super",
        "sub",
        "underline",
        "smallcaps",
        "quote",
        "terms",
        "line",
        "pagebreak",
        "outline",
    ];
    let b = markup.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'#' && (i == 0 || b[i - 1] != b'\\') {
            let word: String = markup[i + 1..].chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            assert!(allowed.contains(&word.as_str()), "unexpected `#{word}` in generated markup:\n{typ}");
        }
    }
    assert!(typ.contains("\\#read"), "user text must be escaped:\n{typ}");
    assert!(d.join("out/assets").read_dir().unwrap().count() == 1, "assets are copied next to the .typ");
}

#[test]
fn raw_typst_requires_explicit_opt_in() {
    // RawBlock("typst") is only reachable from filters; markdown HTML never becomes typst source.
    let d = tmpdir("typst-raw");
    write(&d, "a.md", "<div>#read(\"x\")</div>\n");
    for raw in ["strip", "escape", "allow"] {
        let out = d.join(format!("{raw}.typ"));
        convert(&ConvertOptions { input: d.join("a.md"), output: out.clone(), raw: Some(raw.into()), ..Default::default() }).unwrap();
        let typ = std::fs::read_to_string(out).unwrap();
        let body = strip_strings(&typ);
        assert!(!body.contains("#read"), "{raw}: {typ}");
    }
}
