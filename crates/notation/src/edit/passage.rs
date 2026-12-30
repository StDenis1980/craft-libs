//! Moving a score, a part or a passage into another key.

use super::{EditError, Editor};
use crate::transpose::{self, Transposition};
use crate::{ChangeKind, Score, import_musicxml};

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
