use craft_notation::{Editor, InnerMeters, MeterChange, MeterError, MeterMode};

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
    MeterChange { mode: MeterMode::SignatureOnly, beats, beat_type, from, to, inner: InnerMeters::Single, allow_mismatch: false }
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
