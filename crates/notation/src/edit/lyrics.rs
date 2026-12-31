//! Laying the words of a song under the notes of a voice.

use super::{EditError, Editor, NoteRef, slots, voice_line};
use crate::syllables::{Language, Piece, pieces};
use crate::{Event, Part};

/// What `apply` takes.
type Patches = Vec<(std::ops::Range<usize>, String)>;

/// A note that carries words: its measure, its first `<note>`, and the syllable, if it has one.
type Write = (usize, usize, Option<(String, &'static str)>);

/// The most words that are laid in one go.
const MOST_PIECES: usize = 20_000;

/// A syllable and the note that gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub at: NoteRef,
    pub text: String,
    /// "single", "begin", "middle" or "end".
    pub syllabic: String,
}

/// What laying words under notes does, or would do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsPlan {
    /// The notes that get a syllable, in order.
    pub placed: Vec<Placement>,
    /// Notes that take no syllable because the one before goes on.
    pub held: Vec<NoteRef>,
    /// Syllables left over when the notes ran out.
    pub surplus: Vec<String>,
    /// Notes after the last syllable, in the voice, that stay without one.
    pub bare: usize,
    /// Notes that already have words in this verse, which would be replaced.
    pub replaced: usize,
}

impl Editor {
    /// What [`Editor::distribute_lyrics`] would do; nothing changes.
    pub fn plan_lyrics(&self, from: NoteRef, text: &str, language: Language, verse: u8) -> Result<LyricsPlan, EditError> {
        Ok(self.lay_lyrics(from, text, language, verse)?.0)
    }

    /// Lays the syllables of `text` under the notes of the voice of `from`, starting at it: one for
    /// each note, none for rests, grace notes and notes that are only the end of a tie. Words
    /// that are already in the verse are replaced only if `replace` says so. One step to undo.
    /// What was done is returned, with the syllables that found no note.
    pub fn distribute_lyrics(&mut self, from: NoteRef, text: &str, language: Language, verse: u8, replace: bool) -> Result<LyricsPlan, EditError> {
        let (plan, patches) = self.lay_lyrics(from, text, language, verse)?;
        if plan.replaced > 0 && !replace {
            return Err(EditError::LyricsInTheWay);
        }
        if !patches.is_empty() {
            self.apply(patches)?;
        }
        Ok(plan)
    }

    fn lay_lyrics(&self, from: NoteRef, text: &str, language: Language, verse: u8) -> Result<(LyricsPlan, Patches), EditError> {
        if !(1..=9).contains(&verse) || text.len() > 200_000 {
            return Err(EditError::Unwritable);
        }
        let mut queue = pieces(text, language);
        if queue.iter().all(|p| *p == Piece::Hold) {
            return Err(EditError::NoWords);
        }
        if queue.len() > MOST_PIECES
            || queue.iter().any(|p| matches!(p, Piece::Syllable { text, .. } if text.len() > 200 || text.chars().any(char::is_control)))
        {
            return Err(EditError::Unwritable);
        }
        let mut edit = self.begin(from)?;
        let line = voice_line(edit.part, from)?;
        let here = line.iter().position(|n| n.events_note(from)).ok_or(EditError::NoNote)?;
        let mut plan = LyricsPlan::default();
        // The notes that carry words, as (measure, first note) and what to write.
        let mut writes: Vec<Write> = Vec::new();
        let mut pending = queue.drain(..);
        let mut stopped = false;
        for note in line.iter().skip(here) {
            let carries = !note.rest && !event_of(edit.part, note.measure, note.index).is_some_and(|e| e.notes.first().is_some_and(|n| n.tie_stop));
            if !carries {
                continue;
            }
            if stopped {
                plan.bare += 1;
                continue;
            }
            let at = NoteRef { part: from.part, measure: note.measure, note: note.index };
            let has = event_of(edit.part, note.measure, note.index).is_some_and(|e| e.lyrics.iter().any(|l| in_verse(&l.verse, verse)));
            match pending.next() {
                Some(Piece::Syllable { text, syllabic }) => {
                    plan.replaced += usize::from(has);
                    plan.placed.push(Placement { at, text: text.clone(), syllabic: syllabic.into() });
                    writes.push((note.measure, note.index, Some((text, syllabic))));
                }
                Some(Piece::Hold) => {
                    if writes.is_empty() {
                        // A line needs a syllable to run from.
                        continue;
                    }
                    plan.replaced += usize::from(has);
                    plan.held.push(at);
                    writes.push((note.measure, note.index, None));
                }
                None => {
                    stopped = true;
                    plan.bare += 1;
                }
            }
        }
        plan.surplus = pending.filter_map(|p| if let Piece::Syllable { text, .. } = p { Some(text) } else { None }).collect();
        // The held notes after a syllable give it its line.
        let number = verse.to_string();
        for (i, (measure, index, what)) in writes.iter().enumerate() {
            let xml = what.as_ref().map(|(text, syllabic)| {
                let held = writes.get(i + 1).is_some_and(|w| w.2.is_none());
                format!(
                    "<lyric number=\"{number}\"><syllabic>{syllabic}</syllabic><text>{}</text>{}</lyric>",
                    craft_xml::esc(text.trim()),
                    if held { "<extend/>" } else { "" }
                )
            });
            edit.note(*measure, *index)?.sing_verse(verse, xml, true);
        }
        Ok((plan, edit.finish()))
    }
}

fn in_verse(number: &str, verse: u8) -> bool {
    if verse == 1 { crate::xml::first_verse(number) } else { number == verse.to_string() }
}

/// The event whose first `<note>` is the `index`th of the measure.
fn event_of(part: &Part, measure: usize, index: usize) -> Option<&Event> {
    let measure = part.measures.get(measure)?;
    slots(measure).into_iter().find(|s| s.index == index).and_then(|s| measure.events.get(s.event))
}
