//! Milestone M03 Gate Tests: IR Meta Map, Document integration, SourceMap, and no-leak.

use bumpalo::Bump;
use wdconv_core::front_matter::parse_front_matter;
use wdconv_ir::*;
use wdconv_testkit::Counting;

#[global_allocator]
static ALLOC: Counting = Counting::new();

#[test]
fn test_ir_meta_map_and_document_lookup() {
    let raw = r#"---
title: "Quantum Computation"
category: "Physics"
settings:
  nested: true
  iterations: 100
---
Content
"#;
    let (fm_opt, _) = parse_front_matter(raw).expect("parse front matter");
    let fm = fm_opt.expect("has front matter");

    let arena = Bump::new();
    let meta_map = MetaValue::from_front_matter(&arena, &fm);

    let doc = Document {
        meta: Some(meta_map),
        children: bumpalo::collections::Vec::new_in(&arena),
    };

    assert_eq!(
        doc.get_meta("title"),
        Some(&MetaValue::String("Quantum Computation"))
    );
    assert_eq!(
        doc.get_meta("category"),
        Some(&MetaValue::String("Physics"))
    );

    if let Some(MetaValue::Map(settings)) = doc.get_meta("settings") {
        let nested = settings
            .iter()
            .find(|(k, _)| *k == "nested")
            .map(|(_, v)| v);
        assert_eq!(nested, Some(&MetaValue::Bool(true)));

        let iters = settings
            .iter()
            .find(|(k, _)| *k == "iterations")
            .map(|(_, v)| v);
        assert_eq!(iters, Some(&MetaValue::Number("100")));
    } else {
        panic!("expected settings map");
    }
}

#[test]
fn test_meta_allocation_no_leak_when_arena_dropped() {
    let raw = r#"---
title: "Large Metadata Test"
tags:
  - tag1
  - tag2
  - tag3
nested:
  deep:
    key: "value"
---
Content
"#;
    let (fm_opt, _) = parse_front_matter(raw).expect("parse front matter");
    let fm = fm_opt.expect("has front matter");

    let before = ALLOC.live();

    for _ in 0..2000 {
        let arena = Bump::new();
        let meta_map = MetaValue::from_front_matter(&arena, &fm);
        let doc = Document {
            meta: Some(meta_map),
            children: bumpalo::collections::Vec::new_in(&arena),
        };
        assert!(doc.get_meta("title").is_some());
        drop(doc);
        drop(arena);
    }

    let leaked = ALLOC.live() - before;
    assert!(
        leaked.abs() < 64 * 1024,
        "dropping metadata in arena leaked {leaked} bytes"
    );
}

#[test]
fn test_source_map_side_table() {
    let mut sm = SourceMap::new();
    assert!(sm.is_empty());

    sm.push(Some(Span::new(0, 10, 1, 1)));
    sm.push(None);
    sm.push(Some(Span::new(20, 35, 3, 5)));

    assert_eq!(sm.len(), 3);
    assert_eq!(sm.get(0), Some(Span::new(0, 10, 1, 1)));
    assert_eq!(sm.get(1), None);
    assert_eq!(sm.get(2), Some(Span::new(20, 35, 3, 5)));
    assert_eq!(sm.get(3), None);
}

#[test]
fn test_event_size_strictly_unchanged() {
    let size = std::mem::size_of::<Event>();
    eprintln!("Event size in M03: {} bytes", size);
    assert!(
        size <= 48,
        "M03 invariant violated: Event size grew to {} bytes (must be <= 48)",
        size
    );
}
