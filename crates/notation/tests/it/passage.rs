//! Moving music into another key: whole score, one part, or a passage.

use craft_notation::{ChangeKind, Editor, Move, Pitch, Transposition, Way};

fn note(step: &str, alter: i8, octave: u8, tie: &str) -> String {
    let alter = if alter == 0 { String::new() } else { format!("<alter>{alter}</alter>") };
    format!("<note><pitch><step>{step}</step>{alter}<octave>{octave}</octave></pitch><duration>4</duration><type>whole</type>{tie}</note>")
}

fn measure(number: usize, keys: Option<i8>, notes: &str) -> String {
    let key = keys.map_or(String::new(), |f| format!("<key><fifths>{f}</fifths></key>"));
    let head = if number == 1 { "<divisions>1</divisions>" } else { "" };
    let attributes = if head.is_empty() && key.is_empty() { String::new() } else { format!("<attributes>{head}{key}</attributes>") };
    format!(r#"<measure number="{number}">{attributes}{notes}</measure>"#)
}

fn score(parts: &[String]) -> String {
    let list: String = (1..=parts.len()).map(|i| format!(r#"<score-part id="P{i}"><part-name>P{i}</part-name></score-part>"#)).collect();
    let body: String = parts.iter().enumerate().map(|(i, m)| format!(r#"<part id="P{}">{m}</part>"#, i + 1)).collect();
    format!("<score-partwise><part-list>{list}</part-list>{body}</score-partwise>")
}

/// F major: F G A B♭, then C D E F.
fn f_major() -> String {
    score(&[format!(
        "{}{}",
        measure(1, Some(-1), &(note("F", 0, 4, "") + &note("G", 0, 4, "") + &note("A", 0, 4, "") + &note("B", -1, 4, ""))),
        measure(2, None, &(note("C", 0, 5, "") + &note("D", 0, 5, "") + &note("E", 0, 5, "") + &note("F", 0, 5, ""))),
    )])
}

fn pitches(editor: &Editor, part: usize) -> Vec<Pitch> {
    let measures = &editor.import().score.parts[part].measures;
    measures.iter().flat_map(|m| &m.events).flat_map(|e| &e.notes).filter_map(|n| n.pitch).collect()
}

fn names(editor: &Editor, part: usize) -> String {
    pitches(editor, part)
        .iter()
        .map(|p| {
            let sign = if p.alter > 0.5 {
                "#"
            } else if p.alter < -0.5 {
                "b"
            } else {
                ""
            };
            format!("{:?}{sign}{}", p.step, p.octave)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn to(fifths: i8, way: Way, part: Option<usize>, measures: Option<(usize, usize)>) -> Transposition {
    Transposition { by: Move::ToKey { fifths, way }, part, measures }
}

fn key(editor: &Editor, part: usize, measure: usize) -> Option<i8> {
    editor.import().score.parts[part].measures[measure].changes.iter().find_map(|c| match c.kind {
        ChangeKind::Key { fifths, .. } => Some(fifths),
        _ => None,
    })
}

#[test]
fn f_major_goes_to_b_flat_major_up_a_fourth_or_down_a_fifth() {
    let mut up = Editor::open(f_major().into_bytes()).unwrap();
    up.transpose_by(&to(-2, Way::Up, None, None)).unwrap();
    assert_eq!(names(&up, 0), "Bb4 C5 D5 Eb5 F5 G5 A5 Bb5");
    assert_eq!(key(&up, 0, 0), Some(-2));

    let mut down = Editor::open(f_major().into_bytes()).unwrap();
    down.transpose_by(&to(-2, Way::Down, None, None)).unwrap();
    assert_eq!(names(&down, 0), "Bb3 C4 D4 Eb4 F4 G4 A4 Bb4");
    assert_eq!(key(&down, 0, 0), Some(-2));

    // The shorter way is the fourth up.
    let mut near = Editor::open(f_major().into_bytes()).unwrap();
    near.transpose_by(&to(-2, Way::Nearest, None, None)).unwrap();
    assert_eq!(pitches(&near, 0), pitches(&up, 0));

    // One step to take back, whichever way it went.
    assert!(down.undo().unwrap());
    assert_eq!(names(&down, 0), "F4 G4 A4 Bb4 C5 D5 E5 F5");
    assert!(!down.can_undo());
}

#[test]
fn a_passage_moves_and_the_key_comes_back_after_it() {
    let bars: String = (1..=4).map(|n| measure(n, (n == 1).then_some(0), &(note("C", 0, 4, "") + &note("E", 0, 4, "")))).collect();
    let mut editor = Editor::open(score(&[bars]).into_bytes()).unwrap();
    let before = pitches(&editor, 0);
    editor.transpose_by(&to(1, Way::Up, None, Some((1, 2)))).unwrap();
    let after = pitches(&editor, 0);
    // Four notes per two bars: the bars outside the passage are as they were.
    assert_eq!(&after[..2], &before[..2]);
    assert_eq!(&after[6..], &before[6..]);
    assert_ne!(&after[2..6], &before[2..6]);
    assert_eq!((key(&editor, 0, 0), key(&editor, 0, 1), key(&editor, 0, 2), key(&editor, 0, 3)), (Some(0), Some(1), None, Some(0)));
    assert_eq!(editor.import().score.parts[0].measures.len(), 4);
    assert!(editor.undo().unwrap());
    assert_eq!(pitches(&editor, 0), before);
    assert_eq!(key(&editor, 0, 1), None);
    assert_eq!(key(&editor, 0, 3), None);
}

#[test]
fn every_part_moves_by_the_interval_of_the_part_it_is_asked_from() {
    // A flute in C and a clarinet that reads a tone higher.
    let flute = measure(1, Some(0), &note("C", 0, 5, ""));
    let clarinet = measure(1, Some(2), &note("D", 0, 5, ""));
    let mut editor = Editor::open(score(&[flute, clarinet]).into_bytes()).unwrap();
    editor.transpose_by(&to(-1, Way::Down, None, None)).unwrap();
    assert_eq!((key(&editor, 0, 0), key(&editor, 1, 0)), (Some(-1), Some(1)));
    assert_eq!((names(&editor, 0), names(&editor, 1)), ("F4".into(), "G4".into()));
}

#[test]
fn what_cannot_be_written_leaves_the_score_alone() {
    let mut editor = Editor::open(f_major().into_bytes()).unwrap();
    let saved = editor.save().unwrap();
    assert!(editor.transpose_by(&to(9, Way::Up, None, None)).is_err(), "ten sharps are not a key");
    assert!(editor.transpose_by(&to(-2, Way::Up, None, Some((0, 9)))).is_err(), "no such measure");
    assert!(editor.transpose_by(&to(-2, Way::Up, None, Some((1, 0)))).is_err());
    assert!(editor.transpose_by(&Transposition { by: Move::Semitones(1), part: Some(3), measures: None }).is_err());
    assert!(!editor.is_modified() && !editor.can_undo());
    assert_eq!(editor.save().unwrap(), saved);
    // Moving into the key it is in changes nothing and takes no step.
    editor.transpose_by(&to(-1, Way::Up, None, None)).unwrap();
    assert!(!editor.can_undo());
}

#[test]
fn a_preview_changes_nothing_and_shows_what_the_move_makes() {
    let editor = Editor::open(f_major().into_bytes()).unwrap();
    let saved = editor.save().unwrap();
    let moved = editor.transposed(&to(0, Way::Down, None, None)).unwrap();
    assert!(!editor.is_modified() && editor.save().unwrap() == saved);
    let highest = |score: &craft_notation::Score| {
        score.parts[0].measures.iter().flat_map(|m| &m.events).flat_map(|e| &e.notes).filter_map(|n| n.pitch).map(|p| p.midi()).max()
    };
    assert!(highest(&moved) < highest(&editor.import().score));
    assert_eq!(editor.key_at(0, 1), Some((-1, None)));
    assert_eq!(editor.key_at(0, 9), None);
}

#[test]
fn a_tie_across_the_edge_of_a_passage_is_found_by_the_check() {
    let bars = measure(1, Some(0), &note("C", 0, 4, r#"<tie type="start"/>"#)) + &measure(2, None, &note("C", 0, 4, r#"<tie type="stop"/>"#));
    let editor = Editor::open(score(&[bars]).into_bytes()).unwrap();
    let moved = editor.transposed(&to(1, Way::Up, None, Some((0, 0)))).unwrap();
    let ties = craft_notation::check(&moved, |_, _| None).into_iter().filter(|f| matches!(f, craft_notation::Finding::Tie { .. })).count();
    assert!(ties > 0, "the tie no longer joins two notes of one pitch");
    let before = craft_notation::check(&editor.import().score, |_, _| None);
    assert!(before.iter().all(|f| !matches!(f, craft_notation::Finding::Tie { .. })));
}
