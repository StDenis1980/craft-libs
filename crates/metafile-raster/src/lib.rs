//! Windows Metafile and Enhanced Metafile pictures drawn to a bitmap.
//!
//! [`craft_metafile`] parses the file into placed paths, bitmaps, pattern fills and text; this draws
//! them with `vello_cpu`. Text is drawn as glyph outlines of the face a [`FontSource`] supplies (the
//! crate knows no fonts of its own), with the file's own character advances and no shaping, so
//! complex scripts and ligatures are drawn character by character and symbol fonts are not drawn.
//! Pattern fills are drawn as the pattern's average colour. A file that does not parse, has no size
//! or is too large gives `None`; damaged files never panic.

mod text;

pub use text::{FontFace, FontSource, NoFonts};

use std::sync::Arc;

use craft_metafile::{Cap, Item, Join, LineStyle, PlacedClip, PlacedItem};

use crate::text::draw_text;
use kurbo::{Affine, BezPath, Rect, Shape as _};
use vello_cpu::{Pixmap, RenderContext, Resources, peniko};

/// Largest side drawn, in pixels.
pub const MAX_SIDE: u32 = 4096;

/// Is `bytes` a WMF or EMF file?
pub fn is_metafile(bytes: &[u8]) -> bool {
    craft_metafile::is_metafile(bytes)
}

/// Draws the metafile `bytes` with its longer side `side` pixels (transparent where it draws
/// nothing), as straight RGBA. `None` when it does not parse or has no size.
pub fn rasterize(bytes: &[u8], side: u32, fonts: &dyn FontSource) -> Option<image::RgbaImage> {
    let mut pic = craft_metafile::parse(bytes).ok()?;
    if !pic.has_size() {
        return None;
    }
    let side = f64::from(side.clamp(16, MAX_SIDE));
    let (pw, ph) = (f64::from(pic.width), f64::from(pic.height));
    let k = side / pw.max(ph);
    let w = (pw * k).round().clamp(1.0, f64::from(MAX_SIDE)) as u16;
    let h = (ph * k).round().clamp(1.0, f64::from(MAX_SIDE)) as u16;
    let pixmaps: Vec<Option<Arc<Pixmap>>> = pic.items.iter_mut().map(|it| it.take_pixels().and_then(|(w, h, px)| premul(w, h, &px))).collect();
    let mut ctx = RenderContext::new_with(w, h, vello_cpu::RenderSettings { num_threads: 0, ..Default::default() });
    let mut drawn_chars = 0usize;
    let frame = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
    ctx.push_clip_layer(&frame.to_path(0.1));
    for it in pic.place(frame, [0.0; 4]) {
        match it {
            PlacedItem::Path { path, fill, stroke, line, even_odd, region, clips } => clipped(&mut ctx, region.as_deref(), &clips, |ctx| {
                if let Some(f) = fill {
                    ctx.set_paint(rgba(f));
                    ctx.set_fill_rule(if even_odd { peniko::Fill::EvenOdd } else { peniko::Fill::NonZero });
                    ctx.fill_path(&path);
                }
                // A cosmetic (zero-width) pen is one pixel.
                if let Some((s, sw)) = stroke {
                    ctx.set_paint(rgba(s));
                    ctx.set_stroke(pen(sw.max(1.0), &line));
                    ctx.stroke_path(&path);
                }
            }),
            PlacedItem::Bitmap { index, rect, transform, region, clips } => clipped(&mut ctx, region.as_deref(), &clips, |ctx| {
                let Some(Some(pm)) = pixmaps.get(index) else { return };
                let (bw, bh) = (f64::from(pm.width().max(1)), f64::from(pm.height().max(1)));
                ctx.set_paint(vello_cpu::Image {
                    image: vello_cpu::ImageSource::Pixmap(pm.clone()),
                    sampler: peniko::ImageSampler::default().with_quality(peniko::ImageQuality::Medium),
                });
                let c = transform.as_coeffs();
                if c[1] == 0.0 && c[2] == 0.0 {
                    ctx.set_paint_transform(Affine::translate((rect.x0, rect.y0)) * Affine::scale_non_uniform(rect.width() / bw, rect.height() / bh));
                    ctx.fill_rect(&rect);
                } else {
                    // A turned or skewed bitmap: `transform` maps the unit square onto its place.
                    ctx.set_paint_transform(transform * Affine::scale_non_uniform(1.0 / bw, 1.0 / bh));
                    ctx.fill_path(&(transform * Rect::new(0.0, 0.0, 1.0, 1.0).to_path(0.1)));
                }
                ctx.reset_paint_transform();
            }),
            PlacedItem::Pattern { index, path, even_odd, region, clips, .. } => clipped(&mut ctx, region.as_deref(), &clips, |ctx| {
                let Some(Item::Pattern { tile, .. }) = pic.items.get(index) else { return };
                ctx.set_fill_rule(if even_odd { peniko::Fill::EvenOdd } else { peniko::Fill::NonZero });
                ctx.set_paint(average(&tile.rgba));
                ctx.fill_path(&path);
            }),
            PlacedItem::Text { index, transform, clip, region, clips } => clipped(&mut ctx, region.as_deref(), &clips, |ctx| {
                let Some(Item::Text(t)) = pic.items.get(index) else { return };
                if let Some(c) = clip {
                    ctx.push_clip_layer(&c.to_path(0.1));
                }
                draw_text(ctx, fonts, &mut drawn_chars, t, transform, rgba);
                if clip.is_some() {
                    ctx.pop_layer();
                }
            }),
        }
    }
    ctx.set_fill_rule(peniko::Fill::NonZero);
    ctx.pop_layer();
    ctx.flush();
    let mut px = vec![0u8; usize::from(w) * usize::from(h) * 4];
    if let Some(pm) = vello_cpu::PixmapMut::new(w, h, &mut px) {
        ctx.render(pm, &mut Resources::new());
    }
    // Premultiplied to straight.
    for p in px.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a != 0 && a != 255 {
            for c in p.iter_mut().take(3) {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    image::RgbaImage::from_raw(u32::from(w), u32::from(h), px)
}

/// Draws `draw` inside the device-context clip and every clip path.
fn clipped(ctx: &mut RenderContext, region: Option<&BezPath>, clips: &[Arc<PlacedClip>], draw: impl FnOnce(&mut RenderContext)) {
    if let Some(region) = region {
        ctx.push_clip_layer(region);
    }
    for c in clips {
        ctx.set_fill_rule(if c.even_odd { peniko::Fill::EvenOdd } else { peniko::Fill::NonZero });
        ctx.push_clip_layer(&c.path);
    }
    if !clips.is_empty() {
        ctx.set_fill_rule(peniko::Fill::NonZero);
    }
    draw(ctx);
    for _ in 0..clips.len() + usize::from(region.is_some()) {
        ctx.pop_layer();
    }
}

/// A GDI pen as a stroke `width` wide: its caps, joins, miter limit and dashes.
fn pen(width: f64, line: &LineStyle) -> kurbo::Stroke {
    let cap = match line.cap {
        Cap::Round => kurbo::Cap::Round,
        Cap::Square => kurbo::Cap::Square,
        Cap::Flat => kurbo::Cap::Butt,
    };
    let join = match line.join {
        Join::Round => kurbo::Join::Round,
        Join::Bevel => kurbo::Join::Bevel,
        Join::Miter => kurbo::Join::Miter,
    };
    let stroke = kurbo::Stroke::new(width).with_caps(cap).with_join(join).with_miter_limit(f64::from(line.miter_limit));
    // A dash pattern with no length would never advance: such a pen draws solid.
    let dash: Vec<f64> = line.dash.iter().map(|d| f64::from(*d)).collect();
    if dash.iter().all(|d| d.is_finite() && *d >= 0.0) && dash.iter().sum::<f64>() > 0.0 { stroke.with_dashes(0.0, dash) } else { stroke }
}

fn rgba(c: [u8; 4]) -> peniko::Color {
    peniko::Color::from_rgba8(c[0], c[1], c[2], c[3])
}

/// The average colour of straight RGBA pixels (alpha-weighted).
fn average(px: &[u8]) -> peniko::Color {
    let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for p in px.as_chunks::<4>().0 {
        let w = u64::from(p[3]);
        r += u64::from(p[0]) * w;
        g += u64::from(p[1]) * w;
        b += u64::from(p[2]) * w;
        a += w;
        n += 1;
    }
    if a == 0 || n == 0 {
        return peniko::Color::from_rgba8(0, 0, 0, 0);
    }
    peniko::Color::from_rgba8((r / a) as u8, (g / a) as u8, (b / a) as u8, (a / n) as u8)
}

/// Straight RGBA rows to a premultiplied pixmap.
fn premul(w: u32, h: u32, px: &[u8]) -> Option<Arc<Pixmap>> {
    if w == 0 || h == 0 || w > u32::from(u16::MAX) || h > u32::from(u16::MAX) || px.len() < w as usize * h as usize * 4 {
        return None;
    }
    let data = px
        .as_chunks::<4>()
        .0
        .iter()
        .take(w as usize * h as usize)
        .map(|p| {
            let a = u16::from(p[3]);
            let m = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
            vello_cpu::color::PremulRgba8 { r: m(p[0]), g: m(p[1]), b: m(p[2]), a: p[3] }
        })
        .collect();
    Some(Arc::new(Pixmap::from_parts(data, w as u16, h as u16)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_metafile::write::{Op, emf, wmf};

    fn red_square_emf() -> Vec<u8> {
        let mut path = BezPath::new();
        path.move_to((20.0, 20.0));
        path.line_to((80.0, 20.0));
        path.line_to((80.0, 80.0));
        path.line_to((20.0, 80.0));
        path.close_path();
        emf(&[Op::Fill { path, even_odd: false, rgb: [255, 0, 0] }], Rect::new(0.0, 0.0, 100.0, 100.0), "Test", "Square").expect("emf")
    }

    fn pixel(img: &image::RgbaImage, fx: f64, fy: f64) -> [u8; 4] {
        img.get_pixel((f64::from(img.width()) * fx) as u32, (f64::from(img.height()) * fy) as u32).0
    }

    #[test]
    fn an_emf_is_drawn_where_it_paints_and_transparent_elsewhere() {
        let img = rasterize(&red_square_emf(), 200, &NoFonts).expect("drawn");
        assert_eq!(img.width().max(img.height()), 200);
        let inside = pixel(&img, 0.5, 0.5);
        assert!(inside[0] > 200 && inside[1] < 50 && inside[3] == 255, "{inside:?}");
        assert_eq!(pixel(&img, 0.05, 0.05)[3], 0, "outside the square nothing is drawn");
    }

    #[test]
    fn a_bigger_side_gives_a_bigger_picture() {
        let emf = red_square_emf();
        let (small, large) = (rasterize(&emf, 64, &NoFonts).expect("small"), rasterize(&emf, 256, &NoFonts).expect("large"));
        assert!(large.width() > small.width());
    }

    #[test]
    fn a_wmf_is_drawn_too() {
        let mut path = BezPath::new();
        path.move_to((10.0, 10.0));
        path.line_to((90.0, 10.0));
        path.line_to((90.0, 90.0));
        path.line_to((10.0, 90.0));
        path.close_path();
        let w = wmf(&[Op::Fill { path, even_odd: false, rgb: [0, 0, 255] }], Rect::new(0.0, 0.0, 100.0, 100.0)).expect("wmf");
        let img = rasterize(&w.bytes, 100, &NoFonts).expect("drawn");
        assert!(pixel(&img, 0.5, 0.5)[2] > 200);
    }

    #[test]
    fn damaged_files_are_not_drawn_and_do_not_panic() {
        assert!(rasterize(b"not a metafile", 100, &NoFonts).is_none());
        let good = red_square_emf();
        for cut in [0, 4, 20, good.len() / 2, good.len() - 1] {
            let _ = rasterize(&good[..cut], 100, &NoFonts);
        }
        // Flip bytes through the file: each result is a picture or nothing.
        for i in (0..good.len()).step_by(3) {
            let mut bad = good.clone();
            bad[i] ^= 0xFF;
            let _ = rasterize(&bad, 64, &NoFonts);
        }
    }
}
