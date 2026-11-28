use std::path::Path;
use wdconv_writers::WriterRegistry;

#[test]
fn test_writer_registry_resolution() {
    let reg = WriterRegistry::with_defaults();

    // 1. Explicit ID
    let w1 = reg.resolve(Some("epub"), Path::new("out.unknown")).unwrap();
    assert_eq!(w1.id(), "epub");
    let w2 = reg
        .resolve(Some("typst"), Path::new("out.unknown"))
        .unwrap();
    assert_eq!(w2.id(), "typst");
    let w3 = reg
        .resolve(Some("epub3"), Path::new("out.unknown"))
        .unwrap();
    assert_eq!(w3.id(), "epub");
    let w4 = reg.resolve(Some("typ"), Path::new("out.unknown")).unwrap();
    assert_eq!(w4.id(), "typst");

    // 2. Extension
    let w5 = reg.resolve(None, Path::new("book.epub")).unwrap();
    assert_eq!(w5.id(), "epub");
    let w6 = reg.resolve(None, Path::new("book.typ")).unwrap();
    assert_eq!(w6.id(), "typst");
    let w7 = reg.resolve(None, Path::new("book.docx")).unwrap();
    assert_eq!(w7.id(), "docx");
    let w8 = reg.resolve(None, Path::new("book.tex")).unwrap();
    assert_eq!(w8.id(), "latex");

    // 3. Unknown explicit ID fails naming choices
    let err1 = reg.resolve(Some("pdf"), Path::new("out.pdf")).unwrap_err();
    assert!(err1.to_string().contains("unknown output format `pdf`"));
    assert!(err1.to_string().contains("epub, typst"));

    // 4. Unknown extension fails naming choices
    let err2 = reg.resolve(None, Path::new("book.xyz")).unwrap_err();
    assert!(err2.to_string().contains("cannot infer format from `.xyz`"));
    assert!(err2.to_string().contains("epub|typst"));

    // 5. No extension fails
    let err3 = reg.resolve(None, Path::new("book")).unwrap_err();
    assert!(err3.to_string().contains("output has no extension"));
}
