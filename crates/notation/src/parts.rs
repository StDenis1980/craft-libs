//! Adding an instrument to a score and taking one out.

use std::ops::Range;

use craft_xml::{Event, Options};

use crate::measures::measure_ranges;
use crate::model::Score;
use crate::template::{Instrument, MAX_PARTS, measure_rest, score_part, staves_xml};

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
    out.insert_str(list, &format!("  {}\n  ", score_part(&id, name, instrument)));
    Some(out)
}

/// Whether a direction speaks for the whole score, though it is written in one part only.
fn for_all(xml: &str) -> bool {
    ["<metronome", "<rehearsal", "<segno", "<coda", " tempo=", " dacapo=", " dalsegno=", " tocoda=", " fine="].iter().any(|t| xml.contains(t))
}

/// The score-wide directions of each measure of a part, with where each stands, in quarter
/// notes from the start of the measure.
fn system_directions(text: &str, measures: &[Range<usize>]) -> Option<Vec<Vec<(f64, String)>>> {
    let mut divisions = 1.0;
    let mut all = Vec::new();
    for range in measures {
        let measure = text.get(range.clone())?;
        let (mut at, mut found) = (0.0f64, Vec::new());
        let children = crate::signs::children(measure)?;
        for (name, place) in children {
            let xml = measure.get(place)?;
            let length = || number_f64(xml, "duration").unwrap_or(0.0) / divisions;
            match name.as_str() {
                "attributes" => divisions = number_f64(xml, "divisions").filter(|d| *d > 0.0).unwrap_or(divisions),
                "note" if !xml.contains("<chord") => at += length(),
                "forward" => at += length(),
                "backup" => at -= length(),
                "direction" | "sound" if for_all(xml) => {
                    let offset = number_f64(xml, "offset").unwrap_or(0.0) / divisions;
                    found.push(((at + offset).max(0.0), xml.to_string()));
                }
                _ => {}
            }
        }
        all.push(found);
    }
    Some(all)
}

fn number_f64(xml: &str, tag: &str) -> Option<f64> {
    let whole = element(xml, tag)?;
    let from = whole.find('>')? + 1;
    whole.get(from..whole.rfind('<')?)?.trim().parse().ok().filter(|n: &f64| n.is_finite())
}

/// `xml` without its first element `tag`.
fn without(xml: &str, tag: &str) -> String {
    element(xml, tag).map_or_else(|| xml.to_string(), |e| xml.replacen(e, "", 1))
}

/// Writes the directions of a removed part into the measures of `measures`, from the last so
/// that the earlier places still hold.
fn carry(text: &str, measures: &[Range<usize>], directions: &[Vec<(f64, String)>]) -> Option<String> {
    let mut divisions = 1.0;
    let mut inserts = Vec::new();
    for (range, found) in measures.iter().zip(directions) {
        let measure = text.get(range.clone())?;
        divisions = number_f64(measure, "divisions").filter(|d| *d > 0.0).unwrap_or(divisions);
        if found.is_empty() {
            continue;
        }
        let first = crate::signs::children(measure)?.into_iter().find(|c| !matches!(c.0.as_str(), "print" | "attributes" | "barline"));
        let place = range.start + first.map(|c| c.1.start).or_else(|| measure.rfind("</measure>"))?;
        let mut new = String::new();
        for (at, xml) in found {
            // What the measure says itself already is not said twice.
            let said = |t: &str| xml.contains(t) && measure.contains(t);
            if ["<metronome", "<rehearsal", "<segno", "<coda"].iter().any(|t| said(t)) {
                continue;
            }
            // Which staff and voice it sat on meant the part that is gone.
            let mut xml = without(&without(&without(xml, "offset"), "staff"), "voice");
            let offset = (at * divisions).round();
            if offset > 0.0 {
                let after = xml.rfind("</direction-type>").map(|i| i + "</direction-type>".len()).or_else(|| xml.rfind("</sound>"));
                if let Some(after) = after.filter(|_| xml.starts_with("<direction")) {
                    xml.insert_str(after, &format!("<offset>{offset}</offset>"));
                }
            }
            new.push_str(&xml);
            new.push_str("\n      ");
        }
        inserts.push((place, new));
    }
    let mut out = text.to_string();
    for (place, new) in inserts.into_iter().rev() {
        out.insert_str(place, &new);
    }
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
    // Tempo and rehearsal marks stand in the top part only: the next one takes them over.
    let directions = if index == 0 { Some(system_directions(text, measure_ranges(text)?.first()?)?) } else { None };
    // The later one first, so the earlier range still holds.
    out.replace_range(part.clone(), "");
    out.replace_range(entry.clone(), "");
    match directions {
        Some(directions) => carry(&out, measure_ranges(&out)?.first()?, &directions),
        None => Some(out),
    }
}

/// The text with only the part at `index`: the others are taken out, the tempo and rehearsal
/// marks they carried come to it, and the line and page breaks of the full score are left
/// behind. `None` for a part that is not there.
pub(crate) fn keep(text: &str, index: usize) -> Option<String> {
    let count = elements(text, 1, "part")?.len();
    if index >= count {
        return None;
    }
    let mut out = text.to_string();
    // Parts above it go first, one at a time, so the marks pass down to the next top part.
    for _ in 0..index {
        out = remove(&out, 0)?;
    }
    for _ in index + 1..count {
        out = remove(&out, 1)?;
    }
    for attribute in ["new-system", "new-page"] {
        for quote in ['"', '\''] {
            out = out.replace(&format!(" {attribute}={quote}yes{quote}"), "");
        }
    }
    Some(out)
}
