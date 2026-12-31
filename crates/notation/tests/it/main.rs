use craft_notation::{ChangeKind, DirectionKind, Editor, Error, NoteRef, Step, Time, chord_text, import_musicxml};

mod edit;
mod lyrics;
mod meter;
mod passage;
mod single;

const DUET: &str = include_str!("data/duet.musicxml");

fn time(num: u64, den: u64) -> Option<Time> {
    Time::new(num, den)
}

#[test]
fn voices_chords_tuplets_and_skipped_elements() {
    let import = import_musicxml(DUET.as_bytes()).unwrap();
    let part = &import.score.parts[0];
    assert_eq!((import.score.title.as_str(), part.name.as_str(), part.staves), ("Test duet", "Piano", 2));
    let measure = &part.measures[0];
    assert!(measure.changes.iter().any(|c| c.kind == ChangeKind::Meter { beats: vec![3], beat_type: 4 }));

    let events = &measure.events;
    assert_eq!(events.len(), 6, "the chord note joins its event");
    assert!(events[4].hidden && !events[5].hidden);
    // Three triplet eighths fill one quarter exactly.
    assert_eq!(Some(events[3].onset), time(1, 4));
    assert_eq!(events[3].notes.len(), 2);
    assert!(events[3].notes[0].tie_start);
    // `backup` returns the second voice to the barline.
    assert_eq!((events[5].onset, events[5].staff, Some(events[5].duration)), (Time::ZERO, 2, time(3, 4)));

    let skipped: Vec<&str> = import.skipped.iter().map(|s| s.element.as_str()).collect();
    assert_eq!(skipped, ["figured-bass"]);
}

#[test]
fn chord_symbols_transposition_pedal_and_offset() {
    let import = import_musicxml(DUET.as_bytes()).unwrap();
    let measure = &import.score.parts[0].measures[0];
    let chord = &measure.harmonies[0];
    assert_eq!((chord.kind.as_str(), chord.bass.is_some(), chord.degrees.len()), ("dominant", true, 1));
    assert!(measure.changes.iter().any(|c| matches!(c.kind, ChangeKind::Transpose { chromatic: -2, .. })));
    let pedal = measure.directions.iter().find(|d| matches!(d.kind, DirectionKind::Pedal { .. })).unwrap();
    // Written at the end of the bar, moved back one quarter by `offset`.
    assert_eq!(Some(pedal.onset), time(1, 2));
}

#[test]
fn reads_what_craft_score_writes() {
    let part = craft_score::Part {
        name: "Flute".into(),
        bass: false,
        measures: vec![craft_score::Measure {
            numerator: 2,
            denominator: 4,
            items: vec![craft_score::Item { pitches: vec![61, 64], units: 8, tie_start: vec![], tie_stop: vec![] }],
        }],
    };
    let setup =
        craft_score::ScoreSetup { software: "test".into(), title: "Round".into(), composer: "Us".into(), bars_per_system: 4, show_track_names: true };
    let xml = craft_score::musicxml(&[part], &setup).unwrap();
    let import = import_musicxml(xml.as_bytes()).unwrap();
    assert_eq!((import.score.title.as_str(), import.score.composer.as_str()), ("Round", "Us"));
    let events = &import.score.parts[0].measures[0].events;
    assert_eq!((events.len(), events[0].notes.len(), Some(events[0].duration)), (1, 2, time(1, 2)));
}

/// An `.mxl` holding `score` where its container says it is.
fn mxl(named: &str, score: &[u8]) -> Vec<u8> {
    let container = format!(r#"<container><rootfiles><rootfile full-path="{named}"/></rootfiles></container>"#);
    let mut writer = craft_zip::Writer::new();
    writer.add("META-INF/container.xml", container.as_bytes(), craft_zip::Compression::Deflated).unwrap();
    writer.add("music/score.xml", score, craft_zip::Compression::Deflated).unwrap();
    writer.finish().unwrap()
}

#[test]
fn reads_the_score_a_compressed_file_names() {
    let packed = import_musicxml(&mxl("music/score.xml", DUET.as_bytes())).unwrap();
    assert_eq!(packed.score, import_musicxml(DUET.as_bytes()).unwrap().score);
    assert!(matches!(import_musicxml(&mxl("elsewhere.xml", DUET.as_bytes())), Err(Error::NoScore)));
}

#[test]
fn refuses_what_it_cannot_read_whole() {
    assert!(matches!(import_musicxml(b"PK\x03\x04rest"), Err(Error::Archive(_))), "a cut-off .mxl is refused");
    assert!(matches!(import_musicxml(b"<score-timewise/>"), Err(Error::NotPartwise(_))));
    let cut = &DUET.as_bytes()[..DUET.find("<backup>").unwrap()];
    assert!(matches!(import_musicxml(cut), Err(Error::Xml(_))), "a cut-off file is not a shorter score");
}

/// Damaged and hostile input returns; it never panics.
#[test]
fn hostile_input_sweep() {
    let bytes = DUET.as_bytes();
    for at in (0..bytes.len()).step_by(7) {
        let _ = import_musicxml(&bytes[..at]);
        let mut damaged = bytes.to_vec();
        damaged[at] = b'<';
        let _ = import_musicxml(&damaged);
    }
    let huge = u64::MAX.to_string();
    for (from, to) in [
        ("<divisions>6</divisions>", "<divisions>0</divisions>".to_string()),
        ("<divisions>6</divisions>", format!("<divisions>{huge}</divisions>")),
        ("<duration>12</duration>", format!("<duration>{huge}</duration>")),
        ("<duration>18</duration></backup>", "<duration>999999</duration></backup>".to_string()),
        ("<duration>2</duration>", "<duration>-2</duration>".to_string()),
    ] {
        assert!(import_musicxml(DUET.replacen(from, &to, 1).as_bytes()).is_err(), "{to}");
    }
    // A bar no music has would hang the layout and every edit.
    for element in ["<note><rest/><duration>0</duration></note>", "<direction><direction-type><words>a</words></direction-type></direction>"] {
        let crowded = DUET.replacen("</measure>", &format!("{}</measure>", element.repeat(5000)), 1);
        assert!(import_musicxml(crowded.as_bytes()).is_err(), "{element}");
    }
}

#[test]
fn an_instrument_joins_with_the_key_it_reads_and_leaves_again() {
    use craft_notation::{ChangeKind, Editor, INSTRUMENTS, NewScore, new_score};
    let piano = &INSTRUMENTS[0];
    let text =
        new_score(&NewScore { title: "T", composer: "", parts: vec![(piano, "Piano".into())], fifths: 0, beats: 3, beat_type: 4, measures: 3 })
            .unwrap();
    let mut editor = Editor::open(text.into_bytes()).unwrap();
    let trumpet = INSTRUMENTS.iter().find(|i| i.id == "trumpet").unwrap();
    assert!(editor.remove_part(0).is_err(), "the only part stays");
    editor.add_part(trumpet, "Trumpet").unwrap();
    let parts = &editor.import().score.parts;
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].measures.len(), parts[0].measures.len());
    let keys = parts[1].measures[0].changes.iter().find_map(|c| match c.kind {
        ChangeKind::Key { fifths, .. } => Some(fifths),
        _ => None,
    });
    assert_eq!(keys, Some(2), "a B flat trumpet reads two sharps over a concert C");
    editor.remove_part(0).unwrap();
    assert_eq!(editor.import().score.parts[0].name, "Trumpet");
    editor.undo().unwrap();
    assert_eq!(editor.import().score.parts.len(), 2);
}

#[test]
fn keys_meters_dynamics_and_slurs_are_written_and_read_back() {
    use craft_notation::{ChangeKind, DirectionKind, Editor, INSTRUMENTS, NewScore, NoteRef, Step, new_score};
    let trumpet = INSTRUMENTS.iter().find(|i| i.id == "trumpet").unwrap();
    let text = new_score(&NewScore {
        title: "T",
        composer: "",
        parts: vec![(&INSTRUMENTS[0], "Piano".into()), (trumpet, "Trumpet".into())],
        fifths: 0,
        beats: 4,
        beat_type: 4,
        measures: 4,
    })
    .unwrap();
    let mut editor = Editor::open(text.into_bytes()).unwrap();
    let at = |measure, note| NoteRef { part: 0, measure, note };
    for note in 0..3 {
        editor.write(at(0, note), Step::F, Some((craft_notation::NoteValue::Quarter, 0))).unwrap();
    }
    let key = |editor: &Editor, part: usize, measure: usize| {
        editor.import().score.parts[part].measures[measure].changes.iter().find_map(|c| match c.kind {
            ChangeKind::Key { fifths, .. } => Some(fifths),
            _ => None,
        })
    };
    let pitch = |editor: &Editor| editor.import().score.parts[0].measures[0].events[0].notes[0].pitch.unwrap();
    let before = pitch(&editor);
    editor.set_key(0, 0, 2).unwrap();
    assert_eq!((key(&editor, 0, 0), key(&editor, 1, 0)), (Some(2), Some(4)));
    assert_eq!(pitch(&editor), before, "a new key leaves the notes where they sound");
    let accidental = editor.import().score.parts[0].measures[0].events[0].notes[0].accidental.clone();
    assert_eq!(accidental.as_deref(), Some("natural"), "F under two sharps needs a natural");

    editor.set_meter(2, 3, 4).unwrap();
    let held = |editor: &Editor, measure: usize| editor.import().score.parts[0].measures[measure].events[0].duration;
    assert_eq!(held(&editor, 2), held(&editor, 3));
    assert_ne!(held(&editor, 2), held(&editor, 1));

    let marks = |editor: &Editor| {
        let directions = &editor.import().score.parts[0].measures[0].directions;
        directions.iter().filter_map(|d| if let DirectionKind::Dynamic(n) = &d.kind { Some(n.clone()) } else { None }).collect::<Vec<_>>()
    };
    editor.set_dynamic(at(0, 1), Some("p")).unwrap();
    editor.set_dynamic(at(0, 1), Some("f")).unwrap();
    assert_eq!(marks(&editor), ["f"]);
    editor.set_dynamic(at(0, 1), Some("f")).unwrap();
    assert!(marks(&editor).is_empty());

    let slurred = |editor: &Editor| {
        let events = &editor.import().score.parts[0].measures[0].events;
        events.iter().map(|e| e.slurs.len()).collect::<Vec<_>>()
    };
    editor.slur(at(0, 0)).unwrap();
    assert_eq!(&slurred(&editor)[..3], [1, 1, 0]);
    editor.slur(at(0, 0)).unwrap();
    assert_eq!(&slurred(&editor)[..3], [1, 0, 1]);
    editor.unslur(at(0, 1)).unwrap();
    assert_eq!(&slurred(&editor)[..3], [0, 0, 0]);
}

/// Every editing action on one piece: what is saved must read back the same, and undoing
/// everything must give the empty score again.
#[test]
fn a_piece_written_with_every_action_survives_saving_and_undo() {
    use craft_notation::{Editor, INSTRUMENTS, NewScore, NoteRef, NoteValue, PitchChange, Step, new_score};
    let instrument = |id: &str| INSTRUMENTS.iter().find(|i| i.id == id).unwrap();
    let text = new_score(&NewScore {
        title: "Étude & <test>",
        composer: "A \"B\"",
        parts: vec![(instrument("piano"), "Piano".into())],
        fifths: 0,
        beats: 4,
        beat_type: 4,
        measures: 16,
    })
    .unwrap();
    let mut editor = Editor::open(text.into_bytes()).unwrap();
    let empty = editor.import().score.clone();
    editor.add_part(instrument("trumpet"), "Trumpet (B♭)").unwrap();
    // Meters are set while the measures are still empty.
    editor.set_meter(12, 3, 4).unwrap();
    editor.set_key(8, 0, -3).unwrap();

    let at = |part, measure, note| NoteRef { part, measure, note };
    let quarter = Some((NoteValue::Quarter, 0));
    let steps = [Step::C, Step::D, Step::E, Step::F, Step::G, Step::A, Step::B];
    for part in 0..2 {
        for measure in 0..16 {
            let beats = if measure >= 12 { 3 } else { 4 };
            for beat in 0..beats {
                let step = steps[(measure + beat + part) % 7];
                editor.write(at(part, measure, beat), step, quarter).unwrap_or_else(|e| panic!("{part}:{measure}:{beat} {e}"));
            }
        }
    }
    // A dotted note, a half, a triplet, a rest and a deleted note.
    editor.delete(at(0, 1, 1)).unwrap();
    editor.set_length(at(0, 1, 0), NoteValue::Quarter, 1).unwrap();
    editor.delete(at(0, 2, 1)).unwrap();
    editor.set_length(at(0, 2, 0), NoteValue::Half, 0).unwrap();
    editor.triplet(at(0, 3, 0)).unwrap();
    editor.change_pitch(at(0, 3, 1), PitchChange::Letter(Step::G)).unwrap();
    editor.change_pitch(at(0, 3, 2), PitchChange::Letter(Step::A)).unwrap();
    editor.write_rest(at(1, 3, 3), None).unwrap();
    // Chords, a tie across a barline, accidentals and an octave.
    editor.add_to_chord(at(0, 4, 0), Step::E).unwrap();
    editor.add_to_chord(at(0, 4, 0), Step::G).unwrap();
    editor.delete(at(1, 5, 0)).unwrap();
    editor.tie(at(1, 4, 3)).unwrap();
    editor.change_pitch(at(1, 6, 0), PitchChange::Semitone(1)).unwrap();
    editor.change_pitch(at(1, 6, 1), PitchChange::Octave(1)).unwrap();
    // Slurs, one of them over a barline, and dynamics in both parts.
    editor.slur(at(0, 6, 0)).unwrap();
    editor.slur(at(0, 6, 0)).unwrap();
    editor.slur(at(1, 9, 3)).unwrap();
    for (part, measure, mark) in [(0, 0, "mf"), (0, 8, "pp"), (1, 0, "f"), (1, 12, "ff")] {
        editor.set_dynamic(at(part, measure, 0), Some(mark)).unwrap();
    }
    editor.append_measure().unwrap();
    editor.append_measure().unwrap();
    editor.remove_last_measure().unwrap();

    let written = editor.import().score.clone();
    let skipped = editor.import().skipped.clone();
    assert!(skipped.is_empty(), "{skipped:?}");
    let saved = editor.save().unwrap();
    let again = Editor::open(saved).unwrap();
    assert_eq!(again.import().score, written);
    assert!(again.import().skipped.is_empty());
    assert_eq!(written.parts.len(), 2);
    assert_eq!(written.parts[0].measures.len(), 17);

    let mut steps_back = 0;
    while editor.undo().unwrap() {
        steps_back += 1;
        assert!(steps_back < 500);
    }
    assert_eq!(editor.import().score, empty);
    while editor.redo().unwrap() {}
    assert_eq!(editor.import().score, written);
}

#[test]
fn words_and_chord_symbols_are_typed_over_notes() {
    let note = "<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>";
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>Voice</part-name></score-part></part-list><part id="P1">
<measure number="1"><attributes><divisions>1</divisions></attributes>{note}{note}</measure></part></score-partwise>"#
    );
    let mut editor = Editor::open(xml.into_bytes()).unwrap();
    let at = |note| NoteRef { part: 0, measure: 0, note };
    editor.set_lyric(at(0), "so-").unwrap();
    editor.set_lyric(at(1), "le").unwrap();
    editor.set_chord_symbol(at(1), "F#m7/C#").unwrap();
    editor.set_chord_symbol(at(1), "Bb").unwrap();
    let measure = &editor.import().score.parts[0].measures[0];
    let sung: Vec<_> = measure.events.iter().flat_map(|e| &e.lyrics).map(|l| (l.text.as_str(), l.syllabic.as_str())).collect();
    assert_eq!(sung, [("so", "begin"), ("le", "end")]);
    assert_eq!(measure.harmonies.iter().map(chord_text).collect::<Vec<_>>(), ["Bb"]);
    assert!(editor.set_chord_symbol(at(0), "hello").is_err());
    editor.set_chord_symbol(at(1), "").unwrap();
    editor.set_lyric(at(0), "").unwrap();
    let measure = &editor.import().score.parts[0].measures[0];
    assert!(measure.harmonies.is_empty());
    assert_eq!(measure.events.iter().map(|e| e.lyrics.len()).sum::<usize>(), 1);
}

#[test]
fn a_part_takes_the_marks_written_over_the_top_part() {
    let part = |id: &str, mark: &str| {
        format!(r#"<part id="{id}"><measure number="1"><print new-page="yes"/>{mark}<note><rest/><duration>4</duration></note></measure></part>"#)
    };
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>Flute</part-name></score-part><score-part id="P2"><part-name>Cello</part-name></score-part></part-list>{}{}</score-partwise>"#,
        part("P1", "<direction><direction-type><rehearsal>A</rehearsal></direction-type></direction>"),
        part("P2", "")
    );
    let score = import_musicxml(xml.as_bytes()).unwrap().score;
    let cello = score.single_part(1).unwrap();
    assert_eq!(cello.parts.len(), 1);
    assert_eq!(cello.parts[0].measures[0].directions, score.parts[0].measures[0].directions);
    assert!(!cello.parts[0].measures[0].new_page);
    assert!(cello.subtitles.iter().any(|s| s == "Cello"));
    assert!(score.single_part(2).is_none());
}

#[test]
fn a_parts_long_rest_is_one_measure_up_to_the_next_thing_to_see() {
    let rest = |mark: &str| format!(r#"<measure number="1">{mark}<note><rest measure="yes"/><duration>4</duration></note></measure>"#);
    let note = r#"<measure number="5"><note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration></note></measure>"#;
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1">{}{}{}{}{note}{}</part></score-partwise>"#,
        rest(""),
        rest(""),
        rest("<direction><direction-type><rehearsal>A</rehearsal></direction-type></direction>"),
        rest(""),
        rest("")
    );
    let score = import_musicxml(xml.as_bytes()).unwrap().score;
    let counts: Vec<u32> = score.single_part(0).unwrap().parts[0].measures.iter().map(|m| m.rest_count.max(1)).collect();
    assert_eq!(counts, [2, 2, 1, 1]);
}

#[test]
fn a_system_break_is_put_and_taken_away() {
    let measure = |n: u8, extra: &str| format!(r#"<measure number="{n}">{extra}<note><rest measure="yes"/><duration>4</duration></note></measure>"#);
    let part = |id: &str, print: &str| format!(r#"<part id="{id}">{}{}</part>"#, measure(1, ""), measure(2, print));
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part><score-part id="P2"><part-name>B</part-name></score-part></part-list>{}{}</score-partwise>"#,
        part("P1", ""),
        part("P2", r#"<print new-system="yes"/>"#)
    );
    let mut editor = Editor::open(xml.into_bytes()).unwrap();
    let broken = |editor: &Editor| editor.import().score.parts.iter().any(|p| p.measures[1].new_system);
    assert!(broken(&editor));
    editor.toggle_break(1, false).unwrap();
    assert!(!broken(&editor));
    editor.toggle_break(1, false).unwrap();
    assert!(broken(&editor));
    editor.toggle_break(1, true).unwrap();
    assert!(editor.import().score.parts[0].measures[1].new_page);
    assert!(broken(&editor));
}

#[test]
fn a_double_bar_and_a_segno_are_put_and_taken_away() {
    let xml = r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><note><rest measure="yes"/><duration>4</duration></note></measure><measure number="2"><note><rest measure="yes"/><duration>4</duration></note></measure></part></score-partwise>"#;
    let mut editor = Editor::open(xml.as_bytes().to_vec()).unwrap();
    let first = |editor: &Editor| editor.import().score.parts[0].measures[0].clone();
    editor.toggle_double_bar(0).unwrap();
    editor.toggle_sign(0, false).unwrap();
    assert!(first(&editor).barlines.iter().any(|b| b.style.as_deref() == Some("light-light")));
    assert!(first(&editor).directions.iter().any(|d| d.kind == DirectionKind::Sign("segno".into())));
    editor.toggle_double_bar(0).unwrap();
    editor.toggle_sign(0, false).unwrap();
    assert!(first(&editor).barlines.is_empty() && first(&editor).directions.is_empty());
}

#[test]
fn a_page_and_staff_size_replace_the_files_own_and_keep_the_rest() {
    let xml = r#"<?xml version="1.0"?><score-partwise><defaults><scaling><millimeters>7</millimeters><tenths>40</tenths></scaling><word-font font-size="10"/></defaults><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><note><rest measure="yes"/><duration>4</duration></note></measure></part></score-partwise>"#;
    let mut editor = Editor::open(xml.as_bytes().to_vec()).unwrap();
    editor.set_page(210.0, 297.0, 12.0, 6.0).unwrap();
    let page = editor.import().score.page.unwrap();
    // A4 in staff spaces of 1.5 mm.
    assert!((page.width - 140.0).abs() < 0.1 && (page.space_mm - 1.5).abs() < 0.01);
    assert!(String::from_utf8(editor.save().unwrap()).unwrap().contains("word-font"));
    assert!(editor.set_page(210.0, 297.0, 12.0, 40.0).is_err());
}

#[test]
fn a_grace_note_and_a_quintuplet_are_put_and_taken_away() {
    let xml = r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>1</divisions><key><fifths>1</fifths></key><time><beats>4</beats><beat-type>4</beat-type></time></attributes><note><pitch><step>E</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type></note><note><rest/><duration>3</duration><type>half</type><dot/></note></measure></part></score-partwise>"#;
    let mut editor = Editor::open(xml.as_bytes().to_vec()).unwrap();
    let events = |editor: &Editor| editor.import().score.parts[0].measures[0].events.clone();
    let start = NoteRef { part: 0, measure: 0, note: 0 };
    let note = editor.toggle_grace(start).unwrap();
    // The key's sharp goes with the letter above.
    let grace = &events(&editor)[0];
    assert!(grace.grace && grace.notes[0].pitch.unwrap().alter == 1.0);
    assert_eq!(editor.toggle_grace(note).unwrap(), start);
    assert_eq!(events(&editor).len(), 2);
    editor.tuplet(start, 5).unwrap();
    assert_eq!(events(&editor).iter().filter(|e| e.tuplet == Some((5, 4))).count(), 5);
    editor.tuplet(start, 5).unwrap();
    assert_eq!(events(&editor).len(), 2);
    // Six of them: half of the group does not pass for the whole.
    editor.tuplet(start, 6).unwrap();
    editor.tuplet(start, 6).unwrap();
    assert_eq!(events(&editor).len(), 2);
}

#[test]
fn a_second_voice_is_added_written_in_and_taken_away() {
    let xml = r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes><note><pitch><step>E</step><octave>5</octave></pitch><duration>4</duration><voice>1</voice><type>whole</type></note><barline location="right"><bar-style>light-light</bar-style></barline></measure></part></score-partwise>"#;
    let mut editor = Editor::open(xml.as_bytes().to_vec()).unwrap();
    let events = |editor: &Editor| editor.import().score.parts[0].measures[0].events.clone();
    let start = NoteRef { part: 0, measure: 0, note: 0 };
    let second = editor.toggle_voice(start).unwrap();
    assert_eq!(events(&editor).len(), 2);
    assert_eq!(events(&editor)[1].onset, events(&editor)[0].onset);
    assert_eq!(editor.toggle_voice(start).unwrap(), second);
    assert_eq!(editor.toggle_voice(second).unwrap(), start);
    assert_eq!(events(&editor).len(), 1);
    let second = editor.toggle_voice(start).unwrap();
    editor.write(second, Step::C, None).unwrap();
    assert!(events(&editor).iter().all(|e| e.notes.len() == 1));
    assert!(editor.toggle_voice(second).is_err());
}

#[test]
fn concert_pitch_moves_only_the_transposing_parts_and_leaves_the_score() {
    let part = |id: &str, extra: &str| {
        format!(
            r#"<part id="{id}"><measure number="1"><attributes><divisions>1</divisions>{extra}</attributes><note><pitch><step>D</step><octave>5</octave></pitch><duration>4</duration><type>whole</type></note></measure></part>"#
        )
    };
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>Clarinet</part-name></score-part><score-part id="P2"><part-name>Flute</part-name></score-part></part-list>{}{}</score-partwise>"#,
        part("P1", "<transpose><diatonic>-1</diatonic><chromatic>-2</chromatic></transpose>"),
        part("P2", "")
    );
    let editor = Editor::open(xml.into_bytes()).unwrap();
    let step = |score: &craft_notation::Score, part: usize| score.parts[part].measures[0].events[0].notes[0].pitch.unwrap().step;
    let sounding = editor.concert().unwrap();
    assert_eq!((step(&sounding, 0), step(&sounding, 1)), (Step::C, Step::D));
    assert_eq!(step(&editor.import().score, 0), Step::D);
}

#[test]
fn a_check_finds_what_a_player_would_stop_at_and_nothing_else() {
    use craft_notation::{Finding, check, usual_range};
    let note = |step: &str, octave: u8, extra: &str| {
        format!("<note><pitch><step>{step}</step><octave>{octave}</octave></pitch><duration>2</duration>{extra}</note>")
    };
    let score = |bars: &[String]| {
        let measures: String = bars
            .iter()
            .enumerate()
            .map(|(i, notes)| {
                let start = if i == 0 {
                    "<attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>"
                } else {
                    ""
                };
                format!("<measure number=\"{}\">{start}{notes}</measure>", i + 1)
            })
            .collect();
        let xml = format!(
            "<score-partwise><part-list><score-part id=\"P1\"><part-name>Solo</part-name><midi-instrument id=\"I\"><midi-program>74</midi-program></midi-instrument></score-part></part-list><part id=\"P1\">{measures}</part></score-partwise>"
        );
        craft_notation::import_musicxml(xml.as_bytes()).unwrap().score
    };
    let tie = |kind: &str| format!("<tie type=\"{kind}\"/>");
    let slur = |kind: &str| format!("<notations><slur type=\"{kind}\"/></notations>");
    let clean = score(&[
        format!("{}{}", note("C", 5, &slur("start")), note("D", 5, &tie("start"))),
        format!("{}{}", note("D", 5, &tie("stop")), note("E", 5, &slur("stop"))),
    ]);
    assert_eq!(check(&clean, |_, p| usual_range(p)), Vec::new());

    let poor = score(&[
        // Below a flute, and a tie that goes to another pitch.
        format!("{}{}", note("C", 3, ""), note("D", 5, &tie("start"))),
        format!("{}{}", note("E", 5, &slur("start")), note("F", 5, "")),
        "<note><rest/><duration>4</duration></note>".to_string(),
        note("G", 5, ""),
    ]);
    let found = check(&poor, |_, p| usual_range(p));
    let has = |wanted: fn(&Finding) -> bool| found.iter().any(wanted);
    assert!(has(|f| matches!(f, Finding::OutOfRange { note, .. } if note.measure == 0)), "{found:?}");
    assert!(has(|f| matches!(f, Finding::Tie { note } if note.measure == 0)), "{found:?}");
    assert!(has(|f| matches!(f, Finding::Slur { note } if note.measure == 1)), "{found:?}");
    assert!(has(|f| matches!(f, Finding::Silent { first: 2, last: 2 })), "{found:?}");
    assert!(has(|f| matches!(f, Finding::Length { measure: 3, .. })), "{found:?}");
    assert_eq!(found.len(), 5, "{found:?}");
    // A range given by hand takes the place of the usual one.
    assert!(!check(&poor, |_, _| Some((0, 127))).iter().any(|f| matches!(f, Finding::OutOfRange { .. })));
}

#[test]
fn a_new_piece_starts_from_the_players_and_page_of_another() {
    use craft_notation::{Editor, INSTRUMENTS, NewScore, NoteRef, Step, new_score};
    let pick = |id: &str| INSTRUMENTS.iter().find(|i| i.id == id).unwrap();
    let xml = new_score(&NewScore {
        title: "Old piece",
        composer: "A. N.",
        parts: vec![(pick("piano"), "Piano".into()), (pick("alto-sax"), "Sax".into())],
        fifths: -1,
        beats: 3,
        beat_type: 4,
        measures: 2,
    })
    .unwrap();
    let mut old = Editor::open(xml.into_bytes()).unwrap();
    old.write(NoteRef { part: 1, measure: 0, note: 0 }, Step::G, None).unwrap();
    let new = Editor::open(old.emptied(5, "Next", "").unwrap()).unwrap();
    let (before, after) = (&old.import().score, &new.import().score);
    assert_eq!((after.title.as_str(), after.composer.as_str()), ("Next", ""));
    assert_eq!(after.parts.len(), before.parts.len());
    for (a, b) in after.parts.iter().zip(&before.parts) {
        assert_eq!((&a.name, a.staves, a.program), (&b.name, b.staves, b.program));
        assert_eq!(a.measures[0].changes, b.measures[0].changes);
        assert_eq!(a.measures.len(), 5);
        assert!(a.measures.iter().all(|m| m.events.iter().all(|e| e.notes.is_empty())));
    }
    // What is left is a score to write in, with every measure adding up.
    assert!(craft_notation::check(after, |_, _| None).iter().all(|f| matches!(f, craft_notation::Finding::Silent { .. })));
}

#[test]
fn rehearsal_letters_are_placed_evenly_or_after_double_bars() {
    let measure = |n: usize| {
        let pickup = if n == 0 { r#" implicit="yes""# } else { "" };
        let old = if n == 2 { "<direction><direction-type><rehearsal>Z</rehearsal></direction-type></direction>" } else { "" };
        let bar = if n == 3 { r#"<barline location="right"><bar-style>light-light</bar-style></barline>"# } else { "" };
        format!(r#"<measure number="{n}"{pickup}>{old}<note><rest/><duration>4</duration></note>{bar}</measure>"#)
    };
    let body: String = (0..7).map(measure).collect();
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1">{body}</part></score-partwise>"#
    );
    let mut editor = Editor::open(xml.into_bytes()).unwrap();
    let marks = |editor: &Editor| (0..7).map(|m| editor.rehearsal(m)).collect::<Vec<_>>();
    assert_eq!(editor.letter_rehearsals(Some(2)).unwrap(), 2);
    assert_eq!(marks(&editor), ["", "", "", "A", "", "B", ""], "the pickup is not counted and the old mark goes");
    assert_eq!(editor.letter_rehearsals(None).unwrap(), 1);
    assert_eq!(marks(&editor), ["", "", "", "", "A", "", ""]);
    assert_eq!(editor.letter_rehearsals(Some(50)).unwrap(), 0);
    assert_eq!(marks(&editor), ["", "", "", "", "A", "", ""], "with nowhere to put one the marks stay");
    assert!(editor.undo().unwrap());
    assert_eq!(marks(&editor)[3], "A", "one change to take back");
}

#[test]
fn chords_spread_over_instruments_keep_their_sound_and_gather_again() {
    let note = |chord: &str, step: &str, alter: &str, extra: &str| {
        format!(
            "<note>{chord}<pitch><step>{step}</step>{alter}<octave>4</octave></pitch><duration>2</duration><voice>1</voice><type>half</type>{extra}</note>"
        )
    };
    let chords = format!(
        "{}{}{}{}",
        note("", "C", "", r#"<notations><slur type="start"/></notations><lyric><text>la</text></lyric>"#),
        note("<chord/>", "E", "", ""),
        note("", "D", "", r#"<notations><slur type="stop"/></notations>"#),
        note("<chord/>", "F", "<alter>1</alter>", "<accidental>sharp</accidental>"),
    );
    let part = |id: &str, attributes: &str, music: &str| {
        format!(
            r#"<part id="{id}"><measure number="1"><attributes><divisions>1</divisions>{attributes}<time><beats>4</beats><beat-type>4</beat-type></time></attributes>{music}</measure></part>"#
        )
    };
    let rest = "<note><rest/><duration>4</duration><voice>1</voice></note>";
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>Flute</part-name></score-part><score-part id="P2"><part-name>Clarinet</part-name></score-part></part-list>{}{}</score-partwise>"#,
        part("P1", "<key><fifths>0</fifths></key>", &chords),
        part("P2", "<key><fifths>2</fifths></key><transpose><diatonic>-1</diatonic><chromatic>-2</chromatic></transpose>", rest),
    );
    let mut editor = Editor::open(xml.into_bytes()).unwrap();
    let pitches = |editor: &Editor, part: usize| {
        let measure = &editor.import().score.parts[part].measures[0];
        measure.events.iter().map(|e| e.notes.iter().filter_map(|n| n.pitch).map(|p| p.midi()).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    editor.spread_chords(0, &[0, 1], 0, 0).unwrap();
    // E and F♯ to the flute; C and D to the clarinet, which reads them a tone higher.
    assert_eq!(pitches(&editor, 0), [vec![64], vec![66]]);
    assert_eq!(pitches(&editor, 1), [vec![62], vec![64]]);
    let clarinet = &editor.import().score.parts[1].measures[0];
    assert_eq!(clarinet.events[0].slurs.len(), 1);
    let flute = &editor.import().score.parts[0].measures[0];
    assert_eq!((flute.events[0].lyrics.len(), flute.events[0].slurs.len()), (1, 1), "the first note's marks stay");

    editor.combine_parts(&[0, 1], 0, 0, 0).unwrap();
    assert_eq!(pitches(&editor, 0), [vec![64, 60], vec![66, 62]]);
    assert!(editor.undo().unwrap() && editor.undo().unwrap(), "one step each");

    editor.spread_chords(0, &[1], 0, 0).unwrap();
    let uneven = Editor::open(editor.save().unwrap()).unwrap();
    let mut uneven = uneven;
    let at = NoteRef { part: 1, measure: 0, note: 0 };
    uneven.set_length(at, craft_notation::NoteValue::Quarter, 0).unwrap();
    assert!(matches!(uneven.combine_parts(&[0, 1], 0, 0, 0), Err(craft_notation::EditError::ArrangeRhythm(1))));
}
