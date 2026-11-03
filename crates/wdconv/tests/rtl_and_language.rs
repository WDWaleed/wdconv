use std::fs;
use tempfile::tempdir;
use wdconv::epub::opf::{is_rtl_language, resolve_is_rtl};
use wdconv::options::validate_bcp47_shape;
use wdconv::{ConvertOptions, Direction, Error, WarningKind, convert_dir, plan_dir_with_report};
use zip::ZipArchive;

#[test]
fn test_rtl_language_detection() {
    // Primary subtags
    assert!(is_rtl_language("ar"));
    assert!(is_rtl_language("ar-EG"));
    assert!(is_rtl_language("he"));
    assert!(is_rtl_language("he-IL"));
    assert!(is_rtl_language("iw")); // legacy Hebrew
    assert!(is_rtl_language("fa"));
    assert!(is_rtl_language("fa-IR"));
    assert!(is_rtl_language("ur"));
    assert!(is_rtl_language("ur-PK"));
    assert!(is_rtl_language("ps"));
    assert!(is_rtl_language("yi"));
    assert!(is_rtl_language("ji")); // legacy Yiddish
    assert!(is_rtl_language("ug"));
    assert!(is_rtl_language("sd"));
    assert!(is_rtl_language("ckb"));
    assert!(is_rtl_language("syc"));
    assert!(is_rtl_language("arc"));
    assert!(is_rtl_language("dv"));

    // Script subtags
    assert!(is_rtl_language("pa-Arab"));
    assert!(is_rtl_language("ku-Arab"));
    assert!(is_rtl_language("az-Arab-IR"));

    // Non-RTL languages
    assert!(!is_rtl_language("en"));
    assert!(!is_rtl_language("en-US"));
    assert!(!is_rtl_language("fr-FR"));
    assert!(!is_rtl_language("zh-Hans"));
    assert!(!is_rtl_language("ja"));
    assert!(!is_rtl_language("ko"));
    assert!(!is_rtl_language("de"));
}

#[test]
fn test_direction_resolution() {
    // Auto: inferred from language
    assert!(resolve_is_rtl(Direction::Auto, "ar"));
    assert!(resolve_is_rtl(Direction::Auto, "he"));
    assert!(!resolve_is_rtl(Direction::Auto, "en"));

    // Explicit override: RTL forced
    assert!(resolve_is_rtl(Direction::Rtl, "en"));
    assert!(resolve_is_rtl(Direction::Rtl, "ar"));

    // Explicit override: LTR forced
    assert!(!resolve_is_rtl(Direction::Ltr, "ar"));
    assert!(!resolve_is_rtl(Direction::Ltr, "en"));
}

#[test]
fn test_bcp47_validation_shapes() {
    assert!(validate_bcp47_shape("en"));
    assert!(validate_bcp47_shape("en-US"));
    assert!(validate_bcp47_shape("zh-Hans-CN"));
    assert!(validate_bcp47_shape("sr-Latn-RS"));
    assert!(validate_bcp47_shape("es-419"));
    assert!(validate_bcp47_shape("ar-EG"));
    assert!(validate_bcp47_shape("ast"));
    assert!(validate_bcp47_shape("x-custom"));

    assert!(!validate_bcp47_shape(""));
    assert!(!validate_bcp47_shape("   "));
    assert!(!validate_bcp47_shape("e"));
    assert!(!validate_bcp47_shape("en_US"));
    assert!(!validate_bcp47_shape("en--US"));
    assert!(!validate_bcp47_shape("toolongprimarysubtag"));
    assert!(!validate_bcp47_shape("en-toolongsubtag12345"));
}

#[test]
fn test_empty_language_fails_validation() {
    assert!(matches!(
        ConvertOptions::builder()
            .title("Title")
            .author("Author")
            .language("   ")
            .build(),
        Err(Error::Validation(msg)) if msg.contains("language")
    ));
}

#[test]
fn test_invalid_language_tag_warns_not_fatal() {
    let temp = tempdir().unwrap();
    fs::write(
        temp.path().join("ch1.html"),
        "<html><body><h1>Test</h1></body></html>",
    )
    .unwrap();

    let opts = ConvertOptions::builder()
        .title("Book")
        .author("Author")
        .language("en_US") // Invalid BCP 47 (underscore)
        .build()
        .unwrap();

    let (plan, report) = plan_dir_with_report(temp.path(), &opts).unwrap();
    assert_eq!(plan.entries.len(), 1);

    let lang_warnings: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.kind == WarningKind::InvalidLanguageTag)
        .collect();
    assert_eq!(lang_warnings.len(), 1);
    assert!(lang_warnings[0].message.contains("en_US"));
}

#[test]
fn test_rtl_epub_packaging_attributes() {
    let temp = tempdir().unwrap();
    let out_epub = temp.path().join("rtl_book.epub");
    let input_dir = temp.path().join("input");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(
        input_dir.join("01_intro.html"),
        "<html><body><h1>مقدمة</h1><p>محتوى باللغة العربية</p></body></html>",
    )
    .unwrap();

    let opts = ConvertOptions::builder()
        .title("كتاب تجريبي")
        .author("مؤلف")
        .language("ar")
        .build()
        .unwrap();

    let report = convert_dir(&input_dir, &out_epub, &opts).unwrap();
    assert_eq!(report.chapters, 1);
    assert!(!report.has_warnings());

    // Inspect the generated EPUB ZIP container
    let file = fs::File::open(&out_epub).unwrap();
    let mut zip = ZipArchive::new(file).unwrap();

    // 1. Check content.opf for spine page-progression-direction="rtl"
    {
        let mut opf_file = zip.by_name("OEBPS/content.opf").unwrap();
        let mut opf_xml = String::new();
        std::io::Read::read_to_string(&mut opf_file, &mut opf_xml).unwrap();
        assert!(
            opf_xml.contains(r#"<spine toc="ncx" page-progression-direction="rtl">"#),
            "content.opf spine missing page-progression-direction='rtl':\n{opf_xml}"
        );
    }

    // 2. Check chapter document for dir="rtl" and lang="ar"
    {
        let mut ch_file = zip.by_name("OEBPS/text/0001_intro.xhtml").unwrap();
        let mut ch_xhtml = String::new();
        std::io::Read::read_to_string(&mut ch_file, &mut ch_xhtml).unwrap();
        assert!(
            ch_xhtml.contains(r#"dir="rtl""#),
            "chapter xhtml missing dir='rtl':\n{ch_xhtml}"
        );
        assert!(
            ch_xhtml.contains(r#"lang="ar""#),
            "chapter xhtml missing lang='ar':\n{ch_xhtml}"
        );
    }

    // 3. Check nav.xhtml for dir="rtl"
    {
        let mut nav_file = zip.by_name("OEBPS/nav.xhtml").unwrap();
        let mut nav_xhtml = String::new();
        std::io::Read::read_to_string(&mut nav_file, &mut nav_xhtml).unwrap();
        assert!(
            nav_xhtml.contains(r#"dir="rtl""#),
            "nav.xhtml missing dir='rtl':\n{nav_xhtml}"
        );
    }
}

#[test]
fn test_ltr_explicit_override_on_rtl_language() {
    let temp = tempdir().unwrap();
    let out_epub = temp.path().join("forced_ltr.epub");
    let input_dir = temp.path().join("input");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(
        input_dir.join("01_intro.html"),
        "<html><body><h1>مقدمة</h1></body></html>",
    )
    .unwrap();

    let opts = ConvertOptions::builder()
        .title("Arabic LTR")
        .author("Author")
        .language("ar")
        .direction(Direction::Ltr) // Explicit LTR override
        .build()
        .unwrap();

    convert_dir(&input_dir, &out_epub, &opts).unwrap();

    let file = fs::File::open(&out_epub).unwrap();
    let mut zip = ZipArchive::new(file).unwrap();

    {
        let mut opf_file = zip.by_name("OEBPS/content.opf").unwrap();
        let mut opf_xml = String::new();
        std::io::Read::read_to_string(&mut opf_file, &mut opf_xml).unwrap();
        assert!(
            !opf_xml.contains(r#"page-progression-direction="rtl""#),
            "content.opf should NOT have page-progression-direction='rtl':\n{opf_xml}"
        );
    }

    {
        let mut ch_file = zip.by_name("OEBPS/text/0001_intro.xhtml").unwrap();
        let mut ch_xhtml = String::new();
        std::io::Read::read_to_string(&mut ch_file, &mut ch_xhtml).unwrap();
        assert!(
            !ch_xhtml.contains(r#"dir="rtl""#),
            "chapter xhtml should NOT have dir='rtl':\n{ch_xhtml}"
        );
    }
}
