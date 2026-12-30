//! Systems and pages: clefs, key and meter signatures, barlines, symbols above and below the
//! staves, and the curves that join notes.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};

use craft_notation::{Barline, ChangeKind, DirectionKind, Event, Measure, NoteRef, Part, Pitch, Score, TextSizes, Time};

use crate::chord::chord_name;
use crate::measure::{Spacing, lyric_size, new_meter, space};
use crate::notes::{self, Anchored, Clef, Point, StaffNotes, step_number, y_of};
use crate::{Anchor, Error, Head, Item, Options, Page, glyph};

const MAX_MEASURES: usize = 10_000;
const MAX_EVENTS: usize = 500_000;
const MAX_STAVES: usize = 64;
/// Distance between the top lines of two staves of one part, and of two parts.
const STAFF_GAP: f32 = 9.5;
const PART_GAP: f32 = 11.0;
/// Room above the first staff of a system for chord symbols, tempo and high notes.
const HEAD_ROOM: f32 = 6.0;

/// The clef, key and meter in force on a staff.
#[derive(Clone, Default)]
struct State {
    clef: Clef,
    sign: String,
    line: Option<u8>,
    fifths: i8,
}

#[derive(Clone, Copy)]
struct Open {
    point: Point,
    system: usize,
}

/// A mark a slur passes: where it is along the line, and how high and how low it reaches.
#[derive(Clone, Copy)]
struct Mark {
    x: f32,
    system: usize,
    top: f32,
    bottom: f32,
}

/// A slur that has started and not yet stopped.
struct Slur {
    from: Open,
    /// The marks it has to pass so far.
    marks: Vec<Mark>,
    /// Where it would start if it went over the notes.
    crown: Point,
    /// A note under it has its stem down, so it goes over them all.
    over: bool,
}

/// Carried from measure to measure.
#[derive(Default)]
struct Carry {
    states: Vec<State>,
    ties: HashMap<(usize, u8, i32), Open>,
    /// Open slurs by part, voice and number.
    slurs: HashMap<(usize, String, u8), Slur>,
    /// Open slides by part and number: a slide may end on the other staff.
    slides: HashMap<(usize, u8), Open>,
    /// Open wavy lines of trills by part and number.
    trills: HashMap<(usize, u8), Open>,
    wedges: HashMap<usize, (Open, bool)>,
    /// A first or second ending runs over the measures being drawn.
    ending: bool,
    pedals: BTreeMap<usize, PedalLine>,
    /// Open octave lines by part and staff; `y` is kept from the system's top between lines.
    octaves: BTreeMap<(usize, u8), OctaveLine>,
}

/// Where the unfinished part of a part's pedal line starts.
#[derive(Clone, Copy)]
struct PedalLine {
    x: f32,
    y: f32,
}

/// The dashed line after "8va", from where it has been drawn up to.
#[derive(Clone, Copy)]
struct OctaveLine {
    x: f32,
    y: f32,
    above: bool,
}

impl OctaveLine {
    fn draw(self, to: f32, ends: bool, out: &mut Vec<Item>) {
        let mut x = self.x;
        while x < to {
            out.push(Item::Line { x1: x, y1: self.y - 0.6, x2: (x + 0.8).min(to), y2: self.y - 0.6, width: 0.12 });
            x += 1.4;
        }
        if ends {
            let hook = if self.above { 1.0 } else { -1.0 };
            out.push(Item::Line { x1: to, y1: self.y - 0.6, x2: to, y2: self.y - 0.6 + hook, width: 0.12 });
        }
    }
}

/// Where a measure goes on its system.
#[derive(Clone, Copy)]
struct Slot {
    index: usize,
    system: usize,
    x: f32,
    lead: f32,
    stretch: f32,
    width: f32,
}

impl Slot {
    fn note_x(&self, spacing: &Spacing, onset: Time) -> f32 {
        self.x + self.lead + spacing.at(onset, self.stretch)
    }
}

struct Layout<'a> {
    score: &'a Score,
    options: &'a Options,
    /// Top of each staff below the system's top, in part then staff order.
    staves: Staves,
    height: f32,
    /// The room for part names: in full before the first system, short before the others.
    indent: f32,
    later_indent: f32,
}

struct Staff {
    part: usize,
    number: u8,
    /// Offset of the top line from the system's top.
    offset: f32,
    /// Lyric baseline below the top line: under the lowest note of the staff.
    words: f32,
    /// 1 for a normal staff, less for a small one.
    size: f32,
    /// Where notes start to be written away from their pitch: measure, onset, octaves.
    octaves: Vec<(usize, Time, i8)>,
}

type Staves = Vec<Staff>;

/// Where lyrics go on a staff, judged with the clef it starts with.
fn lyric_depth(part: &Part, staff: u8) -> f32 {
    let mut clef = Clef::default();
    for change in part.measures.first().into_iter().flat_map(|m| &m.changes) {
        if let ChangeKind::Clef { sign, line, octave } = &change.kind
            && change.onset == Time::ZERO
            && change.staff.is_none_or(|s| s == staff)
        {
            clef = Clef::new(sign, *line, *octave);
        }
    }
    let events = part.measures.iter().flat_map(|m| &m.events).filter(|e| e.staff == staff && !e.hidden);
    let lowest = events.flat_map(|e| &e.notes).map(|n| clef.position(n.pitch)).min().unwrap_or(0);
    // Very low outliers may still touch; the line must stay near its staff.
    (y_of(0.0, lowest) + 2.4).clamp(7.5, 11.0)
}

/// Moves what was drawn around a staff of its own, whose top line is at 0, onto the page.
fn resize(items: &mut [Item], top: f32, size: f32) {
    let at = |x: &mut f32, y: &mut f32| {
        *x *= size;
        *y = top + *y * size;
    };
    for item in items {
        match item {
            Item::Line { x1, y1, x2, y2, width } => {
                at(x1, y1);
                at(x2, y2);
                *width *= size;
            }
            Item::Polygon(points) => points.iter_mut().for_each(|(x, y)| at(x, y)),
            Item::Curve { x1, y1, x2, y2, height } => {
                at(x1, y1);
                at(x2, y2);
                *height *= size;
            }
            Item::Glyph { x, y, scale, .. } => {
                at(x, y);
                *scale *= size;
            }
            Item::Text { x, y, size: text, .. } => {
                at(x, y);
                *text *= size;
            }
        }
    }
}

/// Draws with `draw` as on a normal staff, then fits the result to a staff of `size`.
fn sized(top: f32, size: f32, out: &mut Vec<Item>, draw: impl FnOnce(f32, &mut Vec<Item>)) {
    let from = out.len();
    draw(0.0, out);
    if let Some(drawn) = out.get_mut(from..) {
        resize(drawn, top, size);
    }
}

/// What an item covers: left, top, right, bottom. Rough for glyphs and text.
fn covers(item: &Item) -> (f32, f32, f32, f32) {
    let around = |points: &[(f32, f32)]| {
        points.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, &(x, y)| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y)))
    };
    match item {
        Item::Line { x1, y1, x2, y2, .. } => around(&[(*x1, *y1), (*x2, *y2)]),
        Item::Polygon(points) => around(points),
        Item::Curve { x1, y1, x2, y2, height } => around(&[(*x1, *y1), (*x2, *y2), ((x1 + x2) / 2.0, (y1 + y2) / 2.0 + height)]),
        Item::Glyph { x, y, code, scale } => {
            // Most signs straddle their baseline; fermatas over a note, trills and bow
            // strokes, segnos and codas stand on it.
            let rise = match code {
                '\u{E4C0}' | '\u{E4C2}' | '\u{E4C4}' | '\u{E4C6}' | '\u{E4C8}' => 1.5,
                '\u{E566}' => 1.7,
                '\u{E610}' | '\u{E612}' => 2.0,
                '\u{E047}' | '\u{E048}' => 3.0,
                _ => 0.6,
            };
            (*x, y - rise * scale, x + 1.2 * scale, y + 0.6 * scale)
        }
        Item::Text { x, y, size, text, .. } => (*x, y - 0.75 * size, x + text.chars().count() as f32 * 0.5 * size, y + 0.2 * size),
    }
}

/// The baseline nearest to `y`, moved away from the staff until a mark `width` wide reaching
/// `rise` above and `drop` below the baseline lies on nothing already `drawn`.
fn clear(drawn: &[Item], x: f32, mut y: f32, width: f32, rise: f32, drop: f32, up: bool) -> f32 {
    /// The furthest a mark is moved: beyond this it would read as another staff's.
    const FAR: f32 = 9.0;
    let asked = y;
    let boxes: Vec<_> = drawn.iter().map(covers).filter(|b| b.0 < x + width && b.2 > x).collect();
    // Every move passes one more box, so this ends.
    for _ in 0..=boxes.len() {
        let Some(hit) = boxes.iter().find(|b| b.1 < y + drop && b.3 > y - rise) else { break };
        y = if up { hit.1 - drop - 0.2 } else { hit.3 + rise + 0.2 };
    }
    y.clamp(asked - FAR, asked + FAR)
}

/// The baseline for a mark that runs under a staff from `x` for `width`, reaching `rise`
/// above it: `y`, or lower when a sign between the staff's top and `floor` hangs further
/// down, or words and syllables stand there. Lines do not count: a mark that runs across measures passes their barlines.
fn under(drawn: &[Item], x: f32, y: f32, width: f32, rise: f32, (top, floor): (f32, f32)) -> f32 {
    /// Further than this, the mark would read as another staff's.
    const FAR: f32 = 9.0;
    let lowest = drawn
        .iter()
        .filter(|i| matches!(i, Item::Glyph { .. } | Item::Text { .. }))
        .map(covers)
        // A sign on the top lines of the staff below belongs to that staff.
        .filter(|b| b.0 < x + width && b.2 > x && b.3 > top && f32::midpoint(b.1, b.3) < floor - 1.5)
        .fold(y - rise - 0.2, |low, b| low.max(b.3));
    (lowest + rise + 0.2).min(y + FAR)
}

/// The events of a measure whose beam joins two staves of the part, group by group.
fn crossing(measure: &Measure) -> Vec<Vec<&Event>> {
    let mut open: BTreeMap<(&str, bool), Vec<&Event>> = BTreeMap::new();
    let mut groups = Vec::new();
    for event in &measure.events {
        let Some(beam) = event.beams.iter().find(|b| b.number == 1) else { continue };
        let key = (event.voice.as_str(), event.grace);
        if beam.kind == "begin" {
            open.insert(key, vec![event]);
        } else if let Some(group) = open.get_mut(&key) {
            group.push(event);
        }
        if beam.kind == "end"
            && let Some(group) = open.remove(&key)
            && group.iter().any(|e| group.first().is_some_and(|f| f.staff != e.staff))
        {
            groups.push(group);
        }
    }
    groups
}

/// The beams of one measure that join two staves, by part, and the notes waiting for them.
struct Cross<'a> {
    groups: Vec<Vec<Vec<&'a Event>>>,
    loose: Vec<Loose<'a>>,
}

/// A note waiting for the beam between the staves.
struct Loose<'a> {
    event: &'a Event,
    x: f32,
    /// y of the highest and of the lowest head.
    high: f32,
    low: f32,
    up: bool,
}

/// A level beam between the staves, and the stems that reach it.
fn cross_beam(group: &[&Event], notes: &[Loose], out: &mut Vec<Item>) {
    let members: Vec<&Loose> = group.iter().filter_map(|e| notes.iter().find(|n| std::ptr::eq(n.event, *e))).collect();
    let under = members.iter().filter(|m| !m.up).map(|m| m.low).reduce(f32::max);
    let over = members.iter().filter(|m| m.up).map(|m| m.high).reduce(f32::min);
    let y = match (under, over) {
        (Some(a), Some(b)) => (a + b) / 2.0,
        (Some(a), None) => a + 3.5,
        (None, Some(b)) => b - 3.5,
        (None, None) => return,
    };
    for m in &members {
        let from = if m.up { m.low } else { m.high };
        out.push(Item::Line { x1: m.x, y1: from, x2: m.x, y2: y, width: 0.12 });
    }
    let hooks = |m: &&Loose| glyph::hooks(m.event.value.unwrap_or(craft_notation::NoteValue::Eighth));
    for level in 1..=5u8 {
        let at = y - 0.25 + 0.75 * f32::from(level - 1);
        for (i, pair) in members.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            // A lone short beam reaches a little way towards its neighbour.
            let (x1, x2) = match (hooks(a) >= level, hooks(b) >= level) {
                (true, true) => (a.x, b.x),
                (true, false) if i == 0 => (a.x, a.x + 1.0),
                (false, true) if i + 2 == members.len() => (b.x - 1.0, b.x),
                _ => continue,
            };
            out.push(Item::Polygon(vec![(x1, at), (x2, at), (x2, at + 0.5), (x1, at + 0.5)]));
        }
    }
}

/// How many octaves away from its pitch a note at `onset` of measure `index` is written.
fn written_octaves(changes: &[(usize, Time, i8)], index: usize, onset: Time) -> i8 {
    changes.iter().rev().find(|c| (c.0, c.1) <= (index, onset)).map_or(0, |c| c.2)
}

fn octave_changes(part: &Part, staff: u8) -> Vec<(usize, Time, i8)> {
    let mut changes: Vec<(usize, Time, i8)> = part
        .measures
        .iter()
        .enumerate()
        .flat_map(|(i, m)| {
            m.directions.iter().filter(|d| d.staff.unwrap_or(1) == staff).filter_map(move |d| match d.kind {
                DirectionKind::OctaveShift(octaves) => Some((i, d.onset, octaves)),
                _ => None,
            })
        })
        .collect();
    changes.sort_by_key(|c| (c.0, c.1, c.2 != 0));
    changes
}

fn staff_size(part: &Part, staff: u8) -> f32 {
    part.measures
        .first()
        .into_iter()
        .flat_map(|m| &m.changes)
        .filter(|c| c.onset == Time::ZERO && c.staff.is_none_or(|s| s == staff))
        .find_map(|c| match c.kind {
            ChangeKind::StaffSize(percent) => Some(f32::from(percent.clamp(30, 200)) / 100.0),
            _ => None,
        })
        .unwrap_or(1.0)
}

fn staff_offsets(score: &Score) -> Result<(Staves, f32), Error> {
    let mut staves = Vec::new();
    let mut y = HEAD_ROOM;
    for (p, part) in score.parts.iter().enumerate() {
        for staff in 1..=part.staves.max(1) {
            if staves.len() >= MAX_STAVES {
                return Err(Error::TooLarge);
            }
            let words = lyric_depth(part, staff);
            let size = staff_size(part, staff);
            staves.push(Staff { part: p, number: staff, offset: y, words: words * size, size, octaves: octave_changes(part, staff) });
            let lyrics = part.measures.iter().flat_map(|m| &m.events).any(|e| e.staff == staff && !e.lyrics.is_empty());
            y += if staff == part.staves.max(1) { PART_GAP } else { STAFF_GAP } + 4.0 * (size - 1.0) + if lyrics { words - 4.5 } else { 0.0 };
        }
    }
    Ok((staves, y))
}

/// How far the notes of these measures go above the top line and below the bottom line of
/// their staff, in staff spaces.
fn reach(score: &Score, staff: &Staff, members: &[usize]) -> (f32, f32) {
    let (mut high, mut low) = (0.0f32, 0.0f32);
    let (Some(part), Some(&first), Some(&last)) = (score.parts.get(staff.part), members.first(), members.last()) else {
        return (high, low);
    };
    let mut clef = Clef::default();
    for (index, measure) in part.measures.iter().enumerate().take(last + 1) {
        for change in measure.changes.iter().filter(|c| c.staff.is_none_or(|s| s == staff.number)) {
            if let ChangeKind::Clef { sign, line, octave } = &change.kind {
                clef = Clef::new(sign, *line, *octave);
            }
        }
        if index < first {
            continue;
        }
        for event in measure.events.iter().filter(|e| e.staff == staff.number) {
            let away = i32::from(written_octaves(&staff.octaves, index, event.onset)) * 7;
            for pitch in event.notes.iter().filter_map(|n| n.pitch) {
                let position = step_number(pitch.step, pitch.octave) - clef.bottom - away;
                // Half a head beyond its line; further is past what any instrument plays.
                high = high.max(((position - 8) as f32 / 2.0 + 0.5).min(14.0) * staff.size);
                low = low.max((-position as f32 / 2.0 + 0.5).min(14.0) * staff.size);
            }
        }
    }
    (high, low)
}

/// The top of each staff below the top of the system that starts at measure `index`: as far
/// apart as the file puts them, and the usual distance where it says nothing.
fn system_offsets(score: &Score, staves: &[Staff], members: &[usize]) -> Vec<f32> {
    let index = members.first().copied().unwrap_or(0);
    let mut lower = 0.0;
    let mut offsets: Vec<f32> = Vec::with_capacity(staves.len());
    let mut above: Option<&Staff> = None;
    for staff in staves {
        let asked = score.parts.get(staff.part).and_then(|p| p.measures.get(index));
        let asked = asked.and_then(|m| m.staff_distances.iter().find(|d| d.0 == staff.number));
        let (high, low) = reach(score, staff, members);
        let offset = match (above, offsets.last()) {
            (Some(above), Some(&top)) => match asked {
                Some(&(_, space)) => top + 4.0 * above.size + space,
                // As usual, or further where notes on ledger lines would meet.
                None => top + (staff.offset - above.offset).max(4.0 * above.size + lower + high + 1.0),
            },
            _ => staff.offset,
        };
        lower = low;
        offsets.push(offset);
        above = Some(staff);
    }
    offsets
}

/// What the file says about a system's place: what `read` finds in any part's first measure.
fn placed(score: &Score, index: usize, read: impl Fn(&Measure) -> Option<f32>) -> Option<f32> {
    score.parts.iter().filter_map(|p| p.measures.get(index)).find_map(read)
}

fn key_positions(fifths: i8, clef: Clef) -> Vec<(char, i32)> {
    // Treble positions of sharps F C G D A E B and flats B E A D G C F.
    const SHARPS: [i32; 7] = [8, 5, 9, 6, 3, 7, 4];
    const FLATS: [i32; 7] = [4, 7, 3, 6, 2, 5, 1];
    let table = if fifths > 0 { SHARPS } else { FLATS };
    let code = if fifths > 0 { '\u{E262}' } else { '\u{E260}' };
    // Other clefs move the whole signature by their offset from treble, kept on the staff.
    let shift = (Clef::default().bottom - clef.bottom).rem_euclid(7);
    let shift = if shift > 3 { shift - 7 } else { shift };
    table.iter().take(usize::from(fifths.unsigned_abs().min(7))).map(|p| (code, p + shift)).collect()
}

fn draw_key(fifths: i8, clef: Clef, x: f32, top: f32, out: &mut Vec<Item>) -> f32 {
    let marks = key_positions(fifths, clef);
    for (i, (code, position)) in marks.iter().enumerate() {
        out.push(Item::Glyph { x: x + i as f32, y: y_of(top, *position), code: *code, scale: 1.0 });
    }
    marks.len() as f32
}

fn draw_naturals(cancelled: i8, clef: Clef, x: f32, top: f32, out: &mut Vec<Item>) -> f32 {
    let marks = key_positions(cancelled, clef);
    for (i, (_, position)) in marks.iter().enumerate() {
        out.push(Item::Glyph { x: x + i as f32 * 0.9, y: y_of(top, *position), code: '\u{E261}', scale: 1.0 });
    }
    marks.len() as f32 * 0.9
}

fn draw_number(n: u32, x: f32, y: f32, out: &mut Vec<Item>) {
    let text = n.min(999).to_string();
    for (i, d) in text.chars().filter_map(|c| c.to_digit(10)).enumerate() {
        out.push(Item::Glyph { x: x + i as f32 * 1.6, y, code: glyph::time_digit(d), scale: 1.0 });
    }
}

fn draw_meter(beats: &[u32], beat_type: u32, x: f32, top: f32, out: &mut Vec<Item>) {
    draw_number(beats.iter().fold(0u32, |a, b| a.saturating_add(*b)), x, top + 1.0, out);
    draw_number(beat_type, x, top + 3.0, out);
}

fn apply(state: &mut State, kind: &ChangeKind) {
    match kind {
        ChangeKind::Clef { sign, line, octave } => {
            state.clef = Clef::new(sign, *line, *octave);
            state.sign.clone_from(sign);
            state.line = *line;
        }
        ChangeKind::Key { fifths, .. } => state.fifths = *fifths,
        ChangeKind::Meter { .. } | ChangeKind::Transpose { .. } | ChangeKind::StaffSize(_) => {}
    }
}

fn draw_clef(state: &State, x: f32, top: f32, scale: f32, out: &mut Vec<Item>) {
    let default = match state.sign.as_str() {
        "F" => 4,
        "C" => 3,
        "percussion" | "TAB" => 3,
        _ => 2,
    };
    let line = i32::from(state.line.unwrap_or(default).clamp(1, 5));
    out.push(Item::Glyph { x, y: y_of(top, 2 * (line - 1)), code: glyph::clef(&state.sign), scale });
}

fn pitch_key(pitch: Pitch) -> i32 {
    (i32::from(pitch.octave) * 100 + pitch.step as i32 * 10).saturating_add(pitch.alter.round() as i32)
}

/// A curve between two attachment points, split where a system ends.
/// A slur on one line, moved and bent so that it passes outside the marks of its notes.
fn slur_past(mut from: Point, mut to: Point, marks: &[Mark]) -> Item {
    /// Room left between a mark and the curve.
    const GAP: f32 = 0.3;
    /// A higher arc would look like another staff's.
    const HIGHEST: f32 = 4.5;
    // Which side of the notes the slur is on: 1 under them, -1 over them.
    let side = if from.stem_up { 1.0 } else { -1.0 };
    // How far a mark reaches towards the slur's side.
    let edge = |mark: &Mark| if side > 0.0 { mark.bottom } else { mark.top };
    let beyond = |y: f32, mark_edge: f32| if side > 0.0 { y.max(mark_edge + GAP) } else { y.min(mark_edge - GAP) };
    // An end under or over its own mark starts outside it; a bend could not get round it.
    for mark in marks {
        if (mark.x - from.x).abs() < 0.1 {
            from.y = beyond(from.y, edge(mark));
        }
        if (mark.x - to.x).abs() < 0.1 {
            to.y = beyond(to.y, edge(mark));
        }
    }
    let length = (to.x - from.x).max(0.5);
    let mut bend = (0.6 + length * 0.04).min(2.0);
    for mark in marks {
        let along = (mark.x - from.x) / length;
        if along <= 0.05 || along >= 0.95 {
            continue;
        }
        // The curve at `along` is off the straight line by 3·t·(1−t) of its bend.
        let straight = from.y + (to.y - from.y) * along * along * (3.0 - 2.0 * along);
        let needed = side * (edge(mark) - straight) + GAP;
        bend = bend.max(needed / (3.0 * along * (1.0 - along))).min(HIGHEST);
    }
    Item::Curve { x1: from.x, y1: from.y, x2: from.x + length, y2: to.y, height: side * bend }
}

fn curve(from: Open, to: Point, system: usize, bounds: (f32, f32), out: &mut Vec<Item>, earlier: &mut Vec<Item>) {
    let bend = |p: Point| if p.stem_up { 1.0 } else { -1.0 };
    let height = |a: f32, b: f32, p: Point| bend(p) * (0.6 + (b - a).abs() * 0.04).min(2.0);
    let a = from.point;
    if from.system == system {
        out.push(Item::Curve { x1: a.x, y1: a.y, x2: to.x.max(a.x + 0.5), y2: to.y, height: height(a.x, to.x, a) });
        return;
    }
    earlier.push(Item::Curve { x1: a.x, y1: a.y, x2: bounds.1, y2: a.y, height: height(a.x, bounds.1, a) });
    let x = start_before(bounds.0, to.x);
    out.push(Item::Curve { x1: x, y1: to.y, x2: to.x, y2: to.y, height: height(x, to.x, to) });
}

/// Where the second half of a broken curve starts: after the signs that open the line, and
/// far enough before the note it ends on to be seen.
fn start_before(after_signs: f32, end: f32) -> f32 {
    after_signs.min(end - 1.5)
}

/// The page being filled and the curve halves owed to it.
#[derive(Default)]
struct Sheet {
    items: Vec<Item>,
    heads: Vec<Head>,
    /// Parts of curves that started on an earlier system, drawn where they started.
    earlier: Vec<Item>,
}

impl Layout<'_> {
    /// From the top of one system to the top of the next.
    fn advance(&self) -> f32 {
        let lowest = self.staves.iter().map(|s| s.offset).fold(0.0, f32::max);
        let highest = self.staves.iter().map(|s| s.offset).fold(lowest, f32::min);
        self.height.max(lowest - highest + 4.0 + self.options.system_distance)
    }

    /// Where the staves of system `number` begin.
    fn left(&self, number: usize) -> f32 {
        self.options.margin + if number == 0 { self.indent } else { self.later_indent }
    }

    fn right(&self) -> f32 {
        self.options.width - self.options.margin
    }

    /// Room for clef and key at the start of a system.
    fn prefix(&self, carry: &Carry, first: bool) -> f32 {
        let keys = carry.states.iter().map(|s| s.fifths.unsigned_abs().min(7)).max().unwrap_or(0);
        4.0 + f32::from(keys) + if first { 3.0 } else { 0.0 }
    }

    fn join_curves(&self, anchored: &[Anchored], part: usize, slot: Slot, carry: &mut Carry, sheet: &mut Sheet) {
        // A curve carried over from the line above starts after the clef and key.
        let bounds = (self.left(slot.system) + self.prefix(carry, false) - 0.6, self.right());
        for a in anchored {
            for (pitch, point) in &a.points {
                let key = (part, a.event.staff, pitch_key(*pitch));
                let note = a.event.notes.iter().find(|n| n.pitch == Some(*pitch));
                if note.is_some_and(|n| n.tie_stop)
                    && let Some(from) = carry.ties.remove(&key)
                {
                    curve(from, *point, slot.system, bounds, &mut sheet.items, &mut sheet.earlier);
                }
                if note.is_some_and(|n| n.tie_start) {
                    carry.ties.insert(key, Open { point: *point, system: slot.system });
                }
            }
            for slide in &a.event.slides {
                let key = (part, slide.number);
                // Between the heads, a little clear of both.
                let Some(at) = a.points.first().map(|p| p.1) else { continue };
                if slide.kind == "start" {
                    carry.slides.insert(key, Open { point: at, system: slot.system });
                } else if slide.kind == "stop"
                    && let Some(from) = carry.slides.remove(&key)
                {
                    let (x1, y1, x2, y2) = (from.point.x + 0.8, from.point.y, at.x - 0.8, at.y);
                    if from.system == slot.system {
                        sheet.items.push(Item::Line { x1, y1, x2: x2.max(x1), y2, width: 0.14 });
                    } else {
                        sheet.earlier.push(Item::Line { x1, y1, x2: bounds.1, y2: y1, width: 0.14 });
                        sheet.items.push(Item::Line { x1: bounds.0.min(x2), y1: y2, x2, y2, width: 0.14 });
                    }
                }
            }
            for trill in &a.event.trills {
                let key = (part, trill.number);
                // After the "tr" of the note that starts it.
                let marked = a.event.articulations.iter().any(|n| n == "trill-mark");
                let Some(x) = a.points.first().map(|p| p.1.x) else { continue };
                if trill.kind == "start" {
                    let at = Point { x: x + if marked { 1.4 } else { -0.6 }, y: a.over, stem_up: true };
                    carry.trills.insert(key, Open { point: at, system: slot.system });
                } else if trill.kind == "stop"
                    && let Some(from) = carry.trills.remove(&key)
                {
                    // A line that stops on its own note still shows.
                    // Before a last note that stands higher than the line, not through it.
                    let reach = if from.system == slot.system && a.over < from.point.y - 0.5 { -0.6 } else { 0.6 };
                    let end = (x + reach).max(if from.system == slot.system { from.point.x + 2.0 } else { 0.0 });
                    if from.system == slot.system {
                        wavy(from.point.x, end, from.point.y, &mut sheet.items);
                    } else {
                        wavy(from.point.x, bounds.1, from.point.y, &mut sheet.earlier);
                        wavy(bounds.0, end, a.over, &mut sheet.items);
                    }
                }
            }
            if a.event.arpeggio {
                arpeggio(a, &mut sheet.items);
            }
            let mark = a.marks.map(|(top, bottom)| Mark { x: a.outer.x, system: slot.system, top, bottom });
            let same_voice = |key: &(usize, String, u8)| key.0 == part && key.1 == a.event.voice;
            carry.slurs.iter_mut().filter(|(key, _)| same_voice(key)).for_each(|(_, open)| {
                open.marks.extend(mark);
                open.over |= !a.outer.stem_up;
            });
            for slur in &a.event.slurs {
                let key = (part, a.event.voice.clone(), slur.number);
                if slur.kind == "start" {
                    let from = Open { point: a.outer, system: slot.system };
                    let marks = mark.into_iter().collect();
                    carry.slurs.insert(key, Slur { from, marks, crown: a.crown, over: !a.outer.stem_up });
                } else if slur.kind == "stop"
                    && let Some(Slur { mut from, marks, crown, over }) = carry.slurs.remove(&key)
                {
                    let mut to = a.outer;
                    if over {
                        (from.point, to) = (crown, a.crown);
                    }
                    if from.system == slot.system {
                        sheet.items.push(slur_past(from.point, to, &marks));
                    } else {
                        // Each half runs level with its note, past the marks of its own line.
                        let of = |system: usize| marks.iter().copied().filter(|m| m.system == system).collect::<Vec<_>>();
                        let open = |x: f32, at: Point| Point { x, ..at };
                        sheet.earlier.push(slur_past(from.point, open(bounds.1, from.point), &of(from.system)));
                        sheet.items.push(slur_past(open(start_before(bounds.0, to.x), to), to, &of(slot.system)));
                    }
                }
            }
        }
    }

    fn staff<'s>(&'s self, slot: Slot, spacing: &Spacing, (row, top): (usize, f32), cross: &mut Cross<'s>, carry: &mut Carry, sheet: &mut Sheet) {
        let Some(&Staff { part: p, number, words, size, ref octaves, .. }) = self.staves.get(row) else { return };
        let Some(measure) = self.score.parts.get(p).and_then(|part| part.measures.get(slot.index)) else { return };
        let Some(state) = carry.states.get_mut(row) else { return };
        let applies = |staff: Option<u8>| staff.is_none_or(|s| s == number);
        // Everything is drawn on a normal staff at height 0 and fitted to this one at the end.
        let (from, page_top, top) = (sheet.items.len(), top, 0.0);
        let note_x = |onset: Time| slot.note_x(spacing, onset) / size;
        let mut lead_x = slot.x / size + 0.6;
        for change in measure.changes.iter().filter(|c| applies(c.staff) && c.onset == Time::ZERO) {
            let before = state.fifths;
            apply(state, &change.kind);
            match &change.kind {
                ChangeKind::Key { fifths, .. } if slot.index > 0 && *fifths != before && slot.x > self.left(slot.system) + 0.1 => {
                    lead_x += if *fifths == 0 {
                        // Back to no signs: naturals say which ones stop.
                        draw_naturals(before, state.clef, lead_x, top, &mut sheet.items)
                    } else {
                        draw_key(*fifths, state.clef, lead_x, top, &mut sheet.items)
                    };
                }
                ChangeKind::Meter { beats, beat_type } if slot.index > 0 && self.changes_meter(p, slot.index, beats, *beat_type) => {
                    draw_meter(beats, *beat_type, lead_x, top, &mut sheet.items);
                }
                _ => {}
            }
        }
        let events: Vec<&Event> = measure.events.iter().filter(|e| e.staff == number).collect();
        let mut xs = Vec::with_capacity(events.len());
        let mut clefs = Vec::with_capacity(events.len());
        for event in &events {
            // A grace note also stands clear of the accidentals of the note it leads to.
            let signed = |e: &&Event| !e.grace && e.onset == event.onset && e.notes.iter().any(|n| n.accidental.is_some());
            let grace = match event.grace {
                true if events.iter().any(signed) => 2.7,
                true => 1.4,
                false => 0.0,
            };
            xs.push(note_x(event.onset) - grace);
            let mut clef = state.clef;
            for change in measure.changes.iter().filter(|c| applies(c.staff) && c.onset <= event.onset) {
                if let ChangeKind::Clef { sign, line, octave } = &change.kind {
                    clef = Clef::new(sign, *line, *octave);
                }
            }
            clef.bottom += 7 * i32::from(written_octaves(octaves, slot.index, event.onset));
            clefs.push(clef);
        }
        for change in measure.changes.iter().filter(|c| applies(c.staff) && c.onset > Time::ZERO) {
            apply(state, &change.kind);
            if matches!(change.kind, ChangeKind::Clef { .. }) {
                draw_clef(state, note_x(change.onset) - 2.2, top, 0.75, &mut sheet.items);
            }
        }
        if events.is_empty() {
            let x = (slot.x + slot.width / 2.0) / size - 0.6;
            sheet.items.push(Item::Glyph { x, y: top + 1.0, code: glyph::rest(craft_notation::NoteValue::Whole), scale: 1.0 });
        }
        // Stems of a beam between two staves point from each note towards the other staff.
        let lower = |group: &[&Event]| group.iter().map(|e| e.staff).min().is_some_and(|first| number > first);
        let beamed =
            cross.groups.get(p).into_iter().flatten().flat_map(|g| g.iter().filter(|e| e.staff == number).map(move |e| (*e, lower(g)))).collect();
        let staff = StaffNotes {
            top,
            xs,
            clefs,
            events,
            left: (slot.x + slot.lead) / size,
            width: (slot.width - slot.lead) / size,
            rest_count: measure.rest_count,
            crossed: beamed,
        };
        let mut rests = Vec::new();
        let mut anchored = notes::draw(&staff, (words / size, lyric_size(self.score)), &mut sheet.items, &mut rests);
        if let Some(drawn) = sheet.items.get_mut(from..) {
            resize(drawn, page_top, size);
        }
        let fit = |x: &mut f32, y: &mut f32| {
            *x *= size;
            *y = page_top + *y * size;
        };
        for a in &mut anchored {
            a.points.iter_mut().for_each(|(_, p)| fit(&mut p.x, &mut p.y));
            a.heads.iter_mut().for_each(|h| fit(&mut h.1, &mut h.2));
            fit(&mut a.outer.x, &mut a.outer.y);
            fit(&mut a.crown.x, &mut a.crown.y);
            fit(&mut 0.0, &mut a.over);
            if let Some((top, bottom)) = &mut a.marks {
                fit(&mut 0.0, top);
                fit(&mut 0.0, bottom);
            }
        }
        rests.iter_mut().for_each(|r| fit(&mut r.1, &mut r.2));
        for &(event, up) in &staff.crossed {
            let Some(a) = anchored.iter().find(|a| std::ptr::eq(a.event, event)) else { continue };
            let Some(&(_, x, _)) = a.heads.first() else { continue };
            let high = a.heads.iter().map(|h| h.2).fold(f32::MAX, f32::min);
            let low = a.heads.iter().map(|h| h.2).fold(f32::MIN, f32::max);
            let x = x + if up { notes::HEAD * size / 2.0 - 0.06 } else { 0.06 - notes::HEAD * size / 2.0 };
            cross.loose.push(Loose { event, x, high, low, up });
        }
        // `<note>` elements are counted through the whole measure, the other staves' included: a
        // chord has one for each of its notes and a rest has one.
        let mut index = 0;
        for event in &measure.events {
            let heads = anchored.iter().filter(|a| std::ptr::eq(a.event, event)).flat_map(|a| a.heads.iter().map(|h| (h, a.outer.stem_up)));
            for (&(note, x, y), stem_up) in heads {
                if let Some(chord) = event.notes.iter().position(|n| std::ptr::eq(n, note)) {
                    sheet.heads.push(Head { x, y, note: NoteRef { part: p, measure: slot.index, note: index + chord }, stem_up });
                }
            }
            for &(_, x, y) in rests.iter().filter(|r| std::ptr::eq(r.0, event)) {
                sheet.heads.push(Head { x, y, note: NoteRef { part: p, measure: slot.index, note: index }, stem_up: false });
            }
            index += event.notes.len().max(1);
        }
        self.join_curves(&anchored, p, slot, carry, sheet);
    }

    fn directions(&self, slot: Slot, spacing: &Spacing, p: usize, (tops, from): (&[f32], usize), carry: &mut Carry, out: &mut Vec<Item>) {
        let Some(measure) = self.score.parts.get(p).and_then(|part| part.measures.get(slot.index)) else { return };
        // The staff's top, size and number, and the bottom line of the staff above it.
        let row = |staff: Option<u8>| {
            let number = staff.unwrap_or(1);
            let at = self.staves.iter().position(|s| s.part == p && s.number == number)?;
            let (found, top) = (self.staves.get(at)?, *tops.get(at)?);
            let above = at.checked_sub(1).and_then(|i| Some(tops.get(i)? + 4.0 * self.staves.get(i)?.size));
            Some((top, found.size, found.number, above.unwrap_or(f32::MIN)))
        };
        // The top of the staff below, which a low mark stays above where it can.
        let floor = |staff: Option<u8>| {
            let at = self.staves.iter().position(|s| s.part == p && s.number == staff.unwrap_or(1));
            at.and_then(|at| tops.get(at + 1)).copied().unwrap_or(f32::MAX)
        };
        // Chord names go nearest the staff: they are placed first, and words, tempo and
        // rehearsal marks of the same moment stack over them.
        for harmony in &measure.harmonies {
            let Some((top, _, _, ceiling)) = row(harmony.staff) else { continue };
            let x = slot.note_x(spacing, harmony.onset);
            let text = chord_name(harmony);
            let size = lettering(self.score, |t| t.words, 1.8);
            let width = text.chars().count() as f32 * 0.55 * size;
            // A name over a high note or a mark moves up, but stays out of the staff above.
            let drawn = out.get(from..).unwrap_or_default();
            let y = clear(drawn, x, top - 2.4, width, 0.75 * size, 0.2 * size, true).max(ceiling + 0.75 * size + 0.2);
            out.push(Item::Text { x, y, size, anchor: Anchor::Start, bold: false, italic: false, text });
        }
        // In time order: a file may write a later mark, such as a pedal release, first.
        let mut directions: Vec<_> = measure.directions.iter().collect();
        // At one moment a boxed rehearsal mark goes last, so that it ends on top.
        directions.sort_by_key(|d| (d.onset, matches!(d.kind, DirectionKind::Text { boxed: true, .. })));
        for direction in directions {
            let Some((top, size, staff, ceiling)) = row(direction.staff) else { continue };
            // Marks of a small staff are small too, but stay readable.
            let scale = size.max(0.7);
            let x = slot.note_x(spacing, direction.onset);
            // What this measure has drawn so far, which a new mark must not lie on.
            let drawn = out.get(from..).unwrap_or_default();
            match &direction.kind {
                DirectionKind::Dynamic(name) => {
                    let width = name.chars().count() as f32 * 1.4 * scale;
                    // The letters of a dynamic rise well above their baseline: an f by 1.8 spaces.
                    let usual = top + 4.0 * size + 2.8 * scale;
                    let y = clear(drawn, x, usual, width, 1.8 * scale, 0.6 * scale, false);
                    // It stays with its own staff, even if that means lying on a slur.
                    let lowest = floor(direction.staff) - 0.8;
                    let y = if y > lowest { usual.min(lowest) } else { y };
                    dynamic(name, x, y, scale, out);
                }
                DirectionKind::Text { text, bold, boxed, below } => {
                    // Words under the staff read on from a dynamic of the same moment: "pp dolce".
                    let lead = measure.directions.iter().find_map(|d| match &d.kind {
                        DirectionKind::Dynamic(name) if *below && d.onset == direction.onset && d.staff == direction.staff => {
                            Some(name.chars().count() as f32 * 1.4 * scale + 0.8)
                        }
                        _ => None,
                    });
                    let x = x + lead.unwrap_or(0.0);
                    let y = match (below, measure.harmonies.is_empty()) {
                        (true, _) => top + 4.0 * size + if lead.is_some() { 2.8 * scale } else { 2.6 },
                        (false, true) => top - 1.6 * scale,
                        (false, false) => top - 2.6 - lettering(self.score, |t| t.words, 1.8),
                    };
                    let words = lettering(self.score, |t| t.words, 1.7);
                    let size = scale * words * if *bold { 1.15 } else { 1.0 };
                    let width = text.chars().count() as f32 * 0.55 * size;
                    // Words moved off the notes stay out of the staff above.
                    // A boxed mark needs room for its frame too.
                    let (rise, drop) = if *boxed { (size + 0.1, 0.6) } else { (0.75 * size, 0.2 * size) };
                    let y = clear(drawn, x, y, width, rise, drop, !*below).max(ceiling + rise + 0.2);
                    if *boxed {
                        let (left, right, up, down) = (x - 0.5, x + width + 0.5, y - size, y + 0.5);
                        for (x1, y1, x2, y2) in [(left, up, right, up), (right, up, right, down), (right, down, left, down), (left, down, left, up)] {
                            out.push(Item::Line { x1, y1, x2, y2, width: 0.16 });
                        }
                    }
                    out.push(Item::Text { x, y, size, anchor: Anchor::Start, bold: *bold, italic: !*bold, text: text.clone() });
                }
                DirectionKind::Tempo { beat, dots, per_minute } => {
                    let text = format!("= {per_minute}");
                    let lead = if *dots > 0 { 1.7 } else { 1.2 };
                    let width = lead + text.chars().count() as f32 * 0.85;
                    let y = clear(drawn, x, top - 4.2 * scale, width * scale, 2.4 * scale, 0.4, true).max(ceiling + 2.4 * scale);
                    out.push(Item::Glyph { x, y, code: glyph::metronome(*beat), scale: 0.7 * scale });
                    if *dots > 0 {
                        out.push(Item::Glyph { x: x + scale, y, code: glyph::METRONOME_DOT, scale: 0.7 * scale });
                    }
                    let size = lettering(self.score, |t| t.words, 1.7);
                    out.push(Item::Text { x: x + lead * scale, y, size: size * scale, anchor: Anchor::Start, bold: true, italic: false, text });
                }
                DirectionKind::Sign(name) => {
                    let code = if name == "coda" { '\u{E048}' } else { '\u{E047}' };
                    let y = clear(drawn, x, top - 1.4 * scale, 2.4 * scale, 3.0 * scale, 0.6 * scale, true).max(ceiling + 3.0 * scale);
                    out.push(Item::Glyph { x, y, code, scale });
                }
                DirectionKind::OctaveShift(0) => {
                    if let Some(line) = carry.octaves.remove(&(p, staff)) {
                        line.draw(x.max(line.x + 0.5), true, out);
                    }
                }
                DirectionKind::OctaveShift(octaves) => {
                    let (code, y) = match octaves {
                        2.. => ('\u{E515}', top - 2.8),
                        1 => ('\u{E512}', top - 2.8),
                        -1 => ('\u{E51C}', top + 4.0 * size + 3.8),
                        _ => ('\u{E51D}', top + 4.0 * size + 3.8),
                    };
                    let y = clear(drawn, x, y, 3.0, 1.4, 0.4, *octaves > 0);
                    out.push(Item::Glyph { x, y, code, scale: 0.8 });
                    carry.octaves.insert((p, staff), OctaveLine { x: x + 3.0, y, above: *octaves > 0 });
                }
                DirectionKind::Pedal { mark, line } => {
                    let y = under(out, x - 1.0, top + 4.0 * size + 3.8, 3.0, 1.0, (top, floor(direction.staff)));
                    let point = Point { x, y, stem_up: true };
                    pedal(mark, *line, point, carry.pedals.entry(p), out);
                }
                DirectionKind::Wedge(kind) => {
                    let mut point = Point { x, y: top + 4.0 * size + 2.5, stem_up: true };
                    if kind == "stop" {
                        if let Some((from, grows)) = carry.wedges.remove(&p) {
                            // Under every note between its ends on this system.
                            let start = if from.system == slot.system { from.point.x } else { self.left(slot.system) };
                            let below = floor(direction.staff);
                            point.y = under(out, start, point.y, x - start + 1.0, 0.7, (top, below)).min(below - 1.0);
                            hairpin(from, point, slot.system, grows, self.left(slot.system) + self.prefix(carry, false) - 0.6, out);
                        }
                    } else {
                        carry.wedges.insert(p, (Open { point, system: slot.system }, kind == "crescendo"));
                    }
                }
            }
        }
    }

    fn barlines(&self, slot: Slot, tops: &[f32], out: &mut Vec<Item>) {
        let Some(first) = self.score.parts.first().and_then(|p| p.measures.get(slot.index)) else { return };
        let right = slot.x + slot.width;
        let style = |location: &str| first.barlines.iter().find(|b| b.location == location);
        let last = slot.index + 1 == self.score.parts.first().map_or(0, |p| p.measures.len());
        for (p, _) in self.score.parts.iter().enumerate() {
            let rows: Vec<f32> = self.staves.iter().zip(tops).filter(|(s, _)| s.part == p).map(|(_, t)| *t).collect();
            let (Some(&a), Some(&b)) = (rows.first(), rows.last()) else { continue };
            let size = self.staves.iter().rev().find(|s| s.part == p).map_or(1.0, |s| s.size);
            let bottom = b + 4.0 * size;
            end_bar(style("right"), right, a, bottom, last, out);
            // In a group that says so, the barline runs on down to the next part.
            if self.score.groups.iter().any(|g| g.barline && g.first <= p && p < g.last)
                && let Some((next, _)) = self.span(tops, p + 1, p + 1)
            {
                end_bar(style("right"), right, bottom, next, last, out);
            }
            for (location, x) in [("right", right), ("left", slot.x)] {
                let Some(name) = style(location).and_then(|b| b.fermata.as_deref()) else { continue };
                let below = name.ends_with("-below");
                let Some(code) = glyph::articulation(name, !below) else { continue };
                // Centred on the line, clear of its staff.
                let y = if below { bottom + 1.5 } else { a - 1.0 };
                out.push(Item::Glyph { x: x - 1.2, y, code, scale: 1.0 });
            }
            if style("left").is_some_and(|l| l.repeat.is_some()) {
                out.push(Item::Line { x1: slot.x + 0.2, y1: a, x2: slot.x + 0.2, y2: bottom, width: 0.5 });
                out.push(Item::Line { x1: slot.x + 0.9, y1: a, x2: slot.x + 0.9, y2: bottom, width: 0.16 });
                for y in &rows {
                    repeat_dots(slot.x + 1.3, *y, out);
                }
            }
            if style("right").is_some_and(|l| l.repeat.is_some()) {
                for y in &rows {
                    repeat_dots(right - 1.6, *y, out);
                }
            }
        }
    }
}

/// The wavy line before a rolled chord.
fn arpeggio(chord: &Anchored, out: &mut Vec<Item>) {
    let Some(x) = chord.heads.iter().map(|h| h.1).reduce(f32::min) else { return };
    let top = chord.heads.iter().map(|h| h.2).fold(f32::MAX, f32::min) - 0.5;
    let bottom = chord.heads.iter().map(|h| h.2).fold(f32::MIN, f32::max) + 0.5;
    // Left of the head and of an accidental.
    let x = x - if chord.event.notes.iter().any(|n| n.accidental.is_some()) { 2.4 } else { 1.2 };
    let mut y = top;
    let mut side = 0.25;
    while y < bottom {
        let next = (y + 0.5).min(bottom);
        out.push(Item::Line { x1: x - side, y1: y, x2: x + side, y2: next, width: 0.14 });
        side = -side;
        y = next;
    }
}

fn dynamic(name: &str, x: f32, y: f32, scale: f32, out: &mut Vec<Item>) {
    if let Some(code) = glyph::dynamic_sign(name) {
        out.push(Item::Glyph { x, y, code, scale });
        return;
    }
    match glyph::dynamic(name) {
        Some(codes) => {
            for (i, code) in codes.into_iter().take(6).enumerate() {
                out.push(Item::Glyph { x: x + i as f32 * 1.4 * scale, y, code, scale });
            }
        }
        None => out.push(Item::Text { x, y, size: 1.7 * scale, anchor: Anchor::Start, bold: true, italic: true, text: name.to_string() }),
    }
}

/// The pedal sign, or for a file that asks for lines, a line under the held notes with a
/// notch where the pedal is changed.
fn pedal(mark: &str, lined: bool, at: Point, open: Entry<usize, PedalLine>, out: &mut Vec<Item>) {
    let Point { x, y, .. } = at;
    let glyph = |code, x| Item::Glyph { x, y, code, scale: 0.8 };
    let line = |x1, y1, x2, y2| Item::Line { x1, y1, x2, y2, width: 0.12 };
    match (mark, open) {
        ("start", open) => {
            // A file may say the same start twice, once for a sign and once for a line.
            let drawn = out.iter().any(|i| {
                matches!(i, Item::Glyph { x: at, y: line, code, .. }
                    if *code == glyph::PEDAL_DOWN && (at - x).abs() < 1.0 && (line - y).abs() < 6.0)
            });
            if !drawn {
                out.push(glyph(glyph::PEDAL_DOWN, x));
            }
            if lined {
                *open.or_insert(PedalLine { x, y }) = PedalLine { x: x + 3.0, y };
            }
        }
        ("change", Entry::Occupied(mut open)) => {
            let from = *open.get();
            if x - 0.6 > from.x {
                out.push(line(from.x, from.y, x - 0.6, from.y));
            }
            out.push(line(x - 0.6, from.y, x, from.y - 1.0));
            out.push(line(x, from.y - 1.0, x + 0.6, from.y));
            open.insert(PedalLine { x: x + 0.6, y: from.y });
        }
        ("stop", Entry::Occupied(open)) => {
            let from = open.remove();
            out.push(line(from.x, from.y, x.max(from.x), from.y));
            out.push(line(x.max(from.x), from.y, x.max(from.x), from.y - 1.0));
        }
        // A lined change with no line down, as after a release at the same moment, takes the
        // pedal again without a sign.
        ("change", Entry::Vacant(open)) if lined => {
            open.insert(PedalLine { x, y });
        }
        ("change", Entry::Vacant(_)) => {
            out.push(glyph(glyph::PEDAL_UP, x - 1.0));
            out.push(glyph(glyph::PEDAL_DOWN, x + 0.6));
        }
        ("stop", Entry::Vacant(_)) => out.push(glyph(glyph::PEDAL_UP, x - 1.0)),
        _ => {}
    }
}

fn hairpin(from: Open, to: Point, system: usize, grows: bool, left: f32, out: &mut Vec<Item>) {
    let start = if from.system == system { from.point.x } else { left };
    let (a, b) = if grows { (0.0, 0.7) } else { (0.7, 0.0) };
    let end = to.x.max(start + 2.0);
    for sign in [-1.0, 1.0] {
        out.push(Item::Line { x1: start, y1: to.y + sign * a, x2: end, y2: to.y + sign * b, width: 0.12 });
    }
}

/// The wavy line that carries a trill on, from `x` to `end`.
fn wavy(mut x: f32, end: f32, y: f32, out: &mut Vec<Item>) {
    // As many waves as fit; a line cannot be wider than a page.
    for _ in 0..200 {
        if x >= end {
            break;
        }
        out.push(Item::Glyph { x, y, code: glyph::WAVY, scale: 1.0 });
        x += 1.0;
    }
}

fn repeat_dots(x: f32, top: f32, out: &mut Vec<Item>) {
    for y in [top + 2.5, top + 1.5] {
        out.push(Item::Glyph { x, y, code: glyph::REPEAT_DOT, scale: 1.0 });
    }
}

fn end_bar(bar: Option<&Barline>, x: f32, top: f32, bottom: f32, last: bool, out: &mut Vec<Item>) {
    let line = |x: f32, width: f32| Item::Line { x1: x, y1: top, x2: x, y2: bottom, width };
    // The end of a repeat is heavy whether or not the file says so.
    let usual = if last || bar.is_some_and(|b| b.repeat.is_some()) { "light-heavy" } else { "regular" };
    let style = bar.and_then(|b| b.style.as_deref()).unwrap_or(usual);
    match style {
        "light-heavy" => out.extend([line(x - 0.75, 0.16), line(x - 0.2, 0.5)]),
        "light-light" => out.extend([line(x - 0.5, 0.16), line(x, 0.16)]),
        "none" => {}
        _ => out.push(line(x, 0.16)),
    }
}

/// Moves a line or a text of an ending bracket up by `by`.
fn lift(item: &mut Item, by: f32) {
    match item {
        Item::Line { y1, y2, .. } => {
            *y1 -= by;
            *y2 -= by;
        }
        Item::Text { y, .. } => *y -= by,
        _ => {}
    }
}

/// The bracket over a first or second ending; `open` while one runs on to the next measure.
fn volta(measure: &Measure, left: f32, right: f32, y: f32, open: &mut bool, out: &mut Vec<Item>) {
    let mut over = *open;
    for bar in &measure.barlines {
        let Some((number, kind)) = &bar.ending else { continue };
        over = true;
        if kind == "start" {
            *open = true;
            out.push(Item::Line { x1: left + 0.3, y1: y, x2: left + 0.3, y2: y + 2.0, width: 0.16 });
            let text = format!("{number}.");
            out.push(Item::Text { x: left + 0.9, y: y + 1.6, size: 1.6, anchor: Anchor::Start, bold: false, italic: false, text });
        } else {
            *open = false;
            if kind == "stop" {
                out.push(Item::Line { x1: right - 0.3, y1: y, x2: right - 0.3, y2: y + 2.0, width: 0.16 });
            }
        }
    }
    if over {
        out.push(Item::Line { x1: left + 0.3, y1: y, x2: right - 0.3, y2: y, width: 0.16 });
    }
}

fn name_width(name: &str) -> f32 {
    name.chars().count().min(24) as f32 * 0.85
}

/// What is printed before the first line of a part; nothing where the file hides it.
fn long_name(part: &Part) -> &str {
    if part.name_hidden { "" } else { &part.name }
}

/// What a part is called before the lines after the first.
fn short_name(part: &Part) -> String {
    if part.abbreviation_hidden || (part.abbreviation.is_empty() && long_name(part).is_empty()) {
        return String::new();
    }
    if part.abbreviation.is_empty() { part.name.chars().take(3).collect::<String>() + "." } else { part.abbreviation.chars().take(12).collect() }
}

/// How much wider than the page a line the file asks for may be before it is split.
const SQUEEZE: f32 = 1.25;
/// The same for a file that also places its systems: its program fitted them, so its lines
/// are kept unless they would be unreadable.
const PLACED_SQUEEZE: f32 = 1.8;

/// Which measures go on each system: the file's own line breaks, and as many as fit in a
/// file without them. A line of the file that is too long for the page is split evenly.
fn break_systems(layout: &Layout, spacings: &[Spacing]) -> Vec<Vec<usize>> {
    let room = layout.right() - layout.left(1) - 8.0;
    let widths: Vec<f32> = spacings.iter().map(|s| s.notes + s.lead).collect();
    let all: Vec<usize> = (0..spacings.len()).collect();
    let mut systems = Vec::new();
    for asked in all.chunk_by(|_, next| !starts(layout.score, *next, |m| m.new_system || m.new_page)) {
        if asked.len() == all.len() {
            systems.extend(fill(asked, &widths, room));
        } else {
            let fitted = asked.iter().any(|i| placed(layout.score, *i, |m| m.system_distance.or(m.top_system_distance)).is_some());
            systems.extend(split_evenly(asked, &widths, room * if fitted { PLACED_SQUEEZE } else { SQUEEZE }));
        }
    }
    systems
}

/// Puts as many measures on each line as fit in `room`; a wider measure gets its own.
fn fill(measures: &[usize], widths: &[f32], room: f32) -> Vec<Vec<usize>> {
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut used = 0.0;
    for &i in measures {
        let width = widths.get(i).copied().unwrap_or(0.0);
        match lines.last_mut() {
            Some(line) if used + width <= room => line.push(i),
            _ => {
                lines.push(vec![i]);
                used = 0.0;
            }
        }
        used += width;
    }
    lines
}

/// The fewest lines that hold `measures`, made as alike in width as their order allows.
fn split_evenly(measures: &[usize], widths: &[f32], room: f32) -> Vec<Vec<usize>> {
    let fewest = fill(measures, widths, room).len();
    // Narrow the lines for as long as that does not take one more of them.
    let (mut low, mut high) = (0.0, room);
    for _ in 0..16 {
        let middle = (low + high) / 2.0;
        if fill(measures, widths, middle).len() > fewest {
            low = middle;
        } else {
            high = middle;
        }
    }
    fill(measures, widths, high)
}

/// Whether any part's measure `index` passes `test`.
fn starts(score: &Score, index: usize, test: impl Fn(&Measure) -> bool) -> bool {
    score.parts.iter().filter_map(|p| p.measures.get(index)).any(test)
}

impl Layout<'_> {
    /// Staff lines to `end`, clefs, key, names and the line joining the staves.
    fn system_start(&self, tops: &[f32], system: usize, end: f32, carry: &Carry, out: &mut Vec<Item>) {
        let left = self.left(system);
        for (staff, y) in self.staves.iter().zip(tops) {
            for line in 0..5 {
                let y = y + line as f32 * staff.size;
                out.push(Item::Line { x1: left, y1: y, x2: end, y2: y, width: 0.1 * staff.size });
            }
        }
        if let (Some(a), Some(b), Some(last)) = (tops.first(), tops.last(), self.staves.last()) {
            out.push(Item::Line { x1: left, y1: *a, x2: left, y2: b + 4.0 * last.size, width: 0.16 });
        }
        self.group_signs(tops, left, out);
        let name_x = left - if self.score.groups.is_empty() { 2.0 } else { 2.8 };
        for (&Staff { part: p, number, size, .. }, (y, state)) in self.staves.iter().zip(tops.iter().zip(&carry.states)) {
            sized(*y, size, out, |at, out| {
                draw_clef(state, left / size + 0.6, at, 1.0, out);
                draw_key(state.fifths, state.clef, left / size + 3.8, at, out);
            });
            let Some(part) = self.score.parts.get(p) else { continue };
            if number != 1 {
                continue;
            }
            // From this staff down to the part's last one.
            let below = self.staves.iter().zip(tops).filter(|(s, _)| s.part == p).map(|(s, t)| t + 4.0 * s.size).fold(*y + 4.0, f32::max);
            let middle = (y + below) / 2.0 - if part.staves > 1 { 0.0 } else { 4.0 * (size - 1.0) / 2.0 };
            if part.staves > 1 {
                let height = below - y;
                out.push(Item::Glyph { x: left - 1.4, y: y + height, code: glyph::BRACE, scale: height / 4.0 });
            }
            let name = if system == 0 { long_name(part).to_string() } else { short_name(part) };
            if self.score.parts.len() > 1 {
                out.push(Item::Text { x: name_x, y: middle + 0.6, size: 1.7, anchor: Anchor::End, bold: false, italic: false, text: name });
            }
        }
    }

    /// The top and bottom of the staves of parts `first` to `last`.
    fn span(&self, tops: &[f32], first: usize, last: usize) -> Option<(f32, f32)> {
        let mut rows = self.staves.iter().zip(tops).filter(|(s, _)| (first..=last).contains(&s.part));
        let (staff, &top) = rows.next()?;
        let (staff, bottom) = rows.next_back().map_or((staff, top), |(s, &t)| (s, t));
        Some((top, bottom + 4.0 * staff.size))
    }

    /// The brackets and braces that join parts, left of the line that joins all staves.
    fn group_signs(&self, tops: &[f32], left: f32, out: &mut Vec<Item>) {
        for group in &self.score.groups {
            let Some((top, bottom)) = self.span(tops, group.first, group.last) else { continue };
            // Outside the brace of a part with two staves.
            let braced = self.score.parts.iter().take(group.last + 1).skip(group.first).any(|p| p.staves > 1);
            let x = left - if braced { 2.1 } else { 0.8 };
            match group.symbol.as_str() {
                "bracket" => {
                    out.push(Item::Line { x1: x, y1: top - 0.1, x2: x, y2: bottom + 0.1, width: 0.45 });
                    out.push(Item::Glyph { x: x - 0.23, y: top, code: glyph::BRACKET_TOP, scale: 1.0 });
                    out.push(Item::Glyph { x: x - 0.23, y: bottom, code: glyph::BRACKET_BOTTOM, scale: 1.0 });
                }
                "square" => {
                    for (x1, y1, x2, y2) in [(x, top, x, bottom), (x, top, left, top), (x, bottom, left, bottom)] {
                        out.push(Item::Line { x1, y1, x2, y2, width: 0.16 });
                    }
                }
                "brace" => out.push(Item::Glyph { x: x - 0.6, y: bottom, code: glyph::BRACE, scale: (bottom - top) / 4.0 }),
                _ => {}
            }
        }
    }

    /// Whether the file's own layout gave these measures (nearly) a whole line.
    fn filled_in_file(&self, measures: &[usize], number: usize) -> bool {
        let Some(part) = self.score.parts.first() else { return false };
        let widths: Option<Vec<f32>> = measures.iter().map(|&i| part.measures.get(i)?.width).collect();
        widths.is_some_and(|w| w.iter().sum::<f32>() >= 0.9 * (self.right() - self.left(number)))
    }

    /// The key a measure changes to at its start, on this staff.
    fn key_at(&self, staff: &Staff, measure: usize) -> Option<i8> {
        let changes = &self.score.parts.get(staff.part)?.measures.get(measure)?.changes;
        let here = changes.iter().filter(|c| c.onset == Time::ZERO && c.staff.is_none_or(|s| s == staff.number));
        here.filter_map(|c| if let ChangeKind::Key { fifths, .. } = c.kind { Some(fifths) } else { None }).next_back()
    }

    /// One line of music: `line.measures` justified across the page.
    fn system(&self, line: Line, carry: &mut Carry, sheet: &mut Sheet) {
        // A key that changes where a line starts is the key the line starts with.
        if let Some(&first) = line.measures.first().filter(|&&m| m > 0) {
            for (staff, state) in self.staves.iter().zip(&mut carry.states) {
                state.fifths = self.key_at(staff, first).unwrap_or(state.fifths);
            }
        }
        let mut x = self.left(line.number) + self.prefix(carry, line.number == 0);
        let found = || line.measures.iter().filter_map(|i| line.spacings.get(*i));
        let notes: f32 = found().map(|s| s.notes).sum();
        let leads: f32 = found().map(|s| s.lead).sum();
        // A new time signature on the next line is announced at the end of this one.
        // A file may repeat the signature in force, which is not a change.
        let coming = line.measures.last().and_then(|&last| self.meter_at(last + 1).filter(|next| self.meter_in_force(last).as_ref() != Some(next)));
        // A key that changes on the next line is announced there too: (old, new) by staff.
        let next = line.measures.last().map(|&last| last + 1);
        let keys: Vec<Option<(i8, i8)>> = self
            .staves
            .iter()
            .zip(&carry.states)
            .map(|(staff, state)| {
                // What this line's own measures changed counts as the old key.
                let old = line.measures.iter().filter_map(|&m| self.key_at(staff, m)).next_back().unwrap_or(state.fifths);
                next.and_then(|m| self.key_at(staff, m)).filter(|new| *new != old).map(|new| (old, new))
            })
            .collect();
        let signs = |&(old, new): &(i8, i8)| if new == 0 { f32::from(old.unsigned_abs().min(7)) * 0.9 } else { f32::from(new.unsigned_abs().min(7)) };
        let room = keys.iter().flatten().map(signs).fold(0.0f32, f32::max);
        let room = if room > 0.0 { room + 1.0 } else { 0.0 };
        let announced = if coming.is_some() { 3.0 } else { 0.0 } + room;
        let free = (self.right() - x - leads - announced).max(1.0);
        // The last line is not pulled out to the margin unless it is nearly full, and its
        // staves stop where its music does.
        let (stretch, end) = if line.justify || notes > free * 0.5 || self.filled_in_file(line.measures, line.number) {
            (free / notes.max(1.0), self.right())
        } else {
            (1.0, (x + leads + notes + announced).min(self.right()))
        };
        let tops: Vec<f32> = line.offsets.iter().map(|o| line.top + o).collect();
        self.system_start(&tops, line.number, end, carry, &mut sheet.items);
        if line.number == 0 {
            self.first_meter(&tops, &mut sheet.items);
        }
        // Pedals still down carry on from the start of this line.
        for pedal in carry.pedals.values_mut() {
            *pedal = PedalLine { x, y: line.top + pedal.y };
        }
        for open in carry.octaves.values_mut() {
            *open = OctaveLine { x, y: line.top + open.y, ..*open };
        }
        // Where the items of each ending bracket of this line are, and how high it went.
        let mut brackets = Vec::new();
        for &index in line.measures {
            let Some(spacing) = line.spacings.get(index) else { continue };
            let width = spacing.lead + spacing.notes * stretch;
            let slot = Slot { index, system: line.number, x, lead: spacing.lead, stretch, width };
            let from = sheet.items.len();
            let groups = self.score.parts.iter().map(|part| part.measures.get(index).map(crossing).unwrap_or_default()).collect();
            let mut cross = Cross { groups, loose: Vec::new() };
            for (row, top) in tops.iter().enumerate() {
                self.staff(slot, spacing, (row, *top), &mut cross, carry, sheet);
            }
            for group in cross.groups.iter().flatten() {
                cross_beam(group, &cross.loose, &mut sheet.items);
            }
            // Before the words and rehearsal marks, which then stand clear of the bracket.
            if let Some((measure, top)) = self.score.parts.first().and_then(|p| p.measures.get(index)).zip(tops.first()) {
                let drawn = sheet.items.get(from..).unwrap_or_default();
                // Over high notes and their marks the bracket moves up.
                let y = clear(drawn, slot.x + 0.3, top - 4.5, width - 0.6, 0.2, 2.0, true);
                let first = sheet.items.len();
                volta(measure, slot.x, slot.x + width, y, &mut carry.ending, &mut sheet.items);
                brackets.push((first..sheet.items.len(), y));
            }
            for p in 0..self.score.parts.len() {
                self.directions(slot, spacing, p, (&tops, from), carry, &mut sheet.items);
            }
            self.barlines(slot, &tops, &mut sheet.items);
            x += width;
        }
        // The brackets of one line stand at one height.
        let highest = brackets.iter().filter(|(items, _)| !items.is_empty()).fold(f32::MAX, |high, (_, y)| high.min(*y));
        for (items, y) in brackets {
            for item in sheet.items.get_mut(items).into_iter().flatten() {
                lift(item, y - highest);
            }
        }
        for (((staff, top), key), state) in self.staves.iter().zip(&tops).zip(&keys).zip(&carry.states) {
            let Some(&(old, new)) = key.as_ref() else { continue };
            sized(*top, staff.size, &mut sheet.items, |at, out| {
                let lead = (x + 0.6) / staff.size;
                match new {
                    0 => draw_naturals(old, state.clef, lead, at, out),
                    fifths => draw_key(fifths, state.clef, lead, at, out),
                };
            });
        }
        if let Some((beats, beat_type)) = coming {
            let x = x + room;
            for (staff, top) in self.staves.iter().zip(&tops) {
                sized(*top, staff.size, &mut sheet.items, |at, out| draw_meter(&beats, beat_type, (x + 0.8) / staff.size, at, out));
            }
        }
        for open in carry.octaves.values_mut() {
            if open.x < end - 0.5 {
                open.draw(end, false, &mut sheet.items);
            }
            open.y -= line.top;
        }
        for pedal in carry.pedals.values_mut() {
            if pedal.x < end - 0.5 {
                sheet.items.push(Item::Line { x1: pedal.x, y1: pedal.y, x2: end, y2: pedal.y, width: 0.12 });
            }
            pedal.y -= line.top;
        }
        if let (Some(top), Some(first)) = (tops.first(), line.measures.first())
            && *first > 0
        {
            let text = self.score.parts.first().and_then(|p| p.measures.get(*first)).map_or(String::new(), |m| m.number.clone());
            let x = self.left(line.number);
            sheet.items.push(Item::Text { x, y: top - 1.0, size: 1.3, anchor: Anchor::Start, bold: false, italic: true, text });
        }
    }

    /// The time signature that starts at measure `index`.
    fn meter_at(&self, index: usize) -> Option<(Vec<u32>, u32)> {
        let measure = self.score.parts.first().and_then(|p| p.measures.get(index))?;
        measure.changes.iter().filter(|c| c.onset == Time::ZERO).find_map(|c| match &c.kind {
            ChangeKind::Meter { beats, beat_type } => Some((beats.clone(), *beat_type)),
            _ => None,
        })
    }

    fn changes_meter(&self, part: usize, index: usize, beats: &[u32], beat_type: u32) -> bool {
        self.score.parts.get(part).is_some_and(|p| new_meter(&p.measures, index, beats, beat_type))
    }

    /// The time signature that holds in measure `index`.
    fn meter_in_force(&self, index: usize) -> Option<(Vec<u32>, u32)> {
        (0..=index).rev().find_map(|i| self.meter_at(i))
    }

    fn first_meter(&self, tops: &[f32], out: &mut Vec<Item>) {
        for (&Staff { part: p, number: staff, size, .. }, top) in self.staves.iter().zip(tops) {
            let changes = self.score.parts.get(p).and_then(|part| part.measures.first()).map(|m| &m.changes);
            let meter = changes.into_iter().flatten().filter(|c| c.staff.is_none_or(|s| s == staff)).find_map(|c| match &c.kind {
                ChangeKind::Meter { beats, beat_type } => Some((beats, *beat_type)),
                _ => None,
            });
            if let Some((beats, beat_type)) = meter {
                let keys = self.score.parts.get(p).and_then(|part| part.measures.first()).map_or(0, |m| {
                    m.changes
                        .iter()
                        .filter_map(|c| match c.kind {
                            ChangeKind::Key { fifths, .. } => Some(fifths.unsigned_abs().min(7)),
                            _ => None,
                        })
                        .max()
                        .unwrap_or(0)
                });
                let x = self.left(0) / size + 4.2 + f32::from(keys);
                sized(*top, size, out, |at, out| draw_meter(beats, beat_type, x, at, out));
            }
        }
    }
}

/// The measures of one system and where it sits.
struct Line<'a> {
    number: usize,
    measures: &'a [usize],
    spacings: &'a [Spacing],
    top: f32,
    /// The top of each staff below `top`.
    offsets: &'a [f32],
    justify: bool,
}

/// Fills in the clef, key and first meter every staff starts with.
fn opening(layout: &Layout, carry: &mut Carry) {
    for &Staff { part: p, number: staff, .. } in &layout.staves {
        let mut state = State { sign: "G".to_string(), ..State::default() };
        let changes = layout.score.parts.get(p).and_then(|part| part.measures.first()).map(|m| &m.changes);
        for change in changes.into_iter().flatten().filter(|c| c.onset == Time::ZERO && c.staff.is_none_or(|s| s == staff)) {
            apply(&mut state, &change.kind);
        }
        carry.states.push(state);
    }
}

/// The size of some lettering: the file's where it names a usable one, else `usual`.
fn lettering(score: &Score, pick: impl Fn(&TextSizes) -> f32, usual: f32) -> f32 {
    let asked = score.page.map_or(0.0, |p| pick(&p.text));
    if (1.0..=10.0).contains(&asked) { asked } else { usual }
}

/// The title block; returns the room it takes below the top margin.
fn titles(score: &Score, options: &Options, out: &mut Vec<Item>) -> f32 {
    let text = |x: f32, y: f32, size: f32, anchor, bold, text: &str| Item::Text { x, y, size, anchor, bold, italic: false, text: text.to_string() };
    let middle = options.width / 2.0;
    let title = lettering(score, |t| t.title, 3.8);
    let subtitle = lettering(score, |t| t.subtitle, 1.9);
    let composer = lettering(score, |t| t.words, 1.7);
    let first = options.margin + 0.92 * title;
    out.push(text(middle, first, title, Anchor::Middle, false, &score.title));
    let mut y = first;
    for line in &score.subtitles {
        y += 1.5 * subtitle;
        out.push(text(middle, y, subtitle, Anchor::Middle, false, line));
    }
    out.push(text(options.width - options.margin, y + 2.0 * composer, composer, Anchor::End, false, &score.composer));
    y - options.margin + 2.0 * composer + 3.0
}

/// Whether the foot of the score is a long legal notice, which is printed once, at the end,
/// and not on every page.
fn printed_once(footer: &[String]) -> bool {
    footer.len() > 2
}

/// The room the foot lines take from the music of a page that carries them.
fn foot_room(score: &Score, options: &Options) -> f32 {
    score.footer.len() as f32 * 1.35 * foot_size(score, options)
}

/// The size of the foot lines: the file's, smaller where a line would run off the page.
fn foot_size(score: &Score, options: &Options) -> f32 {
    let longest = score.footer.iter().map(|line| line.chars().count()).max().unwrap_or(0).max(1);
    lettering(score, |t| t.footer, 1.2).min((options.width - 2.0 * options.margin) / (0.5 * longest as f32))
}

/// The baseline of the lowest foot line; it lies in the foot margin.
fn foot_line(score: &Score, options: &Options) -> f32 {
    let size = foot_size(score, options);
    (options.height - options.margin + 1.7 * size).min(options.height - 0.5 * size)
}

/// The foot lines of a page, and its number after the first.
fn page_marks(score: &Score, options: &Options, number: usize, last: bool, out: &mut Vec<Item>) {
    let size = foot_size(score, options);
    let foot = foot_line(score, options);
    let lines = if last || !printed_once(&score.footer) { score.footer.as_slice() } else { &[] };
    for (i, line) in lines.iter().rev().enumerate() {
        let y = foot - i as f32 * 1.35 * size;
        let text = line.clone();
        out.push(Item::Text { x: options.width / 2.0, y, size, anchor: Anchor::Middle, bold: false, italic: false, text });
    }
    if number > 1 {
        let (x, anchor) = if number.is_multiple_of(2) { (options.margin, Anchor::Start) } else { (options.width - options.margin, Anchor::End) };
        out.push(Item::Text { x, y: options.margin - 1.5, size: 1.7, anchor, bold: false, italic: false, text: number.to_string() });
    }
}

/// From a system's top to the bottom line of its last staff, at the usual distances.
fn depth_of(staves: &[Staff]) -> f32 {
    staves.last().map_or(0.0, |s| s.offset + 4.0 * s.size)
}

/// The most extra room a page puts between two systems to reach its foot.
const MAX_SPREAD: f32 = 12.0;

/// The layout of a score that has been checked, with its measures spaced.
fn prepare<'a>(score: &'a Score, options: &'a Options) -> Result<(Layout<'a>, Vec<Spacing>), Error> {
    let measures = score.parts.iter().map(|p| p.measures.len()).max().unwrap_or(0);
    if measures == 0 {
        return Err(Error::Empty);
    }
    let events = score.parts.iter().flat_map(|p| &p.measures).map(|m| m.events.len() + m.directions.len() + m.harmonies.len());
    if measures > MAX_MEASURES || events.sum::<usize>() > MAX_EVENTS {
        return Err(Error::TooLarge);
    }
    let (staves, height) = staff_offsets(score)?;
    // A score for one part needs no name before its lines.
    // Room for the names, and none where nothing is to be printed. A brace needs its own.
    let room = |widest: f32| if score.parts.len() > 1 && (widest > 0.0 || score.parts.iter().any(|p| p.staves > 1)) { widest + 3.0 } else { 0.0 };
    let indent = room(score.parts.iter().map(|p| name_width(long_name(p))).fold(0.0, f32::max));
    let later_indent = room(score.parts.iter().map(|p| name_width(&short_name(p))).fold(0.0, f32::max)).min(indent);
    let layout = Layout { score, options, staves, height, indent, later_indent };
    let spacings: Vec<Spacing> = (0..measures).map(|i| space(score, i)).collect();
    Ok((layout, spacings))
}

/// The whole score on one line, as wide as its music needs, and the width and height of it.
pub fn engrave_strip(score: &Score, options: &Options) -> Result<(Page, Options), Error> {
    let (measured, spacings) = prepare(score, options)?;
    let mut carry = Carry::default();
    opening(&measured, &mut carry);
    let music: f32 = spacings.iter().map(|s| s.notes + s.lead).sum();
    // Room for the clef and key at the start, and for a meter announced on the way.
    let width = 2.0 * options.margin + measured.indent + measured.prefix(&carry, true) + music + 1.0;
    let height = 2.0 * options.margin + measured.advance();
    let wide = Options { width, height, ..*options };
    let layout = Layout { options: &wide, ..measured };
    let members: Vec<usize> = (0..spacings.len()).collect();
    let mut sheet = Sheet::default();
    let offsets: Vec<f32> = layout.staves.iter().map(|s| s.offset).collect();
    let line = Line { number: 0, measures: &members, spacings: &spacings, top: options.margin, offsets: &offsets, justify: true };
    layout.system(line, &mut carry, &mut sheet);
    let mut items = sheet.earlier;
    items.append(&mut sheet.items);
    Ok((Page { items, heads: sheet.heads }, wide))
}

pub fn engrave(score: &Score, options: &Options) -> Result<Vec<Page>, Error> {
    let (layout, spacings) = prepare(score, options)?;
    let usable = options.width - 2.0 * options.margin - layout.indent;
    if usable.is_nan() || usable < 30.0 || options.height - 2.0 * options.margin < layout.height + 10.0 {
        return Err(Error::PageTooSmall);
    }
    let systems = break_systems(&layout, &spacings);
    let mut carry = Carry::default();
    opening(&layout, &mut carry);
    let mut title = Sheet::default();
    let first = options.margin + titles(score, options, &mut title.items);
    let once = printed_once(&score.footer);
    let bottom = options.height - options.margin - if once { 0.0 } else { foot_room(score, options) };
    // Which systems share a page, and where each sits on it.
    let advance = layout.advance();
    let offsets: Vec<Vec<f32>> = systems.iter().map(|m| system_offsets(score, &layout.staves, m)).collect();
    // From a system's top to the bottom line of its last staff.
    let size = layout.staves.last().map_or(1.0, |s| s.size);
    let depth = |number: usize| offsets.get(number).and_then(|o| o.last()).map_or(0.0, |o| o + 4.0 * size);
    let usual = layout.height - depth_of(&layout.staves);
    let mut filled: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
    for (number, members) in systems.iter().enumerate() {
        let start = members.first().copied().unwrap_or(0);
        let page = filled.len() - 1;
        let top_of_page = if page == 0 { first } else { options.margin };
        let asked = placed(score, start, |m| m.system_distance);
        let below = filled.last().and_then(|p| p.last()).map(|&(before, top)| match asked {
            Some(space) => top + depth(before) + space - HEAD_ROOM,
            None => top + advance.max(depth(before) + usual),
        });
        let y = below.unwrap_or(top_of_page);
        // The file's page break is kept only on a page full enough not to look cut short,
        // unless the file also says where its systems go.
        let spaced = asked.is_some() || placed(score, start, |m| m.top_system_distance).is_some();
        let full = y - options.margin > 0.55 * (options.height - 2.0 * options.margin);
        let broken = (full || spaced) && starts(score, start, |m| m.new_page);
        // A placed system may reach a little into the foot margin, as glyph sizes differ a
        // little between programs; its page is still the file's.
        let fits = y + depth(number) + if spaced { -options.margin / 2.0 } else { usual } <= bottom;
        if below.is_some() && (broken || !fits) {
            filled.push(Vec::new());
        }
        let top = match filled.last().and_then(|p| p.last()) {
            Some(_) => y,
            None => {
                let top = if filled.len() == 1 { first } else { options.margin };
                let asked = placed(score, start, |m| m.top_system_distance);
                asked.map_or(top, |space| (options.margin + space - HEAD_ROOM).max(if filled.len() == 1 { first - 3.0 } else { 0.0 }))
            }
        };
        if let Some(page) = filled.last_mut() {
            page.push((number, top));
        }
    }
    // A notice printed once needs its room on the last page only: the last system moves on
    // where it would run into it.
    if once && let Some(page) = filled.last_mut() {
        let notice = foot_line(score, options) - foot_room(score, options);
        let crowded = page.last().is_some_and(|&(n, top)| top + depth(n) + usual > notice);
        if crowded
            && page.len() > 1
            && let Some((number, _)) = page.pop()
        {
            filled.push(vec![(number, options.margin)]);
        }
    }
    let mut pages: Vec<Page> = Vec::new();
    let mut sheet = title;
    for (index, numbers) in filled.iter().enumerate() {
        // A page that is not the last spreads its systems down to the foot, where the file
        // leaves their places open.
        let gaps = numbers.len().saturating_sub(1) as f32;
        let free = numbers.iter().all(|&(n, _)| {
            systems.get(n).and_then(|m| m.first()).is_some_and(|i| placed(score, *i, |m| m.system_distance.or(m.top_system_distance)).is_none())
        });
        let spare = numbers.last().map_or(0.0, |&(n, top)| bottom - top - depth(n) - usual);
        let spread = if free && index + 1 < filled.len() && gaps > 0.0 { (spare / gaps).clamp(0.0, MAX_SPREAD) } else { 0.0 };
        for (row, &(number, top)) in numbers.iter().enumerate() {
            let (Some(members), Some(offsets)) = (systems.get(number), offsets.get(number)) else { continue };
            let top = top + row as f32 * spread;
            let line = Line { number, measures: members, spacings: &spacings, top, offsets, justify: number + 1 < systems.len() };
            layout.system(line, &mut carry, &mut sheet);
            // The first half of a curve broken here belongs to the line before.
            let halves = std::mem::take(&mut sheet.earlier);
            match pages.last_mut().filter(|_| row == 0) {
                Some(before) => before.items.extend(halves),
                None => sheet.items.extend(halves),
            }
        }
        page_marks(score, options, index + 1, index + 1 == filled.len(), &mut sheet.items);
        pages.push(Page { items: std::mem::take(&mut sheet.items), heads: std::mem::take(&mut sheet.heads) });
    }
    Ok(pages)
}
