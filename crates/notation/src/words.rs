//! Lyrics and chord symbols as a person types them, and as the text of a score holds them.

use std::ops::Range;

use crate::{Harmony, Step};

/// What a chord's quality is typed as, and what MusicXML calls it. The first spelling of a
/// quality is the one shown.
const KINDS: [(&str, &str); 30] = [
    ("", "major"),
    ("m", "minor"),
    ("min", "minor"),
    ("-", "minor"),
    ("7", "dominant"),
    ("maj7", "major-seventh"),
    ("M7", "major-seventh"),
    ("m7", "minor-seventh"),
    ("dim", "diminished"),
    ("°", "diminished"),
    ("aug", "augmented"),
    ("+", "augmented"),
    ("dim7", "diminished-seventh"),
    ("°7", "diminished-seventh"),
    ("m7b5", "half-diminished"),
    ("ø", "half-diminished"),
    ("sus4", "suspended-fourth"),
    ("sus", "suspended-fourth"),
    ("sus2", "suspended-second"),
    ("6", "major-sixth"),
    ("m6", "minor-sixth"),
    ("9", "dominant-ninth"),
    ("maj9", "major-ninth"),
    ("m9", "minor-ninth"),
    ("5", "power"),
    ("aug7", "augmented-seventh"),
    ("m(maj7)", "major-minor"),
    ("11", "dominant-11th"),
    ("13", "dominant-13th"),
    ("maj13", "major-13th"),
];

/// A note name at the start of `text` as (letter, semitones), and what follows it.
fn pitch(text: &str) -> Option<(char, i8, &str)> {
    let mut chars = text.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    if !('A'..='G').contains(&letter) {
        return None;
    }
    let rest = chars.as_str();
    for (sign, alter) in [("#", 1), ("♯", 1), ("b", -1), ("♭", -1)] {
        if let Some(rest) = rest.strip_prefix(sign) {
            return Some((letter, alter, rest));
        }
    }
    Some((letter, 0, rest))
}

fn part(name: &str, letter: char, alter: i8) -> String {
    let alter = if alter == 0 { String::new() } else { format!("<{name}-alter>{alter}</{name}-alter>") };
    format!("<{name}><{name}-step>{letter}</{name}-step>{alter}</{name}>")
}

/// The `<harmony>` for a chord typed as "C", "F#m7" or "Bb/D", on `staff`; `None` if the
/// text is not a chord we know.
pub(crate) fn harmony_xml(text: &str, staff: u8) -> Option<String> {
    let (name, bass) = match text.trim().split_once('/') {
        Some((name, bass)) => (name, Some(bass)),
        None => (text.trim(), None),
    };
    let (letter, alter, quality) = pitch(name)?;
    let &(_, kind) = KINDS.iter().find(|k| k.0 == quality)?;
    let bass = match bass {
        Some(bass) => {
            let (letter, alter, rest) = pitch(bass)?;
            if !rest.is_empty() {
                return None;
            }
            part("bass", letter, alter)
        }
        None => String::new(),
    };
    let said = if quality.is_empty() { String::new() } else { format!(" text=\"{}\"", craft_xml::esc(quality)) };
    let staff = if staff > 1 { format!("<staff>{staff}</staff>") } else { String::new() };
    Some(format!("<harmony>{}<kind{said}>{kind}</kind>{bass}{staff}</harmony>", part("root", letter, alter)))
}

/// A chord symbol as it would be typed.
pub fn chord_text(harmony: &Harmony) -> String {
    let note = |step: Step, alter: f32| {
        let sign = match alter {
            a if a > 0.0 => "#",
            a if a < 0.0 => "b",
            _ => "",
        };
        format!("{step:?}{sign}")
    };
    let quality = KINDS.iter().find(|k| k.1 == harmony.kind).map_or_else(|| harmony.text.as_deref().unwrap_or_default(), |k| k.0);
    let mut name = note(harmony.root.step, harmony.root.alter) + quality;
    if let Some(bass) = harmony.bass {
        name.push('/');
        name.push_str(&note(bass.step, bass.alter));
    }
    name
}

/// Where the last chord symbol stands in `text`.
pub(crate) fn last_harmony(text: &str) -> Option<Range<usize>> {
    let start = text.rfind("<harmony>").into_iter().chain(text.rfind("<harmony ")).max()?;
    let end = start + text.get(start..)?.find("</harmony>")? + "</harmony>".len();
    Some(start..end)
}
