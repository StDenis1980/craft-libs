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
            let text = escape(text);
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
    // 1.65 mm to a staff space, so A4 options give an A4 sheet.
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.1}mm" height="{:.1}mm" viewBox="0 0 {w} {h}" font-family="serif">"#,
        w * 1.65,
        h * 1.65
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
