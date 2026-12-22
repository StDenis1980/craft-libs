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
mod glyph;
mod measure;
mod notes;
mod page;
mod svg;

pub use svg::{SvgOptions, to_svg};

use craft_notation::Score;

/// Page size and margins, in staff spaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub width: f32,
    pub height: f32,
    pub margin: f32,
}

impl Default for Options {
    /// A4 with a staff space of 1.65 mm (a 6.6 mm staff) and 12 mm margins.
    fn default() -> Self {
        Options { width: 127.0, height: 180.0, margin: 7.0 }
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

/// Lays the score out. The score's own page and system breaks are not used.
pub fn engrave(score: &Score, options: &Options) -> Result<Vec<Page>, Error> {
    page::engrave(score, options)
}
