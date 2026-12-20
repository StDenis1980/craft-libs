//! Hyperlinks: the HLink record names a range of cells and what they open ([MS-XLS] 2.4.140
//! HLink, with the HyperlinkObject of [MS-OSHARED] 2.3.7.1): a web address, a mail address or a
//! file (saved as a URL or file moniker, or as a plain string) and, or instead, a place inside
//! the target (a sheet and cell, a defined name, a bookmark).

/// Hyperlinks one sheet keeps at most.
pub(crate) const MAX_HYPERLINKS: usize = 65_536;
/// Characters of one string in a hyperlink at most (Excel's limit is 2,084 for an address).
const MAX_CHARS: usize = 32_767;

const HAS_MONIKER: u32 = 0x01;
const HAS_LOCATION: u32 = 0x08;
const HAS_DISPLAY: u32 = 0x10;
const HAS_GUID: u32 = 0x20;
const HAS_TIME: u32 = 0x40;
const HAS_FRAME: u32 = 0x80;
const MONIKER_AS_STRING: u32 = 0x100;

/// URL moniker class id {79EAC9E0-BAF9-11CE-8C82-00AA004BA90B}, as stored.
const URL_MONIKER: [u8; 16] = [0xE0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B];
/// File moniker class id {00000303-0000-0000-C000-000000000046}, as stored.
const FILE_MONIKER: [u8; 16] = [0x03, 0x03, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// What one HLink record says, before its cells are checked against the grid.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Raw {
    pub first_row: u16,
    pub last_row: u16,
    pub first_col: u16,
    pub last_col: u16,
    /// The address or file the link opens, when it has one.
    pub target: Option<String>,
    /// The place inside the target (or inside this workbook when there is no target).
    pub location: Option<String>,
    /// The text Excel shows for the link.
    pub display: Option<String>,
}

/// A bounds-checked reader over the record's bytes.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A count of UTF-16 characters, then the characters; the closing null is cut.
    fn counted(&mut self) -> Option<String> {
        let n = usize::try_from(self.u32()?).ok()?;
        if n > MAX_CHARS {
            return None;
        }
        wide(self.take(n.checked_mul(2)?)?)
    }
}

/// UTF-16 text up to its first null.
fn wide(b: &[u8]) -> Option<String> {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|p| u16::from_le_bytes(*p)).take_while(|&u| u != 0).collect();
    String::from_utf16(&units).ok()
}

/// A moniker's text, or `None` for a kind this reader does not know.
fn moniker(b: &mut Bytes<'_>) -> Option<String> {
    let class = b.take(16)?;
    if class == URL_MONIKER {
        let len = usize::try_from(b.u32()?).ok()?;
        if len > MAX_CHARS * 2 + 24 {
            return None;
        }
        // The address, then (when the length says so) a serial number the address does not use.
        return wide(b.take(len)?);
    }
    if class == FILE_MONIKER {
        let up_levels = usize::from(b.u16()?);
        let ansi_len = usize::try_from(b.u32()?).ok()?;
        if ansi_len > MAX_CHARS {
            return None;
        }
        let ansi: String = b.take(ansi_len)?.iter().take_while(|&&c| c != 0).map(|&c| char::from(c)).collect();
        // End-of-server marker, version and reserved bytes.
        b.take(20)?;
        let unicode_total = usize::try_from(b.u32()?).ok()?;
        let path = if unicode_total > 0 {
            let bytes = usize::try_from(b.u32()?).ok()?;
            b.u16()?;
            if bytes > MAX_CHARS * 2 {
                return None;
            }
            wide(b.take(bytes)?)?
        } else {
            ansi
        };
        return Some(format!("{}{path}", "..\\".repeat(up_levels.min(64))));
    }
    None
}

/// Reads one HLink record. `Err(())` means the record is damaged or holds a moniker this reader
/// does not know; the caller skips it with a warning.
pub(crate) fn read(data: &[u8]) -> Result<Raw, ()> {
    let mut b = Bytes(data);
    let (first_row, last_row, first_col, last_col) = (b.u16().ok_or(())?, b.u16().ok_or(())?, b.u16().ok_or(())?, b.u16().ok_or(())?);
    // The HLink class id, then the stream version (2) and the flags.
    b.take(16).ok_or(())?;
    b.u32().ok_or(())?;
    let flags = b.u32().ok_or(())?;
    let display = if flags & HAS_DISPLAY != 0 { Some(b.counted().ok_or(())?) } else { None };
    if flags & HAS_FRAME != 0 {
        b.counted().ok_or(())?;
    }
    let target = if flags & HAS_MONIKER != 0 {
        Some(if flags & MONIKER_AS_STRING != 0 { b.counted().ok_or(())? } else { moniker(&mut b).ok_or(())? })
    } else {
        None
    };
    let location = if flags & HAS_LOCATION != 0 { Some(b.counted().ok_or(())?) } else { None };
    // The class id and creation time that may follow are not used.
    let _ = (HAS_GUID, HAS_TIME);
    let non_empty = |s: Option<String>| s.filter(|s| !s.is_empty());
    let (target, location) = (non_empty(target), non_empty(location));
    if target.is_none() && location.is_none() {
        return Err(());
    }
    Ok(Raw { first_row, last_row, first_col, last_col, target, location, display: non_empty(display) })
}
