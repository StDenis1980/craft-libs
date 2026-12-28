//! Moving a score, or one of its parts, up or down, spelled as the new keys spell it.

use std::ops::Range;

use crate::measures::measure_ranges;

const STEPS: [char; 7] = ['C', 'D', 'E', 'F', 'G', 'A', 'B'];
/// Semitones of the natural steps above C.
const NATURAL: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];

/// An interval: how many steps of the staff, how many semitones, and how far the keys move
/// round the circle of fifths.
#[derive(Clone, Copy)]
pub(crate) struct Interval {
    steps: i32,
    semitones: i32,
    fifths: i32,
}

impl Interval {
    /// The spelling of `semitones` that keeps keys running from `low` to `high` fifths
    /// writable, with as few signs as can be.
    pub(crate) fn new(semitones: i32, low: i32, high: i32) -> Option<Self> {
        let near = (7 * semitones).rem_euclid(12);
        let fifths = [near, near - 12]
            .into_iter()
            .filter(|f| low + f >= -7 && high + f <= 7)
            .min_by_key(|f| ((low + f).abs().max((high + f).abs()), f.abs()))?;
        let octaves = (7 * fifths - semitones) / 12;
        Some(Self { steps: 4 * fifths - 7 * octaves, semitones, fifths })
    }

    /// The step, alteration and octave a note moves to.
    fn pitch(self, step: char, alter: i32, octave: i32) -> Option<(char, i32, i32)> {
        let index = i32::try_from(STEPS.iter().position(|s| *s == step)?).ok()?;
        let sounding = octave.checked_mul(12)? + natural(index)? + alter + self.semitones;
        let to = index + self.steps;
        let (to, octave) = (to.rem_euclid(7), octave + to.div_euclid(7));
        let alter = sounding - (octave * 12 + natural(to)?);
        ((-2..=2).contains(&alter) && (0..=9).contains(&octave)).then_some((*STEPS.get(usize::try_from(to).ok()?)?, alter, octave))
    }
}

fn natural(index: i32) -> Option<i32> {
    NATURAL.get(usize::try_from(index).ok()?).copied()
}

/// Where the text of the first `<tag>` is.
fn content(xml: &str, tag: &str) -> Option<Range<usize>> {
    let open = format!("<{tag}>");
    let from = xml.find(&open)? + open.len();
    Some(from..from + xml.get(from..)?.find(&format!("</{tag}>"))?)
}

fn read<T: std::str::FromStr>(xml: &str, tag: &str) -> Option<T> {
    xml.get(content(xml, tag)?)?.trim().parse().ok()
}

/// Every element `<tag …>…</tag>` of `xml` put through `change`.
pub(crate) fn each(xml: &str, tag: &str, change: impl Fn(&str) -> Option<String>) -> Option<String> {
    let (plain, attributed, close) = (format!("<{tag}>"), format!("<{tag} "), format!("</{tag}>"));
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(&plain).into_iter().chain(rest.find(&attributed)).min() {
        let end = rest.get(at..)?.find(&close)? + at + close.len();
        out.push_str(rest.get(..at)?);
        out.push_str(&change(rest.get(at..end)?)?);
        rest = rest.get(end..)?;
    }
    out.push_str(rest);
    Some(out)
}

/// The accidental sign that says `alter`.
fn sign(alter: i32) -> &'static str {
    match alter {
        -2 => "flat-flat",
        -1 => "flat",
        1 => "sharp",
        2 => "double-sharp",
        _ => "natural",
    }
}

/// `<root>` or `<bass>` of a chord symbol moved by the interval.
pub(crate) fn chord_note(element: &str, name: &str, by: Interval) -> Option<String> {
    let step = element.get(content(element, &format!("{name}-step"))?)?.trim().chars().next()?;
    let alter_tag = format!("{name}-alter");
    let (step, alter, _) = by.pitch(step, read(element, &alter_tag).unwrap_or(0), 4)?;
    let alter = if alter == 0 { String::new() } else { format!("<{name}-alter>{alter}</{name}-alter>") };
    Some(format!("<{name}><{name}-step>{step}</{name}-step>{alter}</{name}>"))
}

pub(crate) fn note(element: &str, by: Interval) -> Option<String> {
    // A fret and string say one pitch only.
    if element.contains("<fret>") {
        return None;
    }
    let Some(range) = content(element, "pitch") else { return Some(element.to_string()) };
    let pitch = element.get(range.clone())?;
    let step = pitch.get(content(pitch, "step")?)?.trim().chars().next()?;
    let alter = match content(pitch, "alter") {
        Some(_) => read(pitch, "alter")?,
        None => 0,
    };
    let (step, alter, octave) = by.pitch(step, alter, read(pitch, "octave")?)?;
    let mut out = element.to_string();
    let written = if alter == 0 { String::new() } else { format!("<alter>{alter}</alter>") };
    out.replace_range(range, &format!("<step>{step}</step>{written}<octave>{octave}</octave>"));
    // A sign that was written stays written, as what it now has to say.
    let out = each(&out, "accidental", |old| {
        let open = old.find('>')? + 1;
        Some(format!("{}{}</accidental>", old.get(..open)?, sign(alter)))
    })?;
    // The stems are laid out again from where the notes now are.
    each(&out, "stem", |_| Some(String::new()))
}

/// The text with every part, or only the part `only`, moved `semitones` up (or down).
pub(crate) fn transpose(text: &str, semitones: i8, only: Option<usize>) -> Option<String> {
    let mut out = text.to_string();
    let parts = measure_ranges(text)?;
    if only.is_some_and(|part| part >= parts.len()) {
        return None;
    }
    for (_, measures) in parts.iter().enumerate().rev().filter(|(part, _)| only.is_none_or(|o| o == *part)) {
        let keys: Vec<i32> = measures.iter().filter_map(|m| read(text.get(m.clone())?, "fifths")).collect();
        // A part that states no key is in C.
        let (low, high) = (keys.iter().min().copied().unwrap_or(0), keys.iter().max().copied().unwrap_or(0));
        let low_start = measures.first().and_then(|m| text.get(m.clone())).is_some_and(|m| m.contains("<fifths>"));
        let (low, high) = if low_start { (low, high) } else { (low.min(0), high.max(0)) };
        let by = Interval::new(i32::from(semitones), low, high)?;
        for (index, range) in measures.iter().enumerate().rev() {
            let measure = text.get(range.clone())?;
            if measure.contains("<key-step>") {
                return None;
            }
            let mut new = each(measure, "note", |n| note(n, by))?;
            new = each(&new, "root", |r| chord_note(r, "root", by))?;
            new = each(&new, "bass", |b| chord_note(b, "bass", by))?;
            new = each(&new, "key", |key| {
                let mut key = key.to_string();
                if let Some(range) = content(&key, "fifths") {
                    let fifths = read::<i32>(&key, "fifths")? + by.fifths;
                    key.replace_range(range, &fifths.to_string());
                }
                each(&key, "cancel", |_| Some(String::new()))
            })?;
            // A score that states no key gets one where the music starts.
            if index == 0 && !low_start && by.fifths != 0 {
                let block = content(&new, "attributes")?;
                let at = new.get(block.clone())?.find("</divisions>").map_or(block.start, |i| block.start + i + "</divisions>".len());
                new.insert_str(at, &format!("<key><fifths>{}</fifths></key>", by.fifths));
            }
            out.replace_range(range.clone(), &new);
        }
    }
    Some(out)
}
