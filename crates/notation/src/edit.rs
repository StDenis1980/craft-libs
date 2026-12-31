//! Editing a score by patching its own MusicXML text.
//!
//! The model does not hold everything a file says, so a score is never written back from it.
//! [`Editor`] keeps the file's text and rewrites only what an edit touches, child by child
//! inside each `<note>`. A file saved without edits is byte for byte the file that was opened.

mod beam;
mod lyrics;
pub use lyrics::{LyricsPlan, Placement};
mod meter;
mod passage;
mod range;
mod scale;

pub use meter::{InnerMeters, Leftover, MeterChange, MeterError, MeterMode, MeterPlan};
pub use range::Phrase;

use std::collections::HashMap;
use std::ops::Range;

use craft_xml::Options;

use crate::arrange;
use crate::clip::{self, Clip};
use crate::measures;
use crate::musicxml::{MAX_SCORE_BYTES, MXL_LIMITS, root_file};
use crate::parts;
use crate::rebar;
use crate::signs;
use crate::signs::CLEFS;
use crate::template::Instrument;
use crate::transpose;
use crate::words;
use crate::xml::{self, NoteXml};
use crate::{ChangeKind, Event, Import, Measure, NoteValue, Part, Pitch, Score, Step, Time, import_musicxml};

/// Edits that can be taken back: a page of notes is hundreds of them.
const HISTORY: usize = 1000;
/// What their copies of the text may take together.
const HISTORY_BYTES: usize = 64 * 1024 * 1024;

/// Forgets the oldest steps once there are too many or they take too much room.
fn trim(history: &mut Vec<String>) {
    let mut bytes: usize = history.iter().map(String::len).sum();
    let mut gone = 0;
    for text in history.iter().take(history.len().saturating_sub(1)) {
        if history.len() - gone <= HISTORY && bytes <= HISTORY_BYTES {
            break;
        }
        bytes -= text.len();
        gone += 1;
    }
    history.drain(..gone);
}

/// A note or rest by its place: the `note`th `<note>` element, counted from 0 in file order,
/// The articulations and the pause [`Editor::toggle_mark`] writes.
pub const MARKS: [&str; 13] = [
    "staccato",
    "accent",
    "tenuto",
    "strong-accent",
    "fermata",
    "breath-mark",
    "trill-mark",
    "turn",
    "inverted-turn",
    "mordent",
    "inverted-mordent",
    "up-bow",
    "down-bow",
];

/// A line that runs over a stretch of notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// 8va: the notes are written an octave lower than they sound.
    OctaveUp,
    /// 8vb: the notes are written an octave higher than they sound.
    OctaveDown,
    Pedal,
}

impl LineKind {
    /// The `type` that starts the line in MusicXML, which names where the writing moves.
    fn word(self) -> &'static str {
        match self {
            Self::OctaveUp => "down",
            Self::OctaveDown => "up",
            Self::Pedal => "start",
        }
    }
}

/// in measure `measure` of part `part`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoteRef {
    pub part: usize,
    pub measure: usize,
    pub note: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PitchChange {
    /// To the next letter up (`1`) or down (`-1`), with the alteration the key and the measure give it.
    Step(i8),
    /// Raise or lower by semitones, keeping the letter.
    Semitone(i8),
    Octave(i8),
    /// To this letter, in the octave nearest the note; on a rest, a new note near the one before it.
    Letter(Step),
    /// To this letter in this octave, with the alteration the key and the measure give it.
    To(Step, i8),
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    Read(#[from] crate::Error),
    #[error(transparent)]
    Zip(#[from] craft_zip::Error),
    #[error("only two eighths or shorter notes can share a beam")]
    NothingToBeam,
    #[error("only UTF-8 files can be edited")]
    Encoding,
    #[error("an instrument cannot be added to this score")]
    CannotAddPart,
    #[error("a score keeps at least one instrument")]
    OnlyPart,
    #[error("a tuplet, repeat or double bar stands where the new bar lines would go")]
    MeterNotes,
    #[error("there is no note to slur to")]
    NothingToSlur,
    #[error("there is no such note")]
    NoNote,
    #[error("an unpitched note has no pitch to change")]
    Unpitched,
    #[error("a tablature note would no longer match its string and fret")]
    Tablature,
    #[error("the note cannot go further that way")]
    OutOfRange,
    #[error("there are no words to put under the notes")]
    NoWords,
    #[error("some of the notes already have words in this verse")]
    LyricsInTheWay,
    #[error("there is a rest here, not a note")]
    Rest,
    #[error("the length of a grace note or a tuplet note cannot be changed yet")]
    FixedLength,
    #[error("there is no room: only rests of the same voice can be taken, within the measure")]
    NoRoom,
    #[error("this length cannot be written here")]
    Unwritable,
    #[error("a measure cannot be added to this score")]
    CannotAdd,
    #[error("only an empty last measure can be removed")]
    NotEmpty,
    #[error("a tie needs the same note or a rest right after this one")]
    NothingToTie,
    #[error("a triplet cannot be made of this note")]
    NoTriplet,
    #[error("a triplet with notes after its first one stays")]
    TripletInUse,
    #[error("that is not a chord symbol this program knows")]
    UnknownChord,
    #[error("what was copied has another time signature")]
    ClipMeter,
    #[error("what was copied has another number of staves")]
    ClipStaves,
    #[error("there are not enough measures left for what was copied")]
    ClipTooLong,
    #[error("a score keeps at least one measure")]
    OnlyMeasure,
    #[error("a pickup is made of an empty first measure, shorter than the meter")]
    Pickup,
    #[error("the score cannot be moved by that much")]
    Transpose,
    #[error("a measure with a repeat or an ending cannot be removed")]
    RepeatMeasure,
    #[error("a line already runs here")]
    LineThere,
    #[error("a repeat already ends this measure")]
    RepeatBar,
    #[error("measure {0} has a second voice or staff: the parts cannot be rearranged there")]
    ArrangeVoices(usize),
    #[error("the parts have different rhythms in measure {0}")]
    ArrangeRhythm(usize),
    #[error("choose instruments with one staff each")]
    ArrangeParts,
    #[error("grace notes and tuplets are copied only with whole measures")]
    PhraseSigns,
}

pub struct Editor {
    /// The file as it was opened.
    source: Vec<u8>,
    /// The score text inside it, and where it sits in a compressed file.
    original: String,
    packed: Option<String>,
    bom: bool,
    editable: bool,
    text: String,
    saved: String,
    undo: Vec<String>,
    redo: Vec<String>,
    import: Import,
}

impl Editor {
    pub fn open(source: Vec<u8>) -> Result<Self, EditError> {
        let import = import_musicxml(&source)?;
        let (xml, packed) = if source.starts_with(b"PK\x03\x04") {
            let (path, xml) = root_file(&source)?;
            (xml, Some(path))
        } else {
            (source.clone(), None)
        };
        let bom = xml.starts_with(&[0xEF, 0xBB, 0xBF]);
        let body = if bom { xml.get(3..).unwrap_or_default() } else { xml.as_slice() };
        // A UTF-16 file has zero bytes, which UTF-8 text never has in XML.
        let (original, editable) = match std::str::from_utf8(body) {
            Ok(text) if !text.contains('\0') => (text.to_string(), true),
            _ => (String::new(), false),
        };
        Ok(Self {
            source,
            text: original.clone(),
            saved: original.clone(),
            original,
            packed,
            bom,
            editable,
            undo: Vec::new(),
            redo: Vec::new(),
            import,
        })
    }

    pub fn import(&self) -> &Import {
        &self.import
    }

    /// Whether there are edits that [`Editor::mark_saved`] has not been told about.
    pub fn is_modified(&self) -> bool {
        self.text != self.saved
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The file to write, in the format that was opened.
    pub fn save(&self) -> Result<Vec<u8>, EditError> {
        if self.text == self.original {
            return Ok(self.source.clone());
        }
        let mut xml = if self.bom { vec![0xEF, 0xBB, 0xBF] } else { Vec::new() };
        xml.extend_from_slice(self.text.as_bytes());
        let Some(score) = &self.packed else { return Ok(xml) };
        let mut archive = craft_zip::Archive::open(&self.source, MXL_LIMITS)?;
        let mut writer = craft_zip::Writer::new();
        let names: Vec<String> = archive.names().map(|name| name.into_owned()).collect();
        for name in names {
            if name.ends_with('/') {
                writer.add_directory(&name)?;
                continue;
            }
            let compression = if name == "mimetype" { craft_zip::Compression::Stored } else { craft_zip::Compression::Deflated };
            if &name == score {
                writer.add(&name, &xml, compression)?;
            } else if let Some(data) = archive.read(&name, MAX_SCORE_BYTES)? {
                writer.add(&name, &data, compression)?;
            }
        }
        Ok(writer.finish()?)
    }

    pub fn mark_saved(&mut self) {
        self.saved.clone_from(&self.text);
    }

    pub fn undo(&mut self) -> Result<bool, EditError> {
        let Some(text) = self.undo.pop() else { return Ok(false) };
        let replaced = self.set_text(text)?;
        self.redo.push(replaced);
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool, EditError> {
        let Some(text) = self.redo.pop() else { return Ok(false) };
        let replaced = self.set_text(text)?;
        self.undo.push(replaced);
        Ok(true)
    }

    fn set_text(&mut self, text: String) -> Result<String, EditError> {
        self.import = import_musicxml(text.as_bytes())?;
        Ok(std::mem::replace(&mut self.text, text))
    }

    /// Changes the written pitch of a note, and of the notes tied to it. Accidentals in the
    /// measures touched are added or removed so that every other note still reads as before.
    pub fn change_pitch(&mut self, at: NoteRef, change: PitchChange) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let part = edit.part;
        let chosen = edit.slot(at)?;
        if chosen.rest {
            let PitchChange::Letter(step) = change else { return Err(EditError::Rest) };
            enter(&mut edit, at, &chosen, step)?;
        } else {
            let old = chosen.pitch.ok_or(EditError::Unpitched)?;
            let new = changed(part, at.measure, &chosen, old, change)?;
            // A stem the file states stays until the note crosses the middle line, where the
            // other direction becomes the usual one.
            let middle = self.middle_line(at.part, at.measure, chosen.staff);
            let under = |p: Pitch| i32::from(p.octave) * 7 + letter(p.step) < middle;
            let crossed = under(old) != under(new);
            let tied = tie_chain(part, at);
            let mut measures: Vec<usize> = tied.iter().map(|n| n.measure).collect();
            measures.dedup();
            for m in measures {
                let moved: HashMap<usize, Option<Pitch>> = tied.iter().filter(|n| n.measure == m).map(|n| (n.note, Some(new))).collect();
                edit.reaccidental(m, &moved)?;
                for index in moved.keys() {
                    let note = edit.note(m, *index)?;
                    if note.has("string") || note.has("fret") {
                        return Err(EditError::Tablature);
                    }
                    note.set("pitch", pitch_xml(new));
                    if crossed {
                        note.drop_all(&["stem"]);
                    }
                }
            }
        }
        let edits = edit.finish();
        self.apply(edits)
    }

    /// Writes a note of this letter: over a note, changes it; over a rest, puts a note there,
    /// with `length` if there is room for it and the rest's own length if not. One undo step.
    pub fn write(&mut self, at: NoteRef, step: Step, length: Option<(NoteValue, u8)>) -> Result<(), EditError> {
        let rest = self.begin(at)?.slot(at)?.rest;
        let lengthened = match length.filter(|_| rest) {
            Some((value, dots)) => match self.set_length(at, value, dots) {
                Ok(()) => true,
                Err(EditError::NoRoom | EditError::Unwritable | EditError::FixedLength) => false,
                Err(error) => return Err(error),
            },
            None => false,
        };
        let mut written = self.change_pitch(at, PitchChange::Letter(step));
        // A measure of five quarters has no single note to fill it: write a quarter.
        if rest && matches!(written, Err(EditError::Unwritable)) {
            self.set_length(at, NoteValue::Quarter, 0)?;
            written = self.change_pitch(at, PitchChange::Letter(step));
            if written.is_ok() {
                self.undo.pop();
            }
        }
        if lengthened && written.is_ok() {
            // The pitch and the length are one thing to take back.
            self.undo.pop();
        }
        written
    }

    /// Adds to the chord of the note at `at` the first note of this letter above its highest
    /// one, and says where it is. On a rest, writes a note there. One undo step.
    pub fn add_to_chord(&mut self, at: NoteRef, step: Step) -> Result<NoteRef, EditError> {
        let edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        if chosen.rest {
            return self.write(at, step, None).map(|()| at);
        }
        let chord: Vec<Slot> = slots(edit.measure(at.measure)?).into_iter().filter(|s| s.event == chosen.event).collect();
        let height = |p: Pitch| i32::from(p.octave) * 7 + letter(p.step);
        let top = chord.iter().filter_map(|s| s.pitch).max_by_key(|p| height(*p)).ok_or(EditError::Unpitched)?;
        let octave = if letter(step) > letter(top.step) { top.octave } else { top.octave.saturating_add(1) };
        if !(0..=9).contains(&octave) {
            return Err(EditError::OutOfRange);
        }
        let last = chord.last().map(|s| s.index).ok_or(EditError::NoNote)?;
        let new = NoteRef { note: last + 1, ..at };
        self.grouped(|editor| {
            // A second copy of the note joins the chord, then takes its own pitch.
            let mut edit = editor.begin(at)?;
            let copy = edit.note(at.measure, at.note)?.chord_copy();
            edit.note(at.measure, last)?.after = vec![copy];
            let patches = edit.finish();
            editor.apply(patches)?;
            editor.change_pitch(new, PitchChange::To(step, octave))
        })?;
        Ok(new)
    }

    /// Ties the note at `at` to the same pitch right after it in its voice, or takes that tie
    /// away. Where a rest follows, the note is written there first, as long as this one if
    /// there is room. Returns the note the tie goes to, or `at` if a tie was taken away.
    pub fn tie(&mut self, at: NoteRef) -> Result<NoteRef, EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        if chosen.rest {
            return Err(EditError::Rest);
        }
        if chosen.tie_start {
            edit.cut_ties(at, false, true)?;
            let patches = edit.finish();
            self.apply(patches)?;
            return Ok(at);
        }
        let pitch = chosen.pitch.ok_or(EditError::Unpitched)?;
        let measure = edit.measure(at.measure)?;
        let event = measure.events.get(chosen.event).ok_or(EditError::NoNote)?;
        let length = event.value.map(|v| (v, event.dots));
        let target = following(edit.part, at).ok_or(EditError::NothingToTie)?;
        let next = edit.slot(target)?;
        if !next.rest {
            // The same note has to be among those that start next.
            let found = slots(edit.measure(target.measure)?)
                .into_iter()
                .find(|s| s.event == next.event && s.pitch == Some(pitch))
                .ok_or(EditError::NothingToTie)?;
            let target = NoteRef { note: found.index, ..target };
            edit.note(at.measure, at.note)?.tie("start");
            edit.note(target.measure, target.note)?.tie("stop");
            let patches = edit.finish();
            self.apply(patches)?;
            return Ok(target);
        }
        self.grouped(|editor| {
            if let Some((value, dots)) = length {
                match editor.set_length(target, value, dots) {
                    Ok(()) | Err(EditError::NoRoom | EditError::Unwritable | EditError::FixedLength) => {}
                    Err(error) => return Err(error),
                }
            }
            let mut edit = editor.begin(target)?;
            let slot = edit.slot(target)?;
            let measure = edit.measure(target.measure)?;
            let event = measure.events.get(slot.event).ok_or(EditError::NoNote)?;
            let written = match event.value {
                Some(_) => None,
                None => Some(written_as(event.duration).ok_or(EditError::Unwritable)?),
            };
            let note = edit.note(target.measure, target.note)?;
            note.drop_all(&["rest"]);
            note.set("pitch", pitch_xml(pitch));
            if let Some((value, dots)) = written {
                note.set("type", format!("<type>{}</type>", value_name(value)));
                note.set_dots(dots);
            }
            note.tie("stop");
            edit.note(at.measure, at.note)?.tie("start");
            let patches = edit.finish();
            editor.apply(patches)
        })?;
        Ok(target)
    }

    /// Puts a rest where the note at `at` and its chord are, or where a rest is, with `length`
    /// if there is room for it. One undo step.
    pub fn write_rest(&mut self, at: NoteRef, length: Option<(NoteValue, u8)>) -> Result<(), EditError> {
        self.grouped(|editor| {
            while !editor.begin(at)?.slot(at)?.rest {
                editor.delete(at)?;
            }
            let Some((value, dots)) = length else { return Ok(()) };
            match editor.set_length(at, value, dots) {
                Ok(()) | Err(EditError::NoRoom | EditError::Unwritable | EditError::FixedLength) => Ok(()),
                Err(error) => Err(error),
            }
        })
    }

    /// Makes three of the note or rest at `at` in its own time, itself first and two rests
    /// after it; on a triplet whose other two places are empty, makes it one again.
    pub fn triplet(&mut self, at: NoteRef) -> Result<(), EditError> {
        self.tuplet(at, 3)
    }

    /// Splits the note or rest into `actual` notes that share its time: 3 in the time of 2,
    /// 5 or 6 in the time of 4. On a group of that size with nothing but its first note, puts
    /// the plain note back.
    pub fn tuplet(&mut self, at: NoteRef, actual: u32) -> Result<(), EditError> {
        // How many notes fill the time, and how many lengths down each is written.
        let (normal, down) = match actual {
            3 => (2, 1),
            5 | 6 => (4, 2),
            _ => return Err(EditError::NoTriplet),
        };
        let edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let measure = edit.measure(at.measure)?;
        let event = measure.events.get(chosen.event).ok_or(EditError::NoNote)?;
        if event.grace {
            return Err(EditError::NoTriplet);
        }
        if let Some(tuplet) = event.tuplet {
            return if tuplet == (actual, normal) { self.join_tuplet(at, tuplet) } else { Err(EditError::NoTriplet) };
        }
        let (value, dots) = match event.value {
            Some(value) => (value, event.dots),
            None => written_as(event.duration).ok_or(EditError::NoTriplet)?,
        };
        let place = VALUES.iter().position(|v| v.0 == value).filter(|_| dots == 0).ok_or(EditError::NoTriplet)?;
        let (_, name, _) = *VALUES.get(place + down).ok_or(EditError::NoTriplet)?;
        let divisions = divisions_at(&self.text, at).ok_or(EditError::NoNote)?;
        let ticks = event.duration.num() * divisions * 4;
        if !ticks.is_multiple_of(event.duration.den()) {
            return Err(EditError::NoTriplet);
        }
        let ticks = ticks / event.duration.den();
        self.grouped(|editor| {
            // A file counting too coarsely for the parts is made to count finer.
            let finer = (1..=u64::from(actual)).find(|k| (ticks * k).is_multiple_of(u64::from(actual))).ok_or(EditError::Unwritable)?;
            if finer > 1 {
                let text = xml::rescale(&editor.text, at.part, finer).ok_or(EditError::Unwritable)?;
                editor.set_text(text)?;
            }
            let each = ticks * finer / u64::from(actual);
            let mut edit = editor.begin(at)?;
            let chosen = edit.slot(at)?;
            let measure = edit.measure(at.measure)?;
            let event = measure.events.get(chosen.event).ok_or(EditError::NoNote)?;
            let members: Vec<usize> = slots(measure).iter().filter(|s| s.event == chosen.event).map(|s| s.index).collect();
            edit.unbeam(at.measure, chosen.event)?;
            for &index in &members {
                edit.cut_ties(NoteRef { note: index, ..at }, false, true)?;
                let note = edit.note(at.measure, index)?;
                note.set_length(each, name, 0);
                note.tuplet((actual, normal), (members.first() == Some(&index)).then_some("start"));
            }
            let voice = event.voice.clone();
            let staff = (edit.part.staves > 1).then_some(event.staff);
            let rest = |end| {
                let mut rest = NoteXml::rest(each, name, &voice, staff);
                rest.tuplet((actual, normal), end);
                rest
            };
            let mut rests: Vec<NoteXml> = (2..actual).map(|_| rest(None)).collect();
            rests.push(rest(Some("stop")));
            edit.note(at.measure, members.last().copied().ok_or(EditError::NoNote)?)?.after = rests;
            let patches = edit.finish();
            editor.apply(patches)
        })
    }

    fn join_tuplet(&mut self, at: NoteRef, tuplet: (u32, u32)) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let measure = edit.measure(at.measure)?;
        let (actual, normal) = (u64::from(tuplet.0), u64::from(tuplet.1));
        // The group is full when its written notes make `actual` equal parts.
        let mut group: Vec<usize> = Vec::new();
        let mut written = 0u64;
        let mut shortest = u64::MAX;
        let voice = &measure.events.get(chosen.event).ok_or(EditError::NoNote)?.voice;
        for (i, event) in measure.events.iter().enumerate().filter(|(_, e)| e.voice == *voice && !e.grace) {
            if event.tuplet != Some(tuplet) {
                (group, written, shortest) = (Vec::new(), 0, u64::MAX);
                continue;
            }
            let value = event.value.ok_or(EditError::NoTriplet)?;
            let length = length_of(value, event.dots).ok_or(EditError::NoTriplet)?;
            let ticks = length.num() * (1024 / length.den().max(1));
            written += ticks;
            shortest = shortest.min(ticks);
            group.push(i);
            // One of those parts has to be there as a note, or three quarters of a sextuplet
            // would pass for six eighths.
            if written.is_multiple_of(actual) && (written / actual).is_power_of_two() && shortest <= written / actual {
                if group.contains(&chosen.event) {
                    break;
                }
                (group, written, shortest) = (Vec::new(), 0, u64::MAX);
            }
        }
        let first = *group.first().ok_or(EditError::NoTriplet)?;
        if written == 0 || !written.is_multiple_of(actual) {
            return Err(EditError::NoTriplet);
        }
        let all = slots(measure);
        if all.iter().any(|s| s.event != first && group.contains(&s.event) && !s.rest) {
            return Err(EditError::TripletInUse);
        }
        let (_, name, _) = *VALUES.iter().find(|v| v.2 == written / actual * normal).ok_or(EditError::NoTriplet)?;
        let divisions = divisions_at(&self.text, at).ok_or(EditError::NoNote)?;
        let ticks = written / actual * normal * divisions / 256;
        for slot in all.iter().filter(|s| group.contains(&s.event)) {
            edit.unbeam(at.measure, slot.event)?;
            let note = edit.note(at.measure, slot.index)?;
            if slot.event == first {
                note.set_length(ticks, name, 0);
                note.untriplet();
            } else {
                note.remove();
            }
        }
        let patches = edit.finish();
        self.apply(patches)
    }

    /// Runs several edits as one thing to take back; if one fails, none of them stays.
    fn grouped(&mut self, edits: impl FnOnce(&mut Self) -> Result<(), EditError>) -> Result<(), EditError> {
        let before = self.text.clone();
        let (undo, redo) = (self.undo.clone(), self.redo.clone());
        let done = edits(self);
        match &done {
            // Nothing changed, so there is nothing to take back.
            Ok(()) if self.text == before => (self.undo, self.redo) = (undo, redo),
            Ok(()) => {
                self.redo.clear();
                self.undo = undo;
                self.undo.push(before);
                trim(&mut self.undo);
            }
            Err(_) => {
                self.set_text(before)?;
                (self.undo, self.redo) = (undo, redo);
            }
        }
        done
    }

    /// Takes a note away: it becomes a rest, or leaves its chord. Ties to it are dropped.
    pub fn delete(&mut self, at: NoteRef) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        if chosen.rest {
            return Err(EditError::Rest);
        }
        edit.cut_ties(at, true, true)?;
        edit.reaccidental(at.measure, &HashMap::from([(at.note, None)]))?;
        let chord: Vec<usize> = slots(edit.measure(at.measure)?).iter().filter(|s| s.event == chosen.event).map(|s| s.index).collect();
        if chord.len() > 1 {
            // The first note of a chord carries what belongs to all of it; hand that on.
            if chord.first() == Some(&at.note) {
                let carried = edit.note(at.measure, at.note)?.carried();
                let next = chord.get(1).copied().ok_or(EditError::NoNote)?;
                edit.note(at.measure, next)?.take_over(carried);
            }
            edit.note(at.measure, at.note)?.remove();
        } else if chosen.grace {
            edit.note(at.measure, at.note)?.remove();
        } else {
            edit.unbeam(at.measure, chosen.event)?;
            edit.note(at.measure, at.note)?.make_rest();
        }
        let edits = edit.finish();
        self.apply(edits)
    }

    /// Gives a note or rest, with the rest of its chord, a new written length. What it frees is
    /// filled with rests; what it needs is taken from the rests of its voice that follow.
    pub fn set_length(&mut self, at: NoteRef, value: NoteValue, dots: u8) -> Result<(), EditError> {
        let new = length_of(value, dots).ok_or(EditError::Unwritable)?;
        let divisions = divisions_at(&self.text, at).ok_or(EditError::NoNote)?;
        // A file counting in halves of a beat has no way to say a sixteenth until it counts finer.
        let finer = (0..=10).map(|p| 1u64 << p).find(|k| (new.num() * divisions * 4 * k).is_multiple_of(new.den()));
        let finer = finer.ok_or(EditError::Unwritable)?;
        if finer == 1 {
            return self.lengthen(at, value, dots);
        }
        let rescaled = xml::rescale(&self.text, at.part, finer).ok_or(EditError::Unwritable)?;
        let old = self.set_text(rescaled)?;
        match self.lengthen(at, value, dots) {
            Ok(()) => {
                // Counting finer and the new length are one thing to take back.
                if let Some(last) = self.undo.last_mut() {
                    *last = old;
                }
                Ok(())
            }
            Err(error) => {
                self.set_text(old)?;
                Err(error)
            }
        }
    }

    fn lengthen(&mut self, at: NoteRef, value: NoteValue, dots: u8) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let measure = edit.measure(at.measure)?;
        let event = measure.events.get(chosen.event).ok_or(EditError::NoNote)?;
        if event.grace || event.tuplet.is_some() {
            return Err(EditError::FixedLength);
        }
        let new = length_of(value, dots).ok_or(EditError::Unwritable)?;
        let divisions = divisions_at(&self.text, at).ok_or(EditError::Unwritable)?;
        let ticks = |time: Time| {
            let ticks = time.num().checked_mul(divisions)?.checked_mul(4)?;
            (ticks % time.den() == 0).then(|| ticks / time.den())
        };
        let (old, new_ticks) = (ticks(event.duration).ok_or(EditError::Unwritable)?, ticks(new).ok_or(EditError::Unwritable)?);
        let start = ticks(event.onset).ok_or(EditError::Unwritable)?;

        let members = |e: usize| slots(measure).into_iter().filter(move |s| s.event == e).map(|s| s.index);
        let mut last = members(chosen.event).next_back().ok_or(EditError::NoNote)?;
        // Take following rests until there is room for the new length.
        let mut room = old;
        let mut taken = Vec::new();
        while room < new_ticks {
            let next = last + 1;
            let slot = slots(measure).into_iter().find(|s| s.index == next).ok_or(EditError::NoRoom)?;
            let rest = measure.events.get(slot.event).ok_or(EditError::NoRoom)?;
            let follows = slot.rest
                && rest.voice == event.voice
                && rest.staff == event.staff
                && rest.tuplet.is_none()
                && ticks(rest.onset) == Some(start + room)
                && edit.adjacent(at.measure, last, next)?;
            if !follows {
                return Err(EditError::NoRoom);
            }
            room += ticks(rest.duration).ok_or(EditError::Unwritable)?;
            taken.push(next);
            last = next;
        }

        if new_ticks < old {
            // Rests would come between this note and the one it is tied to.
            for index in members(chosen.event) {
                edit.cut_ties(NoteRef { note: index, ..at }, false, true)?;
            }
        }
        edit.unbeam(at.measure, chosen.event)?;
        for index in members(chosen.event) {
            edit.note(at.measure, index)?.set_length(new_ticks, value_name(value), dots);
        }
        for &index in &taken {
            edit.note(at.measure, index)?.remove();
        }
        if room > new_ticks {
            let voice = event.voice.clone();
            let staff = (edit.part.staves > 1).then_some(event.staff);
            let rests: Vec<NoteXml> = fill(start + new_ticks, room - new_ticks, divisions)?
                .into_iter()
                .map(|(ticks, value)| NoteXml::rest(ticks, value_name(value), &voice, staff))
                .collect();
            edit.note(at.measure, last)?.after = rests;
        }
        let edits = edit.finish();
        self.apply(edits)
    }

    /// Adds an empty measure at the end of every part.
    pub fn append_measure(&mut self) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = measures::append(&self.text).ok_or(EditError::CannotAdd)?;
        self.replace_all(text)
    }

    /// Makes the first measure a pickup of `beats` beats of the meter, or (0) a full one
    /// again. It must have no notes yet.
    pub fn set_pickup(&mut self, beats: u8) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = measures::set_pickup(&self.text, beats).ok_or(EditError::Pickup)?;
        self.replace_all(text)
    }

    /// The sign and line of the clef of a staff at the start of a measure.
    pub fn clef(&self, part: usize, measure: usize, staff: u8) -> Option<(String, u8)> {
        signs::clef_at(&self.text, part, measure, staff)
    }

    /// Puts one of [`CLEFS`] on a staff from a measure on; the notes keep their pitches.
    pub fn set_clef(&mut self, part: usize, measure: usize, staff: u8, sign: &str, line: u8) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let staves = self.import.score.parts.get(part).ok_or(EditError::NoNote)?.staves;
        if !CLEFS.contains(&(sign, line)) || staff == 0 || staff > staves.max(1) {
            return Err(EditError::Unwritable);
        }
        let text = signs::set_clef(&self.text, part, measure, staff, staves, sign, line).ok_or(EditError::Unwritable)?;
        self.replace_all(text)
    }

    /// Gives the score another title.
    pub fn set_title(&mut self, title: &str) -> Result<(), EditError> {
        self.set_heading(false, title)
    }

    /// The score emptied to `measures` of rests, to start another piece for the same players
    /// on the same page: a new file, with this one left as it is.
    pub fn emptied(&self, measures: u32, title: &str, composer: &str) -> Result<Vec<u8>, EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = crate::template::emptied(&self.text, measures).ok_or(EditError::Unwritable)?;
        let mut blank = Editor::open(text.into_bytes())?;
        blank.set_title(title)?;
        blank.set_composer(composer)?;
        blank.save()
    }

    /// Names another composer.
    pub fn set_composer(&mut self, composer: &str) -> Result<(), EditError> {
        self.set_heading(true, composer)
    }

    fn set_heading(&mut self, composer: bool, new: &str) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        if new.len() > 500 || new.chars().any(char::is_control) {
            return Err(EditError::Unwritable);
        }
        let score = &self.import.score;
        let old = if composer { &score.composer } else { &score.title };
        if old.trim() == new.trim() {
            return Ok(());
        }
        let text = signs::set_heading(&self.text, composer, old, new).ok_or(EditError::Unwritable)?;
        self.replace_all(text)
    }

    /// Moves every note, key and chord symbol of the score, or of the part `part` alone, by
    /// `semitones`, as one step.
    pub fn transpose(&mut self, semitones: i8, part: Option<usize>) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        if semitones == 0 {
            return Ok(());
        }
        let text = Some(semitones).filter(|n| (-24..=24).contains(n)).and_then(|n| transpose::transpose(&self.text, n, part));
        self.replace_all(text.ok_or(EditError::Transpose)?)
    }

    /// The score as it sounds: the parts of transposing instruments moved to concert pitch,
    /// keys and chord symbols with them. The score being edited stays as written. `None` if
    /// no part transposes, or one cannot be moved.
    pub fn concert(&self) -> Option<Score> {
        let moves: Vec<(usize, i8)> = self
            .import
            .score
            .parts
            .iter()
            .enumerate()
            .filter_map(|(index, part)| {
                let changes = part.measures.iter().flat_map(|m| m.changes.iter());
                let semitones = changes.filter_map(|c| match c.kind {
                    ChangeKind::Transpose { chromatic, octave, .. } => octave.checked_mul(12)?.checked_add(chromatic),
                    _ => None,
                });
                semitones.take(1).find(|&n| n != 0).map(|n| (index, n))
            })
            .collect();
        if moves.is_empty() {
            return None;
        }
        let mut text = self.text.clone();
        for (part, semitones) in moves {
            text = transpose::transpose(&text, semitones, Some(part))?;
        }
        import_musicxml(text.as_bytes()).ok().map(|i| i.score)
    }

    /// Puts an empty measure before the measure `index` of every part.
    pub fn insert_measure(&mut self, index: usize) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = measures::insert(&self.text, index).ok_or(EditError::CannotAdd)?;
        self.replace_all(text)
    }

    /// Takes the measure `index` out of every part, notes and all.
    pub fn delete_measure(&mut self, index: usize) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = measures::delete(&self.text, index).map_err(|e| match e {
            measures::DeleteError::Only => EditError::OnlyMeasure,
            measures::DeleteError::Repeat => EditError::RepeatMeasure,
            measures::DeleteError::Unwritable => EditError::Unwritable,
        })?;
        self.replace_all(text)
    }

    /// Removes the last measure, if no part has a note in it.
    pub fn remove_last_measure(&mut self) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = measures::remove_last(&self.text).ok_or(EditError::NotEmpty)?;
        self.replace_all(text)
    }

    /// Adds a part for `instrument` under the others, called `name`, with empty measures
    /// that follow the first part's meters, keys and barlines.
    pub fn add_part(&mut self, instrument: &Instrument, name: &str) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = parts::add(&self.text, &self.import.score, instrument, name).ok_or(EditError::CannotAddPart)?;
        self.replace_all(text)
    }

    /// Takes a whole part out, notes and all; the only part stays.
    pub fn remove_part(&mut self, index: usize) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = parts::remove(&self.text, index).ok_or(EditError::OnlyPart)?;
        self.replace_all(text)
    }

    /// Changes the key from a measure on. `fifths` (sharps, or flats when negative) is the key
    /// as `part` reads it; every part gets the same key, transposed as it reads. Notes keep
    /// their pitches, and accidentals are written or taken away to say so. One undo step.
    pub fn set_key(&mut self, measure: usize, part: usize, fifths: i8) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        if !(-7..=7).contains(&fifths) {
            return Err(EditError::OutOfRange);
        }
        self.grouped(|editor| {
            let text = signs::set_key(&editor.text, measure, part, fifths).ok_or(EditError::NoNote)?;
            editor.replace_all(text)?;
            for p in 0..editor.import.score.parts.len() {
                editor.respell(p, measure)?;
            }
            Ok(())
        })
    }

    /// Writes the accidentals of a part again from a measure up to its next change of key.
    fn respell(&mut self, part: usize, from: usize) -> Result<(), EditError> {
        let count = self.import.score.parts.get(part).map_or(0, |p| p.measures.len());
        let Some(first) = (from < count).then_some(NoteRef { part, measure: from, note: 0 }) else { return Ok(()) };
        let mut edit = self.begin(first)?;
        for m in from..count {
            let measure = edit.measure(m)?;
            if m > from && measure.changes.iter().any(|c| matches!(c.kind, ChangeKind::Key { .. })) {
                break;
            }
            let all: HashMap<usize, Option<Pitch>> = slots(measure).iter().filter_map(|s| s.pitch.map(|p| (s.index, Some(p)))).collect();
            edit.reaccidental(m, &all)?;
        }
        let edits = edit.finish();
        if edits.is_empty() { Ok(()) } else { self.apply(edits) }
    }

    /// Changes the meter from a measure up to the next change of meter. Notes are counted
    /// again into the new measures and tied over the bar lines; a pickup keeps its length.
    pub fn set_meter(&mut self, measure: usize, beats: u8, beat_type: u8) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        match signs::set_meter(&self.text, measure, beats, beat_type) {
            Ok(text) => self.replace_all(text),
            Err(signs::MeterError::Notes) => {
                let text = rebar::rebar(&self.text, measure, beats, beat_type).ok_or(EditError::MeterNotes)?;
                self.grouped(|editor| {
                    editor.replace_all(text)?;
                    editor.sign_again(measure)
                })
            }
            Err(signs::MeterError::Unwritable) => Err(EditError::Unwritable),
        }
    }

    /// Writes the accidentals that notes from measure `first` on lack now that the bar lines
    /// have moved. Those they already print stay, as a reminder does no harm.
    fn sign_again(&mut self, first: usize) -> Result<(), EditError> {
        for part in 0..self.import.score.parts.len() {
            let measures = self.import.score.parts.get(part).map_or(0, |p| p.measures.len());
            if first >= measures {
                continue;
            }
            let mut edit = self.begin(NoteRef { part, measure: first, note: 0 })?;
            for measure in first..measures {
                edit.sign_missing(measure)?;
            }
            let patches = edit.finish();
            if !patches.is_empty() {
                self.apply(patches)?;
            }
        }
        Ok(())
    }

    /// Puts a dynamic (`pp` to `ff`) under the note; `None`, or the mark that is there
    /// already, takes it away.
    pub fn set_dynamic(&mut self, at: NoteRef, mark: Option<&str>) -> Result<(), EditError> {
        if mark.is_some_and(|m| !signs::DYNAMICS.contains(&m)) {
            return Err(EditError::Unwritable);
        }
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        // A mark goes before the first note of a chord.
        let first = slots(edit.measure(at.measure)?).iter().filter(|s| s.event == chosen.event).map(|s| s.index).min().unwrap_or(at.note);
        let start = edit.note(at.measure, first)?.range.start;
        let text = signs::set_dynamic(&self.text, start, chosen.staff, mark).ok_or(EditError::NoNote)?;
        if text == self.text { Ok(()) } else { self.replace_all(text) }
    }

    /// Writes words over the note, such as "dolce"; empty text removes them.
    pub fn set_text_above(&mut self, at: NoteRef, typed: &str) -> Result<(), EditError> {
        self.set_above(at, typed, signs::Above::Words)
    }

    /// Sets the tempo mark at the note: words, quarter notes a minute, or both ("Allegro
    /// 120"); empty text removes it.
    pub fn set_tempo(&mut self, at: NoteRef, typed: &str) -> Result<(), EditError> {
        self.set_above(at, typed, signs::Above::Tempo)
    }

    /// Boxes a rehearsal mark over the start of the measure, on the top part, where every
    /// player's sheet takes it from; empty text removes it.
    pub fn set_rehearsal(&mut self, measure: usize, typed: &str) -> Result<(), EditError> {
        self.set_above(NoteRef { part: 0, measure, note: 0 }, typed, signs::Above::Rehearsal)
    }

    /// Puts letters (A, B, … then AA, BB, …) on the score, in place of its rehearsal marks and
    /// as one change: every `every` measures, a pickup not counted, or with `None` after each
    /// double bar line. How many were placed; with nowhere to place one, nothing changes.
    pub fn letter_rehearsals(&mut self, every: Option<u32>) -> Result<usize, EditError> {
        let Some(part) = self.import.score.parts.first() else { return Ok(0) };
        let length = part.measures.len();
        let places: Vec<usize> = match every {
            Some(0) => Vec::new(),
            Some(every) => {
                let every = usize::try_from(every).unwrap_or(usize::MAX);
                let first = part.measures.iter().position(|m| !m.implicit).unwrap_or(0);
                std::iter::successors(first.checked_add(every), |at| at.checked_add(every)).take_while(|at| *at < length).collect()
            }
            None => (1..length)
                .filter(|at| {
                    part.measures
                        .get(at - 1)
                        .is_some_and(|m| m.barlines.iter().any(|b| b.location == "right" && b.style.as_deref() == Some("light-light")))
                })
                .collect(),
        };
        if places.is_empty() {
            return Ok(0);
        }
        let marked: Vec<usize> = (0..length)
            .filter(|at| {
                let measure = part.measures.get(*at);
                measure.is_some_and(|m| m.directions.iter().any(|d| matches!(d.kind, crate::DirectionKind::Text { boxed: true, .. })))
            })
            .collect();
        let mut wanted: std::collections::BTreeMap<usize, String> = marked.into_iter().map(|at| (at, String::new())).collect();
        for (number, at) in places.iter().enumerate() {
            let letter = char::from(b'A' + u8::try_from(number % 26).unwrap_or_default());
            wanted.insert(*at, std::iter::repeat_n(letter, number / 26 + 1).collect());
        }
        // From the last measure back, so the places found in the text still hold.
        let mut text = self.text.clone();
        for (measure, letter) in wanted.iter().rev() {
            let (start, staff) = self.chord_start(NoteRef { part: 0, measure: *measure, note: 0 })?;
            text = signs::set_above(&text, start, staff, letter, signs::Above::Rehearsal).ok_or(EditError::NoNote)?;
        }
        if text != self.text {
            self.replace_all(text)?;
        }
        Ok(places.len())
    }

    /// The rehearsal mark at the measure, or nothing.
    pub fn rehearsal(&self, measure: usize) -> String {
        self.above(NoteRef { part: 0, measure, note: 0 }, signs::Above::Rehearsal)
    }

    /// The words over the note, or nothing.
    pub fn text_above(&self, at: NoteRef) -> String {
        self.above(at, signs::Above::Words)
    }

    /// The tempo mark at the note as it would be typed, or nothing.
    pub fn tempo(&self, at: NoteRef) -> String {
        self.above(at, signs::Above::Tempo)
    }

    /// Where the chord of the note starts in the text, and its staff.
    fn chord_start(&self, at: NoteRef) -> Result<(usize, u8), EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let first = slots(edit.measure(at.measure)?).iter().filter(|s| s.event == chosen.event).map(|s| s.index).min().unwrap_or(at.note);
        Ok((edit.note(at.measure, first)?.range.start, chosen.staff))
    }

    fn above(&self, at: NoteRef, kind: signs::Above) -> String {
        self.chord_start(at).map(|(start, _)| signs::above(&self.text, start, kind)).unwrap_or_default()
    }

    fn set_above(&mut self, at: NoteRef, typed: &str, kind: signs::Above) -> Result<(), EditError> {
        if typed.len() > 200 || typed.chars().any(char::is_control) {
            return Err(EditError::Unwritable);
        }
        let (start, staff) = self.chord_start(at)?;
        let text = signs::set_above(&self.text, start, staff, typed, kind).ok_or(EditError::NoNote)?;
        if text == self.text { Ok(()) } else { self.replace_all(text) }
    }

    /// Puts the mark (one of [`MARKS`]) on the note or chord, or takes it away if it is there.
    pub fn toggle_mark(&mut self, at: NoteRef, mark: &str) -> Result<(), EditError> {
        if !MARKS.contains(&mark) {
            return Err(EditError::Unwritable);
        }
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let event = edit.measure(at.measure)?.events.get(chosen.event).ok_or(EditError::NoNote)?;
        // Only a fermata can rest on a rest.
        if event.notes.is_empty() && mark != "fermata" {
            return Err(EditError::Rest);
        }
        let there = event.articulations.iter().any(|name| name == mark || (mark == "fermata" && name.starts_with("fermata")));
        let chord: Vec<usize> = slots(edit.measure(at.measure)?).iter().filter(|s| s.event == chosen.event).map(|s| s.index).collect();
        let first = chord.iter().copied().min().unwrap_or(at.note);
        if there {
            for index in chord {
                edit.note(at.measure, index)?.unmark(mark);
            }
        } else if mark == "fermata" {
            edit.note(at.measure, first)?.notate("<fermata/>".into());
        } else {
            let group = xml::mark_group(mark);
            edit.note(at.measure, first)?.notate(format!("<{group}><{mark}/></{group}>"));
        }
        let edits = edit.finish();
        self.apply(edits)
    }

    /// The music of a part's measures `first` to `last`, to [`Editor::paste_measures`] elsewhere.
    pub fn copy_measures(&self, part: usize, first: usize, last: usize) -> Result<Clip, EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let staves = self.import.score.parts.get(part).ok_or(EditError::NoNote)?.staves;
        clip::copy(&self.text, part, first, last, staves).ok_or(EditError::NoNote)
    }

    /// Puts the copied music in place of what the measures from `first` on hold, as one step.
    /// Ties, slurs and hairpins that led out of the copy are left behind.
    pub fn paste_measures(&mut self, part: usize, first: usize, clip: &Clip) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let staves = self.import.score.parts.get(part).ok_or(EditError::NoNote)?.staves;
        let text = clip::paste(&self.text, part, first, staves, clip).map_err(|e| match e {
            clip::PasteError::Meter => EditError::ClipMeter,
            clip::PasteError::Staves => EditError::ClipStaves,
            clip::PasteError::TooLong => EditError::ClipTooLong,
            clip::PasteError::Unwritable => EditError::Unwritable,
        })?;
        self.replace_all(text)
    }

    /// Writes the chords of the measures `first` to `last` of the part `from` out over the
    /// parts `to`, top note to the first of them: each gets one note of every chord (the
    /// lowest, when there are fewer notes than parts), at the pitch it sounds, in place of
    /// what those measures held. One change.
    pub fn spread_chords(&mut self, from: usize, to: &[usize], first: usize, last: usize) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        self.single_staves(to.iter().chain([&from]))?;
        let text = arrange::spread(&self.text, from, to, first, last)?;
        self.rearranged(text, to, first, last)
    }

    /// Puts what the parts `from` play in the measures `first` to `last` into chords of the part
    /// `into`, at the pitches they sound. The parts that play in a measure must have the same
    /// rhythm there. One change.
    pub fn combine_parts(&mut self, from: &[usize], into: usize, first: usize, last: usize) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        self.single_staves(from.iter().chain([&into]))?;
        let text = arrange::combine(&self.text, from, into, first, last)?;
        self.rearranged(text, &[into], first, last)
    }

    fn single_staves<'p>(&self, parts: impl Iterator<Item = &'p usize>) -> Result<(), EditError> {
        let mut any = false;
        for part in parts {
            let found = self.import.score.parts.get(*part).ok_or(EditError::NoNote)?;
            if found.staves != 1 {
                return Err(EditError::ArrangeParts);
            }
            any = true;
        }
        any.then_some(()).ok_or(EditError::ArrangeParts)
    }

    /// Takes the rearranged text, giving every note that lost the accidental it read by, its
    /// own.
    fn rearranged(&mut self, text: String, parts: &[usize], first: usize, last: usize) -> Result<(), EditError> {
        let score = import_musicxml(text.as_bytes())?.score;
        let ranges = measures::measure_ranges(&text).ok_or(EditError::Unwritable)?;
        let mut out = text.clone();
        // From the end of the text back, so that the places before stay where they are.
        let mut parts = parts.to_vec();
        parts.sort_unstable();
        parts.dedup();
        for part in parts.into_iter().rev() {
            let found = score.parts.get(part).ok_or(EditError::NoNote)?;
            for index in (first..=last).rev() {
                let measure = found.measures.get(index).ok_or(EditError::NoNote)?;
                let notes = slots(measure);
                let pitches: HashMap<usize, Pitch> = notes.iter().filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
                let missing: HashMap<usize, &str> = notes
                    .iter()
                    .filter(|n| n.accidental.is_none() && !n.tie_stop)
                    .filter_map(|n| n.pitch.map(|p| (n, p)))
                    .filter(|(n, p)| (p.alter - context(found, index, &notes, &pitches, n, *p)).abs() > f32::EPSILON)
                    .filter_map(|(n, p)| accidental_name(p.alter).map(|name| (n.index, name)))
                    .collect();
                if missing.is_empty() {
                    continue;
                }
                let range = ranges.get(part).and_then(|m| m.get(index)).ok_or(EditError::Unwritable)?;
                let written = text.get(range.clone()).ok_or(EditError::Unwritable)?;
                out.replace_range(range.clone(), &arrange::sign_notes(written, &missing).ok_or(EditError::Unwritable)?);
            }
        }
        self.replace_all(out)
    }

    /// Starts (`forward`) or ends a repeat at the measure, in every part, or takes it away.
    pub fn toggle_repeat(&mut self, measure: usize, forward: bool) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = signs::toggle_repeat(&self.text, measure, forward).ok_or(EditError::NoNote)?;
        self.replace_all(text)
    }

    /// Puts the first or second ending (`number`) over the measures `first` to `last` of every
    /// part, or takes away the one that starts at `first`. A first ending gets the repeat
    /// sign it goes back by.
    pub fn toggle_ending(&mut self, first: usize, last: usize, number: u8) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        if !(1..=2).contains(&number) {
            return Err(EditError::Unwritable);
        }
        let (mut text, put) = signs::toggle_ending(&self.text, first, last, number).ok_or(EditError::NoNote)?;
        let last = last.max(first);
        let measure = self.import.score.parts.first().and_then(|p| p.measures.get(last));
        let repeats = measure.is_some_and(|m| m.barlines.iter().any(|b| b.repeat.as_deref() == Some("backward")));
        if put && number == 1 && !repeats {
            text = signs::toggle_repeat(&text, last, false).ok_or(EditError::NoNote)?;
        }
        self.replace_all(text)
    }

    /// Makes the measure begin a new system, or with `page` a new page; on one that does,
    /// takes that away. The first measure begins both anyway.
    pub fn toggle_break(&mut self, measure: usize, page: bool) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        if measure == 0 {
            return Err(EditError::NoNote);
        }
        let text = signs::toggle_break(&self.text, measure, page).ok_or(EditError::NoNote)?;
        self.replace_all(text)
    }

    /// Ends the measure with a double bar line, or takes it away.
    pub fn toggle_double_bar(&mut self, measure: usize) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = signs::toggle_double_bar(&self.text, measure).ok_or(EditError::RepeatBar)?;
        self.replace_all(text)
    }

    /// Puts a segno or a coda over the measure, or takes it away.
    pub fn toggle_sign(&mut self, measure: usize, coda: bool) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let text = signs::toggle_sign(&self.text, measure, if coda { "coda" } else { "segno" }).ok_or(EditError::NoNote)?;
        self.replace_all(text)
    }

    /// Lays the score out for a page of `width` by `height` millimetres with margins of
    /// `margin`, with staves `staff` millimetres high.
    pub fn set_page(&mut self, width: f32, height: f32, margin: f32, staff: f32) -> Result<(), EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        // Bounds the engraver accepts, so what is asked for is what is drawn.
        let space = staff / 4.0;
        let fits = (3.0..=12.0).contains(&staff)
            && (60.0..=600.0).contains(&(width / space))
            && (60.0..=900.0).contains(&(height / space))
            && margin >= 0.0
            && margin <= width / 4.0;
        if !fits {
            return Err(EditError::Unwritable);
        }
        let text = signs::set_page(&self.text, width, height, margin, staff).ok_or(EditError::Unwritable)?;
        self.replace_all(text)
    }

    /// Puts a small grace note before the note, a step above it, or takes away the grace
    /// notes that stand there. Says where the note is afterwards.
    pub fn toggle_grace(&mut self, at: NoteRef) -> Result<NoteRef, EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        if chosen.rest {
            return Err(EditError::Rest);
        }
        let measure = edit.measure(at.measure)?;
        let event = measure.events.get(chosen.event).ok_or(EditError::NoNote)?;
        let same = |e: &Event| e.grace && e.voice == event.voice && e.staff == event.staff;
        let mut graces: Vec<usize> = (0..chosen.event).rev().take_while(|&i| measure.events.get(i).is_some_and(same)).collect();
        if chosen.grace {
            graces = vec![chosen.event];
        }
        let all = slots(measure);
        if !graces.is_empty() {
            let gone: Vec<usize> = all.iter().filter(|s| graces.contains(&s.event)).map(|s| s.index).collect();
            let before = gone.iter().filter(|&&i| i < at.note).count();
            for &index in &gone {
                edit.note(at.measure, index)?.remove();
            }
            let patches = edit.finish();
            self.apply(patches)?;
            return Ok(NoteRef { note: at.note - before, ..at });
        }
        let pitch = chosen.pitch.ok_or(EditError::Unpitched)?;
        let step = [Step::C, Step::D, Step::E, Step::F, Step::G, Step::A, Step::B];
        let above = letter(pitch.step) + 1;
        let (step, octave) =
            (step.get(usize::try_from(above % 7).unwrap_or_default()).copied().unwrap_or(Step::C), pitch.octave.saturating_add(i8::from(above > 6)));
        let alter = key_alter(edit.part, at.measure, chosen.staff, chosen.onset, step);
        let alter = if alter == 0.0 { String::new() } else { format!("<alter>{alter}</alter>") };
        let voice = if event.voice.is_empty() { String::new() } else { format!("<voice>{}</voice>", craft_xml::esc(&event.voice)) };
        let staff = if edit.part.staves > 1 { format!("<staff>{}</staff>", event.staff) } else { String::new() };
        let first = all.iter().filter(|s| s.event == chosen.event).map(|s| s.index).min().unwrap_or(at.note);
        let start = edit.note(at.measure, first)?.range.start;
        let indent: String = edit
            .text
            .get(..start)
            .and_then(|before| before.rsplit_once('\n'))
            .map(|(_, line)| line.chars().take_while(|c| c.is_whitespace()).collect())
            .unwrap_or_default();
        let grace = format!(
            "<note><grace slash=\"yes\"/><pitch><step>{step:?}</step>{alter}<octave>{octave}</octave></pitch>{voice}<type>eighth</type>{staff}</note>\n{indent}"
        );
        self.apply(vec![(start..start, grace)])?;
        Ok(NoteRef { note: at.note + 1, ..at })
    }

    /// The middle line of the staff, counted in letters from C0.
    fn middle_line(&self, part: usize, measure: usize, staff: u8) -> i32 {
        let (sign, line) = self.clef(part, measure, staff).unwrap_or_else(|| ("G".to_owned(), 2));
        let on_line = match sign.as_str() {
            "F" => 3 * 7 + 3,
            "C" => 4 * 7,
            _ => 4 * 7 + 4,
        };
        on_line - (i32::from(line) - 3) * 2
    }

    /// Turns the stem of the note up or down, with those beamed to it. One step.
    pub fn set_stem(&mut self, at: NoteRef, up: bool) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        if chosen.rest {
            return Err(EditError::Rest);
        }
        let measure = edit.measure(at.measure)?;
        let group = beam_group(measure, chosen.event);
        let direction = if up { "up" } else { "down" };
        for slot in slots(measure).into_iter().filter(|s| group.contains(&s.event)) {
            edit.note(at.measure, slot.index)?.set("stem", format!("<stem>{direction}</stem>"));
        }
        let patches = edit.finish();
        self.apply(patches)
    }

    /// Joins the note's beam to the chord before it in its voice, or breaks it there. Both
    /// must be eighths or shorter. One step.
    pub fn toggle_beam(&mut self, at: NoteRef) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let measure = edit.measure(at.measure)?;
        let mine = measure.events.get(chosen.event).ok_or(EditError::NoNote)?;
        let patches = beam::toggle(measure, mine, chosen.event).ok_or(EditError::NothingToBeam)?;
        for slot in slots(measure) {
            if let Some(beams) = patches.get(&slot.event) {
                // Only the first note of a chord carries its beams.
                let first = slots(measure).into_iter().find(|s| s.event == slot.event).is_some_and(|s| s.index == slot.index);
                edit.note(at.measure, slot.index)?.beam(if first { beams } else { &[] });
            }
        }
        let patches = edit.finish();
        self.apply(patches)
    }

    /// Gives the staff of the note a second voice in this measure, as a rest to write over,
    /// or, on a second voice that holds only rests, takes that voice away. Where the second
    /// voice is there already, goes to it. Says which note is chosen afterwards.
    pub fn toggle_voice(&mut self, at: NoteRef) -> Result<NoteRef, EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let measure = edit.measure(at.measure)?;
        let all = slots(measure);
        let voice_of = |s: &Slot| measure.events.get(s.event).map(|e| e.voice.clone()).unwrap_or_default();
        let mut voices: Vec<String> = Vec::new();
        for slot in all.iter().filter(|s| s.staff == chosen.staff) {
            let voice = voice_of(slot);
            if !voices.contains(&voice) {
                voices.push(voice);
            }
        }
        let current = voice_of(&chosen);
        if voices.first() != Some(&current) {
            let of_voice: Vec<usize> = all.iter().filter(|s| voice_of(s) == current && s.staff == chosen.staff).map(|s| s.index).collect();
            if all.iter().any(|s| of_voice.contains(&s.index) && !s.rest) {
                return Err(EditError::NoRoom);
            }
            // The step back that led to the voice goes with it.
            let first = *of_voice.first().ok_or(EditError::NoNote)?;
            let start = edit.note(at.measure, first)?.range.start;
            let lead = edit.text.get(..start).map(str::trim_end).filter(|before| before.ends_with("</backup>"));
            let backup = lead.and_then(|before| before.rfind("<backup").map(|from| from..before.len()));
            for &index in &of_voice {
                edit.note(at.measure, index)?.remove();
            }
            let mut patches = edit.finish();
            patches.extend(backup.map(|range| (range, String::new())));
            let back = all.iter().find(|s| s.staff == chosen.staff && Some(&voice_of(s)) == voices.first()).map(|s| s.index);
            self.apply(patches)?;
            return Ok(NoteRef { note: back.unwrap_or(0), ..at });
        }
        if let Some(second) = voices.get(1) {
            let there = all.iter().find(|s| s.staff == chosen.staff && &voice_of(s) == second).map(|s| s.index);
            return Ok(NoteRef { note: there.ok_or(EditError::NoNote)?, ..at });
        }
        let taken: Vec<&str> = measure.events.iter().map(|e| e.voice.as_str()).collect();
        let new = (2..=16u8).map(|n| n.to_string()).find(|n| !taken.contains(&n.as_str())).ok_or(EditError::NoRoom)?;
        let divisions = divisions_at(&self.text, at).ok_or(EditError::NoNote)?;
        let ticks = |time: Time| (time.num() * divisions * 4).checked_div(time.den()).unwrap_or_default();
        // The measure lasts as long as its latest voice; the file's cursor stands where the
        // last thing written left it.
        let length = measure.events.iter().filter(|e| !e.grace).map(|e| ticks(e.onset) + ticks(e.duration)).max().unwrap_or_default();
        let (end, cursor) = signs::cursor(&self.text, at.part, at.measure).ok_or(EditError::NoNote)?;
        if length == 0 {
            return Err(EditError::NoRoom);
        }
        let staff = if edit.part.staves > 1 { format!("<staff>{}</staff>", chosen.staff) } else { String::new() };
        let mut added = String::new();
        if cursor > 0 {
            added.push_str(&format!("  <backup><duration>{cursor}</duration></backup>\n      "));
        }
        added.push_str(&format!("<note><rest measure=\"yes\"/><duration>{length}</duration><voice>{new}</voice>{staff}</note>\n    "));
        let count = all.len();
        self.apply(vec![(end..end, added)])?;
        Ok(NoteRef { note: count, ..at })
    }

    /// Opens (`crescendo`) or closes the sound from the note to the next one of its voice; on
    /// a note where such a hairpin starts, takes it away.
    pub fn toggle_hairpin(&mut self, at: NoteRef, crescendo: bool) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let line = voice_line(edit.part, at)?;
        let here = line.iter().position(|n| n.events_note(at)).ok_or(EditError::NoNote)?;
        let chosen = edit.slot(at)?;
        let start = line.get(here).ok_or(EditError::NoNote)?;
        let from = edit.note(start.measure, start.index)?.range.start;
        let before = self.text.get(..from).ok_or(EditError::NoNote)?.trim_end();
        let standing = before.strip_suffix("</direction>").and_then(|b| {
            let open = b.rfind("<direction>").into_iter().chain(b.rfind("<direction ")).max()?;
            let found = b.get(open..)?;
            (found.contains("<wedge") && !found.contains("</direction>")).then_some(open..before.len())
        });
        if let Some(range) = standing {
            // Its end is the next direction that stops a wedge.
            let rest = self.text.get(from..).ok_or(EditError::NoNote)?;
            let stop = rest.find("<wedge type=\"stop\"").and_then(|i| {
                let lead = rest.get(..i)?;
                let open = lead.rfind("<direction>").into_iter().chain(lead.rfind("<direction ")).max()?;
                let close = i + rest.get(i..)?.find("</direction>")? + "</direction>".len();
                Some(from + open..from + close)
            });
            let mut patches = vec![(range, String::new())];
            patches.extend(stop.map(|r| (r, String::new())));
            return self.apply(patches);
        }
        let next = line.iter().skip(here + 1).find(|n| !n.rest).ok_or(EditError::NothingToSlur)?;
        let until = edit.note(next.measure, next.index + next.count.saturating_sub(1))?.range.end;
        let direction = |kind: &str| {
            format!(
                "<direction placement=\"below\"><direction-type><wedge type=\"{kind}\"/></direction-type><staff>{}</staff></direction>",
                chosen.staff
            )
        };
        let kind = if crescendo { "crescendo" } else { "diminuendo" };
        self.apply(vec![(from..from, format!("{}\n      ", direction(kind))), (until..until, format!("\n      {}", direction("stop")))])
    }

    /// Draws an octave line or a pedal line from the note to the last note of its voice in
    /// measure `last` (or its own measure, when that is earlier). Where such a line starts
    /// at the note, takes it away; an octave line of the other direction is replaced.
    /// Pitches stay as they sound: under an octave line they are written an octave away.
    pub fn toggle_line(&mut self, at: NoteRef, last: usize, kind: LineKind) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let line = voice_line(edit.part, at)?;
        let here = line.iter().position(|n| n.events_note(at)).ok_or(EditError::NoNote)?;
        let chosen = edit.slot(at)?;
        let start = line.get(here).ok_or(EditError::NoNote)?;
        let from = edit.note(start.measure, start.index)?.range.start;
        let tag = if kind == LineKind::Pedal { "pedal" } else { "octave-shift" };
        let (opening, closing) = (format!("<{tag} type=\""), format!("<{tag} type=\"stop\""));
        // The directions standing right before the note: one of them may start a line.
        let mut before = self.text.get(..from).ok_or(EditError::NoNote)?.trim_end();
        let mut standing = None;
        while let Some(rest) = before.strip_suffix("</direction>") {
            let Some(open) = rest.rfind("<direction>").into_iter().chain(rest.rfind("<direction ")).max() else { break };
            let found = before.get(open..).ok_or(EditError::NoNote)?;
            if found.contains(&opening) && !found.contains(&closing) {
                standing = Some((open..before.len(), found.to_string()));
                break;
            }
            before = before.get(..open).ok_or(EditError::NoNote)?.trim_end();
        }
        let end = line.iter().skip(here).take_while(|n| n.measure <= last.max(at.measure)).last().ok_or(EditError::NoNote)?;
        let mut patches = Vec::new();
        let mut same = false;
        if let Some((range, found)) = standing {
            same = kind == LineKind::Pedal || found.contains(&format!("{opening}{}\"", kind.word()));
            // Its end is the next direction that stops such a line.
            let rest = self.text.get(from..).ok_or(EditError::NoNote)?;
            let stop = rest.find(&closing).and_then(|i| {
                let lead = rest.get(..i)?;
                let open = lead.rfind("<direction>").into_iter().chain(lead.rfind("<direction ")).max()?;
                let close = i + rest.get(i..)?.find("</direction>")? + "</direction>".len();
                Some(from + open..from + close)
            });
            patches.push((range, String::new()));
            patches.extend(stop.map(|r| (r, String::new())));
        }
        let until = edit.note(end.measure, end.index + end.count.saturating_sub(1))?.range.end;
        if !same {
            // Another line of this family must not run here: one stop would end both.
            let part_start = self.text.get(..from).and_then(|t| t.rfind("<part ")).unwrap_or(0);
            let earlier = self.text.get(part_start..from).ok_or(EditError::NoNote)?;
            let running = patches.is_empty()
                && (earlier.rfind(&opening) != earlier.rfind(&closing) || self.text.get(from..until).is_some_and(|t| t.contains(&opening)));
            if running {
                return Err(EditError::LineThere);
            }
            let size = if kind == LineKind::Pedal { " line=\"yes\"" } else { " size=\"8\"" };
            let placement = if kind == LineKind::OctaveUp { "above" } else { "below" };
            let direction = |word: &str| {
                format!(
                    "<direction placement=\"{placement}\"><direction-type><{tag} type=\"{word}\"{size}/></direction-type><staff>{}</staff></direction>",
                    chosen.staff
                )
            };
            patches.push((from..from, format!("{}\n      ", direction(kind.word()))));
            patches.push((until..until, format!("\n      {}", direction("stop"))));
        }
        self.apply(patches)
    }

    /// Puts a syllable of the first verse under the note; empty text takes it away. A
    /// syllable typed with a hyphen at its end goes on in the next note's.
    pub fn set_lyric(&mut self, at: NoteRef, text: &str) -> Result<(), EditError> {
        let text = text.trim();
        let word = text.trim_end_matches('-').trim_end();
        if word.len() > 200 || word.chars().any(|c| c.is_control()) {
            return Err(EditError::Unwritable);
        }
        let mut edit = self.begin(at)?;
        let line = voice_line(edit.part, at)?;
        let here = line.iter().position(|n| n.events_note(at)).ok_or(EditError::NoNote)?;
        let chosen = line.get(here).filter(|n| !n.rest).ok_or(EditError::Rest)?;
        // Whether the word began on a note before this one.
        let before = line.iter().take(here).rev().find(|n| !n.rest).and_then(|n| {
            let measure = edit.part.measures.get(n.measure)?;
            let slot = slots(measure).into_iter().find(|s| s.index == n.index)?;
            measure.events.get(slot.event)?.lyrics.iter().find(|l| xml::first_verse(&l.verse)).map(|l| l.syllabic.clone())
        });
        let inside = before.is_some_and(|s| s == "begin" || s == "middle");
        let syllabic = match (inside, text.ends_with('-')) {
            (false, false) => "single",
            (false, true) => "begin",
            (true, true) => "middle",
            (true, false) => "end",
        };
        let xml =
            (!word.is_empty()).then(|| format!("<lyric number=\"1\"><syllabic>{syllabic}</syllabic><text>{}</text></lyric>", craft_xml::esc(word)));
        let (measure, first) = (chosen.measure, chosen.index);
        edit.note(measure, first)?.sing(xml);
        let edits = edit.finish();
        if edits.is_empty() { Ok(()) } else { self.apply(edits) }
    }

    /// Puts a chord symbol, typed as "F#m7" or "Bb/D", over the note, in place of one there;
    /// empty text takes it away.
    pub fn set_chord_symbol(&mut self, at: NoteRef, text: &str) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let chosen = edit.slot(at)?;
        let first = slots(edit.measure(at.measure)?).iter().filter(|s| s.event == chosen.event).map(|s| s.index).min().unwrap_or(at.note);
        let start = edit.note(at.measure, first)?.range.start;
        // What stands between this note and the one before it belongs to this moment.
        let lead = self.text.get(..start).ok_or(EditError::NoNote)?;
        let from = ["</note>", "</backup>", "</forward>", "<measure "].iter().filter_map(|tag| lead.rfind(tag)).max().unwrap_or(0);
        let standing = words::last_harmony(lead.get(from..).unwrap_or_default()).map(|r| from + r.start..from + r.end);
        let new = match text.trim() {
            "" => None,
            text => Some(words::harmony_xml(text, chosen.staff).ok_or(EditError::UnknownChord)?),
        };
        let patch = match (standing, new) {
            (Some(range), new) => (range, new.unwrap_or_default()),
            (None, Some(new)) => (start..start, format!("{new}\n      ")),
            (None, None) => return Ok(()),
        };
        self.apply(vec![patch])
    }

    /// Slurs the note to the next one of its voice. On a note that already starts or ends a
    /// slur, stretches that slur one note further. One undo step.
    pub fn slur(&mut self, at: NoteRef) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let line = voice_line(edit.part, at)?;
        let here = line.iter().position(|n| n.events_note(at)).ok_or(EditError::NothingToSlur)?;
        let slurs = slurs_of(&line);
        let next_after = |from: usize| line.iter().enumerate().skip(from + 1).find(|(_, n)| !n.rest).map(|(i, _)| i);
        let stretched = slurs.iter().find(|s| s.0 == here).or_else(|| slurs.iter().find(|s| s.1 == here));
        match stretched {
            Some(&(_, end, number)) => {
                let further = next_after(end).ok_or(EditError::NothingToSlur)?;
                let (old, new) = (line.get(end).ok_or(EditError::NoNote)?, line.get(further).ok_or(EditError::NoNote)?);
                edit.note(old.measure, old.index)?.unslur("stop", number);
                edit.note(new.measure, new.index)?.notate(format!("<slur type=\"stop\" number=\"{number}\"/>"));
            }
            None => {
                let start = line.get(here).filter(|n| !n.rest).ok_or(EditError::Rest)?;
                let further = next_after(here).ok_or(EditError::NothingToSlur)?;
                let end = line.get(further).ok_or(EditError::NoNote)?;
                // Slurs that overlap need numbers of their own.
                let taken: Vec<u8> = slurs.iter().filter(|s| s.0 <= further && s.1 >= here).map(|s| s.2).collect();
                let number = (1..=6).find(|n| !taken.contains(n)).ok_or(EditError::NothingToSlur)?;
                edit.note(start.measure, start.index)?.notate(format!("<slur type=\"start\" number=\"{number}\"/>"));
                edit.note(end.measure, end.index)?.notate(format!("<slur type=\"stop\" number=\"{number}\"/>"));
            }
        }
        let edits = edit.finish();
        self.apply(edits)
    }

    /// Takes away the slurs that pass over or end at the note.
    pub fn unslur(&mut self, at: NoteRef) -> Result<(), EditError> {
        let mut edit = self.begin(at)?;
        let line = voice_line(edit.part, at)?;
        let here = line.iter().position(|n| n.events_note(at)).ok_or(EditError::NothingToSlur)?;
        let over: Vec<(usize, usize, u8)> = slurs_of(&line).into_iter().filter(|s| (s.0..=s.1).contains(&here)).collect();
        if over.is_empty() {
            return Err(EditError::NothingToSlur);
        }
        for (start, end, number) in over {
            for (i, side) in [(start, "start"), (end, "stop")] {
                let n = line.get(i).ok_or(EditError::NoNote)?;
                edit.note(n.measure, n.index)?.unslur(side, number);
            }
        }
        let edits = edit.finish();
        self.apply(edits)
    }

    fn replace_all(&mut self, text: String) -> Result<(), EditError> {
        self.apply(vec![(0..self.text.len(), text)])
    }

    fn begin(&self, at: NoteRef) -> Result<Edit<'_>, EditError> {
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let part = self.import.score.parts.get(at.part).ok_or(EditError::NoNote)?;
        let notes = xml::scan(&self.text, at.part).ok_or(EditError::NoNote)?;
        Ok(Edit { part, text: &self.text, notes })
    }

    fn apply(&mut self, mut patches: Vec<(Range<usize>, String)>) -> Result<(), EditError> {
        patches.sort_by_key(|p| (p.0.start, p.0.end));
        let mut text = self.text.clone();
        for (range, with) in patches.into_iter().rev() {
            if text.get(range.clone()).is_none() {
                return Err(EditError::NoNote);
            }
            text.replace_range(range, &with);
        }
        let before = beam::rhythms(&self.import.score);
        let replaced = self.set_text(text)?;
        // Measures whose rhythm this edit changed are beamed anew, in the same step.
        let patches = beam::rebeam(&self.text, &self.import.score, &before);
        if !patches.is_empty() {
            let mut text = self.text.clone();
            for (range, with) in patches.into_iter().rev() {
                if text.get(range.clone()).is_some() {
                    text.replace_range(range, &with);
                }
            }
            self.set_text(text)?;
        }
        self.undo.push(replaced);
        trim(&mut self.undo);
        self.redo.clear();
        Ok(())
    }
}

/// One edit being put together: the part's `<note>` elements, changed in place.
struct Edit<'a> {
    part: &'a Part,
    text: &'a str,
    notes: Vec<Vec<NoteXml>>,
}

impl<'a> Edit<'a> {
    fn measure(&self, m: usize) -> Result<&'a Measure, EditError> {
        self.part.measures.get(m).ok_or(EditError::NoNote)
    }

    fn slot(&self, at: NoteRef) -> Result<Slot<'a>, EditError> {
        slots(self.measure(at.measure)?).into_iter().find(|s| s.index == at.note).ok_or(EditError::NoNote)
    }

    fn note(&mut self, measure: usize, index: usize) -> Result<&mut NoteXml, EditError> {
        self.notes.get_mut(measure).and_then(|m| m.get_mut(index)).ok_or(EditError::NoNote)
    }

    /// Whether nothing, such as a chord symbol or a `backup`, stands between two notes.
    fn adjacent(&self, measure: usize, first: usize, second: usize) -> Result<bool, EditError> {
        let notes = self.notes.get(measure).ok_or(EditError::NoNote)?;
        let (a, b) = (notes.get(first).ok_or(EditError::NoNote)?, notes.get(second).ok_or(EditError::NoNote)?);
        Ok(self.text.get(a.range.end..b.range.start).is_some_and(|between| between.trim().is_empty()))
    }

    fn reaccidental(&mut self, m: usize, moved: &HashMap<usize, Option<Pitch>>) -> Result<(), EditError> {
        let wanted = accidentals(self.part, m, &slots(self.measure(m)?), moved);
        for (index, accidental) in wanted {
            let note = self.note(m, index)?;
            match accidental {
                Some(name) => note.set("accidental", format!("<accidental>{name}</accidental>")),
                None => note.drop_all(&["accidental"]),
            }
        }
        Ok(())
    }

    fn sign_missing(&mut self, m: usize) -> Result<(), EditError> {
        let notes = slots(self.measure(m)?);
        let pitches: HashMap<usize, Pitch> = notes.iter().filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
        let missing: Vec<(usize, &str)> = notes
            .iter()
            .filter(|n| !n.tie_stop && n.accidental.is_none())
            .filter_map(|n| {
                let pitch = *pitches.get(&n.index)?;
                let reads = context(self.part, m, &notes, &pitches, n, pitch);
                Some((n.index, accidental_name(pitch.alter).filter(|_| (pitch.alter - reads).abs() > f32::EPSILON)?))
            })
            .collect();
        for (index, name) in missing {
            self.note(m, index)?.set("accidental", format!("<accidental>{name}</accidental>"));
        }
        Ok(())
    }

    /// Drops the ties of the note at `at`, on the side before it, after it, or both.
    fn cut_ties(&mut self, at: NoteRef, before: bool, after: bool) -> Result<(), EditError> {
        for (forward, wanted) in [(false, before), (true, after)] {
            if !wanted {
                continue;
            }
            let Some(other) = tied_neighbour(self.part, at, forward) else { continue };
            let (here, there) = if forward { ("start", "stop") } else { ("stop", "start") };
            self.note(at.measure, at.note)?.untie(here);
            self.note(other.measure, other.note)?.untie(there);
        }
        Ok(())
    }

    /// Takes the beam off the group an event belongs to, which would no longer hold together.
    fn unbeam(&mut self, m: usize, event: usize) -> Result<(), EditError> {
        let measure = self.measure(m)?;
        let group = beam_group(measure, event);
        for slot in slots(measure).into_iter().filter(|s| group.contains(&s.event)) {
            self.note(m, slot.index)?.drop_all(&["beam"]);
        }
        Ok(())
    }

    fn finish(self) -> Vec<(Range<usize>, String)> {
        self.notes.into_iter().flatten().filter_map(|note| note.patch(self.text)).collect()
    }
}

/// One note or rest of a voice, in playing order.
struct Sung {
    measure: usize,
    /// The first `<note>` of its event, and how many notes the event has.
    index: usize,
    count: usize,
    rest: bool,
    slurs: Vec<(u8, bool)>,
}

impl Sung {
    fn events_note(&self, at: NoteRef) -> bool {
        self.measure == at.measure && (self.index..self.index + self.count.max(1)).contains(&at.note)
    }
}

/// The voice the note at `at` is in, grace notes left out.
fn voice_line(part: &Part, at: NoteRef) -> Result<Vec<Sung>, EditError> {
    let measure = part.measures.get(at.measure).ok_or(EditError::NoNote)?;
    let chosen = slots(measure).into_iter().find(|s| s.index == at.note).ok_or(EditError::NoNote)?;
    let event = measure.events.get(chosen.event).ok_or(EditError::NoNote)?;
    let (voice, staff) = (event.voice.clone(), event.staff);
    let mut line = Vec::new();
    for (m, measure) in part.measures.iter().enumerate() {
        let mut index = 0;
        let mut found = Vec::new();
        for event in &measure.events {
            if event.voice == voice && event.staff == staff && !event.grace {
                let slurs = event.slurs.iter().filter(|s| s.kind != "continue").map(|s| (s.number, s.kind == "start")).collect();
                found.push((event.onset, Sung { measure: m, index, count: event.notes.len(), rest: event.notes.is_empty(), slurs }));
            }
            index += event.notes.len().max(1);
        }
        found.sort_by_key(|f| f.0);
        line.extend(found.into_iter().map(|f| f.1));
    }
    Ok(line)
}

/// The slurs of a voice as (first, last, number) places in it.
fn slurs_of(line: &[Sung]) -> Vec<(usize, usize, u8)> {
    let mut open: HashMap<u8, usize> = HashMap::new();
    let mut slurs = Vec::new();
    for (i, note) in line.iter().enumerate() {
        // An end comes before a start on the same note.
        for &(number, _) in note.slurs.iter().filter(|s| !s.1) {
            if let Some(start) = open.remove(&number) {
                slurs.push((start, i, number));
            }
        }
        for &(number, _) in note.slurs.iter().filter(|s| s.1) {
            open.insert(number, i);
        }
    }
    slurs
}

/// The events one primary beam joins, `event` among them.
fn beam_group(measure: &Measure, event: usize) -> Vec<usize> {
    let Some(chosen) = measure.events.get(event) else { return Vec::new() };
    let mut open = Vec::new();
    for (i, e) in measure.events.iter().enumerate().filter(|(_, e)| e.voice == chosen.voice && e.grace == chosen.grace) {
        let Some(beam) = e.beams.iter().find(|b| b.number == 1) else { continue };
        if beam.kind == "begin" {
            open.clear();
        }
        open.push(i);
        if beam.kind == "end" {
            if open.contains(&event) {
                return open;
            }
            open.clear();
        }
    }
    vec![event]
}

/// Puts a new note where a rest was, in the octave nearest the note before it on the staff.
fn enter(edit: &mut Edit, at: NoteRef, rest: &Slot, step: Step) -> Result<(), EditError> {
    let measure = edit.measure(at.measure)?;
    let near = edit
        .part
        .measures
        .iter()
        .take(at.measure + 1)
        .enumerate()
        .rev()
        .find_map(|(m, bar)| {
            slots(bar)
                .into_iter()
                .filter(|s| s.staff == rest.staff && (m < at.measure || s.onset < rest.onset))
                .filter_map(|s| s.pitch.map(|p| ((s.onset, s.index), p)))
                // Of a chord, its first note: the one that was written, the others stacked on it.
                .max_by_key(|((onset, index), _)| (*onset, std::cmp::Reverse(*index)))
                .map(|(_, p)| p)
        })
        .unwrap_or_else(|| middle_of_clef(edit.part, at.measure, rest.staff, rest.onset));
    let mut new = nearest(near, step);
    let notes = slots(measure);
    let pitches = notes.iter().filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
    new.alter = context(edit.part, at.measure, &notes, &pitches, rest, new);
    let event = measure.events.get(rest.event).ok_or(EditError::NoNote)?;
    let written = event.value.map_or_else(|| written_as(event.duration).ok_or(EditError::Unwritable), |v| Ok((v, event.dots)))?;
    edit.reaccidental(at.measure, &HashMap::from([(at.note, Some(new))]))?;
    let note = edit.note(at.measure, at.note)?;
    note.drop_all(&["rest"]);
    note.set("pitch", pitch_xml(new));
    if event.value.is_none() {
        note.set("type", format!("<type>{}</type>", value_name(written.0)));
        note.set_dots(written.1);
    }
    Ok(())
}

fn nearest(to: Pitch, step: Step) -> Pitch {
    let from = i32::from(to.octave) * 7 + letter(to.step);
    let octave = (-1..=1i32)
        .map(|by| i32::from(to.octave) + by)
        .min_by_key(|octave| (octave * 7 + letter(step) - from).abs())
        .unwrap_or_else(|| i32::from(to.octave));
    Pitch { step, alter: 0.0, octave: i8::try_from(octave.clamp(0, 9)).unwrap_or(4) }
}

fn middle_of_clef(part: &Part, measure: usize, staff: u8, onset: Time) -> Pitch {
    let mut octave = 4;
    let mut step = Step::B;
    for (m, bar) in part.measures.iter().enumerate().take(measure + 1) {
        for change in &bar.changes {
            if let ChangeKind::Clef { sign, .. } = &change.kind
                && change.staff.is_none_or(|s| s == staff)
                && (m < measure || change.onset <= onset)
            {
                (step, octave) = match sign.as_str() {
                    "F" => (Step::D, 3),
                    "C" => (Step::C, 4),
                    _ => (Step::B, 4),
                };
            }
        }
    }
    Pitch { step, alter: 0.0, octave }
}

const VALUES: [(NoteValue, &str, u64); 14] = [
    (NoteValue::Maxima, "maxima", 8192),
    (NoteValue::Long, "long", 4096),
    (NoteValue::Breve, "breve", 2048),
    (NoteValue::Whole, "whole", 1024),
    (NoteValue::Half, "half", 512),
    (NoteValue::Quarter, "quarter", 256),
    (NoteValue::Eighth, "eighth", 128),
    (NoteValue::N16, "16th", 64),
    (NoteValue::N32, "32nd", 32),
    (NoteValue::N64, "64th", 16),
    (NoteValue::N128, "128th", 8),
    (NoteValue::N256, "256th", 4),
    (NoteValue::N512, "512th", 2),
    (NoteValue::N1024, "1024th", 1),
];

fn value_name(value: NoteValue) -> &'static str {
    VALUES.iter().find(|v| v.0 == value).map_or("quarter", |v| v.1)
}

fn length_of(value: NoteValue, dots: u8) -> Option<Time> {
    let base = VALUES.iter().find(|v| v.0 == value)?.2;
    if dots > 3 {
        return None;
    }
    let scale = 1u64 << dots;
    Time::new(base * (2 * scale - 1), 1024 * scale)
}

/// The value and dots that last `time`, if one note can.
fn written_as(time: Time) -> Option<(NoteValue, u8)> {
    VALUES.iter().flat_map(|v| (0..=2).map(move |dots| (v.0, dots))).find(|(v, dots)| length_of(*v, *dots) == Some(time))
}

/// Plain values that fill `ticks` from `start`, each beginning on a multiple of itself.
fn fill(start: u64, ticks: u64, divisions: u64) -> Result<Vec<(u64, NoteValue)>, EditError> {
    let (mut at, mut left) = (start, ticks);
    let mut filled = Vec::new();
    while left > 0 {
        let fits = VALUES.iter().filter_map(|(value, _, length)| {
            let ticks = length * divisions;
            (ticks > 0 && ticks.is_multiple_of(256)).then_some((ticks / 256, *value)).filter(|(t, _)| *t <= left)
        });
        let (ticks, value) = fits.clone().find(|(t, _)| at % t == 0).or_else(|| fits.clone().next()).ok_or(EditError::Unwritable)?;
        filled.push((ticks, value));
        at += ticks;
        left -= ticks;
    }
    Ok(filled)
}

/// The divisions per quarter note in force at a note.
fn divisions_at(text: &str, at: NoteRef) -> Option<u64> {
    let root = Options::default().parse(text.as_bytes()).ok()?;
    let part = root.children("part").nth(at.part)?;
    let mut divisions = 1;
    for (m, measure) in part.children("measure").enumerate().take(at.measure + 1) {
        let mut notes = 0;
        for child in measure.elements() {
            if child.name == "note" {
                notes += 1;
            } else if let Some(new) = child.child_text("divisions").filter(|_| child.name == "attributes") {
                divisions = new.trim().parse().ok()?;
            }
            if m == at.measure && notes > at.note {
                break;
            }
        }
    }
    Some(divisions)
}

/// A note or rest of a measure as the model has it.
#[derive(Clone, Copy)]
struct Slot<'a> {
    index: usize,
    /// Its event in [`Measure::events`].
    event: usize,
    rest: bool,
    grace: bool,
    onset: Time,
    staff: u8,
    pitch: Option<Pitch>,
    accidental: Option<&'a str>,
    tie_start: bool,
    tie_stop: bool,
}

/// One entry for each `<note>` of the measure, in file order.
fn slots(measure: &Measure) -> Vec<Slot<'_>> {
    let notes_of = |event: &'_ Event| event.notes.len().max(1);
    measure
        .events
        .iter()
        .enumerate()
        .flat_map(|(e, event)| (0..notes_of(event)).map(move |n| (e, event, event.notes.get(n))))
        .enumerate()
        .map(|(index, (e, event, note))| Slot {
            index,
            event: e,
            rest: note.is_none(),
            grace: event.grace,
            onset: event.onset,
            staff: event.staff,
            pitch: note.and_then(|n| n.pitch),
            accidental: note.and_then(|n| n.accidental.as_deref()),
            tie_start: note.is_some_and(|n| n.tie_start),
            tie_stop: note.is_some_and(|n| n.tie_stop),
        })
        .collect()
}

const STEPS: [Step; 7] = [Step::C, Step::D, Step::E, Step::F, Step::G, Step::A, Step::B];

fn letter(step: Step) -> i32 {
    match step {
        Step::C => 0,
        Step::D => 1,
        Step::E => 2,
        Step::F => 3,
        Step::G => 4,
        Step::A => 5,
        Step::B => 6,
    }
}

/// What the key signature in force does to a letter.
fn key_alter(part: &Part, measure: usize, staff: u8, onset: Time, step: Step) -> f32 {
    let mut fifths = 0i8;
    for (m, bar) in part.measures.iter().enumerate().take(measure + 1) {
        for change in &bar.changes {
            if let ChangeKind::Key { fifths: new, .. } = change.kind
                && change.staff.is_none_or(|s| s == staff)
                && (m < measure || change.onset <= onset)
            {
                fifths = new;
            }
        }
    }
    // The place of each letter, C to B, in the order sharps are added; flats go the other way.
    let order: i32 = [1, 3, 5, 0, 2, 4, 6].get(usize::try_from(letter(step)).unwrap_or(0)).copied().unwrap_or(0);
    let count = i32::from(fifths);
    let (place, sign) = if count >= 0 { (order, 1.0) } else { (6 - order, -1.0) };
    sign * ((count.abs() + 6 - place) / 7) as f32
}

/// The alteration a note of `pitch` reads as without an accidental, after the earlier notes
/// of its measure. `pitches` gives each note's pitch.
fn context(part: &Part, measure: usize, notes: &[Slot], pitches: &HashMap<usize, Pitch>, at: &Slot, pitch: Pitch) -> f32 {
    notes
        .iter()
        .filter(|n| n.staff == at.staff && (n.onset, n.index) < (at.onset, at.index))
        // An alteration carried over a barline by a tie says nothing about the notes after it.
        .filter(|n| !(n.tie_stop && n.accidental.is_none()))
        .filter_map(|n| pitches.get(&n.index).map(|p| ((n.onset, n.index), *p)))
        .filter(|(_, p)| p.step == pitch.step && p.octave == pitch.octave)
        .max_by_key(|(order, _)| *order)
        .map_or_else(|| key_alter(part, measure, at.staff, at.onset, pitch.step), |(_, p)| p.alter)
}

fn accidental_name(alter: f32) -> Option<&'static str> {
    [(-2.0, "flat-flat"), (-1.0, "flat"), (0.0, "natural"), (1.0, "sharp"), (2.0, "double-sharp")]
        .into_iter()
        .find(|(value, _)| (alter - value).abs() < f32::EPSILON)
        .map(|(_, name)| name)
}

/// The accidentals to write (`Some`) or take away (`None`) when the notes in `moved` change.
fn accidentals(part: &Part, measure: usize, notes: &[Slot], moved: &HashMap<usize, Option<Pitch>>) -> HashMap<usize, Option<&'static str>> {
    let old: HashMap<usize, Pitch> = notes.iter().filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
    let mut new = old.clone();
    for (index, pitch) in moved {
        match pitch {
            Some(pitch) => new.insert(*index, *pitch),
            None => new.remove(index),
        };
    }
    let mut wanted = HashMap::new();
    for note in notes {
        let Some(&is) = new.get(&note.index) else { continue };
        let needs = (is.alter - context(part, measure, notes, &new, note, is)).abs() > f32::EPSILON;
        if moved.contains_key(&note.index) {
            let written = (needs && !note.tie_stop).then(|| accidental_name(is.alter)).flatten();
            if written != note.accidental {
                wanted.insert(note.index, written);
            }
            continue;
        }
        let Some(&was) = old.get(&note.index) else { continue };
        // Other notes keep what they print unless the change makes it wrong or useless.
        let needed = (was.alter - context(part, measure, notes, &old, note, was)).abs() > f32::EPSILON;
        if note.tie_stop || needs == needed {
            continue;
        }
        if needs && note.accidental.is_none() {
            wanted.insert(note.index, accidental_name(is.alter));
        } else if !needs && note.accidental.is_some() {
            wanted.insert(note.index, None);
        }
    }
    wanted
}

fn changed(part: &Part, measure: usize, note: &Slot, old: Pitch, change: PitchChange) -> Result<Pitch, EditError> {
    let mut new = old;
    match change {
        PitchChange::Letter(step) => {
            new = nearest(old, step);
            if let Some(bar) = part.measures.get(measure) {
                let notes = slots(bar);
                let pitches = notes.iter().filter(|n| n.index != note.index).filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
                new.alter = context(part, measure, &notes, &pitches, note, new);
            }
        }
        PitchChange::To(step, octave) => {
            new = Pitch { step, alter: 0.0, octave };
            if let Some(bar) = part.measures.get(measure) {
                let notes = slots(bar);
                let pitches = notes.iter().filter(|n| n.index != note.index).filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
                new.alter = context(part, measure, &notes, &pitches, note, new);
            }
        }
        PitchChange::Step(by) => {
            let number = i32::from(old.octave) * 7 + letter(old.step) + i32::from(by);
            new.octave = i8::try_from(number.div_euclid(7)).map_err(|_| EditError::OutOfRange)?;
            new.step = STEPS.get(usize::try_from(number.rem_euclid(7)).unwrap_or(0)).copied().unwrap_or(old.step);
            if let Some(bar) = part.measures.get(measure) {
                let notes = slots(bar);
                let pitches = notes.iter().filter(|n| n.index != note.index).filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
                new.alter = context(part, measure, &notes, &pitches, note, new);
            }
        }
        PitchChange::Semitone(by) => {
            new.alter += f32::from(by);
            if new.alter.abs() > 2.0 || accidental_name(new.alter).is_none() {
                return Err(EditError::OutOfRange);
            }
        }
        PitchChange::Octave(by) => new.octave = old.octave.saturating_add(by),
    }
    if !(0..=9).contains(&new.octave) {
        return Err(EditError::OutOfRange);
    }
    Ok(new)
}

/// The first `<note>` of what comes after `at` in its voice, here or in the next measure.
fn following(part: &Part, at: NoteRef) -> Option<NoteRef> {
    let measure = part.measures.get(at.measure)?;
    let from = slots(measure).into_iter().find(|s| s.index == at.note)?;
    let event = measure.events.get(from.event)?;
    let in_line = |bar: &Measure, s: &Slot| s.staff == from.staff && !s.grace && bar.events.get(s.event).is_some_and(|e| e.voice == event.voice);
    let later = slots(measure).into_iter().filter(|s| in_line(measure, s) && s.onset > from.onset).min_by_key(|s| (s.onset, s.index));
    if let Some(found) = later {
        return Some(NoteRef { note: found.index, ..at });
    }
    let next = at.measure.checked_add(1)?;
    let bar = part.measures.get(next)?;
    let found = slots(bar).into_iter().filter(|s| in_line(bar, s)).min_by_key(|s| (s.onset, s.index))?;
    Some(NoteRef { part: at.part, measure: next, note: found.index })
}

/// The note and every note a tie joins to it.
fn tie_chain(part: &Part, at: NoteRef) -> Vec<NoteRef> {
    let mut chain = vec![at];
    for forward in [true, false] {
        let mut here = at;
        while let Some(next) = tied_neighbour(part, here, forward) {
            here = next;
            chain.push(next);
        }
    }
    chain.sort_by_key(|n| (n.measure, n.note));
    chain
}

fn tied_neighbour(part: &Part, at: NoteRef, forward: bool) -> Option<NoteRef> {
    let notes = slots(part.measures.get(at.measure)?);
    let from = notes.iter().find(|n| n.index == at.note)?;
    if !(if forward { from.tie_start } else { from.tie_stop }) {
        return None;
    }
    let matches = |n: &&Slot| n.staff == from.staff && n.pitch == from.pitch && if forward { n.tie_stop } else { n.tie_start };
    let same = notes.iter().filter(matches).filter(|n| if forward { n.onset > from.onset } else { n.onset < from.onset });
    let near = if forward { same.min_by_key(|n| n.onset) } else { same.max_by_key(|n| n.onset) };
    if let Some(found) = near {
        return Some(NoteRef { note: found.index, ..at });
    }
    let measure = if forward { at.measure.checked_add(1)? } else { at.measure.checked_sub(1)? };
    let notes = slots(part.measures.get(measure)?);
    let others = notes.iter().filter(matches);
    let found = if forward { others.min_by_key(|n| n.onset) } else { others.max_by_key(|n| n.onset) }?;
    Some(NoteRef { part: at.part, measure, note: found.index })
}

fn pitch_xml(pitch: Pitch) -> String {
    let step = match pitch.step {
        Step::C => 'C',
        Step::D => 'D',
        Step::E => 'E',
        Step::F => 'F',
        Step::G => 'G',
        Step::A => 'A',
        Step::B => 'B',
    };
    let alter = if pitch.alter == 0.0 { String::new() } else { format!("<alter>{}</alter>", pitch.alter) };
    format!("<pitch><step>{step}</step>{alter}<octave>{}</octave></pitch>", pitch.octave)
}
