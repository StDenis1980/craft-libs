//! Where a player can turn the page: on a rest, or while a long note is held.
//!
//! A leaf is turned at the end of a right-hand (odd) page, so that is where a stretch with
//! nothing to play is wanted. [`page_turns`] lays a score out, and for each odd page that
//! does not end at such a stretch looks for an earlier measure to start the next page at.

use craft_notation::{ChangeKind, Measure, Score, Time};

use crate::{Error, Options, Page, engrave};

/// The least time a player needs for a turn, in quarter notes.
const MIN_FREE: f64 = 3.0;
/// A note this long (in quarter notes) lets the player turn for half its length.
const LONG_NOTE: f64 = 4.0;
/// How far back a page may be cut short: the break goes into the later half of its measures.
const LATEST_HALF: usize = 2;

/// A page break that is proposed.
#[derive(Clone, Debug, PartialEq)]
pub struct PageTurn {
    /// The right-hand page that now ends early, from 1.
    pub page: usize,
    /// The measure (from 0) the next page starts with.
    pub measure: usize,
    /// How much time there is to turn, in quarter notes.
    pub quarters: f64,
}

/// What [`page_turns`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageTurns {
    /// Breaks to make, in page order.
    pub proposed: Vec<PageTurn>,
    /// Right-hand pages (from 1) that end where the player is busy and for which no better
    /// place was found.
    pub unsolved: Vec<usize>,
}

fn quarters(time: Time) -> f64 {
    time.num() as f64 * 4.0 / time.den().max(1) as f64
}

/// What one part leaves free at the start and the end of a measure, in quarter notes.
struct Quiet {
    before: f64,
    after: f64,
    length: f64,
    silent: bool,
}

fn quiet(measure: &Measure, length: f64) -> Quiet {
    let sounding = || measure.events.iter().filter(|e| !e.notes.is_empty() && !e.grace);
    let first = sounding().map(|e| quarters(e.onset)).fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.min(b))));
    let last = sounding().map(|e| (quarters(e.onset) + quarters(e.duration), quarters(e.duration))).fold(None, |a: Option<(f64, f64)>, b| match a {
        Some(a) if a.0 >= b.0 => Some(a),
        _ => Some(b),
    });
    match (first, last) {
        (Some(first), Some((end, held))) => {
            let mut after = (length - end).max(0.0);
            if held >= LONG_NOTE {
                after += held / 2.0;
            }
            Quiet { before: first, after, length, silent: false }
        }
        _ => {
            let length = length * f64::from(measure.rest_count.max(1));
            Quiet { before: length, after: length, length, silent: true }
        }
    }
}

/// The free time at the end and at the start of every measure of every part, and the length of each.
fn free_time(score: &Score) -> Vec<Vec<Quiet>> {
    score
        .parts
        .iter()
        .map(|part| {
            let mut length = 4.0;
            part.measures
                .iter()
                .map(|measure| {
                    for change in &measure.changes {
                        if let ChangeKind::Meter { beats, beat_type } = &change.kind
                            && *beat_type > 0
                        {
                            length = f64::from(beats.iter().sum::<u32>()) * 4.0 / f64::from(*beat_type);
                        }
                    }
                    quiet(measure, length)
                })
                .collect()
        })
        .collect()
}

/// The time a player has to turn between measure `at - 1` and measure `at`: the silence that
/// ends the one and starts the other, as far as every part allows.
fn between(quiet: &[Vec<Quiet>], at: usize) -> f64 {
    quiet
        .iter()
        .map(|measures| {
            let mut tail = 0.0;
            for back in (0..at).rev().take(64) {
                let Some(q) = measures.get(back) else { break };
                tail += if q.silent { q.length } else { q.after };
                if !q.silent {
                    break;
                }
            }
            let mut head = 0.0;
            for next in measures.iter().skip(at).take(64) {
                head += if next.silent { next.length } else { next.before };
                if !next.silent {
                    break;
                }
            }
            tail + head
        })
        .fold(f64::INFINITY, f64::min)
}

/// The first measure on a page.
fn first_measure(page: &Page) -> Option<usize> {
    page.heads.iter().map(|h| h.note.measure).min()
}

/// Which breaks would let the player of a part turn the page where there is nothing to play.
/// A break the score already asks for stays, and a right-hand page that already ends in a long
/// enough stretch of silence is left as it is. Nothing is changed in `score`.
pub fn page_turns(score: &Score, options: &Options) -> Result<PageTurns, Error> {
    let quiet = free_time(score);
    let mut trial = score.clone();
    let mut found = PageTurns::default();
    let mut settled = 0;
    // Each pass lays the pages out once more after a proposed break.
    for _ in 0..score.parts.first().map_or(0, |p| p.measures.len()).min(500) + 1 {
        let pages = engrave(&trial, options)?;
        let mut changed = false;
        while settled + 1 < pages.len() {
            let page = settled;
            settled += 1;
            // The leaf is turned at the end of a right-hand page: 1, 3, 5…
            if page % 2 == 1 {
                continue;
            }
            let (Some(start), Some(next)) = (first_measure(&pages[page]), first_measure(&pages[page + 1])) else { continue };
            let asked = trial.parts.iter().any(|p| p.measures.get(next).is_some_and(|m| m.new_page));
            if asked || between(&quiet, next) >= MIN_FREE {
                continue;
            }
            // Any measure of the later half of the page may start the next one.
            let from = start + 1 + (next - start) / LATEST_HALF;
            let best =
                (from..next).map(|c| (between(&quiet, c), c)).filter(|(q, _)| *q >= MIN_FREE).fold(None, |a: Option<(f64, usize)>, b| match a {
                    Some(a) if a.0 > b.0 => Some(a),
                    _ => Some(b),
                });
            let Some((free, measure)) = best else {
                found.unsolved.push(page + 1);
                continue;
            };
            if let Some(m) = trial.parts.first_mut().and_then(|p| p.measures.get_mut(measure)) {
                m.new_page = true;
                found.proposed.push(PageTurn { page: page + 1, measure, quarters: free });
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(found)
}
