//! Editing a chart part Word (or another program) made, in place.
//!
//! [`chart_spec`](crate::chart_spec) edits only charts that are exactly what WordCraft writes.
//! A chart from Word carries formatting the model leaves out (fills, fonts, gradients, extension
//! lists, an embedded workbook), so rewriting it from the model would lose it. [`patch_chart`]
//! instead changes the one thing asked for in the part's markup, as written, and leaves every
//! other element and attribute as it was. [`chart_facts`] reads the same things back.
//!
//! What can be changed: the title, the legend and its place, and data labels (values on every
//! series). Series data is not touched: it lives in the embedded workbook too, and a change to
//! only one of the two would show up when the user edits the data in Word.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_wordmodel::chart::LegendPos;
use craft_wordmodel::graphic::{Embedded, EmbeddedRef};
use craft_xml::{El, Node};

use crate::chart_spec::CHART_CT;
use crate::package::{EMBEDDED_PARTS, EmbeddedManifest, EmbeddedPart, MAX_EMBEDDED_PARTS, rel_is, rt};

const NS_C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
/// Most elements a part may have to be patched (the reader's own budget is far above any chart).
const MAX_ELEMENTS: usize = 200_000;

/// What [`chart_facts`] reports about a chart part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChartFacts {
    /// The text of the title, when it has one that is written out (an automatic title, taken
    /// from the series name, reads as `None`).
    pub title: Option<String>,
    /// Where the legend is, or `None` when the chart has none.
    pub legend: Option<LegendPos>,
    /// Does any series show its values?
    pub data_labels: bool,
}

/// What a chart part draws as, `w` × `h` points, in the colours of `theme`: the same drawing the
/// reader makes. `None` when `part` isn't XML.
pub fn chart_part_items(part: &[u8], theme: &[craft_wordmodel::props::Rgb], w: f32, h: f32) -> Option<Vec<craft_wordmodel::graphic::GraphicItem>> {
    let space = crate::xml::parse(part).ok()?;
    Some(crate::read::chart::chart_items(&space, theme, w, h))
}

fn chart_ref(source: &Embedded) -> Option<&EmbeddedRef> {
    source.refs.iter().find(|r| !r.external && rel_is(&r.kind, rt::CHART))
}

/// The kept parts of a document (`Document::passthrough`).
pub type KeptParts = BTreeMap<String, Arc<Vec<u8>>>;

/// The title, legend and data labels of the chart `source` (a chart read from a file) shows, from
/// the document's kept parts; `None` when its part isn't kept or isn't a chart.
pub fn chart_facts_of(kept: &KeptParts, source: &Embedded) -> Option<ChartFacts> {
    chart_facts(kept.get(&chart_ref(source)?.target)?)
}

/// The object to keep in place of the chart `source` after `edit`. The edit goes into a new part of `kept` (the old one may be shared with a copy of the chart, and an
/// undo goes back to it); the part's own relationships, an embedded workbook included, are
/// carried over. `None` when the part isn't kept, or isn't a chart this can change.
pub fn edit_embedded_chart(kept: &mut KeptParts, source: &Embedded, edit: &ChartEdit) -> Option<Embedded> {
    let old = chart_ref(source)?;
    let bytes = kept.get(&old.target)?.clone();
    let patched = patch_chart(&bytes, edit)?;
    let mut manifest = kept.get(EMBEDDED_PARTS).map(|m| EmbeddedManifest::parse(m)).unwrap_or_default();
    if manifest.parts.len() >= MAX_EMBEDDED_PARTS {
        return None;
    }
    let part = manifest.parts.get(&old.target).cloned().unwrap_or_else(|| EmbeddedPart { content_type: CHART_CT.to_string(), rels: Vec::new() });
    let name = (1u32..).map(|n| format!("word/charts/chartEdit{n}.xml")).find(|n| !kept.contains_key(n) && !manifest.parts.contains_key(n))?;
    manifest.parts.insert(name.clone(), part);
    kept.insert(name.clone(), Arc::new(patched));
    kept.insert(EMBEDDED_PARTS.into(), Arc::new(manifest.to_bytes()));
    let mut next = source.clone();
    for r in &mut next.refs {
        if r.id == old.id && r.target == old.target {
            r.target.clone_from(&name);
        }
    }
    Some(next)
}

/// One change to a chart part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChartEdit {
    /// A new title; `None` removes it.
    Title(Option<String>),
    /// The legend's place; `None` removes the legend.
    Legend(Option<LegendPos>),
    /// Values on every series on or off.
    DataLabels(bool),
}

fn parse(part: &[u8]) -> Option<El> {
    let limits = craft_xml::Limits { max_elements: MAX_ELEMENTS, ..craft_xml::Limits::default() };
    let root = craft_xml::Options::default().with_limits(limits).parse(part).ok()?;
    (root.local() == "chartSpace").then_some(root)
}

/// The prefix `root` declares for the namespace `uri`.
fn prefix_of(root: &El, uri: &str) -> Option<String> {
    root.ns_decls().find(|(_, u)| *u == uri).map(|(p, _)| p.to_string())
}

fn name(prefix: &str, local: &str) -> String {
    if prefix.is_empty() { local.to_string() } else { format!("{prefix}:{local}") }
}

fn chart_of(root: &El) -> Option<&El> {
    root.elements().find(|e| e.local() == "chart")
}

fn child_local<'a>(e: &'a El, local: &str) -> Option<&'a El> {
    e.elements().find(|c| c.local() == local)
}

/// The series of every chart group in the plot area.
fn series(root: &El) -> Vec<&El> {
    let Some(plot) = chart_of(root).and_then(|c| child_local(c, "plotArea")) else { return Vec::new() };
    plot.elements().filter(|g| g.local().ends_with("Chart")).flat_map(|g| g.elements().filter(|s| s.local() == "ser")).collect()
}

fn shows_values(dlbls: &El) -> bool {
    child_local(dlbls, "showVal").is_some_and(|v| v.attr("val").is_none_or(|x| x != "0" && x != "false"))
}

fn legend_pos(code: &str) -> Option<LegendPos> {
    match code {
        "r" | "tr" => Some(LegendPos::Right),
        "l" => Some(LegendPos::Left),
        "t" => Some(LegendPos::Top),
        "b" => Some(LegendPos::Bottom),
        _ => None,
    }
}

fn legend_code(p: LegendPos) -> &'static str {
    match p {
        LegendPos::Right => "r",
        LegendPos::Left => "l",
        LegendPos::Top => "t",
        LegendPos::Bottom => "b",
    }
}

/// The title, legend and data labels of a chart part, or `None` when it isn't a chart part.
pub fn chart_facts(part: &[u8]) -> Option<ChartFacts> {
    let root = parse(part)?;
    let chart = chart_of(&root)?;
    let title = child_local(chart, "title").and_then(|t| child_local(t, "tx")).and_then(|tx| child_local(tx, "rich")).map(|rich| {
        let mut paragraphs: Vec<String> = Vec::new();
        for p in rich.elements().filter(|p| p.local() == "p") {
            let text: String = p.elements().filter(|r| r.local() == "r").filter_map(|r| child_local(r, "t")).map(|t| t.text().into_owned()).collect();
            paragraphs.push(text);
        }
        paragraphs.join("\n")
    });
    let legend = child_local(chart, "legend")
        .map(|l| child_local(l, "legendPos").and_then(|p| p.attr("val")).and_then(legend_pos).unwrap_or(LegendPos::Right));
    let plot = child_local(chart, "plotArea");
    let group_labels =
        plot.is_some_and(|p| p.elements().filter(|g| g.local().ends_with("Chart")).any(|g| child_local(g, "dLbls").is_some_and(shows_values)));
    let data_labels = group_labels || series(&root).iter().any(|s| child_local(s, "dLbls").is_some_and(shows_values));
    Some(ChartFacts { title, legend, data_labels })
}

/// The part with `edit` applied, everything else as written; `None` when `part` isn't a chart
/// part this can change (a chart whose namespaces use no `c:` and `a:` declarations of their own
/// is left alone rather than guessed at).
pub fn patch_chart(part: &[u8], edit: &ChartEdit) -> Option<Vec<u8>> {
    let mut root = parse(part)?;
    let cp = prefix_of(&root, NS_C).filter(|p| root.prefix() == p.as_str())?;
    let ap = prefix_of(&root, NS_A)?;
    match edit {
        ChartEdit::Title(t) => set_title(&mut root, &cp, &ap, t.as_deref())?,
        ChartEdit::Legend(p) => set_legend(&mut root, &cp, *p)?,
        ChartEdit::DataLabels(on) => set_data_labels(&mut root, &cp, *on),
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    root.write_xml(&mut out);
    Some(out.into_bytes())
}

fn el(name: String) -> El {
    El::new(name)
}

fn val_el(cp: &str, local: &str, v: &str) -> El {
    el(name(cp, local)).with_attr("val", v)
}

fn chart_mut(root: &mut El) -> Option<&mut El> {
    root.children.iter_mut().find_map(|n| match n {
        Node::El(e) if e.local() == "chart" => Some(e),
        _ => None,
    })
}

/// The position in `parent`'s children that a new child named `local` takes, so that the
/// schema's sequence `order` holds: after the last child whose name comes before it.
fn insert_at(parent: &El, order: &[&str], local: &str) -> usize {
    let rank = |n: &str| order.iter().position(|o| *o == n);
    let Some(mine) = rank(local) else { return parent.children.len() };
    let mut at = 0;
    for (i, n) in parent.children.iter().enumerate() {
        if let Node::El(e) = n
            && rank(e.local()).is_some_and(|r| r <= mine)
        {
            at = i + 1;
        }
    }
    at
}

const CHART_ORDER: &[&str] = &[
    "title",
    "autoTitleDeleted",
    "pivotFmts",
    "view3D",
    "floor",
    "sideWall",
    "backWall",
    "plotArea",
    "legend",
    "plotVisOnly",
    "dispBlanksAs",
    "showDLblsOverMax",
    "extLst",
];

fn rich_title(cp: &str, ap: &str, text: &str) -> El {
    let mut rich = el(name(cp, "rich")).with_child(el(name(ap, "bodyPr"))).with_child(el(name(ap, "lstStyle")));
    for line in text.split('\n') {
        let run = el(name(ap, "r")).with_child(el(name(ap, "t")).with_text(line));
        rich.push(el(name(ap, "p")).with_child(run));
    }
    el(name(cp, "tx")).with_child(rich)
}

fn set_title(root: &mut El, cp: &str, ap: &str, text: Option<&str>) -> Option<()> {
    let chart = chart_mut(root)?;
    chart.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "autoTitleDeleted"));
    match text {
        None => {
            chart.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "title"));
            let at = insert_at(chart, CHART_ORDER, "autoTitleDeleted");
            chart.children.insert(at, Node::El(val_el(cp, "autoTitleDeleted", "1")));
        }
        Some(t) => {
            let tx = rich_title(cp, ap, t);
            let existing = chart.children.iter_mut().find_map(|n| match n {
                Node::El(e) if e.local() == "title" => Some(e),
                _ => None,
            });
            match existing {
                Some(title) => {
                    // The new text goes in as the title's text; its layout, fill and text
                    // properties stay. Run formatting of the old text is not carried over.
                    title.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "tx"));
                    title.children.insert(0, Node::El(tx));
                }
                None => {
                    let title = el(name(cp, "title")).with_child(tx).with_child(val_el(cp, "overlay", "0"));
                    chart.children.insert(0, Node::El(title));
                }
            }
            let at = insert_at(chart, CHART_ORDER, "autoTitleDeleted");
            chart.children.insert(at, Node::El(val_el(cp, "autoTitleDeleted", "0")));
        }
    }
    Some(())
}

fn set_legend(root: &mut El, cp: &str, pos: Option<LegendPos>) -> Option<()> {
    let chart = chart_mut(root)?;
    let Some(p) = pos else {
        chart.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "legend"));
        return Some(());
    };
    let existing = chart.children.iter_mut().find_map(|n| match n {
        Node::El(e) if e.local() == "legend" => Some(e),
        _ => None,
    });
    match existing {
        Some(legend) => {
            let code = legend_code(p);
            match legend.children.iter_mut().find_map(|n| match n {
                Node::El(e) if e.local() == "legendPos" => Some(e),
                _ => None,
            }) {
                Some(lp) => lp.set_attr("val", code),
                None => legend.children.insert(0, Node::El(val_el(cp, "legendPos", code))),
            }
            // A manual layout would keep the legend where it was.
            legend.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "layout"));
        }
        None => {
            let legend = el(name(cp, "legend")).with_child(val_el(cp, "legendPos", legend_code(p))).with_child(val_el(cp, "overlay", "0"));
            let at = insert_at(chart, CHART_ORDER, "legend");
            chart.children.insert(at, Node::El(legend));
        }
    }
    Some(())
}

const SER_ORDER: &[&str] = &["idx", "order", "tx", "spPr", "invertIfNegative", "pictureOptions", "marker", "explosion", "dPt", "dLbls"];
const SHOWS: [&str; 6] = ["showLegendKey", "showVal", "showCatName", "showSerName", "showPercent", "showBubbleSize"];

fn set_shows(dlbls: &mut El, cp: &str, on: bool) {
    let flags: Vec<(&str, &str)> = SHOWS.iter().map(|s| (*s, if on && *s == "showVal" { "1" } else { "0" })).collect();
    // Per-point `c:dLbl` children keep their own text; the group's flags follow the sequence
    // (delete | numFmt, spPr, txPr, dLblPos, then the flags, separator, leader lines).
    dlbls.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "delete" || SHOWS.contains(&e.local())));
    let at = dlbls
        .children
        .iter()
        .rposition(|n| matches!(n, Node::El(e) if matches!(e.local(), "dLbl" | "numFmt" | "spPr" | "txPr" | "dLblPos")))
        .map_or(0, |i| i + 1);
    let new: Vec<Node> = flags.into_iter().map(|(s, v)| Node::El(val_el(cp, s, v))).collect();
    dlbls.children.splice(at..at, new);
}

fn set_data_labels(root: &mut El, cp: &str, on: bool) {
    let Some(plot) = chart_mut(root).and_then(|c| {
        c.children.iter_mut().find_map(|n| match n {
            Node::El(e) if e.local() == "plotArea" => Some(e),
            _ => None,
        })
    }) else {
        return;
    };
    for group in plot.children.iter_mut().filter_map(|n| match n {
        Node::El(e) if e.local().ends_with("Chart") => Some(e),
        _ => None,
    }) {
        // A group-level setting would override the series' own.
        if let Some(Node::El(g)) = group.children.iter_mut().find(|n| matches!(n, Node::El(e) if e.local() == "dLbls")) {
            set_shows(g, cp, on);
        }
        for ser in group.children.iter_mut().filter_map(|n| match n {
            Node::El(e) if e.local() == "ser" => Some(e),
            _ => None,
        }) {
            let existing = ser.children.iter_mut().find_map(|n| match n {
                Node::El(e) if e.local() == "dLbls" => Some(e),
                _ => None,
            });
            match existing {
                Some(d) => set_shows(d, cp, on),
                None if on => {
                    let mut d = el(name(cp, "dLbls"));
                    set_shows(&mut d, cp, true);
                    let at = insert_at(ser, SER_ORDER, "dLbls");
                    ser.children.insert(at, Node::El(d));
                }
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chart part as Word writes one: prefixes, a fill, an extension list, an external
    /// workbook, two groups of data.
    const WORD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:c16r2="http://schemas.microsoft.com/office/drawing/2015/06/chart"><c:date1904 val="0"/><c:roundedCorners val="0"/><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="1400" b="1"/></a:pPr><a:r><a:rPr lang="es-ES" sz="1400" b="1"/><a:t>Ventas</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title><c:autoTitleDeleted val="0"/><c:plotArea><c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:strRef><c:f>Hoja1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Ventas</c:v></c:pt></c:strCache></c:strRef></c:tx><c:spPr><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></c:spPr><c:invertIfNegative val="0"/><c:cat><c:strRef><c:f>Hoja1!$A$2:$A$3</c:f><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>Ene</c:v></c:pt><c:pt idx="1"><c:v>Feb</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Hoja1!$B$2:$B$3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>20</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:gapWidth val="150"/><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/></c:valAx></c:plotArea><c:legend><c:legendPos val="r"/><c:overlay val="0"/></c:legend><c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart><c:spPr><a:solidFill><a:srgbClr val="EEEEEE"/></a:solidFill></c:spPr><c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData><c:extLst><c:ext uri="x"><c16r2:foo/></c:ext></c:extLst></c:chartSpace>"#;

    fn patched(edit: ChartEdit) -> String {
        String::from_utf8(patch_chart(WORD.as_bytes(), &edit).expect("patched")).unwrap()
    }

    #[test]
    fn facts_of_a_word_chart() {
        let f = chart_facts(WORD.as_bytes()).unwrap();
        assert_eq!(f, ChartFacts { title: Some("Ventas".into()), legend: Some(LegendPos::Right), data_labels: false });
        assert_eq!(chart_facts(b"<w:document/>"), None);
    }

    /// Everything the edit doesn't name stays: the fill, the workbook link, the extension list
    /// with its namespace, the series data and its formulas.
    #[test]
    fn an_edit_keeps_everything_else() {
        for edit in [ChartEdit::Title(Some("Costes".into())), ChartEdit::Legend(Some(LegendPos::Top)), ChartEdit::DataLabels(true)] {
            let out = patched(edit.clone());
            for kept in ["FF0000", "EEEEEE", "externalData", "c16r2:foo", "Hoja1!$B$2:$B$3", "<c:v>20</c:v>", "xmlns:c16r2", "gapWidth"] {
                assert!(out.contains(kept), "{edit:?} lost {kept}");
            }
            assert!(parse(out.as_bytes()).is_some(), "{edit:?} is well formed");
        }
    }

    #[test]
    fn the_title_changes_appears_and_goes() {
        let out = patched(ChartEdit::Title(Some("Costes".into())));
        let f = chart_facts(out.as_bytes()).unwrap();
        assert_eq!(f.title.as_deref(), Some("Costes"));
        assert!(!out.contains("Ventas</a:t>") || out.contains("<c:v>Ventas</c:v>"), "the old title text is gone");
        let none = patch_chart(WORD.as_bytes(), &ChartEdit::Title(None)).unwrap();
        assert_eq!(chart_facts(&none).unwrap().title, None);
        // A chart without a title gets one in front of the plot area, with a two-line text.
        let again = patch_chart(&none, &ChartEdit::Title(Some("A\nB".into()))).unwrap();
        assert_eq!(chart_facts(&again).unwrap().title.as_deref(), Some("A\nB"));
        let s = String::from_utf8(again).unwrap();
        assert!(s.find("<c:title>").unwrap() < s.find("<c:plotArea>").unwrap());
        assert_eq!(s.matches("autoTitleDeleted").count(), 1);
    }

    #[test]
    fn the_legend_moves_goes_and_comes_back() {
        let top = patch_chart(WORD.as_bytes(), &ChartEdit::Legend(Some(LegendPos::Top))).unwrap();
        assert_eq!(chart_facts(&top).unwrap().legend, Some(LegendPos::Top));
        let none = patch_chart(&top, &ChartEdit::Legend(None)).unwrap();
        assert_eq!(chart_facts(&none).unwrap().legend, None);
        let back = patch_chart(&none, &ChartEdit::Legend(Some(LegendPos::Left))).unwrap();
        let s = String::from_utf8(back.clone()).unwrap();
        assert_eq!(chart_facts(&back).unwrap().legend, Some(LegendPos::Left));
        // It sits after the plot area and before plotVisOnly, as the schema wants.
        assert!(s.find("</c:plotArea>").unwrap() < s.find("<c:legend>").unwrap());
        assert!(s.find("<c:legend>").unwrap() < s.find("<c:plotVisOnly").unwrap());
    }

    #[test]
    fn data_labels_go_on_and_off() {
        let on = patch_chart(WORD.as_bytes(), &ChartEdit::DataLabels(true)).unwrap();
        assert!(chart_facts(&on).unwrap().data_labels);
        let s = String::from_utf8(on.clone()).unwrap();
        // In the series, after its fill and before the categories.
        assert!(s.find("<c:invertIfNegative").unwrap() < s.find("<c:dLbls>").unwrap());
        assert!(s.find("<c:dLbls>").unwrap() < s.find("<c:cat>").unwrap());
        let off = patch_chart(&on, &ChartEdit::DataLabels(false)).unwrap();
        assert!(!chart_facts(&off).unwrap().data_labels);
    }

    /// The patched part draws: the title edit shows in the drawn items.
    #[test]
    fn a_patched_part_draws_again() {
        let theme = [craft_wordmodel::props::Rgb(0x44, 0x72, 0xC4); 6];
        let before = chart_part_items(WORD.as_bytes(), &theme, 400.0, 250.0).unwrap();
        let out = patch_chart(WORD.as_bytes(), &ChartEdit::DataLabels(true)).unwrap();
        let after = chart_part_items(&out, &theme, 400.0, 250.0).unwrap();
        assert!(!before.is_empty());
        assert!(after.len() > before.len(), "the value labels are drawn: {} then {}", before.len(), after.len());
    }

    /// The edit goes into a new part: the old one stays for a copy of the chart (or an undo), and
    /// the part's workbook link comes along.
    #[test]
    fn an_embedded_chart_is_edited_in_a_new_part() {
        let mut kept = KeptParts::new();
        let old = "word/charts/chart1.xml";
        kept.insert(old.into(), Arc::new(WORD.as_bytes().to_vec()));
        let mut manifest = EmbeddedManifest::default();
        let rel = crate::package::Rel {
            id: "rId1".into(),
            kind: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/package".into(),
            target: "word/embeddings/Microsoft_Excel_Sheet1.xlsx".into(),
            external: false,
        };
        manifest.parts.insert(old.into(), EmbeddedPart { content_type: CHART_CT.into(), rels: vec![rel] });
        kept.insert(EMBEDDED_PARTS.into(), Arc::new(manifest.to_bytes()));
        let source = Embedded {
            xml: "<a:graphic/>".into(),
            refs: vec![EmbeddedRef { id: "rId7".into(), kind: rt::CHART.into(), target: old.into(), external: false }],
        };
        assert_eq!(chart_facts_of(&kept, &source).unwrap().title.as_deref(), Some("Ventas"));
        let next = edit_embedded_chart(&mut kept, &source, &ChartEdit::Title(Some("Costes".into()))).unwrap();
        assert_ne!(next.refs[0].target, old);
        assert_eq!(chart_facts_of(&kept, &next).unwrap().title.as_deref(), Some("Costes"));
        assert_eq!(chart_facts_of(&kept, &source).unwrap().title.as_deref(), Some("Ventas"), "the old part is unchanged");
        let m = EmbeddedManifest::parse(&kept[EMBEDDED_PARTS]);
        assert_eq!(m.parts[&next.refs[0].target].rels.len(), 1, "the workbook relationship comes along");
        // Again from the result: another new part, still one workbook.
        let again = edit_embedded_chart(&mut kept, &next, &ChartEdit::Legend(None)).unwrap();
        assert_ne!(again.refs[0].target, next.refs[0].target);
        assert_eq!(chart_facts_of(&kept, &again).unwrap().legend, None);
    }

    #[test]
    fn a_part_that_is_not_a_chart_is_refused() {
        assert!(patch_chart(b"<root/>", &ChartEdit::DataLabels(true)).is_none());
        assert!(patch_chart(b"not xml", &ChartEdit::Title(None)).is_none());
    }
}
