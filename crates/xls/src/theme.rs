//! The workbook theme's colours and the tint an XFExt colour applies to them ([MS-XLS] 2.4.351,
//! 2.5.97 FullColorExt; [MS-XLS] 2.4.331 Theme).
//!
//! A Theme record holds an Office theme package (a zip) when the workbook has its own theme; its
//! `theme/theme1.xml` names the twelve scheme colours. Without one the Office 2007 theme applies.

use miniz_oxide::inflate::decompress_to_vec_with_limit;

/// The scheme colours in the order XFExt counts them: lt1, dk1, lt2, dk2, accent1-6, hlink,
/// folHlink (`0xRRGGBB`).
pub(crate) type Theme = [u32; 12];

/// The Office 2007 theme, which Excel writes into every .xls without a custom one.
pub(crate) const OFFICE_2007: Theme =
    [0xFFFFFF, 0x000000, 0xEEECE1, 0x1F497D, 0x4F81BD, 0xC0504D, 0x9BBB59, 0x8064A2, 0x4BACC6, 0xF79646, 0x0000FF, 0x800080];

/// Largest theme part read, so a hostile file cannot make the decompressor allocate without bound.
const MAX_THEME_XML: usize = 1 << 20;
/// Scheme element names in [`Theme`] order.
const NAMES: [&str; 12] = ["lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink", "folHlink"];

/// The colours of the theme package `zip`; `None` when it is not a package with a colour scheme.
pub(crate) fn from_package(zip: &[u8]) -> Option<Theme> {
    // Excel stores the package as `theme/theme/theme1.xml`; a plain `theme/theme1.xml` is accepted too.
    let xml = entry(zip, "theme/theme/theme1.xml").or_else(|| entry(zip, "theme/theme1.xml"))?;
    let xml = String::from_utf8_lossy(&xml);
    let mut theme = OFFICE_2007;
    let mut found = false;
    for (slot, name) in theme.iter_mut().zip(NAMES) {
        let open = format!("<a:{name}>");
        let Some(start) = xml.find(&open) else { continue };
        let body = &xml[start + open.len()..];
        let body = &body[..body.find(&format!("</a:{name}>")).unwrap_or(body.len())];
        let hex = attr(body, "srgbClr", "val").or_else(|| attr(body, "sysClr", "lastClr"));
        if let Some(rgb) = hex.and_then(|h| u32::from_str_radix(h, 16).ok()).filter(|v| *v <= 0xFF_FFFF) {
            *slot = rgb;
            found = true;
        }
    }
    found.then_some(theme)
}

/// The value of `attr` on the first `<a:element …>` in `s`.
fn attr<'a>(s: &'a str, element: &str, attr: &str) -> Option<&'a str> {
    let at = s.find(&format!("<a:{element}"))?;
    let tag = &s[at..at + s[at..].find('>')?];
    let from = tag.find(&format!("{attr}=\""))? + attr.len() + 2;
    Some(&tag[from..from + tag[from..].find('"')?])
}

/// The named entry of a zip file, read through its central directory.
fn entry(zip: &[u8], wanted: &str) -> Option<Vec<u8>> {
    let u16_at = |at: usize| zip.get(at..at + 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let u32_at = |at: usize| zip.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // The end-of-central-directory record is within the last 64 KiB + 22 bytes.
    let from = zip.len().saturating_sub(22 + 65_535);
    let eocd = (from..=zip.len().checked_sub(22)?).rev().find(|i| zip.get(*i..*i + 4) == Some(b"PK\x05\x06"))?;
    let (count, mut at) = (u16_at(eocd + 10)?, u32_at(eocd + 16)?);
    for _ in 0..count {
        if zip.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let (method, csize, usize_, nlen, xlen, clen, local) =
            (u16_at(at + 10)?, u32_at(at + 20)?, u32_at(at + 24)?, u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?, u32_at(at + 42)?);
        let name = zip.get(at + 46..at + 46 + nlen)?;
        if name.eq_ignore_ascii_case(wanted.as_bytes()) {
            if usize_ > MAX_THEME_XML {
                return None;
            }
            let data = local.checked_add(30)?.checked_add(u16_at(local + 26)?)?.checked_add(u16_at(local + 28)?)?;
            let packed = zip.get(data..data.checked_add(csize)?)?;
            return match method {
                0 => Some(packed.to_vec()),
                8 => decompress_to_vec_with_limit(packed, MAX_THEME_XML).ok(),
                _ => None,
            };
        }
        at = at.checked_add(46 + nlen + xlen + clen)?;
    }
    None
}

/// `rgb` (`0xRRGGBB`) lightened (`tint > 0`) or darkened (`tint < 0`) the way Excel does it: in
/// HLS space, moving the lightness toward white or black by `|tint|`.
pub(crate) fn tinted(rgb: u32, tint: f64) -> u32 {
    if tint == 0.0 || !tint.is_finite() {
        return rgb;
    }
    let tint = tint.clamp(-1.0, 1.0);
    let (h, l, s) = to_hls(rgb);
    let l = if tint < 0.0 { l * (1.0 + tint) } else { l * (1.0 - tint) + tint };
    from_hls(h, l.clamp(0.0, 1.0), s)
}

fn to_hls(rgb: u32) -> (f64, f64, f64) {
    let c = |shift: u32| f64::from((rgb >> shift) & 0xFF) / 255.0;
    let (r, g, b) = (c(16), c(8), c(0));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, l, 0.0);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, l, s)
}

fn from_hls(h: f64, l: f64, s: f64) -> u32 {
    let channel = |t: f64| {
        let t = t.rem_euclid(1.0);
        let (q, p) = if l < 0.5 { (l * (1.0 + s), 2.0 * l - l * (1.0 + s)) } else { (l + s - l * s, 2.0 * l - (l + s - l * s)) };
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round().clamp(0.0, 255.0) as u32
    };
    if s == 0.0 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u32;
        return v << 16 | v << 8 | v;
    }
    channel(h + 1.0 / 3.0) << 16 | channel(h) << 8 | channel(h - 1.0 / 3.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tint_moves_lightness_toward_white_or_black_and_leaves_grey_hue_alone() {
        let blue = 0x4F81BD;
        let light = tinted(blue, 0.6);
        let dark = tinted(blue, -0.5);
        let lum = |c: u32| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF);
        assert!(lum(light) > lum(blue) && lum(blue) > lum(dark));
        assert_eq!(tinted(blue, 0.0), blue);
        assert_eq!(tinted(0x000000, 1.0), 0xFFFFFF);
        assert_eq!(tinted(0xFFFFFF, -1.0), 0x000000);
        let grey = tinted(0x808080, 0.5);
        assert_eq!((grey >> 16) & 0xFF, grey & 0xFF);
    }
}
