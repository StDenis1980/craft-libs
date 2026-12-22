//! Chord symbols as text.

use craft_notation::{Harmony, PitchClass, Step};

pub fn chord_name(harmony: &Harmony) -> String {
    let note = |p: PitchClass| {
        let letter = match p.step {
            Step::C => "C",
            Step::D => "D",
            Step::E => "E",
            Step::F => "F",
            Step::G => "G",
            Step::A => "A",
            Step::B => "B",
        };
        let accidental = match p.alter {
            a if a >= 2.0 => "𝄪",
            a if a > 0.0 => "♯",
            a if a <= -2.0 => "𝄫",
            a if a < 0.0 => "♭",
            _ => "",
        };
        format!("{letter}{accidental}")
    };
    let quality = match harmony.kind.as_str() {
        "major" | "none" => "",
        "minor" => "m",
        "dominant" => "⁷",
        "major-seventh" => "maj⁷",
        "minor-seventh" => "m⁷",
        "diminished" => "°",
        "augmented" => "aug",
        "diminished-seventh" => "°⁷",
        "half-diminished" => "m⁷♭⁵",
        "suspended-fourth" => "sus4",
        "suspended-second" => "sus2",
        "major-sixth" => "⁶",
        "minor-sixth" => "m⁶",
        "dominant-ninth" => "⁹",
        "major-ninth" => "maj⁹",
        "minor-ninth" => "m⁹",
        "power" => "5",
        "augmented-seventh" => "aug⁷",
        "major-minor" => "m(maj⁷)",
        "dominant-11th" => "¹¹",
        "major-11th" => "maj¹¹",
        "minor-11th" => "m¹¹",
        "dominant-13th" => "¹³",
        "major-13th" => "maj¹³",
        "minor-13th" => "m¹³",
        // A quality we have no short form for: the file's own spelling.
        other => harmony.text.as_deref().unwrap_or(other),
    };
    let mut name = format!("{}{quality}", note(harmony.root));
    // A third taken out and a second or fourth put in is a suspension.
    let has = |kind: &str, value| harmony.degrees.iter().any(|d| d.kind == kind && d.value == value && d.alter == 0.0);
    let suspended = [4, 2].into_iter().find(|v| has("subtract", 3) && has("add", *v));
    if let Some(value) = suspended {
        name.push_str(&format!("sus{value}"));
    }
    for degree in &harmony.degrees {
        if suspended.is_some_and(|v| degree.value == 3 && degree.kind == "subtract" || degree.value == v && degree.kind == "add") {
            continue;
        }
        let sign = match degree.alter {
            a if a > 0.0 => "♯",
            a if a < 0.0 => "♭",
            _ => "",
        };
        let prefix = match degree.kind.as_str() {
            "subtract" => "no",
            "add" if sign.is_empty() => "add",
            _ => "",
        };
        name.push_str(&format!("({prefix}{sign}{})", degree.value));
    }
    if let Some(bass) = harmony.bass {
        name.push('/');
        name.push_str(&note(bass));
    }
    name
}
