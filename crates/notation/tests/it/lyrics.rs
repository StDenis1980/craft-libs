//! Words of a song laid under the notes.

use craft_notation::{EditError, Editor, Language, NoteRef};

fn quarter(step: &str, tie: &str, lyric: &str) -> String {
    format!("<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>1</duration><type>quarter</type>{tie}{lyric}</note>")
}

fn rest() -> String {
    "<note><rest/><duration>1</duration><type>quarter</type></note>".into()
}

/// Two measures of four quarters: C D E F, then G, a rest, A tied to A, B.
fn song() -> Editor {
    let first: String = ["C", "D", "E", "F"].iter().map(|s| quarter(s, "", "")).collect();
    let second = format!(
        "{}{}{}{}{}",
        quarter("G", "", ""),
        rest(),
        quarter("A", r#"<tie type="start"/>"#, ""),
        quarter("A", r#"<tie type="stop"/>"#, ""),
        quarter("B", "", "")
    );
    let xml = format!(
        "<score-partwise><part-list><score-part id=\"P1\"><part-name>V</part-name></score-part></part-list><part id=\"P1\">\
         <measure number=\"1\"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>{first}</measure>\
         <measure number=\"2\">{second}</measure></part></score-partwise>"
    );
    Editor::open(xml.into_bytes()).unwrap()
}

fn start() -> NoteRef {
    NoteRef { part: 0, measure: 0, note: 0 }
}

fn sung(editor: &Editor, verse: &str) -> Vec<String> {
    let part = &editor.import().score.parts[0];
    part.measures
        .iter()
        .flat_map(|m| m.events.iter())
        .filter(|e| !e.notes.is_empty())
        .map(|e| e.lyrics.iter().find(|l| l.verse == verse).map(|l| format!("{}:{}", l.syllabic, l.text)).unwrap_or_default())
        .collect()
}

#[test]
fn words_with_and_without_typed_hyphens_give_the_same_result() {
    let mut plain = song();
    let mut typed = song();
    plain.distribute_lyrics(start(), "вечірня зоря", Language::Auto, 1, false).unwrap();
    typed.distribute_lyrics(start(), "ве-чір-ня зо-ря", Language::Auto, 1, false).unwrap();
    assert_eq!(sung(&plain, "1"), sung(&typed, "1"));
    assert_eq!(sung(&plain, "1")[..4], ["begin:ве", "middle:чір", "end:ня", "begin:зо"]);
}

#[test]
fn rests_and_the_end_of_a_tie_get_no_syllable_and_the_rest_is_reported() {
    let mut editor = song();
    let plan = editor.distribute_lyrics(start(), "one two three four five six seven eight", Language::Spanish, 1, false).unwrap();
    // Seven notes sing: the rest and the tied A do not.
    assert_eq!(plan.placed.len(), 7);
    let all = sung(&editor, "1");
    assert!(all[6].is_empty(), "the tied note stays bare: {all:?}");
    assert!(!plan.surplus.is_empty());
    assert_eq!(plan.bare, 0);
}

#[test]
fn too_few_words_leave_notes_bare_and_say_how_many() {
    let mut editor = song();
    let plan = editor.distribute_lyrics(start(), "la la la", Language::Spanish, 1, false).unwrap();
    assert_eq!(plan.placed.len(), 3);
    assert!(plan.surplus.is_empty());
    assert!(plan.bare > 0);
}

#[test]
fn a_preview_changes_nothing_and_old_words_are_replaced_only_when_allowed() {
    let mut editor = song();
    let before = xml(&editor);
    let plan = editor.plan_lyrics(start(), "la la la la", Language::Spanish, 1).unwrap();
    assert_eq!(plan.placed.len(), 4);
    assert_eq!(xml(&editor), before);
    editor.distribute_lyrics(start(), "la la la la", Language::Spanish, 1, false).unwrap();
    let again = editor.distribute_lyrics(start(), "no no no no", Language::Spanish, 1, false);
    assert!(matches!(again, Err(EditError::LyricsInTheWay)));
    let done = editor.distribute_lyrics(start(), "no no no no", Language::Spanish, 1, true).unwrap();
    assert_eq!(done.replaced, 4);
    assert!(sung(&editor, "1")[0].ends_with("no"));
}

#[test]
fn another_verse_leaves_the_first_alone_and_one_undo_takes_it_back() {
    let mut editor = song();
    editor.distribute_lyrics(start(), "uno dos tres cuatro", Language::Spanish, 1, false).unwrap();
    let first = sung(&editor, "1");
    let text = xml(&editor);
    editor.distribute_lyrics(start(), "a b c d", Language::Spanish, 2, false).unwrap();
    assert_eq!(sung(&editor, "1"), first);
    assert_eq!(sung(&editor, "2")[0], "single:a");
    assert!(editor.undo().unwrap());
    assert_eq!(xml(&editor), text);
}

#[test]
fn an_underscore_holds_a_note_with_a_line_from_the_syllable_before() {
    let mut editor = song();
    editor.distribute_lyrics(start(), "ho _ la", Language::Spanish, 1, false).unwrap();
    let all = sung(&editor, "1");
    assert_eq!(all[0], "single:ho");
    assert!(all[1].is_empty());
    assert_eq!(all[2], "single:la");
    assert!(xml(&editor).contains("<extend/>"));
}

#[test]
fn no_words_is_refused_and_the_score_is_left_alone() {
    let mut editor = song();
    let before = xml(&editor);
    assert!(matches!(editor.distribute_lyrics(start(), "  - ", Language::Auto, 1, false), Err(EditError::NoWords)));
    assert!(matches!(editor.distribute_lyrics(start(), "a", Language::Auto, 12, false), Err(EditError::Unwritable)));
    assert_eq!(xml(&editor), before);
}

fn xml(editor: &Editor) -> String {
    String::from_utf8(editor.save().unwrap()).unwrap()
}
