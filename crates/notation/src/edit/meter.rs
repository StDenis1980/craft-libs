//! Changing the meter of measures that have music.
//!
//! [`MeterChange`] says what is wanted, [`Editor::preview_meter_change`] says what it would do
//! without doing it, and [`Editor::change_meter`] does it as one step to take back. Both go
//! through the same function, so the preview is what the change then does.

use std::collections::BTreeSet;
use std::ops::Range;

use super::{EditError, Editor};
use crate::Time;
use crate::measures::measure_ranges;
use crate::rebar::{self, Count, Fail, Remainder};
use crate::signs::{children, set_attribute};

/// What a change of meter does to the music.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeterMode {
    /// Only the sign changes: the measures, the notes and their lengths stay as they are.
    SignatureOnly,
    /// The music is counted again into measures of the new meter. A note that crosses a new
    /// bar line is tied over it; nothing else about the music changes.
    Regroup,
    /// The music is made longer or shorter by `ratio` (a written eighth becomes a quarter at
    /// 2/1), then counted again into measures of the new meter. For now the ratios are 2, 4,
    /// 1/2 and 1/4.
    Scale,
}

/// What to do with music left over after the last whole measure of the new meter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leftover {
    /// Stop and say how much is left. A last measure that was short in the file already stays
    /// short without asking.
    #[default]
    Block,
    /// Fill the last measure with rests.
    Pad,
    /// Leave the last measure as short as its music.
    Short,
}

/// What to do when the passage has a change of meter of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InnerMeters {
    /// Refuse, and say where they are.
    #[default]
    Ask,
    /// The whole passage takes the new meter; the signs in it go.
    Single,
    /// The passage ends where the next change of meter begins.
    UntilNext,
}

/// A change of meter asked for. Measures count from 0, and `to` is the last one that changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeterChange {
    pub mode: MeterMode,
    pub beats: u8,
    pub beat_type: u8,
    pub from: usize,
    /// The last measure of the passage; `None` for the end of the score.
    pub to: Option<usize>,
    pub inner: InnerMeters,
    /// Go on although some measures do not fill the new meter. Nothing is cut or padded.
    pub allow_mismatch: bool,
    /// For [`MeterMode::Regroup`] and [`MeterMode::Scale`].
    pub leftover: Leftover,
    /// For [`MeterMode::Scale`]: how many times longer the music becomes, as (times, per).
    pub ratio: (u32, u32),
    /// For [`MeterMode::Scale`]: tempo marks in the passage follow, so the music sounds as
    /// fast as before.
    pub preserve_tempo: bool,
}

/// What a change of meter does, or would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeterPlan {
    pub from: usize,
    /// The last measure that changes, after `inner` was applied.
    pub to: usize,
    pub measures_before: usize,
    pub measures_after: usize,
    /// How many measures do not have the length of the new meter. A pickup that opens the score
    /// and a short last measure do not count.
    pub mismatched: usize,
    /// The first of them.
    pub first_mismatch: Option<usize>,
    /// Signs of meter of the passage that are taken away.
    pub removed_signs: usize,
    /// Whether the meter that stood before is put back after the passage.
    pub restored: bool,
    /// The passage has this meter already: nothing would change.
    pub unchanged: bool,
    /// The last measure of the passage is shorter than the meter.
    pub short_last: bool,
    /// Rests were added to fill the last measure.
    pub padded: bool,
    /// Tempo marks of the passage that were carried over to the new lengths.
    pub tempo_marks: usize,
}

/// Why a change of meter was not made. Measures count from 0.
#[derive(Debug, thiserror::Error)]
pub enum MeterError {
    #[error("this meter cannot be written: the beats are 1 to 32 and the unit 1, 2, 4, 8, 16 or 32")]
    BadMeter,
    #[error("the measures asked for are not in the score")]
    BadRange,
    #[error("the score cannot be read for this change")]
    Unreadable,
    #[error("the instruments have different numbers of measures")]
    PartsDiffer,
    #[error("the passage has {count} changes of meter of its own, the first at measure {}", .first + 1)]
    InnerMeters { count: usize, first: usize },
    #[error("{count} measures do not fill the new meter, the first is measure {}", .first + 1)]
    Mismatch { count: usize, first: usize },
    #[error("only the ratios 2, 4, 1/2 and 1/4 are possible for now")]
    BadRatio,
    #[error("a note or a length in measure {} cannot be written that much longer or shorter", .measure + 1)]
    Unwritable { measure: usize },
    #[error("measure {} holds more than its meter", .measure + 1)]
    Overfull { measure: usize },
    #[error("measure {} holds less than its meter, and music follows it", .measure + 1)]
    Incomplete { measure: usize },
    #[error("{num}/{den} of a whole note is left after the last whole measure")]
    Leftover { num: u64, den: u64 },
    #[error("something in instrument {} cannot move to the new bar lines: a tuplet, repeat or double bar, or a sign this does not know", .part + 1)]
    Unmovable { part: usize },
    #[error(transparent)]
    Edit(#[from] EditError),
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let rest = xml.split_once(&format!("<{name}>"))?.1;
    Some(rest.split_once(&format!("</{name}>"))?.0.trim())
}

fn number(xml: &str, name: &str) -> Option<i64> {
    tag(xml, name)?.parse().ok()
}

/// The `<time>` elements in the attributes of a measure, as ranges in it.
fn times(measure: &str) -> Option<Vec<Range<usize>>> {
    let mut found = Vec::new();
    for (name, range) in children(measure)? {
        if name != "attributes" {
            continue;
        }
        let block = measure.get(range.clone())?;
        for (inner, at) in children(block)? {
            if inner == "time" {
                found.push(range.start + at.start..range.start + at.end);
            }
        }
    }
    Some(found)
}

/// The beats and the unit of a `<time>` element; added beats (`3+2`) count together.
fn signature(element: &str) -> Option<(i64, i64)> {
    let beats = tag(element, "beats")?.split('+').try_fold(0i64, |sum, b| sum.checked_add(b.trim().parse().ok()?))?;
    Some((beats, number(element, "beat-type")?))
}

/// How long the music of a measure is: the furthest any voice goes, in divisions.
fn length_of(measure: &str) -> Option<i64> {
    let (mut cursor, mut furthest) = (0i64, 0i64);
    for (name, range) in children(measure)? {
        let xml = measure.get(range)?;
        let duration = number(xml, "duration").unwrap_or(0).clamp(0, 1 << 40);
        match name.as_str() {
            "backup" => cursor = cursor.checked_sub(duration)?,
            "forward" => cursor = cursor.checked_add(duration)?,
            "note" if !xml.contains("<chord") && !xml.contains("<grace") => cursor = cursor.checked_add(duration)?,
            _ => {}
        }
        furthest = furthest.max(cursor);
    }
    Some(furthest)
}

/// What one part says about each of its measures.
struct Scan {
    /// The own `<time>` of the measure, as written.
    own: Option<String>,
    /// The meter in force from this measure, as written.
    in_force: Option<String>,
    length: Option<Time>,
    pickup: bool,
}

fn scan(text: &str, measures: &[Range<usize>]) -> Result<Vec<Scan>, MeterError> {
    let (mut divisions, mut in_force) = (1i64, None::<String>);
    let mut out = Vec::with_capacity(measures.len());
    for range in measures {
        let measure = text.get(range.clone()).ok_or(MeterError::Unreadable)?;
        divisions = number(measure, "divisions").unwrap_or(divisions);
        let own = times(measure).ok_or(MeterError::Unreadable)?.first().and_then(|r| measure.get(r.clone())).map(str::to_string);
        if own.is_some() {
            in_force.clone_from(&own);
        }
        let length = length_of(measure).and_then(|l| Time::new(u64::try_from(l).ok()?, u64::try_from(divisions.checked_mul(4)?).ok()?));
        let pickup = measure.split('>').next().is_some_and(|open| open.contains("implicit=\"yes\""));
        out.push(Scan { own, in_force: in_force.clone(), length, pickup });
    }
    Ok(out)
}

/// The text with the change made, and what it did. Nothing is written anywhere.
fn plan(text: &str, change: &MeterChange) -> Result<(String, MeterPlan), MeterError> {
    use MeterError::{BadMeter, BadRange, PartsDiffer, Unreadable};
    if !(1..=32).contains(&change.beats) || ![1, 2, 4, 8, 16, 32].contains(&change.beat_type) {
        return Err(BadMeter);
    }
    let scale = if change.mode == MeterMode::Scale { Some(ratio(change.ratio)?) } else { None };
    let parts = measure_ranges(text).ok_or(Unreadable)?;
    let count = parts.first().ok_or(Unreadable)?.len();
    if parts.iter().any(|p| p.len() != count) {
        return Err(PartsDiffer);
    }
    let last = count.checked_sub(1).ok_or(BadRange)?;
    let mut to = change.to.unwrap_or(last);
    if change.from > to || to > last {
        return Err(BadRange);
    }
    let scans = parts.iter().map(|measures| scan(text, measures)).collect::<Result<Vec<_>, _>>()?;
    let own_signs = |at: usize| scans.iter().any(|s| s.get(at).is_some_and(|m| m.own.is_some()));
    let inner: Vec<usize> = (change.from + 1..=to).filter(|&i| own_signs(i)).collect();
    let mut removed_signs = 0;
    match (change.inner, inner.first()) {
        (InnerMeters::Ask, Some(&first)) => return Err(MeterError::InnerMeters { count: inner.len(), first }),
        (InnerMeters::UntilNext, Some(&first)) => to = first - 1,
        (InnerMeters::Single, _) => removed_signs = inner.len(),
        _ => {}
    }
    let new_time = format!("<time><beats>{}</beats><beat-type>{}</beat-type></time>", change.beats, change.beat_type);
    let wanted = (i64::from(change.beats), i64::from(change.beat_type));
    let Some(full) = Time::new(u64::from(change.beats), u64::from(change.beat_type)) else { return Err(BadMeter) };

    if change.mode != MeterMode::SignatureOnly {
        return regroup(text, change, to, &scans, wanted, removed_signs, scale);
    }
    let mut mismatched = BTreeSet::new();
    let mut same = true;
    let mut restore = false;
    for scan in &scans {
        let now = scan.get(change.from).and_then(|m| m.in_force.as_deref()).and_then(signature);
        same &= now == Some(wanted);
        for i in change.from..=to {
            let Some(m) = scan.get(i) else { return Err(Unreadable) };
            let short_end = i == last && m.length.is_some_and(|l| l < full);
            let pickup = i == 0 && (m.pickup || m.length.is_some_and(|l| l < full));
            if m.length != Some(full) && !short_end && !pickup {
                mismatched.insert(i);
            }
        }
        // What stood at the end of the passage comes back after it.
        let after = scan.get(to + 1);
        let before = scan.get(to).and_then(|m| m.in_force.as_deref()).and_then(signature);
        if after.is_some_and(|m| m.own.is_none()) && before.is_some_and(|b| b != wanted) {
            restore = true;
        }
    }
    same &= removed_signs == 0;
    let mut result = MeterPlan {
        from: change.from,
        to,
        measures_before: count,
        measures_after: count,
        mismatched: mismatched.len(),
        first_mismatch: mismatched.first().copied(),
        removed_signs,
        restored: restore && !same,
        unchanged: same,
        short_last: false,
        padded: false,
        tempo_marks: 0,
    };
    if same {
        return Ok((text.to_string(), result));
    }
    if !mismatched.is_empty() && !change.allow_mismatch {
        return Err(MeterError::Mismatch { count: mismatched.len(), first: mismatched.first().copied().unwrap_or(change.from) });
    }

    let mut patches: Vec<(Range<usize>, String)> = Vec::new();
    for (measures, scan) in parts.iter().zip(&scans) {
        for i in change.from..=to + 1 {
            let (Some(range), Some(info)) = (measures.get(i), scan.get(i)) else { continue };
            let measure = text.get(range.clone()).ok_or(Unreadable)?;
            let new = if i == change.from {
                set_attribute(measure, "time", &new_time).ok_or(Unreadable)?
            } else if i <= to {
                if info.own.is_none() {
                    continue;
                }
                let mut new = measure.to_string();
                for at in times(measure).ok_or(Unreadable)?.into_iter().rev() {
                    new.replace_range(at, "");
                }
                new
            } else if result.restored && info.own.is_none() {
                let old = scan.get(to).and_then(|m| m.in_force.as_deref()).ok_or(Unreadable)?;
                set_attribute(measure, "time", old).ok_or(Unreadable)?
            } else {
                continue;
            };
            patches.push((range.clone(), new));
        }
    }
    patches.sort_by_key(|p| p.0.start);
    let mut out = text.to_string();
    for (range, new) in patches.into_iter().rev() {
        out.replace_range(range, &new);
    }
    result.unchanged = out == text;
    Ok((out, result))
}

/// (times, per) of a ratio asked for: 2, 4, 1/2 or 1/4.
fn ratio((times, per): (u32, u32)) -> Result<(u64, u64), MeterError> {
    match (times, per) {
        (2 | 4, 1) | (1, 2 | 4) => Ok((u64::from(times), u64::from(per))),
        (4, 2) => Ok((2, 1)),
        (2, 4) => Ok((1, 2)),
        _ => Err(MeterError::BadRatio),
    }
}

/// The passage with its music made longer or shorter by (times, per), and how many tempo
/// marks went with it.
fn scaled(text: &str, change: &MeterChange, to: usize, (times, per): (u64, u64)) -> Result<(String, usize), MeterError> {
    use MeterError::Unreadable;
    let steps = i32::try_from(times.max(per).ilog2()).map_err(|_| Unreadable)?;
    let shift = if times > per { steps } else { -steps };
    let mut work = text.to_string();
    // A shorter measure may need a finer count to the beat, in every part alike.
    if per > 1 {
        let parts = measure_ranges(text).map_or(0, |p| p.len());
        for part in 0..parts {
            work = crate::xml::rescale(&work, part, per).ok_or(Unreadable)?;
        }
    }
    let mut marks = 0;
    for measures in measure_ranges(&work.clone()).ok_or(Unreadable)?.iter().rev() {
        let mut here = 0;
        for i in (change.from..=to).rev() {
            let range = measures.get(i).ok_or(Unreadable)?;
            let measure = work.get(range.clone()).ok_or(Unreadable)?;
            let done = super::scale::measure(measure, times, per, shift, change.preserve_tempo).ok_or(MeterError::Unwritable { measure: i })?;
            here += done.tempo_marks;
            work.replace_range(range.clone(), &done.xml);
        }
        marks = marks.max(here);
    }
    Ok((work, marks))
}

fn failed(why: Fail) -> MeterError {
    match why {
        Fail::Unmovable(part) => MeterError::Unmovable { part },
        Fail::Overfull(measure) => MeterError::Overfull { measure },
        Fail::Incomplete(measure) => MeterError::Incomplete { measure },
        Fail::Remainder(num, den) => MeterError::Leftover { num, den },
    }
}

/// The measures counted again into the new meter.
fn regroup(
    text: &str,
    change: &MeterChange,
    to: usize,
    scans: &[Vec<Scan>],
    wanted: (i64, i64),
    removed_signs: usize,
    scale: Option<(u64, u64)>,
) -> Result<(String, MeterPlan), MeterError> {
    use MeterError::Unreadable;
    let parts = measure_ranges(text).ok_or(Unreadable)?;
    let count = parts.first().map_or(0, Vec::len);
    let same = removed_signs == 0
        && scale.is_none()
        && scans.iter().all(|s| s.get(change.from).and_then(|m| m.in_force.as_deref()).and_then(signature) == Some(wanted));
    let mut plan = MeterPlan {
        from: change.from,
        to,
        measures_before: count,
        measures_after: count,
        mismatched: 0,
        first_mismatch: None,
        removed_signs,
        restored: false,
        unchanged: same,
        short_last: false,
        padded: false,
        tempo_marks: 0,
    };
    if same {
        return Ok((text.to_string(), plan));
    }
    // What stood at the end of the passage comes back after it, where nothing else says.
    let back: Vec<Option<String>> = scans
        .iter()
        .map(|s| {
            let after = s.get(to + 1)?;
            let old = s.get(to)?.in_force.as_deref()?;
            (after.own.is_none() && signature(old) != Some(wanted)).then(|| old.to_string())
        })
        .collect();
    // The signs inside the passage go before the rest is counted.
    let mut stripped = text.to_string();
    for (measures, scan) in parts.iter().zip(scans).rev() {
        for i in (change.from + 1..=to).rev() {
            let (Some(range), Some(info)) = (measures.get(i), scan.get(i)) else { continue };
            if info.own.is_none() {
                continue;
            }
            let measure = text.get(range.clone()).ok_or(Unreadable)?;
            let mut new = measure.to_string();
            for at in times(measure).ok_or(Unreadable)?.into_iter().rev() {
                new.replace_range(at, "");
            }
            stripped.replace_range(range.clone(), &new);
        }
    }
    let (stripped, tempo_marks) = match scale {
        Some(by) => scaled(&stripped, change, to, by)?,
        None => (stripped, 0),
    };
    plan.tempo_marks = tempo_marks;
    let remainder = match change.leftover {
        Leftover::Block => Remainder::Block,
        Leftover::Pad => Remainder::Pad,
        Leftover::Short => Remainder::Short,
    };
    let (times, per) = scale.unwrap_or((1, 1));
    let how = Count {
        to: Some(to),
        remainder,
        strict: true,
        scale: (i64::try_from(times).map_err(|_| Unreadable)?, i64::try_from(per).map_err(|_| Unreadable)?),
    };
    let (mut out, done) = rebar::rebar_with(&stripped, change.from, (change.beats, change.beat_type), how).map_err(failed)?;
    plan.measures_after =
        usize::try_from(i64::try_from(count).map_err(|_| Unreadable)?.checked_add(done.grew).ok_or(Unreadable)?).map_err(|_| Unreadable)?;
    plan.short_last = done.short;
    plan.padded = done.padded;
    if back.iter().any(Option::is_some) {
        let after =
            usize::try_from(i64::try_from(to).map_err(|_| Unreadable)?.checked_add(done.grew).ok_or(Unreadable)? + 1).map_err(|_| Unreadable)?;
        let now = measure_ranges(&out).ok_or(Unreadable)?;
        for (measures, old) in now.iter().zip(&back).rev() {
            let (Some(range), Some(old)) = (measures.get(after), old) else { continue };
            let new = set_attribute(out.get(range.clone()).ok_or(Unreadable)?, "time", old).ok_or(Unreadable)?;
            out.replace_range(range.clone(), &new);
        }
        plan.restored = true;
    }
    plan.unchanged = out == text;
    Ok((out, plan))
}

impl Editor {
    /// What [`Editor::change_meter`] would do, without doing it.
    pub fn preview_meter_change(&self, change: &MeterChange) -> Result<MeterPlan, MeterError> {
        if !self.editable {
            return Err(EditError::Encoding.into());
        }
        plan(&self.text, change).map(|(_, plan)| plan)
    }

    /// Changes the meter of a passage, in every instrument at once, as one step to take back.
    /// A change that would leave the score as it is does nothing and adds no step.
    pub fn change_meter(&mut self, change: &MeterChange) -> Result<MeterPlan, MeterError> {
        if !self.editable {
            return Err(EditError::Encoding.into());
        }
        let (text, plan) = plan(&self.text, change)?;
        if !plan.unchanged {
            self.replace_all(text)?;
        }
        Ok(plan)
    }
}
