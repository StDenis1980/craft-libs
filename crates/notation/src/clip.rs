//! The music of one measure, taken to be put in another. The signatures, barlines and layout of
//! the measure it goes to stay as they are.

use std::ops::Range;

use crate::measures::measure_ranges;
use crate::signs::children;

/// What makes up the music of a measure, as against how it is laid out.
const MUSIC: [&str; 5] = ["note", "backup", "forward", "direction", "harmony"];

/// A measure's music as it was copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    elements: Vec<String>,
    /// Quarter notes are this many duration units where it came from.
    divisions: u64,
    /// The time signature it was written in, and the staves of its part.
    pub(crate) meter: (u64, u64),
    pub(crate) staves: u8,
}

/// The divisions and time signature in force at the measure `index` of a part.
fn in_force(text: &str, measures: &[Range<usize>], index: usize) -> Option<(u64, (u64, u64))> {
    let (mut divisions, mut meter) = (1, (4, 4));
    for range in measures.get(..=index)? {
        let measure = text.get(range.clone())?;
        for (_, block) in children(measure)?.into_iter().filter(|c| c.0 == "attributes") {
            let block = measure.get(block)?;
            if let Some(d) = value(block, "divisions") {
                divisions = d.parse().ok().filter(|d| *d > 0)?;
            }
            if let (Some(beats), Some(unit)) = (value(block, "beats"), value(block, "beat-type")) {
                let beats = beats.split('+').map(|b| b.trim().parse::<u64>().ok()).sum::<Option<u64>>()?;
                meter = (beats, unit.parse().ok()?);
            }
        }
    }
    Some((divisions, meter))
}

/// The text between the tags of the first `<tag>` in `xml`.
fn value<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let rest = xml.split_once(&format!("<{tag}>"))?.1;
    Some(rest.split_once(&format!("</{tag}>"))?.0.trim())
}

/// Whether the element has a tag `<name … type="kind" …>`.
fn typed(xml: &str, name: &str, kind: &str) -> bool {
    xml.split(&format!("<{name} ")).skip(1).any(|rest| {
        let tag = rest.split('>').next().unwrap_or_default();
        tag.contains(&format!("type=\"{kind}\"")) || tag.contains(&format!("type='{kind}'"))
    })
}

/// Takes out every `<name … type="kind"/>`.
fn untag(xml: &mut String, name: &str, kind: &str) {
    let mut from = 0;
    while let Some(at) = xml.get(from..).and_then(|x| x.find(&format!("<{name} "))).map(|i| i + from) {
        let Some(end) = xml.get(at..).and_then(|x| x.find('>')).map(|i| at + i + 1) else { return };
        if xml.get(at..end).is_some_and(|tag| typed(tag, name, kind)) {
            xml.replace_range(at..end, "");
            from = at;
        } else {
            from = end;
        }
    }
}

/// Drops the ends of ties, slurs and hairpins whose other end is not among the elements.
fn close(elements: &mut [String]) {
    for (name, begin, end) in [("tie", "start", "stop"), ("tied", "start", "stop"), ("slur", "start", "stop")] {
        let has = |e: &String, kind| typed(e, name, kind);
        let firsts: Vec<bool> = (0..elements.len()).map(|i| elements.iter().take(i).any(|e| has(e, begin))).collect();
        let lasts: Vec<bool> = (0..elements.len()).map(|i| elements.iter().skip(i + 1).any(|e| has(e, end))).collect();
        for (i, element) in elements.iter_mut().enumerate() {
            if !firsts.get(i).copied().unwrap_or_default() {
                untag(element, name, end);
            }
            if !lasts.get(i).copied().unwrap_or_default() {
                untag(element, name, begin);
            }
        }
    }
    let wedge = |e: &String| e.contains("<wedge ");
    let paired = elements.iter().filter(|e| wedge(e)).count() % 2 == 0;
    let opens = elements.iter().find(|e| wedge(e)).is_none_or(|e| !typed(e, "wedge", "stop"));
    if !(paired && opens) {
        elements.iter_mut().filter(|e| wedge(e) && e.starts_with("<direction")).for_each(String::clear);
    }
}

pub(crate) fn copy(text: &str, part: usize, index: usize, staves: u8) -> Option<Clip> {
    let parts = measure_ranges(text)?;
    let measures = parts.get(part)?;
    let measure = text.get(measures.get(index)?.clone())?;
    let (divisions, meter) = in_force(text, measures, index)?;
    let mut elements: Vec<String> =
        children(measure)?.into_iter().filter(|c| MUSIC.contains(&c.0.as_str())).filter_map(|c| measure.get(c.1).map(str::to_string)).collect();
    close(&mut elements);
    elements.retain(|e| !e.is_empty());
    Some(Clip { elements, divisions, meter, staves })
}

/// Why a clip does not fit where it is to go.
pub(crate) enum PasteError {
    Meter,
    Staves,
    Unwritable,
}

/// The text with the music of the measure replaced by the clip's.
pub(crate) fn paste(text: &str, part: usize, index: usize, staves: u8, clip: &Clip) -> Result<String, PasteError> {
    use PasteError::{Meter, Staves, Unwritable};
    let parts = measure_ranges(text).ok_or(Unwritable)?;
    let measures = parts.get(part).ok_or(Unwritable)?;
    let range = measures.get(index).ok_or(Unwritable)?;
    let measure = text.get(range.clone()).ok_or(Unwritable)?;
    let (divisions, meter) = in_force(text, measures, index).ok_or(Unwritable)?;
    if meter != clip.meter {
        return Err(Meter);
    }
    if staves != clip.staves {
        return Err(Staves);
    }
    let mut elements = clip.elements.clone();
    for element in &mut elements {
        if let Some(old) = value(element, "duration").map(str::to_string) {
            // Both count the same quarter note, in units that may differ.
            let ticks = old.parse::<u64>().ok().and_then(|t| t.checked_mul(divisions)).ok_or(Unwritable)?;
            if ticks % clip.divisions != 0 {
                return Err(Unwritable);
            }
            *element = element.replacen(&format!("<duration>{old}</duration>"), &format!("<duration>{}</duration>", ticks / clip.divisions), 1);
        }
    }
    let found: Vec<Range<usize>> = children(measure).ok_or(Unwritable)?.into_iter().filter(|c| MUSIC.contains(&c.0.as_str())).map(|c| c.1).collect();
    // Where the blank before the first element starts, or the place for a first one.
    let lead = |start: usize| measure.get(..start).map_or(start, |b| b.trim_end().len());
    let at = match found.first() {
        Some(first) => lead(first.start),
        None => lead(measure.find("<barline").or_else(|| measure.rfind("</measure>")).ok_or(Unwritable)?),
    };
    let mut new = measure.to_string();
    for range in found.iter().rev() {
        new.replace_range(lead(range.start)..range.end, "");
    }
    let music: String = elements.iter().map(|e| format!("\n      {e}")).collect();
    new.insert_str(at, &music);
    let mut out = text.to_string();
    out.replace_range(range.clone(), &new);
    Ok(out)
}
