//! A reply to a comment stands on the comment's range in the file, as Word writes it: its own
//! `commentRangeStart`/`commentRangeEnd` and `commentReference`. Replies made here have no range
//! of their own in the document model, and neither do those read from a file that has them
//! (Word's): the writer puts them beside the comment's.

use std::io::Read;

use craft_wordmodel::{CharProps, Comment, Document, InlineObject, Paragraph, Part, PartKind, Path, Pos, StoryRef, para_block};

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
    xml
}

/// "one two three" with comment 0 on "two", and replies 1 and 2 to it.
fn commented() -> Document {
    let mut d = Document::from_text("one two three");
    for (id, parent) in [(0u32, None), (1, Some(0)), (2, Some(0))] {
        let part = id + 100;
        let text = Paragraph::with_text(&format!("comment {id}"), CharProps::default());
        d.parts.insert(part, Part { kind: PartKind::Comment, blocks: vec![para_block(text)], ..Default::default() });
        d.comments.insert(id, Comment { part, parent, ..Default::default() });
    }
    let c = CharProps::default();
    d.insert_object(&Pos { story: StoryRef::Body, path: Path::top(0), off: 7 }, InlineObject::CommentEnd { id: 0 }, &c).unwrap();
    d.insert_object(&Pos { story: StoryRef::Body, path: Path::top(0), off: 4 }, InlineObject::CommentStart { id: 0 }, &c).unwrap();
    d
}

fn markers(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tag in ["w:commentRangeStart", "w:commentRangeEnd", "w:commentReference"] {
        let mut rest = xml;
        while let Some(i) = rest.find(&format!("<{tag} ")) {
            rest = &rest[i..];
            let id = rest.split("w:id=\"").nth(1).and_then(|s| s.split('"').next()).unwrap_or("?");
            out.push(format!("{tag} {id}"));
            rest = &rest[1..];
        }
    }
    out
}

#[test]
fn a_reply_made_here_is_written_on_its_comments_range() {
    let bytes = craft_docx::write(&commented()).unwrap();
    let xml = part(&bytes, "word/document.xml");
    // Starts together, ends together, each with the reference after it, the comment first.
    let order: Vec<&str> =
        ["<w:commentRangeStart w:id=\"0\"/><w:commentRangeStart w:id=\"1\"/><w:commentRangeStart w:id=\"2\"/>", "two"].into_iter().collect();
    assert!(xml.find(order[0]).is_some_and(|a| xml[a..].contains(order[1])), "the starts are together before the text: {xml}");
    let end = xml.find("<w:commentRangeEnd w:id=\"0\"/>").expect("the comment's end");
    let tail = &xml[end..];
    let (r0, e1, r1, e2, r2) = (
        tail.find("<w:commentReference w:id=\"0\"/>"),
        tail.find("<w:commentRangeEnd w:id=\"1\"/>"),
        tail.find("<w:commentReference w:id=\"1\"/>"),
        tail.find("<w:commentRangeEnd w:id=\"2\"/>"),
        tail.find("<w:commentReference w:id=\"2\"/>"),
    );
    let all = [r0, e1, r1, e2, r2].map(|p| p.expect("every marker is written"));
    assert!(all.windows(2).all(|w| w[0] < w[1]), "ends and references follow in order: {all:?}");
}

#[test]
fn the_ranges_survive_a_save_and_a_reopen_without_doubling() {
    let first = craft_docx::write(&commented()).unwrap();
    let doc = craft_docx::read(&first).unwrap();
    let links: Vec<_> = doc.comments.iter().map(|(id, c)| (*id, c.parent)).collect();
    assert_eq!(links, vec![(0, None), (1, Some(0)), (2, Some(0))], "the thread is kept");
    let objects = doc.body[0].as_para().unwrap().objects.clone();
    assert_eq!(objects.len(), 2, "only the comment's own range is in the text: {objects:?}");
    let second = craft_docx::write(&doc).unwrap();
    assert_eq!(
        markers(&part(&first, "word/document.xml")),
        markers(&part(&second, "word/document.xml")),
        "a reply that has its range in the file is not given a second one"
    );
    let third = craft_docx::write(&craft_docx::read(&second).unwrap()).unwrap();
    assert_eq!(markers(&part(&second, "word/document.xml")), markers(&part(&third, "word/document.xml")));
}
