//! Comments, conditional formats, pictures and the AutoFilter range, each record assembled here
//! from [MS-XLS] and [MS-ODRAW]; no Excel-produced file is used. Ported from
//! storytold/gridcraft#3457, with tests for the fixes its review asked for.

use super::common;

use common::*;
use craft_xls::{ClientAnchor, Color, ConditionRule, DxfFill, Operator, Pattern, Range, Workbook};

fn book(globals_extra: &[u8], sheet_records: &[u8]) -> (Workbook, Report) {
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, globals_extra, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), sheet_records, &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    read_xls(&compound("Workbook", &stream)).unwrap()
}

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Obj: FtCmo (ft 0x15, cb 0x12, ot 0x19 comment, id, flags, reserved), then FtEnd.
fn obj(id: u16) -> Vec<u8> {
    rec(0x005D, &cat(&[&u16s(&[0x15, 0x12, 0x19, id, 0x4011]), &[0; 12], &u16s(&[0, 0])]))
}

/// TxO with its text and formatting runs in Continue records.
fn txo(text: &str) -> Vec<u8> {
    let n = text.encode_utf16().count() as u16;
    cat(&[
        &rec(0x01B6, &cat(&[&u16s(&[0x0212, 0]), &[0; 6], &u16s(&[n, 16, 0, 0])])),
        &rec(0x003C, &cat(&[&[1], &wide(text)])),
        &rec(0x003C, &[0; 16]),
    ])
}

/// Note: row, column, flags (0x0002: shown), object id, author (UTF-16).
fn note(r: u16, c: u16, flags: u16, id: u16, author: &str) -> Vec<u8> {
    rec(0x001C, &cat(&[&u16s(&[r, c, flags, id]), &(author.encode_utf16().count() as u16).to_le_bytes(), &[1], &wide(author), &[0]]))
}

#[test]
fn reads_cell_comments() {
    let (wb, report) = book(
        &[],
        &cat(&[
            &rec(0x0203, &cat(&[&cell(1, 2, 0), &1.0f64.to_le_bytes()])),
            &obj(1),
            &txo("Đỗ Anh Hải Sơn:\nKiểm tra lại số tài khoản"),
            &obj(2),
            &txo("Ghi chú"),
            &note(1, 2, 0x0002, 1, "Đỗ Anh Hải Sơn"),
            &note(4, 0, 0, 2, "Kế toán"),
            // A Note for an object with no text, and one outside the grid, break nothing.
            &note(5, 0, 0, 9, "x"),
            &note(0xFFFF, 300, 0, 1, "y"),
        ]),
    );
    let notes = &wb.sheets[0].notes;
    assert_eq!(notes.len(), 3, "{:?}", report.warnings);
    let got: Vec<_> = notes.iter().map(|n| (n.cell.a1(), n.author.as_str(), n.text.as_str(), n.visible)).collect();
    assert_eq!(
        got,
        [
            ("C2".to_string(), "Đỗ Anh Hải Sơn", "Đỗ Anh Hải Sơn:\nKiểm tra lại số tài khoản", true),
            ("A5".to_string(), "Kế toán", "Ghi chú", false),
            ("A6".to_string(), "x", "", false),
        ]
    );
}

#[test]
fn damaged_object_records_are_skipped_not_fatal() {
    // A short Obj, a short Note and a TxO cut before its count: each is skipped with a warning,
    // and the comment after them still reads.
    let (wb, report) = book(
        &[],
        &cat(&[&rec(0x005D, &[0x15, 0]), &rec(0x001C, &[1, 0]), &obj(3), &rec(0x01B6, &[0; 4]), &obj(1), &txo("kept"), &note(0, 0, 0, 1, "a")]),
    );
    assert_eq!(wb.sheets[0].notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["kept"]);
    assert!(report.warnings.iter().any(|w| w.contains("comment or object records were damaged")), "{:?}", report.warnings);
}

/// A CF record: kind, operator, formula sizes, DXFN, the formulas.
fn cf(kind: u8, op: u8, rgce: &[u8], dxfn: &[u8]) -> Vec<u8> {
    rec(0x01B1, &cat(&[&[kind, op], &u16s(&[rgce.len() as u16, 0]), dxfn, rgce]))
}

/// CondFmt: rule count, flags, bounding range (rows, columns), then the range list.
fn condfmt(bound: [u16; 4], ranges: &[[u16; 4]]) -> Vec<u8> {
    let list: Vec<u8> = ranges.iter().flat_map(|r| u16s(r)).collect();
    rec(0x01B0, &cat(&[&u16s(&[2, 0]), &u16s(&bound), &(ranges.len() as u16).to_le_bytes(), &list]))
}

/// `PtgRefN` to the anchor cell (both offsets 0), then `> 5`.
fn relative() -> Vec<u8> {
    cat(&[&[0x2C], &u16s(&[0, 0xC000]), &[0x1E], &5u16.to_le_bytes(), &[0x0D]])
}

#[test]
fn reads_conditional_formats() {
    // DXFN: font block (26) and pattern block (29), the foreground colour unset (17).
    let mut font = vec![0u8; 118];
    font[64..68].copy_from_slice(&u32::MAX.to_le_bytes());
    font[72..74].copy_from_slice(&700u16.to_le_bytes());
    font[80..84].copy_from_slice(&10u32.to_le_bytes());
    font[88..92].copy_from_slice(&0x82u32.to_le_bytes());
    font[92..96].copy_from_slice(&1u32.to_le_bytes());
    font[96..100].copy_from_slice(&1u32.to_le_bytes());
    let dxfn = cat(&[&((1u32 << 26) | (1 << 29) | (1 << 17)).to_le_bytes(), &0u16.to_le_bytes(), &font, &u16s(&[1 << 10, 64 | (13 << 7)])]);
    let greater = cat(&[&[0x1E], &100u16.to_le_bytes()]);
    let (wb, report) = book(
        &[],
        &cat(&[
            &rec(0x0203, &cat(&[&cell(1, 1, 0), &150.0f64.to_le_bytes()])),
            &condfmt([1, 3, 1, 2], &[[1, 3, 1, 2]]),
            &cf(1, 5, &greater, &dxfn),
            &cf(2, 0, &relative(), &dxfn),
        ]),
    );
    let cfs = &wb.sheets[0].conditional_formats;
    assert_eq!(cfs.len(), 2, "{:?}", report.warnings);
    assert_eq!(cfs[0].ranges, vec![Range::parse("B2:C4").unwrap()]);
    assert_eq!(cfs[0].rule, ConditionRule::CellIs { operator: Operator::Greater, formula1: "100".into(), formula2: None });
    let f = &cfs[0].format;
    assert_eq!((f.bold, f.italic, f.strike, f.underline), (Some(true), None, None, None));
    assert_eq!(f.font_color, Some(Color::Rgb(0xFF0000)));
    assert_eq!(f.fill, Some(DxfFill { pattern: Some(Pattern::Solid), fg: None, bg: Some(Color::Rgb(0xFFFF00)) }));
    assert_eq!(cfs[1].rule, ConditionRule::Expression { formula: "B2>5".into() });
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn formulas_are_relative_to_the_bounding_range() {
    // Ranges D5:D6 then B2:B3: the bounding range starts at B2, and Excel writes the formula
    // from there, whatever order the ranges are in.
    let (wb, report) =
        book(&[], &cat(&[&condfmt([1, 5, 1, 3], &[[4, 5, 3, 3], [1, 2, 1, 1]]), &cf(2, 0, &relative(), &cat(&[&0u32.to_le_bytes(), &[0, 0]]))]));
    let cfs = &wb.sheets[0].conditional_formats;
    assert_eq!(cfs.len(), 1, "{:?}", report.warnings);
    assert_eq!(cfs[0].rule, ConditionRule::Expression { formula: "B2>5".into() });
}

#[test]
fn unreadable_conditional_formats_are_skipped() {
    let plain = cat(&[&0u32.to_le_bytes(), &[0, 0]]);
    let (wb, report) = book(
        &[],
        &cat(&[
            // A CF with no CondFmt before it, a damaged CondFmt, an unknown rule type, a short CF.
            &cf(2, 0, &relative(), &plain),
            &rec(0x01B0, &[1]),
            &cf(2, 0, &relative(), &plain),
            &condfmt([0, 0, 0, 0], &[[0, 0, 0, 0]]),
            &cf(3, 0, &relative(), &plain),
            &rec(0x01B1, &[1]),
            &cf(2, 0, &relative(), &plain),
            &rec(0x0879, &[0; 20]),
        ]),
    );
    assert_eq!(wb.sheets[0].conditional_formats.len(), 1);
    assert!(report.warnings.iter().any(|w| w.contains("conditional formatting rules could not be read")), "{:?}", report.warnings);
    assert!(report.warnings.iter().any(|w| w.contains("data bars")), "{:?}", report.warnings);
}

fn od(vi: u16, ty: u16, body: &[u8]) -> Vec<u8> {
    cat(&[&vi.to_le_bytes(), &ty.to_le_bytes(), &(body.len() as u32).to_le_bytes(), body])
}

fn fbse(blip: &[u8]) -> Vec<u8> {
    od(0x0062, 0xF007, &cat(&[&[0u8; 36], blip]))
}

fn shape(pib: u32, anchor: [u16; 8]) -> Vec<u8> {
    let opt = od(0x0013, 0xF00B, &cat(&[&0x4104u16.to_le_bytes(), &pib.to_le_bytes()]));
    let a: Vec<u8> = std::iter::once(0u16).chain(anchor).flat_map(u16::to_le_bytes).collect();
    od(0x000F, 0xF004, &cat(&[&opt, &od(0, 0xF010, &a)]))
}

/// The drawing group (split over a Continue record, as real files do) and one sheet's drawing.
fn pictures(blips: &[Vec<u8>], shapes: &[u8]) -> (Workbook, Report) {
    let dgg = od(0x000F, 0xF000, &od(0x002F, 0xF001, &blips.iter().map(|b| fbse(b)).collect::<Vec<_>>().concat()));
    let (first, second) = dgg.split_at(30);
    let dg = od(0x000F, 0xF002, &od(0x000F, 0xF003, shapes));
    // MsoDrawing records are at most 8224 bytes; longer drawings continue in more of them.
    let drawing: Vec<u8> = dg.chunks(8000).flat_map(|c| rec(0x00EC, c)).collect();
    book(&cat(&[&rec(0x00EB, first), &rec(0x003C, second)]), &drawing)
}

#[test]
fn reads_pictures() {
    let png = [0x89, b'P', b'N', b'G', 1, 2, 3];
    let blip = od(0x6E00, 0xF01E, &cat(&[&[0u8; 17], &png]));
    let emf_bytes = b" EMF the picture's own records".to_vec();
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&emf_bytes, 6);
    let meta_header = cat(&[&(emf_bytes.len() as u32).to_le_bytes(), &[0u8; 24], &(packed.len() as u32).to_le_bytes(), &[0x00, 0xFE]]);
    let emf = od(0x3D40, 0xF01A, &cat(&[&[0u8; 16], &meta_header, &packed]));
    let damaged = od(0x3D40, 0xF01A, &[0u8; 60]);
    let shapes = cat(&[
        &shape(1, [1, 0, 1, 0, 3, 0, 3, 0]),
        &shape(2, [5, 0, 5, 0, 6, 0, 6, 0]),
        &shape(3, [7, 0, 7, 0, 8, 0, 8, 0]),
        &shape(1, [9, 512, 9, 128, 10, 0, 10, 0]),
    ]);
    let (wb, report) = pictures(&[blip, emf, damaged], &shapes);
    let p = &wb.sheets[0].pictures;
    assert_eq!(p.len(), 3, "{:?}", report.warnings);
    assert_eq!((p[0].data.as_slice(), p[0].mime), (&png[..], "image/png"));
    assert_eq!(p[0].anchor, ClientAnchor { col1: 1, dx1: 0, row1: 1, dy1: 0, col2: 3, dx2: 0, row2: 3, dy2: 0 });
    assert_eq!((p[1].data.as_slice(), p[1].mime), (&emf_bytes[..], "image/x-emf"));
    // Two shapes that show one picture share its bytes.
    assert!(std::sync::Arc::ptr_eq(&p[0].data, &p[2].data));
    assert_eq!((p[2].anchor.dx1, p[2].anchor.dy1), (512, 128));
    assert!(report.warnings.iter().any(|w| w.contains("pictures were damaged")), "{:?}", report.warnings);
}

#[test]
fn pictures_past_the_cap_are_skipped() {
    let png = od(0x6E00, 0xF01E, &cat(&[&[0u8; 17], b"png"]));
    let shapes: Vec<u8> = (0..65_537).flat_map(|_| shape(1, [0; 8])).collect();
    let (wb, report) = pictures(&[png], &shapes);
    assert_eq!(wb.sheets[0].pictures.len(), 65_536);
    assert!(report.warnings.iter().any(|w| w.contains("past the limits")), "{:?}", report.warnings);
}

#[test]
fn reads_the_autofilter_range() {
    let read = |filter_on: bool| {
        // _FilterDatabase on sheet 1 (hidden, built-in 13) = Sheet1!$A$8:$DH$19 (PtgArea3d).
        let area = cat(&[&[0x3B], &0u16.to_le_bytes(), &u16s(&[7, 18, 0, 111])]);
        let lbl = rec(0x0018, &cat(&[&u16s(&[0x0021]), &[0, 1], &u16s(&[area.len() as u16, 0, 1]), &[0; 4], &[0, 13], &area]));
        let names = cat(&[&rec(0x01AE, &u16s(&[1, 0x0401])), &rec(0x0017, &cat(&[&u16s(&[1]), &u16s(&[0, 0, 0])])), &lbl]);
        let info = if filter_on { rec(0x009D, &u16s(&[112])) } else { vec![] };
        book(&names, &cat(&[&rec(0x0203, &cat(&[&cell(7, 0, 0), &1.0f64.to_le_bytes()])), &info])).0
    };
    let wb = read(true);
    assert_eq!(wb.sheets[0].autofilter, Some(Range::parse("A8:DH19").unwrap()));
    assert!(!wb.names.iter().any(|n| n.name.contains("FilterDatabase")), "a built-in name, not a user one");
    assert_eq!(read(false).sheets[0].autofilter, None, "the name alone turns no filter on");
}

#[test]
fn reads_filter_mode() {
    let read = |filtering: bool| {
        let mode = if filtering { rec(0x009B, &[]) } else { vec![] };
        book(&[], &cat(&[&mode, &rec(0x0203, &cat(&[&cell(0, 0, 0), &1.0f64.to_le_bytes()]))])).0
    };
    assert!(read(true).sheets[0].filter_mode);
    assert!(!read(false).sheets[0].filter_mode);
}

/// An HLink record ([MS-XLS] 2.4.140): the range, the HyperlinkObject's class id, version and
/// flags, then the pieces the flags name, in the order [MS-OSHARED] 2.3.7.1 gives.
fn hlink(range: [u16; 4], flags: u32, pieces: &[&[u8]]) -> Vec<u8> {
    let mut d = cat(&[&u16s(&range), &[0xD0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B]]);
    d.extend_from_slice(&2u32.to_le_bytes());
    d.extend_from_slice(&flags.to_le_bytes());
    for p in pieces {
        d.extend_from_slice(p);
    }
    rec(0x01B8, &d)
}

fn counted(s: &str) -> Vec<u8> {
    cat(&[&(s.encode_utf16().count() as u32 + 1).to_le_bytes(), &wide(s), &[0, 0]])
}

fn url_moniker(url: &str) -> Vec<u8> {
    let body = cat(&[&wide(url), &[0, 0]]);
    cat(&[
        &[0xE0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B],
        &(body.len() as u32).to_le_bytes(),
        &body,
    ])
}

#[test]
fn reads_hyperlinks_to_addresses_files_and_places_in_the_workbook() {
    // 0x01 moniker, 0x08 location, 0x10 display name.
    let web = hlink([0, 0, 0, 0], 0x13, &[&counted("Café"), &url_moniker("https://example.com/ñ?a=1")]);
    let place = hlink([2, 4, 1, 1], 0x1A, &[&counted("ir a la hoja"), &counted("Hoja2!A1")]);
    // A file moniker: one level up, the ANSI path, the fixed bytes, no Unicode path.
    let file_moniker = cat(&[
        &[0x03, 0x03, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        &1u16.to_le_bytes(),
        &8u32.to_le_bytes(),
        b"a\\b.xls\0",
        &[0u8; 20],
        &0u32.to_le_bytes(),
    ]);
    let file = hlink([5, 5, 0, 0], 0x09, &[&file_moniker, &counted("Hoja1!B2")]);
    let as_text = hlink([6, 6, 3, 3], 0x101, &[&counted("mailto:a@example.com")]);
    let (wb, report) = book(&[], &cat(&[&web, &place, &file, &as_text]));
    let links = &wb.sheets[0].hyperlinks;
    assert_eq!(links.len(), 4, "{:?}", report.warnings);
    assert_eq!(links[0].range.a1(), "A1");
    assert_eq!(links[0].target.as_deref(), Some("https://example.com/ñ?a=1"));
    assert_eq!(links[0].display.as_deref(), Some("Café"));
    assert_eq!(links[1].range.a1(), "B3:B5");
    assert_eq!((links[1].target.as_deref(), links[1].location.as_deref()), (None, Some("Hoja2!A1")));
    assert_eq!(links[2].target.as_deref(), Some("..\\a\\b.xls"));
    assert_eq!(links[2].location.as_deref(), Some("Hoja1!B2"));
    assert_eq!(links[3].target.as_deref(), Some("mailto:a@example.com"));
    assert!(!report.warnings.iter().any(|w| w.contains("hyperlinks")));
}

#[test]
fn damaged_or_unknown_hyperlinks_are_skipped_with_a_warning() {
    let ok = hlink([0, 0, 0, 0], 0x01, &[&url_moniker("https://example.com")]);
    let cut = rec(0x01B8, &[0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3]);
    // A moniker of a kind this reader does not know.
    let strange = hlink([1, 1, 0, 0], 0x01, &[&[0x11; 16], &4u32.to_le_bytes(), &[0; 4]]);
    // A link with nothing to open.
    let empty = hlink([2, 2, 0, 0], 0x00, &[]);
    // Past the grid.
    let outside = hlink([0, 0, 300, 300], 0x01, &[&url_moniker("https://example.org")]);
    let (wb, report) = book(&[], &cat(&[&cut, &strange, &empty, &outside, &ok]));
    assert_eq!(wb.sheets[0].hyperlinks.len(), 1);
    assert!(report.warnings.iter().any(|w| w.contains("hyperlinks")));
}

/// An AI record ([MS-XLS] 2.4.1) whose data is one 3-D area on the first sheet: link id (0 name,
/// 1 values, 2 categories, 3 bubble sizes), first and last row and column.
fn ai(id: u8, rows: [u16; 2], cols: [u16; 2]) -> Vec<u8> {
    let area = cat(&[&[0x3B], &0u16.to_le_bytes(), &u16s(&[rows[0], rows[1], cols[0], cols[1]])]);
    rec(0x1051, &cat(&[&[id, 2], &[0, 0, 0, 0], &(area.len() as u16).to_le_bytes(), &area]))
}

fn chart_obj() -> Vec<u8> {
    rec(0x005D, &cat(&[&u16s(&[0x15, 0x12, 0x05, 1, 0x6011]), &[0; 12], &u16s(&[0, 0])]))
}

/// A chart substream: Bar record, two series, a legend and a title in a TEXT block.
fn chart_substream() -> Vec<u8> {
    let begin = rec(0x1033, &[]);
    let end = rec(0x1034, &[]);
    let series = |name: u16, col: u16| {
        cat(&[
            &rec(0x1003, &u16s(&[1, 1, 4, 4, 0, 0])),
            &begin,
            &ai(0, [0, 0], [name, name]),
            &ai(1, [1, 4], [col, col]),
            &ai(2, [1, 4], [0, 0]),
            &end,
        ])
    };
    cat(&[
        &bof(0x0020),
        &rec(0x1002, &[0; 16]),
        &begin,
        &rec(0x1025, &[0; 32]),
        &begin,
        &rec(0x100D, &cat(&[&u16s(&[0xFFFF]), &[5, 0], b"Sales"])),
        &rec(0x1027, &u16s(&[1, 0, 0])),
        &end,
        &series(1, 1),
        &series(2, 2),
        &rec(0x1014, &[0; 20]),
        &begin,
        &rec(0x1017, &u16s(&[0, 150, 0x0002])),
        &end,
        &rec(0x1015, &[0; 20]),
        &end,
        &eof(),
    ])
}

#[test]
fn reads_charts_with_their_series_kind_title_and_place() {
    let globals = cat(&[&rec(0x01AE, &u16s(&[1, 0x0401])), &rec(0x0017, &cat(&[&u16s(&[1]), &u16s(&[0, 0, 0])]))]);
    let dg = od(0x000F, 0xF002, &od(0x000F, 0xF003, &shape(0, [2, 0, 6, 0, 9, 0, 20, 0])));
    let sheet = cat(&[&rec(0x00EC, &dg), &chart_obj(), &chart_substream()]);
    let (wb, report) = book(&globals, &sheet);
    let charts = &wb.sheets[0].charts;
    assert_eq!(charts.len(), 1, "{:?}", report.warnings);
    let chart = &charts[0];
    assert_eq!(chart.kind, craft_xls::ChartKind::Bar { horizontal: false, stacked: true, percent: false });
    assert_eq!(chart.anchor, ClientAnchor { col1: 2, dx1: 0, row1: 6, dy1: 0, col2: 9, dx2: 0, row2: 20, dy2: 0 });
    assert_eq!(chart.title.as_deref(), Some("Sales"));
    assert!(chart.legend);
    assert_eq!(chart.series.len(), 2);
    assert_eq!(chart.series[0].values.as_deref(), Some("Sheet1!$B$2:$B$5"));
    assert_eq!(chart.series[1].values.as_deref(), Some("Sheet1!$C$2:$C$5"));
    assert_eq!(chart.series[0].categories.as_deref(), Some("Sheet1!$A$2:$A$5"));
    assert_eq!(chart.series[0].name_ref.as_deref(), Some("Sheet1!$B$1:$B$1"));
    assert!(!report.warnings.iter().any(|w| w.contains("charts")), "{:?}", report.warnings);
}

#[test]
fn a_chart_with_no_series_or_no_place_is_skipped_with_a_warning() {
    // No drawing, so the chart object has no shape to take its place from.
    let (wb, report) = book(&[], &cat(&[&chart_obj(), &chart_substream()]));
    assert!(wb.sheets[0].charts.is_empty());
    assert!(report.warnings.iter().any(|w| w.contains("charts could not be read")), "{:?}", report.warnings);
}

/// Obj with FtCmo of the given object type (0x01 line, 0x02 rectangle, 0x06 text box, 0x19 comment, 0x1E drawing).
fn obj_of(ot: u16, id: u16) -> Vec<u8> {
    rec(0x005D, &cat(&[&u16s(&[0x15, 0x12, ot, id, 0x4011]), &[0; 12], &u16s(&[0, 0])]))
}

/// An anchored shape of a shape type, with properties (id, value) in order.
fn autoshape(shape_type: u16, props: &[(u16, u32)], anchor: [u16; 8]) -> Vec<u8> {
    let fsp = od((shape_type << 4) | 2, 0xF00A, &[0u8; 8]);
    let opt_body: Vec<u8> = props.iter().flat_map(|(id, v)| cat(&[&id.to_le_bytes(), &v.to_le_bytes()])).collect();
    let opt = od(((props.len() as u16) << 4) | 3, 0xF00B, &opt_body);
    let a: Vec<u8> = std::iter::once(0u16).chain(anchor).flat_map(u16::to_le_bytes).collect();
    od(0x000F, 0xF004, &cat(&[&fsp, &opt, &od(0, 0xF010, &a)]))
}

fn drawing_book(shapes: &[Vec<u8>], objects: &[u8]) -> (Workbook, Report) {
    let dg = od(0x000F, 0xF002, &od(0x000F, 0xF003, &shapes.concat()));
    book(&[], &cat(&[&rec(0x00EC, &dg), objects]))
}

#[test]
fn reads_simple_shapes_their_colours_text_and_the_comment_box() {
    use craft_xls::{Color, ShapeKind};
    let shapes = [
        // A rectangle with a plain red fill, a blue 2 pt outline and text.
        autoshape(
            1,
            &[(0x0181, 0x0000_00FF), (0x01BF, 0x0010_0010), (0x01C0, 0x00FF_0000), (0x01CB, 25_400), (0x01FF, 0x0008_0008)],
            [1, 0, 1, 0, 4, 0, 5, 0],
        ),
        // An ellipse the file says has no fill, turned 90 degrees.
        autoshape(3, &[(0x0004, 90 << 16), (0x01BF, 0x0010_0000)], [6, 0, 1, 0, 8, 0, 3, 0]),
        // A line with an arrowhead at its end.
        autoshape(20, &[(0x01D1, 1)], [1, 0, 8, 0, 5, 0, 8, 0]),
        // The box of a comment on C2: not a shape of the sheet, but the note's box.
        autoshape(202, &[], [3, 0, 1, 0, 6, 0, 5, 0]),
        // A curve: not read.
        autoshape(0x9C, &[], [0, 0, 0, 0, 1, 0, 1, 0]),
    ];
    let objects = cat(&[
        &obj_of(0x1E, 1),
        &txo("Hello"),
        &obj_of(0x1E, 2),
        &obj_of(0x01, 3),
        &obj_of(0x19, 4),
        &txo("A comment"),
        &note(1, 2, 0, 4, "me"),
        &obj_of(0x1E, 5),
    ]);
    let (wb, report) = drawing_book(&shapes, &objects);
    let s = &wb.sheets[0];
    assert_eq!(s.shapes.len(), 3, "{:?}", report.warnings);
    let rect = &s.shapes[0];
    assert_eq!(rect.kind, ShapeKind::Rectangle);
    assert_eq!((rect.text.as_str(), rect.fill, rect.line), ("Hello", Color::Rgb(0xFF0000), Color::Rgb(0x0000FF)));
    assert_eq!((rect.filled, rect.lined, rect.line_width_pt), (Some(true), Some(true), Some(2.0)));
    assert_eq!(rect.anchor, ClientAnchor { col1: 1, dx1: 0, row1: 1, dy1: 0, col2: 4, dx2: 0, row2: 5, dy2: 0 });
    let oval = &s.shapes[1];
    assert_eq!((oval.kind, oval.filled, oval.rotation), (ShapeKind::Ellipse, Some(false), 90.0));
    assert_eq!(s.shapes[2].kind, ShapeKind::Arrow);
    // The comment keeps its text, and gets the box that was drawn for it.
    assert_eq!(s.notes.len(), 1);
    assert_eq!(s.notes[0].text, "A comment");
    assert_eq!(s.notes[0].anchor, Some(ClientAnchor { col1: 3, dx1: 0, row1: 1, dy1: 0, col2: 6, dx2: 0, row2: 5, dy2: 0 }));
    assert!(report.warnings.iter().any(|w| w.contains("drawing shapes")), "{:?}", report.warnings);
}

#[test]
fn shapes_are_not_placed_when_the_drawing_and_the_objects_disagree() {
    // Two anchored shapes but one Obj record: which is which is unknown, so none is guessed.
    let shapes = [autoshape(1, &[], [0, 0, 0, 0, 1, 0, 1, 0]), autoshape(3, &[], [2, 0, 2, 0, 3, 0, 3, 0])];
    let (wb, _) = drawing_book(&shapes, &obj_of(0x1E, 1));
    assert!(wb.sheets[0].shapes.is_empty());
}

fn hf_text(s: &str) -> Vec<u8> {
    cat(&[&(s.chars().count() as u16).to_le_bytes(), &[0], s.as_bytes()])
}

#[test]
fn reads_page_setup_margins_header_footer_and_breaks() {
    let setup = rec(
        0x00A1,
        &cat(&[&u16s(&[9, 85, 3, 1, 2, 0b1000_0000 | 0b0001_0000]), &[0; 4], &0.4f64.to_le_bytes(), &0.5f64.to_le_bytes(), &1u16.to_le_bytes()]),
    );
    let breaks = |id: u16, at: &[u16]| {
        let mut b = (at.len() as u16).to_le_bytes().to_vec();
        for a in at {
            b.extend_from_slice(&a.to_le_bytes());
            b.extend_from_slice(&[0; 4]);
        }
        rec(id, &b)
    };
    let (wb, _) = book(
        &[],
        &cat(&[
            &setup,
            &rec(0x0026, &0.9f64.to_le_bytes()),
            &rec(0x0027, &0.8f64.to_le_bytes()),
            &rec(0x0028, &1.1f64.to_le_bytes()),
            &rec(0x0029, &1.2f64.to_le_bytes()),
            &rec(0x0014, &hf_text("&CTitle &P")),
            &rec(0x0015, &hf_text("&LFile &F")),
            &rec(0x0083, &1u16.to_le_bytes()),
            &rec(0x002B, &1u16.to_le_bytes()),
            &rec(0x0081, &0x0100u16.to_le_bytes()),
            &breaks(0x001B, &[30, 60]),
            &breaks(0x001A, &[4]),
        ]),
    );
    let p = &wb.sheets[0].page;
    assert_eq!((p.paper, p.scale, p.fit), (Some(9), Some(85), (1, 2)));
    assert!(p.landscape && p.draft && p.fit_to_page && p.center_h && p.gridlines);
    assert!(!p.center_v && !p.headings && !p.over_then_down);
    assert_eq!(p.first_page_number, Some(3));
    assert_eq!((p.left, p.right, p.top, p.bottom), (Some(0.9), Some(0.8), Some(1.1), Some(1.2)));
    assert_eq!((p.header_margin, p.footer_margin), (Some(0.4), Some(0.5)));
    assert_eq!((p.header.as_str(), p.footer.as_str()), ("&CTitle &P", "&LFile &F"));
    assert_eq!((p.row_breaks.as_slice(), p.col_breaks.as_slice()), ([30, 60].as_slice(), [4].as_slice()));
}

#[test]
fn a_sheet_with_no_page_records_states_no_page_setup() {
    let (wb, _) = book(&[], &[]);
    assert_eq!(wb.sheets[0].page, craft_xls::PageSetup::default());
}
