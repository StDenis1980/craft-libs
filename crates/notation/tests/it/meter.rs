use craft_notation::{Editor, InnerMeters, Leftover, MeterChange, MeterError, MeterMode};

/// Two instruments, six 3/4 measures; measure 4 (index 3) opens 6/8; every measure but the
/// first holds a whole measure of music.
fn score(pickup: bool) -> String {
    let note = |d: u32| format!("<note><pitch><step>G</step><octave>4</octave></pitch><duration>{d}</duration><type>quarter</type></note>");
    let bars = |first: &str| -> String {
        (1..=6)
            .map(|n| {
                let head = match n {
                    1 => format!("{first}<attributes><divisions>2</divisions><time><beats>3</beats><beat-type>4</beat-type></time></attributes>"),
                    4 => "<attributes><time><beats>6</beats><beat-type>8</beat-type></time></attributes>".to_string(),
                    _ => String::new(),
                };
                let music = if n == 1 && pickup { note(2) } else { note(2) + &note(2) + &note(2) };
                let open = if n == 1 && pickup { "<measure number=\"1\" implicit=\"yes\">" } else { "<measure number=\"x\">" };
                let open = open.replace('x', &n.to_string());
                format!("{open}{head}{music}</measure>")
            })
            .collect()
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><score-partwise><part-list><score-part id=\"P1\"><part-name>A</part-name></score-part>\
         <score-part id=\"P2\"><part-name>B</part-name></score-part></part-list><part id=\"P1\">{}</part><part id=\"P2\">{}</part></score-partwise>",
        bars(""),
        bars("")
    )
}

fn change(beats: u8, beat_type: u8, from: usize, to: Option<usize>) -> MeterChange {
    MeterChange {
        mode: MeterMode::SignatureOnly,
        beats,
        beat_type,
        from,
        to,
        inner: InnerMeters::Single,
        allow_mismatch: false,
        leftover: Leftover::Block,
        ratio: (1, 1),
        preserve_tempo: true,
    }
}

fn notes(xml: &str) -> Vec<&str> {
    xml.split("<note>").skip(1).map(|n| n.split("</note>").next().unwrap_or("")).collect()
}

fn saved(editor: &Editor) -> String {
    String::from_utf8(editor.save().unwrap()).unwrap()
}

/// Same-length meters change at once and keep every note; one undo takes it back exactly.
#[test]
fn a_sign_of_the_same_length_changes_in_every_part_and_undoes_in_one_step() {
    let before = score(false);
    let mut editor = Editor::open(before.clone().into_bytes()).unwrap();
    let plan = editor.change_meter(&change(6, 8, 0, Some(2))).unwrap();
    assert!(plan.mismatched == 0 && !plan.unchanged && plan.measures_before == plan.measures_after);
    let after = saved(&editor);
    assert_eq!(notes(&after), notes(&before), "no note moves");
    assert_eq!(after.matches("<beat-type>8</beat-type>").count(), 4, "first measure of both parts, and the old 6/8 of both");
    assert!(editor.undo().unwrap());
    assert_eq!(saved(&editor), before);
    assert!(!editor.can_undo(), "one step in all");
}

/// A meter of another length needs a yes, and then nothing is cut or padded.
#[test]
fn a_meter_that_the_measures_do_not_fill_asks_first() {
    let mut editor = Editor::open(score(false).into_bytes()).unwrap();
    let ask = change(4, 4, 0, Some(2));
    let plan = editor.preview_meter_change(&ChangeAllow(&ask).yes()).unwrap();
    assert!(plan.mismatched > 0 && plan.first_mismatch == Some(1), "measure 0 is taken for a pickup");
    assert!(matches!(editor.change_meter(&ask), Err(MeterError::Mismatch { first: 1, .. })));
    assert!(!editor.can_undo(), "a refusal changes nothing");
    let before = notes(&saved(&editor)).len();
    editor.change_meter(&ChangeAllow(&ask).yes()).unwrap();
    assert_eq!(notes(&saved(&editor)).len(), before);
}

struct ChangeAllow<'a>(&'a MeterChange);

impl ChangeAllow<'_> {
    fn yes(&self) -> MeterChange {
        MeterChange { allow_mismatch: true, ..self.0.clone() }
    }
}

/// A pickup at the start of the score is not a measure that fails to fill the meter.
#[test]
fn a_pickup_is_not_counted_as_a_mismatch() {
    let editor = Editor::open(score(true).into_bytes()).unwrap();
    let plan = editor.preview_meter_change(&change(6, 8, 0, Some(2))).unwrap();
    assert_eq!(plan.mismatched, 0);
}

/// A passage in the middle gives the meter that stood before it back after it.
#[test]
fn a_passage_puts_the_old_meter_back_after_it() {
    let mut editor = Editor::open(score(false).into_bytes()).unwrap();
    let plan = editor.change_meter(&change(3, 4, 3, Some(4))).unwrap();
    assert!(plan.restored && plan.to == 4);
    let after = saved(&editor);
    let at = |n: usize| after.split("<measure ").nth(n + 1).unwrap_or("").split("</measure>").next().unwrap_or("").to_string();
    assert!(!at(2).contains("<time"), "before the passage is as it was");
    assert!(at(3).contains("<beats>3</beats>"));
    assert!(at(5).contains("<beats>6</beats>"), "the 6/8 is back after the passage");
}

/// The signs inside a passage are the user's to decide on.
#[test]
fn signs_inside_the_passage_are_asked_about() {
    let mut editor = Editor::open(score(false).into_bytes()).unwrap();
    let ask = MeterChange { inner: InnerMeters::Ask, ..change(2, 4, 0, None) };
    let ask = MeterChange { allow_mismatch: true, ..ask };
    assert!(matches!(editor.change_meter(&ask), Err(MeterError::InnerMeters { count: 1, first: 3 })));
    let until = editor.preview_meter_change(&MeterChange { inner: InnerMeters::UntilNext, ..ask.clone() }).unwrap();
    assert_eq!(until.to, 2);
    let single = editor.change_meter(&MeterChange { inner: InnerMeters::Single, ..ask }).unwrap();
    assert_eq!((single.removed_signs, single.to), (1, 5));
    assert!(!saved(&editor).contains("<beat-type>8</beat-type>"));
}

/// Nonsense asks are refused, not panicked on, and change nothing.
#[test]
fn a_bad_ask_is_refused() {
    let mut editor = Editor::open(score(false).into_bytes()).unwrap();
    for bad in [change(0, 4, 0, None), change(3, 3, 0, None), change(3, 4, 9, None), change(3, 4, 3, Some(1)), change(3, 4, 0, Some(99))] {
        assert!(editor.change_meter(&bad).is_err());
    }
    assert!(!editor.can_undo());
}

/// A change that leaves the score as it is adds no step.
#[test]
fn nothing_to_change_is_no_step() {
    let mut editor = Editor::open(score(false).into_bytes()).unwrap();
    let plan = editor.change_meter(&change(3, 4, 0, Some(2))).unwrap();
    assert!(plan.unchanged && !editor.can_undo());
}

// ---- Regroup: the music counted again into measures of the new meter ----

fn part(measures: &[&str]) -> String {
    let bars: String = measures
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let head =
                if i == 0 { "<attributes><divisions>2</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>" } else { "" };
            format!("<measure number=\"{}\">{head}{body}</measure>", i + 1)
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><score-partwise><part-list><score-part id=\"P1\"><part-name>A</part-name></score-part></part-list>\
         <part id=\"P1\">{bars}</part></score-partwise>"
    )
}

const WHOLE: &str = "<note><pitch><step>E</step><octave>4</octave></pitch><duration>8</duration><type>whole</type></note>";
const WHOLE_REST: &str = "<note><rest measure=\"yes\"/><duration>8</duration></note>";
const QUARTER: &str = "<note><pitch><step>G</step><octave>4</octave></pitch><duration>2</duration><type>quarter</type></note>";

fn four_quarters() -> String {
    QUARTER.repeat(4)
}

fn regroup(beats: u8, beat_type: u8, from: usize, to: Option<usize>, leftover: Leftover) -> MeterChange {
    MeterChange { mode: MeterMode::Regroup, leftover, ..change(beats, beat_type, from, to) }
}

/// How much music each measure of the first instrument holds, as a part of a whole note.
fn filled(editor: &Editor) -> Vec<craft_notation::Time> {
    editor.import().score.parts[0]
        .measures
        .iter()
        .map(|m| m.events.iter().filter_map(|e| e.onset.checked_add(e.duration)).max().unwrap_or(craft_notation::Time::ZERO))
        .collect()
}

fn t(num: u64, den: u64) -> craft_notation::Time {
    craft_notation::Time::new(num, den).unwrap()
}

/// Two measures of 4/4 become four of 2/4: the whole note is tied over the new bar line, the
/// rest is two rests, no pitch changes, and one undo takes it all back.
#[test]
fn counting_again_ties_a_note_over_the_new_bar_line() {
    let before = part(&[WHOLE, WHOLE_REST]);
    let mut editor = Editor::open(before.clone().into_bytes()).unwrap();
    let plan = editor.change_meter(&regroup(2, 4, 0, None, Leftover::Block)).unwrap();
    assert_eq!((plan.measures_before, plan.measures_after), (2, 4));
    assert!(!plan.short_last && !plan.padded);
    assert_eq!(filled(&editor), vec![t(1, 2); 4]);
    let first = &editor.import().score.parts[0].measures;
    assert!(first[0].events[0].notes[0].tie_start && first[1].events[0].notes[0].tie_stop);
    assert_eq!(first[0].events[0].notes[0].pitch, first[1].events[0].notes[0].pitch);
    assert!(editor.undo().unwrap() && !editor.can_undo());
    assert_eq!(saved(&editor), before);
}

/// A first measure that holds less than its meter and is not marked as a pickup is one.
#[test]
fn an_unmarked_pickup_keeps_its_length() {
    let pickup = "<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><type>eighth</type></note>";
    let full = "<note><pitch><step>G</step><octave>4</octave></pitch><duration>8</duration><type>whole</type></note>";
    let mut editor = Editor::open(part(&[pickup, full, full]).into_bytes()).unwrap();
    editor.change_meter(&regroup(2, 4, 0, None, Leftover::Block)).unwrap();
    let filled = filled(&editor);
    assert_eq!(filled[0], t(1, 8), "the pickup is not padded");
    assert!(filled[1..].iter().all(|f| *f == t(1, 2)));
}

/// Music left over is the user's to place; a last measure that was short already stays short.
#[test]
fn what_is_left_over_is_asked_about_unless_it_was_short_before() {
    let one = part(&[&four_quarters()]);
    let mut editor = Editor::open(one.clone().into_bytes()).unwrap();
    assert!(matches!(editor.change_meter(&regroup(3, 4, 0, None, Leftover::Block)), Err(MeterError::Leftover { num: 1, den: 4 })));
    assert!(!editor.can_undo() && saved(&editor) == one);

    let plan = editor.change_meter(&regroup(3, 4, 0, None, Leftover::Pad)).unwrap();
    assert!(plan.padded && !plan.short_last);
    assert_eq!(filled(&editor), vec![t(3, 4), t(3, 4)], "rests fill it");
    assert!(editor.undo().unwrap());

    let plan = editor.change_meter(&regroup(3, 4, 0, None, Leftover::Short)).unwrap();
    assert!(plan.short_last);
    assert_eq!(filled(&editor), vec![t(3, 4), t(1, 4)], "the music, and nothing added");

    // The same with a last measure that was short in the file: no question.
    let two = part(&[&four_quarters(), &QUARTER.repeat(3)]);
    let mut editor = Editor::open(two.into_bytes()).unwrap();
    editor.change_meter(&regroup(3, 4, 0, None, Leftover::Block)).unwrap();
    assert_eq!(filled(&editor), vec![t(3, 4), t(3, 4), t(1, 4)]);
}

/// A measure that holds more than its meter, or less with music after it, is named.
#[test]
fn overfull_and_incomplete_measures_are_named() {
    let over = part(&[&QUARTER.repeat(5)]);
    let mut editor = Editor::open(over.into_bytes()).unwrap();
    assert!(matches!(editor.change_meter(&regroup(2, 4, 0, None, Leftover::Pad)), Err(MeterError::Overfull { measure: 0 })));

    let short = part(&[&four_quarters(), &QUARTER.repeat(3), &four_quarters()]);
    let mut editor = Editor::open(short.into_bytes()).unwrap();
    assert!(matches!(editor.change_meter(&regroup(2, 4, 0, None, Leftover::Pad)), Err(MeterError::Incomplete { measure: 1 })));
    assert!(!editor.can_undo());
}

/// Only the measures asked for are counted again; the meter that stood comes back after
/// them and the later measures are numbered on.
#[test]
fn a_range_leaves_the_rest_alone() {
    let before = part(&[WHOLE, WHOLE, WHOLE]);
    let mut editor = Editor::open(before.into_bytes()).unwrap();
    let plan = editor.change_meter(&regroup(2, 4, 1, Some(1), Leftover::Block)).unwrap();
    assert_eq!((plan.measures_after, plan.restored), (4, true));
    assert_eq!(filled(&editor), vec![t(1, 1), t(1, 2), t(1, 2), t(1, 1)]);
    let after = saved(&editor);
    assert!(after.contains("<measure number=\"4\">") && !after.contains("<measure number=\"5\">"));
    assert_eq!(after.matches("<beats>4</beats>").count(), 2, "4/4 at the start and again after the passage");
}

// ---- Scale: the music made longer or shorter, then counted again ----

fn scale(beats: u8, beat_type: u8, times: u32, per: u32) -> MeterChange {
    MeterChange { mode: MeterMode::Scale, ratio: (times, per), leftover: Leftover::Block, ..change(beats, beat_type, 0, None) }
}

fn pitches(editor: &Editor) -> Vec<(craft_notation::Step, i8)> {
    let part = &editor.import().score.parts[0];
    part.measures
        .iter()
        .flat_map(|m| m.events.iter())
        .filter(|e| !e.grace)
        .flat_map(|e| e.notes.iter())
        .filter_map(|n| n.pitch)
        .map(|p| (p.step, p.octave))
        .collect()
}

/// A small piece in 12/8 with a pickup that is not marked as one, and a tempo mark.
fn slow_dance() -> String {
    let eighth = |step: &str| format!("<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>1</duration><type>eighth</type></note>");
    let bar = |steps: &str| steps.chars().map(|c| eighth(&c.to_string())).collect::<String>();
    let tempo = "<direction><direction-type><metronome><beat-unit>quarter</beat-unit><per-minute>50</per-minute></metronome></direction-type><sound tempo=\"50\"/></direction>";
    let head = "<attributes><divisions>2</divisions><time><beats>12</beats><beat-type>8</beat-type></time></attributes>";
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><score-partwise><part-list><score-part id=\"P1\"><part-name>A</part-name></score-part></part-list>\
         <part id=\"P1\"><measure number=\"1\">{head}{tempo}{}</measure><measure number=\"2\">{}</measure><measure number=\"3\">{}</measure></part></score-partwise>",
        bar("G"),
        bar("ABCDEFGABCDE"),
        bar("CDEFGABCDEFG"),
    )
}

/// Every eighth becomes a quarter: 12/8 becomes 3/4, a bar becomes four, the pickup stays
/// one note, and the tempo mark says the same speed of a longer note.
#[test]
fn doubling_the_lengths_makes_four_measures_of_each_and_keeps_the_pitches() {
    let before = slow_dance();
    let mut editor = Editor::open(before.clone().into_bytes()).unwrap();
    let pitches_before = pitches(&editor);
    let plan = editor.change_meter(&scale(3, 4, 2, 1)).unwrap();
    assert_eq!((plan.measures_before, plan.measures_after, plan.tempo_marks), (3, 9, 2));
    assert_eq!(filled(&editor), [vec![t(1, 4)], vec![t(3, 4); 8]].concat(), "a pickup of a quarter, then eight measures of 3/4");
    assert_eq!(pitches(&editor), pitches_before);
    let after = saved(&editor);
    assert!(after.contains("<beat-unit>half</beat-unit>") && after.contains("<per-minute>50</per-minute>"));
    assert!(after.contains("tempo=\"100\""), "a quarter a minute doubles");
    assert!(!after.contains("<type>eighth</type>"));
    assert!(editor.undo().unwrap() && !editor.can_undo());
    assert_eq!(saved(&editor), before);
}

/// Halving: four 3/4 measures of quarters become one of 12/8 in eighths.
#[test]
fn halving_the_lengths_joins_measures() {
    let bars: Vec<String> = (0..4).map(|_| QUARTER.repeat(3)).collect();
    let refs: Vec<&str> = bars.iter().map(String::as_str).collect();
    let score = part(&refs).replacen("<beats>4</beats><beat-type>4</beat-type>", "<beats>3</beats><beat-type>4</beat-type>", 1);
    let mut editor = Editor::open(score.into_bytes()).unwrap();
    let before = pitches(&editor);
    let plan = editor.change_meter(&scale(12, 8, 1, 2)).unwrap();
    assert_eq!((plan.measures_before, plan.measures_after), (4, 1));
    assert_eq!(filled(&editor), vec![t(3, 2)]);
    assert_eq!(pitches(&editor), before);
    assert!(saved(&editor).contains("<type>eighth</type>"));
}

/// Ratios this does not do yet are refused; with the tempo left alone, the marks stay.
#[test]
fn other_ratios_are_refused_and_the_tempo_can_stay() {
    let mut editor = Editor::open(slow_dance().into_bytes()).unwrap();
    for bad in [(3, 2), (2, 3), (8, 1), (0, 1), (1, 1)] {
        assert!(matches!(editor.change_meter(&scale(3, 4, bad.0, bad.1)), Err(MeterError::BadRatio)), "{bad:?}");
    }
    let keep = MeterChange { preserve_tempo: false, ..scale(3, 4, 2, 1) };
    editor.change_meter(&keep).unwrap();
    let after = saved(&editor);
    assert!(after.contains("<beat-unit>quarter</beat-unit>") && after.contains("tempo=\"50\""));
}

/// A mark written before the start of its measure (`<offset>` below zero) stays before the
/// note it belongs to in every mode, and the result is a score that opens again.
#[test]
fn a_mark_with_a_negative_offset_survives_both_ways_of_counting() {
    // After the first eighth of measure 2, one unit back: at the start of that measure.
    let (head, tail) = slow_dance().split_once("<measure number=\"2\">").map(|(a, b)| (a.to_string(), b.to_string())).unwrap();
    let (first, rest) = tail.split_once("</note>").unwrap();
    let mark = "<direction><direction-type><words>Fine</words></direction-type><offset>-1</offset></direction>";
    let before = format!("{head}<measure number=\"2\">{first}</note>{mark}{rest}");
    for change in [scale(3, 4, 2, 1), MeterChange { mode: MeterMode::Regroup, ..scale(3, 4, 1, 1) }] {
        let mut editor = Editor::open(before.clone().into_bytes()).unwrap();
        editor.change_meter(&change).unwrap();
        let after = saved(&editor);
        assert!(after.contains("Fine") && !after.contains("<offset>-"), "folded into its place");
        assert!(Editor::open(after.into_bytes()).is_ok());
    }
}
