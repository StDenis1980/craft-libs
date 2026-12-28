//! Looking a score over before it is printed: what a player would stop at. Nothing is changed.

use crate::{ChangeKind, Instrument, Measure, NoteRef, Part, Pitch, Score, Step, Time};

/// The most findings that are worth listing.
const MOST: usize = 500;

/// Something to look at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Finding {
    /// A note below or above what the instrument plays.
    OutOfRange { note: NoteRef, pitch: Pitch },
    /// Measures `first` to `last` in which nobody plays.
    Silent { first: usize, last: usize },
    /// A staff whose notes and rests do not add up to the time signature.
    Length { part: usize, measure: usize },
    /// A tie with no note of the same pitch at its other end.
    Tie { note: NoteRef },
    /// A slur that starts and never ends, or ends and never started.
    Slur { note: NoteRef },
}

impl Finding {
    /// The first measure it is about.
    pub fn measure(&self) -> usize {
        match *self {
            Finding::OutOfRange { note, .. } | Finding::Tie { note } | Finding::Slur { note } => note.measure,
            Finding::Silent { first, .. } => first,
            Finding::Length { measure, .. } => measure,
        }
    }
}

impl Pitch {
    /// The MIDI number: middle C is 60.
    pub fn midi(&self) -> i32 {
        let step = match self.step {
            Step::C => 0,
            Step::D => 2,
            Step::E => 4,
            Step::F => 5,
            Step::G => 7,
            Step::A => 9,
            Step::B => 11,
        };
        // A quarter tone counts as the half step it leans to.
        12 * (i32::from(self.octave) + 1) + step + self.alter.round().clamp(-4.0, 4.0) as i32
    }

    /// A note as people type it: `C4`, `F#5`, `Bb3`.
    pub fn parse(text: &str) -> Option<Pitch> {
        let mut chars = text.trim().chars();
        let step = match chars.next()?.to_ascii_uppercase() {
            'C' => Step::C,
            'D' => Step::D,
            'E' => Step::E,
            'F' => Step::F,
            'G' => Step::G,
            'A' => Step::A,
            'B' => Step::B,
            _ => return None,
        };
        let rest = chars.as_str();
        let (alter, octave) = match rest.chars().next()? {
            '#' | '♯' => (1.0, rest.get(rest.chars().next()?.len_utf8()..)?),
            'b' | '♭' => (-1.0, rest.get(rest.chars().next()?.len_utf8()..)?),
            _ => (0.0, rest),
        };
        let octave = octave.parse::<i8>().ok().filter(|o| (0..=9).contains(o))?;
        Some(Pitch { step, alter, octave })
    }
}

/// Everything to look at, by measure. `range` gives the lowest and highest MIDI number of a
/// part, or nothing where its instrument is not known.
pub fn check(score: &Score, range: impl Fn(usize, &Part) -> Option<(u8, u8)>) -> Vec<Finding> {
    let mut found = Vec::new();
    for (p, part) in score.parts.iter().enumerate() {
        if let Some(limits) = range(p, part) {
            out_of_range(p, part, limits, &mut found);
        }
        lengths(p, part, &mut found);
        joins(p, part, &mut found);
    }
    silent(score, &mut found);
    found.sort_by_key(Finding::measure);
    found.truncate(MOST);
    found
}

/// The range the instrument of the part has, if the part says which it is.
pub fn usual_range(part: &Part) -> Option<(u8, u8)> {
    Instrument::of(part).and_then(Instrument::range)
}

/// The notes of a measure with their places, as a [`NoteRef`] counts them.
fn notes(part: usize, index: usize, measure: &Measure) -> impl Iterator<Item = (NoteRef, &crate::Event, &crate::Note)> {
    let mut at = 0;
    measure.events.iter().flat_map(move |event| {
        let first = at;
        at += event.notes.len().max(1);
        event.notes.iter().enumerate().map(move |(n, note)| (NoteRef { part, measure: index, note: first + n }, event, note))
    })
}

fn out_of_range(p: usize, part: &Part, (low, high): (u8, u8), found: &mut Vec<Finding>) {
    for (m, measure) in part.measures.iter().enumerate() {
        for (at, _, note) in notes(p, m, measure) {
            if let Some(pitch) = note.pitch.filter(|n| !(i32::from(low)..=i32::from(high)).contains(&n.midi())) {
                found.push(Finding::OutOfRange { note: at, pitch });
            }
        }
    }
}

fn lengths(p: usize, part: &Part, found: &mut Vec<Finding>) {
    let mut meter = None;
    for (m, measure) in part.measures.iter().enumerate() {
        for change in &measure.changes {
            if let ChangeKind::Meter { beats, beat_type } = &change.kind {
                meter = Time::new(beats.iter().map(|b| u64::from(*b)).sum(), u64::from(*beat_type));
            }
        }
        let Some(meter) = meter.filter(|_| !measure.implicit && measure.rest_count <= 1) else { continue };
        // How far each staff's music reaches.
        let mut reaches: Vec<(u8, Time)> = Vec::new();
        for event in measure.events.iter().filter(|e| !e.grace) {
            let Some(end) = event.onset.checked_add(event.duration) else { continue };
            match reaches.iter_mut().find(|r| r.0 == event.staff) {
                Some(reach) => reach.1 = reach.1.max(end),
                None => reaches.push((event.staff, end)),
            }
        }
        if reaches.iter().any(|r| r.1 != meter) {
            found.push(Finding::Length { part: p, measure: m });
        }
    }
}

/// Ties and slurs whose other end is missing, voice by voice.
fn joins(p: usize, part: &Part, found: &mut Vec<Finding>) {
    let mut voices: Vec<(u8, &str)> = part.measures.iter().flat_map(|m| m.events.iter().map(|e| (e.staff, e.voice.as_str()))).collect();
    voices.sort_unstable();
    voices.dedup();
    for (staff, voice) in voices {
        // Ties waiting for their end, and slurs that are open, by number.
        let mut tied: Vec<(NoteRef, i32)> = Vec::new();
        let mut slurs: Vec<(u8, NoteRef)> = Vec::new();
        for (m, measure) in part.measures.iter().enumerate() {
            let mut line: Vec<(NoteRef, &crate::Event)> = Vec::new();
            let mut at = 0;
            for event in &measure.events {
                if event.staff == staff && event.voice == voice && !event.grace {
                    line.push((NoteRef { part: p, measure: m, note: at }, event));
                }
                at += event.notes.len().max(1);
            }
            line.sort_by_key(|(_, e)| e.onset);
            for (first, event) in line {
                let mut still: Vec<(NoteRef, i32)> = Vec::new();
                for (n, note) in event.notes.iter().enumerate() {
                    let here = NoteRef { note: first.note + n, ..first };
                    let Some(midi) = note.pitch.map(|p| p.midi()) else { continue };
                    if note.tie_stop {
                        match tied.iter().position(|t| t.1 == midi) {
                            Some(i) => {
                                tied.remove(i);
                            }
                            None => found.push(Finding::Tie { note: here }),
                        }
                    }
                    if note.tie_start {
                        still.push((here, midi));
                    }
                }
                found.extend(tied.drain(..).map(|t| Finding::Tie { note: t.0 }));
                tied = still;
                for span in event.slurs.iter().filter(|s| s.kind == "stop") {
                    match slurs.iter().position(|s| s.0 == span.number) {
                        Some(i) => {
                            slurs.remove(i);
                        }
                        None => found.push(Finding::Slur { note: first }),
                    }
                }
                slurs.extend(event.slurs.iter().filter(|s| s.kind == "start").map(|s| (s.number, first)));
            }
        }
        found.extend(tied.into_iter().map(|t| Finding::Tie { note: t.0 }));
        found.extend(slurs.into_iter().map(|s| Finding::Slur { note: s.1 }));
    }
}

fn silent(score: &Score, found: &mut Vec<Finding>) {
    let count = score.parts.iter().map(|p| p.measures.len()).max().unwrap_or(0);
    let mut run: Option<usize> = None;
    for m in 0..=count {
        let quiet = m < count && score.parts.iter().all(|p| p.measures.get(m).is_none_or(|bar| bar.events.iter().all(|e| e.notes.is_empty())));
        match (quiet, run) {
            (true, None) => run = Some(m),
            (false, Some(first)) => {
                found.push(Finding::Silent { first, last: m - 1 });
                run = None;
            }
            _ => {}
        }
    }
}
