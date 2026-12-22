//! The score: parts hold measures, measures hold timed events.

use crate::Time;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub title: String,
    pub composer: String,
    pub parts: Vec<Part>,
}

/// One instrument's line or lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub id: String,
    pub name: String,
    /// Number of staves, at least 1 (a piano has 2).
    pub staves: u8,
    pub measures: Vec<Measure>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measure {
    /// The printed number, which need not be numeric ("1", "12a", "X1").
    pub number: String,
    /// A pickup or split bar that is not counted and need not be full.
    pub implicit: bool,
    pub changes: Vec<Change>,
    /// Notes and rests in file order. Voices overlap; sort by [`Event::onset`] as needed.
    pub events: Vec<Event>,
    pub directions: Vec<Direction>,
    pub barlines: Vec<Barline>,
}

/// A key, meter or clef taking effect at `onset` within its measure.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub onset: Time,
    /// The staff it applies to, from 1; `None` for every staff of the part.
    pub staff: Option<u8>,
    pub kind: ChangeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChangeKind {
    /// `fifths` is the number of sharps (positive) or flats (negative).
    Key { fifths: i8, mode: Option<String> },
    /// `beats` keeps additive groups: 3+2/8 is `[3, 2]` over 8.
    Meter { beats: Vec<u32>, beat_type: u32 },
    /// `sign` is G, F, C, percussion or TAB; `octave` shifts the sounding octave.
    Clef { sign: String, line: Option<u8>, octave: i8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

/// A written pitch: the letter, the chromatic alteration and the octave (middle C is C4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pitch {
    pub step: Step,
    /// Semitones; fractions are microtones.
    pub alter: f32,
    pub octave: i8,
}

/// The note shape, independent of the sounding length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteValue {
    Maxima,
    Long,
    Breve,
    Whole,
    Half,
    Quarter,
    Eighth,
    N16,
    N32,
    N64,
    N128,
    N256,
    N512,
    N1024,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    /// `None` for an unpitched (percussion) note.
    pub pitch: Option<Pitch>,
    /// The accidental printed beside the note, if any.
    pub accidental: Option<String>,
    pub tie_start: bool,
    pub tie_stop: bool,
}

/// A slur end or a beam segment, told apart from others by `number`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub number: u8,
    /// The MusicXML value: "start", "stop", "continue", "begin", "end", "forward hook"…
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyric {
    pub verse: String,
    pub text: String,
    /// "single", "begin", "middle" or "end": where the syllable sits in its word.
    pub syllabic: String,
}

/// A chord, a single note or a rest.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// From the start of the measure.
    pub onset: Time,
    /// Sounding length; zero for a grace note.
    pub duration: Time,
    pub voice: String,
    /// From 1.
    pub staff: u8,
    /// Empty for a rest.
    pub notes: Vec<Note>,
    pub value: Option<NoteValue>,
    pub dots: u8,
    /// (actual, normal): `(3, 2)` for a triplet.
    pub tuplet: Option<(u32, u32)>,
    pub grace: bool,
    pub cue: bool,
    pub slurs: Vec<Span>,
    pub beams: Vec<Span>,
    /// MusicXML names: "staccato", "accent", "fermata"…
    pub articulations: Vec<String>,
    pub lyrics: Vec<Lyric>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Direction {
    pub onset: Time,
    pub staff: Option<u8>,
    pub kind: DirectionKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DirectionKind {
    /// "p", "ff", "sfz"…
    Dynamic(String),
    Text(String),
    Tempo {
        beat: NoteValue,
        dots: u8,
        per_minute: String,
    },
    /// A hairpin: "crescendo", "diminuendo" or "stop".
    Wedge(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Barline {
    /// "left", "right" or "middle".
    pub location: String,
    pub style: Option<String>,
    /// "forward" or "backward".
    pub repeat: Option<String>,
    /// Volta numbers and "start", "stop" or "discontinue".
    pub ending: Option<(String, String)>,
}
