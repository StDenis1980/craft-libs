use craft_notation::{Editor, MARKS, NoteRef, NoteValue, PitchChange, Step, import_musicxml};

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
    editor.change_pitch(at(0, 2), PitchChange::Step(-1)).unwrap();
    assert_eq!(notes(&editor)[1], (Step::E, 0.0, None));
    editor.change_pitch(at(0, 2), PitchChange::Semitone(1)).unwrap();
    assert_eq!(notes(&editor)[1], (Step::E, 1.0, Some("sharp".into())));
    editor.change_pitch(at(0, 2), PitchChange::Semitone(1)).unwrap();
    assert_eq!(notes(&editor)[1].2.as_deref(), Some("double-sharp"));
    assert!(editor.change_pitch(at(0, 2), PitchChange::Semitone(1)).is_err());
    assert!(editor.undo().unwrap() && editor.redo().unwrap());
    assert_eq!(notes(&editor)[1].1, 2.0);
}

#[test]
fn tied_notes_move_together_from_either_end() {
    for chosen in [at(0, 3), at(1, 0)] {
        let mut editor = Editor::open(SCORE.into()).unwrap();
        editor.change_pitch(chosen, PitchChange::Step(1)).unwrap();
        let notes = notes(&editor);
        assert_eq!((notes[2].0, notes[3].0), (Step::B, Step::B));
        assert_eq!(notes[3].2, None);
    }
}

/// One voice: two beamed eighths, a quarter rest, a half rest; then a chord and a rest.
const RHYTHM: &str = r#"<score-partwise><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
  <measure number="1">
    <attributes><divisions>2</divisions></attributes>
    <note><pitch><step>C</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice><type>eighth</type><beam number="1">begin</beam></note>
    <note><pitch><step>D</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice><type>eighth</type><beam number="1">end</beam></note>
    <note><rest/><duration>2</duration><voice>1</voice><type>quarter</type></note>
    <note><rest/><duration>4</duration><voice>1</voice><type>half</type></note>
  </measure>
  <measure number="2">
    <note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice><type>half</type><lyric><text>la</text></lyric></note>
    <note><chord/><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice><type>half</type></note>
    <harmony><root><root-step>C</root-step></root><kind>major</kind></harmony>
    <note><rest/><duration>4</duration><voice>1</voice><type>half</type></note>
  </measure>
  <measure number="3">
    <note><rest measure="yes"/><duration>8</duration><voice>1</voice></note>
  </measure>
</part></score-partwise>"#;

/// The events of a measure: onset and length in eighths, and the letters sounding.
fn rhythm(editor: &Editor, measure: usize) -> Vec<(u64, u64, String)> {
    let eighths = |t: craft_notation::Time| t.num() * 8 / t.den();
    let events = &editor.import().score.parts[0].measures[measure].events;
    events
        .iter()
        .map(|e| {
            let letters = e.notes.iter().filter_map(|n| n.pitch).map(|p| format!("{:?}{}", p.step, p.octave)).collect();
            (eighths(e.onset), eighths(e.duration), letters)
        })
        .collect()
}

fn text(editor: &Editor) -> String {
    String::from_utf8(editor.save().unwrap()).unwrap()
}

#[test]
fn a_longer_note_takes_the_rests_after_it_and_a_shorter_one_leaves_rests() {
    let mut editor = Editor::open(RHYTHM.into()).unwrap();
    editor.set_length(at(0, 1), NoteValue::Half, 0).unwrap();
    // It took the quarter rest and part of the half rest, and left the beam.
    assert_eq!(rhythm(&editor, 0), [(0, 1, "C5".into()), (1, 4, "D5".into()), (5, 1, String::new()), (6, 2, String::new())]);
    assert!(!text(&editor).contains("<beam"));
    editor.set_length(at(0, 1), NoteValue::Eighth, 0).unwrap();
    let lengths: Vec<u64> = rhythm(&editor, 0).iter().map(|e| e.1).collect();
    assert_eq!(lengths.iter().sum::<u64>(), 8, "the measure stays full: {lengths:?}");
    editor.set_length(at(0, 0), NoteValue::Quarter, 0).unwrap_err();
}

#[test]
fn a_note_or_a_chord_symbol_in_the_way_stops_a_longer_note() {
    let mut editor = Editor::open(RHYTHM.into()).unwrap();
    assert!(editor.set_length(at(1, 0), NoteValue::Whole, 0).is_err(), "a chord symbol stands before the rest");
    editor.set_length(at(1, 0), NoteValue::Quarter, 0).unwrap();
    assert_eq!(rhythm(&editor, 1), [(0, 2, "C4E4".into()), (2, 2, String::new()), (4, 4, String::new())]);
    assert!(text(&editor).contains("<root-step>C</root-step>"));
}

#[test]
fn a_letter_on_a_rest_writes_a_note_near_the_one_before() {
    let mut editor = Editor::open(RHYTHM.into()).unwrap();
    editor.change_pitch(at(0, 2), PitchChange::Letter(Step::E)).unwrap();
    assert_eq!(rhythm(&editor, 0)[2], (2, 2, "E5".into()));
    editor.change_pitch(at(2, 0), PitchChange::Letter(Step::B)).unwrap();
    assert_eq!(rhythm(&editor, 2), [(0, 8, "B3".into())]);
    assert!(text(&editor).contains("<type>whole</type>") && !text(&editor).contains("measure=\"yes\""));
}

#[test]
fn a_deleted_note_becomes_a_rest_and_a_chord_note_just_leaves() {
    let mut editor = Editor::open(RHYTHM.into()).unwrap();
    editor.delete(at(0, 0)).unwrap();
    assert_eq!(rhythm(&editor, 0)[0], (0, 1, String::new()));
    editor.delete(at(1, 0)).unwrap();
    assert_eq!(rhythm(&editor, 1)[0], (0, 4, "E4".into()));
    assert!(text(&editor).contains("<text>la</text>"), "the syllable stays with the chord");
    editor.delete(at(1, 0)).unwrap();
    assert_eq!(rhythm(&editor, 1)[0], (0, 4, String::new()));
    let mut tied = Editor::open(SCORE.into()).unwrap();
    tied.delete(at(1, 0)).unwrap();
    assert!(!text(&tied).contains("<tie"));
}

#[test]
fn a_note_written_with_a_length_is_one_step_to_undo() {
    let mut editor = Editor::open(RHYTHM.into()).unwrap();
    editor.write(at(0, 3), Step::G, Some((NoteValue::Quarter, 0))).unwrap();
    assert_eq!(rhythm(&editor, 0)[3], (4, 2, "G5".into()));
    assert!(editor.undo().unwrap() && !editor.can_undo());
    assert_eq!(text(&editor), RHYTHM);
}

#[test]
fn a_file_that_counts_coarsely_counts_finer_for_a_short_note() {
    let mut editor = Editor::open(RHYTHM.into()).unwrap();
    // Two divisions to the quarter cannot say a sixteenth.
    editor.set_length(at(0, 2), NoteValue::N16, 0).unwrap();
    assert!(text(&editor).contains("<divisions>4</divisions>"));
    let sixteenths = |t: craft_notation::Time| t.num() * 16 / t.den();
    let events = &editor.import().score.parts[0].measures[0].events;
    assert_eq!(events.iter().map(|e| sixteenths(e.duration)).sum::<u64>(), 16, "the measure stays full");
    assert_eq!(sixteenths(events[2].duration), 1);
    assert!(editor.undo().unwrap() && !editor.can_undo());
    assert_eq!(text(&editor), RHYTHM);
}

#[test]
fn a_new_score_is_empty_readable_and_grows_by_measures() {
    let pick = |id: &str| craft_notation::INSTRUMENTS.iter().find(|i| i.id == id).unwrap();
    let score = craft_notation::NewScore {
        title: "A & B",
        composer: "",
        parts: vec![(pick("clarinet"), "Cl.".into()), (pick("piano"), "Piano".into())],
        fifths: 6,
        beats: 5,
        beat_type: 4,
        measures: 2,
    };
    let xml = craft_notation::new_score(&score).unwrap();
    let mut editor = Editor::open(xml.clone().into_bytes()).unwrap();
    let import = editor.import();
    assert!(import.skipped.is_empty(), "{:?}", import.skipped);
    assert_eq!((import.score.title.as_str(), import.score.parts[1].staves), ("A & B", 2));
    // Six sharps, read two further round, are written as four flats.
    assert!(xml.contains("<fifths>-4</fifths>") && xml.contains("<fifths>6</fifths>"));

    let lengths = |editor: &Editor| -> Vec<usize> { editor.import().score.parts.iter().map(|p| p.measures.len()).collect() };
    editor.append_measure().unwrap();
    assert_eq!(lengths(&editor), [3, 3]);
    let longer = text(&editor);
    assert_eq!(longer.matches("light-heavy").count(), 2, "the final barline moved, one for each part");
    assert!(longer.rfind("light-heavy") > longer.rfind("number=\"3\""));
    editor.remove_last_measure().unwrap();
    assert_eq!(lengths(&editor), [2, 2]);
    assert_eq!(text(&editor).matches("light-heavy").count(), 2);

    // A letter on a measure rest that no single note can fill still writes a note.
    editor.write(at(0, 0), Step::C, None).unwrap();
    assert_eq!(notes(&editor).len(), 1);
    editor.remove_last_measure().unwrap();
    assert!(editor.remove_last_measure().is_err(), "a measure with a note stays");
}

#[test]
fn a_new_score_that_cannot_be_written_is_refused() {
    let score = craft_notation::NewScore { title: "", composer: "", parts: Vec::new(), fifths: 0, beats: 4, beat_type: 4, measures: 1 };
    assert!(craft_notation::new_score(&score).is_none());
}

fn blank(measures: u32) -> Editor {
    let piano = &craft_notation::INSTRUMENTS[0];
    let score =
        craft_notation::NewScore { title: "t", composer: "", parts: vec![(piano, "Piano".into())], fifths: 1, beats: 2, beat_type: 4, measures };
    Editor::open(craft_notation::new_score(&score).unwrap().into_bytes()).unwrap()
}

#[test]
fn notes_are_stacked_into_a_chord_above_the_highest() {
    let mut editor = blank(1);
    editor.write(at(0, 0), Step::D, Some((NoteValue::Quarter, 0))).unwrap();
    let before = text(&editor);
    let second = editor.add_to_chord(at(0, 0), Step::F).unwrap();
    let third = editor.add_to_chord(second, Step::D).unwrap();
    assert_eq!(third.note, 2);
    let part = &editor.import().score.parts[0];
    let pitches: Vec<_> = part.measures[0].events[0].notes.iter().filter_map(|n| n.pitch).map(|p| (p.step, p.alter, p.octave)).collect();
    // F is sharp in this key, and the D goes above it.
    assert_eq!(pitches, [(Step::D, 0.0, 5), (Step::F, 1.0, 5), (Step::D, 0.0, 6)]);
    editor.undo().unwrap();
    editor.undo().unwrap();
    assert_eq!(text(&editor), before, "one note, one step back");

    // The next note follows the one the chord was built on, not its top.
    editor.redo().unwrap();
    editor.redo().unwrap();
    editor.write(at(0, 3), Step::E, None).unwrap();
    let part = &editor.import().score.parts[0];
    assert_eq!(part.measures[0].events[1].notes[0].pitch.map(|p| p.octave), Some(5));
}

#[test]
fn a_tie_reaches_over_the_barline_and_can_be_taken_back() {
    let mut editor = blank(2);
    editor.write(at(0, 0), Step::F, None).unwrap();
    let before = text(&editor);
    // A half note fills its measure, so the tie writes it into the empty one after.
    let end = editor.tie(at(0, 0)).unwrap();
    assert_eq!(end, at(1, 0));
    let note = |editor: &Editor, m: usize| editor.import().score.parts[0].measures[m].events[0].notes[0].clone();
    assert!(note(&editor, 0).tie_start && note(&editor, 1).tie_stop);
    assert_eq!(note(&editor, 0).pitch, note(&editor, 1).pitch);
    editor.undo().unwrap();
    assert_eq!(text(&editor), before);
    editor.redo().unwrap();
    editor.tie(at(0, 0)).unwrap();
    assert!(!note(&editor, 0).tie_start && !note(&editor, 1).tie_stop);
    // Another pitch follows, so there is nothing to tie to.
    editor.change_pitch(at(1, 0), PitchChange::Step(1)).unwrap();
    assert!(editor.tie(at(0, 0)).is_err());
}

#[test]
fn a_note_is_split_into_a_triplet_filled_and_joined_again() {
    let mut editor = blank(1);
    editor.write(at(0, 0), Step::C, Some((NoteValue::Quarter, 0))).unwrap();
    let plain = text(&editor);
    editor.triplet(at(0, 0)).unwrap();
    let events = |editor: &Editor| editor.import().score.parts[0].measures[0].events.clone();
    let three: Vec<_> = events(&editor).into_iter().filter(|e| e.voice == "1").take(3).collect();
    assert!(three.iter().all(|e| e.value == Some(NoteValue::Eighth) && e.tuplet == Some((3, 2))));
    // Together they last the quarter they were made of.
    assert!(three[2].onset > three[1].onset && three[1].onset > three[0].onset);
    editor.write(at(0, 1), Step::D, None).unwrap();
    assert!(editor.triplet(at(0, 0)).is_err(), "a second note would be lost");
    editor.write_rest(at(0, 1), None).unwrap();
    editor.triplet(at(0, 1)).unwrap();
    assert_eq!(events(&editor)[0].value, Some(NoteValue::Quarter));
    assert!(events(&editor)[0].tuplet.is_none());
    assert_eq!(editor.import().score.parts[0].measures[0].events.len(), 3, "quarter, quarter rest, the other staff");
    for _ in 0..4 {
        editor.undo().unwrap();
    }
    assert_eq!(text(&editor), plain);
}

#[test]
fn a_rest_takes_the_place_of_a_whole_chord() {
    let mut editor = blank(1);
    editor.write(at(0, 0), Step::D, Some((NoteValue::Quarter, 0))).unwrap();
    editor.add_to_chord(at(0, 0), Step::F).unwrap();
    let chord = text(&editor);
    editor.write_rest(at(0, 0), None).unwrap();
    assert!(editor.import().score.parts[0].measures[0].events[0].notes.is_empty());
    editor.undo().unwrap();
    assert_eq!(text(&editor), chord);
}

/// Two parts: tempo and a worded dynamic in the top one, a volta under a final barline, two
/// verses numbered as some programs number them.
const RICH: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise><part-list><score-part id="P1"><part-name>Flute</part-name></score-part><score-part id="P2"><part-name>Voice</part-name></score-part></part-list>
<part id="P1">
  <measure number="1">
    <attributes><divisions>1</divisions></attributes>
    <direction><direction-type><metronome><beat-unit>quarter</beat-unit><per-minute>96</per-minute></metronome></direction-type><sound tempo="96"/></direction>
    <direction placement="above"><direction-type><words>dolce</words></direction-type><direction-type><dynamics><p/></dynamics></direction-type><sound dynamics="54"/></direction>
    <note><pitch><step>C</step><octave>5</octave></pitch><duration>4</duration><type>whole</type></note>
  </measure>
  <measure number="2">
    <note><rest measure="yes"/><duration>4</duration></note>
    <barline location="right"><bar-style>light-heavy</bar-style><ending number="1" type="discontinue"/></barline>
  </measure>
</part>
<part id="P2">
  <measure number="1">
    <attributes><divisions>1</divisions></attributes>
    <note><pitch><step>C</step><octave>5</octave></pitch><duration>4</duration><type>whole</type><lyric number="part2verse1" default-y="-80"><syllabic>single</syllabic><text>one</text><extend/></lyric><lyric number="part2verse2"><syllabic>single</syllabic><text>two</text></lyric></note>
  </measure>
  <measure number="2">
    <note><rest measure="yes"/><duration>4</duration></note>
    <barline location="right"><bar-style>light-heavy</bar-style><ending number="1" type="discontinue"/></barline>
  </measure>
</part></score-partwise>"#;

fn saved(editor: &Editor) -> String {
    String::from_utf8(editor.save().unwrap()).unwrap()
}

#[test]
fn a_dynamic_changes_inside_its_direction_and_the_words_stay() {
    for (mark, left) in [(Some("f"), "<dynamics><f/></dynamics>"), (None, "<words>dolce</words>")] {
        let mut editor = Editor::open(RICH.into()).unwrap();
        editor.set_dynamic(at(0, 0), mark).unwrap();
        let text = saved(&editor);
        assert!(text.contains("<words>dolce</words>") && text.contains(left) && text.contains(r#"placement="above""#), "{text}");
        assert!(!text.contains("<p/>") && !text.contains("dynamics=\"54\""), "{text}");
    }
}

#[test]
fn a_typed_syllable_replaces_the_first_verse_however_it_is_numbered() {
    let mut editor = Editor::open(RICH.into()).unwrap();
    editor.set_lyric(NoteRef { part: 1, measure: 0, note: 0 }, "uno").unwrap();
    let text = saved(&editor);
    assert!(!text.contains("<text>one</text>"), "{text}");
    assert_eq!(text.matches("<lyric ").count(), 2, "{text}");
    assert!(text.contains(r#"<lyric number="part2verse1" default-y="-80"><syllabic>single</syllabic><text>uno</text><extend/></lyric>"#), "{text}");
}

#[test]
fn an_added_measure_leaves_the_volta_where_it_ends_and_takes_the_heavy_line() {
    let mut editor = Editor::open(RICH.into()).unwrap();
    editor.append_measure().unwrap();
    for part in &editor.import().score.parts {
        assert_eq!(part.measures.len(), 3);
    }
    let text = saved(&editor);
    let last = text.rsplit("<measure ").next().unwrap();
    assert!(last.contains("light-heavy") && !last.contains("<ending"), "{text}");
    editor.remove_last_measure().unwrap();
    assert_eq!(saved(&editor), RICH, "and gives it back");
}

#[test]
fn a_last_measure_that_closes_a_volta_or_says_something_is_not_removed() {
    let mut editor = Editor::open(RICH.into()).unwrap();
    assert!(editor.remove_last_measure().is_err());
    assert_eq!(saved(&editor), RICH);
}

#[test]
fn the_tempo_of_a_removed_top_part_passes_to_the_next() {
    let mut editor = Editor::open(RICH.into()).unwrap();
    editor.remove_part(0).unwrap();
    let text = saved(&editor);
    assert!(text.contains("<per-minute>96</per-minute>") && text.contains(r#"tempo="96""#), "{text}");
    assert!(!text.contains("dolce"), "what the part itself said goes with it: {text}");
}

#[test]
fn a_mark_is_put_on_a_note_and_taken_off_again() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    let plain = editor.save().unwrap();
    let marks = |e: &Editor| e.import().score.parts[0].measures[0].events[0].articulations.clone();
    for mark in MARKS {
        editor.toggle_mark(at(0, 0), mark).unwrap();
    }
    assert_eq!(marks(&editor).len(), MARKS.len(), "{:?}", marks(&editor));
    editor.toggle_mark(at(0, 0), "accent").unwrap();
    assert!(!marks(&editor).iter().any(|m| m == "accent") && marks(&editor).iter().any(|m| m == "staccato"));
    for mark in MARKS.into_iter().filter(|m| *m != "accent") {
        editor.toggle_mark(at(0, 0), mark).unwrap();
    }
    assert!(marks(&editor).is_empty(), "{:?}", marks(&editor));
    assert_eq!(editor.save().unwrap().len(), plain.len(), "nothing is left behind");
}

#[test]
fn repeats_and_hairpins_go_on_and_come_off() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    let measure = |e: &Editor, m: usize| e.import().score.parts[0].measures[m].clone();
    for forward in [true, false] {
        editor.toggle_repeat(0, forward).unwrap();
    }
    assert_eq!(measure(&editor, 0).barlines.iter().filter(|b| b.repeat.is_some()).count(), 2);
    for forward in [true, false] {
        editor.toggle_repeat(0, forward).unwrap();
    }
    assert!(measure(&editor, 0).barlines.is_empty());
    let marks = |e: &Editor| e.import().score.parts[0].measures.iter().map(|m| m.directions.len()).sum::<usize>();
    editor.toggle_hairpin(at(0, 0), true).unwrap();
    assert_eq!(marks(&editor), 2, "a start and a stop");
    editor.toggle_hairpin(at(0, 0), true).unwrap();
    assert_eq!(marks(&editor), 0);
}

#[test]
fn a_copied_measure_replaces_the_music_of_another_and_leaves_its_ties_behind() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    let clip = editor.copy_measures(0, 0, 0).unwrap();
    editor.paste_measures(0, 1, &clip).unwrap();
    let measures = &editor.import().score.parts[0].measures;
    let sounding = |m: usize| measures[m].events.iter().map(|e| e.notes.iter().filter_map(|n| n.pitch).collect::<Vec<_>>()).collect::<Vec<_>>();
    assert_eq!(sounding(0), sounding(1));
    assert!(measures[1].events.iter().flat_map(|e| &e.notes).all(|n| !n.tie_start && !n.tie_stop));
    assert!(editor.undo().unwrap());
    assert_eq!(editor.import().score.parts[0].measures[1].events.len(), 1);
    // Two measures keep the tie between them, and need two to go to.
    let both = editor.copy_measures(0, 0, 1).unwrap();
    assert!(editor.paste_measures(0, 1, &both).is_err());
    editor.paste_measures(0, 0, &both).unwrap();
    assert!(editor.import().score.parts[0].measures[0].events.iter().flat_map(|e| &e.notes).any(|n| n.tie_start));
}

#[test]
fn a_measure_put_in_or_taken_out_leaves_the_signatures_at_the_start() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    let meters = |e: &Editor| e.import().score.parts[0].measures.iter().map(|m| m.changes.len()).collect::<Vec<_>>();
    let notes = |e: &Editor| e.import().score.parts[0].measures.iter().map(|m| m.events.iter().map(|e| e.notes.len()).sum()).collect::<Vec<usize>>();
    let (before_changes, before) = (meters(&editor), notes(&editor));
    editor.insert_measure(0).unwrap();
    assert_eq!(notes(&editor)[0], 0);
    assert_eq!(notes(&editor)[1..], before[..]);
    assert_eq!(meters(&editor)[0], before_changes[0]);
    let parts = &editor.import().score.parts[0];
    assert!(parts.measures.iter().flat_map(|m| &m.events).flat_map(|e| &e.notes).filter(|n| n.tie_start).count() == 1);
    editor.delete_measure(0).unwrap();
    assert_eq!(notes(&editor), before);
    assert_eq!(meters(&editor), before_changes);
    editor.delete_measure(0).unwrap();
    assert!(editor.import().score.parts[0].measures[0].events.iter().flat_map(|e| &e.notes).all(|n| !n.tie_stop));
}

#[test]
fn words_and_a_tempo_stand_over_a_note_and_come_off_again() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    let note = at(0, 0);
    let original = editor.save().unwrap();
    editor.set_text_above(note, "dolce & calm").unwrap();
    editor.set_tempo(note, "Allegro 120").unwrap();
    assert_eq!(editor.text_above(note), "dolce & calm");
    assert_eq!(editor.tempo(note), "Allegro 120");
    editor.set_tempo(note, "96").unwrap();
    assert_eq!(editor.tempo(note), "96");
    assert_eq!(editor.text_above(note), "dolce & calm");
    editor.set_tempo(note, "").unwrap();
    editor.set_text_above(note, "").unwrap();
    assert_eq!(editor.save().unwrap(), original);
}

#[test]
fn a_measure_goes_into_a_file_that_quotes_with_apostrophes() {
    let mut editor = Editor::open(SCORE.replace('"', "'").into()).unwrap();
    editor.insert_measure(1).unwrap();
    let measures = &editor.import().score.parts[0].measures;
    assert_eq!(measures.iter().map(|m| m.number.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
}

#[test]
fn title_composer_clef_and_pickup_can_be_changed_after_the_score_is_made() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    editor.set_title("Spring & autumn").unwrap();
    editor.set_composer("A. Nobody").unwrap();
    assert_eq!(editor.import().score.title, "Spring & autumn");
    assert_eq!(editor.import().score.composer, "A. Nobody");
    editor.set_title("Winter").unwrap();
    assert_eq!(editor.import().score.title, "Winter");

    editor.set_clef(0, 1, 1, "F", 4).unwrap();
    assert_eq!(editor.clef(0, 1, 1), Some(("F".to_string(), 4)));
    assert_ne!(editor.clef(0, 0, 1), Some(("F".to_string(), 4)));

    assert!(editor.set_pickup(1).is_err(), "the first measure has notes");
    editor.insert_measure(0).unwrap();
    editor.set_pickup(1).unwrap();
    let measures = &editor.import().score.parts[0].measures;
    assert!(measures[0].implicit);
    assert_eq!(measures.iter().map(|m| m.number.as_str()).collect::<Vec<_>>(), ["0", "1", "2"]);
    editor.set_pickup(0).unwrap();
    assert_eq!(editor.import().score.parts[0].measures[0].number, "1");
}

#[test]
fn a_transposed_score_keeps_its_spelling_and_comes_back() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    let pitches = |e: &Editor| {
        let measures = &e.import().score.parts[0].measures;
        measures.iter().flat_map(|m| &m.events).flat_map(|e| &e.notes).filter_map(|n| n.pitch).collect::<Vec<_>>()
    };
    let before = pitches(&editor);
    // G major up a tone is A major: the F♯ implied there becomes a G♯, the written F♮ a G♮.
    editor.transpose(2, None).unwrap();
    let after = pitches(&editor);
    assert!(after.iter().zip(&before).all(|(a, b)| midi(a) == midi(b) + 2.0));
    assert_eq!(after[0].step, craft_notation::Step::G);
    editor.transpose(-2, None).unwrap();
    assert_eq!(pitches(&editor), before);
}

fn midi(p: &craft_notation::Pitch) -> f32 {
    use craft_notation::Step::{A, B, C, D, E, F, G};
    let natural = [(C, 0.0), (D, 2.0), (E, 4.0), (F, 5.0), (G, 7.0), (A, 9.0), (B, 11.0)];
    f32::from(p.octave) * 12.0 + natural.iter().find(|n| n.0 == p.step).map_or(0.0, |n| n.1) + p.alter
}

#[test]
fn one_part_is_transposed_alone() {
    let part = |id: &str| {
        format!(
            r#"<part id="{id}"><measure number="1"><attributes><divisions>1</divisions><key><fifths>0</fifths></key><time><beats>1</beats><beat-type>4</beat-type></time></attributes><note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><type>quarter</type></note></measure></part>"#
        )
    };
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part><score-part id="P2"><part-name>B</part-name></score-part></part-list>{}{}</score-partwise>"#,
        part("P1"),
        part("P2")
    );
    let mut editor = Editor::open(xml.into_bytes()).unwrap();
    editor.transpose(2, Some(1)).unwrap();
    let text = String::from_utf8(editor.save().unwrap()).unwrap();
    let (first, second) = text.split_once(r#"<part id="P2">"#).unwrap();
    assert!(first.contains("<step>C</step>") && first.contains("<fifths>0</fifths>"));
    assert!(second.contains("<step>D</step>") && second.contains("<fifths>2</fifths>"));
    assert!(editor.transpose(2, Some(2)).is_err());
}

#[test]
fn endings_go_over_the_passage_and_come_off_again() {
    let rest = |n: usize| format!(r#"<measure number="{n}"><note><rest measure="yes"/><duration>4</duration></note></measure>"#);
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1">{}{}{}</part></score-partwise>"#,
        rest(1),
        rest(2),
        rest(3)
    );
    let mut editor = Editor::open(xml.into_bytes()).unwrap();
    let before = editor.save().unwrap();
    editor.toggle_ending(0, 1, 1).unwrap();
    editor.toggle_ending(2, 2, 2).unwrap();
    let measures = editor.import().score.parts[0].measures.clone();
    let endings = |m: usize| measures[m].barlines.iter().filter_map(|b| b.ending.clone()).map(|(n, k)| format!("{n} {k}")).collect::<Vec<_>>();
    assert_eq!(endings(0), ["1 start"]);
    assert_eq!(endings(1), ["1 stop"]);
    assert_eq!(endings(2), ["2 start", "2 discontinue"]);
    assert!(measures[1].barlines.iter().any(|b| b.repeat.as_deref() == Some("backward")));
    editor.toggle_ending(2, 2, 2).unwrap();
    editor.toggle_ending(0, 0, 1).unwrap();
    assert!(editor.import().score.parts[0].measures.iter().flat_map(|m| &m.barlines).all(|b| b.ending.is_none()));
    editor.toggle_repeat(1, false).unwrap();
    assert!(!String::from_utf8(before).unwrap().contains("barline"));
    assert!(!String::from_utf8(editor.save().unwrap()).unwrap().contains("barline"));
}

#[test]
fn bowing_trill_breath_and_rehearsal_marks_go_on_and_off() {
    for ornament in ["turn", "inverted-turn", "mordent", "inverted-mordent"] {
        let mut editor = Editor::open(SCORE.into()).unwrap();
        editor.toggle_mark(at(0, 0), ornament).unwrap();
        assert!(text(&editor).contains(&format!("<ornaments><{ornament}/></ornaments>")), "{ornament}");
        editor.toggle_mark(at(0, 0), ornament).unwrap();
        assert_eq!(text(&editor), SCORE, "{ornament}");
    }
    let xml = r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>1</divisions><time><beats>1</beats><beat-type>4</beat-type></time></attributes><note><pitch><step>C</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type></note></measure></part></score-partwise>"#;
    let mut editor = Editor::open(xml.as_bytes().to_vec()).unwrap();
    let note = NoteRef { part: 0, measure: 0, note: 0 };
    for mark in ["breath-mark", "trill-mark", "up-bow", "down-bow"] {
        editor.toggle_mark(note, mark).unwrap();
        assert!(editor.import().score.parts[0].measures[0].events[0].articulations.iter().any(|a| a == mark), "{mark}");
        editor.toggle_mark(note, mark).unwrap();
        assert!(editor.import().score.parts[0].measures[0].events[0].articulations.is_empty(), "{mark}");
    }
    editor.set_rehearsal(0, "A").unwrap();
    assert_eq!(editor.rehearsal(0), "A");
    editor.set_rehearsal(0, "").unwrap();
    assert!(editor.import().score.parts[0].measures[0].directions.is_empty());
}

#[test]
fn an_octave_or_pedal_line_is_drawn_to_the_end_of_a_passage_and_taken_away() {
    use craft_notation::{DirectionKind, LineKind};
    let marks = |e: &Editor| -> Vec<(usize, DirectionKind)> {
        let measures = e.import().score.parts[0].measures.iter().enumerate();
        measures.flat_map(|(m, measure)| measure.directions.iter().map(move |d| (m, d.kind.clone()))).collect()
    };
    let mut editor = Editor::open(SCORE.into()).unwrap();
    editor.toggle_line(at(0, 0), 1, LineKind::OctaveUp).unwrap();
    assert_eq!(marks(&editor), [(0, DirectionKind::OctaveShift(1)), (1, DirectionKind::OctaveShift(0))]);
    assert!(editor.toggle_line(at(0, 2), 1, LineKind::OctaveDown).is_err(), "one stop would end both lines");
    // A pedal may run under an octave line.
    editor.toggle_line(at(0, 2), 0, LineKind::Pedal).unwrap();
    editor.toggle_line(at(0, 2), 0, LineKind::Pedal).unwrap();
    // The other octave replaces the one that starts here, the same one takes it away.
    editor.toggle_line(at(0, 0), 0, LineKind::OctaveDown).unwrap();
    assert_eq!(marks(&editor), [(0, DirectionKind::OctaveShift(-1)), (0, DirectionKind::OctaveShift(0))]);
    editor.toggle_line(at(0, 0), 0, LineKind::OctaveDown).unwrap();
    assert!(marks(&editor).is_empty(), "{}", text(&editor));
}

#[test]
fn typed_eighths_are_beamed_by_the_beat_and_a_longer_note_breaks_the_beam() {
    let mut editor = Editor::open(SCORE.into()).unwrap();
    let beams = |e: &Editor| -> Vec<String> {
        let events = &e.import().score.parts[0].measures[1].events;
        events.iter().map(|e| e.beams.iter().map(|b| b.kind.as_str()).collect::<Vec<_>>().join(",")).collect()
    };
    editor.set_length(at(1, 0), NoteValue::Eighth, 0).unwrap();
    for note in 0..4 {
        if note > 0 {
            editor.set_length(at(1, note), NoteValue::Eighth, 0).unwrap();
        }
        editor.write(at(1, note), Step::C, None).unwrap();
    }
    // Four plain eighths fill half a bar of common time and share one beam.
    assert_eq!(&beams(&editor)[..4], ["begin", "continue", "continue", "end"]);
    editor.set_length(at(1, 0), NoteValue::N16, 0).unwrap();
    // With a shorter note among them they are beamed beat by beat, and a rest breaks a beam.
    assert_eq!(beams(&editor)[..5], ["", "", "", "begin", "end"]);
    assert!(editor.undo().unwrap());
    assert_eq!(&beams(&editor)[..4], ["begin", "continue", "continue", "end"]);
}

#[test]
fn a_new_meter_counts_the_notes_again_and_ties_what_crosses_a_bar_line() {
    // Per measure: (sixteenths, pitch or empty for a rest, tied on).
    let counted = |e: &Editor| -> Vec<Vec<(u64, String, bool)>> {
        let measures = &e.import().score.parts[0].measures;
        measures
            .iter()
            .map(|m| {
                let one = |e: &craft_notation::Event| {
                    let pitch = e.notes.first().and_then(|n| n.pitch.map(|p| format!("{:?}{}", p.step, p.octave)));
                    (e.duration.num() * 16 / e.duration.den(), pitch.unwrap_or_default(), e.notes.iter().any(|n| n.tie_start))
                };
                m.events.iter().map(one).collect()
            })
            .collect()
    };
    let mut editor = Editor::open(SCORE.into()).unwrap();
    editor.set_meter(0, 3, 4).unwrap();
    let now = counted(&editor);
    let total = |m: &Vec<(u64, String, bool)>| m.iter().map(|n| n.0).sum::<u64>();
    assert!(now.len() == 3 && now.iter().all(|m| total(m) == 12), "{now:?}");
    // The A that was tied over the old bar line now starts the second measure, still tied to
    // the long note, which in turn is tied over the new bar line.
    assert_eq!((now[1][0].1.as_str(), now[1][0].2), ("A4", true), "{now:?}");
    let last_of_second = now[1].last().unwrap();
    assert!(last_of_second.2 && now[2][0].1 == "A4" && !now[2][0].2, "{now:?}");
    // One step takes it all back.
    assert!(editor.undo().unwrap() && !editor.can_undo());
    assert_eq!(text(&editor), SCORE);
}

#[test]
fn a_run_of_notes_is_changed_copied_and_cleared_as_one_step() {
    let note = |step: &str, extra: &str| {
        format!("<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type>{extra}</note>")
    };
    let chord = "<note><chord/><pitch><step>A</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>";
    let first = format!(
        "{}{}{chord}{}{}",
        note("C", ""),
        note("D", ""),
        note("E", "<notations><articulations><accent/></articulations></notations>"),
        note("F", "")
    );
    let rest = "<note><rest/><duration>4</duration><voice>1</voice></note>";
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>{first}</measure><measure number="2">{rest}</measure></part></score-partwise>"#
    );
    let mut editor = craft_notation::Editor::open(xml.into_bytes()).unwrap();
    let pitches = |editor: &craft_notation::Editor, measure: usize| {
        let measure = &editor.import().score.parts[0].measures[measure];
        measure.events.iter().map(|e| e.notes.iter().filter_map(|n| n.pitch).map(|p| p.midi()).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let at = |measure, note| craft_notation::NoteRef { part: 0, measure, note };
    // From the chord to the E.
    let (from, to) = (at(0, 1), at(0, 3));
    assert_eq!(editor.run(to, from), [from, to]);
    assert!(!editor.whole_measures(from, to) && editor.whole_measures(at(0, 0), at(0, 4)));

    // Written again right after itself, over the F and into the next measure.
    let (start, end) = editor.repeat_notes(from, to).unwrap();
    assert_eq!(editor.run(start, end), [start, end]);
    assert_eq!(pitches(&editor, 0).last(), Some(&vec![62, 69]));
    assert_eq!(pitches(&editor, 1)[0], vec![64]);
    assert!(editor.undo().unwrap() && !editor.can_undo());

    let phrase = editor.copy_notes(from, to).unwrap();
    editor.paste_notes(at(1, 0), &phrase).unwrap();
    assert_eq!(pitches(&editor, 1)[..2], [vec![62, 69], vec![64]]);
    assert_eq!(editor.import().score.parts[0].measures[1].events[1].articulations, ["accent"]);

    editor.change_pitches(from, to, craft_notation::PitchChange::Step(1)).unwrap();
    assert_eq!(pitches(&editor, 0), [vec![60], vec![64, 71], vec![65], vec![65]]);
    editor.delete_notes(from, to).unwrap();
    assert_eq!(pitches(&editor, 0), [vec![60], vec![], vec![], vec![65]]);
    assert!(editor.undo().unwrap() && editor.undo().unwrap() && editor.undo().unwrap(), "one step each");
    assert!(!editor.can_undo());

    // What cannot be written whole changes nothing.
    let long = editor.copy_notes(at(0, 0), at(0, 4)).unwrap();
    assert!(editor.paste_notes(at(0, 3), &long).is_ok(), "it runs on into the next measure");
    assert!(editor.undo().unwrap());
    assert_eq!(pitches(&editor, 0)[0], [60]);
}

/// A damaged meter or unit of time refuses the change; it never panics.
#[test]
fn a_new_meter_over_a_damaged_old_one_is_refused() {
    let score = SCORE.replacen("</key></attributes>", "</key><time><beats>4</beats><beat-type>4</beat-type></time></attributes>", 1);
    let huge = i64::MAX.to_string();
    for (from, to) in
        [("<beat-type>4</beat-type>", "<beat-type>0</beat-type>".to_string()), ("<beats>4</beats>", format!("<beats>{huge}+{huge}</beats>"))]
    {
        assert!(score.contains(from), "{from}");
        if let Ok(mut editor) = craft_notation::Editor::open(score.replacen(from, &to, 1).into_bytes()) {
            assert!(editor.set_meter(0, 3, 4).is_err(), "{to}");
        }
    }
    let mut editor = craft_notation::Editor::open(score.into_bytes()).unwrap();
    assert!(editor.set_meter(0, 3, 0).is_err());
}

/// What the program does not show is somebody's work too: editing must leave it in the file.
#[test]
fn edits_keep_what_they_do_not_touch() {
    let kept = [
        "<work-title>Kept title</work-title>",
        "<software>Another editor 7</software>",
        "<millimeters>7.1</millimeters>",
        "<credit-words>Kept credit</credit-words>",
        "<measure-numbering>system</measure-numbering>",
        r#"<sound tempo="96"/>"#,
        "<fingering>3</fingering>",
        r##"<notehead color="#FF0000">normal</notehead>"##,
        "<midi-program>74</midi-program>",
        "<footnote>Kept footnote</footnote>",
    ];
    let note = |step: &str, extra: &str| {
        format!("<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type>{extra}</note>")
    };
    let score = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0"><work><work-title>Kept title</work-title></work><identification><encoding><software>Another editor 7</software></encoding></identification>
<defaults><scaling><millimeters>7.1</millimeters><tenths>40</tenths></scaling></defaults><credit page="1"><credit-words>Kept credit</credit-words></credit>
<part-list><score-part id="P1"><part-name>Flute</part-name><score-instrument id="I1"><instrument-name>Flute</instrument-name></score-instrument><midi-instrument id="I1"><midi-program>74</midi-program></midi-instrument></score-part></part-list>
<part id="P1">
<measure number="1"><print><measure-numbering>system</measure-numbering></print><attributes><footnote>Kept footnote</footnote><divisions>1</divisions><key><fifths>0</fifths></key><time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>G</sign><line>2</line></clef></attributes><sound tempo="96"/>{}{}{}{}</measure>
<measure number="2">{}<note><rest/><duration>1</duration><voice>1</voice><type>quarter</type></note><note><rest/><duration>2</duration><voice>1</voice><type>half</type></note></measure>
<measure number="3"><note><rest measure="yes"/><duration>4</duration><voice>1</voice></note></measure>
</part></score-partwise>
"##,
        note("C", "<notations><technical><fingering>3</fingering></technical></notations>"),
        note("D", ""),
        note("E", ""),
        note("F", ""),
        note("G", "").replace("</type>", r##"</type><notehead color="#FF0000">normal</notehead>"##),
    );
    let mut editor = Editor::open(score.into_bytes()).unwrap();
    let check = |editor: &Editor, after: &str| {
        let saved = String::from_utf8(editor.save().unwrap()).unwrap();
        for text in kept {
            assert!(saved.contains(text), "{after} lost {text}\n{saved}");
        }
    };
    let flute = &craft_notation::INSTRUMENTS[0];
    type Op = Box<dyn Fn(&mut Editor) -> Result<(), craft_notation::EditError>>;
    let edits: Vec<(&str, Op)> = vec![
        ("pitch", Box::new(|e| e.change_pitch(at(0, 0), PitchChange::Octave(1)))),
        ("write", Box::new(|e| e.write(at(0, 1), Step::A, None))),
        ("length", Box::new(|e| e.set_length(at(0, 2), NoteValue::Eighth, 0))),
        ("dynamic", Box::new(|e| e.set_dynamic(at(0, 0), Some("f")))),
        ("lyric", Box::new(|e| e.set_lyric(at(0, 0), "la"))),
        ("chord symbol", Box::new(|e| e.set_chord_symbol(at(0, 0), "Am"))),
        ("mark", Box::new(|e| e.toggle_mark(at(0, 0), "accent"))),
        ("words", Box::new(|e| e.set_text_above(at(0, 0), "dolce"))),
        ("key", Box::new(|e| e.set_key(0, 0, 2))),
        ("clef", Box::new(|e| e.set_clef(0, 1, 1, "F", 4))),
        ("transpose", Box::new(|e| e.transpose(2, None))),
        ("title and composer", Box::new(|e| e.set_composer("A. Person"))),
        ("a new measure", Box::new(|e| e.append_measure())),
        ("a measure put in", Box::new(|e| e.insert_measure(2))),
        ("a measure taken out", Box::new(|e| e.delete_measure(2))),
        ("a new part", Box::new(|e| e.add_part(flute, "Flute 2"))),
        ("the new part removed", Box::new(|e| e.remove_part(1))),
        ("repeat", Box::new(|e| e.toggle_repeat(1, false))),
        ("delete", Box::new(|e| e.delete(at(0, 1)))),
    ];
    for (name, edit) in edits {
        edit(&mut editor).unwrap_or_else(|error| panic!("{name}: {error}"));
        check(&editor, name);
    }
}

#[test]
fn a_beam_is_parted_and_joined_and_a_stem_follows_until_the_note_moves() {
    let eighth = |step: &str| {
        format!("<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>eighth</type></note>")
    };
    let rest = "<note><rest/><duration>4</duration><voice>1</voice><type>half</type></note>";
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>2</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>{}{}{}{}{rest}</measure></part></score-partwise>"#,
        eighth("C"),
        eighth("D"),
        eighth("E"),
        eighth("F")
    );
    let mut editor = craft_notation::Editor::open(xml.into_bytes()).unwrap();
    let at = |note| craft_notation::NoteRef { part: 0, measure: 0, note };
    let beams = |editor: &craft_notation::Editor| {
        let events = &editor.import().score.parts[0].measures[0].events;
        events.iter().take(4).map(|e| e.beams.first().map_or_else(String::new, |b| b.kind.clone())).collect::<Vec<_>>()
    };
    // The file has no beams: join the second to the first, then the third to them, then part.
    editor.toggle_beam(at(1)).unwrap();
    assert_eq!(beams(&editor), ["begin", "end", "", ""]);
    editor.toggle_beam(at(2)).unwrap();
    assert_eq!(beams(&editor), ["begin", "continue", "end", ""]);
    editor.toggle_beam(at(1)).unwrap();
    assert_eq!(beams(&editor), ["", "begin", "end", ""]);
    assert!(editor.toggle_beam(at(0)).is_err() && editor.toggle_beam(at(4)).is_err());

    let stems =
        |editor: &craft_notation::Editor| editor.import().score.parts[0].measures[0].events.iter().take(3).map(|e| e.stem_up).collect::<Vec<_>>();
    editor.set_stem(at(1), false).unwrap();
    assert_eq!(stems(&editor), [None, Some(false), Some(false)]);
    // Moved, the note takes the stem of its new place.
    editor.change_pitch(at(1), craft_notation::PitchChange::Octave(1)).unwrap();
    assert_eq!(stems(&editor)[1], None);
}

/// Counting notes into new measures must not change what is read: a pickup stays short, a
/// sharp is written again after a new bar line, and a slur and a fermata end with the sound.
#[test]
fn a_new_meter_keeps_an_unmarked_pickup_accidentals_and_what_ends_a_note() {
    let note = |step: &str, alter: &str, duration: u8, kind: &str, more: &str| {
        format!(
            "<note><pitch><step>{step}</step>{alter}<octave>4</octave></pitch><duration>{duration}</duration><voice>1</voice><type>{kind}</type>{more}</note>"
        )
    };
    let score = |measures: &[String]| {
        let measures: String = measures.iter().enumerate().map(|(i, m)| format!("<measure number=\"{}\">{m}</measure>", i + 1)).collect();
        let head = "<attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>";
        let text = format!(
            "<score-partwise><part-list><score-part id=\"P1\"><part-name>A</part-name></score-part></part-list><part id=\"P1\">{measures}</part></score-partwise>"
        );
        Editor::open(text.replacen("<measure number=\"1\">", &format!("<measure number=\"1\">{head}"), 1).into()).unwrap()
    };
    let sharp = "<alter>1</alter>";

    let whole = note("C", "", 4, "whole", "");
    let mut editor = score(&[note("D", "", 1, "quarter", ""), whole.clone()]);
    editor.set_meter(0, 3, 4).unwrap();
    assert_eq!(editor.import().score.parts[0].measures[0].events.len(), 1, "the pickup is not filled with rests");

    let first = note("F", sharp, 1, "quarter", "<accidental>sharp</accidental>");
    let other = note("G", "", 1, "quarter", "");
    let mut editor = score(&[format!("{first}{other}{}{other}", note("F", sharp, 1, "quarter", ""))]);
    editor.set_meter(0, 2, 4).unwrap();
    let again = &editor.import().score.parts[0].measures[1].events[0].notes[0];
    assert_eq!(again.accidental.as_deref(), Some("sharp"));

    let slurred = note("A", "", 1, "quarter", "<notations><slur type=\"start\" number=\"1\"/></notations>");
    let long = note("B", "", 2, "half", "<notations><slur type=\"stop\" number=\"1\"/><fermata/></notations>");
    let mut editor = score(&[format!("{}{slurred}{long}", note("G", "", 1, "quarter", ""))]);
    editor.set_meter(0, 3, 4).unwrap();
    let text = text(&editor);
    let (before, after) = text.split_once("<measure number=\"2\">").unwrap();
    for mark in ["<fermata", "<slur type=\"stop\""] {
        assert!(!before.contains(mark) && after.contains(mark), "{mark}: {text}");
    }

    // A fermata on a rest stays where the rest ends, with notes around it or without.
    let rest = |duration: u8, kind: &str| {
        format!("<note><rest/><duration>{duration}</duration><voice>1</voice><type>{kind}</type><notations><fermata/></notations></note>")
    };
    let quarter = note("G", "", 1, "quarter", "");
    // The last of them fits one new measure whole and is not cut at all.
    let first = format!("{}{quarter}{quarter}{quarter}", rest(1, "quarter"));
    for (measure, second) in [(format!("{quarter}{quarter}{}", rest(2, "half")), true), (rest(4, "whole"), true), (first, false)] {
        let mut editor = score(&[measure]);
        editor.set_meter(0, 3, 4).unwrap();
        let now = self::text(&editor);
        let (before, after) = now.split_once("<measure number=\"2\">").unwrap();
        let (kept, gone) = if second { (after, before) } else { (before, after) };
        assert!(kept.contains("<fermata") && !gone.contains("<fermata"), "{now}");
    }
}
