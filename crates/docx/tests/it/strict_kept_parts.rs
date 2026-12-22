//! A Strict file's kept parts are written with the Transitional main document (not in the Strict
//! namespaces, where a reader sees the footnote separator listings of the settings as no
//! listing), and its Strict document properties parts are recognised, not carried as
//! `word/embeddings/part.xml`.

use std::io::{Read, Write};

const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const W_TRANS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";

fn rels(items: &[(&str, &str, &str)]) -> String {
    let body: String =
        items.iter().map(|(id, kind, target)| format!(r#"<Relationship Id="{id}" Type="{R_STRICT}/{kind}" Target="{target}"/>"#)).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{body}</Relationships>"#
    )
}

fn fixture() -> Vec<u8> {
    let ns = format!(r#"xmlns:w="{W_STRICT}" xmlns:r="{R_STRICT}""#);
    let parts: Vec<(&str, String)> = vec![
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/><Override PartName="/word/webSettings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.webSettings+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/><Override PartName="/docProps/custom.xml" ContentType="application/vnd.openxmlformats-officedocument.custom-properties+xml"/></Types>"#.into(),
        ),
        ("_rels/.rels", rels(&[("rId1", "officeDocument", "word/document.xml"), ("rId2", "extendedProperties", "docProps/app.xml"), ("rId3", "customProperties", "docProps/custom.xml")])),
        (
            "word/_rels/document.xml.rels",
            rels(&[("rId1", "settings", "settings.xml"), ("rId2", "webSettings", "webSettings.xml")]),
        ),
        ("word/document.xml", format!(r#"<w:document {ns}><w:body><w:p><w:r><w:t>Strict</w:t></w:r></w:p></w:body></w:document>"#)),
        (
            "word/settings.xml",
            format!(r#"<w:settings {ns}><w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:doNotAutoCompressPictures/></w:settings>"#),
        ),
        ("word/webSettings.xml", format!(r#"<w:webSettings {ns}><w:optimizeForBrowser/></w:webSettings>"#)),
        (
            "docProps/app.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Properties xmlns="http://purl.oclc.org/ooxml/officeDocument/extendedProperties"><Application>Word</Application></Properties>"#.into(),
        ),
        (
            "docProps/custom.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Properties xmlns="http://purl.oclc.org/ooxml/officeDocument/customProperties" xmlns:vt="http://purl.oclc.org/ooxml/officeDocument/docPropsVTypes"><property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="2" name="Project"><vt:lpwstr>Atlas</vt:lpwstr></property></Properties>"#.into(),
        ),
    ];
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in &parts {
        zw.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(text.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn read_part(zip: &[u8], name: &str) -> Option<String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let mut s = String::new();
    z.by_name(name).ok()?.read_to_string(&mut s).unwrap();
    Some(s)
}

fn names(zip: &[u8]) -> Vec<String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect()
}

#[test]
fn a_strict_files_kept_parts_are_written_transitional() {
    let doc = craft_docx::read(&fixture()).unwrap();
    let mut saved = craft_docx::write(&doc).unwrap();
    for _ in 0..2 {
        let settings = read_part(&saved, "word/settings.xml").unwrap();
        assert!(settings.contains(W_TRANS) && !settings.contains("purl.oclc.org") && settings.contains("doNotAutoCompressPictures"), "{settings}");
        let web = read_part(&saved, "word/webSettings.xml").unwrap();
        assert!(web.contains(W_TRANS) && !web.contains("purl.oclc.org"), "{web}");
        let rels = read_part(&saved, "word/_rels/document.xml.rels").unwrap();
        assert!(!rels.contains("purl.oclc.org"), "{rels}");
        assert!(rels.contains("relationships/webSettings"), "{rels}");
        saved = craft_docx::write(&craft_docx::read(&saved).unwrap()).unwrap();
    }
}

#[test]
fn strict_document_properties_are_read_not_kept_as_embeddings() {
    let doc = craft_docx::read(&fixture()).unwrap();
    assert!(doc.custom_props.iter().any(|p| p.name == "Project"), "{:?}", doc.custom_props);
    let saved = craft_docx::write(&doc).unwrap();
    let all = names(&saved);
    assert!(!all.iter().any(|n| n.starts_with("word/embeddings/")), "{all:?}");
    let custom = read_part(&saved, "docProps/custom.xml").expect("custom properties written");
    assert!(custom.contains("Project") && custom.contains("Atlas"), "{custom}");
    let root = read_part(&saved, "_rels/.rels").unwrap();
    assert!(!root.contains("purl.oclc.org"), "{root}");
}
