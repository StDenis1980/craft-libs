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
pub(crate) fn set_attribute(measure: &str, name: &str, element: &str) -> Option<String> {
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
pub(crate) fn transposed(text: &str, measures: &[Range<usize>], index: usize) -> i64 {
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
            // A fermata on a rest is kept by counting the measures again, not by writing new rests.
            if measure.contains("<pitch") || measure.contains("<unpitched") || measure.contains("<fermata") {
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

/// Words over a note, the tempo mark or the rehearsal mark there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Above {
    Words,
    Tempo,
    Rehearsal,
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
            Above::Rehearsal => found.contains("<rehearsal"),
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
    let tag = if kind == Above::Rehearsal { "rehearsal" } else { "words" };
    let mut typed = inside(found, tag).map(unescaped).unwrap_or_default();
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
    if kind == Above::Rehearsal {
        xml.push_str(&format!("<direction-type><rehearsal>{}</rehearsal></direction-type>", craft_xml::esc(words)));
    } else if !words.is_empty() {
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

/// The clefs that can be put on a staff: sign and line.
pub const CLEFS: [(&str, u8); 4] = [("G", 2), ("F", 4), ("C", 3), ("C", 4)];

/// The staff a `<clef>` is for.
fn clef_staff(clef: &str) -> u8 {
    let tag = clef.split('>').next().unwrap_or_default();
    let number = tag.split_once(" number=").and_then(|(_, rest)| rest.get(1..)).and_then(|r| r.split(['"', '\'']).next());
    number.and_then(|n| n.parse().ok()).unwrap_or(1)
}

/// The clef in force on a staff at the start of measure `index` of a part.
pub(crate) fn clef_at(text: &str, part: usize, index: usize, staff: u8) -> Option<(String, u8)> {
    let measures = measure_ranges(text)?.into_iter().nth(part)?;
    let mut found = None;
    for (i, range) in measures.iter().take(index + 1).enumerate() {
        let measure = text.get(range.clone())?;
        for (name, range) in children(measure)? {
            // A change further into the measure looked at comes after its start.
            if i == index && name == "note" {
                break;
            }
            if name != "attributes" {
                continue;
            }
            let block = measure.get(range)?;
            for (name, range) in children(block)? {
                let clef = block.get(range)?;
                if name == "clef" && clef_staff(clef) == staff {
                    found = Some((value(clef, "sign")?.to_string(), value(clef, "line")?.parse().ok()?));
                }
            }
        }
    }
    found
}

/// The text with the clef of a staff from measure `index` of a part on. Notes keep their
/// pitches.
pub(crate) fn set_clef(text: &str, part: usize, index: usize, staff: u8, staves: u8, sign: &str, line: u8) -> Option<String> {
    let range = measure_ranges(text)?.into_iter().nth(part)?.into_iter().nth(index)?;
    let measure = text.get(range.clone())?;
    let number = if staves > 1 { format!(" number=\"{staff}\"") } else { String::new() };
    let clef = format!("<clef{number}><sign>{sign}</sign><line>{line}</line></clef>");
    let mut new = measure.to_string();
    match opening(measure)? {
        None => {
            let first = children(measure)?.into_iter().find(|c| c.0 != "print").map(|c| c.1.start);
            let at = first.or_else(|| measure.rfind("</measure>"))?;
            new.insert_str(at, &format!("<attributes>{clef}</attributes>\n      "));
        }
        Some(block_range) => {
            let block = measure.get(block_range.clone())?;
            let inside = children(block)?;
            let old = inside.iter().find(|c| c.0 == "clef" && block.get(c.1.clone()).is_some_and(|x| clef_staff(x) == staff));
            let mut edited = block.to_string();
            match old {
                Some(old) => edited.replace_range(old.1.clone(), &clef),
                None => {
                    const BEFORE: [&str; 8] = ["footnote", "level", "divisions", "key", "time", "staves", "part-symbol", "instruments"];
                    let next = inside.iter().find(|c| !BEFORE.contains(&c.0.as_str()) && c.0 != "clef").map(|c| c.1.start);
                    let at = next.or_else(|| block.rfind("</attributes>"))?;
                    edited.insert_str(at, &clef);
                }
            }
            new.replace_range(block_range, &edited);
        }
    }
    let mut out = text.to_string();
    out.replace_range(range, &new);
    Some(out)
}

/// Where the text of the first `<tag …>` is.
fn text_of(xml: &str, open: &str, close: &str) -> Option<Range<usize>> {
    let at = xml.find(open)?;
    let from = at + xml.get(at..)?.find('>')? + 1;
    Some(from..from + xml.get(from..)?.find(close)?)
}

/// The score with another title or composer (`composer`). The words printed on the first
/// page that were the old one change with it.
pub(crate) fn set_heading(text: &str, composer: bool, old: &str, new: &str) -> Option<String> {
    let new = craft_xml::esc(new.trim()).to_string();
    let mut out = text.to_string();
    let elements: &[(&str, &str)] = if composer {
        &[("<creator type=\"composer\"", "</creator>"), ("<creator type='composer'", "</creator>")]
    } else {
        &[("<work-title", "</work-title>"), ("<movement-title", "</movement-title>")]
    };
    let mut found = false;
    for (open, close) in elements {
        if let Some(range) = text_of(&out, open, close) {
            out.replace_range(range, &new);
            found = true;
        }
    }
    if !found && !new.is_empty() {
        // Before the first of what the format puts after it.
        let root = out.find("<score-partwise")?;
        let body = root + out.get(root..)?.find('>')? + 1;
        let first = |tags: &[&str]| tags.iter().filter_map(|t| out.find(t)).min();
        if composer {
            let creator = format!("<creator type=\"composer\">{new}</creator>");
            match text_of(&out, "<identification", "</identification>") {
                Some(range) => out.insert_str(range.start, &creator),
                None => {
                    let at = first(&["<defaults", "<credit", "<part-list"])?;
                    out.insert_str(at, &format!("<identification>{creator}</identification>\n  "));
                }
            }
        } else {
            match text_of(&out, "<work>", "</work>") {
                Some(range) => out.insert_str(range.end, &format!("<work-title>{new}</work-title>")),
                None => out.insert_str(body, &format!("\n  <work><work-title>{new}</work-title></work>")),
            }
        }
    }
    let old = old.trim();
    if !old.is_empty() {
        let mut from = 0;
        while let Some(range) = out.get(from..).and_then(|x| text_of(x, "<credit-words", "</credit-words>")) {
            let range = range.start + from..range.end + from;
            from = range.end;
            if out.get(range.clone()).is_some_and(|words| unescaped(words).trim() == old) {
                from = range.start + new.len();
                out.replace_range(range, &new);
            }
        }
    }
    Some(out)
}

/// Where the barline on the `left` or the right of the measure is written.
fn barline_at(measure: &str, left: bool) -> Option<Range<usize>> {
    children(measure)?.into_iter().filter(|c| c.0 == "barline").map(|c| c.1).find(|r| {
        let tag = measure.get(r.clone()).and_then(|b| b.split('>').next()).unwrap_or_default();
        if left { tag.contains("left") } else { tag.contains("right") || !tag.contains("location=") }
    })
}

/// Takes the ending off one side of the measure; a barline with nothing left goes with it.
fn take_ending(measure: &mut String, left: bool) -> Option<()> {
    let Some(bar) = barline_at(measure, left) else { return Some(()) };
    let new = without(measure.get(bar.clone())?, &["ending"])?;
    if new != measure.get(bar.clone())? {
        let empty = new.ends_with("/>") || children(&new)?.is_empty();
        measure.replace_range(bar, if empty { "" } else { &new });
    }
    Some(())
}

/// Writes an ending on one side of the measure.
fn put_ending(measure: &mut String, left: bool, ending: &str) -> Option<()> {
    take_ending(measure, left)?;
    match barline_at(measure, left) {
        Some(bar) => {
            let mut new = measure.get(bar.clone())?.to_string();
            if new.ends_with("/>") {
                new.truncate(new.len() - 2);
                new.push_str("></barline>");
            }
            // An ending stands before the repeat, which comes last.
            let at = new.find("<repeat").or_else(|| new.rfind("</barline>"))?;
            new.insert_str(at, ending);
            measure.replace_range(bar, &new);
        }
        None => {
            let location = if left { "left" } else { "right" };
            let new = format!("<barline location=\"{location}\">{ending}</barline>");
            if left {
                let first = children(measure)?.into_iter().find(|c| c.0 != "print").map(|c| c.1.start);
                let at = first.or_else(|| measure.rfind("</measure>"))?;
                measure.insert_str(at, &format!("{new}\n      "));
            } else {
                let at = measure.rfind("</measure>")?;
                measure.insert_str(at, &format!("  {new}\n    "));
            }
        }
    }
    Some(())
}

/// Makes measure `index` begin a new system (or page), or takes that away. Said in the
/// first part when it is added, taken from every part that says it.
pub(crate) fn toggle_break(text: &str, index: usize, page: bool) -> Option<String> {
    let attribute = if page { "new-page" } else { "new-system" };
    let asked = format!(" {attribute}=\"yes\"");
    let single = format!(" {attribute}='yes'");
    let parts = measure_ranges(text)?;
    let print_of = |measure: &str| children(measure)?.into_iter().find(|c| c.0 == "print").map(|c| c.1);
    let opening_tag = |print: &str| print.find('>').map(|end| print.get(..end).unwrap_or_default().to_owned());
    let mut out = text.to_string();
    let mut there = false;
    for measures in parts.iter().rev() {
        let range = measures.get(index)?;
        let measure = text.get(range.clone())?;
        let Some(print) = print_of(measure) else { continue };
        let block = measure.get(print.clone())?;
        let tag = opening_tag(block)?;
        if tag.contains(&asked) || tag.contains(&single) {
            there = true;
            let start = range.start + print.start;
            out.replace_range(start..start + tag.len(), &tag.replace(&asked, "").replace(&single, ""));
        }
    }
    if there {
        return Some(out);
    }
    let range = parts.first()?.get(index)?.clone();
    let mut measure = text.get(range.clone())?.to_string();
    match print_of(&measure) {
        Some(print) => {
            let at = print.start + "<print".len();
            // A "no" that stands there gives way.
            let block = measure.get(print.clone())?;
            let tag = opening_tag(block)?;
            let cleared = tag.replace(&format!(" {attribute}=\"no\""), "").replace(&format!(" {attribute}='no'"), "");
            measure.replace_range(print.start..print.start + tag.len(), &cleared);
            measure.insert_str(at, &asked);
        }
        None => {
            let first = children(&measure)?.first().map(|c| c.1.start);
            let at = first.or_else(|| measure.rfind("</measure>"))?;
            measure.insert_str(at, &format!("<print{asked}/>\n      "));
        }
    }
    out.replace_range(range, &measure);
    Some(out)
}

/// Ends measure `index` with a double bar line in every part, or takes it away. `None`
/// where a repeat stands: that line is already spoken for.
pub(crate) fn toggle_double_bar(text: &str, index: usize) -> Option<String> {
    let parts = measure_ranges(text)?;
    let right = |measure: &str| {
        children(measure)?.into_iter().filter(|c| c.0 == "barline").map(|c| c.1).find(|r| {
            let tag = measure.get(r.clone()).and_then(|b| b.split('>').next()).unwrap_or_default();
            !tag.contains("location=") || tag.contains("right")
        })
    };
    let top = text.get(parts.first()?.get(index)?.clone())?;
    let there = right(top).is_some_and(|r| top.get(r).is_some_and(|b| b.contains("light-light")));
    let mut out = text.to_string();
    for measures in parts.iter().rev() {
        let range = measures.get(index)?;
        let mut measure = text.get(range.clone())?.to_string();
        match right(&measure) {
            Some(bar) => {
                if measure.get(bar.clone())?.contains("<repeat") {
                    return None;
                }
                let mut new = without(measure.get(bar.clone())?, &["bar-style"])?;
                if !there {
                    if new.ends_with("/>") {
                        new.truncate(new.len() - 2);
                        new.push_str("></barline>");
                    }
                    let open = new.find('>')? + 1;
                    new.insert_str(open, "<bar-style>light-light</bar-style>");
                }
                let empty = children(&new)?.is_empty();
                measure.replace_range(bar, if empty { "" } else { &new });
            }
            None if !there => {
                let at = measure.rfind("</measure>")?;
                measure.insert_str(at, "  <barline location=\"right\"><bar-style>light-light</bar-style></barline>\n    ");
            }
            None => {}
        }
        out.replace_range(range.clone(), &measure);
    }
    Some(out)
}

/// Puts a segno or coda (`name`) over the start of measure `index`, on the top part where
/// every player's sheet takes it from, or takes it away.
pub(crate) fn toggle_sign(text: &str, index: usize, name: &str) -> Option<String> {
    let range = measure_ranges(text)?.into_iter().next()?.into_iter().nth(index)?;
    let mut measure = text.get(range.clone())?.to_string();
    let inside = children(&measure)?;
    let bare = format!("<{name}/>");
    let there: Vec<Range<usize>> = inside
        .iter()
        .filter(|c| c.0 == "direction" && measure.get(c.1.clone()).is_some_and(|d| d.contains(&bare) || d.contains(&format!("<{name} "))))
        .map(|c| c.1.clone())
        .collect();
    if there.is_empty() {
        let first = inside.iter().find(|c| !matches!(c.0.as_str(), "print" | "attributes" | "barline")).map(|c| c.1.start);
        let at = first.or_else(|| measure.rfind("</measure>"))?;
        measure.insert_str(at, &format!("<direction placement=\"above\"><direction-type>{bare}</direction-type></direction>\n      "));
    } else {
        for found in there.into_iter().rev() {
            measure.replace_range(found, "");
        }
    }
    let mut out = text.to_string();
    out.replace_range(range, &measure);
    Some(out)
}

/// The score laid out for a page of `width` by `height` millimetres with margins of `margin`,
/// with staves `staff` millimetres high. The rest of the file's defaults stay.
pub(crate) fn set_page(text: &str, width: f32, height: f32, margin: f32, staff: f32) -> Option<String> {
    // The file counts in tenths of the space between two staff lines; a staff is four spaces.
    let tenths = |mm: f32| mm / staff * 40.0;
    let scaling = format!("<scaling><millimeters>{staff:.3}</millimeters><tenths>40</tenths></scaling>");
    let m = tenths(margin);
    let layout = format!(
        "<page-layout><page-height>{:.2}</page-height><page-width>{:.2}</page-width><page-margins type=\"both\"><left-margin>{m:.2}</left-margin><right-margin>{m:.2}</right-margin><top-margin>{m:.2}</top-margin><bottom-margin>{m:.2}</bottom-margin></page-margins></page-layout>",
        tenths(height),
        tenths(width),
    );
    let root = text.find("<score-partwise").or_else(|| text.find("<score-timewise"))?;
    let mut out = text.to_string();
    match out.find("<defaults") {
        None => {
            let at = ["<credit", "<part-list"].iter().filter_map(|t| out.get(root..).and_then(|x| x.find(t))).min()? + root;
            out.insert_str(at, &format!("<defaults>{scaling}{layout}</defaults>\n  "));
        }
        Some(start) => {
            let rest = out.get(start..)?;
            let open = rest.find('>')? + 1;
            let end = if rest.get(..open)?.ends_with("/>") { open } else { rest.find("</defaults>")? + "</defaults>".len() };
            let block = rest.get(..end)?;
            let mut kept = String::new();
            if !block.ends_with("/>") {
                for (name, range) in children(block)? {
                    if name != "scaling" && name != "page-layout" {
                        kept.push_str(block.get(range)?);
                    }
                }
            }
            out.replace_range(start..start + end, &format!("<defaults>{scaling}{layout}{kept}</defaults>"));
        }
    }
    Some(out)
}

/// Where music can be added at the end of a measure (before its closing bar line), and how
/// far into the measure the file's cursor stands there, in the file's own count.
pub(crate) fn cursor(text: &str, part: usize, index: usize) -> Option<(usize, u64)> {
    let range = measure_ranges(text)?.into_iter().nth(part)?.into_iter().nth(index)?;
    let measure = text.get(range.clone())?;
    let mut at = 0u64;
    let mut end = measure.rfind("</measure>")?;
    for (name, child) in children(measure)? {
        let inside = measure.get(child.clone())?;
        let duration = || value(inside, "duration").and_then(|d| d.parse::<u64>().ok()).unwrap_or(0);
        match name.as_str() {
            "note" if !inside.contains("<chord") => at = at.saturating_add(duration()),
            "forward" => at = at.saturating_add(duration()),
            "backup" => at = at.saturating_sub(duration()),
            "barline" if !inside.contains("location=\"left\"") && !inside.contains("location='left'") => end = end.min(child.start),
            _ => {}
        }
    }
    Some((range.start + end, at))
}

/// Puts the ending `number` over the measures `first` to `last` of every part, or takes it
/// away if one of that number starts at `first`. Says which it did: true where it was put.
pub(crate) fn toggle_ending(text: &str, first: usize, last: usize, number: u8) -> Option<(String, bool)> {
    let parts = measure_ranges(text)?;
    let top = parts.first()?;
    let measure_at = |i: usize| top.get(i).and_then(|r| text.get(r.clone()));
    let ending_on = |i: usize, left: bool| {
        let measure = measure_at(i)?;
        barline_at(measure, left).and_then(|r| measure.get(r)).filter(|b| b.contains("<ending"))
    };
    measure_at(first)?;
    let there = ending_on(first, true).is_some_and(|b| b.contains(&format!("number=\"{number}\"")));
    // The ending that stands there closes at the first right barline that says so.
    let last = if there { (first..top.len()).find(|&i| ending_on(i, false).is_some()).unwrap_or(first) } else { last.max(first) };
    let kind = if number == 1 { "stop" } else { "discontinue" };
    let change = |measure: &mut String, left: bool| {
        if there {
            take_ending(measure, left)
        } else {
            let kind = if left { "start" } else { kind };
            put_ending(measure, left, &format!("<ending number=\"{number}\" type=\"{kind}\"/>"))
        }
    };
    let mut out = text.to_string();
    for measures in parts.iter().rev() {
        // The later measure first, so that the earlier one stays where it was.
        let sides: &[(usize, &[bool])] = if first == last { &[(first, &[false, true])] } else { &[(last, &[false]), (first, &[true])] };
        for &(index, lefts) in sides {
            let range = measures.get(index)?;
            let mut measure = text.get(range.clone())?.to_string();
            for &left in lefts {
                change(&mut measure, left)?;
            }
            out.replace_range(range.clone(), &measure);
        }
    }
    Some((out, !there))
}
