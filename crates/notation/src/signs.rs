//! Key and time signatures and dynamics, written into the text of a score.

use std::ops::Range;

use craft_xml::{Event, Options};

use crate::measures::measure_ranges;
use crate::template::measure_rest;

/// Where the children of the element `xml` sit, with their names.
pub(crate) fn children(xml: &str) -> Option<Vec<(String, Range<usize>)>> {
    let mut events = Options::default().events(xml.as_bytes());
    let mut open = 0;
    let mut start = 0;
    let mut found = Vec::new();
    loop {
        let event = events.next().ok()?;
        let span = events.span();
        match event {
            None => return Some(found),
            Some(Event::Start { .. }) => {
                if open == 1 {
                    start = span.start;
                }
                open += 1;
            }
            Some(Event::End { name }) => {
                open -= 1;
                if open == 1 {
                    found.push((name, start..span.end));
                }
            }
            Some(_) => {}
        }
    }
}

/// The text between the tags of the first `<tag>` in `xml`.
fn value<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let rest = xml.split_once(&format!("<{tag}>"))?.1;
    Some(rest.split_once(&format!("</{tag}>"))?.0.trim())
}

fn number(xml: &str, tag: &str) -> Option<i64> {
    value(xml, tag)?.parse().ok()
}

/// The `<attributes>` at the start of a measure, before any of its music.
fn opening(measure: &str) -> Option<Option<Range<usize>>> {
    let children = children(measure)?;
    let mut before = children.iter().take_while(|c| !matches!(c.0.as_str(), "note" | "backup" | "forward"));
    Some(before.find(|c| c.0 == "attributes").map(|c| c.1.clone()))
}

/// Puts `element` (a `<key>` or a `<time>`) into the attributes that open a measure, in
/// place of the ones of its kind.
fn set_attribute(measure: &str, name: &str, element: &str) -> Option<String> {
    let mut out = measure.to_string();
    let Some(range) = opening(measure)? else {
        // A new block goes first, after any layout instruction.
        let first = children(measure)?.into_iter().find(|c| c.0 != "print").map(|c| c.1.start);
        let at = first.or_else(|| measure.rfind("</measure>"))?;
        out.insert_str(at, &format!("<attributes>{element}</attributes>\n      "));
        return Some(out);
    };
    let block = measure.get(range.clone())?;
    let mut new = block.to_string();
    let old: Vec<Range<usize>> = children(block)?.into_iter().filter(|c| c.0 == name).map(|c| c.1).collect();
    if let Some(first) = old.first() {
        for later in old.iter().skip(1).rev() {
            new.replace_range(later.clone(), "");
        }
        new.replace_range(first.clone(), element);
    } else {
        // The order is divisions, key, time, then the rest.
        let after: &[&str] = if name == "key" { &["footnote", "level", "divisions"] } else { &["footnote", "level", "divisions", "key"] };
        let next = children(block)?.into_iter().find(|c| !after.contains(&c.0.as_str())).map(|c| c.1.start);
        let at = next.or_else(|| block.rfind("</attributes>"))?;
        new.insert_str(at, element);
    }
    out.replace_range(range, &new);
    Some(out)
}

/// How far a part is written from how it sounds, in fifths, at measure `index`.
fn transposed(text: &str, measures: &[Range<usize>], index: usize) -> i64 {
    let upto = measures.iter().take(index + 1).rev();
    let found = upto.filter_map(|r| text.get(r.clone())).find_map(|m| value(m, "transpose"));
    found.map_or(0, |t| 7 * number(t, "chromatic").unwrap_or(0) - 12 * number(t, "diatonic").unwrap_or(0))
}

fn folded(mut fifths: i64) -> i64 {
    while fifths > 7 {
        fifths -= 12;
    }
    while fifths < -7 {
        fifths += 12;
    }
    fifths
}

/// The key from measure `index` on: `written` is what part `of` reads, and every other part
/// gets the same key as it reads it.
pub(crate) fn set_key(text: &str, index: usize, of: usize, written: i8) -> Option<String> {
    let parts = measure_ranges(text)?;
    let concert = i64::from(written) + transposed(text, parts.get(of)?, index);
    let mut out = text.to_string();
    for measures in parts.iter().rev() {
        let range = measures.get(index)?;
        let fifths = folded(concert - transposed(text, measures, index));
        let new = set_attribute(text.get(range.clone())?, "key", &format!("<key><fifths>{fifths}</fifths></key>"))?;
        out.replace_range(range.clone(), &new);
    }
    Some(out)
}

/// Why a meter could not be changed.
pub(crate) enum MeterError {
    /// A measure it would take in has notes.
    Notes,
    Unwritable,
}

/// The meter from measure `index` up to the next change of it. Only measures without notes
/// take a new meter: their rests are written again to the new length.
pub(crate) fn set_meter(text: &str, index: usize, beats: u8, beat_type: u8) -> Result<String, MeterError> {
    use MeterError::{Notes, Unwritable};
    if !(1..=32).contains(&beats) || ![1, 2, 4, 8, 16, 32].contains(&beat_type) {
        return Err(Unwritable);
    }
    let parts = measure_ranges(text).ok_or(Unwritable)?;
    let time = format!("<time><beats>{beats}</beats><beat-type>{beat_type}</beat-type></time>");
    let mut out = text.to_string();
    for measures in parts.iter().rev() {
        // The divisions and staves in force at each measure.
        let (mut divisions, mut staves) = (1, 1);
        let mut patches = Vec::new();
        for (i, range) in measures.iter().enumerate() {
            let measure = text.get(range.clone()).ok_or(Unwritable)?;
            divisions = number(measure, "divisions").unwrap_or(divisions);
            staves = number(measure, "staves").unwrap_or(staves);
            if i < index {
                continue;
            }
            if i > index && measure.contains("<time") && value(measure, "beats").is_some() {
                break;
            }
            if measure.contains("<pitch") || measure.contains("<unpitched") {
                return Err(Notes);
            }
            let ticks = i64::from(beats) * divisions * 4;
            if ticks % i64::from(beat_type) != 0 {
                return Err(Unwritable);
            }
            let length = u32::try_from(ticks / i64::from(beat_type)).map_err(|_| Unwritable)?;
            let mut new = if i == index { set_attribute(measure, "time", &time).ok_or(Unwritable)? } else { measure.to_string() };
            // A pickup keeps its own length.
            if !measure.split('>').next().is_some_and(|tag| tag.contains("implicit=\"yes\"")) {
                let staves = usize::try_from(staves).map_err(|_| Unwritable)?.clamp(1, 16);
                let music: Vec<Range<usize>> = children(&new)
                    .ok_or(Unwritable)?
                    .into_iter()
                    .filter(|c| matches!(c.0.as_str(), "note" | "backup" | "forward"))
                    .map(|c| c.1)
                    .collect();
                let mut rests = String::new();
                for staff in 1..=staves {
                    if staff > 1 {
                        rests.push_str(&format!("      <backup><duration>{length}</duration></backup>\n"));
                    }
                    rests.push_str(&measure_rest(length, staff, staves));
                }
                if let Some(first) = music.first() {
                    for later in music.iter().skip(1).rev() {
                        new.replace_range(later.clone(), "");
                    }
                    new.replace_range(first.clone(), rests.trim());
                }
            }
            patches.push((range.clone(), new));
        }
        if patches.is_empty() {
            return Err(Unwritable);
        }
        for (range, new) in patches.into_iter().rev() {
            out.replace_range(range, &new);
        }
    }
    Ok(out)
}

pub(crate) const DYNAMICS: [&str; 6] = ["pp", "p", "mp", "mf", "f", "ff"];

/// Writes the dynamic `mark` before the note that starts at `note` in the text, in place of
/// one already there; `None` takes it away. The same mark again takes it away too.
pub(crate) fn set_dynamic(text: &str, note: usize, staff: u8, mark: Option<&str>) -> Option<String> {
    let before = text.get(..note)?.trim_end();
    let standing = before.strip_suffix("</direction>").and_then(|b| {
        let start = b.rfind("<direction>").into_iter().chain(b.rfind("<direction ")).max()?;
        let found = b.get(start..)?;
        (found.contains("<dynamics") && !found.contains("</direction>")).then_some(start..before.len())
    });
    let mut out = text.to_string();
    let mark = mark.filter(|m| DYNAMICS.contains(m));
    match standing {
        Some(range) => {
            let direction = text.get(range.clone())?;
            let same = mark.is_some_and(|m| direction.contains(&format!("<{m}/>")));
            out.replace_range(range, &remark(direction, mark.filter(|_| !same))?);
        }
        None => {
            if let Some(m) = mark {
                let new = format!(
                    "<direction placement=\"below\"><direction-type><dynamics><{m}/></dynamics></direction-type><staff>{staff}</staff></direction>"
                );
                out.insert_str(note, &format!("{new}\n      "));
            }
        }
    }
    Some(out)
}

/// The direction with its dynamic changed to `mark`, or without it: empty when it held
/// nothing else.
fn remark(direction: &str, mark: Option<&str>) -> Option<String> {
    let mut new = without_loudness(direction);
    let at = new.find("<dynamics")?;
    let open = new.get(at..)?.find('>')? + at + 1;
    let end = new.get(at..)?.find("</dynamics>").map_or(open, |i| at + i + "</dynamics>".len());
    if let Some(mark) = mark {
        let tag = new.get(at..open)?.trim_end_matches('>').trim_end_matches('/').to_string();
        new.replace_range(at..end, &format!("{tag}><{mark}/></dynamics>"));
        return Some(new);
    }
    new.replace_range(at..end, "");
    // A `direction-type` left empty goes, and a direction with none left goes whole.
    let new = new.replace("<direction-type></direction-type>", "");
    Some(if new.contains("<direction-type") { new } else { String::new() })
}

/// The direction without the playing loudness of the mark it had.
fn without_loudness(direction: &str) -> String {
    let mut out = direction.to_string();
    if let Some(sound) = out.find("<sound")
        && let Some(end) = out.get(sound..).and_then(|s| s.find('>')).map(|i| sound + i + 1)
        && let Some(at) = out.get(sound..end).and_then(|s| s.find(" dynamics=\"")).map(|i| sound + i)
        && let Some(close) = out.get(at + 11..end).and_then(|s| s.find('"')).map(|i| at + 11 + i + 1)
    {
        out.replace_range(at..close, "");
        out = out.replace("<sound/>", "");
    }
    out
}

/// Starts or ends a repeat at the measure `index` of every part, or takes it away if the first
/// part has it there.
pub(crate) fn toggle_repeat(text: &str, index: usize, forward: bool) -> Option<String> {
    let parts = measure_ranges(text)?;
    let (location, direction, style) = if forward { ("left", "forward", "heavy-light") } else { ("right", "backward", "light-heavy") };
    let repeat = |measure: &str| {
        let found = children(measure)?.into_iter().filter(|c| c.0 == "barline").find_map(|(_, range)| {
            let bar = measure.get(range.clone())?;
            children(bar)?.iter().any(|c| c.0 == "repeat").then_some(range)
        });
        // The one drawn on this side: its direction says which.
        Some(found.filter(|r| measure.get(r.clone()).is_some_and(|b| b.contains(direction))))
    };
    let there = repeat(text.get(parts.first()?.get(index)?.clone())?)?.is_some();
    let mut out = text.to_string();
    for measures in parts.iter().rev() {
        let range = measures.get(index)?;
        let mut measure = text.get(range.clone())?.to_string();
        let bar = children(&measure)?.into_iter().filter(|c| c.0 == "barline").map(|c| c.1).find(|r| {
            let tag = measure.get(r.clone()).and_then(|b| b.split('>').next()).unwrap_or_default();
            tag.contains(location) || (!forward && !tag.contains("location="))
        });
        match (bar, there) {
            (Some(bar), true) => {
                let new = without(measure.get(bar.clone())?, &["repeat", "bar-style"])?;
                // A barline with nothing left to say is not written.
                let empty = children(&new)?.is_empty();
                measure.replace_range(bar, if empty { "" } else { &new });
            }
            (None, true) => {}
            (Some(bar), false) => {
                let mut new = without(measure.get(bar.clone())?, &["repeat", "bar-style"])?;
                if new.ends_with("/>") {
                    new.truncate(new.len() - 2);
                    new.push_str("></barline>");
                }
                // The style comes first and the repeat last.
                let open = new.find('>')? + 1;
                new.insert_str(open, &format!("<bar-style>{style}</bar-style>"));
                let close = new.rfind("</barline>")?;
                new.insert_str(close, &format!("<repeat direction=\"{direction}\"/>"));
                measure.replace_range(bar, &new);
            }
            (None, false) => {
                let new = format!("<barline location=\"{location}\"><bar-style>{style}</bar-style><repeat direction=\"{direction}\"/></barline>");
                if forward {
                    // Before the music, after the layout instructions.
                    let first = children(&measure)?.into_iter().find(|c| c.0 != "print").map(|c| c.1.start);
                    let at = first.or_else(|| measure.rfind("</measure>"))?;
                    measure.insert_str(at, &format!("{new}\n      "));
                } else {
                    let at = measure.rfind("</measure>")?;
                    measure.insert_str(at, &format!("  {new}\n    "));
                }
            }
        }
        out.replace_range(range.clone(), &measure);
    }
    Some(out)
}

/// The element `xml` without its children of these names.
fn without(xml: &str, names: &[&str]) -> Option<String> {
    let mut out = xml.to_string();
    for (_, range) in children(xml)?.into_iter().rev().filter(|c| names.contains(&c.0.as_str())) {
        out.replace_range(range, "");
    }
    Some(out)
}

/// Words over a note, or the tempo mark there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Above {
    Words,
    Tempo,
}

/// Where the direction of that kind stands among those right before the note.
fn standing_above(text: &str, note: usize, kind: Above) -> Option<Range<usize>> {
    let mut end = text.get(..note)?.trim_end().len();
    loop {
        let before = text.get(..end)?.strip_suffix("</direction>")?;
        let start = before.rfind("<direction>").into_iter().chain(before.rfind("<direction ")).max()?;
        let found = before.get(start..)?;
        // An end tag inside means `start` belongs to an earlier direction.
        if found.contains("</direction>") {
            return None;
        }
        let tempo = found.contains("<metronome") || found.contains("font-weight=\"bold\"");
        let words = found.contains("<words") && !found.contains("placement=\"below\"");
        if match kind {
            Above::Tempo => tempo,
            Above::Words => words && !tempo,
        } {
            return Some(start..end);
        }
        end = before.get(..start)?.trim_end().len();
    }
}

/// The text of the elements `<tag …>text</tag>` in `xml`.
fn inside<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let rest = xml.split_once(&format!("<{tag}"))?.1;
    Some(rest.split_once('>')?.1.split_once(&format!("</{tag}>"))?.0)
}

fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The words or the tempo over the note, as they would be typed.
pub(crate) fn above(text: &str, note: usize, kind: Above) -> String {
    let Some(found) = standing_above(text, note, kind).and_then(|r| text.get(r)) else { return String::new() };
    let mut typed = inside(found, "words").map(unescaped).unwrap_or_default();
    if kind == Above::Tempo
        && let Some(beats) = inside(found, "per-minute")
    {
        typed = format!("{typed} {}", beats.trim()).trim().to_string();
    }
    typed
}

/// The `<direction>` for what was typed. A tempo is words, a number of quarter notes a
/// minute, or both: "Allegro 120".
fn above_xml(typed: &str, staff: u8, kind: Above) -> String {
    let (mut words, mut beats) = (typed, None);
    if kind == Above::Tempo {
        let (head, last) = typed.rsplit_once(' ').unwrap_or(("", typed));
        if let Some(number) = last.parse::<u16>().ok().filter(|n| (10..=600).contains(n)) {
            (words, beats) = (head.trim(), Some(number));
        }
    }
    let mut xml = String::from("<direction placement=\"above\">");
    if !words.is_empty() {
        let bold = if kind == Above::Tempo { " font-weight=\"bold\"" } else { "" };
        xml.push_str(&format!("<direction-type><words{bold}>{}</words></direction-type>", craft_xml::esc(words)));
    }
    if let Some(n) = beats {
        xml.push_str(&format!("<direction-type><metronome><beat-unit>quarter</beat-unit><per-minute>{n}</per-minute></metronome></direction-type>"));
    }
    xml.push_str(&format!("<staff>{staff}</staff>"));
    if let Some(n) = beats {
        xml.push_str(&format!("<sound tempo=\"{n}\"/>"));
    }
    xml.push_str("</direction>");
    xml
}

/// The text with `typed` over the note, in place of what stood there; nothing typed removes it.
pub(crate) fn set_above(text: &str, note: usize, staff: u8, typed: &str, kind: Above) -> Option<String> {
    let typed = typed.trim();
    let new = (!typed.is_empty()).then(|| above_xml(typed, staff, kind));
    let mut out = text.to_string();
    match (standing_above(text, note, kind), new) {
        (Some(range), Some(new)) => out.replace_range(range, &new),
        // And the blank that led on to what follows.
        (Some(range), None) => {
            let rest = text.get(range.end..)?;
            out.replace_range(range.start..range.end + rest.len() - rest.trim_start().len(), "");
        }
        (None, Some(new)) => out.insert_str(note, &format!("{new}\n      ")),
        (None, None) => {}
    }
    Some(out)
}
