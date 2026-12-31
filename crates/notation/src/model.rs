//! The score: parts hold measures, measures hold timed events.

use crate::Time;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    /// The page the file was laid out for, if it says.
    pub page: Option<PageSetup>,
    /// Centred lines under the title, such as a level or an arranger's note.
    pub subtitles: Vec<String>,
    /// Lines for the foot of the page, such as the copyright notice.
    pub footer: Vec<String>,
    pub title: String,
    pub composer: String,
    pub parts: Vec<Part>,
    /// Instruments the file joins at the left of each line.
    pub groups: Vec<Group>,
}

/// Parts from `first` to `last`, both included, that stand together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub first: usize,
    pub last: usize,
    /// "bracket", "square", "brace", or another MusicXML symbol, which draws nothing.
    pub symbol: String,
    /// The barlines run on from one part of the group to the next.
    pub barline: bool,
}

/// One instrument's line or lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub id: String,
    pub name: String,
    /// The short name for the lines after the first; empty if the file gives none.
    pub abbreviation: String,
    /// The file asks for the name, or the short name, not to be printed.
    pub name_hidden: bool,
    pub abbreviation_hidden: bool,
    /// The General MIDI program (from 1) the file plays the part with, which tells the
    /// instrument apart whatever its name.
    pub program: Option<u8>,
    /// Number of staves, at least 1 (a piano has 2).
    pub staves: u8,
    pub measures: Vec<Measure>,
}

/// A page in staff spaces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageSetup {
    pub width: f32,
    /// The printed size of one staff space in millimetres; 0 if the file does not say.
    pub space_mm: f32,
    pub height: f32,
    pub margin: f32,
    /// From the bottom of one system to the top of the next; 0 if the file does not say.
    pub system_distance: f32,
    /// The text sizes the file asks for.
    pub text: TextSizes,
}

/// The sizes of a score's lettering in staff spaces; 0 where the file does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextSizes {
    pub title: f32,
    pub subtitle: f32,
    pub footer: f32,
    /// Words, chord names, the composer.
    pub words: f32,
    pub lyrics: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measure {
    /// How wide the file's own layout made the measure, in staff spaces.
    pub width: Option<f32>,
    /// The printed number, which need not be numeric ("1", "12a", "X1").
    pub number: String,
    /// A pickup or split bar that is not counted and need not be full.
    pub implicit: bool,
    /// How many measures of rest this one stands for on a player's sheet; 0 or 1 for itself.
    pub rest_count: u32,
    /// The file starts a new system here.
    pub new_system: bool,
    /// The file starts a new page here.
    pub new_page: bool,
    /// Where the file puts the system that starts here, in staff spaces: below the system
    /// above, or below the top margin for the first on a page.
    pub system_distance: Option<f32>,
    pub top_system_distance: Option<f32>,
    /// The room above a staff of this part on that system, by staff number.
    pub staff_distances: Vec<(u8, f32)>,
    pub changes: Vec<Change>,
    /// Notes and rests in file order. Voices overlap; sort by [`Event::onset`] as needed.
    pub events: Vec<Event>,
    pub directions: Vec<Direction>,
    pub harmonies: Vec<Harmony>,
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
    /// The size of a staff in percent of the normal one, as for a cue or solo line.
    StaffSize(u16),
    /// `fifths` is the number of sharps (positive) or flats (negative).
    Key { fifths: i8, mode: Option<String> },
    /// `beats` keeps additive groups: 3+2/8 is `[3, 2]` over 8.
    Meter { beats: Vec<u32>, beat_type: u32 },
    /// `sign` is G, F, C, percussion or TAB; `octave` shifts the sounding octave.
    Clef { sign: String, line: Option<u8>, octave: i8 },
    /// Written to sounding pitch for a transposing instrument: a B-flat clarinet is -1 step, -2
    /// semitones.
    Transpose { diatonic: i8, chromatic: i8, octave: i8 },
}

/// A chord symbol above the staff.
#[derive(Clone, Debug, PartialEq)]
pub struct Harmony {
    pub onset: Time,
    pub staff: Option<u8>,
    pub root: PitchClass,
    /// The MusicXML chord quality: "major", "minor-seventh", "suspended-fourth"…
    pub kind: String,
    /// How the file spells the quality ("m7"), if it says.
    pub text: Option<String>,
    pub bass: Option<PitchClass>,
    pub degrees: Vec<Degree>,
}

/// A note name without an octave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PitchClass {
    pub step: Step,
    pub alter: f32,
}

/// A chord degree added, altered or removed.
#[derive(Clone, Debug, PartialEq)]
pub struct Degree {
    pub value: u8,
    pub alter: f32,
    /// "add", "alter" or "subtract".
    pub kind: String,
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
    /// Takes its time but is not printed (`print-object="no"`).
    pub hidden: bool,
    pub slurs: Vec<Span>,
    /// Straight lines to another note, "start" or "stop".
    pub slides: Vec<Span>,
    /// The chord is rolled, shown by a wavy line before it.
    pub arpeggio: bool,
    /// Wavy lines after a trill: where they start and stop.
    pub trills: Vec<Span>,
    pub beams: Vec<Span>,
    /// The stem direction the file states: `true` for up. `None` leaves it to the layout.
    pub stem_up: Option<bool>,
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
    /// Words over the staff; `bold` marks a heading such as a section name.
    Text {
        text: String,
        bold: bool,
        /// Framed, as a rehearsal mark is.
        boxed: bool,
        /// The file puts it under the staff.
        below: bool,
    },
    Tempo {
        beat: NoteValue,
        dots: u8,
        per_minute: String,
    },
    /// A hairpin: "crescendo", "diminuendo" or "stop".
    Wedge(String),
    /// A place to jump to: `segno` or `coda`.
    Sign(String),
    /// Notes written away from where they sound: `1` is an octave lower on the page (8va),
    /// `-1` an octave higher (8vb), `2` and `-2` two octaves, `0` ends the line.
    OctaveShift(i8),
    /// A sustain pedal mark: "start", "stop", "change"…
    Pedal {
        mark: String,
        line: bool,
    },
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
    /// A pause over (or under) the bar line, named as in `Event::articulations`.
    pub fermata: Option<String>,
}

impl Part {
    /// The measure of the full score that measure `index` of a player's sheet (as
    /// [`Score::single_part`] makes it) starts with: a run of rests printed as one counts all
    /// of its measures.
    pub fn first_source_measure(&self, index: usize) -> usize {
        self.measures.iter().take(index).map(|m| usize::try_from(m.rest_count.max(1)).unwrap_or(1)).sum()
    }
}

impl Score {
    /// The part `index` as a score of its own, for a player's sheet. Tempo and rehearsal
    /// marks, which a file writes once over the top part, come with it, and the line and
    /// page breaks of a full score are left behind (those of a score of one part stay).
    pub fn single_part(&self, index: usize) -> Option<Score> {
        let mut part = self.parts.get(index)?.clone();
        for (at, measure) in part.measures.iter_mut().enumerate() {
            // The breaks of a full score are not the player's; those of a part on its own are.
            if self.parts.len() > 1 {
                measure.new_system = false;
                measure.new_page = false;
            }
            let shared = self.parts.first().and_then(|p| p.measures.get(at)).map_or(&[][..], |m| &m.directions);
            for direction in shared {
                let for_all =
                    matches!(direction.kind, DirectionKind::Tempo { .. } | DirectionKind::Text { boxed: true, .. } | DirectionKind::Sign(_));
                if for_all && !measure.directions.iter().any(|d| d.kind == direction.kind) {
                    let mut direction = direction.clone();
                    direction.staff = None;
                    measure.directions.push(direction);
                }
            }
        }
        part.measures = gather_rests(part.measures);
        let mut subtitles = self.subtitles.clone();
        subtitles.extend(Some(part.name.clone()).filter(|name| !name.is_empty() && self.parts.len() > 1));
        part.name_hidden = true;
        part.abbreviation_hidden = true;
        Some(Score { subtitles, parts: vec![part], groups: Vec::new(), ..self.clone() })
    }
}

/// Runs of empty measures as one that says how many they are. A run ends where a player
/// needs to see something: a mark, a change, a repeat or an ending.
fn gather_rests(measures: Vec<Measure>) -> Vec<Measure> {
    let silent = |m: &Measure| !m.implicit && m.harmonies.is_empty() && m.events.iter().all(|e| e.notes.is_empty());
    let plain_end = |m: &Measure| m.barlines.iter().all(|b| b.location == "right" && b.repeat.is_none() && b.ending.is_none() && b.fermata.is_none());
    let mut out: Vec<Measure> = Vec::with_capacity(measures.len());
    // The last of `out` is silent and can still take more.
    let mut open = false;
    for measure in measures {
        if open
            && silent(&measure)
            && measure.changes.is_empty()
            && measure.directions.is_empty()
            && plain_end(&measure)
            && let Some(run) = out.last_mut()
        {
            run.rest_count = run.rest_count.max(1) + 1;
            open = measure.barlines.is_empty();
            run.barlines.extend(measure.barlines);
            continue;
        }
        open = silent(&measure) && measure.barlines.iter().all(|b| b.location == "left");
        out.push(measure);
    }
    out
}
