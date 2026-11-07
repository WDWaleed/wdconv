use std::path::PathBuf;
use wdconv::{ConvertOptions, SectionPages, plan_dir_with_report};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("fixtures")
        .join(name)
}

#[test]
fn test_fixture_flat() {
    let input = fixture_path("flat");
    let opts = ConvertOptions::builder()
        .title("Flat Book")
        .author("Author")
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(&input, &opts).expect("planning flat fixture");

    assert_eq!(report.chapters, 10);
    assert_eq!(report.sections, 0);
    assert_eq!(plan.entries.len(), 10);
    assert_eq!(plan.toc.len(), 10);

    // Verify natural sort order: ch_1, ch_2, ch_3, ..., ch_9, ch_10
    // ch_2 MUST sort before ch_10 (unlike lexicographic sort)
    let titles: Vec<&str> = plan.entries.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles[0], "ch 1");
    assert_eq!(titles[1], "ch 2");
    assert_eq!(titles[9], "ch 10");

    let ch2_idx = plan.entries.iter().position(|e| e.title == "ch 2").unwrap();
    let ch10_idx = plan
        .entries
        .iter()
        .position(|e| e.title == "ch 10")
        .unwrap();
    assert!(ch2_idx < ch10_idx);
}

#[test]
fn test_fixture_volumes() {
    let input = fixture_path("volumes");
    let opts = ConvertOptions::builder()
        .title("Two Volumes")
        .author("Author")
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(&input, &opts).expect("planning volumes fixture");

    assert_eq!(report.sections, 2);
    // vol_1: 01_intro, 02_chapter_1; vol_2: 01_chapter_2, 02_chapter_3
    assert_eq!(report.chapters, 3);
    assert_eq!(plan.toc.len(), 2);

    assert_eq!(plan.toc[0].title, "vol 1");
    assert_eq!(plan.toc[0].children.len(), 2);
    assert_eq!(plan.toc[1].title, "vol 2");
    assert_eq!(plan.toc[1].children.len(), 1);
}

#[test]
fn test_fixture_nested() {
    let input = fixture_path("nested");
    let opts = ConvertOptions::builder()
        .title("Nested Book")
        .author("Author")
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(&input, &opts).expect("planning nested fixture");

    // Preface (root) + vol_1 (section) + intro + arc_1 (section) + ch_01 + ch_02 + arc_2 (section) + ch_03 + vol_2 (section) + ch_01
    // Total sections: vol_1, arc_1, arc_2, vol_2 = 4 sections
    // Total content: preface, intro, ch_01, ch_02, ch_03, ch_01 = 6 chapters
    assert_eq!(report.sections, 4);
    assert_eq!(report.chapters, 6);
    assert_eq!(plan.max_depth, 3);

    // Verify TOC structure
    assert_eq!(plan.toc.len(), 3); // preface, vol_1, vol_2
    assert_eq!(plan.toc[0].title, "preface");
    assert_eq!(plan.toc[1].title, "vol 1");
    assert_eq!(plan.toc[2].title, "vol 2");

    // Children of vol_1: intro, arc_1, arc_2
    let vol1_children = &plan.toc[1].children;
    assert_eq!(vol1_children.len(), 3);
    assert_eq!(vol1_children[0].title, "intro");
    assert_eq!(vol1_children[1].title, "arc 1");
    assert_eq!(vol1_children[2].title, "arc 2");

    // Children of arc_1: ch_01, ch_02
    assert_eq!(vol1_children[1].children.len(), 2);
    assert_eq!(vol1_children[1].children[0].title, "ch 01");
    assert_eq!(vol1_children[1].children[1].title, "ch 02");

    // Verify output paths are sequential text/0001_...
    assert_eq!(plan.entries[0].epub_path, "text/0001_preface.xhtml");
    assert_eq!(plan.entries[1].epub_path, "text/0002_vol-1.xhtml");
    assert_eq!(plan.entries[2].epub_path, "text/0003_intro.xhtml");
    assert_eq!(plan.entries[3].epub_path, "text/0004_arc-1.xhtml");
    assert_eq!(plan.entries[4].epub_path, "text/0005_ch-01.xhtml");
}

#[test]
fn test_fixture_mixed() {
    let input = fixture_path("mixed");
    let opts = ConvertOptions::builder()
        .title("Mixed Book")
        .author("Author")
        .build()
        .unwrap();

    let (plan, _) = plan_dir_with_report(&input, &opts).expect("planning mixed fixture");

    // Mixed has: 00_preface.html, vol_1/, vol_2/, 99_afterword.html
    // Ordered by natural sort: preface -> vol 1 -> vol 2 -> afterword
    assert_eq!(plan.toc.len(), 4);
    assert_eq!(plan.toc[0].title, "preface");
    assert_eq!(plan.toc[1].title, "vol 1");
    assert_eq!(plan.toc[2].title, "vol 2");
    assert_eq!(plan.toc[3].title, "afterword");
}

#[test]
fn test_fixture_too_deep_errors() {
    let input = fixture_path("too_deep");
    let opts = ConvertOptions::builder()
        .title("Too Deep")
        .author("Author")
        .max_depth(32)
        .build()
        .unwrap();

    let err = plan_dir_with_report(&input, &opts).unwrap_err();
    assert!(matches!(err, wdconv::Error::MaxDepthExceeded { .. }));
}

#[test]
fn test_section_pages_none() {
    let input = fixture_path("volumes");
    let opts = ConvertOptions::builder()
        .title("Volumes No Divider")
        .author("Author")
        .section_pages(SectionPages::None)
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(&input, &opts).unwrap();

    // No section divider pages in entries
    assert_eq!(report.sections, 0);
    assert_eq!(report.chapters, 3);
    assert_eq!(plan.entries.len(), 3);

    // But TOC still has 2 sections
    assert_eq!(plan.toc.len(), 2);
    // Section TOC target points to first chapter in that section
    assert_eq!(plan.toc[0].target, plan.toc[0].children[0].target);
}

#[test]
fn test_empty_input_errors() {
    let temp = tempfile::tempdir().unwrap();
    let opts = ConvertOptions::builder()
        .title("Empty")
        .author("Author")
        .build()
        .unwrap();

    let err = plan_dir_with_report(temp.path(), &opts).unwrap_err();
    assert!(matches!(err, wdconv::Error::EmptyInput(_)));
}

#[test]
fn test_fixture_encodings_planning() {
    let input = fixture_path("encodings");
    let opts = ConvertOptions::builder()
        .title("Encodings")
        .author("Author")
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(&input, &opts).unwrap();
    assert_eq!(report.chapters, 3);
    assert_eq!(plan.entries.len(), 3);
    assert_eq!(plan.toc.len(), 3);
}

#[test]
fn test_fixture_rtl_planning() {
    let input = fixture_path("rtl");
    let opts = ConvertOptions::builder()
        .title("كتاب تجريبي")
        .author("مؤلف")
        .language("ar")
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(&input, &opts).unwrap();
    assert_eq!(report.chapters, 2);
    assert_eq!(plan.entries.len(), 2);
    assert_eq!(plan.toc.len(), 2);
}

#[test]
fn test_fixture_empty_body_planning() {
    let input = fixture_path("empty_body");
    let opts = ConvertOptions::builder()
        .title("Empty Bodies")
        .author("Author")
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(&input, &opts).unwrap();
    assert_eq!(report.chapters, 2);
    assert_eq!(plan.entries.len(), 2);
    assert_eq!(plan.toc.len(), 2);
}
