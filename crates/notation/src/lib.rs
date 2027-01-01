#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! A score model for music notation, and a MusicXML importer that fills it.
//! [`Editor`] changes a score by patching its file, so nothing the model lacks is lost.
//!
//! The model holds what a score *says* (pitches, durations, voices, marks), not where it is drawn.
//! [`import_musicxml`] reports what it could not keep in [`Import::skipped`], so a caller can tell
//! the user that the file was not read completely.
//!
//! ```
//! let xml = br#"<score-partwise><part-list><score-part id="P1"><part-name>Flute</part-name>
//! </score-part></part-list><part id="P1"><measure number="1">
//! <attributes><divisions>1</divisions></attributes>
//! <note><pitch><step>C</step><octave>5</octave></pitch><duration>4</duration><type>whole</type></note>
//! </measure></part></score-partwise>"#;
//! let import = craft_notation::import_musicxml(xml)?;
//! assert_eq!(import.score.parts[0].name, "Flute");
//! assert!(import.skipped.is_empty());
//! # Ok::<(), craft_notation::Error>(())
//! ```

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

mod arrange;
mod check;
mod clip;
mod edit;
mod measures;
mod model;
mod musicxml;
mod parts;
mod rebar;
mod signs;
mod syllables;
mod template;
mod time;
mod transpose;
mod words;
mod xml;

pub use check::{Finding, check, usual_range};
pub use clip::Clip;
pub use edit::{
    EditError, Editor, InnerMeters, Leftover, LineKind, LyricsPlan, MARKS, MeterChange, MeterError, MeterMode, MeterPlan, NoteRef, Phrase,
    PitchChange, Placement,
};
pub use model::*;
pub use musicxml::{Error, Import, Skipped, import_musicxml};
pub use signs::CLEFS;
pub use syllables::{Language, Piece, pieces};
pub use template::{INSTRUMENTS, Instrument, NewScore, new_score};
pub use time::Time;
pub use transpose::{Move, Transposition, Way};
pub use words::chord_text;
