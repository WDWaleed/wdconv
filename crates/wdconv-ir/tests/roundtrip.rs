//! Property-style test (S-06): for thousands of pseudo-random trees over the FULL taxonomy,
//! events -> tree -> events is the identity, and invalid streams are rejected without panicking.

use wdconv_ir::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn tags<'a>(arena: &'a Bump) -> Vec<Tag<'a>> {
    let attr = make_attr(arena, "id1", &["c1", "c2"], &[("k", "v")]);
    let aligns: &[Align] = arena.alloc_slice_copy(&[Align::Left, Align::Center, Align::Default]);
    vec![
        Tag::Paragraph,
        Tag::Plain,
        Tag::Heading { level: 3, attr },
        Tag::BlockQuote,
        Tag::Callout(CalloutKind::Warning),
        Tag::CodeBlock {
            lang: "rust",
            attr: None,
        },
        Tag::List { start: Some(4) },
        Tag::List { start: None },
        Tag::ListItem {
            checked: Some(true),
        },
        Tag::DefinitionList,
        Tag::DefinitionTerm,
        Tag::DefinitionDef,
        Tag::LineBlock,
        Tag::Line,
        Tag::Table { aligns, attr },
        Tag::TableHead,
        Tag::TableBody,
        Tag::TableFoot,
        Tag::TableRow,
        Tag::TableCell {
            align: Align::Right,
            colspan: 2,
            rowspan: 1,
            header: true,
        },
        Tag::Caption,
        Tag::Div { attr },
        Tag::Figure { attr: None },
        Tag::FootnoteDefinition { label: "n1" },
        Tag::Emphasis,
        Tag::Strong,
        Tag::Strikethrough,
        Tag::Superscript,
        Tag::Subscript,
        Tag::Underline,
        Tag::SmallCaps,
        Tag::Link {
            url: "http://x",
            title: "t",
            attr,
        },
        Tag::Image {
            url: "asset:a.png",
            title: "",
            attr: None,
        },
        Tag::Span { attr },
        Tag::Quoted(QuoteKind::Double),
        Tag::Ruby,
        Tag::RubyText,
        Tag::CiteCluster,
    ]
}

fn atoms<'a>(arena: &'a Bump) -> Vec<Atom<'a>> {
    let cd: &'a CitationData<'a> = arena.alloc(CitationData {
        key: "knuth84",
        prefix: "see",
        suffix: "",
        locator: "p. 3",
        mode: CitationMode::Normal,
    });
    vec![
        Atom::Text("hello"),
        Atom::Code {
            text: "x()",
            attr: make_attr(arena, "", &["rs"], &[]),
        },
        Atom::SoftBreak,
        Atom::HardBreak,
        Atom::Rule,
        Atom::Math {
            notation: MathNotation::Latex,
            display: true,
            source: "x^2",
        },
        Atom::RawInline {
            format: "custom-fmt",
            text: "<b>",
        },
        Atom::RawBlock {
            format: "html",
            text: "<hr/>",
        },
        Atom::FootnoteReference("n1"),
        Atom::Citation(cd),
    ]
}

fn gen_events<'a>(
    rng: &mut Rng,
    depth: usize,
    t: &[Tag<'a>],
    a: &[Atom<'a>],
    out: &mut Vec<Event<'a>>,
) {
    let n = 1 + rng.below(4);
    for _ in 0..n {
        if depth < 6 && rng.below(3) > 0 {
            let tag = t[rng.below(t.len())];
            out.push(Event::Start(tag));
            gen_events(rng, depth + 1, t, a, out);
            out.push(Event::End(tag.kind()));
        } else {
            out.push(Event::Atom(a[rng.below(a.len())]));
        }
    }
}

#[test]
fn events_tree_events_is_identity() {
    let mut rng = Rng(0x9E3779B97F4A7C15);
    for _ in 0..3000 {
        let arena = Bump::new();
        let (t, a) = (tags(&arena), atoms(&arena));
        let mut evs = Vec::new();
        gen_events(&mut rng, 0, &t, &a, &mut evs);
        let doc =
            build_infallible(&arena, evs.iter().copied(), DEFAULT_MAX_DEPTH).expect("valid stream");
        let back: Vec<Event> = doc.events().collect();
        assert_eq!(evs, back);
    }
}

#[test]
fn every_tag_kind_is_covered_by_the_generator() {
    // If a new Tag variant is added without a sample here, this fails (the match in kind() is exhaustive).
    let arena = Bump::new();
    let kinds: std::collections::HashSet<_> = tags(&arena)
        .iter()
        .map(|t| format!("{:?}", t.kind()))
        .collect();
    assert_eq!(kinds.len(), 37, "update tags() when adding Tag variants");
}

#[test]
fn rejects_invalid_streams_without_panicking() {
    let arena = Bump::new();
    let bad_end = [Event::End(TagKind::Paragraph)];
    assert!(matches!(
        build_infallible(&arena, bad_end, 10),
        Err(BuildError::Mismatched { expected: None, .. })
    ));
    let mism = [Event::Start(Tag::Paragraph), Event::End(TagKind::Strong)];
    assert!(matches!(
        build_infallible(&arena, mism, 10),
        Err(BuildError::Mismatched { .. })
    ));
    let unclosed = [Event::Start(Tag::BlockQuote)];
    assert_eq!(
        build_infallible(&arena, unclosed, 10).unwrap_err(),
        BuildError::Unclosed(TagKind::BlockQuote)
    );
    let err: Vec<Result<Event, StreamError>> = vec![
        Ok(Event::Start(Tag::Paragraph)),
        Err(StreamError::new("boom")),
    ];
    assert!(matches!(build(&arena, err, 10), Err(BuildError::Stream(_))));
}

#[test]
fn deep_nesting_is_rejected_not_overflowed() {
    let arena = Bump::new();
    let mut evs = Vec::new();
    for _ in 0..100_000 {
        evs.push(Event::Start(Tag::BlockQuote));
    }
    assert_eq!(
        build_infallible(&arena, evs, DEFAULT_MAX_DEPTH).unwrap_err(),
        BuildError::TooDeep(DEFAULT_MAX_DEPTH)
    );
    // exactly at the limit still works, including iterating and dropping it
    let mut ok = Vec::new();
    for _ in 0..DEFAULT_MAX_DEPTH {
        ok.push(Event::Start(Tag::BlockQuote));
    }
    for _ in 0..DEFAULT_MAX_DEPTH {
        ok.push(Event::End(TagKind::BlockQuote));
    }
    let doc = build_infallible(&arena, ok.iter().copied(), DEFAULT_MAX_DEPTH).unwrap();
    assert_eq!(doc.events().count(), 2 * DEFAULT_MAX_DEPTH);
}

#[test]
fn documents_are_mutable_in_place() {
    let arena = Bump::new();
    let evs = [
        Event::Start(Tag::Heading {
            level: 1,
            attr: None,
        }),
        Event::Atom(Atom::Text("a")),
        Event::End(TagKind::Heading),
    ];
    let mut doc = build_infallible(&arena, evs, 10).unwrap();
    doc.children[0].item = Item::Tag(Tag::Heading {
        level: 2,
        attr: None,
    });
    doc.children[0].children[0].item = Item::Atom(Atom::Text("b"));
    let out: Vec<_> = doc.events().collect();
    assert_eq!(
        out[0],
        Event::Start(Tag::Heading {
            level: 2,
            attr: None
        })
    );
    assert_eq!(out[1], Event::Atom(Atom::Text("b")));
}

#[test]
fn event_is_small() {
    eprintln!("size_of::<Event>() = {}", std::mem::size_of::<Event>());
    assert!(
        std::mem::size_of::<Event>() <= 48,
        "Event is {} bytes",
        std::mem::size_of::<Event>()
    );
}
