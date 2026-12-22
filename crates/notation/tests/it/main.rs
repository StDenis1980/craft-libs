use craft_notation::{ChangeKind, DirectionKind, Error, Time, import_musicxml};

mod edit;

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

    assert!(editor.set_meter(0, 3, 4).is_err(), "a measure with notes keeps its meter");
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
