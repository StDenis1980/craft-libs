//! Beams for the measures an edit changed: eighths and shorter notes are joined by the beat,
//! as printed music has them.

use crate::model::{ChangeKind, Event, Measure, NoteValue, Part, Score};
use crate::time::Time;
use crate::xml;
use std::collections::BTreeMap;
use std::ops::Range;

/// Voice, staff, onset, length, written value, grace and rest of an event.
type Struck = (String, u8, Time, Time, Option<NoteValue>, bool, bool);

/// What the beams of one measure depend on.
#[derive(PartialEq)]
pub(super) struct Rhythm {
    meter: (Vec<u32>, u32),
    events: Vec<Struck>,
}

/// The rhythm of every measure, part by part.
pub(super) fn rhythms(score: &Score) -> Vec<Vec<Rhythm>> {
    score.parts.iter().map(part_rhythms).collect()
}

fn part_rhythms(part: &Part) -> Vec<Rhythm> {
    let mut meter = (vec![4], 4);
    let one = |e: &Event| (e.voice.clone(), e.staff, e.onset, e.duration, e.value, e.grace, e.notes.is_empty());
    part.measures
        .iter()
        .map(|measure| {
            for change in &measure.changes {
                if let ChangeKind::Meter { beats, beat_type } = &change.kind {
                    meter = (beats.clone(), *beat_type);
                }
            }
            Rhythm { meter: meter.clone(), events: measure.events.iter().map(one).collect() }
        })
        .collect()
}

/// The patches that beam every measure whose rhythm is not what it was `before`, in the
/// order of the text.
pub(super) fn rebeam(text: &str, score: &Score, before: &[Vec<Rhythm>]) -> Vec<(Range<usize>, String)> {
    let mut patches = Vec::new();
    for (p, part) in score.parts.iter().enumerate() {
        let now = part_rhythms(part);
        let old = before.get(p).map_or(&[][..], Vec::as_slice);
        // With measures put in or taken out, those alike at both ends have not changed.
        let front = now.iter().zip(old).take_while(|(a, b)| a == b).count();
        let back = now.iter().rev().zip(old.iter().rev()).take_while(|(a, b)| a == b).count();
        let changed: Vec<usize> = (0..now.len())
            .filter(|&m| if now.len() == old.len() { now.get(m) != old.get(m) } else { m >= front && m < now.len().saturating_sub(back) })
            .collect();
        if changed.is_empty() {
            continue;
        }
        let Some(mut notes) = xml::scan(text, p) else { continue };
        for m in changed {
            let (Some(measure), Some(rhythm), Some(notes)) = (part.measures.get(m), now.get(m), notes.get_mut(m)) else { continue };
            let beams = beams(measure, &rhythm.meter);
            let mut index = 0;
            for (e, event) in measure.events.iter().enumerate() {
                if let Some(note) = notes.get_mut(index) {
                    note.beam(beams.get(&e).map_or(&[][..], Vec::as_slice));
                }
                index += event.notes.len().max(1);
            }
            patches.extend(notes.iter().filter_map(|n| n.patch(text)));
        }
    }
    patches.sort_by_key(|p| (p.0.start, p.0.end));
    patches
}

/// How many beams a note of this value has.
fn level(value: Option<NoteValue>) -> u8 {
    match value {
        Some(NoteValue::Eighth) => 1,
        Some(NoteValue::N16) => 2,
        Some(NoteValue::N32) => 3,
        Some(NoteValue::N64) => 4,
        Some(NoteValue::N128) => 5,
        _ => 0,
    }
}

/// Where the beat groups of a measure end, in eighths of a whole note.
fn group_ends((beats, unit): &(Vec<u32>, u32)) -> Vec<u64> {
    let total: u64 = beats.iter().map(|b| u64::from(*b)).sum();
    let unit = u64::from((*unit).max(1));
    // In 128ths, so that every meter counts in whole numbers.
    let step = (128 / unit).max(1);
    let sizes: Vec<u64> = if beats.len() > 1 {
        beats.iter().map(|b| u64::from(*b) * step).collect()
    } else if unit >= 8 && total.is_multiple_of(3) {
        vec![3 * step; (total / 3).min(64) as usize]
    } else if unit >= 8 {
        let pairs = (total / 2).min(64);
        let mut sizes = vec![2 * step; pairs as usize];
        if !total.is_multiple_of(2) {
            match sizes.last_mut() {
                Some(last) => *last += step,
                None => sizes.push(step),
            }
        }
        sizes
    } else {
        // Quarter beats, also when the meter counts in halves.
        vec![32; (total * step / 32).min(64) as usize]
    };
    sizes.iter().scan(0, |end, size| (*end += size, Some(*end)).1).collect()
}

fn ticks(time: Time) -> u64 {
    time.num().saturating_mul(128) / time.den()
}

/// The beams of each event of the measure that gets any.
fn beams(measure: &Measure, meter: &(Vec<u32>, u32)) -> BTreeMap<usize, Vec<(u8, &'static str)>> {
    let ends = group_ends(meter);
    let full = ends.last().copied().unwrap_or(128);
    // A pickup counts its beats back from the bar line.
    let filled = measure.events.iter().map(|e| ticks(e.onset) + ticks(e.duration)).max().unwrap_or(0);
    let shift = if measure.implicit { full.saturating_sub(filled) } else { 0 };
    let mut lines: BTreeMap<(&str, u8), Vec<usize>> = BTreeMap::new();
    for (e, event) in measure.events.iter().enumerate().filter(|(_, e)| !e.grace) {
        lines.entry((event.voice.as_str(), event.staff)).or_default().push(e);
    }
    let mut found = BTreeMap::new();
    for line in lines.values_mut() {
        line.sort_by_key(|&e| measure.events.get(e).map(|e| ticks(e.onset)));
        let at = |e: usize| measure.events.get(e).map(|e| (ticks(e.onset) + shift, level(e.value), e.notes.is_empty()));
        // Plain eighths are joined over two beats: by half bars in common time, the whole bar
        // in two or three quarters.
        let span = match meter {
            (beats, 4) if beats[..] == [2] || beats[..] == [3] => Some(full),
            (beats, 4) if beats[..] == [4] => Some(64),
            (beats, 2) if beats[..] == [2] => Some(64),
            _ => None,
        };
        let plain = |from: u64, to: u64| {
            let inside: Vec<_> = line.iter().filter_map(|&e| at(e)).filter(|n| n.0 >= from && n.0 < to).collect();
            inside.len() as u64 == (to - from) / 16 && inside.iter().enumerate().all(|(i, n)| n.0 == from + 16 * i as u64 && n.1 == 1 && !n.2)
        };
        let group = |onset: u64| {
            if let Some(span) = span {
                let from = onset / span * span;
                if plain(from, from + span) {
                    return from;
                }
            }
            ends.iter().rev().find(|&&end| end <= onset).copied().unwrap_or(0)
        };
        let mut run: Vec<(usize, u8)> = Vec::new();
        let mut running = None;
        for &e in line.iter() {
            let Some((onset, level, rest)) = at(e) else { continue };
            let here = (level > 0 && !rest).then(|| group(onset));
            if here != running || here.is_none() {
                join(&run, &mut found);
                run.clear();
            }
            running = here;
            if here.is_some() {
                run.push((e, level));
            }
        }
        join(&run, &mut found);
    }
    found
}

/// The beams of one group of (event, level).
fn join(run: &[(usize, u8)], found: &mut BTreeMap<usize, Vec<(u8, &'static str)>>) {
    if run.len() < 2 {
        return;
    }
    let deepest = run.iter().map(|r| r.1).max().unwrap_or(0);
    for number in 1..=deepest {
        for (i, &(event, level)) in run.iter().enumerate() {
            if level < number {
                continue;
            }
            let joined = |j: Option<usize>| j.and_then(|j| run.get(j)).is_some_and(|r| r.1 >= number);
            let kind = match (joined(i.checked_sub(1)), joined(Some(i + 1))) {
                (false, true) => "begin",
                (true, true) => "continue",
                (true, false) => "end",
                (false, false) if i == 0 => "forward hook",
                (false, false) => "backward hook",
            };
            found.entry(event).or_default().push((number, kind));
        }
    }
}
