//! SMuFL code points.

use craft_notation::NoteValue;

pub const BRACE: char = '\u{E000}';
pub const BRACKET_TOP: char = '\u{E003}';
pub const BRACKET_BOTTOM: char = '\u{E004}';
pub const DOT: char = '\u{E1E7}';
pub const REPEAT_DOT: char = '\u{E044}';
pub const PEDAL_DOWN: char = '\u{E650}';
pub const PEDAL_UP: char = '\u{E655}';
/// One wave of the line after a trill.
pub const WAVY: char = '\u{EAA4}';
pub const METRONOME_DOT: char = '\u{ECB7}';

/// The note of a tempo mark.
pub fn metronome(beat: craft_notation::NoteValue) -> char {
    use craft_notation::NoteValue;
    match beat {
        NoteValue::Breve => '\u{ECA0}',
        NoteValue::Whole => '\u{ECA2}',
        NoteValue::Half => '\u{ECA3}',
        NoteValue::Eighth => '\u{ECA7}',
        NoteValue::N16 => '\u{ECA9}',
        _ => '\u{ECA5}',
    }
}

pub fn clef(sign: &str) -> char {
    match sign {
        "F" => '\u{E062}',
        "C" => '\u{E05C}',
        "percussion" => '\u{E069}',
        "TAB" => '\u{E06D}',
        _ => '\u{E050}',
    }
}

pub fn time_digit(d: u32) -> char {
    char::from_u32(0xE080 + d % 10).unwrap_or(' ')
}

pub fn tuplet_digit(d: u32) -> char {
    char::from_u32(0xE880 + d % 10).unwrap_or(' ')
}

pub fn notehead(value: NoteValue) -> char {
    match value {
        NoteValue::Maxima | NoteValue::Long | NoteValue::Breve => '\u{E0A0}',
        NoteValue::Whole => '\u{E0A2}',
        NoteValue::Half => '\u{E0A3}',
        _ => '\u{E0A4}',
    }
}

pub fn rest(value: NoteValue) -> char {
    match value {
        NoteValue::Maxima | NoteValue::Long | NoteValue::Breve => '\u{E4E2}',
        NoteValue::Whole => '\u{E4E3}',
        NoteValue::Half => '\u{E4E4}',
        NoteValue::Quarter => '\u{E4E5}',
        NoteValue::Eighth => '\u{E4E6}',
        NoteValue::N16 => '\u{E4E7}',
        NoteValue::N32 => '\u{E4E8}',
        _ => '\u{E4E9}',
    }
}

/// Number of flags or beams a note value carries.
pub fn hooks(value: NoteValue) -> u8 {
    match value {
        NoteValue::Eighth => 1,
        NoteValue::N16 => 2,
        NoteValue::N32 => 3,
        NoteValue::N64 => 4,
        NoteValue::N128 | NoteValue::N256 | NoteValue::N512 | NoteValue::N1024 => 5,
        _ => 0,
    }
}

pub fn flag(hooks: u8, up: bool) -> Option<char> {
    let base = 0xE240 + 2 * u32::from(hooks.checked_sub(1)?);
    char::from_u32(base + u32::from(!up))
}

pub fn accidental(name: &str) -> Option<char> {
    Some(match name {
        "flat" => '\u{E260}',
        "natural" => '\u{E261}',
        "sharp" => '\u{E262}',
        "double-sharp" | "sharp-sharp" => '\u{E263}',
        "flat-flat" | "double-flat" => '\u{E264}',
        _ => return None,
    })
}

/// The glyph and whether it sits above the note whatever the stem does.
pub fn articulation(name: &str, above: bool) -> Option<char> {
    let pick = |a: char, b: char| if above { a } else { b };
    Some(match name {
        "accent" => pick('\u{E4A0}', '\u{E4A1}'),
        "staccato" => pick('\u{E4A2}', '\u{E4A3}'),
        "tenuto" => pick('\u{E4A4}', '\u{E4A5}'),
        "staccatissimo" => pick('\u{E4A6}', '\u{E4A7}'),
        "spiccato" => pick('\u{E4AA}', '\u{E4AB}'),
        "detached-legato" => pick('\u{E4B2}', '\u{E4B3}'),
        "stress" => pick('\u{E4B6}', '\u{E4B7}'),
        "unstress" => pick('\u{E4B8}', '\u{E4B9}'),
        "soft-accent" => pick('\u{ED40}', '\u{ED41}'),
        "scoop" => '\u{E5D0}',
        "doit" => '\u{E5D5}',
        "falloff" => '\u{E5D8}',
        "plop" => '\u{E5E0}',
        "shake" => '\u{E56E}',
        "vertical-turn" => '\u{E56A}',
        "strong-accent" => pick('\u{E4AC}', '\u{E4AD}'),
        "fermata" => '\u{E4C0}',
        "fermata-below" => '\u{E4C1}',
        "fermata-very-short" => '\u{E4C2}',
        "fermata-very-short-below" => '\u{E4C3}',
        "fermata-short" => '\u{E4C4}',
        "fermata-short-below" => '\u{E4C5}',
        "fermata-long" => '\u{E4C6}',
        "fermata-long-below" => '\u{E4C7}',
        "fermata-very-long" => '\u{E4C8}',
        "fermata-very-long-below" => '\u{E4C9}',
        "up-bow" => '\u{E612}',
        "down-bow" => '\u{E610}',
        "harmonic" => '\u{E614}',
        "stopped" => '\u{E5E5}',
        "breath-mark" => '\u{E4CE}',
        "trill-mark" => '\u{E566}',
        "turn" | "delayed-turn" => '\u{E567}',
        "inverted-turn" | "delayed-inverted-turn" => '\u{E568}',
        "caesura" => '\u{E4D1}',
        "tremolo-1" => '\u{E220}',
        "tremolo-2" => '\u{E221}',
        "tremolo-3" => '\u{E222}',
        "inverted-mordent" => '\u{E56C}',
        "mordent" => '\u{E56D}',
        _ => return None,
    })
}

/// The single sign SMuFL has for a common dynamic, spaced better than its letters.
pub fn dynamic_sign(name: &str) -> Option<char> {
    Some(match name {
        "pp" => '\u{E52B}',
        "mp" => '\u{E52C}',
        "mf" => '\u{E52D}',
        "ff" => '\u{E52F}',
        "fp" => '\u{E534}',
        "sf" => '\u{E536}',
        "sfz" => '\u{E539}',
        "ppp" => '\u{E52A}',
        "fff" => '\u{E530}',
        _ => return None,
    })
}

/// The dynamic as glyphs, or `None` if it has a letter SMuFL draws no dynamic for.
pub fn dynamic(name: &str) -> Option<Vec<char>> {
    name.chars()
        .map(|c| match c {
            'p' => Some('\u{E520}'),
            'm' => Some('\u{E521}'),
            'f' => Some('\u{E522}'),
            'r' => Some('\u{E523}'),
            's' => Some('\u{E524}'),
            'z' => Some('\u{E525}'),
            'n' => Some('\u{E526}'),
            _ => None,
        })
        .collect()
}
