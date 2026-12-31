#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! Page layout for a [`craft_notation::Score`].
//!
//! [`engrave`] returns pages of [`Item`]s in *staff spaces* (the distance between two staff
//! lines); [`to_svg`] writes one page. Music symbols are [SMuFL] code points, so drawing them
//! needs a SMuFL font such as Bravura, which the caller supplies.
//!
//! [SMuFL]: https://w3c.github.io/smufl/latest/

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

mod chord;
mod clash;
mod glyph;
mod measure;
mod notes;
mod page;
#[cfg(feature = "pdf")]
mod pdf;
mod svg;
mod turns;

#[cfg(feature = "pdf")]
pub use pdf::{PdfError, PdfFonts, to_pdf};

pub use clash::crowded;
pub use svg::{SvgOptions, to_svg};
pub use turns::{PageTurn, PageTurns, page_turns};

use craft_notation::{NoteRef, Score};

/// Page size and margins, in staff spaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub width: f32,
    pub height: f32,
    pub margin: f32,
    /// The least room from the bottom of one system to the top of the next.
    pub system_distance: f32,
    /// The printed size of one staff space.
    pub space_mm: f32,
}

impl Options {
    /// The page the file was laid out for, or the default where it says nothing usable.
    pub fn for_score(score: &craft_notation::Score) -> Self {
        let sane = |v: f32, low: f32, high: f32| v >= low && v <= high;
        match score.page {
            Some(p) if sane(p.width, 60.0, 600.0) && sane(p.height, 60.0, 900.0) && sane(p.margin, 0.0, p.width / 4.0) => {
                let system_distance = p.system_distance.clamp(0.0, 40.0);
                let space_mm = if sane(p.space_mm, 0.5, 5.0) { p.space_mm } else { Options::default().space_mm };
                Options { width: p.width, height: p.height, margin: p.margin, system_distance, space_mm }
            }
            _ => Options::default(),
        }
    }
}

impl Default for Options {
    /// A4 with a staff space of 1.65 mm (a 6.6 mm staff) and 12 mm margins.
    fn default() -> Self {
        Options { width: 127.0, height: 180.0, margin: 7.0, system_distance: 0.0, space_mm: 1.65 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

/// One thing to draw. `y` grows downwards.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
    },
    /// A filled shape (a beam).
    Polygon(Vec<(f32, f32)>),
    /// A slur or tie: a filled crescent from one point to the other, bulging by `height`
    /// (negative: upwards).
    Curve {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        height: f32,
    },
    /// A SMuFL glyph at its origin; `scale` 1 is the normal size (an em of four spaces).
    Glyph {
        x: f32,
        y: f32,
        code: char,
        scale: f32,
    },
    Text {
        x: f32,
        y: f32,
        size: f32,
        anchor: Anchor,
        bold: bool,
        italic: bool,
        text: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub items: Vec<Item>,
    /// The noteheads and rests drawn, so that a click or a selection can be matched to its note.
    pub heads: Vec<Head>,
}

/// Where a note's head or a rest is: the middle of it, in the coordinates of the items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
    pub x: f32,
    pub y: f32,
    pub note: NoteRef,
    /// The note's stem points up.
    pub stem_up: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the score has nothing to draw")]
    Empty,
    #[error("the score is too large to lay out")]
    TooLarge,
    #[error("the page is too small for the score")]
    PageTooSmall,
}

/// Lays the score out. The score's own system breaks are kept, and its page
/// breaks where they do not leave a page half empty.
pub fn engrave(score: &Score, options: &Options) -> Result<Vec<Page>, Error> {
    page::engrave(score, options)
}

/// The whole score on one line without page breaks, and the size that line takes.
pub fn engrave_strip(score: &Score, options: &Options) -> Result<(Page, Options), Error> {
    page::engrave_strip(score, options)
}
