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

    /// The interval of `semitones` that moves keys by exactly `fifths` round the circle, or
    /// `None` if the two do not say the same distance.
    pub(crate) fn exact(semitones: i32, fifths: i32) -> Option<Self> {
        let spare = 7 * fifths - semitones;
        if spare.rem_euclid(12) != 0 {
            return None;
        }
        Some(Self { steps: 4 * fifths - 7 * (spare / 12), semitones, fifths })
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

/// Which way a move into another key goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    /// Whichever way is the shorter; up if both are a tritone.
    Nearest,
}

/// How far the music moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// By this many semitones, up (positive) or down; the new keys are spelled with the fewest signs.
    Semitones(i8),
    /// Into the key with `fifths` sharps (positive) or flats. The key it comes from is the one
    /// in force at the start of the passage in the part moved first, so the others move by
    /// the same interval.
    ToKey { fifths: i8, way: Way },
}

/// What to move: the whole score or one part, all of it or whole measures only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transposition {
    pub by: Move,
    pub part: Option<usize>,
    /// First and last measure, counted from 0; `None` is all of them. After a passage the key
    /// it left comes back.
    pub measures: Option<(usize, usize)>,
}

/// The key a measure says, if it says one.
fn declared(measure: &str) -> Option<i32> {
    let key = measure.get(content(measure, "key")?)?;
    read(key, "fifths")
}

/// The semitones that take `from` to `to` (keys in fifths) the way `way` says.
fn distance(from: i32, to: i32, way: Way) -> i32 {
    let up = (7 * (to - from)).rem_euclid(12);
    let down = if up == 0 { 0 } else { up - 12 };
    match way {
        Way::Up => up,
        Way::Down => down,
        Way::Nearest if up <= 6 => up,
        Way::Nearest => down,
    }
}

/// The text with every part, or only the part `only`, moved `semitones` up (or down).
pub(crate) fn transpose(text: &str, semitones: i8, only: Option<usize>) -> Option<String> {
    run(text, &Transposition { by: Move::Semitones(semitones), part: only, measures: None })
}

/// The text moved as `what` says; `None` if it cannot be written.
pub(crate) fn run(text: &str, what: &Transposition) -> Option<String> {
    let mut out = text.to_string();
    let parts = measure_ranges(text)?;
    let only = what.part;
    if only.is_some_and(|part| part >= parts.len()) {
        return None;
    }
    let chosen = || parts.iter().enumerate().filter(|(part, _)| only.is_none_or(|o| o == *part));
    let bounds = |measures: &[Range<usize>]| -> Option<(usize, usize)> {
        let (first, last) = what.measures.unwrap_or((0, measures.len().checked_sub(1)?));
        (first <= last && last < measures.len()).then_some((first, last))
    };
    // The key in force at measure `at` of a part: the last one said up to there.
    let key_at = |measures: &[Range<usize>], at: usize| -> i32 {
        measures.iter().take(at + 1).filter_map(|m| declared(text.get(m.clone())?)).next_back().unwrap_or(0)
    };
    // One interval for every part, if a key is asked for.
    let fixed = match what.by {
        Move::Semitones(_) => None,
        Move::ToKey { fifths, way } => {
            let (_, measures) = chosen().next()?;
            let (first, _) = bounds(measures)?;
            let from = key_at(measures, first);
            let delta = i32::from(fifths) - from;
            Some(Interval::exact(distance(from, i32::from(fifths), way), delta)?)
        }
    };
    if fixed.is_some_and(|by| by.fifths == 0 && by.semitones == 0) {
        return Some(out);
    }
    for (_, measures) in chosen().collect::<Vec<_>>().into_iter().rev() {
        let (first, last) = bounds(measures)?;
        let before = key_at(measures, first);
        let keys = measures.iter().take(last + 1).skip(first).filter_map(|m| declared(text.get(m.clone())?));
        let (low, high) = keys.fold((before, before), |(low, high), key| (low.min(key), high.max(key)));
        let by = match (fixed, what.by) {
            (Some(by), _) => by,
            (None, Move::Semitones(n)) => Interval::new(i32::from(n), low, high)?,
            (None, Move::ToKey { .. }) => return None,
        };
        if low + by.fifths < -7 || high + by.fifths > 7 {
            return None;
        }
        // What the key was at the end of the passage, to put it back where the music goes on.
        let after = key_at(measures, last);
        let restore = (what.measures.is_some() && by.fifths != 0).then_some(last + 1).filter(|at| *at < measures.len());
        let upto = restore.unwrap_or(last);
        for (index, range) in measures.iter().enumerate().take(upto + 1).skip(first).rev() {
            let measure = text.get(range.clone())?;
            if measure.contains("<key-step>") {
                return None;
            }
            let mut new = if Some(index) == restore {
                measure.to_string()
            } else {
                let mut new = each(measure, "note", |n| note(n, by))?;
                new = each(&new, "root", |r| chord_note(r, "root", by))?;
                new = each(&new, "bass", |b| chord_note(b, "bass", by))?;
                each(&new, "key", |key| {
                    let mut key = key.to_string();
                    if let Some(range) = content(&key, "fifths") {
                        let fifths = read::<i32>(&key, "fifths")? + by.fifths;
                        key.replace_range(range, &fifths.to_string());
                    }
                    each(&key, "cancel", |_| Some(String::new()))
                })?
            };
            // Where the passage starts, or the music goes on after it, and no key is said,
            // one is said.
            let say = if Some(index) == restore {
                Some(after)
            } else if index == first && by.fifths != 0 {
                Some(before + by.fifths)
            } else {
                None
            };
            if let Some(fifths) = say.filter(|_| !new.contains("<key>") && !new.contains("<key ")) {
                put_key(&mut new, fifths)?;
            }
            out.replace_range(range.clone(), &new);
        }
    }
    Some(out)
}

/// Says the key at the head of the measure's attributes, which it adds if there are none.
fn put_key(measure: &mut String, fifths: i32) -> Option<()> {
    let key = format!("<key><fifths>{fifths}</fifths></key>");
    match content(measure, "attributes") {
        Some(block) => {
            let at = measure.get(block.clone())?.find("</divisions>").map_or(block.start, |i| block.start + i + "</divisions>".len());
            measure.insert_str(at, &key);
        }
        None => {
            let open = measure.find('>')? + 1;
            measure.insert_str(open, &format!("<attributes>{key}</attributes>"));
        }
    }
    Some(())
}
