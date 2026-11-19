#[path = "v2_common/mod.rs"]
mod v2_common;
use std::path::Path;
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

/// Attempt to compile a `.typ` file with the real compiler if `typst` is available.
/// Checks `TYPST_BIN`, PATH `typst`, or `TYPST_PYLIB`.
fn compile_typst_if_available(typ_path: &Path) -> Option<bool> {
    let pdf_path = typ_path.with_extension("pdf");

    // 1. Try binary from TYPST_BIN or PATH
    let bin = std::env::var("TYPST_BIN").unwrap_or_else(|_| "typst".to_string());
    if let Ok(status) = std::process::Command::new(&bin)
        .arg("compile")
        .arg(typ_path)
        .arg(&pdf_path)
        .status()
    {
        if status.success() {
            let meta = std::fs::metadata(&pdf_path).ok();
            return Some(meta.is_some_and(|m| m.len() > 0));
        } else {
            return Some(false);
        }
    }

    // 2. Try python typst library (TYPST_PYLIB)
    if let Ok(pylib) = std::env::var("TYPST_PYLIB") {
        let script = format!(
            "import sys; sys.path.insert(0, r'{}'); import typst; typst.compile(r'{}', output=r'{}')",
            pylib,
            typ_path.display(),
            pdf_path.display()
        );
        if let Ok(status) = std::process::Command::new("python")
            .arg("-c")
            .arg(&script)
            .status()
        {
            if status.success() {
                let meta = std::fs::metadata(&pdf_path).ok();
                return Some(meta.is_some_and(|m| m.len() > 0));
            } else {
                return Some(false);
            }
        }
    }

    None
}

#[test]
fn typst_output_cannot_execute_source_content() {
    let d = tmpdir("typst");
    write(
        &d,
        "in/a.md",
        "# T\n\n#read(\"/etc/passwd\") #import \"x.typ\": * $q$ `c`\n\n```\n#panic() \"quoted\" ```\n```\n\n[l](https://e.com/\"x) ![a #b](p.png)\n\n$$ #exec $$\n",
    );
    write(&d, "in/p.png", png(3));
    let out = d.join("out/book.typ");
    convert(&ConvertOptions {
        input: d.join("in"),
        output: out.clone(),
        ..Default::default()
    })
    .unwrap();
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
            let word: String = markup[i + 1..]
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            assert!(
                allowed.contains(&word.as_str()),
                "unexpected `#{word}` in generated markup:\n{typ}"
            );
        }
    }
    assert!(typ.contains("\\#read"), "user text must be escaped:\n{typ}");
    assert!(
        d.join("out/assets").read_dir().unwrap().count() == 1,
        "assets are copied next to the .typ"
    );

    if let Some(ok) = compile_typst_if_available(&out) {
        assert!(ok, "real typst compiler failed to compile hostile source");
    } else {
        println!("typst real-compiler compile: SKIPPED (set TYPST_BIN or TYPST_PYLIB)");
    }
}

#[test]
fn raw_typst_requires_explicit_opt_in() {
    // RawBlock("typst") is only reachable from filters; markdown HTML never becomes typst source.
    let d = tmpdir("typst-raw");
    write(&d, "a.md", "<div>#read(\"x\")</div>\n");
    for raw in ["strip", "escape", "allow"] {
        let out = d.join(format!("{raw}.typ"));
        convert(&ConvertOptions {
            input: d.join("a.md"),
            output: out.clone(),
            raw: Some(raw.into()),
            ..Default::default()
        })
        .unwrap();
        let typ = std::fs::read_to_string(out).unwrap();
        let body = strip_strings(&typ);
        assert!(!body.contains("#read"), "{raw}: {typ}");
    }
}

#[test]
fn typst_structural_elements_render_correctly() {
    let d = tmpdir("typst-structural");
    let md = r#"# Main Heading

A regular paragraph with *emphasis*, **strong**, ~~strike~~, and `inline code`.

## Lists and Quotes

- Bullet 1
- Bullet 2 with [external link](https://example.com)
  - Nested bullet

1. Numbered item 1
2. Numbered item 2

> A blockquote with multiple words
> and continuation.

```rust
fn main() {
    println!("Hello, Typst!");
}
```

| Col A | Col B | Col C |
|:------|:-----:|------:|
| Left  | Center | Right |
| Val 1 | Val 2  | Val 3 |

---

A line before divider.
"#;
    write(&d, "ch1.md", md);
    write(&d, "ch2.md", "# Second Chapter\n\nChapter two text.");

    let out = d.join("structural.typ");
    convert(&ConvertOptions {
        input: d.clone(),
        output: out.clone(),
        title: Some("Structural Test".to_string()),
        authors: vec!["Alice".to_string(), "Bob".to_string()],
        language: Some("en-US".to_string()),
        toc: true,
        ..Default::default()
    })
    .unwrap();

    let typ = std::fs::read_to_string(&out).unwrap();

    // Check document preamble
    assert!(
        typ.contains("#set document(title: \"Structural Test\", author: (\"Alice\", \"Bob\",))")
    );
    assert!(typ.contains("#set page(paper: \"a4\")"));
    assert!(typ.contains("#set text(lang: \"en\")"));
    assert!(typ.contains("#set par(justify: true)"));
    assert!(typ.contains("#align(center)[#text(size: 22pt, weight: \"bold\")[Structural Test]]"));
    assert!(typ.contains("#align(center)[Alice, Bob]"));
    assert!(typ.contains("#outline()"));

    // Check structural elements
    assert!(typ.contains("#heading(level: 1)[Main Heading]"));
    assert!(typ.contains("#heading(level: 2)[Lists and Quotes]"));
    assert!(typ.contains("#emph[emphasis]"));
    assert!(typ.contains("#strong[strong]"));
    assert!(typ.contains("#strike[strike]"));
    assert!(typ.contains("#raw(\"inline code\")"));
    assert!(typ.contains("#list("));
    assert!(typ.contains("#enum(start: 1,"));
    assert!(typ.contains("#quote(block: true)["));
    assert!(typ.contains("#raw(block: true, lang: \"rust\", \"fn main()"));
    assert!(typ.contains("#table(columns: 3, align: (left, center, right,),"));
    assert!(typ.contains("#line(length: 100%)"));
    assert!(typ.contains("#pagebreak(weak: true)"));
    assert!(typ.contains("#heading(level: 1)[Second Chapter]"));

    if let Some(ok) = compile_typst_if_available(&out) {
        assert!(
            ok,
            "real typst compiler failed to compile structural document"
        );
    }
}

#[test]
fn typst_outline_flag_controls_toc() {
    let d = tmpdir("typst-toc-flag");
    write(&d, "ch.md", "# Chapter\n\nContent.");

    // With toc = true
    let out_toc = d.join("with_toc.typ");
    convert(&ConvertOptions {
        input: d.clone(),
        output: out_toc.clone(),
        toc: true,
        ..Default::default()
    })
    .unwrap();
    let content_toc = std::fs::read_to_string(out_toc).unwrap();
    assert!(content_toc.contains("#outline()"));

    // With toc = false
    let out_notoc = d.join("no_toc.typ");
    convert(&ConvertOptions {
        input: d.clone(),
        output: out_notoc.clone(),
        toc: false,
        ..Default::default()
    })
    .unwrap();
    let content_notoc = std::fs::read_to_string(out_notoc).unwrap();
    assert!(!content_notoc.contains("#outline()"));
}

#[test]
fn typst_rtl_direction_and_language() {
    let d = tmpdir("typst-rtl");
    write(&d, "ch.md", "# الفصل الأول\n\nمرحبا بك في الكتاب.");

    let out = d.join("rtl.typ");
    convert(&ConvertOptions {
        input: d.clone(),
        output: out.clone(),
        title: Some("كتاب عربي".to_string()),
        authors: vec!["مؤلف".to_string()],
        language: Some("ar".to_string()),
        rtl: true,
        ..Default::default()
    })
    .unwrap();

    let typ = std::fs::read_to_string(&out).unwrap();
    assert!(typ.contains("#set text(lang: \"ar\", dir: rtl)"));
}

#[test]
fn typst_hostile_corpus_comprehensive_safety() {
    let d = tmpdir("typst-hostile-deep");
    let hostile_content = r##"# Hostile Test

Testing code injection vectors:
#read("/etc/shadow")
#import "malicious.typ": *
#eval("sys.process.exit(1)")
#panic("exploit")
#sys.process.exec("cmd.exe")
`#read("/etc/hosts")`

Backtick fences breakout attempt:
````typst
```
#read("secret.txt")
```
````

Injection in quote strings:
[Bad Link](https://example.com/"#read("x"))
![Bad Alt Text "#panic()](img.png)

Math injection:
$#panic()$
$ \alpha + #import "hack.typ": * $

Numbers with dots:
1. First
2.5 version number
3. Third
"##;

    write(&d, "in/hostile.md", hostile_content);
    write(&d, "in/img.png", png(7));

    let out = d.join("out/hostile.typ");
    convert(&ConvertOptions {
        input: d.join("in"),
        output: out.clone(),
        title: Some("Hostile \" #read(\"x\") Book".to_string()),
        authors: vec!["Author \" #import \"y\"".to_string()],
        ..Default::default()
    })
    .unwrap();

    let typ = std::fs::read_to_string(&out).unwrap();

    // Verify preamble strings were safely escaped
    assert!(typ.contains("\"Hostile \\\" #read(\\\"x\\\") Book\""));
    assert!(typ.contains("Hostile \" \\#read(\"x\") Book"));
    assert!(typ.contains("\"Author \\\" #import \\\"y\\\"\""));

    // Verify all markup '#' are strictly within whitelist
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
            let word: String = markup[i + 1..]
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            assert!(
                allowed.contains(&word.as_str()),
                "unexpected `#{word}` in generated markup:\n{typ}"
            );
        }
    }

    // Number with dot is escaped
    assert!(typ.contains("2\\.5"));

    // Math with # was rejected and emitted as raw
    assert!(typ.contains("#raw(\""));

    if let Some(ok) = compile_typst_if_available(&out) {
        assert!(ok, "real typst compiler failed on hostile input");
    }
}
