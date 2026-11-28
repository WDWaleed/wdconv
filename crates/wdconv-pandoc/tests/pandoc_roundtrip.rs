use bumpalo::Bump;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use wdconv_assets::AssetStore;
use wdconv_core::{ChapterEntry, Limits, Metadata, RawPolicy, Report, Result};
use wdconv_ir::ReadOutput;
use wdconv_pandoc::ast::*;
use wdconv_pandoc::from_pandoc::pandoc_to_events;
use wdconv_pandoc::to_pandoc::IrToPandoc;
use wdconv_pandoc::unsupported::{UNSUPPORTED_NODES, unsupported_node_list};
use wdconv_pandoc::{PandocReader, PandocWriter};
use wdconv_readers::{ReadCtx, Reader, ReaderRegistry};
use wdconv_writers::{BookPlan, ChapterProvider, Writer, WriterRegistry};

#[test]
fn test_unsupported_nodes_list_is_explicit() {
    assert!(!UNSUPPORTED_NODES.is_empty());
    let list = unsupported_node_list();
    assert!(list.len() >= 5);

    let types: Vec<&str> = list.iter().map(|n| n.node_type).collect();
    assert!(types.contains(&"Callout"));
    assert!(types.contains(&"Ruby / RubyText"));
    assert!(types.contains(&"Table ColWidth"));
    assert!(types.contains(&"Figure short-caption"));
    assert!(types.contains(&"Citation noteNum and hash"));

    for item in &list {
        assert!(
            !item.description.is_empty(),
            "missing description for {}",
            item.node_type
        );
    }
}

#[test]
fn test_pandoc_json_roundtrip_ast() {
    let raw_json = r#"{
  "pandoc-api-version": [1, 23, 1],
  "meta": {
    "title": { "t": "MetaString", "c": "My Document" },
    "lang": { "t": "MetaString", "c": "en" }
  },
  "blocks": [
    {
      "t": "Header",
      "c": [1, ["intro", ["section"], []], [{ "t": "Str", "c": "Introduction" }]]
    },
    {
      "t": "Para",
      "c": [
        { "t": "Str", "c": "Hello" },
        { "t": "Space" },
        { "t": "Emph", "c": [{ "t": "Str", "c": "world" }] },
        { "t": "Str", "c": "!" },
        { "t": "Space" },
        { "t": "Strong", "c": [{ "t": "Str", "c": "Important" }] },
        { "t": "Space" },
        { "t": "Strikeout", "c": [{ "t": "Str", "c": "deleted" }] },
        { "t": "Space" },
        { "t": "Superscript", "c": [{ "t": "Str", "c": "super" }] },
        { "t": "Space" },
        { "t": "Subscript", "c": [{ "t": "Str", "c": "sub" }] },
        { "t": "Space" },
        { "t": "SmallCaps", "c": [{ "t": "Str", "c": "small" }] },
        { "t": "Space" },
        { "t": "Quoted", "c": [{ "t": "DoubleQuote" }, [{ "t": "Str", "c": "quoted" }]] },
        { "t": "Space" },
        { "t": "Code", "c": [["", [], []], "let x = 42;"] },
        { "t": "Space" },
        { "t": "Math", "c": [{ "t": "InlineMath" }, "E = mc^2"] }
      ]
    },
    {
      "t": "BlockQuote",
      "c": [
        {
          "t": "Para",
          "c": [{ "t": "Str", "c": "A" }, { "t": "Space" }, { "t": "Str", "c": "quote" }]
        }
      ]
    },
    {
      "t": "BulletList",
      "c": [
        [{ "t": "Plain", "c": [{ "t": "Str", "c": "Item" }, { "t": "Space" }, { "t": "Str", "c": "1" }] }],
        [{ "t": "Plain", "c": [{ "t": "Str", "c": "Item" }, { "t": "Space" }, { "t": "Str", "c": "2" }] }]
      ]
    },
    {
      "t": "OrderedList",
      "c": [
        [1, { "t": "Decimal" }, { "t": "Period" }],
        [
          [{ "t": "Plain", "c": [{ "t": "Str", "c": "First" }] }],
          [{ "t": "Plain", "c": [{ "t": "Str", "c": "Second" }] }]
        ]
      ]
    },
    {
      "t": "CodeBlock",
      "c": [["main", ["rust"], []], "fn main() {\n    println!(\"hello\");\n}"]
    },
    {
      "t": "HorizontalRule"
    },
    {
      "t": "Para",
      "c": [
        {
          "t": "Link",
          "c": [["", [], []], [{ "t": "Str", "c": "Link" }, { "t": "Space" }, { "t": "Str", "c": "text" }], ["https://example.com", "Title"]]
        },
        { "t": "Space" },
        {
          "t": "Image",
          "c": [["", [], []], [{ "t": "Str", "c": "Alt" }], ["image.png", "Image Title"]]
        }
      ]
    }
  ]
}"#;

    let doc: Pandoc = serde_json::from_str(raw_json).expect("deserialize initial Pandoc JSON");
    assert_eq!(doc.api_version, vec![1, 23, 1]);
    assert_eq!(doc.blocks.len(), 8);

    // 1. Convert Pandoc -> wdconv-ir events
    let arena = Bump::new();
    let report = Report::new();
    let (meta, events) = pandoc_to_events(&arena, &doc, &report, "test.json");
    assert_eq!(meta.title.as_deref(), Some("My Document"));
    assert_eq!(meta.language.as_deref(), Some("en"));
    assert!(!events.is_empty());

    // 2. Convert wdconv-ir events -> Pandoc AST
    let mut conv = IrToPandoc::new(&report, "test.json");
    let roundtripped = conv
        .convert_events(
            events.into_iter().map(Ok),
            meta.title.as_deref(),
            meta.language.as_deref(),
        )
        .expect("convert back to Pandoc");

    // 3. Verify key structure preserved
    assert_eq!(roundtripped.meta.get("title"), doc.meta.get("title"));
    assert_eq!(roundtripped.meta.get("lang"), doc.meta.get("lang"));
    assert_eq!(roundtripped.blocks.len(), doc.blocks.len());

    // Check Header
    match (&roundtripped.blocks[0], &doc.blocks[0]) {
        (Block::Header(l1, a1, inlines1), Block::Header(l2, a2, inlines2)) => {
            assert_eq!(l1, l2);
            assert_eq!(a1.0, a2.0); // ID
            assert_eq!(inlines1, inlines2);
        }
        _ => panic!("Expected Header block"),
    }

    // Check BulletList
    match (&roundtripped.blocks[3], &doc.blocks[3]) {
        (Block::BulletList(items1), Block::BulletList(items2)) => {
            assert_eq!(items1.len(), items2.len());
            assert_eq!(items1, items2);
        }
        _ => panic!("Expected BulletList block"),
    }

    // Check CodeBlock
    match (&roundtripped.blocks[5], &doc.blocks[5]) {
        (Block::CodeBlock(a1, text1), Block::CodeBlock(a2, text2)) => {
            assert_eq!(text1, text2);
            assert_eq!(a1.1, a2.1); // class "rust"
        }
        _ => panic!("Expected CodeBlock block"),
    }

    // Check HorizontalRule
    assert!(matches!(roundtripped.blocks[6], Block::HorizontalRule));
}

#[test]
fn test_pandoc_reader_and_writer_trait() {
    let reader = PandocReader;
    assert_eq!(reader.id(), "pandoc-json");
    assert!(reader.extensions().contains(&"json"));
    assert!(reader.sniff(b"{\"pandoc-api-version\": [1, 23, 1]}"));
    assert!(!reader.sniff(b"# Heading\n"));

    let writer = PandocWriter;
    assert_eq!(writer.id(), "pandoc-json");
    assert!(writer.extensions().contains(&"json"));

    // Test reader.read
    let arena = Bump::new();
    let report = Report::new();
    let root = PathBuf::from(".");
    let ctx = ReadCtx {
        assets: &AssetStore::new(),
        report: &report,
        root: &root,
        base_dir: &root,
        limits: &Limits::default(),
        raw: RawPolicy::default(),
        source: "test.json",
    };

    let sample_json = r#"{
      "pandoc-api-version": [1, 23, 1],
      "meta": { "title": { "t": "MetaString", "c": "Reader Test" } },
      "blocks": [
        { "t": "Para", "c": [{ "t": "Str", "c": "Hello" }] }
      ]
    }"#;

    let out = reader.read(&arena, sample_json, &ctx);
    assert_eq!(out.meta.title.as_deref(), Some("Reader Test"));
    let evs: Vec<_> = out.events.collect();
    assert_eq!(evs.len(), 3); // Start(Paragraph), Atom(Text("Hello")), End(Paragraph)

    // Test writer.write
    struct MockProvider {
        json: String,
    }
    impl ChapterProvider for MockProvider {
        fn with_chapter(
            &self,
            _entry: &ChapterEntry,
            f: &mut dyn for<'x> FnMut(ReadOutput<'x>) -> Result<()>,
        ) -> Result<()> {
            let arena = Bump::new();
            let report = Report::new();
            let root = PathBuf::from(".");
            let ctx = ReadCtx {
                assets: &AssetStore::new(),
                report: &report,
                root: &root,
                base_dir: &root,
                limits: &Limits::default(),
                raw: RawPolicy::default(),
                source: "mock.json",
            };
            let out = PandocReader.read(&arena, &self.json, &ctx);
            f(out)
        }
    }

    let plan = BookPlan {
        meta: Metadata {
            title: "Test Book".into(),
            language: "en".into(),
            ..Default::default()
        },
        chapters: vec![ChapterEntry {
            index: 1,
            source: PathBuf::from("mock.json"),
            dirs: Vec::new(),
            stem: "mock".into(),
            byte_range: None,
        }],
    };

    let provider = MockProvider {
        json: sample_json.to_string(),
    };
    let mut sink = Cursor::new(Vec::new());
    let summary = writer
        .write(&provider, &plan, &AssetStore::new(), &report, &mut sink)
        .expect("write pandoc json");

    assert_eq!(summary.chapters, 1);
    assert!(summary.bytes > 0);

    let written_json = String::from_utf8(sink.into_inner()).expect("utf8 json");
    let deserialized: Pandoc =
        serde_json::from_str(&written_json).expect("deserialized written json");
    assert_eq!(
        deserialized.meta.get("title"),
        Some(&PandocMetaValue::MetaString("Test Book".into()))
    );
    assert_eq!(deserialized.blocks.len(), 1);
}

#[test]
fn test_registries_with_pandoc() {
    let mut reader_reg = ReaderRegistry::with_defaults();
    reader_reg.register(Box::new(PandocReader));

    let mut writer_reg = WriterRegistry::with_defaults();
    writer_reg.register(Box::new(PandocWriter));

    // Reader registry resolution
    let r1 = reader_reg
        .resolve(Some("pandoc-json"), Path::new("dummy"), b"")
        .unwrap();
    assert_eq!(r1.id(), "pandoc-json");

    let r2 = reader_reg
        .resolve(None, Path::new("doc.json"), b"")
        .unwrap();
    assert_eq!(r2.id(), "pandoc-json");

    let r3 = reader_reg
        .resolve(
            None,
            Path::new("doc"),
            b"{\"pandoc-api-version\": [1, 23, 1]}",
        )
        .unwrap();
    assert_eq!(r3.id(), "pandoc-json");

    // Writer registry resolution
    let w1 = writer_reg
        .resolve(Some("pandoc-json"), Path::new("dummy"))
        .unwrap();
    assert_eq!(w1.id(), "pandoc-json");

    let w2 = writer_reg.resolve(None, Path::new("out.json")).unwrap();
    assert_eq!(w2.id(), "pandoc-json");
}

#[test]
fn test_live_pandoc_cli_compatibility() {
    // Check if pandoc CLI is present
    let version_output = Command::new("pandoc").arg("--version").output();
    if version_output.is_err() {
        eprintln!("pandoc not available, skipping live CLI test");
        return;
    }

    let markdown_input = "# Sample Chapter\n\nA paragraph with **bold** text and *italic* text.\n\n* List item 1\n* List item 2\n";

    // 1. Generate Pandoc JSON with pandoc CLI
    let mut child = Command::new("pandoc")
        .args(["-f", "markdown", "-t", "json"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn pandoc");

    use std::io::Write;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(markdown_input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().expect("wait for pandoc");
    assert!(output.status.success());

    let pandoc_json = String::from_utf8(output.stdout).expect("valid utf8 from pandoc");

    // 2. Parse Pandoc JSON using our adapter
    let doc: Pandoc = serde_json::from_str(&pandoc_json).expect("parse CLI json");

    // 3. Convert to wdconv-ir events
    let arena = Bump::new();
    let report = Report::new();
    let (meta, events) = pandoc_to_events(&arena, &doc, &report, "live.json");

    // 4. Convert back to Pandoc JSON
    let mut conv = IrToPandoc::new(&report, "live.json");
    let roundtripped = conv
        .convert_events(
            events.into_iter().map(Ok),
            meta.title.as_deref(),
            meta.language.as_deref(),
        )
        .expect("convert back");

    let emitted_json = serde_json::to_string(&roundtripped).expect("serialize roundtripped");

    // 5. Feed our emitted JSON back to pandoc CLI: pandoc -f json -t markdown
    let mut child2 = Command::new("pandoc")
        .args(["-f", "json", "-t", "markdown"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn pandoc 2");

    child2
        .stdin
        .as_mut()
        .unwrap()
        .write_all(emitted_json.as_bytes())
        .unwrap();
    let output2 = child2.wait_with_output().expect("wait for pandoc 2");
    assert!(
        output2.status.success(),
        "Pandoc failed to parse wdconv emitted JSON: {}",
        String::from_utf8_lossy(&output2.stderr)
    );

    let markdown_out = String::from_utf8(output2.stdout).expect("valid utf8 markdown");
    assert!(markdown_out.contains("Sample Chapter"));
    assert!(markdown_out.contains("**bold**"));
    assert!(markdown_out.contains("*italic*"));
    assert!(markdown_out.contains("List item 1"));
}
