//! One page as a standalone SVG document.

use std::fmt::Write as _;

use crate::{Anchor, Item, Options, Page};

/// How to write a page.
#[derive(Clone, Copy, Debug, Default)]
pub struct SvgOptions<'a> {
    /// A SMuFL font (OTF) to embed, so the file draws the same everywhere. Without it the
    /// viewer needs `font_family` installed.
    pub font: Option<&'a [u8]>,
    /// The SMuFL font's family name; `Bravura` if empty.
    pub font_family: &'a str,
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut word = [0u8; 3];
        for (to, from) in word.iter_mut().zip(chunk) {
            *to = *from;
        }
        let [a, b, c] = word;
        let n = u32::from(a) << 16 | u32::from(b) << 8 | u32::from(c);
        for i in 0..4usize {
            let index = (n >> (18 - 6 * i)) as usize & 63;
            let digit = TABLE.get(index).copied().unwrap_or(b'A');
            out.push(if i <= chunk.len() { char::from(digit) } else { '=' });
        }
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(' '),
            // Not allowed in XML at all.
            c if c < ' ' || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

/// Flat, sharp and note signs drawn with the music font: a text font without them would take the
/// whole line into another font.
fn signs(text: String, size: f32) -> String {
    let (large, lift) = (size * 1.5, size * 0.25);
    let mut out = text;
    let notes = [('♩', "&#xECA5;"), ('♪', "&#xECA7;"), ('♫', "&#xECA7;&#xECA7;"), ('♬', "&#xECA9;&#xECA9;")];
    for (sign, code) in [('♭', "&#xE260;"), ('♮', "&#xE261;"), ('♯', "&#xE262;")].into_iter().chain(notes) {
        // Raised by a shift of its own: a spacing character to lower the line again would be one
        // more sign for the text font to miss.
        let drawn = format!(r#"<tspan class="m" font-size="{large:.2}" baseline-shift="{lift:.2}">{code}</tspan>"#);
        out = out.replace(sign, &drawn);
    }
    out
}

/// Text with its superscript figures written as raised, smaller ordinary ones: not every text
/// font has the superscript characters.
fn raised(text: &str, size: f32) -> String {
    const FIGURES: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    let figure = |c: char| FIGURES.iter().position(|&f| f == c).and_then(|at| char::from_digit(at as u32, 10));
    let mut out = String::new();
    let mut up = false;
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let high = figure(first).is_some();
        let end = rest.find(|c| figure(c).is_some() != high).unwrap_or(rest.len());
        let (run, after) = rest.split_at(end);
        let run = escape(&run.chars().map(|c| figure(c).unwrap_or(c)).collect::<String>());
        let shift = size * 0.35;
        let _ = match (high, up) {
            (true, _) => write!(out, r#"<tspan font-size="{:.2}" dy="{:.2}">{run}</tspan>"#, size * 0.65, -shift),
            (false, true) => write!(out, r#"<tspan dy="{shift:.2}">{run}</tspan>"#),
            (false, false) => write!(out, "{run}"),
        };
        up = high;
        rest = after;
    }
    out
}

fn write_item(out: &mut String, item: &Item) -> std::fmt::Result {
    match item {
        Item::Line { x1, y1, x2, y2, width } => {
            writeln!(out, r##"<path d="M{x1:.2} {y1:.2}L{x2:.2} {y2:.2}" stroke="#000" stroke-width="{width}" fill="none"/>"##)
        }
        Item::Polygon(points) => {
            let list: Vec<String> = points.iter().map(|(x, y)| format!("{x:.2},{y:.2}")).collect();
            writeln!(out, r#"<polygon points="{}"/>"#, list.join(" "))
        }
        Item::Curve { x1, y1, x2, y2, height } => {
            let (a, b) = (x1 + (x2 - x1) * 0.25, x2 - (x2 - x1) * 0.25);
            let (p, q) = (y1 + height * 1.3, y2 + height * 1.3);
            let (r, s) = (y1 + height * 1.0, y2 + height * 1.0);
            writeln!(out, r#"<path d="M{x1:.2} {y1:.2}C{a:.2} {p:.2} {b:.2} {q:.2} {x2:.2} {y2:.2}C{b:.2} {s:.2} {a:.2} {r:.2} {x1:.2} {y1:.2}Z"/>"#)
        }
        Item::Glyph { x, y, code, scale } => {
            writeln!(out, r#"<text class="m" x="{x:.2}" y="{y:.2}" font-size="{:.2}">&#x{:X};</text>"#, 4.0 * scale, u32::from(*code))
        }
        Item::Text { x, y, size, anchor, bold, italic, text } => {
            let anchor = match anchor {
                Anchor::Start => "start",
                Anchor::Middle => "middle",
                Anchor::End => "end",
            };
            let weight = if *bold { "bold" } else { "normal" };
            let style = if *italic { "italic" } else { "normal" };
            let text = signs(raised(text, *size), *size);
            writeln!(
                out,
                r#"<text x="{x:.2}" y="{y:.2}" font-size="{size}" text-anchor="{anchor}" font-weight="{weight}" font-style="{style}">{text}</text>"#
            )
        }
    }
}

/// Writes `page`, laid out with `options`, as SVG.
pub fn to_svg(page: &Page, options: &Options, svg: &SvgOptions) -> String {
    let family = if svg.font_family.is_empty() { "Bravura" } else { svg.font_family };
    let family = escape(family).replace('\'', "");
    let (w, h) = (options.width, options.height);
    let mut out = String::new();
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.1}mm" height="{:.1}mm" viewBox="0 0 {w} {h}" font-family="serif">"#,
        w * options.space_mm,
        h * options.space_mm
    );
    out.push_str("<style>");
    if let Some(bytes) = svg.font {
        let _ = write!(out, "@font-face{{font-family:'{family}';src:url(data:font/otf;base64,{})}}", base64(bytes));
    }
    let _ = writeln!(out, ".m{{font-family:'{family}'}}</style>");
    let _ = writeln!(out, r##"<rect width="{w}" height="{h}" fill="#fff"/>"##);
    for item in &page.items {
        let _ = write_item(&mut out, item);
    }
    out.push_str("</svg>\n");
    out
}
