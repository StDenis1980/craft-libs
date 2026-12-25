//! Adding and removing measures at the end of a score.

use std::ops::Range;

use craft_xml::{Event, Options};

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
