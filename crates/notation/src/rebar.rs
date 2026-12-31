//! A new meter for measures that have notes: the music is counted again into measures of the
//! new length, and a note that crosses a new bar line is tied over it.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::measures::{measure_ranges, renumbered};
use crate::signs::{children, set_attribute};
use crate::xml::NoteXml;

/// The written values, longest first, as parts of a whole note.
const VALUES: [(&str, i64); 7] = [("whole", 1), ("half", 2), ("quarter", 4), ("eighth", 8), ("16th", 16), ("32nd", 32), ("64th", 64)];

/// A note, chord or rest of one voice, from the start of the passage.
struct Sound {
    at: i64,
    length: i64,
    notes: Vec<NoteXml>,
    rest: bool,
    /// Grace notes written before it.
    graces: Vec<NoteXml>,
}

#[derive(Default)]
struct Passage {
    /// By staff and voice.
    lines: BTreeMap<(u32, String), Vec<Sound>>,
    /// Signs, words, chord names and changes, with their time and staff.
    signs: Vec<(i64, u32, String)>,
    /// What opens the first measure.
    head: String,
    /// Bar lines that say something: their time, whether they open a measure, and the element.
    bars: Vec<(i64, bool, String)>,
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let rest = xml.split_once(&format!("<{name}>"))?.1;
    Some(rest.split_once(&format!("</{name}>"))?.0.trim())
}

fn number(xml: &str, name: &str) -> Option<i64> {
    tag(xml, name)?.parse().ok()
}

fn length_of(xml: &str) -> i64 {
    number(xml, "duration").unwrap_or(0).clamp(0, 1 << 40)
}

/// The `<offset>` that is a direct child of a mark (not the one inside its `<sound>`), and the
/// mark without it.
fn take_offset(xml: &str) -> (i64, String) {
    let Some(kids) = children(xml) else { return (0, xml.to_string()) };
    for (name, range) in kids {
        if name == "offset" {
            let shift =
                xml.get(range.clone()).and_then(|o| o.split_once('>')).and_then(|(_, r)| r.split_once('<')).and_then(|(n, _)| n.trim().parse().ok());
            if let (Some(shift), Some(before), Some(after)) = (shift, xml.get(..range.start), xml.get(range.end..)) {
                return (shift, format!("{before}{after}"));
            }
        }
    }
    (0, xml.to_string())
}

/// Reads the measures of one part; `full` is the length of each in divisions.
fn read(measures: &[&str], full: i64) -> Option<Passage> {
    let mut passage = Passage::default();
    let mut graces: Vec<NoteXml> = Vec::new();
    let mut start = 0;
    for (i, &measure) in measures.iter().enumerate() {
        let (mut cursor, mut last) = (0, 0);
        let mut line = None;
        for (name, range) in children(measure)? {
            let xml = measure.get(range)?;
            match name.as_str() {
                "backup" => cursor -= length_of(xml),
                "forward" => cursor += length_of(xml),
                "note" => {
                    let note = NoteXml::read(xml)?;
                    if note.has("grace") {
                        graces.push(note);
                        continue;
                    }
                    let length = length_of(xml);
                    let voice = tag(xml, "voice").unwrap_or("1").to_string();
                    let staff = number(xml, "staff").and_then(|s| u32::try_from(s).ok()).unwrap_or(1);
                    let chord = note.has("chord");
                    let key = (staff, voice);
                    if chord && line.as_ref() == Some(&key) {
                        passage.lines.get_mut(&key)?.last_mut()?.notes.push(note);
                        continue;
                    }
                    let at = start + cursor;
                    cursor += length;
                    last = last.max(cursor);
                    let rest = note.has("rest");
                    let sound = Sound { at, length, rest, notes: vec![note], graces: std::mem::take(&mut graces) };
                    passage.lines.entry(key.clone()).or_default().push(sound);
                    line = Some(key);
                }
                "direction" | "harmony" | "attributes" | "sound" | "figured-bass" => {
                    let staff = number(xml, "staff").and_then(|s| u32::try_from(s).ok()).unwrap_or(1);
                    if i == 0 && cursor == 0 && name == "attributes" && passage.head.is_empty() {
                        passage.head = xml.to_string();
                    } else {
                        // The `<offset>` of a mark is folded into its time, so it may sit
                        // before the start of the new measure it falls into.
                        let (shift, xml) = take_offset(xml);
                        passage.signs.push(((start + cursor + shift).max(0), staff, xml));
                    }
                }
                // Where lines and pages broke is decided anew.
                "print" => {}
                "barline" => {
                    let left = xml.contains("location=\"left\"") || xml.contains("location='left'");
                    if !left && xml.contains("location=\"middle\"") {
                        return None;
                    }
                    passage.bars.push((if left { start } else { start + full }, left, xml.to_string()));
                }
                _ => return None,
            }
        }
        if last > full || !graces.is_empty() {
            return None;
        }
        start += full;
    }
    Some(passage)
}

/// Written values (with dots) that fill `length` from `from` in a measure.
fn pieces(mut from: i64, mut length: i64, whole: i64) -> Option<Vec<(i64, &'static str, u8)>> {
    let mut found = Vec::new();
    while length > 0 {
        let fitting = VALUES.iter().find_map(|&(name, part)| {
            let base = whole / part;
            if base == 0 || whole % part != 0 || base > length || from % base != 0 {
                return None;
            }
            let dotted = base + base / 2;
            if base % 2 == 0 && dotted <= length && from % (2 * base) == 0 { Some((dotted, name, 1)) } else { Some((base, name, 0)) }
        });
        // Off the beat, the longest value that fits.
        let fitting = fitting
            .or_else(|| VALUES.iter().find(|v| whole % v.1 == 0 && whole / v.1 > 0 && whole / v.1 <= length).map(|v| (whole / v.1, v.0, 0)))?;
        found.push(fitting);
        from += fitting.0;
        length -= fitting.0;
        if found.len() > 64 {
            return None;
        }
    }
    Some(found)
}

/// Cuts a sound at the bar lines into notes tied to each other: (measure, position, notes).
fn cut(sound: &Sound, full: i64, whole: i64) -> Option<Vec<(i64, i64, Vec<NoteXml>)>> {
    let (mut measure, mut from) = (sound.at / full, sound.at % full);
    let notes = || sound.notes.iter().map(NoteXml::copy).collect::<Vec<_>>();
    // A rest written again takes the value that says its length in the new measures.
    let marked = sound.rest && !sound.notes.iter().any(|n| n.has("time-modification"));
    if !marked && from + sound.length <= full {
        return Some(vec![(measure, from, notes())]);
    }
    if sound.notes.iter().any(|n| n.has("time-modification")) {
        return None;
    }
    let mut spans = Vec::new();
    let mut left = sound.length;
    while left > 0 {
        let here = left.min(full - from);
        // A rest of a whole measure is written as one, whatever its length.
        let values = if marked && here == full { vec![(full, "whole", 0)] } else { pieces(from, here, whole)? };
        for (length, name, dots) in values {
            spans.push((measure, from, length, name, dots));
            from += length;
        }
        left -= here;
        measure += 1;
        from = 0;
    }
    let count = spans.len();
    let mut out = Vec::with_capacity(count);
    for (i, (measure, from, length, name, dots)) in spans.into_iter().enumerate() {
        let ticks = u64::try_from(length).ok()?;
        let cut = sound.notes.iter().map(|note| {
            let mut piece = if i == 0 { note.copy() } else { note.continuation() };
            // What says where the sound ends goes to its last piece.
            if i == 0 && count > 1 {
                piece.take_ends();
            } else if i > 0 && i + 1 == count {
                for mark in note.copy().take_ends() {
                    piece.notate(mark);
                }
            }
            piece.set_length(ticks, name, dots);
            if marked && length == full {
                piece.drop_all(&["type", "dot"]);
                piece.whole_measure();
            } else if marked {
                piece.plain_rest();
            }
            piece.drop_all(&["beam"]);
            if !sound.rest {
                let goes_on = note.ties("start");
                if i == 0 {
                    if goes_on {
                        piece.untie("start");
                    }
                    piece.tie("start");
                } else {
                    piece.tie("stop");
                    if i + 1 < count || goes_on {
                        piece.tie("start");
                    }
                }
            }
            piece
        });
        out.push((measure, from, cut.collect()));
    }
    Some(out)
}

fn rests(from: i64, to: i64, staff: u32, voice: &str, staves: u32, whole: i64) -> Option<String> {
    let staff = (staves > 1).then_some(u8::try_from(staff).ok()?);
    let mut out = String::new();
    for (length, name, dots) in pieces(from, to - from, whole)? {
        let mut rest = NoteXml::rest(u64::try_from(length).ok()?, name, voice, staff);
        rest.set_dots(dots);
        out.push_str(&format!("      {}\n", rest.render()));
    }
    Some(out)
}

/// The measures of one part counted again, without their `<measure>` tags.
fn write(passage: &Passage, count: i64, full: i64, whole: i64, staves: u32, tail: Option<i64>) -> Option<Vec<String>> {
    let mut bodies = vec![String::new(); usize::try_from(count).ok()?];
    let mut placed = BTreeSet::new();
    let mut written: BTreeSet<usize> = BTreeSet::new();
    for ((staff, voice), sounds) in &passage.lines {
        // Measure -> (position, length, text).
        let mut measures: BTreeMap<i64, Vec<(i64, i64, String)>> = BTreeMap::new();
        // Plain rests are written anew, but not one that holds a fermata.
        let kept = |s: &&Sound| !s.rest || s.notes.iter().any(|n| n.has("time-modification") || n.render().contains("<fermata"));
        for sound in sounds.iter().filter(kept) {
            let graces: String = sound.graces.iter().map(|n| format!("      {}\n", n.render())).collect();
            for (i, (measure, from, notes)) in cut(sound, full, whole)?.into_iter().enumerate() {
                let length = notes.first().map_or(0, |n| length_of(&n.render()));
                let mut text = if i == 0 { graces.clone() } else { String::new() };
                for note in &notes {
                    text.push_str(&format!("      {}\n", note.render()));
                }
                measures.entry(measure).or_default().push((from, length, text));
            }
        }
        let first_of_staff = passage.lines.keys().find(|k| k.0 == *staff).is_some_and(|k| k.1 == *voice);
        for (index, body) in bodies.iter_mut().enumerate() {
            let m = i64::try_from(index).ok()?;
            let sounds = measures.remove(&m).unwrap_or_default();
            if sounds.is_empty() && !first_of_staff {
                continue;
            }
            let mut text = String::new();
            // A last measure that is left short stays as long as the music in it.
            let len = match tail {
                Some(tail) if m + 1 == count => tail,
                _ => full,
            };
            // The signs of this staff that stand in this measure, before what sounds then.
            let mut signs = |until: i64, text: &mut String| {
                for (i, (at, _, xml)) in passage.signs.iter().enumerate().filter(|(_, s)| s.1 == *staff) {
                    if *at >= m * full && *at < (m + 1) * full && *at - m * full <= until && placed.insert(i) {
                        text.push_str(&format!("      {xml}\n"));
                    }
                }
            };
            if sounds.is_empty() && len != full {
                signs(full, &mut text);
                text.push_str(&rests(0, len, *staff, voice, staves, whole)?);
            } else if sounds.is_empty() {
                signs(full, &mut text);
                let mut rest = NoteXml::rest(u64::try_from(full).ok()?, "whole", voice, (staves > 1).then_some(u8::try_from(*staff).ok()?));
                rest.drop_all(&["type"]);
                rest.whole_measure();
                text.push_str(&format!("      {}\n", rest.render()));
            } else {
                let mut cursor = 0;
                for (from, length, notes) in sounds {
                    if from < cursor {
                        return None;
                    }
                    signs(from, &mut text);
                    text.push_str(&rests(cursor, from, *staff, voice, staves, whole)?);
                    text.push_str(&notes);
                    cursor = from + length;
                }
                signs(full, &mut text);
                text.push_str(&rests(cursor, len, *staff, voice, staves, whole)?);
            }
            if !written.insert(index) {
                body.push_str(&format!("      <backup><duration>{len}</duration></backup>\n"));
            }
            body.push_str(&text);
        }
    }
    // Signs of a staff without music of its own go at the start of their measure.
    for (i, (at, _, xml)) in passage.signs.iter().enumerate() {
        if !placed.contains(&i) {
            let body = bodies.get_mut(usize::try_from(at / full).ok()?.min(usize::try_from(count).ok()?.checked_sub(1)?))?;
            body.insert_str(0, &format!("      {xml}\n"));
        }
    }
    Some(bodies)
}

/// How long the music of a measure is, in divisions.
fn filled(measure: &str) -> Option<i64> {
    let (mut cursor, mut end) = (0i64, 0);
    for (name, range) in children(measure)? {
        let xml = measure.get(range)?;
        let moves = match name.as_str() {
            "backup" => -length_of(xml),
            "forward" => length_of(xml),
            "note" => {
                let note = NoteXml::read(xml)?;
                if note.has("grace") || note.has("chord") { 0 } else { length_of(xml) }
            }
            _ => 0,
        };
        cursor = cursor.saturating_add(moves);
        end = end.max(cursor);
    }
    Some(end)
}

/// The divisions, staves and meter that measure `index` is read by.
fn in_force(text: &str, measures: &[Range<usize>], index: usize) -> Option<(i64, i64, (i64, i64))> {
    let (mut divisions, mut staves, mut old) = (1, 1, (4, 4));
    for range in measures.iter().take(index + 1) {
        let measure = text.get(range.clone())?;
        divisions = number(measure, "divisions").unwrap_or(divisions);
        staves = number(measure, "staves").unwrap_or(staves);
        if let (Some(beats), Some(unit)) = (tag(measure, "beats"), number(measure, "beat-type")) {
            old = (beats.split('+').try_fold(0i64, |sum, b| sum.checked_add(b.trim().parse().ok()?))?, unit);
        }
    }
    Some((divisions, staves, old))
}

/// What to do with music left over after the last whole new measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Remainder {
    /// Rests fill the last measure (the way a meter change in the panel always did).
    Pad,
    /// The last measure stays as short as its music.
    Short,
    /// Stop, unless the music already ended short before.
    Block,
}

/// How a passage is counted again.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Count {
    /// The last measure of the passage; the next change of meter when `None`.
    pub to: Option<usize>,
    pub remainder: Remainder,
    /// Refuse what the panel's change of meter used to pad: short or overfull measures.
    pub strict: bool,
    /// The measures hold the music of their meter times this (`times`, `per`): it was made
    /// longer or shorter before they are counted again.
    pub scale: (i64, i64),
}

/// Why a part could not be counted again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fail {
    /// Something in it cannot be moved (a tuplet over a new bar line, a repeat where no bar
    /// line would be, a sign this does not know...).
    Unmovable(usize),
    /// A measure holds more than its meter.
    Overfull(usize),
    /// A measure before the last one holds less than its meter.
    Incomplete(usize),
    /// Music is left over: this much of a whole note, as num/den, after the last whole measure.
    Remainder(u64, u64),
}

/// What counting again did.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Done {
    /// How many measures the passage grew by (less than 0: shrank).
    pub grew: i64,
    /// The last measure was left shorter than the meter.
    pub short: bool,
    /// Rests were added to fill the last measure.
    pub padded: bool,
}

/// That no measure holds more than its meter, and none but the last holds less.
fn check_whole(inner: &[&str], old_full: i64, first: usize, why: &mut Option<Fail>) -> Option<()> {
    for (j, measure) in inner.iter().enumerate() {
        let here = filled(measure)?;
        if here > old_full {
            *why = Some(Fail::Overfull(first + j));
            return None;
        }
        if here < old_full && j + 1 < inner.len() {
            *why = Some(Fail::Incomplete(first + j));
            return None;
        }
    }
    Some(())
}

/// Whether the last measure stays short, given `left` divisions over after the whole ones.
fn keeps_short(left: i64, whole: i64, remainder: Remainder, was_short: bool, why: &mut Option<Fail>) -> Option<bool> {
    if left == 0 {
        return Some(false);
    }
    match remainder {
        Remainder::Pad => Some(false),
        Remainder::Short => Some(true),
        Remainder::Block if was_short => Some(true),
        Remainder::Block => {
            let t = crate::Time::new(u64::try_from(left).ok()?, u64::try_from(whole).ok()?)?;
            *why = Some(Fail::Remainder(t.num(), t.den()));
            None
        }
    }
}

/// Puts the bar lines that say something where they now are.
fn place_bars(bodies: &mut [String], passage: &Passage, full: i64, padded: i64, count: i64) -> Option<()> {
    for (at, left, xml) in &passage.bars {
        // A repeat or a double bar stays only where a bar line still is; the one that
        // closes the passage moves to its new end.
        let measure = if *left {
            if at % full != 0 {
                return None;
            }
            at / full
        } else if *at == padded {
            count - 1
        } else {
            if at % full != 0 {
                return None;
            }
            at / full - 1
        };
        let body = bodies.get_mut(usize::try_from(measure).ok()?)?;
        if *left {
            body.insert_str(0, &format!("      {xml}\n"));
        } else {
            body.push_str(&format!("      {xml}\n"));
        }
    }
    Some(())
}

/// Counts one part's measures again, patching `out`; `text` is what was read.
fn count_part(
    text: &str,
    out: &mut String,
    measures: &[Range<usize>],
    index: usize,
    (beats, beat_type): (u8, u8),
    how: Count,
    why: &mut Option<Fail>,
) -> Option<Done> {
    let time = format!("<time><beats>{beats}</beats><beat-type>{beat_type}</beat-type></time>");
    let (divisions, staves, old) = in_force(text, measures, index)?;
    let next = (index + 1..measures.len())
        .find(|&i| measures.get(i).and_then(|r| text.get(r.clone())).is_some_and(|m| m.contains("<time") && m.contains("<beats>")))
        .unwrap_or(measures.len());
    let end = how.to.map_or(next, |to| (to + 1).min(next));
    // What no real score says would overflow or divide by zero below.
    if !(1..=1 << 20).contains(&divisions) {
        return None;
    }
    let whole = divisions.checked_mul(4)?;
    let length = |beats: i64, unit: i64| {
        let real = (1..=1024).contains(&beats) && (1..=1024).contains(&unit);
        (real && beats * whole % unit == 0).then(|| beats * whole / unit).filter(|l| *l > 0)
    };
    let (old_full, full) = (length(old.0, old.1)?, length(i64::from(beats), i64::from(beat_type))?);
    let old_full = old_full.checked_mul(how.scale.0)?;
    let old_full = (old_full % how.scale.1 == 0).then_some(old_full / how.scale.1)?;
    // A pickup keeps its own length and takes the new signature. Not every file marks it:
    // a first measure of the piece that is not filled is one too.
    let opening = measures.get(index).and_then(|r| text.get(r.clone()))?;
    let pickup = opening.split('>').next().is_some_and(|t| t.contains("implicit=\"yes\""))
        || (index == 0 && end > 1 && filled(opening).is_some_and(|l| l > 0 && l < old_full));
    let first = if pickup { index + 1 } else { index };
    let taken: Vec<&Range<usize>> = measures.get(first..end)?.iter().collect();
    let inner: Vec<&str> = taken.iter().map(|r| text.get((*r).clone())).collect::<Option<_>>()?;
    // The same divisions all through, or the times do not add up.
    if inner.iter().skip(1).any(|m| m.contains("<divisions") || m.contains("implicit=\"yes\"")) || inner.is_empty() {
        return None;
    }
    let measures_in = i64::try_from(inner.len()).ok()?;
    // How long the music really is: the last measure may hold less than its meter.
    let padded = old_full.checked_mul(measures_in)?;
    let last_filled = filled(inner.last()?).filter(|l| *l > 0 && *l < old_full);
    let total = match (how.strict, last_filled) {
        (true, Some(last)) => padded - (old_full - last),
        _ => padded,
    };
    if how.strict {
        check_whole(&inner, old_full, first, why)?;
    }
    let count = (total + full - 1) / full;
    if !(1..=20_000).contains(&count) {
        return None;
    }
    let left = total % full;
    let short = keeps_short(left, whole, how.remainder, last_filled.is_some(), why)?;
    let passage = read(&inner, old_full)?;
    let tail = short.then_some(left);
    let mut bodies = write(&passage, count, full, whole, u32::try_from(staves).ok()?.clamp(1, 16), tail)?;
    let head = bodies.first_mut()?;
    head.insert_str(0, &format!("      {}\n", if passage.head.is_empty() { "<attributes></attributes>" } else { &passage.head }));
    place_bars(&mut bodies, &passage, full, padded, count)?;
    let number: i64 = inner.first()?.split("number=\"").nth(1)?.split('"').next()?.parse().unwrap_or(i64::try_from(first).ok()? + 1);
    let mut joined = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let mut measure = format!("<measure number=\"{}\">\n{body}    </measure>", number + i64::try_from(i).ok()?);
        if i == 0 && !pickup {
            measure = set_attribute(&measure, "time", &time)?;
        }
        joined.push(measure);
    }
    // The measures after keep their count.
    let shift = count - measures_in;
    for range in measures.get(end..)?.iter().rev() {
        out.replace_range(range.clone(), &renumbered(text.get(range.clone())?, shift));
    }
    let (from, to) = (taken.first()?.start, taken.last()?.end);
    out.replace_range(from..to, &joined.join("\n    "));
    if pickup {
        let range = measures.get(index)?;
        out.replace_range(range.clone(), &set_attribute(text.get(range.clone())?, "time", &time)?);
    }
    Some(Done { grew: shift, short, padded: !short && left != 0 })
}

/// The text with the measures from `index` up to the next change of meter counted in
/// `beats`/`beat_type`; `None` when something in them cannot be moved.
pub(crate) fn rebar(text: &str, index: usize, beats: u8, beat_type: u8) -> Option<String> {
    let how = Count { to: None, remainder: Remainder::Pad, strict: false, scale: (1, 1) };
    rebar_with(text, index, (beats, beat_type), how).ok().map(|(text, _)| text)
}

/// The same with the choices spelled out: what was done, or why not. All parts take the same
/// measures, so they all grow by the same count.
pub(crate) fn rebar_with(text: &str, index: usize, meter: (u8, u8), how: Count) -> Result<(String, Done), Fail> {
    let mut out = text.to_string();
    let mut done = Done::default();
    let parts = measure_ranges(text).ok_or(Fail::Unmovable(0))?;
    for (part, measures) in parts.iter().enumerate().rev() {
        let mut why = None;
        done = count_part(text, &mut out, measures, index, meter, how, &mut why).ok_or(why.unwrap_or(Fail::Unmovable(part)))?;
    }
    Ok((out, done))
}
