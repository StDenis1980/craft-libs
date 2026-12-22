//! Adding an instrument to a score and taking one out.

use std::ops::Range;

use craft_xml::{Event, Options};

use crate::measures::measure_ranges;
use crate::model::Score;
use crate::template::{Instrument, MAX_PARTS, measure_rest, staves_xml};

/// Divisions of a quarter note in the added part.
const DIVISIONS: u64 = 256;

/// Where the elements called `name` sit at `depth` below the root, with their `id`.
fn elements(text: &str, depth: usize, name: &str) -> Option<Vec<(String, Range<usize>)>> {
    let mut events = Options::default().events(text.as_bytes());
    let mut open = 0;
    let mut start = None;
    let mut found = Vec::new();
    loop {
        let event = events.next().ok()?;
        let span = events.span();
        match event {
            None => return Some(found),
            Some(Event::Start { name: this, attrs, .. }) => {
                if open == depth && this == name {
                    let id = attrs.iter().find(|a| a.0 == "id").map(|a| a.1.to_string()).unwrap_or_default();
                    start = Some((id, span.start));
                }
                open += 1;
            }
            Some(Event::End { name: this }) => {
                open -= 1;
                if open == depth
                    && this == name
                    && let Some((id, from)) = start.take()
                {
                    found.push((id, from..span.end));
                }
            }
            Some(_) => {}
        }
    }
}

/// The text of the first `<tag>…</tag>` in `xml`, the tags included.
fn element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = xml.match_indices(&format!("<{tag}")).map(|(i, _)| i).find(|&i| {
        // `<key` must not match `<key-step`.
        xml.get(i + tag.len() + 1..).is_some_and(|rest| rest.starts_with(['>', ' ', '/']))
    })?;
    let rest = xml.get(open..)?;
    let close = format!("</{tag}>");
    let tag_end = rest.find('>')? + 1;
    if rest.get(..tag_end)?.ends_with("/>") {
        return rest.get(..tag_end);
    }
    rest.get(..rest.find(&close)? + close.len())
}

fn number(xml: &str, tag: &str) -> Option<i16> {
    let whole = element(xml, tag)?;
    let from = whole.find('>')? + 1;
    whole.get(from..whole.rfind('<')?)?.trim().parse().ok()
}

/// The text with one more part, for `instrument`, its measures empty and in step with the
/// first part's meters, keys and barlines. `score` is what `text` reads as.
pub(crate) fn add(text: &str, score: &Score, instrument: &Instrument, name: &str) -> Option<String> {
    let first = score.parts.first()?;
    if score.parts.len() >= MAX_PARTS {
        return None;
    }
    let source = measure_ranges(text)?.into_iter().next()?;
    if source.len() != first.measures.len() || !text.contains("</part-list>") {
        return None;
    }
    let ids = elements(text, 1, "part")?;
    let id = (1..=MAX_PARTS + 1).map(|n| format!("P{n}")).find(|id| !ids.iter().any(|p| &p.0 == id))?;
    // How far the first part is written from how it sounds, in fifths.
    let shift = source
        .first()
        .and_then(|r| element(text.get(r.clone())?, "transpose"))
        .map_or(0, |t| 7 * number(t, "chromatic").unwrap_or(0) - 12 * number(t, "diatonic").unwrap_or(0));
    let staves = instrument.staves();
    let (mut beats, mut beat_type) = (4u64, 4u64);
    let mut part = format!("<part id=\"{id}\">\n");
    for (i, (range, measure)) in source.iter().zip(&first.measures).enumerate() {
        let from = text.get(range.clone())?;
        let time = element(from, "time");
        if let Some(time) = time {
            let sum = element(time, "beats").and_then(|b| {
                let inner = b.get(b.find('>')? + 1..b.rfind('<')?)?;
                inner.split('+').map(|n| n.trim().parse::<u64>().ok()).sum::<Option<u64>>()
            });
            if let (Some(b), Some(t)) = (sum, number(time, "beat-type").and_then(|t| u64::try_from(t).ok()).filter(|t| *t > 0)) {
                (beats, beat_type) = (b, t);
            }
        }
        // What the measure really holds, so that a pickup stays a pickup.
        let held = measure.events.iter().filter_map(|e| e.onset.checked_add(e.duration));
        let held = held.filter_map(|t| t.num().checked_mul(DIVISIONS * 4).map(|n| n / t.den())).max().filter(|l| *l > 0);
        let length = held.or_else(|| Some(beats.checked_mul(DIVISIONS * 4)? / beat_type))?;
        let length = u32::try_from(length).ok()?;

        let implicit = if measure.implicit { " implicit=\"yes\"" } else { "" };
        part.push_str(&format!("    <measure number=\"{}\"{implicit}>\n", craft_xml::esc(&measure.number)));
        let key = element(from, "key").and_then(|k| number(k, "fifths"));
        if i == 0 || key.is_some() || time.is_some() {
            part.push_str("      <attributes>\n");
            if i == 0 {
                part.push_str(&format!("        <divisions>{DIVISIONS}</divisions>\n"));
            }
            if let Some(written) = key.or((i == 0).then_some(0)) {
                part.push_str(&format!("        <key><fifths>{}</fifths></key>\n", instrument.key_for(written + shift)));
            }
            if let Some(time) = time {
                part.push_str(&format!("        {time}\n"));
            }
            if i == 0 {
                part.push_str(&staves_xml(instrument));
            }
            part.push_str("      </attributes>\n");
        }
        for staff in 1..=staves {
            if staff > 1 {
                part.push_str(&format!("      <backup><duration>{length}</duration></backup>\n"));
            }
            part.push_str(&measure_rest(length, staff, staves));
        }
        let mut rest = from;
        while let Some(bar) = element(rest, "barline") {
            part.push_str(&format!("      {bar}\n"));
            rest = rest.get(rest.find(bar)? + bar.len()..)?;
        }
        part.push_str("    </measure>\n");
    }
    part.push_str("  </part>\n");

    let mut out = text.to_string();
    let end = out.rfind("</score-partwise>")?;
    out.insert_str(end, &format!("  {part}"));
    let list = out.find("</part-list>")?;
    out.insert_str(list, &format!("  <score-part id=\"{id}\"><part-name>{}</part-name></score-part>\n  ", craft_xml::esc(name)));
    Some(out)
}

/// The text without the part at `index`, or `None` for the only part.
pub(crate) fn remove(text: &str, index: usize) -> Option<String> {
    let parts = elements(text, 1, "part")?;
    if parts.len() < 2 {
        return None;
    }
    let (id, part) = parts.get(index)?;
    let listed = elements(text, 2, "score-part")?;
    let (_, entry) = listed.iter().find(|p| &p.0 == id)?;
    let mut out = text.to_string();
    // The later one first, so the earlier range still holds.
    out.replace_range(part.clone(), "");
    out.replace_range(entry.clone(), "");
    Some(out)
}
