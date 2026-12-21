//! Range markers between a table's rows and cells (Word writes a bookmark that starts in a
//! cell and ends with the row that way).
use std::io::{Read, Write};

fn package(body: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let document = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    for (name, xml) in [
        ("word/document.xml", document.as_str()),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="main" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn saved_xml(bytes: &[u8]) -> String {
    let doc = craft_docx::read(bytes).unwrap();
    let saved = craft_docx::write(&doc).unwrap();
    let mut xml = String::new();
    zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap().by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    xml
}

#[test]
fn bookmarks_keep_their_ends_when_they_stand_between_rows_and_cells() {
    let cell = |inside: &str, text: &str| format!("<w:tc><w:p>{inside}<w:r><w:t>{text}</w:t></w:r></w:p></w:tc>");
    let start = |id: u32, name: &str| format!(r#"<w:bookmarkStart w:id="{id}" w:name="{name}"/>"#);
    let end = |id: u32| format!(r#"<w:bookmarkEnd w:id="{id}"/>"#);
    let table = format!(
        "<w:tbl><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid><w:tr>{a}{e1}{b}</w:tr>{e2}{collapsed}<w:tr>{c}{d}{e3}</w:tr>{e4}</w:tbl>",
        a = cell(&start(1, "betweenCells"), "A"),
        e1 = end(1),
        b = cell(&(start(2, "betweenRows") + &start(3, "afterLastCell") + &start(4, "afterLastRow")), "B"),
        e2 = end(2),
        collapsed = start(5, "collapsed") + &end(5),
        c = cell("", "C"),
        d = cell("", "D"),
        e3 = end(3),
        e4 = end(4),
    );
    let xml = saved_xml(&package(&table));
    assert_eq!(xml.matches("<w:bookmarkStart ").count(), 5, "{xml}");
    assert_eq!(xml.matches("<w:bookmarkEnd ").count(), 5, "{xml}");
    // Each end stays on its side of the text it followed or preceded.
    let at = |needle: &str| xml.find(needle).unwrap_or_else(|| panic!("{needle} in {xml}"));
    let end_of = |name: &str| {
        let tail = &xml[..at(&format!("w:name=\"{name}\""))];
        let from = tail.rfind("w:id=\"").unwrap() + 6;
        let id = tail[from..].split('"').next().unwrap();
        at(&format!("<w:bookmarkEnd w:id=\"{id}\""))
    };
    assert!(end_of("betweenCells") < at(">B<"), "{xml}");
    assert!(end_of("betweenRows") > at(">B<") && end_of("betweenRows") < at(">C<"), "{xml}");
    assert!(end_of("afterLastCell") > at(">D<"), "{xml}");
    assert!(end_of("afterLastRow") > at(">D<"), "{xml}");
    assert!(at("w:name=\"collapsed\"") < end_of("collapsed"), "{xml}");
}
