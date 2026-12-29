//! Chords of one part written out over several, one note each, and the reverse: several parts
//! gathered into the chords of one. Notes keep the pitch they sound.

use std::collections::HashMap;
use std::ops::Range;

use crate::EditError;
use crate::clip::{self, Clip};
use crate::measures::measure_ranges;
use crate::signs::{children, transposed};
use crate::transpose::{self, Interval};

/// What stands after the accidental in a `<note>`, in the order MusicXML has them.
const AFTER_ACCIDENTAL: [&str; 9] = ["time-modification", "stem", "notehead", "notehead-text", "staff", "beam", "notations", "lyric", "play"];

/// A chord or rest of a measure, or something else standing between them.
enum Item {
    /// The `<note>`s that sound together, in the order written.
    Chord(Vec<String>),
    Other(String, String),
}

/// A measure of one part, as far as moving its music elsewhere needs it.
struct Source {
    items: Vec<Item>,
    divisions: u64,
    meter: (u64, u64),
    /// The key it reads, and what it sounds above what it reads.
    fifths: i32,
    sounds: i64,
}

fn child<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    children(xml)?.into_iter().find(|c| c.0 == name).and_then(|c| xml.get(c.1))
}

fn value<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let rest = xml.split_once(&format!("<{tag}>"))?.1;
    Some(rest.split_once(&format!("</{tag}>"))?.0.trim())
}

fn read(text: &str, measures: &[Range<usize>], index: usize) -> Result<Source, EditError> {
    let missing = || EditError::NoNote;
    let measure = text.get(measures.get(index).ok_or_else(missing)?.clone()).ok_or_else(missing)?;
    let (divisions, meter) = clip::in_force(text, measures, index).ok_or(EditError::Unwritable)?;
    let fifths = measures.iter().take(index + 1).filter_map(|m| value(text.get(m.clone())?, "fifths")?.parse().ok()).next_back().unwrap_or(0);
    let mut items: Vec<Item> = Vec::new();
    let mut voice = None;
    for (name, range) in children(measure).ok_or(EditError::Unwritable)? {
        let element = measure.get(range).ok_or(EditError::Unwritable)?.to_string();
        match name.as_str() {
            "backup" | "forward" => return Err(EditError::ArrangeVoices(index + 1)),
            "note" => {
                if child(&element, "unpitched").is_some() {
                    return Err(EditError::Unpitched);
                }
                if element.contains("<fret>") {
                    return Err(EditError::Tablature);
                }
                let written = child(&element, "voice").map(str::to_string);
                if voice.get_or_insert(written.clone()) != &written {
                    return Err(EditError::ArrangeVoices(index + 1));
                }
                match (child(&element, "chord").is_some(), items.iter_mut().rev().find(|i| matches!(i, Item::Chord(_)))) {
                    (true, Some(Item::Chord(notes))) => notes.push(element),
                    _ => items.push(Item::Chord(vec![element])),
                }
            }
            "direction" | "harmony" => items.push(Item::Other(name, element)),
            _ => {}
        }
    }
    Ok(Source { items, divisions, meter, fifths, sounds: transposed(text, measures, index) })
}

/// How high a note is, to tell which of a chord is above which.
fn height(note: &str) -> i32 {
    let step = value(note, "step").and_then(|s| s.chars().next()).and_then(|s| "C D EF G A B".find(s)).unwrap_or(0);
    let number = |tag| value(note, tag).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
    number("octave") * 12 + i32::try_from(step).unwrap_or(0) + number("alter")
}

fn is_rest(note: &str) -> bool {
    child(note, "rest").is_some()
}

/// The note without the children `names`.
fn without(note: &str, names: &[&str]) -> Option<String> {
    let mut out = note.to_string();
    for (_, range) in children(note)?.into_iter().rev().filter(|c| names.contains(&c.0.as_str())) {
        let lead = note.get(..range.start)?.trim_end().len();
        out.replace_range(lead..range.end, "");
    }
    Some(out)
}

/// `added` put before the first child of `element` named in `before`, else at its end.
fn insert(element: &str, added: &str, before: &[&str]) -> Option<String> {
    let at = children(element)?.into_iter().find(|c| before.contains(&c.0.as_str())).map(|c| c.1.start);
    let at = at.or_else(|| element.rfind("</"))?;
    let mut out = element.to_string();
    out.insert_str(at, added);
    Some(out)
}

/// The note `chosen` of a chord as a note on its own: the slurs, marks, beams and words
/// written once on the chord's first note come with it.
fn alone(first: &str, chosen: &str) -> Option<String> {
    let mut out = without(chosen, &["chord"])?;
    if std::ptr::eq(first, chosen) {
        return Some(out);
    }
    out = without(&out, &["beam", "lyric"])?;
    let beams: String = children(first)?.into_iter().filter(|c| c.0 == "beam").filter_map(|c| first.get(c.1)).collect();
    out = insert(&out, &beams, &["notations", "lyric", "play"])?;
    if let Some(block) = child(first, "notations") {
        let inside: String = children(block)?.into_iter().filter(|c| c.0 != "tied").filter_map(|c| block.get(c.1)).collect();
        if !inside.is_empty() {
            out = match children(&out)?.into_iter().find(|c| c.0 == "notations") {
                Some((_, range)) => {
                    let mine = insert(out.get(range.clone())?, &inside, &[])?;
                    let mut whole = out.clone();
                    whole.replace_range(range, &mine);
                    whole
                }
                None => insert(&out, &format!("<notations>{inside}</notations>"), &["lyric", "play"])?,
            };
        }
    }
    let words: String = children(first)?.into_iter().filter(|c| c.0 == "lyric").filter_map(|c| first.get(c.1)).collect();
    insert(&out, &words, &["play"])
}

/// A note or chord symbol moved by what the part it goes to sounds differently.
fn moved(element: &str, name: &str, semitones: i64, fifths: i32) -> Result<String, EditError> {
    if semitones == 0 {
        return Ok(element.to_string());
    }
    let by = i32::try_from(semitones).ok().and_then(|s| Interval::new(s, fifths, fifths)).ok_or(EditError::Transpose)?;
    let out = match name {
        "note" => transpose::note(element, by),
        "harmony" => transpose::each(element, "root", |r| transpose::chord_note(r, "root", by))
            .and_then(|h| transpose::each(&h, "bass", |b| transpose::chord_note(b, "bass", by))),
        _ => Some(element.to_string()),
    };
    out.ok_or(EditError::Transpose)
}

fn pasted(text: &str, part: usize, first: usize, bars: Vec<(Vec<String>, u64, (u64, u64))>) -> Result<String, EditError> {
    let mut all: Vec<String> = bars.iter().flat_map(|b| b.0.iter().cloned()).collect();
    clip::close(&mut all, true, true);
    let mut all = all.into_iter();
    let bars = bars
        .into_iter()
        .map(|(elements, divisions, meter)| (all.by_ref().take(elements.len()).filter(|e| !e.is_empty()).collect(), divisions, meter))
        .collect();
    clip::paste(text, part, first, 1, &Clip::made(bars)).map_err(|e| match e {
        clip::PasteError::Meter => EditError::ClipMeter,
        clip::PasteError::Staves => EditError::ClipStaves,
        clip::PasteError::TooLong => EditError::ClipTooLong,
        clip::PasteError::Unwritable => EditError::Unwritable,
    })
}

pub(crate) fn spread(text: &str, from: usize, to: &[usize], first: usize, last: usize) -> Result<String, EditError> {
    let parts = measure_ranges(text).ok_or(EditError::Unwritable)?;
    let measures = parts.get(from).ok_or(EditError::NoNote)?;
    let sources = (first..=last).map(|i| read(text, measures, i)).collect::<Result<Vec<_>, _>>()?;
    let mut out = text.to_string();
    for (voice, part) in to.iter().enumerate() {
        let target = parts.get(*part).ok_or(EditError::NoNote)?;
        let mut bars = Vec::new();
        for (source, index) in sources.iter().zip(first..) {
            let semitones = source.sounds - transposed(text, target, index);
            let mut elements = Vec::new();
            for item in &source.items {
                match item {
                    // Chord symbols are read off one part.
                    Item::Other(name, element) if name != "harmony" || voice == 0 => elements.push(moved(element, name, semitones, source.fifths)?),
                    Item::Other(..) => {}
                    Item::Chord(notes) => {
                        let lead = notes.first().ok_or(EditError::NoNote)?;
                        let mut high: Vec<&String> = notes.iter().collect();
                        high.sort_by_key(|n| std::cmp::Reverse(height(n)));
                        let chosen = high.get(voice).or_else(|| high.last()).ok_or(EditError::NoNote)?;
                        let note = alone(lead, chosen).ok_or(EditError::Unwritable)?;
                        elements.push(moved(&note, "note", semitones, source.fifths)?);
                    }
                }
            }
            bars.push((elements, source.divisions, source.meter));
        }
        // Each paste moves what comes after it, so the next one reads the text as it now is.
        out = pasted(&out, *part, first, bars)?;
    }
    Ok(out)
}

/// The length of a chord or rest in quarter notes, as a fraction of `divisions`; none for a
/// grace note.
fn length(notes: &[String], divisions: u64) -> (u64, u64) {
    let ticks = notes.first().and_then(|n| value(n, "duration")).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let common = gcd(ticks, divisions).max(1);
    (ticks / common, divisions / common)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The note with its duration counted in units of which `divisions` make a quarter.
fn recounted(note: &str, was: u64, divisions: u64) -> Result<String, EditError> {
    let Some(old) = value(note, "duration") else { return Ok(note.to_string()) };
    let ticks = old.parse::<u64>().ok().and_then(|t| t.checked_mul(divisions)).filter(|t| t % was == 0).ok_or(EditError::Unwritable)?;
    Ok(note.replacen(&format!("<duration>{old}</duration>"), &format!("<duration>{}</duration>", ticks / was), 1))
}

pub(crate) fn combine(text: &str, from: &[usize], into: usize, first: usize, last: usize) -> Result<String, EditError> {
    let parts = measure_ranges(text).ok_or(EditError::Unwritable)?;
    let target = parts.get(into).ok_or(EditError::NoNote)?;
    let mut bars = Vec::new();
    for index in first..=last {
        let sources = from.iter().map(|part| read(text, parts.get(*part).ok_or(EditError::NoNote)?, index)).collect::<Result<Vec<_>, _>>()?;
        let (divisions, meter) = clip::in_force(text, target, index).ok_or(EditError::Unwritable)?;
        if sources.iter().any(|s| s.meter != meter) {
            return Err(EditError::ClipMeter);
        }
        // Units fine enough for every part.
        let divisions = sources.iter().try_fold(divisions, |all, s| (all / gcd(all, s.divisions).max(1)).checked_mul(s.divisions));
        let divisions = divisions.ok_or(EditError::Unwritable)?;
        let chords = |source: &Source| -> Vec<Vec<String>> {
            source.items.iter().filter_map(|i| if let Item::Chord(notes) = i { Some(notes.clone()) } else { None }).collect()
        };
        let playing: Vec<&Source> = sources.iter().filter(|s| chords(s).iter().flatten().any(|n| !is_rest(n))).collect();
        let Some(lead) = playing.first().copied().or_else(|| sources.first()) else { return Err(EditError::ArrangeParts) };
        let rhythm = |source: &Source| chords(source).iter().map(|c| length(c, source.divisions)).collect::<Vec<_>>();
        if playing.iter().any(|s| rhythm(s) != rhythm(lead)) {
            return Err(EditError::ArrangeRhythm(index + 1));
        }
        let voices: Vec<Vec<Vec<String>>> = playing.iter().map(|s| chords(s)).collect();
        let into_sounds = transposed(text, target, index);
        let mut elements = Vec::new();
        let mut number = 0;
        for item in &lead.items {
            let notes = match item {
                Item::Other(name, element) => {
                    elements.push(moved(element, name, lead.sounds - into_sounds, lead.fifths)?);
                    continue;
                }
                Item::Chord(notes) => notes,
            };
            let mut together: HashMap<i32, String> = HashMap::new();
            let mut main: Option<i32> = None;
            for (source, voice) in playing.iter().zip(&voices) {
                for note in voice.get(number).into_iter().flatten().filter(|n| !is_rest(n)) {
                    let note = moved(note, "note", source.sounds - into_sounds, source.fifths)?;
                    let note = recounted(&note, source.divisions, divisions)?;
                    let at = height(&note);
                    main.get_or_insert(at);
                    together.entry(at).or_insert(note);
                }
            }
            number += 1;
            // Everyone rests here.
            let Some(main) = main else {
                for rest in notes {
                    elements.push(recounted(rest, lead.divisions, divisions)?);
                }
                continue;
            };
            if let Some(note) = together.remove(&main) {
                elements.push(without(&note, &["chord"]).ok_or(EditError::Unwritable)?);
            }
            let mut others: Vec<(i32, String)> = together.into_iter().collect();
            others.sort_by_key(|o| std::cmp::Reverse(o.0));
            for (_, note) in others {
                let bare = without(&note, &["chord", "beam", "lyric"]).ok_or(EditError::Unwritable)?;
                let bare = only_ties(&bare).ok_or(EditError::Unwritable)?;
                elements.push(insert(&bare, "<chord/>", &["pitch", "duration", "tie", "voice", "type"]).ok_or(EditError::Unwritable)?);
            }
        }
        bars.push((elements, divisions, meter));
    }
    pasted(text, into, first, bars)
}

/// The note with no marks but its ties.
fn only_ties(note: &str) -> Option<String> {
    let Some((_, range)) = children(note)?.into_iter().find(|c| c.0 == "notations") else { return Some(note.to_string()) };
    let block = note.get(range.clone())?;
    let ties: String = children(block)?.into_iter().filter(|c| c.0 == "tied").filter_map(|c| block.get(c.1)).collect();
    let mut out = note.to_string();
    out.replace_range(range, &if ties.is_empty() { ties } else { format!("<notations>{ties}</notations>") });
    Some(out)
}

/// The measure with an accidental written on each of its notes (counted in file order) that
/// `signs` names.
pub(crate) fn sign_notes(measure: &str, signs: &HashMap<usize, &str>) -> Option<String> {
    let notes: Vec<Range<usize>> = children(measure)?.into_iter().filter(|c| c.0 == "note").map(|c| c.1).collect();
    let mut out = measure.to_string();
    for (index, range) in notes.into_iter().enumerate().rev() {
        let Some(name) = signs.get(&index) else { continue };
        let note = insert(measure.get(range.clone())?, &format!("<accidental>{name}</accidental>"), &AFTER_ACCIDENTAL)?;
        out.replace_range(range, &note);
    }
    Some(out)
}
