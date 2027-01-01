//! A part taken out of a score as a file of its own.

use craft_notation::{DirectionKind, Editor, import_musicxml};

const REHEARSAL: &str = "<direction><direction-type><rehearsal>A</rehearsal></direction-type></direction>";
const TEMPO: &str =
    r#"<direction><direction-type><metronome><beat-unit>quarter</beat-unit><per-minute>96</per-minute></metronome></direction-type></direction>"#;

fn note(step: &str, tie: &str) -> String {
    format!("<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>4</duration><type>whole</type>{tie}</note>")
}

fn rest() -> &'static str {
    "<note><rest measure=\"yes\"/><duration>4</duration></note>"
}

/// Three parts of ten measures: marks over the top one, a tie and a long rest in the second.
fn score() -> String {
    let measure = |part: usize, n: usize| {
        let attributes = if n == 1 { "<attributes><divisions>1</divisions><key><fifths>1</fifths></key></attributes>" } else { "" };
        let print = if n == 5 { r#"<print new-page="yes" new-system="yes"/>"# } else { "" };
        let marks = if part == 0 && n == 1 { format!("{REHEARSAL}{TEMPO}") } else { String::new() };
        let body = match (part, n) {
            (1, 1) => note("E", r#"<tie type="start"/>"#),
            (1, 2) => note("E", r#"<tie type="stop"/>"#),
            (1, 3..=8) => rest().to_string(),
            (1, _) => note("G", ""),
            (0, _) => note("C", ""),
            _ => note("A", ""),
        };
        format!(r#"<measure number="{n}">{print}{attributes}{marks}{body}</measure>"#)
    };
    let list: String = (0..3).map(|i| format!(r#"<score-part id="P{i}"><part-name>Part {i}</part-name></score-part>"#)).collect();
    let parts: String = (0..3).map(|p| format!(r#"<part id="P{p}">{}</part>"#, (1..=10).map(|n| measure(p, n)).collect::<String>())).collect();
    format!("<score-partwise><part-list>{list}</part-list>{parts}</score-partwise>")
}

#[test]
fn a_middle_part_comes_out_alone_with_the_marks_of_the_score() {
    let editor = Editor::open(score().into_bytes()).unwrap();
    let saved = editor.save().unwrap();
    let alone = import_musicxml(&editor.part_xml(1).unwrap()).unwrap();
    assert!(alone.skipped.is_empty());
    assert_eq!(alone.score.parts.len(), 1);
    assert_eq!(alone.score.parts[0].name, "Part 1");
    // The same notes, ties and keys, measure for measure.
    let whole = &editor.import().score.parts[1];
    assert_eq!(alone.score.parts[0].measures.len(), whole.measures.len());
    for (a, b) in alone.score.parts[0].measures.iter().zip(&whole.measures) {
        assert_eq!(a.events, b.events);
        assert_eq!(a.changes, b.changes);
    }
    // The rehearsal mark and the tempo of the top part are now over this one.
    let first = &alone.score.parts[0].measures[0].directions;
    assert!(first.iter().any(|d| matches!(d.kind, DirectionKind::Tempo { .. })), "{first:?}");
    assert!(first.iter().any(|d| matches!(d.kind, DirectionKind::Text { boxed: true, .. })), "{first:?}");
    // The page and line breaks belong to the full score.
    assert!(alone.score.parts[0].measures.iter().all(|m| !m.new_page && !m.new_system));
    // The score is as it was, and an unknown part gives nothing.
    assert_eq!(editor.save().unwrap(), saved);
    assert!(!editor.is_modified());
    assert!(editor.part_xml(3).is_err());
}

#[test]
fn the_top_and_the_last_part_come_out_too_and_a_long_rest_prints_as_in_the_sheet_of_the_score() {
    let editor = Editor::open(score().into_bytes()).unwrap();
    for part in [0, 2] {
        let alone = import_musicxml(&editor.part_xml(part).unwrap()).unwrap().score;
        assert_eq!(alone.parts.len(), 1);
        assert!(alone.parts[0].measures[0].directions.iter().any(|d| matches!(d.kind, DirectionKind::Tempo { .. })));
    }
    // The sheet made from the saved part has the same runs of rest as the one made from the score.
    let alone = import_musicxml(&editor.part_xml(1).unwrap()).unwrap().score;
    let runs = |score: &craft_notation::Score| -> Vec<u32> { score.parts[0].measures.iter().map(|m| m.rest_count.max(1)).collect() };
    let from_file = alone.single_part(0).unwrap();
    let from_score = editor.import().score.single_part(1).unwrap();
    assert_eq!(runs(&from_file), runs(&from_score));
    assert!(runs(&from_file).iter().any(|r| *r > 1));
    // Where a measure of the sheet starts in the score.
    assert_eq!(from_file.parts[0].first_source_measure(3), 3 + 5);
}

#[test]
fn page_breaks_are_made_once_and_taken_back_in_one_step() {
    let mut editor = Editor::open(score().into_bytes()).unwrap();
    let breaks =
        |e: &Editor| -> Vec<usize> { e.import().score.parts[0].measures.iter().enumerate().filter(|(_, m)| m.new_page).map(|(i, _)| i).collect() };
    assert_eq!(breaks(&editor), [4]);
    // Measure 5 has one already; 0 is where the first page starts anyway.
    editor.set_page_breaks(&[4, 7, 7, 0]).unwrap();
    assert_eq!(breaks(&editor), [4, 7]);
    assert!(editor.undo().unwrap());
    assert_eq!(breaks(&editor), [4]);
    assert!(editor.set_page_breaks(&[99]).is_err());
    assert!(!editor.can_undo());
}

#[test]
fn a_part_on_its_own_keeps_the_breaks_it_has_and_a_full_score_gives_them_up() {
    let editor = Editor::open(score().into_bytes()).unwrap();
    let alone = import_musicxml(&editor.part_xml(1).unwrap()).unwrap().score;
    let mut own = Editor::open(editor.part_xml(1).unwrap()).unwrap();
    own.set_page_breaks(&[8]).unwrap();
    let sheet = own.import().score.single_part(0).unwrap();
    assert!(sheet.parts[0].measures.iter().any(|m| m.new_page));
    // The full score has a break at measure 5; the sheet of a part from it has none.
    assert!(editor.import().score.parts[0].measures[4].new_page);
    assert!(editor.import().score.single_part(1).unwrap().parts[0].measures.iter().all(|m| !m.new_page));
    assert!(alone.single_part(0).unwrap().parts[0].measures.iter().all(|m| !m.new_page));
}
