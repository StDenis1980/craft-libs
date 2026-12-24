//! Text strings inside a Windows metafile, drawn as glyph outlines of an installed font.
//!
//! The metafile names a family, weight and size; the caller's [`FontSource`] answers with the face
//! that fits best. Characters take the font's own advances unless the file gives its own (the dx
//! array). There is no shaping, so complex scripts and ligatures are drawn character by character,
//! and symbol fonts (Wingdings…) are not drawn.

use std::sync::Arc;

use craft_metafile::{HAlign, SYMBOL_CHARSET, Text, VAlign};
use kurbo::{Affine, BezPath, Rect, Shape as _};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::TableProvider as _;
use skrifa::{FontRef, MetadataProvider as _};
use vello_cpu::{RenderContext, peniko};

/// Size of text whose font gives no height (LOGFONT height 0), in text units.
const DEFAULT_EM: f64 = 12.0;
/// A glyph outline with more elements than this is not drawn.
const MAX_ELEMENTS: usize = 10_000;
/// Characters of text drawn in one picture; a picture that asks for more stops drawing text there.
pub(crate) const MAX_CHARS_PER_PICTURE: usize = 20_000;

/// Counts `count` more characters against the picture's budget; `false` when it would go over.
fn take_budget(drawn: &mut usize, count: usize) -> bool {
    if drawn.saturating_add(count) > MAX_CHARS_PER_PICTURE {
        // Spent for good: later strings are refused even when they are short.
        *drawn = MAX_CHARS_PER_PICTURE;
        return false;
    }
    *drawn += count;
    true
}

/// One face of a font file, as a [`FontSource`] hands it over.
#[derive(Clone, Debug)]
pub struct FontFace {
    /// The whole font file.
    pub data: Arc<Vec<u8>>,
    /// Face index within the file (collections hold several).
    pub index: u32,
    /// Weight of the face (400 regular, 700 bold). A bold request met by a lighter face is thickened.
    pub weight: f32,
    /// Whether the face is italic. An italic request met by an upright face is slanted.
    pub italic: bool,
}

/// Where the fonts come from. The picture asks for a family, weight and slant; the answer is the
/// face to draw with, or `None` to leave the string undrawn. Choosing a fallback when the family
/// is not installed is the source's job.
pub trait FontSource {
    fn find(&self, family: &str, bold: bool, italic: bool) -> Option<FontFace>;
}

/// A [`FontSource`] with no fonts: text is not drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFonts;

impl FontSource for NoFonts {
    fn find(&self, _family: &str, _bold: bool, _italic: bool) -> Option<FontFace> {
        None
    }
}

/// Collects a glyph outline as a kurbo path, y up as in the font.
#[derive(Default)]
struct Pen(BezPath);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), f64::from(y)));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to((f64::from(cx0), f64::from(cy0)), (f64::from(x), f64::from(y)));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to((f64::from(cx0), f64::from(cy0)), (f64::from(cx1), f64::from(cy1)), (f64::from(x), f64::from(y)));
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

/// Draws `t`; `m` maps its text space to the output. Nothing is drawn when no font can be found.
pub(crate) fn draw_text(
    ctx: &mut RenderContext,
    fonts: &dyn FontSource,
    drawn: &mut usize,
    t: &Text,
    m: Affine,
    rgba: impl Fn([u8; 4]) -> peniko::Color,
) {
    let count = t.text.chars().count();
    if t.font.charset == SYMBOL_CHARSET || count == 0 || count > 4096 || !take_budget(drawn, count) {
        return;
    }
    let (bold, italic) = (t.font.weight >= 600, t.font.italic);
    let Some(face) = fonts.find(t.font.family.trim(), bold, italic) else { return };
    let Ok(font) = FontRef::from_index(&face.data, face.index) else { return };
    let upem = f64::from(font.metrics(Size::unscaled(), LocationRef::default()).units_per_em).max(1.0);
    // GDI's cell: the Windows ascent and descent, else the typographic ones.
    let (asc, desc) = match font.os2() {
        Ok(o) if o.us_win_ascent() > 0 || o.us_win_descent() > 0 => (f64::from(o.us_win_ascent()), f64::from(o.us_win_descent())),
        _ => {
            let fm = font.metrics(Size::unscaled(), LocationRef::default());
            (f64::from(fm.ascent), f64::from(-fm.descent))
        }
    };
    // LOGFONT height: negative is the em, positive the cell (ascent plus descent).
    let h = f64::from(t.font.height);
    let em = if h < 0.0 {
        -h
    } else if h > 0.0 {
        h * upem / (asc + desc).max(1.0)
    } else {
        DEFAULT_EM
    };
    let k = em / upem;
    if !k.is_finite() || k <= 0.0 {
        return;
    }
    let charmap = font.charmap();
    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let glyphs: Vec<_> = t.text.chars().map(|c| charmap.map(c).or_else(|| charmap.map('\u{FFFD}'))).collect();
    // Each character starts where the file says, else after the previous advance.
    let use_dx = t.dx.len() == glyphs.len();
    let mut starts = Vec::with_capacity(glyphs.len());
    let mut pen = 0.0;
    for (i, g) in glyphs.iter().enumerate() {
        starts.push(pen);
        pen += if use_dx {
            t.dx.get(i).copied().map_or(0.0, f64::from)
        } else {
            g.and_then(|g| metrics.advance_width(g)).map_or(0.0, |a| f64::from(a) * k)
        };
    }
    let width = pen;
    let x0 = match t.h_align {
        HAlign::Left => 0.0,
        HAlign::Center => -width / 2.0,
        HAlign::Right => -width,
    };
    let (a, d) = (asc * k, desc * k);
    let base = match t.v_align {
        VAlign::Baseline => 0.0,
        VAlign::Top => a,
        VAlign::Bottom => -d,
    };
    let at = m * Affine::translate((x0, base));
    ctx.set_fill_rule(peniko::Fill::NonZero);
    if let Some(bg) = t.background.filter(|_| width > 0.0) {
        ctx.set_paint(rgba(bg));
        ctx.fill_path(&(at * Rect::new(0.0, -a, width, d).to_path(0.1)));
    }
    ctx.set_paint(rgba(t.color));
    let outlines = font.outline_glyphs();
    // A font without an italic face is slanted.
    let skew = if italic && !face.italic { Affine::new([1.0, 0.0, -0.2, 1.0, 0.0, 0.0]) } else { Affine::IDENTITY };
    for (g, x) in glyphs.iter().zip(&starts) {
        let Some(outline) = g.and_then(|g| outlines.get(g)) else { continue };
        let mut p = Pen::default();
        if outline.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut p).is_err() || p.0.elements().len() > MAX_ELEMENTS {
            continue;
        }
        // Font units y up → text space y down.
        let gm = at * Affine::translate((*x, 0.0)) * skew * Affine::scale_non_uniform(k, -k);
        let path = gm * p.0;
        ctx.fill_path(&path);
        // A bold request met by a regular face is thickened.
        if bold && face.weight < 600.0 {
            ctx.set_stroke(kurbo::Stroke::new(em * 0.025 * at.determinant().abs().sqrt()).with_join(kurbo::Join::Round));
            ctx.stroke_path(&path);
        }
    }
    // Underline and strike-out at the font's own positions.
    let fm = font.metrics(Size::unscaled(), LocationRef::default());
    let line = |d: Option<skrifa::metrics::Decoration>, fallback: f64| {
        let (off, th) = d.map_or((fallback * em, em / 20.0), |d| (f64::from(d.offset) * k, f64::from(d.thickness) * k));
        let th = if th > 0.0 { th } else { em / 20.0 };
        Rect::new(0.0, -off - th / 2.0, width, -off + th / 2.0)
    };
    if width > 0.0 {
        if t.font.underline {
            ctx.fill_path(&(at * line(fm.underline, -0.1).to_path(0.1)));
        }
        if t.font.strike {
            ctx.fill_path(&(at * line(fm.strikeout, 0.26).to_path(0.1)));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{FontFace, FontSource, take_budget};
    use crate::rasterize;

    /// One test font for every request.
    struct Test;

    impl FontSource for Test {
        fn find(&self, _family: &str, _bold: bool, _italic: bool) -> Option<FontFace> {
            Some(FontFace {
                data: Arc::new(include_bytes!("../../ui-contract/tests/fonts/NotoSans-test.ttf").to_vec()),
                index: 0,
                weight: 400.0,
                italic: false,
            })
        }
    }

    fn h16(v: i32) -> Vec<u8> {
        (v as i16).to_le_bytes().to_vec()
    }

    /// A WMF record: size in words, function, parameters padded to a word.
    fn rec(func: u16, params: &[u8]) -> Vec<u8> {
        let mut p = params.to_vec();
        if p.len() % 2 == 1 {
            p.push(0);
        }
        let mut v = (((6 + p.len()) / 2) as u32).to_le_bytes().to_vec();
        v.extend(func.to_le_bytes());
        v.extend(p);
        v
    }

    /// A 200 × 100 WMF with one string in a black Arial of `height`, at (10, 60), baseline aligned.
    fn wmf_with_text(text: &[u8], height: i32) -> Vec<u8> {
        let mut font = [h16(height), h16(0), h16(0), h16(0), h16(400)].concat();
        font.extend([0, 0, 0, 0, 0, 0, 0, 0]);
        font.extend(b"Arial\0");
        let mut out = [h16(60), h16(10), h16(text.len() as i32), h16(0)].concat();
        out.extend(text);
        let body = [rec(0x020C, &[h16(100), h16(200)].concat()), rec(0x02FB, &font), rec(0x012D, &h16(0)), rec(0x012E, &h16(24)), rec(0x0A32, &out)]
            .concat();
        let eof = rec(0, &[]);
        let mut f = Vec::new();
        f.extend(0x9AC6_CDD7u32.to_le_bytes());
        f.extend(0u16.to_le_bytes());
        for v in [0, 0, 200, 100] {
            f.extend(h16(v));
        }
        f.extend(1440u16.to_le_bytes());
        f.extend(0u32.to_le_bytes());
        f.extend(0u16.to_le_bytes());
        f.extend(1u16.to_le_bytes());
        f.extend(9u16.to_le_bytes());
        f.extend(0x300u16.to_le_bytes());
        f.extend((((18 + body.len() + eof.len()) / 2 + 11) as u32).to_le_bytes());
        f.extend(16u16.to_le_bytes());
        f.extend(0u32.to_le_bytes());
        f.extend(0u16.to_le_bytes());
        f.extend(body);
        f.extend(eof);
        f
    }

    fn inked(img: &image::RgbaImage) -> usize {
        img.pixels().filter(|p| p.0[3] > 128).count()
    }

    #[test]
    fn a_string_is_drawn_and_longer_text_covers_more() {
        let one = rasterize(&wmf_with_text(b"I", -40), 400, &Test).expect("drawn");
        let many = rasterize(&wmf_with_text(b"IIIIII", -40), 400, &Test).expect("drawn");
        assert!(inked(&one) > 0, "the character leaves ink");
        assert!(inked(&many) > inked(&one) * 3);
        let big = rasterize(&wmf_with_text(b"I", -80), 400, &Test).expect("drawn");
        assert!(inked(&big) > inked(&one), "a larger font covers more");
    }

    #[test]
    fn without_fonts_the_text_is_left_out_but_the_picture_is_still_drawn() {
        let w = wmf_with_text(b"IIII", -40);
        let bare = rasterize(&w, 400, &crate::NoFonts).expect("drawn");
        let with = rasterize(&w, 400, &Test).expect("drawn");
        assert_eq!(inked(&bare), 0);
        assert!(inked(&with) > 0);
    }

    #[test]
    fn an_empty_string_and_a_huge_height_do_not_panic() {
        let _ = rasterize(&wmf_with_text(b"", -40), 200, &Test);
        let _ = rasterize(&wmf_with_text(b"Hi", -32000), 200, &Test);
    }

    #[test]
    fn a_picture_stops_drawing_text_after_its_character_budget() {
        let mut drawn = 0;
        let allowed = (0..100).filter(|_| take_budget(&mut drawn, 1_000)).count();
        assert!(allowed > 0, "the first strings are drawn");
        assert!(allowed < 100, "later strings are refused once the budget is spent");
        assert!(!take_budget(&mut drawn, 1), "and it stays spent");
    }
}
