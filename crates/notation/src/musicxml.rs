//! MusicXML (`score-partwise`, uncompressed) into the model.
//!
//! Page layout and playback data (`print`, `stem`, `defaults`, `sound`, instruments, credits) are
//! not part of the model and are dropped silently. Any other element the importer does not keep is
//! counted in [`Import::skipped`].

use std::collections::{BTreeMap, HashMap};

use craft_xml::{El, Options};

use crate::model::{Group, PageSetup, TextSizes};
use crate::{
    Barline, Change, ChangeKind, Degree, Direction, DirectionKind, Event, Harmony, Lyric, Measure, Note, NoteValue, Part, Pitch, PitchClass, Score,
    Span, Step, Time,
};

/// Most distinct names [`Import::skipped`] lists; the rest are counted together.
const MAX_SKIPPED_NAMES: usize = 64;
/// Longest note or measure, in whole notes: far past any real bar, and keeps later sums small.
const MAX_MEASURE_WHOLES: u64 = 4096;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Xml(#[from] craft_xml::Error),
    #[error(transparent)]
    Archive(#[from] craft_zip::Error),
    #[error("the .mxl archive names no score in META-INF/container.xml")]
    NoScore,
    #[error("not a partwise MusicXML score: the root element is `{0}`")]
    NotPartwise(String),
    #[error("part {part}, measure {measure}: {what}")]
    Invalid { part: String, measure: String, what: &'static str },
}

/// An element the importer met and did not keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub element: String,
    pub count: usize,
}

#[derive(Debug)]
pub struct Import {
    pub score: Score,
    /// What the file holds that the score does not. Empty when everything was kept.
    pub skipped: Vec<Skipped>,
}

#[derive(Default)]
struct Log(BTreeMap<String, usize>);

impl Log {
    fn skip(&mut self, name: &str) {
        let key = if self.0.len() < MAX_SKIPPED_NAMES || self.0.contains_key(name) { name } else { "other elements" };
        *self.0.entry(key.to_string()).or_insert(0) += 1;
    }
}

/// Where the reader is within one part.
struct Cursor {
    /// Divisions per quarter note.
    divisions: u64,
    position: Time,
}

type Read<T> = Result<T, &'static str>;

fn text(el: &El, name: &str) -> Option<String> {
    el.child_text(name).map(|t| t.trim().to_string())
}

fn number<T: std::str::FromStr>(el: &El, name: &str) -> Option<T> {
    el.child_text(name).and_then(|t| t.trim().parse().ok())
}

/// `<duration>` in divisions as musical time.
fn duration(el: &El, cursor: &Cursor) -> Read<Time> {
    let raw: u64 = number(el, "duration").ok_or("a duration is missing or is not a whole number")?;
    let den = cursor.divisions.checked_mul(4).ok_or("divisions are too large")?;
    within_bar(Time::new(raw, den).ok_or("divisions are zero")?)
}

fn within_bar(time: Time) -> Read<Time> {
    (time.num() / time.den() < MAX_MEASURE_WHOLES).then_some(time).ok_or("the measure is too long")
}

fn advance(position: Time, by: Time) -> Read<Time> {
    within_bar(position.checked_add(by).ok_or("the measure is too long")?)
}

fn note_value(name: &str) -> Option<NoteValue> {
    Some(match name {
        "maxima" => NoteValue::Maxima,
        "long" => NoteValue::Long,
        "breve" => NoteValue::Breve,
        "whole" => NoteValue::Whole,
        "half" => NoteValue::Half,
        "quarter" => NoteValue::Quarter,
        "eighth" => NoteValue::Eighth,
        "16th" => NoteValue::N16,
        "32nd" => NoteValue::N32,
        "64th" => NoteValue::N64,
        "128th" => NoteValue::N128,
        "256th" => NoteValue::N256,
        "512th" => NoteValue::N512,
        "1024th" => NoteValue::N1024,
        _ => return None,
    })
}

fn step(el: &El, name: &str) -> Read<Step> {
    Ok(match text(el, name).as_deref() {
        Some("C") => Step::C,
        Some("D") => Step::D,
        Some("E") => Step::E,
        Some("F") => Step::F,
        Some("G") => Step::G,
        Some("A") => Step::A,
        Some("B") => Step::B,
        _ => return Err("a pitch has no step from A to G"),
    })
}

fn alteration(el: &El, name: &str) -> f32 {
    number::<f32>(el, name).filter(|a| a.is_finite()).unwrap_or(0.0)
}

fn pitch(el: &El) -> Read<Pitch> {
    let octave = number(el, "octave").ok_or("a pitch has no octave")?;
    Ok(Pitch { step: step(el, "step")?, alter: alteration(el, "alter"), octave })
}

fn span(el: &El, kind: String) -> Span {
    Span { number: el.attr("number").and_then(|n| n.parse().ok()).unwrap_or(1), kind }
}

/// The name of a fermata: its shape, and "-below" when it is turned over.
fn fermata(el: &El) -> String {
    let shape = match el.text().trim() {
        "angled" => "-short",
        "square" => "-long",
        "double-angled" => "-very-short",
        "double-square" => "-very-long",
        _ => "",
    };
    let below = if el.attr("type") == Some("inverted") { "-below" } else { "" };
    format!("fermata{shape}{below}")
}

/// Slurs, ties, articulations and fermatas of one `<note>`.
fn notations(el: &El, event: &mut Event, note: &mut Note, log: &mut Log) {
    for mark in el.elements() {
        match mark.name.as_str() {
            "slur" => event.slurs.push(span(mark, mark.attr("type").unwrap_or_default().to_string())),
            "slide" | "glissando" => event.slides.push(span(mark, mark.attr("type").unwrap_or_default().to_string())),
            "arpeggiate" => event.arpeggio = true,
            "tied" => match mark.attr("type") {
                Some("start") => note.tie_start = true,
                Some("stop") => note.tie_stop = true,
                _ => {}
            },
            "articulations" => event.articulations.extend(mark.elements().map(|a| a.name.clone())),
            "fermata" => event.articulations.push(fermata(mark)),
            "technical" => {
                for sign in mark.elements() {
                    match sign.name.as_str() {
                        "up-bow" | "down-bow" | "harmonic" | "stopped" => event.articulations.push(sign.name.clone()),
                        "fingering" if (1..=3).contains(&sign.text().trim().chars().count()) => {
                            event.articulations.push(format!("fingering-{}", sign.text().trim()));
                        }
                        other => log.skip(other),
                    }
                }
            }
            "ornaments" => {
                for ornament in mark.elements() {
                    match ornament.name.as_str() {
                        "trill-mark"
                        | "turn"
                        | "delayed-turn"
                        | "inverted-turn"
                        | "delayed-inverted-turn"
                        | "vertical-turn"
                        | "shake"
                        | "mordent"
                        | "inverted-mordent" => event.articulations.push(ornament.name.clone()),
                        "wavy-line" => event.trills.push(span(ornament, ornament.attr("type").unwrap_or_default().to_string())),
                        // Strokes through one stem, or between the note that starts and the one that stops.
                        "tremolo" => match (ornament.attr("type").unwrap_or("single"), ornament.text().trim()) {
                            ("single", strokes @ ("1" | "2" | "3")) => event.articulations.push(format!("tremolo-{strokes}")),
                            (end @ ("start" | "stop"), strokes @ ("1" | "2" | "3")) => event.articulations.push(format!("tremolo-{end}-{strokes}")),
                            _ => log.skip("tremolo"),
                        },
                        other => log.skip(other),
                    }
                }
            }
            // The bracket is engraving; the ratio comes from `time-modification`.
            "tuplet" => {}
            other => log.skip(other),
        }
    }
}

fn lyric(el: &El) -> Lyric {
    Lyric {
        verse: el.attr("number").unwrap_or("1").to_string(),
        text: el.children("text").map(|t| t.text().into_owned()).collect::<Vec<_>>().join(" "),
        syllabic: text(el, "syllabic").unwrap_or_else(|| "single".to_string()),
    }
}

/// One `<note>`: the event it starts (or, in a chord, adds to) and its notehead.
fn read_note(el: &El, cursor: &Cursor, log: &mut Log) -> Read<(Event, Option<Note>)> {
    let grace = el.child("grace").is_some();
    let mut event = Event {
        onset: cursor.position,
        duration: if grace { Time::ZERO } else { duration(el, cursor)? },
        voice: text(el, "voice").unwrap_or_else(|| "1".to_string()),
        staff: number(el, "staff").unwrap_or(1),
        notes: Vec::new(),
        value: None,
        dots: 0,
        tuplet: None,
        grace,
        cue: el.child("cue").is_some(),
        hidden: el.attr("print-object") == Some("no"),
        slurs: Vec::new(),
        slides: Vec::new(),
        arpeggio: false,
        trills: Vec::new(),
        beams: Vec::new(),
        stem_up: None,
        articulations: Vec::new(),
        lyrics: Vec::new(),
    };
    let mut note = Note::default();
    let mut rest = false;
    for child in el.elements() {
        match child.name.as_str() {
            "pitch" => note.pitch = Some(pitch(child)?),
            "rest" => rest = true,
            "accidental" => note.accidental = Some(child.text().trim().to_string()),
            "tie" => match child.attr("type") {
                Some("start") => note.tie_start = true,
                Some("stop") => note.tie_stop = true,
                _ => {}
            },
            "type" => event.value = note_value(child.text().trim()),
            "dot" => event.dots = event.dots.saturating_add(1),
            "time-modification" => {
                event.tuplet = number(child, "actual-notes").zip(number(child, "normal-notes"));
            }
            "beam" => event.beams.push(span(child, child.text().trim().to_string())),
            "notations" => notations(child, &mut event, &mut note, log),
            "lyric" => event.lyrics.push(lyric(child)),
            "duration" | "voice" | "staff" | "grace" | "cue" | "chord" | "unpitched" | "instrument" => {}
            "stem" => match child.text().trim() {
                "up" => event.stem_up = Some(true),
                "down" => event.stem_up = Some(false),
                _ => {}
            },
            other => log.skip(other),
        }
    }
    Ok((event, (!rest).then_some(note)))
}

fn add_note(el: &El, cursor: &mut Cursor, measure: &mut Measure, log: &mut Log) -> Read<()> {
    let (mut event, note) = read_note(el, cursor, log)?;
    if el.child("chord").is_some() {
        let previous = measure.events.last_mut().filter(|e| !e.notes.is_empty()).ok_or("a chord note follows no note")?;
        previous.notes.extend(note);
        previous.slurs.append(&mut event.slurs);
        previous.articulations.append(&mut event.articulations);
        previous.trills.append(&mut event.trills);
        previous.lyrics.append(&mut event.lyrics);
        return Ok(());
    }
    cursor.position = advance(cursor.position, event.duration)?;
    event.notes.extend(note);
    measure.events.push(event);
    Ok(())
}

fn key(el: &El) -> Option<ChangeKind> {
    Some(ChangeKind::Key { fifths: number(el, "fifths")?, mode: text(el, "mode") })
}

fn meter(el: &El) -> Option<ChangeKind> {
    let beats = text(el, "beats")?.split('+').map(|b| b.trim().parse().ok()).collect::<Option<Vec<u32>>>()?;
    let beat_type = number(el, "beat-type").filter(|t| *t > 0)?;
    // A second pair of beats (2/4 + 3/8) has no place in the model.
    (el.children("beats").count() == 1).then_some(ChangeKind::Meter { beats, beat_type })
}

fn clef(el: &El) -> Option<ChangeKind> {
    Some(ChangeKind::Clef { sign: text(el, "sign")?, line: number(el, "line"), octave: number(el, "clef-octave-change").unwrap_or(0) })
}

fn transpose(el: &El) -> Option<ChangeKind> {
    // Doubling an octave below has no place in the model.
    el.child("double").is_none().then_some(())?;
    Some(ChangeKind::Transpose {
        diatonic: number(el, "diatonic").unwrap_or(0),
        chromatic: number(el, "chromatic")?,
        octave: number(el, "octave-change").unwrap_or(0),
    })
}

fn attributes(el: &El, cursor: &mut Cursor, part: &mut Part, measure: &mut Measure, log: &mut Log) -> Read<()> {
    for child in el.elements() {
        let (kind, staff_attr) = match child.name.as_str() {
            "divisions" => {
                cursor.divisions = child.text().trim().parse().ok().filter(|d| *d > 0).ok_or("divisions must be a positive whole number")?;
                continue;
            }
            "staves" => {
                part.staves = child.text().trim().parse().ok().filter(|s| *s > 0).ok_or("staves must be from 1 to 255")?;
                continue;
            }
            "key" => (key(child), child.attr("number")),
            "time" => (meter(child), child.attr("number")),
            "clef" => (clef(child), child.attr("number").or(Some("1"))),
            "transpose" => (transpose(child), child.attr("number")),
            // Staff size is page layout; anything else (tablature tuning, line count) is content.
            "staff-details" if child.elements().all(plain_detail) => match staff_size(child) {
                Some(size) => (Some(size), child.attr("number")),
                // Five lines and no size is the usual staff.
                None if child.child("staff-size").is_none() => continue,
                None => (None, None),
            },
            other => {
                log.skip(other);
                continue;
            }
        };
        match kind {
            Some(kind) => measure.changes.push(Change { onset: cursor.position, staff: staff_attr.and_then(|n| n.parse().ok()), kind }),
            None => log.skip(&child.name),
        }
    }
    Ok(())
}

/// A layout distance, which the file gives in tenths of a staff space.
fn distance(el: &El, name: &str) -> Option<f32> {
    let spaces = text(el, name)?.parse::<f32>().ok()? / 10.0;
    (0.0..=100.0).contains(&spaces).then_some(spaces)
}

/// Whether a staff detail asks for nothing beyond the size of the usual five lines.
fn plain_detail(el: &El) -> bool {
    el.name == "staff-size" || (el.name == "staff-lines" && el.text().trim() == "5")
}

fn staff_size(el: &El) -> Option<ChangeKind> {
    let size = el.child("staff-size")?;
    let percent: f32 = size.attr("scaling").map_or_else(|| size.text().trim().parse().ok(), |s| s.parse().ok())?;
    (30.0..=200.0).contains(&percent).then(|| ChangeKind::StaffSize(percent.round() as u16))
}

fn direction_kinds(el: &El, log: &mut Log) -> Vec<DirectionKind> {
    let mut kinds = Vec::new();
    for mark in el.children("direction-type").flat_map(El::elements) {
        match mark.name.as_str() {
            "dynamics" => kinds.extend(mark.elements().map(|d| {
                let name = if d.name == "other-dynamics" { d.text().trim().to_string() } else { d.name.clone() };
                DirectionKind::Dynamic(name)
            })),
            "words" | "rehearsal" => {
                let bold = mark.name == "rehearsal" || mark.attr("font-weight") == Some("bold");
                kinds.push(DirectionKind::Text {
                    text: mark.text().into_owned(),
                    bold,
                    boxed: mark.name == "rehearsal",
                    below: el.attr("placement") == Some("below"),
                });
            }
            "pedal" => {
                let line = mark.attr("line") == Some("yes");
                kinds.push(DirectionKind::Pedal { mark: mark.attr("type").unwrap_or_default().to_string(), line });
            }
            "octave-shift" => {
                let octaves = if mark.attr("size") == Some("15") { 2 } else { 1 };
                match mark.attr("type") {
                    Some("down") => kinds.push(DirectionKind::OctaveShift(octaves)),
                    Some("up") => kinds.push(DirectionKind::OctaveShift(-octaves)),
                    Some("stop") => kinds.push(DirectionKind::OctaveShift(0)),
                    Some("continue") => {}
                    _ => log.skip("octave-shift"),
                }
            }
            "segno" | "coda" => kinds.push(DirectionKind::Sign(mark.name.clone())),
            "wedge" => kinds.push(DirectionKind::Wedge(mark.attr("type").unwrap_or_default().to_string())),
            "metronome" => match (text(mark, "beat-unit").as_deref().and_then(note_value), text(mark, "per-minute")) {
                (Some(beat), Some(per_minute)) => {
                    let dots = u8::try_from(mark.children("beat-unit-dot").count()).unwrap_or(u8::MAX);
                    kinds.push(DirectionKind::Tempo { beat, dots, per_minute });
                }
                _ => log.skip("metronome"),
            },
            other => log.skip(other),
        }
    }
    kinds
}

/// The cursor moved by the element's `<offset>` (divisions, possibly negative), if it has one.
fn offset_onset(el: &El, cursor: &Cursor) -> Read<Time> {
    let Some(raw) = text(el, "offset") else { return Ok(cursor.position) };
    let raw: i64 = raw.parse().map_err(|_| "an offset is not a whole number")?;
    let den = cursor.divisions.checked_mul(4).ok_or("divisions are too large")?;
    let by = within_bar(Time::new(raw.unsigned_abs(), den).ok_or("divisions are zero")?)?;
    if raw < 0 { cursor.position.checked_sub(by).ok_or("an offset goes before the start of the measure") } else { advance(cursor.position, by) }
}

fn direction(el: &El, cursor: &Cursor, measure: &mut Measure, log: &mut Log) -> Read<()> {
    let onset = offset_onset(el, cursor)?;
    let staff = number(el, "staff");
    for kind in direction_kinds(el, log) {
        measure.directions.push(Direction { onset, staff, kind });
    }
    Ok(())
}

fn harmony(el: &El, cursor: &Cursor, measure: &mut Measure, log: &mut Log) -> Read<()> {
    // Roman numerals, figured functions and stacked chords have no place in the model.
    let Some(root) = el.child("root").filter(|_| el.children("root").count() == 1) else {
        log.skip("harmony");
        return Ok(());
    };
    let bass = match el.child("bass") {
        Some(b) => Some(PitchClass { step: step(b, "bass-step")?, alter: alteration(b, "bass-alter") }),
        None => None,
    };
    let mut degrees = Vec::new();
    for d in el.children("degree") {
        degrees.push(Degree {
            value: number(d, "degree-value").ok_or("a chord degree has no number")?,
            alter: alteration(d, "degree-alter"),
            kind: text(d, "degree-type").unwrap_or_else(|| "add".to_string()),
        });
    }
    if el.child("frame").is_some() {
        log.skip("frame");
    }
    measure.harmonies.push(Harmony {
        onset: offset_onset(el, cursor)?,
        staff: number(el, "staff"),
        root: PitchClass { step: step(root, "root-step")?, alter: alteration(root, "root-alter") },
        kind: text(el, "kind").unwrap_or_default(),
        text: el.child("kind").and_then(|k| k.attr("text")).map(str::to_string),
        bass,
        degrees,
    });
    Ok(())
}

fn barline(el: &El, log: &mut Log) -> Barline {
    let mut bar = Barline { location: el.attr("location").unwrap_or("right").to_string(), ..Barline::default() };
    for child in el.elements() {
        match child.name.as_str() {
            "bar-style" => bar.style = Some(child.text().trim().to_string()),
            "fermata" => bar.fermata = Some(fermata(child)),
            "repeat" => bar.repeat = child.attr("direction").map(str::to_string),
            "ending" => {
                bar.ending = Some((child.attr("number").unwrap_or_default().to_string(), child.attr("type").unwrap_or_default().to_string()));
            }
            other => log.skip(other),
        }
    }
    bar
}

/// Laying a bar out and editing it take time with the square of what is in it, so a bar
/// far beyond any music is refused: it would hang the program.
const MAX_MEASURE_NOTES: usize = 4000;
const MAX_MEASURE_MARKS: usize = 1000;

fn read_measure(el: &El, cursor: &mut Cursor, part: &mut Part, measure: &mut Measure, log: &mut Log) -> Read<()> {
    cursor.position = Time::ZERO;
    if el.children("note").count() > MAX_MEASURE_NOTES {
        return Err("the measure has too many notes");
    }
    if el.elements().filter(|c| matches!(c.name.as_str(), "direction" | "harmony")).count() > MAX_MEASURE_MARKS {
        return Err("the measure has too many marks");
    }
    for child in el.elements() {
        match child.name.as_str() {
            "note" => add_note(child, cursor, measure, log)?,
            "attributes" => attributes(child, cursor, part, measure, log)?,
            "direction" => direction(child, cursor, measure, log)?,
            "harmony" => harmony(child, cursor, measure, log)?,
            "barline" => measure.barlines.push(barline(child, log)),
            "backup" => {
                let back = duration(child, cursor)?;
                cursor.position = cursor.position.checked_sub(back).ok_or("`backup` goes before the start of the measure")?;
            }
            "forward" => {
                let ahead = duration(child, cursor)?;
                cursor.position = advance(cursor.position, ahead)?;
            }
            "print" => {
                measure.new_page |= child.attr("new-page") == Some("yes");
                measure.new_system |= child.attr("new-system") == Some("yes");
                if let Some(layout) = child.child("system-layout") {
                    measure.system_distance = distance(layout, "system-distance").or(measure.system_distance);
                    measure.top_system_distance = distance(layout, "top-system-distance").or(measure.top_system_distance);
                }
                for layout in child.children("staff-layout").take(16) {
                    if let Some(space) = distance(layout, "staff-distance") {
                        let staff = layout.attr("number").and_then(|n| n.parse().ok()).unwrap_or(1);
                        measure.staff_distances.push((staff, space));
                    }
                }
            }
            "sound" => {}
            other => log.skip(other),
        }
    }
    Ok(())
}

fn read_part(el: &El, name: String, log: &mut Log) -> Result<Part, Error> {
    let id = el.attr("id").unwrap_or_default().to_string();
    let mut part = Part {
        id,
        name,
        abbreviation: String::new(),
        name_hidden: false,
        abbreviation_hidden: false,
        program: None,
        staves: 1,
        measures: Vec::new(),
    };
    let mut cursor = Cursor { divisions: 1, position: Time::ZERO };
    for child in el.children("measure") {
        let mut measure = Measure {
            width: child.attr("width").and_then(|w| w.parse::<f32>().ok()).filter(|w| w.is_finite() && *w > 0.0).map(|w| w / 10.0),
            number: child.attr("number").unwrap_or_default().to_string(),
            implicit: child.attr("implicit") == Some("yes"),
            ..Measure::default()
        };
        read_measure(child, &mut cursor, &mut part, &mut measure, log).map_err(|what| Error::Invalid {
            part: part.id.clone(),
            measure: measure.number.clone(),
            what,
        })?;
        part.measures.push(measure);
    }
    Ok(part)
}

fn composer(root: &El) -> String {
    root.child("identification")
        .into_iter()
        .flat_map(|i| i.children("creator"))
        .find(|c| c.attr("type") == Some("composer"))
        .map(|c| c.text().trim().to_string())
        .unwrap_or_default()
}

const MAX_CREDIT_LINES: usize = 6;
/// A publisher's notice for several rights holders runs to about ten lines.
const MAX_NOTICE_LINES: usize = 12;

/// The centred credits of the first page other than the title, split into the lines that go
/// under the title and those that go to the foot of the page.
fn credits(root: &El, title: &str) -> (Vec<String>, Vec<String>) {
    let rights: Vec<String> =
        root.child("identification").into_iter().flat_map(|i| i.children("rights")).map(|r| r.text().trim().to_string()).collect();
    let mut subtitles = Vec::new();
    let mut footer: Vec<String> = rights.iter().flat_map(|r| r.lines()).map(|l| l.trim().to_string()).collect();
    let first_page = root.children("credit").filter(|c| c.attr("page").is_none_or(|p| p == "1"));
    for words in first_page.filter_map(|c| c.child("credit-words")) {
        if words.attr("justify") != Some("center") && words.attr("halign") != Some("center") {
            continue;
        }
        // Exporters disagree on where credit coordinates start, so go by the wording.
        let whole = words.text();
        let notice = whole.contains('©') || whole.to_lowercase().contains("copyright");
        for line in whole.lines().map(str::trim).filter(|l| !l.is_empty() && *l != title) {
            let target = if notice { &mut footer } else { &mut subtitles };
            if !footer_has(&rights, line) && !target.iter().any(|t| t == line) {
                target.push(line.to_string());
            }
        }
    }
    footer.retain(|l| !l.is_empty());
    subtitles.truncate(MAX_CREDIT_LINES);
    footer.truncate(MAX_NOTICE_LINES);
    (subtitles, footer)
}

fn footer_has(rights: &[String], line: &str) -> bool {
    rights.iter().any(|r| r.contains(line))
}

/// MusicXML measures a page in tenths of a staff space.
fn page_setup(root: &El) -> Option<PageSetup> {
    let spaces = |el: &El, name: &str| text(el, name)?.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0).map(|v| v / 10.0);
    let defaults = root.child("defaults")?;
    let page = defaults.child("page-layout")?;
    let margin = page.child("page-margins").and_then(|m| spaces(m, "left-margin")).unwrap_or(0.0);
    let system_distance = defaults.child("system-layout").and_then(|s| spaces(s, "system-distance")).unwrap_or(0.0);
    let scaling = defaults.child("scaling");
    let size = |name: &str| scaling.and_then(|s| spaces(s, name));
    // `millimeters` per `tenths`; `spaces` has divided both by ten, and a space is ten tenths.
    let space_mm = size("millimeters").zip(size("tenths")).filter(|(_, t)| *t > 0.0).map_or(0.0, |(mm, t)| mm / t * 10.0);
    let width = spaces(page, "page-width")?;
    let height = spaces(page, "page-height")?;
    Some(PageSetup { space_mm, width, height, margin, system_distance, text: TextSizes::default() })
}

/// The sizes of the file's words and first-page credits, which it gives in points.
fn text_sizes(root: &El, space_mm: f32, title: &str, subtitles: &[String], footer: &[String]) -> TextSizes {
    let spaces = |el: &El| {
        let points = el.attr("font-size")?.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)?;
        (space_mm > 0.0).then(|| points * 25.4 / 72.0 / space_mm)
    };
    let credit = |wanted: &[String]| {
        let first_page = root.children("credit").filter(|c| c.attr("page").is_none_or(|p| p == "1"));
        first_page
            .filter_map(|c| c.child("credit-words"))
            .find(|w| w.text().lines().any(|line| wanted.iter().any(|t| t == line.trim())))
            .and_then(spaces)
            .unwrap_or(0.0)
    };
    TextSizes {
        title: credit(&[title.to_string()]),
        subtitle: credit(subtitles),
        footer: credit(footer),
        words: root.child("defaults").and_then(|d| d.child("word-font")).and_then(spaces).unwrap_or(0.0),
        lyrics: root.child("defaults").and_then(|d| d.child("lyric-font")).and_then(spaces).unwrap_or(0.0),
    }
}

/// The most an `.mxl` archive may hold, and the most its score may expand to.
pub(crate) const MXL_LIMITS: craft_zip::Limits = craft_zip::Limits { max_entries: 1024, max_total_bytes: 96 << 20 };
pub(crate) const MAX_SCORE_BYTES: u64 = 64 << 20;

/// The score inside an `.mxl` archive: the first root file its container lists, with its name.
pub(crate) fn root_file(bytes: &[u8]) -> Result<(String, Vec<u8>), Error> {
    let mut archive = craft_zip::Archive::open(bytes, MXL_LIMITS)?;
    let container = archive.read("META-INF/container.xml", 1 << 20)?.ok_or(Error::NoScore)?;
    let container = Options::default().parse(&container)?;
    let path =
        container.child("rootfiles").and_then(|files| files.child("rootfile")).and_then(|file| file.attr("full-path")).ok_or(Error::NoScore)?;
    let score = archive.read(path, MAX_SCORE_BYTES)?.ok_or(Error::NoScore)?;
    Ok((path.to_string(), score))
}

/// More than any score needs, so that a damaged one cannot ask for millions.
const MAX_GROUPS: usize = 64;

/// The part groups of the part list, by the order of their `score-part`s.
fn part_groups(root: &El) -> Vec<Group> {
    let mut open: Vec<(&str, Group)> = Vec::new();
    let mut groups = Vec::new();
    let mut count = 0;
    for el in root.child("part-list").into_iter().flat_map(El::elements) {
        match (el.name.as_str(), el.attr("type")) {
            ("score-part", _) => count += 1,
            ("part-group", Some("start")) if open.len() + groups.len() < MAX_GROUPS => {
                let symbol = text(el, "group-symbol").unwrap_or_default();
                let barline = text(el, "group-barline").is_some_and(|b| b == "yes");
                open.push((el.attr("number").unwrap_or("1"), Group { first: count, last: count, symbol, barline }));
            }
            ("part-group", Some("stop")) => {
                let number = el.attr("number").unwrap_or("1");
                if let Some(at) = open.iter().rposition(|(n, _)| *n == number) {
                    let (_, group) = open.remove(at);
                    if count > group.first {
                        groups.push(Group { last: count - 1, ..group });
                    }
                }
            }
            _ => {}
        }
    }
    groups
}

/// Reads a `score-partwise` MusicXML document, plain (`.musicxml`) or compressed (`.mxl`).
///
/// A file whose tags do not close (a cut-off download) is refused rather than read in part.
pub fn import_musicxml(bytes: &[u8]) -> Result<Import, Error> {
    let unpacked;
    let bytes = if bytes.starts_with(b"PK\x03\x04") {
        unpacked = root_file(bytes)?.1;
        unpacked.as_slice()
    } else {
        bytes
    };
    let options = Options { strict_end_tags: true, ..Options::default() };
    let root = options.parse(bytes)?;
    if root.name != "score-partwise" {
        return Err(Error::NotPartwise(root.name.clone()));
    }
    let names: HashMap<_, _> = root
        .child("part-list")
        .into_iter()
        .flat_map(|l| l.children("score-part"))
        .filter_map(|p| {
            let hidden = |names: [&str; 2]| names.iter().any(|n| p.child(*n).is_some_and(|el| el.attr("print-object") == Some("no")));
            let named = (text(p, "part-name").unwrap_or_default(), hidden(["part-name", "part-name-display"]));
            let short = (text(p, "part-abbreviation").unwrap_or_default(), hidden(["part-abbreviation", "part-abbreviation-display"]));
            let program = p.child("midi-instrument").and_then(|m| text(m, "midi-program")).and_then(|n| n.parse::<u8>().ok());
            Some((p.attr("id")?, (named, short, program)))
        })
        .collect();
    let title = root.child("work").and_then(|w| text(w, "work-title")).or_else(|| text(&root, "movement-title")).unwrap_or_default();
    let mut log = Log::default();
    let mut parts = Vec::new();
    for el in root.children("part") {
        let ((name, name_hidden), (abbreviation, abbreviation_hidden), program) =
            el.attr("id").and_then(|id| names.get(id)).cloned().unwrap_or_default();
        let mut part = read_part(el, name, &mut log)?;
        part.abbreviation = abbreviation;
        part.program = program;
        part.name_hidden = name_hidden;
        part.abbreviation_hidden = abbreviation_hidden;
        parts.push(part);
    }
    let skipped = log.0.into_iter().map(|(element, count)| Skipped { element, count }).collect();
    let (subtitles, footer) = credits(&root, &title);
    let page = page_setup(&root).map(|p| PageSetup { text: text_sizes(&root, p.space_mm, &title, &subtitles, &footer), ..p });
    Ok(Import { score: Score { page, title, subtitles, footer, composer: composer(&root), parts, groups: part_groups(&root) }, skipped })
}
