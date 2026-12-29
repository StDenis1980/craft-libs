//! Adding and removing measures.

use std::ops::Range;

use craft_xml::{Event, Options};

use crate::clip::part_ways;
use crate::signs::children;
use crate::template::measure_rest;

/// What the end of one part needs to know.
struct End {
    /// Where the last `<measure>` sits.
    last: Range<usize>,
    /// The final barline of the last measure, if it has one.
    final_bar: Option<Range<usize>>,
    number: u32,
    divisions: u64,
    beats: u64,
    beat_type: u64,
    staves: usize,
}

fn ends(text: &str) -> Option<Vec<End>> {
    let root = Options::default().parse(text.as_bytes()).ok()?;
    let ranges = measure_ranges(text)?;
    let mut ends = Vec::new();
    for (part, measures) in root.children("part").zip(ranges) {
        let (mut divisions, mut beats, mut beat_type, mut staves) = (1, 4, 4, 1);
        let mut number = 0;
        for measure in part.children("measure") {
            number = measure.attr("number").and_then(|n| n.parse().ok()).unwrap_or(number + 1);
            for attributes in measure.children("attributes") {
                if let Some(d) = attributes.child_text("divisions") {
                    divisions = d.trim().parse().ok()?;
                }
                if let Some(s) = attributes.child_text("staves") {
                    staves = s.trim().parse().ok()?;
                }
                if let Some(time) = attributes.child("time") {
                    // Added beats (`3+2`) count together.
                    beats = time.child_text("beats")?.split('+').map(|b| b.trim().parse::<u64>().ok()).sum::<Option<u64>>()?;
                    beat_type = time.child_text("beat-type")?.trim().parse().ok().filter(|t| *t > 0)?;
                }
            }
        }
        let last = measures.last()?.clone();
        let barline = last_barline(text.get(last.clone())?).map(|r| r.start + last.start..r.end + last.start);
        let final_bar = barline.filter(|r| text.get(r.clone()).is_some_and(|b| b.contains("light-heavy")));
        ends.push(End { last, final_bar, number, divisions, beats, beat_type, staves });
    }
    (!ends.is_empty()).then_some(ends)
}

/// Where each `<measure>` of each part is.
pub(crate) fn measure_ranges(text: &str) -> Option<Vec<Vec<Range<usize>>>> {
    let mut events = Options::default().events(text.as_bytes());
    let mut open = 0;
    let mut start = 0;
    let mut parts: Vec<Vec<Range<usize>>> = Vec::new();
    loop {
        let event = events.next().ok()?;
        let span = events.span();
        match event {
            None => return Some(parts),
            Some(Event::Start { name, .. }) => {
                if open == 1 && name == "part" {
                    parts.push(Vec::new());
                }
                if open == 2 && name == "measure" {
                    start = span.start;
                }
                open += 1;
            }
            Some(Event::End { name }) => {
                open -= 1;
                if open == 2 && name == "measure" {
                    parts.last_mut()?.push(start..span.end);
                }
            }
            Some(_) => {}
        }
    }
}

/// The `<barline>` closing a measure, if there is one.
fn last_barline(measure: &str) -> Option<Range<usize>> {
    let start = measure.rfind("<barline")?;
    let end = measure.get(start..)?.find("</barline>")? + start + "</barline>".len();
    let element = measure.get(start..end)?;
    (!element.contains("location=\"left\"") && !element.contains("<repeat")).then_some(start..end)
}

/// The text with one more, empty, measure at the end of every part.
pub(crate) fn append(text: &str) -> Option<String> {
    let mut out = text.to_string();
    for end in ends(text)?.into_iter().rev() {
        let length = u32::try_from(end.beats.checked_mul(end.divisions)?.checked_mul(4)? / end.beat_type).ok()?;
        let mut measure = format!("\n    <measure number=\"{}\">\n", end.number.checked_add(1)?);
        for staff in 1..=end.staves {
            if staff > 1 {
                measure.push_str(&format!("      <backup><duration>{length}</duration></backup>\n"));
            }
            measure.push_str(&measure_rest(length, staff, end.staves));
        }
        // The final barline goes to the new end. Where it also closes a volta or carries a
        // sign, only its heavy line moves.
        let mut left = String::new();
        if let Some(bar) = &end.final_bar {
            let bar = text.get(bar.clone())?;
            let (kept, moved) = split_bar(bar)?;
            left = kept;
            measure.push_str(&format!("      {moved}\n"));
        }
        measure.push_str("    </measure>");
        out.insert_str(end.last.end, &measure);
        if let Some(bar) = end.final_bar {
            out.replace_range(bar, &left);
        }
    }
    Some(out)
}

/// What stays of a final barline when a measure follows it, and what goes to the new end.
fn split_bar(bar: &str) -> Option<(String, String)> {
    if !["<ending", "<segno", "<coda", "<fermata", "<wavy-line"].iter().any(|t| bar.contains(t)) {
        return Some((String::new(), bar.to_string()));
    }
    let start = bar.find("<bar-style")?;
    let end = bar.get(start..)?.find("</bar-style>")? + start + "</bar-style>".len();
    let style = bar.get(start..end)?;
    let mut kept = bar.to_string();
    kept.replace_range(start..end, "");
    Some((kept, format!("<barline location=\"right\">{style}</barline>")))
}

/// The text without the last measure of every part, if no part has a note there.
pub(crate) fn remove_last(text: &str) -> Option<String> {
    let ranges = measure_ranges(text)?;
    let ends = ends(text)?;
    let mut out = text.to_string();
    for (end, measures) in ends.into_iter().zip(ranges).rev() {
        let [.., before, last] = measures.as_slice() else { return None };
        let gone = text.get(last.clone())?;
        // Anything but rests would be lost: attributes, repeats, voltas, words and chords.
        if ["<pitch", "<unpitched", "<attributes", "<repeat", "<ending", "<direction", "<harmony"].iter().any(|t| gone.contains(t)) {
            return None;
        }
        out.replace_range(before.end..last.end, "");
        if let Some(bar) = end.final_bar {
            let bar = text.get(bar)?;
            let at = out.get(..before.end)?.rfind("</measure>")?;
            // A barline that closes a volta there takes the heavy line back into it.
            let standing = out.get(before.start..at).and_then(last_barline).map(|r| r.start + before.start..r.end + before.start);
            match (standing, bar.find("<bar-style"), bar.find("</bar-style>")) {
                (Some(standing), Some(from), Some(to)) => {
                    let style = bar.get(from..to + "</bar-style>".len())?;
                    let open = out.get(standing.clone())?.find('>')? + 1;
                    out.insert_str(standing.start + open, style);
                }
                _ => out.insert_str(at, &format!("  {bar}\n    ")),
            }
        }
    }
    Some(out)
}

/// Where the value of the measure's number attribute is.
fn number_of(measure: &str) -> Option<Range<usize>> {
    let tag = measure.split('>').next()?;
    let at = tag.find(" number=")? + " number=".len();
    let quote = tag.get(at..)?.chars().next().filter(|q| matches!(q, '"' | '\''))?;
    Some(at + 1..at + 1 + tag.get(at + 1..)?.find(quote)?)
}

/// The measure's number attribute, moved by `by` if it is a whole number.
pub(crate) fn renumbered(measure: &str, by: i64) -> String {
    let mut out = measure.to_string();
    let new = number_of(measure).and_then(|r| Some((measure.get(r.clone())?.parse::<i64>().ok()?.checked_add(by)?, r)));
    if let Some((number, range)) = new {
        out.replace_range(range, &number.to_string());
    }
    out
}

/// The `<attributes>` of a measure, in their order.
fn attributes_of(measure: &str) -> Option<Vec<Range<usize>>> {
    Some(children(measure)?.into_iter().filter(|c| c.0 == "attributes").map(|c| c.1).collect())
}

/// The divisions, length and staves in force at the end of the measure `index`.
fn bar_at(text: &str, measures: &[Range<usize>], index: usize) -> Option<(u32, usize)> {
    let (mut divisions, mut beats, mut beat_type, mut staves) = (1u64, 4u64, 4u64, 1usize);
    for range in measures.get(..=index)? {
        let measure = text.get(range.clone())?;
        for block in attributes_of(measure)? {
            let root = Options::default().parse(measure.get(block)?.as_bytes()).ok()?;
            if let Some(d) = root.child_text("divisions") {
                divisions = d.trim().parse().ok()?;
            }
            if let Some(s) = root.child_text("staves") {
                staves = s.trim().parse().ok().filter(|s| (1..=16).contains(s))?;
            }
            if let Some(time) = root.child("time") {
                beats = time.child_text("beats")?.split('+').map(|b| b.trim().parse::<u64>().ok()).sum::<Option<u64>>()?;
                beat_type = time.child_text("beat-type")?.trim().parse().ok().filter(|t| *t > 0)?;
            }
        }
    }
    let length = u32::try_from(beats.checked_mul(divisions)?.checked_mul(4)? / beat_type).ok()?;
    Some((length, staves))
}

/// The text with an empty measure before the measure `index` of every part.
pub(crate) fn insert(text: &str, index: usize) -> Option<String> {
    let mut out = text.to_string();
    for measures in measure_ranges(text)?.iter().rev() {
        let here = measures.get(index)?;
        let mut old = text.get(here.clone())?.to_string();
        let (length, staves) = bar_at(text, measures, index.saturating_sub(1))?;
        let number = number_of(&old).and_then(|r| old.get(r)).unwrap_or_default().to_string();
        // A score starts with its signatures, so they go to the new first measure.
        let mut signatures = String::new();
        if index == 0 {
            for block in attributes_of(&old)?.into_iter().rev() {
                signatures.insert_str(0, &format!("      {}\n", old.get(block.clone())?));
                old.replace_range(block, "");
            }
        }
        let mut new = format!("<measure number=\"{}\">\n{signatures}", craft_xml::esc(&number));
        for staff in 1..=staves {
            if staff > 1 {
                new.push_str(&format!("      <backup><duration>{length}</duration></backup>\n"));
            }
            new.push_str(&measure_rest(length, staff, staves));
        }
        new.push_str("    </measure>\n    ");
        // From the end back, so that the places before stay where they are.
        for range in measures.iter().skip(index + 1).rev() {
            let measure = renumbered(text.get(range.clone())?, 1);
            out.replace_range(range.clone(), &measure);
        }
        let old = renumbered(&part_ways(&old, true, false)?, 1);
        out.replace_range(here.clone(), &format!("{new}{old}"));
        if let Some(before) = index.checked_sub(1).and_then(|i| measures.get(i)) {
            let measure = part_ways(text.get(before.clone())?, false, true)?;
            out.replace_range(before.clone(), &measure);
        }
    }
    Some(out)
}

/// Why a measure stays.
pub(crate) enum DeleteError {
    Only,
    Repeat,
    Unwritable,
}

/// The text without the measure `index` of every part. A change of signature it held goes to
/// the measure after it.
pub(crate) fn delete(text: &str, index: usize) -> Result<String, DeleteError> {
    use DeleteError::{Only, Repeat, Unwritable};
    let mut out = text.to_string();
    for measures in measure_ranges(text).ok_or(Unwritable)?.iter().rev() {
        if measures.len() < 2 {
            return Err(Only);
        }
        let range = measures.get(index).ok_or(Unwritable)?;
        let gone = text.get(range.clone()).ok_or(Unwritable)?;
        if gone.contains("<repeat") || gone.contains("<ending") {
            return Err(Repeat);
        }
        for range in measures.iter().skip(index + 1).skip(1).rev() {
            let measure = renumbered(text.get(range.clone()).ok_or(Unwritable)?, -1);
            out.replace_range(range.clone(), &measure);
        }
        let before = index.checked_sub(1).and_then(|i| measures.get(i));
        let mut end = range.end;
        let start = before.map_or(range.start, |b| b.end);
        match measures.get(index + 1) {
            Some(next) => {
                let mut measure = text.get(next.clone()).ok_or(Unwritable)?.to_string();
                let carried: String =
                    attributes_of(gone).ok_or(Unwritable)?.into_iter().filter_map(|b| gone.get(b)).map(|a| format!("\n      {a}")).collect();
                let open = measure.find('>').ok_or(Unwritable)? + 1;
                measure.insert_str(open, &carried);
                let measure = renumbered(&part_ways(&measure, true, false).ok_or(Unwritable)?, -1);
                out.replace_range(next.clone(), &measure);
                if before.is_none() {
                    end = next.start;
                }
                out.replace_range(start..end, "");
            }
            None => {
                // The last one: its final barline goes to the new end.
                let before = before.ok_or(Only)?;
                let mut measure = part_ways(text.get(before.clone()).ok_or(Unwritable)?, false, true).ok_or(Unwritable)?;
                let bar = last_barline(gone).and_then(|r| gone.get(r)).filter(|b| b.contains("light-heavy"));
                if let Some(bar) = bar
                    && last_barline(&measure).is_none()
                {
                    let at = measure.rfind("</measure>").ok_or(Unwritable)?;
                    measure.insert_str(at, &format!("  {bar}\n    "));
                }
                out.replace_range(start..end, "");
                out.replace_range(before.clone(), &measure);
                continue;
            }
        }
        if let Some(before) = before {
            let measure = part_ways(text.get(before.clone()).ok_or(Unwritable)?, false, true).ok_or(Unwritable)?;
            out.replace_range(before.clone(), &measure);
        }
    }
    Ok(out)
}

/// The text with the first measure `count` beats long, as a pickup before the first full
/// one; 0 makes it a full measure again. Only a first measure without notes changes.
pub(crate) fn set_pickup(text: &str, count: u8) -> Option<String> {
    let mut out = text.to_string();
    for measures in measure_ranges(text)?.iter().rev() {
        let first = measures.first()?;
        let measure = text.get(first.clone())?;
        if measure.contains("<pitch") || measure.contains("<unpitched") {
            return None;
        }
        let (full, staves) = bar_at(text, measures, 0)?;
        let beat = beat_at(measure)?;
        let length = match u32::from(count) {
            0 => full,
            count => beat.checked_mul(count).filter(|l| *l < full)?,
        };
        let tag_end = measure.find('>')?;
        let was = measure.get(..tag_end)?.contains(" implicit=");
        let mut new = measure.to_string();
        let music = children(measure)?.into_iter().filter(|c| matches!(c.0.as_str(), "note" | "backup" | "forward"));
        let found: Vec<Range<usize>> = music.map(|c| c.1).collect();
        let at = found.first().map(|r| r.start)?;
        for range in found.iter().rev() {
            new.replace_range(range.clone(), "");
        }
        let mut rests = String::new();
        for staff in 1..=staves {
            if staff > 1 {
                rests.push_str(&format!("<backup><duration>{length}</duration></backup>\n      "));
            }
            rests.push_str(measure_rest(length, staff, staves).trim());
            rests.push_str("\n      ");
        }
        new.insert_str(at, rests.trim_end());
        // A pickup is measure 0, and the counting starts after it.
        let pickup = count > 0;
        if pickup != was {
            let shift = if pickup { -1 } else { 1 };
            new = renumbered(&new, shift);
            match pickup {
                true => new.insert_str(new.find('>')?, " implicit=\"yes\""),
                false => new = new.replacen(" implicit=\"yes\"", "", 1),
            }
            for range in measures.iter().skip(1).rev() {
                let later = renumbered(text.get(range.clone())?, shift);
                out.replace_range(range.clone(), &later);
            }
        }
        out.replace_range(first.clone(), &new);
    }
    Some(out)
}

/// The length of one beat of the meter the first measure states, in its divisions.
fn beat_at(measure: &str) -> Option<u32> {
    let (mut divisions, mut beat_type) = (1u32, 4u32);
    for block in attributes_of(measure)? {
        let root = Options::default().parse(measure.get(block)?.as_bytes()).ok()?;
        if let Some(d) = root.child_text("divisions") {
            divisions = d.trim().parse().ok()?;
        }
        if let Some(time) = root.child("time") {
            beat_type = time.child_text("beat-type")?.trim().parse().ok().filter(|t| *t > 0)?;
        }
    }
    let ticks = divisions.checked_mul(4)?;
    (ticks % beat_type == 0).then(|| ticks / beat_type)
}
