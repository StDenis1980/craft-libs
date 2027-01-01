//! Moving a score, a part or a passage into another key.

use super::{EditError, Editor};
use crate::transpose::{self, Transposition};
use crate::{ChangeKind, Score, import_musicxml};
use crate::{parts, signs};

impl Editor {
    /// Moves the notes, keys and chord symbols as `what` says, as one step. Whole measures
    /// only: after a passage the key it left is said again.
    pub fn transpose_by(&mut self, what: &Transposition) -> Result<(), EditError> {
        let text = self.moved(what)?;
        if text == self.text {
            return Ok(());
        }
        self.replace_all(text)
    }

    /// The score as it would be after [`Editor::transpose_by`]; nothing changes.
    pub fn transposed(&self, what: &Transposition) -> Result<Score, EditError> {
        let text = self.moved(what)?;
        Ok(import_musicxml(text.as_bytes())?.score)
    }

    /// The key (sharps positive, flats negative) and mode a part is in at the start of a measure.
    pub fn key_at(&self, part: usize, measure: usize) -> Option<(i8, Option<String>)> {
        let measures = &self.import.score.parts.get(part)?.measures;
        let mut found = (0, None);
        for m in measures.iter().take(measure.checked_add(1)?) {
            for change in &m.changes {
                if let ChangeKind::Key { fifths, mode } = &change.kind {
                    found = (*fifths, mode.clone());
                }
            }
        }
        (measure < measures.len()).then_some(found)
    }

    /// One part as a MusicXML file of its own, to be opened and edited as it is: its notes,
    /// ties and keys, with the tempo and rehearsal marks of the score. The score is not changed.
    pub fn part_xml(&self, part: usize) -> Result<Vec<u8>, EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = parts::keep(&self.text, part).ok_or(EditError::NoNote)?;
        // What leaves must read as a score again.
        import_musicxml(text.as_bytes())?;
        Ok(text.into_bytes())
    }

    /// Starts a new page at each of the measures (from 0, not the first) that does not already
    /// start one, as one step.
    pub fn set_page_breaks(&mut self, measures: &[usize]) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let mut wanted: Vec<usize> = measures.iter().copied().filter(|m| *m > 0).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let mut text = self.text.clone();
        for measure in wanted {
            let there = self.import.score.parts.iter().any(|p| p.measures.get(measure).is_some_and(|m| m.new_page));
            if !there {
                text = signs::toggle_break(&text, measure, true).ok_or(EditError::NoNote)?;
            }
        }
        if text == self.text {
            return Ok(());
        }
        self.replace_all(text)
    }

    fn moved(&self, what: &Transposition) -> Result<String, EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        if let Some((first, last)) = what.measures {
            let longest = self.import.score.parts.iter().map(|p| p.measures.len()).min().unwrap_or(0);
            if first > last || last >= longest {
                return Err(EditError::NoNote);
            }
        }
        transpose::run(&self.text, what).ok_or(EditError::Transpose)
    }
}
