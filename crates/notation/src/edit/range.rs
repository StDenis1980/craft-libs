//! A run of chords and rests in one voice, from one note to another: copied, written again
//! elsewhere, or changed together as one step.

use std::collections::HashSet;

use super::{EditError, Editor, NoteRef, PitchChange, following, length_of, slots, tie_chain, written_as};
use crate::Time;
use crate::model::{NoteValue, Pitch};

/// Chords and rests as they were copied.
#[derive(Clone, Debug, PartialEq)]
pub struct Phrase {
    pieces: Vec<Piece>,
}

impl Phrase {
    /// How many chords and rests it has.
    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    /// Low to high; none for a rest.
    pitches: Vec<Pitch>,
    value: NoteValue,
    dots: u8,
    marks: Vec<String>,
    /// Which of the pitches are tied to the next chord.
    tied: Vec<bool>,
}

/// Where one chord or rest of a run stands.
struct Found {
    /// The first of its `<note>`s.
    lead: NoteRef,
    /// How many `<note>`s it has.
    notes: usize,
    event: usize,
}

impl Editor {
    /// Does `change` as one step to take back; if it fails, nothing changes.
    fn as_one<T>(&mut self, change: impl FnOnce(&mut Self) -> Result<T, EditError>) -> Result<T, EditError> {
        let before = self.text.clone();
        let undo = std::mem::take(&mut self.undo);
        let redo = std::mem::take(&mut self.redo);
        let done = change(self);
        self.undo = undo;
        if done.is_err() {
            self.set_text(before)?;
            self.redo = redo;
        } else if self.text != before {
            self.undo.push(before);
            super::trim(&mut self.undo);
        } else {
            self.redo = redo;
        }
        done
    }

    /// The chords and rests from one note to the other, in time order: those of the voice and
    /// staff of the earlier one.
    fn found(&self, a: NoteRef, b: NoteRef) -> Result<Vec<Found>, EditError> {
        if a.part != b.part {
            return Err(EditError::NoNote);
        }
        let part = self.import.score.parts.get(a.part).ok_or(EditError::NoNote)?;
        let place = |at: NoteRef| -> Result<(usize, Time, u8, &str), EditError> {
            let measure = part.measures.get(at.measure).ok_or(EditError::NoNote)?;
            let slot = slots(measure).into_iter().find(|s| s.index == at.note).ok_or(EditError::NoNote)?;
            let event = measure.events.get(slot.event).ok_or(EditError::NoNote)?;
            Ok((at.measure, event.onset, event.staff, event.voice.as_str()))
        };
        let (mut first, mut last) = (place(a)?, place(b)?);
        if (last.0, last.1) < (first.0, first.1) {
            std::mem::swap(&mut first, &mut last);
        }
        let mut found = Vec::new();
        for index in first.0..=last.0 {
            let measure = part.measures.get(index).ok_or(EditError::NoNote)?;
            let notes = slots(measure);
            for (number, event) in measure.events.iter().enumerate() {
                let inside = (index, event.onset) >= (first.0, first.1) && (index, event.onset) <= (last.0, last.1);
                if !inside || event.staff != first.2 || event.voice != first.3 {
                    continue;
                }
                let mut chord = notes.iter().filter(|s| s.event == number).map(|s| s.index);
                let Some(lead) = chord.next() else { continue };
                let lead = NoteRef { part: a.part, measure: index, note: lead };
                found.push(Found { lead, notes: 1 + chord.count(), event: number });
            }
        }
        found.sort_by_key(|f| (f.lead.measure, part.measures.get(f.lead.measure).and_then(|m| m.events.get(f.event)).map(|e| e.onset), f.lead.note));
        Ok(found)
    }

    /// The first note of each chord and rest from one note to the other.
    pub fn run(&self, a: NoteRef, b: NoteRef) -> Vec<NoteRef> {
        self.found(a, b).map(|found| found.into_iter().map(|f| f.lead).collect()).unwrap_or_default()
    }

    /// Whether the run is all there is of its voice in the measures it touches.
    pub fn whole_measures(&self, a: NoteRef, b: NoteRef) -> bool {
        let Ok(found) = self.found(a, b) else { return false };
        let Some(part) = self.import.score.parts.get(a.part) else { return false };
        let (Some(first), Some(last)) = (found.first(), found.last()) else { return false };
        let event = |f: &Found| part.measures.get(f.lead.measure).and_then(|m| m.events.get(f.event));
        let (Some(start), Some(end)) = (event(first), event(last)) else { return false };
        let mine = |measure: usize| {
            let events = part.measures.get(measure).map(|m| m.events.as_slice()).unwrap_or_default();
            events.iter().filter(|e| e.voice == start.voice && e.staff == start.staff)
        };
        mine(first.lead.measure).all(|e| e.onset >= start.onset) && mine(last.lead.measure).all(|e| e.onset <= end.onset)
    }

    /// Copies the chords and rests from one note to the other.
    pub fn copy_notes(&self, a: NoteRef, b: NoteRef) -> Result<Phrase, EditError> {
        let found = self.found(a, b)?;
        let part = self.import.score.parts.get(a.part).ok_or(EditError::NoNote)?;
        let mut pieces = Vec::new();
        for chord in found {
            let measure = part.measures.get(chord.lead.measure).ok_or(EditError::NoNote)?;
            let event = measure.events.get(chord.event).ok_or(EditError::NoNote)?;
            if event.grace || event.tuplet.is_some() {
                return Err(EditError::PhraseSigns);
            }
            let (value, dots) = event.value.map(|v| (v, event.dots)).or_else(|| written_as(event.duration)).ok_or(EditError::Unwritable)?;
            let mut notes: Vec<(Pitch, bool)> =
                event.notes.iter().map(|n| n.pitch.map(|p| (p, n.tie_start)).ok_or(EditError::Unpitched)).collect::<Result<_, _>>()?;
            notes.sort_by_key(|n| n.0.midi());
            pieces.push(Piece {
                pitches: notes.iter().map(|n| n.0).collect(),
                value,
                dots,
                marks: event.articulations.clone(),
                tied: notes.iter().map(|n| n.1).collect(),
            });
        }
        if pieces.is_empty() { Err(EditError::NoNote) } else { Ok(Phrase { pieces }) }
    }

    /// Writes the phrase over what stands from `at` on in its voice, adding measures at the end
    /// if it runs past them. Says where its last chord or rest is. One step; a chord that
    /// would cross a bar line stops it, and nothing changes.
    pub fn paste_notes(&mut self, at: NoteRef, phrase: &Phrase) -> Result<NoteRef, EditError> {
        self.as_one(|editor| {
            let mut here = at;
            let mut ties = Vec::new();
            for (number, piece) in phrase.pieces.iter().enumerate() {
                if number > 0 {
                    here = editor.next_place(here)?;
                }
                for (note, tied) in editor.put(here, piece)?.into_iter().zip(&piece.tied) {
                    if *tied && number + 1 < phrase.pieces.len() {
                        ties.push(note);
                    }
                }
            }
            for note in ties {
                match editor.tie(note) {
                    Ok(_) | Err(EditError::NothingToTie) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(here)
        })
    }

    /// Writes the chords and rests from one note to the other once more, right after them,
    /// and says where the first and the last of the new ones are. One step.
    pub fn repeat_notes(&mut self, a: NoteRef, b: NoteRef) -> Result<(NoteRef, NoteRef), EditError> {
        self.as_one(|editor| {
            let phrase = editor.copy_notes(a, b)?;
            let last = editor.run(a, b).pop().ok_or(EditError::NoNote)?;
            let start = editor.next_place(last)?;
            let end = editor.paste_notes(start, &phrase)?;
            Ok((start, end))
        })
    }

    /// Makes one step to take back of the last two, when two edits were one action.
    pub fn join_undo(&mut self) {
        if self.undo.len() > 1 {
            self.undo.pop();
        }
    }

    /// The chord or rest after the one at `at`, in a new measure at the end if need be.
    fn next_place(&mut self, at: NoteRef) -> Result<NoteRef, EditError> {
        let part = self.import.score.parts.get(at.part).ok_or(EditError::NoNote)?;
        if let Some(next) = following(part, at) {
            return Ok(next);
        }
        self.append_measure()?;
        let part = self.import.score.parts.get(at.part).ok_or(EditError::NoNote)?;
        following(part, at).ok_or(EditError::NoRoom)
    }

    /// Writes one chord or rest at `at`, and says where its notes are.
    fn put(&mut self, at: NoteRef, piece: &Piece) -> Result<Vec<NoteRef>, EditError> {
        // What stands where it will sound becomes rests, which the new length can take.
        let length = length_of(piece.value, piece.dots).ok_or(EditError::Unwritable)?;
        let part = self.import.score.parts.get(at.part).ok_or(EditError::NoNote)?;
        let measure = part.measures.get(at.measure).ok_or(EditError::NoNote)?;
        let slot = slots(measure).into_iter().find(|s| s.index == at.note).ok_or(EditError::NoNote)?;
        let start = measure.events.get(slot.event).ok_or(EditError::NoNote)?;
        let end = start.onset.checked_add(length).ok_or(EditError::NoRoom)?;
        let under: Vec<NoteRef> = measure
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| e.voice == start.voice && e.staff == start.staff && e.onset >= start.onset && e.onset < end)
            .filter_map(|(number, _)| slots(measure).into_iter().find(|s| s.event == number))
            .map(|s| NoteRef { note: s.index, ..at })
            .collect();
        self.clear(at, under.last().copied().unwrap_or(at))?;
        self.set_length(at, piece.value, piece.dots)?;
        let Some((lowest, others)) = piece.pitches.split_first() else { return Ok(Vec::new()) };
        self.write(at, lowest.step, None)?;
        self.pitch_as(at, *lowest)?;
        let mut written = vec![at];
        for pitch in others {
            let added = self.add_to_chord(at, pitch.step)?;
            self.pitch_as(added, *pitch)?;
            written.push(added);
        }
        for mark in &piece.marks {
            match self.toggle_mark(at, mark) {
                // A pause over a bar line or a mark of another kind stays behind.
                Ok(()) | Err(EditError::Unwritable) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(written)
    }

    /// Gives the note exactly this written pitch.
    fn pitch_as(&mut self, at: NoteRef, pitch: Pitch) -> Result<(), EditError> {
        self.change_pitch(at, PitchChange::To(pitch.step, pitch.octave))?;
        let now = self
            .import
            .score
            .parts
            .get(at.part)
            .and_then(|p| p.measures.get(at.measure))
            .and_then(|m| slots(m).into_iter().find(|s| s.index == at.note));
        let now = now.and_then(|s| s.pitch).ok_or(EditError::NoNote)?;
        let mut left = pitch.alter - now.alter;
        while left.abs() >= 0.5 {
            let by: i8 = if left > 0.0 { 1 } else { -1 };
            self.change_pitch(at, PitchChange::Semitone(by))?;
            left -= f32::from(by);
        }
        Ok(())
    }

    /// Turns the notes of the run into rests, last first so that the places before hold.
    fn clear(&mut self, a: NoteRef, b: NoteRef) -> Result<(), EditError> {
        for chord in self.found(a, b)?.iter().rev() {
            for _ in 0..chord.notes {
                match self.delete(chord.lead) {
                    Ok(()) => {}
                    Err(EditError::Rest) => break,
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// Makes rests of the run.
    pub fn delete_notes(&mut self, a: NoteRef, b: NoteRef) -> Result<(), EditError> {
        self.as_one(|editor| editor.clear(a, b))
    }

    /// Moves every note of the run by the same step, half step or octave.
    pub fn change_pitches(&mut self, a: NoteRef, b: NoteRef, change: PitchChange) -> Result<(), EditError> {
        if !matches!(change, PitchChange::Step(_) | PitchChange::Semitone(_) | PitchChange::Octave(_)) {
            return Err(EditError::Unwritable);
        }
        self.as_one(|editor| {
            // A note tied to one already moved has moved with it.
            let mut done = HashSet::new();
            for chord in editor.found(a, b)? {
                for number in 0..chord.notes {
                    let note = NoteRef { note: chord.lead.note + number, ..chord.lead };
                    let part = editor.import.score.parts.get(note.part).ok_or(EditError::NoNote)?;
                    if done.contains(&(note.measure, note.note)) {
                        continue;
                    }
                    done.extend(tie_chain(part, note).into_iter().map(|n| (n.measure, n.note)));
                    match editor.change_pitch(note, change) {
                        Ok(()) => {}
                        Err(EditError::Rest) => break,
                        Err(error) => return Err(error),
                    }
                }
            }
            Ok(())
        })
    }

    /// Puts the mark on every note and chord of the run, or takes it away if all have it.
    pub fn toggle_marks(&mut self, a: NoteRef, b: NoteRef, mark: &str) -> Result<(), EditError> {
        self.as_one(|editor| {
            let part = editor.import.score.parts.get(a.part).ok_or(EditError::NoNote)?;
            let chords: Vec<(NoteRef, bool)> = editor
                .found(a, b)?
                .into_iter()
                .filter_map(|f| {
                    let event = part.measures.get(f.lead.measure)?.events.get(f.event)?;
                    let has = event.articulations.iter().any(|n| n == mark || (mark == "fermata" && n.starts_with("fermata")));
                    (!event.notes.is_empty()).then_some((f.lead, has))
                })
                .collect();
            if chords.is_empty() {
                return Err(EditError::Rest);
            }
            let all = chords.iter().all(|c| c.1);
            for (note, has) in chords {
                if has == all {
                    editor.toggle_mark(note, mark)?;
                }
            }
            Ok(())
        })
    }
}
