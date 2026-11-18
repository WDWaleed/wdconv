//! S-05 regression: dropping an arena must release *everything* (the v1 draft leaked ~8 KB per
//! 1,000-inline paragraph because `Vec`s inside arena nodes are never dropped).

use wdconv_ir::*;
use wdconv_testkit::Counting;

#[global_allocator]
static A: Counting = Counting::new();

#[test]
fn dropping_the_arena_releases_everything() {
    let before = A.live();

    for _ in 0..2000 {
        let arena = Bump::new();
        let mut evs = vec![Event::Start(Tag::Paragraph)];
        for i in 0..1000 {
            let s: &str = arena.alloc_str(&format!("word{i}"));
            evs.push(Event::Atom(Atom::Text(s)));
        }
        evs.push(Event::End(TagKind::Paragraph));
        let doc = build_infallible(&arena, evs, DEFAULT_MAX_DEPTH).unwrap();
        assert_eq!(doc.events().count(), 1002);
        drop(doc);
    }
    let leaked = A.live() - before;
    assert!(leaked.abs() < 64 * 1024, "leaked {leaked} bytes");
}
