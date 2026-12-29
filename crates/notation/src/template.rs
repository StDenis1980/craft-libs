//! Writing the MusicXML of an empty score.

use std::fmt::Write as _;

/// Divisions per quarter note: fine enough for a 1024th.
const DIVISIONS: u32 = 256;
pub(crate) const MAX_PARTS: usize = 64;
const MAX_MEASURES: u32 = 2000;

/// An instrument a new score can be written for.
#[derive(Debug)]
pub struct Instrument {
    /// Stays the same whatever language the names are shown in.
    pub id: &'static str,
    /// In English.
    pub name: &'static str,
    /// Sign and line of each staff's clef, from the top staff, with the octaves it sounds away.
    clefs: &'static [(&'static str, u8, i8)],
    /// Written to sounding pitch: diatonic steps, semitones, octaves.
    transpose: (i8, i8, i8),
    /// Added to the key signature to give the one the player reads.
    key_shift: i8,
    /// The General MIDI program (from 1) another program plays it with.
    program: u8,
}

const fn instrument(id: &'static str, name: &'static str, program: u8, clefs: &'static [(&'static str, u8, i8)]) -> Instrument {
    Instrument { id, name, clefs, transpose: (0, 0, 0), key_shift: 0, program }
}

const fn transposing(mut base: Instrument, transpose: (i8, i8, i8), key_shift: i8) -> Instrument {
    base.transpose = transpose;
    base.key_shift = key_shift;
    base
}

const TREBLE: &[(&str, u8, i8)] = &[("G", 2, 0)];
const BASS: &[(&str, u8, i8)] = &[("F", 4, 0)];

pub const INSTRUMENTS: [Instrument; 16] = [
    instrument("piano", "Piano", 1, &[("G", 2, 0), ("F", 4, 0)]),
    instrument("voice", "Voice", 53, TREBLE),
    instrument("flute", "Flute", 74, TREBLE),
    instrument("oboe", "Oboe", 69, TREBLE),
    transposing(instrument("clarinet", "Clarinet (B♭)", 72, TREBLE), (-1, -2, 0), 2),
    transposing(instrument("alto-sax", "Alto Saxophone", 66, TREBLE), (-5, -9, 0), 3),
    transposing(instrument("tenor-sax", "Tenor Saxophone", 67, TREBLE), (-1, -2, -1), 2),
    transposing(instrument("trumpet", "Trumpet (B♭)", 57, TREBLE), (-1, -2, 0), 2),
    transposing(instrument("horn", "Horn (F)", 61, TREBLE), (-4, -7, 0), 1),
    instrument("trombone", "Trombone", 58, BASS),
    instrument("violin", "Violin", 41, TREBLE),
    instrument("viola", "Viola", 42, &[("C", 3, 0)]),
    instrument("cello", "Cello", 43, BASS),
    transposing(instrument("double-bass", "Double Bass", 44, BASS), (0, 0, -1), 0),
    instrument("guitar", "Guitar", 25, &[("G", 2, -1)]),
    transposing(instrument("bass-guitar", "Bass Guitar", 34, BASS), (0, 0, -1), 0),
];

/// The written notes an instrument can be expected to play, as MIDI numbers (middle C is 60):
/// a player's ordinary range, not the outer limit.
const RANGES: [(&str, u8, u8); 16] = [
    ("piano", 21, 108),
    ("voice", 48, 84),
    ("flute", 60, 98),
    ("oboe", 58, 93),
    ("clarinet", 52, 96),
    ("alto-sax", 58, 90),
    ("tenor-sax", 58, 90),
    ("trumpet", 54, 86),
    ("horn", 41, 84),
    ("trombone", 40, 77),
    ("violin", 55, 105),
    ("viola", 48, 88),
    ("cello", 36, 84),
    ("double-bass", 40, 67),
    // Written with an eight under the clef, so the notes are those that sound.
    ("guitar", 40, 83),
    ("bass-guitar", 40, 67),
];

impl Instrument {
    /// The usual lowest and highest written note, as MIDI numbers.
    pub fn range(&self) -> Option<(u8, u8)> {
        RANGES.iter().find(|r| r.0 == self.id).map(|r| (r.1, r.2))
    }

    /// The instrument a part is for, by its MIDI program or else its English name.
    pub fn of(part: &crate::Part) -> Option<&'static Instrument> {
        let by_program = part.program.and_then(|p| INSTRUMENTS.iter().find(|i| i.program == p));
        by_program.or_else(|| INSTRUMENTS.iter().find(|i| i.name.eq_ignore_ascii_case(part.name.trim())))
    }

    pub(crate) fn staves(&self) -> usize {
        self.clefs.len()
    }

    /// The key signature the player reads in a concert key of `fifths`.
    pub(crate) fn key_for(&self, fifths: i16) -> i16 {
        let mut written = fifths + i16::from(self.key_shift);
        // A key moved past seven signs is written as its other spelling.
        while written > 7 {
            written -= 12;
        }
        while written < -7 {
            written += 12;
        }
        written
    }
}

/// The `<staves>`, `<clef>` and `<transpose>` of an instrument's first `<attributes>`.
pub(crate) fn staves_xml(instrument: &Instrument) -> String {
    let mut xml = String::new();
    let staves = instrument.staves();
    if staves > 1 {
        let _ = writeln!(xml, "        <staves>{staves}</staves>");
    }
    for (staff, (sign, line, octave)) in instrument.clefs.iter().enumerate() {
        let numbered = if staves > 1 { format!(" number=\"{}\"", staff + 1) } else { String::new() };
        let octave = if *octave == 0 { String::new() } else { format!("<clef-octave-change>{octave}</clef-octave-change>") };
        let _ = writeln!(xml, "        <clef{numbered}><sign>{sign}</sign><line>{line}</line>{octave}</clef>");
    }
    let (diatonic, chromatic, octave) = instrument.transpose;
    if instrument.transpose != (0, 0, 0) {
        let octave = if octave == 0 { String::new() } else { format!("<octave-change>{octave}</octave-change>") };
        let _ = writeln!(xml, "        <transpose><diatonic>{diatonic}</diatonic><chromatic>{chromatic}</chromatic>{octave}</transpose>");
    }
    xml
}

/// What a new score is made of.
#[derive(Debug)]
pub struct NewScore<'a> {
    pub title: &'a str,
    pub composer: &'a str,
    /// From the top: each instrument and the name its staff is given.
    pub parts: Vec<(&'static Instrument, String)>,
    /// Sharps (positive) or flats (negative) of the sounding key, from -7 to 7.
    pub fifths: i8,
    pub beats: u8,
    pub beat_type: u8,
    pub measures: u32,
}

/// The MusicXML of a score with every measure empty, or `None` for a meter, key or size that
/// cannot be written.
pub fn new_score(score: &NewScore) -> Option<String> {
    let meter_ok = (1..=32).contains(&score.beats) && [1, 2, 4, 8, 16, 32].contains(&score.beat_type);
    let size_ok = (1..=MAX_PARTS).contains(&score.parts.len()) && (1..=MAX_MEASURES).contains(&score.measures);
    if !meter_ok || !size_ok || !(-7..=7).contains(&score.fifths) {
        return None;
    }
    let length = u32::from(score.beats) * DIVISIONS * 4 / u32::from(score.beat_type);
    let esc = craft_xml::esc;
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<score-partwise version=\"4.0\">\n");
    // Writing to a string cannot fail.
    let _ = writeln!(xml, "  <work><work-title>{}</work-title></work>", esc(score.title));
    if !score.composer.is_empty() {
        let _ = writeln!(xml, "  <identification><creator type=\"composer\">{}</creator></identification>", esc(score.composer));
    }
    xml.push_str("  <part-list>\n");
    for (i, (instrument, name)) in score.parts.iter().enumerate() {
        let _ = writeln!(xml, "    {}", score_part(&format!("P{}", i + 1), name, instrument));
    }
    xml.push_str("  </part-list>\n");
    for (i, (instrument, _)) in score.parts.iter().enumerate() {
        let _ = writeln!(xml, "  <part id=\"P{}\">", i + 1);
        let fifths = instrument.key_for(i16::from(score.fifths));
        let staves = instrument.clefs.len();
        for number in 1..=score.measures {
            let _ = writeln!(xml, "    <measure number=\"{number}\">");
            if number == 1 {
                let _ = write!(xml, "      <attributes>\n        <divisions>{DIVISIONS}</divisions>\n        <key><fifths>{fifths}</fifths></key>\n");
                let _ = writeln!(xml, "        <time><beats>{}</beats><beat-type>{}</beat-type></time>", score.beats, score.beat_type);
                xml.push_str(&staves_xml(instrument));
                xml.push_str("      </attributes>\n");
            }
            for staff in 1..=staves {
                if staff > 1 {
                    let _ = writeln!(xml, "      <backup><duration>{length}</duration></backup>");
                }
                xml.push_str(&measure_rest(length, staff, staves));
            }
            if number == score.measures {
                xml.push_str("      <barline location=\"right\"><bar-style>light-heavy</bar-style></barline>\n");
            }
            xml.push_str("    </measure>\n");
        }
        xml.push_str("  </part>\n");
    }
    xml.push_str("</score-partwise>\n");
    Some(xml)
}

/// The entry of a part in the part list, with what it is played on.
pub(crate) fn score_part(id: &str, name: &str, instrument: &Instrument) -> String {
    let name = craft_xml::esc(name);
    let program = instrument.program;
    format!(
        "<score-part id=\"{id}\"><part-name>{name}</part-name><score-instrument id=\"{id}-I1\"><instrument-name>{name}</instrument-name></score-instrument><midi-instrument id=\"{id}-I1\"><midi-program>{program}</midi-program></midi-instrument></score-part>"
    )
}

/// A line holding a rest that fills its measure.
pub(crate) fn measure_rest(length: u32, staff: usize, staves: usize) -> String {
    let voice = (staff - 1) * 4 + 1;
    let number = if staves > 1 { format!("<staff>{staff}</staff>") } else { String::new() };
    format!("      <note><rest measure=\"yes\"/><duration>{length}</duration><voice>{voice}</voice>{number}</note>\n")
}

/// The score emptied to `measures` of rests: the same instruments with their clefs, key and
/// time signature, the same page, and no title or music. `None` if it cannot be read so.
pub(crate) fn emptied(text: &str, measures: u32) -> Option<String> {
    if !(1..=MAX_MEASURES).contains(&measures) {
        return None;
    }
    let mut out = String::new();
    let mut kept = 0;
    let root = text.find("<score-partwise")?;
    let body = text.get(root..)?;
    for (name, range) in crate::signs::children(body)? {
        let range = range.start + root..range.end + root;
        if name != "part" && name != "credit" {
            continue;
        }
        out.push_str(text.get(kept..range.start)?);
        kept = range.end;
        if name == "part" {
            out.push_str(&empty_part(text.get(range)?, measures)?);
        }
    }
    out.push_str(text.get(kept..)?);
    Some(out)
}

fn empty_part(part: &str, measures: u32) -> Option<String> {
    let (tag, _) = part.split_once('>')?;
    let first = crate::signs::children(part)?.into_iter().find(|c| c.0 == "measure")?.1;
    let first = part.get(first)?;
    // What opens the first measure: divisions, key, time, staves and clefs.
    let mut opening = String::new();
    for (name, range) in crate::signs::children(first)? {
        match name.as_str() {
            "attributes" => {
                let _ = writeln!(opening, "      {}", first.get(range)?);
            }
            "note" | "backup" | "forward" => break,
            _ => {}
        }
    }
    let value = |name: &str| {
        let rest = opening.split_once(&format!("<{name}>"))?.1;
        rest.split_once('<')?.0.trim().parse::<u32>().ok()
    };
    let (divisions, staves) = (value("divisions").unwrap_or(1), value("staves").unwrap_or(1));
    // Added beats (`3+2`) count together.
    let beats = opening
        .split_once("<beats>")
        .and_then(|rest| rest.1.split_once('<'))
        .map_or(Some(4), |b| b.0.split('+').map(|n| n.trim().parse::<u32>().ok()).sum::<Option<u32>>())?;
    let beat_type = value("beat-type").unwrap_or(4).max(1);
    let whole = divisions.checked_mul(4)?.checked_mul(beats)?;
    let length = (whole % beat_type == 0).then_some(whole / beat_type)?;
    let staves = usize::try_from(staves).ok().filter(|s| (1..=8).contains(s))?;
    let mut out = format!("{tag}>\n");
    for number in 1..=measures {
        let _ = writeln!(out, "    <measure number=\"{number}\">");
        if number == 1 {
            out.push_str(&opening);
        }
        for staff in 1..=staves {
            if staff > 1 {
                let _ = writeln!(out, "      <backup><duration>{length}</duration></backup>");
            }
            out.push_str(&measure_rest(length, staff, staves));
        }
        if number == measures {
            out.push_str("      <barline location=\"right\"><bar-style>light-heavy</bar-style></barline>\n");
        }
        out.push_str("    </measure>\n");
    }
    out.push_str("  </part>");
    Some(out)
}
