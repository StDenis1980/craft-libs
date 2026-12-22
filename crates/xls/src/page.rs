//! Page setup records of a worksheet ([MS-XLS] 2.4.257 Setup, 2.4.130 HeaderFooter text,
//! margins, centring, print flags and manual page breaks), kept as the sheet stored them.

use crate::Error;
use crate::model::PageSetup;
use crate::records::Cursor;

/// Most manual breaks of one direction kept (a sheet holds at most 1,026 per direction).
const MAX_BREAKS: usize = 1100;

/// WSBOOL flag `fFitToPage`: the sheet prints fitted to pages, with Setup's fit width and height.
pub(crate) const FIT_TO_PAGE: u16 = 0x0100;

pub(crate) fn setup(c: &mut Cursor<'_, '_>, p: &mut PageSetup) -> Result<(), Error> {
    let (paper, scale, start, fit_w, fit_h, flags) = (c.u16()?, c.u16()?, c.u16()?, c.u16()?, c.u16()?, c.u16()?);
    c.skip(4)?;
    let header = c.f64().ok();
    let footer = c.f64().ok();
    p.paper = (paper != 0).then_some(paper);
    p.scale = (scale != 0).then_some(scale);
    p.fit = (fit_w, fit_h);
    // fNoPls: the printer settings were never filled in, so the orientation bit means nothing.
    p.landscape = flags & 0x0004 == 0 && flags & 0x0002 == 0;
    p.over_then_down = flags & 0x0001 != 0;
    p.black_and_white = flags & 0x0008 != 0;
    p.draft = flags & 0x0010 != 0;
    p.first_page_number = (flags & 0x0080 != 0).then_some(start as i16);
    p.header_margin = header.filter(|m| m.is_finite());
    p.footer_margin = footer.filter(|m| m.is_finite());
    Ok(())
}

/// A margin record (left, right, top, bottom, in inches).
pub(crate) fn margin(c: &mut Cursor<'_, '_>, slot: &mut Option<f64>) -> Result<(), Error> {
    *slot = Some(c.f64()?).filter(|m| m.is_finite());
    Ok(())
}

/// Header or Footer: empty when the record has no text.
pub(crate) fn header_footer(c: &mut Cursor<'_, '_>) -> Result<String, Error> {
    if c.remaining() < 3 { Ok(String::new()) } else { c.string() }
}

/// Zero-based rows or columns that start a new page, from a HorizontalPageBreaks or
/// VerticalPageBreaks record.
pub(crate) fn breaks(c: &mut Cursor<'_, '_>, out: &mut Vec<u32>) -> Result<(), Error> {
    let count = usize::from(c.u16()?);
    for _ in 0..count.min(MAX_BREAKS) {
        let at = c.u16()?;
        // The span of the other axis the break covers.
        c.skip(4)?;
        // A break at 0 would start page 1 again.
        if at > 0 && out.len() < MAX_BREAKS {
            out.push(u32::from(at));
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(())
}
