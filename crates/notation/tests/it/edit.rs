use craft_notation::{Editor, NoteRef, PitchChange, Step, import_musicxml};

/// G major: F# from the key, then a natural, a second F (natural by the first), and a tie over
/// the barline.
const SCORE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise><part-list><score-part id="P1"><part-name>Flute</part-name></score-part></part-list>
<part id="P1">
  <measure number="1">
    <attributes><divisions>1</divisions><key><fifths>1</fifths></key></attributes>
    <note default-x="3"><pitch><step>F</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type><accidental>natural</accidental><stem>down</stem></note>
    <note><rest/><duration>1</duration></note>
    <note><pitch><step>F</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type></note>
    <note><pitch><step>A</step><octave>4</octave></pitch><duration>1</duration><tie type="start"/><type>quarter</type><notations><tied type="start"/></notations></note>
  </measure>
  <measure number="2">
    <note><pitch><step>A</step><octave>4</octave></pitch><duration>4</duration><tie type="stop"/><type>whole</type><figured-bass-like/></note>
  </measure>
</part></score-partwise>"#;

fn at(measure: usize, note: usize) -> NoteRef {
    NoteRef { part: 0, measure, note }
}

/// Step, alteration and printed accidental of every note.
fn notes(editor: &Editor) -> Vec<(Step, f32, Option<String>)> {
    let measures = &editor.import().score.parts[0].measures;
    let all = measures.iter().flat_map(|m| m.events.iter().flat_map(|e| &e.notes));
    all.filter_map(|n| n.pitch.map(|p| (p.step, p.alter, n.accidental.clone()))).collect()
}

#[test]
fn an_unedited_file_is_saved_byte_for_byte_plain_and_compressed() {
    let plain = [&[0xEF, 0xBB, 0xBF][..], SCORE.replace('\n', "\r\n").as_bytes()].concat();
    let mut writer = craft_zip::Writer::new();
    let container = r#"<container><rootfiles><rootfile full-path="score.xml"/></rootfiles></container>"#;
    writer.add("META-INF/container.xml", container.as_bytes(), craft_zip::Compression::Deflated).unwrap();
    writer.add("score.xml", SCORE.as_bytes(), craft_zip::Compression::Deflated).unwrap();
    let packed = writer.finish().unwrap();
    for file in [plain, packed] {
        let mut editor = Editor::open(file.clone()).unwrap();
        assert_eq!(editor.save().unwrap(), file);
        editor.change_pitch(at(0, 2), PitchChange::Octave(1)).unwrap();
        assert!(editor.is_modified());
        let edited = import_musicxml(&editor.save().unwrap()).unwrap();
        assert_eq!(edited.score.parts, editor.import().score.parts);
        assert!(editor.undo().unwrap());
        assert_eq!(editor.save().unwrap(), file, "undone edits leave the file as it was");
    }
}

#[test]
fn an_edit_changes_only_the_pitch_and_the_accidental() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    editor.change_pitch(at(0, 0), PitchChange::Step(1)).unwrap();
    let saved = String::from_utf8(editor.save().unwrap()).unwrap();
    let old: Vec<&str> = SCORE.lines().collect();
    let differing: Vec<usize> = saved.lines().enumerate().filter(|(i, line)| old.get(*i) != Some(line)).map(|(i, _)| i).collect();
    // The note that moved, and the F after it, which now needs the natural it relied on.
    assert_eq!(differing.len(), 2, "{saved}");
    assert!(saved.contains(r#"<note default-x="3">"#) && saved.contains("<stem>down</stem>"));
    let notes = notes(&editor);
    assert_eq!(notes[0], (Step::G, 0.0, None));
    assert_eq!(notes[1], (Step::F, 0.0, Some("natural".into())));
}

#[test]
fn a_step_takes_the_key_and_a_semitone_prints_its_accidental() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    editor.change_pitch(at(0, 1), PitchChange::Step(-1)).unwrap();
    assert_eq!(notes(&editor)[1], (Step::E, 0.0, None));
    editor.change_pitch(at(0, 1), PitchChange::Semitone(1)).unwrap();
    assert_eq!(notes(&editor)[1], (Step::E, 1.0, Some("sharp".into())));
    editor.change_pitch(at(0, 1), PitchChange::Semitone(1)).unwrap();
    assert_eq!(notes(&editor)[1].2.as_deref(), Some("double-sharp"));
    assert!(editor.change_pitch(at(0, 1), PitchChange::Semitone(1)).is_err());
    assert!(editor.undo().unwrap() && editor.redo().unwrap());
    assert_eq!(notes(&editor)[1].1, 2.0);
}

#[test]
fn tied_notes_move_together_from_either_end() {
    for chosen in [at(0, 2), at(1, 0)] {
        let mut editor = Editor::open(SCORE.into()).unwrap();
        editor.change_pitch(chosen, PitchChange::Step(1)).unwrap();
        let notes = notes(&editor);
        assert_eq!((notes[2].0, notes[3].0), (Step::B, Step::B));
        assert_eq!(notes[3].2, None);
    }
}
