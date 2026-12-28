//! Horizontal spacing: where each moment of a measure sits, common to every staff.

use std::collections::BTreeMap;

use craft_notation::{ChangeKind, Event, Measure, Score, Time};

use crate::chord::chord_name;

/// Widths of one measure, in staff spaces.
#[derive(Clone, Debug, Default)]
pub struct Spacing {
    /// Onset to distance from the start of the note area, before justification.
    pub columns: BTreeMap<Time, f32>,
    pub notes: f32,
    /// Room for a key or meter change at the barline.
    pub lead: f32,
}

const LEFT_PAD: f32 = 1.2;

/// The sharps or flats of the first part before measure `index`.
fn key_before(score: &Score, index: usize) -> i8 {
    let measures = score.parts.first().map(|p| p.measures.as_slice()).unwrap_or_default();
    let changes = measures.iter().take(index).rev().flat_map(|m| m.changes.iter().rev());
    changes
        .filter_map(|c| match c.kind {
            ChangeKind::Key { fifths, .. } => Some(fifths),
            _ => None,
        })
        .next()
        .unwrap_or(0)
}

fn seconds_apart(a: Time, b: Time) -> f32 {
    b.checked_sub(a).map_or(0.0, |d| d.num() as f32 / d.den() as f32)
}

/// The room a note of this length asks for: longer notes get more, though not in proportion.
fn duration_width(whole: f32) -> f32 {
    (3.0 + 1.5 * (whole * 8.0).max(0.25).log2()).max(1.8)
}

/// Extra room left and right of the column an event needs for its marks.
fn extras(event: &Event) -> (f32, f32) {
    let accidentals = event.notes.iter().any(|n| n.accidental.is_some());
    let left = if accidentals { 1.3 } else { 0.0 };
    (left, f32::from(event.dots.min(3)) * 0.6)
}

/// The size of the syllables: the file's where it names a usable one.
pub fn lyric_size(score: &Score) -> f32 {
    let asked = score.page.map_or(0.0, |p| p.text.lyrics);
    if (1.0..=4.0).contains(&asked) { asked } else { 1.6 }
}

/// The width of the event's widest syllable, its hyphen included.
fn lyric_width(event: &Event) -> f32 {
    let chars = event.lyrics.iter().map(|l| l.text.chars().count() + if l.syllabic == "begin" || l.syllabic == "middle" { 2 } else { 0 });
    chars.max().unwrap_or(0).min(20) as f32 * 0.75
}

/// Whether this signature differs from the one that holds before measure `index`. A file may
/// repeat the signature in force, which is not a change.
pub fn new_meter(measures: &[Measure], index: usize, beats: &[u32], beat_type: u32) -> bool {
    let before = measures.iter().take(index).rev().find_map(|m| {
        m.changes.iter().rev().find_map(|c| match &c.kind {
            ChangeKind::Meter { beats, beat_type } => Some((beats, *beat_type)),
            _ => None,
        })
    });
    before.is_none_or(|(b, t)| b.as_slice() != beats || t != beat_type)
}

/// The spacing of measure `index` over all parts.
pub fn space(score: &Score, index: usize) -> Spacing {
    // Syllables are measured at 1.6 staff spaces; a file's larger ones need more room.
    let lettering = lyric_size(score) / 1.6;
    // Onset -> (room before the column, room the column's contents need after it).
    let mut marks: BTreeMap<Time, (f32, f32)> = BTreeMap::new();
    let mut end = Time::ZERO;
    // Onset -> width of the syllable centred under it.
    let mut words: BTreeMap<Time, f32> = BTreeMap::new();
    // Onset -> width of the chord symbol written there.
    let mut chords: BTreeMap<Time, f32> = BTreeMap::new();
    // Onset -> room for grace notes, which comes before that for accidentals.
    let mut graces: BTreeMap<Time, f32> = BTreeMap::new();
    let mut lead = 0.0f32;
    for part in &score.parts {
        let Some(measure) = part.measures.get(index) else { continue };
        for event in &measure.events {
            let (left, right) = extras(event);
            let mark = marks.entry(event.onset).or_default();
            mark.0 = mark.0.max(left);
            mark.1 = mark.1.max(right);
            if event.grace {
                graces.insert(event.onset, 1.0);
            }
            let width = words.entry(event.onset).or_default();
            *width = width.max(lyric_width(event) * lettering);
            end = end.max(event.onset.checked_add(event.duration).unwrap_or(event.onset));
        }
        for harmony in &measure.harmonies {
            marks.entry(harmony.onset).or_default();
            let width = chords.entry(harmony.onset).or_default();
            *width = width.max(chord_name(harmony).chars().count().min(20) as f32 * 0.95 + 0.8);
        }
        let keys: i8 = measure
            .changes
            .iter()
            .filter(|c| c.onset == Time::ZERO)
            .filter_map(|c| match c.kind {
                // A change to no signs needs room for the naturals of the key it ends.
                ChangeKind::Key { fifths: 0, .. } => Some(key_before(score, index).saturating_abs().clamp(1, 7)),
                ChangeKind::Key { fifths, .. } => Some(fifths.saturating_abs().clamp(1, 7)),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let meter = measure.changes.iter().any(|c| match &c.kind {
            ChangeKind::Meter { beats, beat_type } => new_meter(&part.measures, index, beats, *beat_type),
            _ => false,
        });
        // The heavy line and dots that open a repeat stand before the first note.
        let repeat = measure.barlines.iter().any(|b| b.location == "left" && b.repeat.is_some());
        let repeat = if repeat { 1.8 } else { 0.0 };
        lead = lead.max(repeat + if index == 0 { 0.0 } else { f32::from(keys) + if meter { 2.5 } else { 0.0 } });
    }
    let onsets: Vec<Time> = marks.keys().copied().collect();
    let mut columns = BTreeMap::new();
    let word = |onset: Option<&Time>| onset.and_then(|o| words.get(o)).copied().unwrap_or(0.0);
    let mut x = LEFT_PAD + (word(onsets.first()) / 2.0 - LEFT_PAD).max(0.0);
    for (i, onset) in onsets.iter().enumerate() {
        let (left, right) = marks.get(onset).copied().unwrap_or_default();
        x += left + graces.get(onset).copied().unwrap_or(0.0);
        columns.insert(*onset, x);
        let next = onsets.get(i + 1).copied().unwrap_or(end);
        let width = duration_width(seconds_apart(*onset, next)) + right;
        // Half of this syllable and half of the next must fit between the two columns.
        let text = word(Some(onset)) / 2.0 + word(onsets.get(i + 1)) / 2.0;
        let text = if text > 0.0 { text + 0.6 } else { 0.0 };
        x += width.max(chords.get(onset).copied().unwrap_or(0.0)).max(text);
    }
    // A long rest needs a bar wide enough to read as one.
    let long = score.parts.iter().any(|p| p.measures.get(index).is_some_and(|m| m.rest_count > 1));
    Spacing { columns, notes: x.max(if long { 12.0 } else { 6.0 }), lead }
}

impl Spacing {
    /// The position of a moment that may fall between columns, stretched by `stretch`.
    pub fn at(&self, onset: Time, stretch: f32) -> f32 {
        let found = self.columns.range(onset..).next().map(|(_, x)| *x);
        found.unwrap_or(self.notes - 1.0) * stretch
    }
}
