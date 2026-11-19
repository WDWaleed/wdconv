use std::path::PathBuf;
use wdconv_assets::AssetStore;
use wdconv_core::{Limits, RawPolicy, Report};
use wdconv_ir::*;
use wdconv_readers::*;

struct Env {
    dir: PathBuf,
    assets: AssetStore,
    report: Report,
    limits: Limits,
}

impl Env {
    fn new(tag: &str) -> Env {
        let dir = std::env::temp_dir().join(format!("wdconv-rd-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in")).unwrap();
        Env {
            dir,
            assets: AssetStore::new(),
            report: Report::new(),
            limits: Limits::default(),
        }
    }
    fn root(&self) -> PathBuf {
        self.dir.join("in")
    }
}

fn events(arena: &Bump, out: ReadOutput<'_>) -> Result<Vec<String>, String> {
    let _ = arena;
    let mut v = Vec::new();
    for e in out.events {
        match e {
            Ok(Event::Start(t)) => v.push(format!("<{:?}", t.kind())),
            Ok(Event::End(k)) => v.push(format!(">{k:?}")),
            Ok(Event::Atom(a)) => v.push(format!("{a:?}")),
            Err(e) => return Err(e.message),
        }
    }
    Ok(v)
}

fn md(env: &Env, src: &str, raw: RawPolicy) -> Result<Vec<String>, String> {
    let root = env.root();
    let ctx = ReadCtx {
        assets: &env.assets,
        report: &env.report,
        root: &root,
        base_dir: &root,
        limits: &env.limits,
        raw,
        source: "t.md",
    };
    let arena = Bump::new();
    let out = read_markdown(&arena, src, &ctx);
    let evs = events(&arena, out)?;
    // every stream must be balanced: rebuild through the tree builder
    let out2 = read_markdown(&arena, src, &ctx);
    let mut it = out2.events;
    let tree = build(&arena, std::iter::from_fn(|| it.next()), DEFAULT_MAX_DEPTH);
    assert!(
        tree.is_ok(),
        "unbalanced stream for {src:?}: {:?}",
        tree.err()
    );
    Ok(evs)
}

fn html(env: &Env, src: &str) -> Result<Vec<String>, String> {
    let root = env.root();
    let ctx = ReadCtx {
        assets: &env.assets,
        report: &env.report,
        root: &root,
        base_dir: &root,
        limits: &env.limits,
        raw: RawPolicy::Strip,
        source: "t.html",
    };
    let arena = Bump::new();
    let out = read_html(&arena, src, &ctx);
    let evs = events(&arena, out)?;
    let out2 = read_html(&arena, src, &ctx);
    let mut it = out2.events;
    let tree = build(&arena, std::iter::from_fn(|| it.next()), DEFAULT_MAX_DEPTH);
    assert!(
        tree.is_ok(),
        "unbalanced stream for {src:?}: {:?}",
        tree.err()
    );
    Ok(evs)
}

#[test]
fn tight_lists_use_plain_and_loose_use_paragraph() {
    let e = Env::new("lists");
    let tight = md(&e, "- a\n- b\n", RawPolicy::Strip).unwrap();
    assert!(
        tight.iter().any(|s| s == "<Plain") && !tight.iter().any(|s| s == "<Paragraph"),
        "{tight:?}"
    );
    let loose = md(&e, "- a\n\n- b\n", RawPolicy::Strip).unwrap();
    assert!(
        loose.iter().any(|s| s == "<Paragraph") && !loose.iter().any(|s| s == "<Plain"),
        "{loose:?}"
    );
    let nested = md(&e, "- a\n  - b\n- c\n", RawPolicy::Strip).unwrap();
    assert_eq!(
        nested.iter().filter(|s| *s == "<List").count(),
        2,
        "{nested:?}"
    );
}

#[test]
fn tables_tasks_footnotes_math_callouts() {
    let e = Env::new("feat");
    let t = md(&e, "| a | b |\n|:--|--:|\n| 1 | 2 |\n", RawPolicy::Strip).unwrap();
    for k in [
        "<Table",
        "<TableHead",
        "<TableBody",
        "<TableRow",
        "<TableCell",
    ] {
        assert!(t.iter().any(|s| s == k), "{k} in {t:?}");
    }
    let tl = md(&e, "- [x] done\n- [ ] todo\n", RawPolicy::Strip).unwrap();
    assert_eq!(tl.iter().filter(|s| s.starts_with("<ListItem")).count(), 2);
    let f = md(&e, "x[^1]\n\n[^1]: note\n", RawPolicy::Strip).unwrap();
    assert!(
        f.iter().any(|s| s.contains("FootnoteReference"))
            && f.iter().any(|s| s == "<FootnoteDefinition"),
        "{f:?}"
    );
    let m = md(&e, "inline $a^2$ and\n\n$$b^2$$\n", RawPolicy::Strip).unwrap();
    assert_eq!(m.iter().filter(|s| s.contains("Math")).count(), 2, "{m:?}");
    let c = md(&e, "> [!NOTE]\n> hi\n", RawPolicy::Strip).unwrap();
    assert!(c.iter().any(|s| s == "<Callout"), "{c:?}");
}

#[test]
fn front_matter_and_titles() {
    let e = Env::new("meta");
    let root = e.root();
    let ctx = ReadCtx {
        assets: &e.assets,
        report: &e.report,
        root: &root,
        base_dir: &root,
        limits: &e.limits,
        raw: RawPolicy::Strip,
        source: "t.md",
    };
    let arena = Bump::new();
    let o = read_markdown(
        &arena,
        "---\ntitle: \"My Title\"\nlang: fr\n---\n# Heading\n",
        &ctx,
    );
    assert_eq!(
        (o.meta.title.as_deref(), o.meta.language.as_deref()),
        (Some("My Title"), Some("fr"))
    );
    let o = read_markdown(&arena, "text\n\n```\n# not a title\n```\n\n# Real\n", &ctx);
    assert_eq!(o.meta.title.as_deref(), Some("Real"));
    assert_eq!(split_front_matter("---\nno end\n").0, None);
}

#[test]
fn unsafe_links_and_raw_html_follow_policy() {
    let e = Env::new("safety");
    let s = md(
        &e,
        "[x](javascript:alert(1)) and [ok](https://a.b)",
        RawPolicy::Strip,
    )
    .unwrap();
    let urls: Vec<_> = s.iter().filter(|x| x.starts_with("<Link")).collect();
    assert_eq!(urls.len(), 2);
    assert!(e.report.has_code("unsafe-url"));
    let _ = md(
        &e,
        "a <script>alert(1)</script> b\n\n<div onclick=x>hi</div>\n",
        RawPolicy::Strip,
    )
    .unwrap();
    assert!(e.report.has_code("raw-html-stripped"));
    let s = md(&e, "<div>hi</div>\n", RawPolicy::Strip).unwrap();
    assert!(!s.iter().any(|x| x.contains("RawBlock")), "{s:?}");
    let s = md(&e, "<div>hi</div>\n", RawPolicy::Allow).unwrap();
    assert!(s.iter().any(|x| x.contains("RawBlock")), "{s:?}");
    let s = md(&e, "<div>hi</div>\n", RawPolicy::Escape).unwrap();
    assert!(s.iter().any(|x| x == "<CodeBlock"), "{s:?}");
}

#[test]
fn images_are_confined_to_the_root() {
    let e = Env::new("img");
    std::fs::write(e.root().join("ok.png"), b"png-bytes").unwrap();
    std::fs::write(e.dir.join("secret.png"), b"secret").unwrap();
    let s = md(&e, "![a](ok.png) ![b](../secret.png) ![c](missing.png) ![d](data:image/png;base64,AAAA) ![e](https://x/y.png)", RawPolicy::Strip).unwrap();
    assert_eq!(e.assets.list().len(), 1, "{s:?}");
    assert!(e.report.has_code("image-outside-root"));
    assert!(e.report.has_code("image-missing"));
    assert!(e.report.has_code("remote-image"));
    assert_eq!(s.iter().filter(|x| *x == "<Image").count(), 5);
}

#[test]
fn hostile_nesting_never_panics_or_overflows() {
    let e = Env::new("deep");
    for src in [
        "> ".repeat(50_000) + "x",
        "- ".repeat(50_000) + "x",
        "[".repeat(100_000) + &"]".repeat(100_000),
        "*".repeat(200_000),
        "<".repeat(100_000),
    ] {
        let _ = md(&e, &src, RawPolicy::Strip); // Ok or Err, never a panic
    }
    let deep = "<div>".repeat(100_000) + "x";
    let t = std::time::Instant::now();
    assert!(
        html(&e, &deep).is_err(),
        "100k nested divs must be rejected"
    );
    assert!(t.elapsed().as_secs() < 5, "rejection must be fast");
    assert!(html(&e, &("<div>".repeat(200) + "x" + &"</div>".repeat(200))).is_ok());
    assert!(
        html(&e, &"<p>a".repeat(50_000)).is_ok(),
        "unclosed <p> is legal and flat"
    );
    let r = md(&e, &"> ".repeat(1000), RawPolicy::Strip);
    assert!(r.is_err() || r.is_ok());
}

#[test]
fn html_basics() {
    let e = Env::new("html");
    let s = html(&e, "<html lang=en><head><title> T </title><script>evil()</script></head><body>loose <b>bold</b><p>para</p><ul><li>one<li>two</ul><table><tr><th>h<td>c</table><pre><code class=language-rust>fn x(){}</code></pre><a href=\"javascript:x\">bad</a></body></html>").unwrap();
    for k in [
        "<Paragraph",
        "<Strong",
        "<List",
        "<ListItem",
        "<Plain",
        "<Table",
        "<TableCell",
        "<CodeBlock",
    ] {
        assert!(s.iter().any(|x| x == k), "{k} missing in {s:?}");
    }
    assert!(!s.iter().any(|x| x.contains("evil")), "{s:?}");
    assert!(
        !s.iter().any(|x| x.starts_with("<Link")),
        "unsafe link must be flattened: {s:?}"
    );
    let root = e.root();
    let ctx = ReadCtx {
        assets: &e.assets,
        report: &e.report,
        root: &root,
        base_dir: &root,
        limits: &e.limits,
        raw: RawPolicy::Strip,
        source: "t.html",
    };
    let arena = Bump::new();
    let o = read_html(&arena, "<html lang=de><title>Hi</title><body>x", &ctx);
    assert_eq!(
        (o.meta.title.as_deref(), o.meta.language.as_deref()),
        (Some("Hi"), Some("de"))
    );
    // shipped priority: h1 > h2 > <title>
    let t = |src: &'static str| read_html(&arena, src, &ctx).meta.title;
    assert_eq!(
        t("<title>T</title><body><h2>Two</h2><h1> One </h1>").as_deref(),
        Some("One")
    );
    assert_eq!(
        t("<title>T</title><body><h1> </h1><h2>Two</h2>").as_deref(),
        Some("Two")
    );
    assert_eq!(t("<title>T</title><body><p>x").as_deref(), Some("T"));
    assert_eq!(t("<body><p>x").as_deref(), None);
}

#[test]
#[ignore]
fn timing_probe() {
    let e = Env::new("timing");
    for n in [2_000usize, 4_000, 8_000] {
        let cases: Vec<(&str, String)> = vec![
            ("bq", "> ".repeat(n) + "x"),
            ("li", "- ".repeat(n) + "x"),
            ("brackets", "[".repeat(n) + &"]".repeat(n)),
            ("stars", "*".repeat(n)),
            ("lt", "<".repeat(n)),
            ("underscores", "_a".repeat(n)),
            ("backticks", "`".repeat(n)),
        ];
        for (name, src) in cases {
            let t = std::time::Instant::now();
            let _ = md(&e, &src, RawPolicy::Strip);
            eprintln!("{n} {name}: {:?}", t.elapsed());
        }
    }
}

#[test]
#[ignore]
fn html_timing_probe() {
    let e = Env::new("htiming");
    for n in [1_000usize, 2_000, 4_000, 8_000] {
        let src = "<div>".repeat(n) + "x";
        let t = std::time::Instant::now();
        let r = html(&e, &src);
        eprintln!(
            "{n} nested div: {:?} {:?}",
            t.elapsed(),
            r.as_ref().map(|v| v.len()).map_err(|e| e.clone())
        );
        let src = "<b>".repeat(n) + "x";
        let t = std::time::Instant::now();
        let _ = html(&e, &src);
        eprintln!("{n} nested b: {:?}", t.elapsed());
    }
}

#[test]
fn reader_registry_resolution() {
    use std::path::Path;

    let reg = ReaderRegistry::with_defaults();

    // 1. Explicit ID
    let r1 = reg
        .resolve(Some("markdown"), Path::new("test.unknown"), b"")
        .unwrap();
    assert_eq!(r1.id(), "markdown");
    let r2 = reg
        .resolve(Some("html"), Path::new("test.unknown"), b"")
        .unwrap();
    assert_eq!(r2.id(), "html");
    let r3 = reg
        .resolve(Some("md"), Path::new("test.unknown"), b"")
        .unwrap();
    assert_eq!(r3.id(), "markdown");

    // 2. Extension
    let r4 = reg.resolve(None, Path::new("chapter.md"), b"").unwrap();
    assert_eq!(r4.id(), "markdown");
    let r5 = reg.resolve(None, Path::new("chapter.xhtml"), b"").unwrap();
    assert_eq!(r5.id(), "html");

    // 3. Content sniffing
    let r6 = reg
        .resolve(
            None,
            Path::new("chapter"),
            b"<!DOCTYPE html><html><body></body></html>",
        )
        .unwrap();
    assert_eq!(r6.id(), "html");
    let r7 = reg
        .resolve(None, Path::new("chapter"), b"# Heading\n\nContent")
        .unwrap();
    assert_eq!(r7.id(), "markdown");

    // 4. Unknown
    assert!(
        reg.resolve(None, Path::new("binary.bin"), &[0x00, 0x01, 0x02])
            .is_none()
    );
}
