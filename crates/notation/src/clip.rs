//! The music of a run of measures, taken to be put over others. The signatures, barlines and
//! layout of the measures it goes to stay as they are.

use std::ops::Range;

use crate::measures::measure_ranges;
use crate::signs::children;

/// What makes up the music of a measure, as against how it is laid out.
const MUSIC: [&str; 5] = ["note", "backup", "forward", "direction", "harmony"];

/// Music as it was copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    measures: Vec<Bar>,
    staves: u8,
}

impl Clip {
    /// Music put together here: for each measure its elements, the duration units in a
    /// quarter note and the time signature they are written in.
    pub(crate) fn made(measures: Vec<(Vec<String>, u64, (u64, u64))>) -> Self {
        let measures = measures.into_iter().map(|(elements, divisions, meter)| Bar { elements, divisions, meter }).collect();
        Self { measures, staves: 1 }
    }

    /// How many measures it fills.
    pub fn measures(&self) -> usize {
        self.measures.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Bar {
    elements: Vec<String>,
    /// Quarter notes are this many duration units where it came from.
    divisions: u64,
    /// The time signature it was written in.
    meter: (u64, u64),
}

/// The divisions and time signature in force at the measure `index` of a part.
pub(crate) fn in_force(text: &str, measures: &[Range<usize>], index: usize) -> Option<(u64, (u64, u64))> {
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
pub(crate) fn close(elements: &mut [String], leading: bool, trailing: bool) {
    for (name, begin, end) in [("tie", "start", "stop"), ("tied", "start", "stop"), ("slur", "start", "stop")] {
        let has = |e: &String, kind| typed(e, name, kind);
        let firsts: Vec<bool> = (0..elements.len()).map(|i| elements.iter().take(i).any(|e| has(e, begin))).collect();
        let lasts: Vec<bool> = (0..elements.len()).map(|i| elements.iter().skip(i + 1).any(|e| has(e, end))).collect();
        for (i, element) in elements.iter_mut().enumerate() {
            if leading && !firsts.get(i).copied().unwrap_or_default() {
                untag(element, name, end);
            }
            if trailing && !lasts.get(i).copied().unwrap_or_default() {
                untag(element, name, begin);
            }
        }
    }
    let wedge = |e: &String| e.contains("<wedge ");
    let paired = elements.iter().filter(|e| wedge(e)).count() % 2 == 0;
    let opens = elements.iter().find(|e| wedge(e)).is_none_or(|e| !typed(e, "wedge", "stop"));
    if leading && trailing && !(paired && opens) {
        elements.iter_mut().filter(|e| wedge(e) && e.starts_with("<direction")).for_each(String::clear);
    }
}

pub(crate) fn copy(text: &str, part: usize, first: usize, last: usize, staves: u8) -> Option<Clip> {
    let parts = measure_ranges(text)?;
    let measures = parts.get(part)?;
    let mut bars = Vec::new();
    for index in first..=last {
        let measure = text.get(measures.get(index)?.clone())?;
        let (divisions, meter) = in_force(text, measures, index)?;
        let elements =
            children(measure)?.into_iter().filter(|c| MUSIC.contains(&c.0.as_str())).filter_map(|c| measure.get(c.1).map(str::to_string)).collect();
        bars.push(Bar { elements, divisions, meter });
    }
    // Ties and slurs across the barlines inside the copy are whole.
    let mut all: Vec<String> = bars.iter().flat_map(|b| b.elements.iter().cloned()).collect();
    close(&mut all, true, true);
    let mut all = all.into_iter();
    for bar in &mut bars {
        bar.elements = all.by_ref().take(bar.elements.len()).filter(|e| !e.is_empty()).collect();
    }
    (!bars.is_empty()).then_some(Clip { measures: bars, staves })
}

/// The measure without the ties and slurs that led to the measure before it (`leading`) or
/// after it (`trailing`), for when another measure comes between them.
pub(crate) fn part_ways(measure: &str, leading: bool, trailing: bool) -> Option<String> {
    let found: Vec<Range<usize>> = children(measure)?.into_iter().filter(|c| MUSIC.contains(&c.0.as_str())).map(|c| c.1).collect();
    let mut elements: Vec<String> = found.iter().map(|r| measure.get(r.clone()).map(str::to_string)).collect::<Option<_>>()?;
    close(&mut elements, leading, trailing);
    let mut out = measure.to_string();
    for (range, element) in found.into_iter().zip(elements).rev() {
        out.replace_range(range, &element);
    }
    Some(out)
}

/// Why a clip does not fit where it is to go.
pub(crate) enum PasteError {
    Meter,
    Staves,
    TooLong,
    Unwritable,
}

/// The text with the music of the measures from `first` on replaced by the clip's.
pub(crate) fn paste(text: &str, part: usize, first: usize, staves: u8, clip: &Clip) -> Result<String, PasteError> {
    use PasteError::{Staves, TooLong, Unwritable};
    let parts = measure_ranges(text).ok_or(Unwritable)?;
    let measures = parts.get(part).ok_or(Unwritable)?;
    if staves != clip.staves {
        return Err(Staves);
    }
    if first + clip.measures.len() > measures.len() {
        return Err(TooLong);
    }
    let mut out = text.to_string();
    // From the last one back, so that the places before stay where they are.
    for (index, bar) in clip.measures.iter().enumerate().rev() {
        let range = measures.get(first + index).ok_or(TooLong)?;
        let measure = text.get(range.clone()).ok_or(Unwritable)?;
        let new = fill(measure, in_force(text, measures, first + index).ok_or(Unwritable)?, bar)?;
        out.replace_range(range.clone(), &new);
    }
    Ok(out)
}

/// The measure with its music replaced by the bar's.
fn fill(measure: &str, (divisions, meter): (u64, (u64, u64)), bar: &Bar) -> Result<String, PasteError> {
    use PasteError::{Meter, Unwritable};
    if meter != bar.meter {
        return Err(Meter);
    }
    let mut elements = bar.elements.clone();
    for element in &mut elements {
        if let Some(old) = value(element, "duration").map(str::to_string) {
            // Both count the same quarter note, in units that may differ.
            let ticks = old.parse::<u64>().ok().and_then(|t| t.checked_mul(divisions)).ok_or(Unwritable)?;
            if ticks % bar.divisions != 0 {
                return Err(Unwritable);
            }
            *element = element.replacen(&format!("<duration>{old}</duration>"), &format!("<duration>{}</duration>", ticks / bar.divisions), 1);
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
    Ok(new)
}
