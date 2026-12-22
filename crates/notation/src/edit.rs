//! Editing a score by patching its own MusicXML text.
//!
//! The model does not hold everything a file says, so a score is never written back from it.
//! [`Editor`] keeps the file's text and replaces only the `<pitch>` and `<accidental>` elements
//! an edit touches. A file saved without edits is byte for byte the file that was opened.

use std::collections::HashMap;
use std::ops::Range;

use craft_xml::{Event as Xml, Options};

use crate::musicxml::{MAX_SCORE_BYTES, MXL_LIMITS, root_file};
use crate::{ChangeKind, Import, Measure, Part, Pitch, Step, Time, import_musicxml};

/// Edits that can be taken back.
const HISTORY: usize = 100;

/// A note by its place: the `note`th note that is not a rest, counted from 0 in file order,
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
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    Read(#[from] crate::Error),
    #[error(transparent)]
    Zip(#[from] craft_zip::Error),
    #[error("only UTF-8 files can be edited")]
    Encoding,
    #[error("there is no such note")]
    NoNote,
    #[error("an unpitched note has no pitch to change")]
    Unpitched,
    #[error("a tablature note would no longer match its string and fret")]
    Tablature,
    #[error("the note cannot go further that way")]
    OutOfRange,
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
        if !self.editable {
            return Err(EditError::Encoding);
        }
        let part = self.import.score.parts.get(at.part).ok_or(EditError::NoNote)?;
        let measure = part.measures.get(at.measure).ok_or(EditError::NoNote)?;
        let notes = placed(measure);
        let chosen = notes.iter().find(|n| n.index == at.note).ok_or(EditError::NoNote)?;
        let old = chosen.pitch.ok_or(EditError::Unpitched)?;
        let new = changed(part, at.measure, chosen, old, change)?;

        let tied = tie_chain(part, at);
        let mut measures: Vec<usize> = tied.iter().map(|n| n.measure).collect();
        measures.dedup();
        let source = scan(&self.text, at.part).ok_or(EditError::NoNote)?;
        let mut patches: Vec<(Range<usize>, String)> = Vec::new();
        for m in measures {
            let measure = part.measures.get(m).ok_or(EditError::NoNote)?;
            let moved: HashMap<usize, Pitch> = tied.iter().filter(|n| n.measure == m).map(|n| (n.note, new)).collect();
            let elements = source.get(m).ok_or(EditError::NoNote)?;
            let before = placed(measure);
            let wanted = accidentals(part, m, &before, &moved);
            for note in &before {
                let element = elements.get(note.index).ok_or(EditError::NoNote)?;
                if let Some(pitch) = moved.get(&note.index) {
                    if element.fingered {
                        return Err(EditError::Tablature);
                    }
                    let range = element.pitch.clone().ok_or(EditError::Unpitched)?;
                    patches.push((range, pitch_xml(*pitch)));
                }
                let Some(accidental) = wanted.get(&note.index) else { continue };
                let written = accidental.map(|name| format!("<accidental>{name}</accidental>")).unwrap_or_default();
                match &element.accidental {
                    Some(range) => patches.push((range.clone(), written)),
                    None if !written.is_empty() => patches.push((element.insert..element.insert, written)),
                    None => {}
                }
            }
        }

        patches.sort_by_key(|p| (p.0.start, p.0.end));
        let mut text = self.text.clone();
        for (range, with) in patches.into_iter().rev() {
            if text.get(range.clone()).is_none() {
                return Err(EditError::NoNote);
            }
            text.replace_range(range, &with);
        }
        let replaced = self.set_text(text)?;
        self.undo.push(replaced);
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
        Ok(())
    }
}

/// A note of a measure as the model has it.
struct Placed<'a> {
    index: usize,
    onset: Time,
    staff: u8,
    pitch: Option<Pitch>,
    accidental: Option<&'a str>,
    tie_start: bool,
    tie_stop: bool,
}

fn placed(measure: &Measure) -> Vec<Placed<'_>> {
    measure
        .events
        .iter()
        .flat_map(|event| event.notes.iter().map(move |note| (event, note)))
        .enumerate()
        .map(|(index, (event, note))| Placed {
            index,
            onset: event.onset,
            staff: event.staff,
            pitch: note.pitch,
            accidental: note.accidental.as_deref(),
            tie_start: note.tie_start,
            tie_stop: note.tie_stop,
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
fn context(part: &Part, measure: usize, notes: &[Placed], pitches: &HashMap<usize, Pitch>, at: &Placed, pitch: Pitch) -> f32 {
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
fn accidentals(part: &Part, measure: usize, notes: &[Placed], moved: &HashMap<usize, Pitch>) -> HashMap<usize, Option<&'static str>> {
    let old: HashMap<usize, Pitch> = notes.iter().filter_map(|n| n.pitch.map(|p| (n.index, p))).collect();
    let mut new = old.clone();
    new.extend(moved.iter().map(|(i, p)| (*i, *p)));
    let mut wanted = HashMap::new();
    for note in notes {
        let (Some(&was), Some(&is)) = (old.get(&note.index), new.get(&note.index)) else { continue };
        let needs = (is.alter - context(part, measure, notes, &new, note, is)).abs() > f32::EPSILON;
        if moved.contains_key(&note.index) {
            let written = (needs && !note.tie_stop).then(|| accidental_name(is.alter)).flatten();
            if written != note.accidental {
                wanted.insert(note.index, written);
            }
            continue;
        }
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

fn changed(part: &Part, measure: usize, note: &Placed, old: Pitch, change: PitchChange) -> Result<Pitch, EditError> {
    let mut new = old;
    match change {
        PitchChange::Step(by) => {
            let number = i32::from(old.octave) * 7 + letter(old.step) + i32::from(by);
            new.octave = i8::try_from(number.div_euclid(7)).map_err(|_| EditError::OutOfRange)?;
            new.step = STEPS.get(usize::try_from(number.rem_euclid(7)).unwrap_or(0)).copied().unwrap_or(old.step);
            if let Some(bar) = part.measures.get(measure) {
                let notes = placed(bar);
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
    let notes = placed(part.measures.get(at.measure)?);
    let from = notes.iter().find(|n| n.index == at.note)?;
    if !(if forward { from.tie_start } else { from.tie_stop }) {
        return None;
    }
    let matches = |n: &&Placed| n.staff == from.staff && n.pitch == from.pitch && if forward { n.tie_stop } else { n.tie_start };
    let same = notes.iter().filter(matches).filter(|n| if forward { n.onset > from.onset } else { n.onset < from.onset });
    let near = if forward { same.min_by_key(|n| n.onset) } else { same.max_by_key(|n| n.onset) };
    if let Some(found) = near {
        return Some(NoteRef { note: found.index, ..at });
    }
    let measure = if forward { at.measure.checked_add(1)? } else { at.measure.checked_sub(1)? };
    let notes = placed(part.measures.get(measure)?);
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

/// Where the parts of one `<note>` sit in the text.
#[derive(Default)]
struct NoteXml {
    pitch: Option<Range<usize>>,
    accidental: Option<Range<usize>>,
    /// Where an `<accidental>` goes if the note has none.
    insert: usize,
    fingered: bool,
}

/// The notes (rests left out) of every measure of part `part`.
fn scan(text: &str, part: usize) -> Option<Vec<Vec<NoteXml>>> {
    let mut events = Options::default().events(text.as_bytes());
    let mut open: Vec<String> = Vec::new();
    let mut parts = 0usize;
    let mut measures: Vec<Vec<NoteXml>> = Vec::new();
    let mut note: Option<(NoteXml, bool, bool)> = None;
    let mut started = 0;
    loop {
        let event = events.next().ok()?;
        let span = events.span();
        match event {
            None => return Some(measures),
            Some(Xml::Start { name, .. }) => {
                let inside = parts == part + 1;
                match (open.len(), name.as_str()) {
                    (1, "part") => parts += 1,
                    (2, "measure") if inside && open.last().is_some_and(|n| n == "part") => measures.push(Vec::new()),
                    (3, "note") if inside && open.last().is_some_and(|n| n == "measure") => note = Some((NoteXml::default(), false, false)),
                    _ => {}
                }
                if let Some((found, rest, placed)) = &mut note {
                    match (open.len(), name.as_str()) {
                        (4, "rest") => *rest = true,
                        (4, "pitch" | "accidental") => started = span.start,
                        (
                            4,
                            "time-modification" | "stem" | "notehead" | "notehead-text" | "staff" | "beam" | "notations" | "lyric" | "play"
                            | "listen",
                        ) if !*placed => {
                            found.insert = span.start;
                            *placed = true;
                        }
                        (_, "string" | "fret") => found.fingered = true,
                        _ => {}
                    }
                }
                open.push(name);
            }
            Some(Xml::End { .. }) => {
                let name = open.pop()?;
                let Some((found, _, placed)) = &mut note else { continue };
                match (open.len(), name.as_str()) {
                    (4, "pitch") => found.pitch = Some(started..span.end),
                    (4, "accidental") => found.accidental = Some(started..span.end),
                    (3, "note") => {
                        if !*placed {
                            found.insert = span.start;
                        }
                        if let Some((found, false, _)) = note.take() {
                            measures.last_mut()?.push(found);
                        }
                    }
                    _ => {}
                }
            }
            Some(_) => {}
        }
    }
}
