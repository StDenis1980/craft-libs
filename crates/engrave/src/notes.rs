//! Notes, rests, stems, beams and the marks tied to them, on one staff of one measure.

use std::collections::BTreeMap;

use craft_notation::{Event, Note, NoteValue, Pitch, Step};

use crate::glyph;
use crate::{Anchor, Item};

/// Stem length in staff spaces.
const STEM: f32 = 3.5;
/// Width of a normal notehead.
pub const HEAD: f32 = 1.18;
const BEAM: f32 = 0.5;
const BEAM_GAP: f32 = 0.75;
/// Ledger lines beyond this are not drawn: no readable score has them.
const MAX_LEDGERS: i32 = 16;

/// Where a clef puts pitches: the step number of the bottom staff line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clef {
    pub bottom: i32,
}

pub fn step_number(step: Step, octave: i8) -> i32 {
    let letter = match step {
        Step::C => 0,
        Step::D => 1,
        Step::E => 2,
        Step::F => 3,
        Step::G => 4,
        Step::A => 5,
        Step::B => 6,
    };
    i32::from(octave) * 7 + letter
}

impl Clef {
    pub fn new(sign: &str, line: Option<u8>, octave: i8) -> Clef {
        let (note, default_line) = match sign {
            "F" => (step_number(Step::F, 3), 4),
            "C" => (step_number(Step::C, 4), 3),
            "G" => (step_number(Step::G, 4), 2),
            _ => (step_number(Step::B, 4), 3),
        };
        let line = i32::from(line.unwrap_or(default_line).clamp(1, 5));
        Clef { bottom: note - 2 * (line - 1) + 7 * i32::from(octave) }
    }

    /// Half spaces above the bottom line.
    pub fn position(self, pitch: Option<Pitch>) -> i32 {
        pitch.map_or(4, |p| step_number(p.step, p.octave) - self.bottom)
    }
}

impl Default for Clef {
    fn default() -> Self {
        Clef::new("G", None, 0)
    }
}

/// The y of a staff position, `top` being the y of the top line.
pub fn y_of(top: f32, position: i32) -> f32 {
    top + 4.0 - position as f32 * 0.5
}

/// Where a slur or tie may attach.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub stem_up: bool,
}

/// An event placed on its staff.
struct Placed<'a> {
    event: &'a Event,
    x: f32,
    /// Staff positions of the notes, lowest first.
    positions: Vec<(i32, &'a Note)>,
    up: bool,
    value: NoteValue,
}

impl Placed<'_> {
    fn low(&self) -> i32 {
        self.positions.first().map_or(4, |p| p.0)
    }

    fn high(&self) -> i32 {
        self.positions.last().map_or(4, |p| p.0)
    }

    fn scale(&self) -> f32 {
        if self.event.grace || self.event.cue { 0.65 } else { 1.0 }
    }

    fn stem_x(&self) -> f32 {
        self.x + if self.up { HEAD * self.scale() - 0.06 } else { 0.06 }
    }

    /// The end of a stem that no beam fixes.
    fn stem_end(&self, top: f32) -> f32 {
        let length = STEM * self.scale() + (f32::from(glyph::hooks(self.value)) - 2.0).max(0.0) * 0.8;
        // Stems far outside the staff reach the middle line.
        if self.up { (y_of(top, self.high()) - length).min(y_of(top, 4)) } else { (y_of(top, self.low()) + length).max(y_of(top, 4)) }
    }

    fn has_stem(&self) -> bool {
        !self.positions.is_empty() && !matches!(self.value, NoteValue::Maxima | NoteValue::Long | NoteValue::Breve | NoteValue::Whole)
    }
}

/// What the notes of one staff in one measure are drawn with.
pub struct StaffNotes<'a> {
    pub top: f32,
    /// x of each event's column, parallel to the events handed to [`draw`].
    pub xs: Vec<f32>,
    /// The clef in force at each event.
    pub clefs: Vec<Clef>,
    pub events: Vec<&'a Event>,
    pub width: f32,
    pub left: f32,
    /// How many measures of rest a measure rest here stands for; 0 or 1 for itself.
    pub rest_count: u32,
    /// Events of this staff beamed to notes of another staff, and whether their stems go up.
    /// Their stems and beams are drawn by the caller, which sees both staves.
    pub crossed: Vec<(&'a Event, bool)>,
}

/// An event's head and stem ends, for curves drawn across measures.
pub struct Anchored<'a> {
    pub event: &'a Event,
    pub points: Vec<(Pitch, Point)>,
    /// Every notehead, pitched or not, with its middle.
    pub heads: Vec<(&'a Note, f32, f32)>,
    pub outer: Point,
    /// The height of a mark over the note.
    pub over: f32,
    /// Where a slur that goes over the notes ends here, whichever way the stem points.
    pub crown: Point,
    /// How high and how low the note's articulations and fermatas reach, if it has any.
    pub marks: Option<(f32, f32)>,
}

fn value_of(event: &Event) -> NoteValue {
    event.value.unwrap_or(NoteValue::Quarter)
}

fn is_measure_rest(event: &Event) -> bool {
    event.notes.is_empty() && event.value.is_none()
}

fn stem_directions<'a>(staff: &StaffNotes<'a>) -> BTreeMap<&'a str, bool> {
    let mut voices: BTreeMap<&'a str, ()> = BTreeMap::new();
    for event in staff.events.iter().filter(|e| !e.notes.is_empty() && !e.hidden) {
        voices.insert(event.voice.as_str(), ());
    }
    if voices.len() < 2 {
        return BTreeMap::new();
    }
    voices.keys().enumerate().map(|(i, v)| (*v, i == 0)).collect()
}

fn place<'a>(staff: &StaffNotes<'a>) -> Vec<Placed<'a>> {
    let forced = stem_directions(staff);
    let mut placed: Vec<Placed> = staff
        .events
        .iter()
        .zip(&staff.xs)
        .zip(&staff.clefs)
        .map(|((event, x), clef)| {
            let mut positions: Vec<(i32, &Note)> = event.notes.iter().map(|n| (clef.position(n.pitch), n)).collect();
            positions.sort_by_key(|p| p.0);
            Placed { event, x: *x, positions, up: true, value: value_of(event) }
        })
        .collect();
    for i in 0..placed.len() {
        let up = match placed.get(i) {
            Some(p) if p.event.stem_up.is_some() => p.event.stem_up.unwrap_or(true),
            Some(p) if p.event.grace => true,
            Some(p) => forced.get(p.event.voice.as_str()).copied().unwrap_or_else(|| p.low() + p.high() < 8),
            None => true,
        };
        if let Some(p) = placed.get_mut(i) {
            p.up = staff.crossed.iter().find(|c| std::ptr::eq(c.0, p.event)).map_or(up, |c| c.1);
        }
    }
    placed
}

/// Index runs of the events that share a primary beam.
fn beam_groups(placed: &[Placed], crossed: &[(&Event, bool)]) -> Vec<Vec<usize>> {
    let mut open: BTreeMap<(&str, bool), Vec<usize>> = BTreeMap::new();
    let mut groups = Vec::new();
    for (i, p) in placed.iter().enumerate() {
        if crossed.iter().any(|c| std::ptr::eq(c.0, p.event)) {
            continue;
        }
        let Some(beam) = p.event.beams.iter().find(|b| b.number == 1) else { continue };
        let key = (p.event.voice.as_str(), p.event.grace);
        if beam.kind == "begin" {
            open.insert(key, vec![i]);
        } else if let Some(group) = open.get_mut(&key) {
            group.push(i);
        }
        if beam.kind == "end"
            && let Some(group) = open.remove(&key)
            && group.len() > 1
        {
            groups.push(group);
        }
    }
    groups
}

/// The beam as a line: its y at `x`.
#[derive(Clone, Copy)]
struct BeamLine {
    x0: f32,
    y0: f32,
    slope: f32,
}

impl BeamLine {
    fn y(&self, x: f32) -> f32 {
        self.y0 + (x - self.x0) * self.slope
    }
}

fn beam_line(members: &[&Placed], top: f32, up: bool) -> Option<BeamLine> {
    let (first, last) = (members.first()?, members.last()?);
    let (x0, x1) = (first.stem_x(), last.stem_x());
    let slope = ((last.stem_end(top) - first.stem_end(top)) / (x1 - x0).max(1.0)).clamp(-0.2, 0.2);
    let mut line = BeamLine { x0, y0: first.stem_end(top), slope };
    // Move the beam out until every stem is long enough.
    for m in members {
        let need = m.stem_end(top);
        let at = line.y(m.stem_x());
        if up && at > need {
            line.y0 -= at - need;
        } else if !up && at < need {
            line.y0 += need - at;
        }
    }
    Some(line)
}

fn beam_shape(line: BeamLine, x0: f32, x1: f32, offset: f32, thickness: f32) -> Item {
    let (a, b) = (line.y(x0) + offset, line.y(x1) + offset);
    Item::Polygon(vec![(x0, a), (x1, b), (x1, b + thickness), (x0, a + thickness)])
}

/// Draws the beams of one group and sets the stem ends of its members.
fn draw_beam(placed: &mut [Placed], group: &[usize], top: f32, ends: &mut BTreeMap<usize, f32>, out: &mut Vec<Item>) {
    let sum: i32 = group.iter().filter_map(|i| placed.get(*i)).map(|p| p.low() + p.high() - 8).sum();
    let forced = group.iter().filter_map(|i| placed.get(*i)).map(|p| p.up).collect::<Vec<_>>();
    let same = forced.windows(2).all(|w| w.first() == w.last());
    let up = if same { forced.first().copied().unwrap_or(true) } else { sum < 0 };
    for i in group {
        if let Some(p) = placed.get_mut(*i) {
            p.up = up;
        }
    }
    let members: Vec<&Placed> = group.iter().filter_map(|i| placed.get(*i)).collect();
    let Some(line) = beam_line(&members, top, up) else { return };
    for (i, m) in group.iter().zip(&members) {
        ends.insert(*i, line.y(m.stem_x()));
    }
    let scale = members.first().map_or(1.0, |m| m.scale());
    let thickness = BEAM * scale;
    let inward = if up { BEAM_GAP * scale } else { -BEAM_GAP * scale };
    let base = if up { 0.0 } else { -thickness };
    for level in 1..=5u8 {
        let offset = base + inward * f32::from(level - 1);
        let has = |m: &&Placed| glyph::hooks(m.value) >= level;
        let mut start = None;
        for (i, m) in members.iter().enumerate() {
            if !has(m) {
                continue;
            }
            let next = members.get(i + 1).is_some_and(has);
            let previous = i.checked_sub(1).and_then(|j| members.get(j)).is_some_and(has);
            match (previous, next) {
                (false, true) => start = Some(m.stem_x()),
                (true, false) => {
                    if let Some(x0) = start.take() {
                        out.push(beam_shape(line, x0, m.stem_x(), offset, thickness));
                    }
                }
                (false, false) => {
                    // A lone short beam points into the group.
                    let x = m.stem_x();
                    let to = if i == 0 { x + 1.0 } else { x - 1.0 };
                    out.push(beam_shape(line, x.min(to), x.max(to), offset, thickness));
                }
                (true, true) => {}
            }
        }
    }
}

fn ledgers(p: &Placed, top: f32, out: &mut Vec<Item>) {
    let above = ((p.high() - 8) / 2).clamp(0, MAX_LEDGERS);
    let below = (-p.low() / 2).clamp(0, MAX_LEDGERS);
    let positions = (1..=above).map(|i| 8 + 2 * i).chain((1..=below).map(|i| -2 * i));
    for position in positions {
        let y = y_of(top, position);
        out.push(Item::Line { x1: p.x - 0.35, y1: y, x2: p.x + HEAD * p.scale() + 0.35, y2: y, width: 0.16 });
    }
}

fn fills_bar(event: &Event, staff: &StaffNotes) -> bool {
    let alone = staff.events.iter().filter(|e| e.voice == event.voice).count() == 1;
    is_measure_rest(event) || (alone && event.onset == craft_notation::Time::ZERO && event.value == Some(NoteValue::Whole))
}

/// The bar across a measure that stands for several, with their number over it.
fn long_rest(staff: &StaffNotes, out: &mut Vec<Item>) -> (f32, f32) {
    let (left, right) = (staff.left + 1.5, staff.left + staff.width - 1.5);
    let middle = y_of(staff.top, 4);
    out.push(Item::Line { x1: left, y1: middle, x2: right, y2: middle, width: 0.7 });
    for x in [left, right] {
        out.push(Item::Line { x1: x, y1: y_of(staff.top, 6), x2: x, y2: y_of(staff.top, 2), width: 0.16 });
    }
    let digits: Vec<u32> = staff.rest_count.min(9999).to_string().chars().filter_map(|c| c.to_digit(10)).collect();
    let from = staff.left + staff.width / 2.0 - digits.len() as f32 * 0.85;
    for (i, digit) in digits.iter().enumerate() {
        out.push(Item::Glyph { x: from + i as f32 * 1.7, y: staff.top - 1.6, code: glyph::time_digit(*digit), scale: 1.0 });
    }
    (staff.left + staff.width / 2.0, middle)
}

/// How far a rest leaves the middle of the staff to clear another voice sounding at the same
/// time: up for the first voice, down for the others.
fn rest_shift(rest: &Event, staff: &StaffNotes) -> i32 {
    let end = |e: &Event| e.onset.checked_add(e.duration).unwrap_or(e.onset);
    let mut beside =
        staff.events.iter().filter(|e| !e.hidden && !e.grace && e.voice != rest.voice && e.onset < end(rest) && rest.onset < end(e)).peekable();
    if beside.peek().is_none() {
        0
    } else if beside.all(|e| rest.voice < e.voice) {
        4
    } else {
        -4
    }
}

/// Draws a rest and returns its middle.
fn rest(p: &Placed, staff: &StaffNotes, out: &mut Vec<Item>) -> (f32, f32) {
    let full = fills_bar(p.event, staff);
    if full && staff.rest_count > 1 {
        return long_rest(staff, out);
    }
    let whole = full || p.value == NoteValue::Whole;
    let value = if whole { NoteValue::Whole } else { p.value };
    let x = if full { staff.left + staff.width / 2.0 - 0.6 } else { p.x };
    let position = if value == NoteValue::Whole { 6 } else { 4 } + rest_shift(p.event, staff);
    out.push(Item::Glyph { x, y: y_of(staff.top, position), code: glyph::rest(value), scale: p.scale() });
    let shift = position - if value == NoteValue::Whole { 6 } else { 4 };
    for d in 0..p.event.dots.min(3) {
        out.push(Item::Glyph { x: x + 1.6 + f32::from(d) * 0.6, y: y_of(staff.top, 5 + shift), code: glyph::DOT, scale: 1.0 });
    }
    (x + 0.6, y_of(staff.top, 4 + shift))
}

fn heads<'a>(p: &Placed<'a>, top: f32, out: &mut Vec<Item>, drawn: &mut Vec<(&'a Note, f32, f32)>) -> Vec<(Pitch, Point)> {
    let mut points = Vec::new();
    let mut previous = None;
    let mut shifted = false;
    for (position, note) in &p.positions {
        // Notes a step apart cannot share a column.
        shifted = previous.is_some_and(|q: i32| position - q == 1) && !shifted;
        previous = Some(*position);
        let x = p.x + if shifted { HEAD * p.scale() * if p.up { 1.0 } else { -1.0 } } else { 0.0 };
        let y = y_of(top, *position);
        out.push(Item::Glyph { x, y, code: glyph::notehead(p.value), scale: p.scale() });
        drawn.push((note, x + HEAD * p.scale() / 2.0, y));
        if let Some(code) = note.accidental.as_deref().and_then(glyph::accidental) {
            out.push(Item::Glyph { x: p.x - 1.25 * p.scale(), y, code, scale: p.scale() });
        }
        for d in 0..p.event.dots.min(3) {
            let dot_y = if position % 2 == 0 { y - 0.5 } else { y };
            let code = glyph::DOT;
            out.push(Item::Glyph { x: p.x + HEAD + 0.4 + f32::from(d) * 0.6, y: dot_y, code, scale: 1.0 });
        }
        if let Some(pitch) = note.pitch {
            points.push((pitch, Point { x: x + HEAD / 2.0, y, stem_up: p.up }));
        }
    }
    points
}

fn stem(p: &Placed, top: f32, beam_end: Option<f32>, out: &mut Vec<Item>) {
    if !p.has_stem() {
        return;
    }
    let x = p.stem_x();
    let start = y_of(top, if p.up { p.low() } else { p.high() });
    let end = beam_end.unwrap_or_else(|| p.stem_end(top));
    out.push(Item::Line { x1: x, y1: start, x2: x, y2: end, width: 0.12 });
    if beam_end.is_none()
        && let Some(code) = glyph::flag(glyph::hooks(p.value), p.up)
    {
        out.push(Item::Glyph { x: x - 0.06, y: end, code, scale: p.scale() });
    }
    if p.event.grace && beam_end.is_none() {
        let y = end + if p.up { 1.3 } else { -1.3 };
        out.push(Item::Line { x1: x - 0.6, y1: y + 0.5, x2: x + 0.8, y2: y - 0.5, width: 0.1 });
    }
}

/// Where the first mark over a note goes: over the staff, the head and a stem that points up.
fn over(p: &Placed, top: f32, beam_end: Option<f32>) -> f32 {
    let head = y_of(top, p.high().max(8));
    let stem = if p.up && p.has_stem() { beam_end.unwrap_or_else(|| p.stem_end(top)) } else { head };
    head.min(stem) - 1.2
}

fn articulations(p: &Placed, top: f32, beam_end: Option<f32>, out: &mut Vec<Item>) {
    let above = !p.up;
    let mut step = 0.0;
    // The bracket and number of a tuplet run where the first mark over a note would go.
    let tuplet = if p.event.tuplet.is_some() { 1.7 } else { 0.0 };
    // Nearest the note first: the dot and the line, then the accents, the ornaments, the signs
    // of the bow and, outermost, the fermata.
    let mut names: Vec<&String> = p.event.articulations.iter().collect();
    names.sort_by_key(|name| layer(name));
    for (nth, name) in names.iter().enumerate() {
        // Exporters may write the same mark twice.
        if names.iter().take(nth).any(|earlier| earlier == name) {
            continue;
        }
        // A tremolo crosses the stem, or stands over a note that has none.
        if name.starts_with("tremolo-") {
            let Some(code) = glyph::articulation(name, above) else { continue };
            let (x, y) = if p.has_stem() {
                let tip = y_of(top, if p.up { p.high() } else { p.low() });
                (p.stem_x(), if p.up { tip - 1.8 } else { tip + 1.8 })
            } else {
                (p.x + HEAD / 2.0, y_of(top, p.high()) - 1.8)
            };
            out.push(Item::Glyph { x, y, code, scale: p.scale() });
            continue;
        }
        if let Some(finger) = name.strip_prefix("fingering-") {
            let y = over(p, top, beam_end) - step - tuplet;
            out.push(Item::Text { x: p.x + HEAD / 2.0, y, size: 1.4, anchor: Anchor::Middle, bold: false, italic: false, text: finger.to_string() });
            step += 1.3;
            continue;
        }
        // A turned-over fermata hangs under the staff and the note.
        if name.starts_with("fermata") && name.ends_with("-below") {
            let Some(code) = glyph::articulation(name, false) else { continue };
            out.push(Item::Glyph { x: p.x, y: y_of(top, p.low().min(0)) + 1.2, code, scale: 1.0 });
            continue;
        }
        // A slide into or out of a note stands beside its head.
        let beside = match name.as_str() {
            "scoop" | "plop" => Some(-1.5),
            "doit" | "falloff" => Some(HEAD + 0.3),
            _ => None,
        };
        if let Some(dx) = beside {
            let Some(code) = glyph::articulation(name, above) else { continue };
            out.push(Item::Glyph { x: p.x + dx, y: y_of(top, p.high()), code, scale: 1.0 });
            continue;
        }
        let high = name.starts_with("fermata")
            || matches!(
                name.as_str(),
                "up-bow"
                    | "down-bow"
                    | "harmonic"
                    | "stopped"
                    | "breath-mark"
                    | "caesura"
                    | "strong-accent"
                    | "trill-mark"
                    | "turn"
                    | "delayed-turn"
                    | "inverted-turn"
                    | "delayed-inverted-turn"
                    | "inverted-mordent"
                    | "mordent"
                    | "vertical-turn"
                    | "shake"
            );
        let Some(code) = glyph::articulation(name, above || high) else { continue };
        let y = if high {
            over(p, top, beam_end) - step - tuplet
        } else if above {
            y_of(top, p.high()) - 1.0 - step
        } else {
            y_of(top, p.low()) + 1.0 + step
        };
        // A breath, a break and a delayed turn come after the note.
        let x = if matches!(name.as_str(), "breath-mark" | "caesura" | "delayed-turn" | "delayed-inverted-turn") { p.x + 2.0 } else { p.x };
        out.push(Item::Glyph { x, y, code, scale: 1.0 });
        step += height(name);
    }
}

/// How far from the note a mark is drawn among the others on it.
fn layer(name: &str) -> u8 {
    match name {
        "staccato" | "staccatissimo" | "spiccato" => 0,
        "tenuto" | "detached-legato" => 1,
        "accent" => 2,
        "strong-accent" => 3,
        "up-bow" | "down-bow" | "harmonic" | "stopped" => 5,
        _ if name.starts_with("fermata") => 6,
        _ => 4,
    }
}

/// The room a mark takes above or below the one before it, in staff spaces.
fn height(name: &str) -> f32 {
    match layer(name) {
        0 | 1 => 0.8,
        2 => 1.1,
        3 | 4 => 1.4,
        _ => 1.6,
    }
}

/// The top and bottom of the marks drawn over or under the note at `x`. One that follows the
/// note, such as a breath mark, is out of the way of its slurs.
fn reach(marks: &[Item], x: f32) -> Option<(f32, f32)> {
    let heights = marks.iter().filter_map(|item| match item {
        Item::Glyph { x: at, y, code, .. } if (x - 0.5..x + 0.5).contains(at) && !('\u{E220}'..='\u{E222}').contains(code) => Some(*y),
        _ => None,
    });
    heights.fold(None, |found, y| {
        let (top, bottom) = found.unwrap_or((f32::MAX, f32::MIN));
        Some((top.min(y - 1.1), bottom.max(y + 1.1)))
    })
}

/// The note's written value in 1024ths of a whole note, dots included.
fn written_length(p: &Placed) -> u32 {
    let base: u32 = match p.value {
        NoteValue::Maxima => 8192,
        NoteValue::Long => 4096,
        NoteValue::Breve => 2048,
        NoteValue::Whole => 1024,
        NoteValue::Half => 512,
        NoteValue::Quarter => 256,
        NoteValue::Eighth => 128,
        NoteValue::N16 => 64,
        NoteValue::N32 => 32,
        NoteValue::N64 => 16,
        NoteValue::N128 => 8,
        NoteValue::N256 => 4,
        NoteValue::N512 => 2,
        NoteValue::N1024 => 1,
    };
    (0..p.event.dots.min(3)).fold(base, |sum, d| sum + (base >> (d + 1)))
}

/// How many strokes a tremolo between two notes has, if the event starts or stops one.
fn tremolo(event: &Event, end: &str) -> Option<u8> {
    event.articulations.iter().find_map(|a| a.strip_prefix("tremolo-")?.strip_prefix(end)?.strip_prefix('-')?.parse().ok())
}

/// The strokes between the two notes of a tremolo, along their stems or, without stems,
/// between their heads.
fn tremolos(placed: &[Placed], top: f32, ends: &BTreeMap<usize, f32>, out: &mut Vec<Item>) {
    for (i, first) in placed.iter().enumerate().filter(|(_, p)| !p.event.hidden && !p.positions.is_empty()) {
        let Some(strokes) = tremolo(first.event, "start") else { continue };
        let Some((j, second)) = placed.iter().enumerate().skip(i + 1).find(|(_, q)| q.event.voice == first.event.voice) else { continue };
        if tremolo(second.event, "stop").is_none() || second.positions.is_empty() {
            continue;
        }
        // Where the outermost stroke meets a note, and which way the next ones lie.
        let end = |k: usize, p: &Placed| {
            if p.has_stem() {
                let tip = ends.get(&k).copied().unwrap_or_else(|| p.stem_end(top));
                (p.stem_x(), tip, if p.up { 1.0 } else { -1.0 })
            } else {
                (p.x + HEAD / 2.0, y_of(top, p.high()) - 0.4, 1.0)
            }
        };
        let ((x1, y1, way), (x2, y2, _)) = (end(i, first), end(j, second));
        let inset = if first.has_stem() { 0.6 } else { 1.3 };
        let (left, right) = (x1 + inset, (x2 - inset).max(x1 + inset + 0.5));
        let slope = if x2 > x1 { (y2 - y1) / (x2 - x1) } else { 0.0 };
        for stroke in 0..strokes.min(3) {
            let at = |x: f32| y1 + slope * (x - x1) + way * (0.3 + 0.8 * f32::from(stroke));
            out.push(Item::Polygon(vec![(left, at(left)), (right, at(right)), (right, at(right) + 0.45), (left, at(left) + 0.45)]));
        }
    }
}

/// Numbers over (or under) runs of tuplet notes.
fn tuplets(placed: &[Placed], top: f32, beams: &[Vec<usize>], ends: &BTreeMap<usize, f32>, out: &mut Vec<Item>) {
    let mut open: BTreeMap<&str, (u32, Vec<usize>)> = BTreeMap::new();
    for (i, p) in placed.iter().enumerate() {
        let voice = p.event.voice.as_str();
        // The two notes of a tremolo share their time and carry no number for it.
        let shares = tremolo(p.event, "start").is_some() || tremolo(p.event, "stop").is_some();
        let Some((actual, _)) = p.event.tuplet.filter(|t| t.0 > 0 && !p.event.hidden && !shares) else {
            open.remove(voice);
            continue;
        };
        let run = open.entry(voice).or_insert((0, Vec::new()));
        run.0 = run.0.saturating_add(written_length(p));
        run.1.push(i);
        // The group is full when its written notes make `actual` equal parts. Durations are
        // not used: exporters round them (85 + 85 + 86 for a beat of 256).
        // One of those parts has to be there as a note, or three quarters of a sextuplet
        // would pass for six eighths.
        let part = run.0 / actual;
        if !run.0.is_multiple_of(actual) || !part.is_power_of_two() || !run.1.iter().filter_map(|i| placed.get(*i)).any(|p| written_length(p) <= part)
        {
            continue;
        }
        let Some((_, members)) = open.remove(voice) else { continue };
        let found: Vec<&Placed> = members.iter().filter_map(|i| placed.get(*i)).collect();
        let (Some(first), Some(last)) = (found.first(), found.last()) else { continue };
        let beamed = beams.contains(&members);
        // A bracket goes above the staff unless another voice needs that side.
        let shared = placed.iter().any(|p| p.event.voice != first.event.voice && !p.event.hidden);
        let up = first.up || (!beamed && !shared);
        let edge = members
            .iter()
            .filter_map(|i| {
                placed.get(*i).map(|p| match ends.get(i) {
                    Some(end) if p.up == up => *end,
                    _ if p.positions.is_empty() => top,
                    _ if p.up == up => p.stem_end(top),
                    _ => y_of(top, p.high()).min(top),
                })
            })
            .fold(if up { f32::MAX } else { f32::MIN }, |a, b| if up { a.min(b) } else { a.max(b) });
        let middle = (first.stem_x() + last.stem_x()) / 2.0;
        // A beam of exactly these notes shows the group by itself.
        if !beamed {
            let y = if up { edge - 1.1 } else { edge + 1.1 };
            let hook = if up { 0.7 } else { -0.7 };
            let (left, right) = (first.x, last.x + HEAD);
            for (x1, x2, tip) in [(left, middle - 1.0, left), (middle + 1.0, right, right)] {
                out.push(Item::Line { x1, y1: y, x2: x2.max(x1), y2: y, width: 0.12 });
                out.push(Item::Line { x1: tip, y1: y, x2: tip, y2: y + hook, width: 0.12 });
            }
        }
        let y = match (beamed, up) {
            (true, true) => edge - 0.6,
            (true, false) => edge + 1.8,
            (false, true) => edge - 0.5,
            (false, false) => edge + 1.7,
        };
        out.push(Item::Glyph { x: middle - 0.4, y, code: glyph::tuplet_digit(actual), scale: 1.0 });
    }
}

fn lyrics(p: &Placed, (baseline, size): (f32, f32), out: &mut Vec<Item>) {
    for (line, lyric) in p.event.lyrics.iter().take(4).enumerate() {
        let hyphen = matches!(lyric.syllabic.as_str(), "begin" | "middle");
        let text = if hyphen { format!("{} -", lyric.text) } else { lyric.text.clone() };
        let y = baseline + line as f32 * 1.125 * size;
        out.push(Item::Text { x: p.x + 0.6, y, size, anchor: Anchor::Middle, bold: false, italic: false, text });
    }
}

/// Draws one staff's events and returns where curves can attach to them.
pub fn draw<'a>(staff: &StaffNotes<'a>, lyric: (f32, f32), out: &mut Vec<Item>, rests: &mut Vec<(&'a Event, f32, f32)>) -> Vec<Anchored<'a>> {
    let mut placed = place(staff);
    let mut ends = BTreeMap::new();
    let beams = beam_groups(&placed, &staff.crossed);
    for group in &beams {
        draw_beam(&mut placed, group, staff.top, &mut ends, out);
    }
    let mut anchored = Vec::new();
    for (i, p) in placed.iter().enumerate() {
        if p.event.hidden {
            continue;
        }
        lyrics(p, lyric, out);
        if p.positions.is_empty() {
            let (x, y) = rest(p, staff, out);
            rests.push((p.event, x, y));
            articulations(p, staff.top, None, out);
            continue;
        }
        ledgers(p, staff.top, out);
        let mut drawn = Vec::new();
        let points = heads(p, staff.top, out, &mut drawn);
        if !staff.crossed.iter().any(|c| std::ptr::eq(c.0, p.event)) {
            stem(p, staff.top, ends.get(&i).copied(), out);
        }
        let before = out.len();
        articulations(p, staff.top, ends.get(&i).copied(), out);
        let marks = reach(out.get(before..).unwrap_or_default(), p.x);
        // The slur end sits on the side away from the stem.
        let y = y_of(staff.top, if p.up { p.low() } else { p.high() }) + if p.up { 0.8 } else { -0.8 };
        anchored.push(Anchored {
            event: p.event,
            points,
            heads: drawn,
            outer: Point { x: p.x + HEAD / 2.0, y, stem_up: p.up },
            over: over(p, staff.top, ends.get(&i).copied()),
            crown: Point {
                x: p.x + HEAD / 2.0,
                y: if p.up && p.has_stem() {
                    ends.get(&i).copied().unwrap_or_else(|| p.stem_end(staff.top)) - 0.5
                } else {
                    y_of(staff.top, p.high()) - 0.8
                },
                stem_up: false,
            },
            marks,
        });
    }
    tremolos(&placed, staff.top, &ends, out);
    tuplets(&placed, staff.top, &beams, &ends, out);
    anchored
}
