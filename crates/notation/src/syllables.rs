//! Words of a song cut into syllables, to be laid under the notes.
//!
//! A person's own hyphens always win: `ve-chir-nya` is taken as typed. Words without them are cut
//! by the rules of the language, which are those of singing and not of the printed line: one
//! consonant between vowels goes with the vowel after it, and of a cluster only what a word may
//! begin with goes on.

/// The language a text is cut by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    /// Told from the letters: `ієїґ` say Ukrainian, `ыэъё` Russian, other Cyrillic Ukrainian, the rest Spanish.
    #[default]
    Auto,
    Ukrainian,
    Russian,
    Spanish,
}

impl Language {
    /// `uk`, `ru`, `es` or `auto`, as a person or a tool names it.
    pub fn from_code(code: &str) -> Option<Language> {
        match code.trim().to_lowercase().as_str() {
            "auto" | "" => Some(Language::Auto),
            "uk" | "ua" | "ukrainian" => Some(Language::Ukrainian),
            "ru" | "russian" => Some(Language::Russian),
            "es" | "spanish" => Some(Language::Spanish),
            _ => None,
        }
    }

    fn of(text: &str) -> Language {
        let has = |set: &str| text.chars().any(|c| set.contains(c.to_lowercase().next().unwrap_or(c)));
        if has("ієїґ") {
            Language::Ukrainian
        } else if has("ыэъё") {
            Language::Russian
        } else if text.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)) {
            Language::Ukrainian
        } else {
            Language::Spanish
        }
    }
}

/// One thing to put under a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// A syllable, and where it stands in its word: "single", "begin", "middle" or "end".
    Syllable { text: String, syllabic: &'static str },
    /// The note takes no syllable: the one before goes on, as a line.
    Hold,
}

/// The pieces of `text`, in singing order. Words are cut at the hyphens typed in them, or by the
/// rules of `language`; a word ending in a hyphen goes on in the next; `_` alone is a held note.
pub fn pieces(text: &str, language: Language) -> Vec<Piece> {
    let language = if language == Language::Auto { Language::of(text) } else { language };
    // Each word as its syllables; `typed` when the person cut it.
    let mut words: Vec<(Vec<String>, bool)> = Vec::new();
    let mut order: Vec<Option<usize>> = Vec::new();
    let mut open = false;
    for token in text.split_whitespace() {
        if token == "_" {
            order.push(None);
            open = false;
            continue;
        }
        if token.chars().all(|c| matches!(c, '-' | '–' | '—')) {
            // A dash standing alone is punctuation, not a hyphen of a word.
            continue;
        }
        let goes_on = token.ends_with('-');
        let parts: Vec<String> = token.split('-').filter(|p| !p.is_empty()).map(str::to_string).collect();
        let typed = parts.len() > 1 || goes_on || token.starts_with('-');
        if open || (token.starts_with('-') && !words.is_empty()) {
            if let Some(last) = words.last_mut() {
                last.0.extend(parts);
                last.1 = true;
            }
        } else {
            words.push((if typed { parts } else { cut(token, language) }, typed));
            order.push(Some(words.len() - 1));
        }
        open = goes_on;
    }
    // A word without a vowel, such as "в", is sung with the word after it.
    for w in 0..words.len() {
        let bare = words.get(w).is_some_and(|(s, typed)| !*typed && s.len() == 1 && s.iter().all(|t| !t.chars().any(|c| vowel(c, language))));
        if bare && w + 1 < words.len() {
            let lead = words.get(w).map(|x| x.0.concat()).unwrap_or_default();
            if let Some(next) = words.get_mut(w + 1).and_then(|n| n.0.first_mut()) {
                *next = format!("{lead} {next}");
                order.retain(|o| *o != Some(w));
            }
        }
    }
    let mut out = Vec::new();
    for item in order {
        match item {
            None => out.push(Piece::Hold),
            Some(w) => {
                let Some((syllables, _)) = words.get(w) else { continue };
                let n = syllables.len();
                for (i, text) in syllables.iter().enumerate() {
                    let syllabic = match (n, i) {
                        (1, _) => "single",
                        (_, 0) => "begin",
                        (_, i) if i + 1 == n => "end",
                        _ => "middle",
                    };
                    out.push(Piece::Syllable { text: text.clone(), syllabic });
                }
            }
        }
    }
    out
}

fn vowel(c: char, language: Language) -> bool {
    let c = c.to_lowercase().next().unwrap_or(c);
    match language {
        Language::Spanish => "aeiouáéíóúü".contains(c),
        _ => "аеєиіїоуюяыэё".contains(c),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Vowel,
    Consonant,
    /// "й", which ends a syllable.
    Glide,
}

struct Unit {
    text: String,
    kind: Kind,
    /// The first letter, lower case and without an accent.
    base: char,
    /// A strong vowel (a, e, o).
    strong: bool,
    /// An accented weak vowel, which stands apart from a vowel next to it.
    stressed: bool,
}

/// One word cut into syllables by the rules of `language`.
fn cut(word: &str, language: Language) -> Vec<String> {
    // Punctuation around the word stays with its first and last syllable.
    let chars: Vec<char> = word.chars().collect();
    let first = chars.iter().position(|c| c.is_alphabetic()).unwrap_or(chars.len());
    let last = chars.iter().rposition(|c| c.is_alphabetic()).map_or(first, |i| i + 1);
    let (head, core, tail): (String, String, String) =
        (chars[..first].iter().collect(), chars[first..last.max(first)].iter().collect(), chars[last.max(first)..].iter().collect());
    let units = units(&core, language);
    let vowels: Vec<usize> = units.iter().enumerate().filter(|u| u.1.kind == Kind::Vowel).map(|u| u.0).collect();
    let mut starts = vec![0];
    for pair in vowels.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let Some(gap) = units.get(a + 1..b) else { continue };
        if gap.is_empty() {
            if language == Language::Spanish {
                if let (Some(x), Some(y)) = (units.get(a), units.get(b))
                    && ((x.strong && y.strong) || x.stressed || y.stressed)
                {
                    starts.push(b);
                }
            } else {
                starts.push(b);
            }
            continue;
        }
        // A "й" ends the syllable before it.
        let skip = usize::from(gap.first().is_some_and(|u| u.kind == Kind::Glide));
        let Some(cons) = gap.get(skip..) else { continue };
        if cons.is_empty() {
            starts.push(b);
        } else {
            starts.push(b - onset(cons, language));
        }
    }
    let mut syllables: Vec<String> = starts
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let end = starts.get(i + 1).copied().unwrap_or(units.len());
            units.get(s..end).map(|u| u.iter().map(|u| u.text.as_str()).collect()).unwrap_or_default()
        })
        .collect();
    if let Some(first) = syllables.first_mut() {
        first.insert_str(0, &head);
    }
    if let Some(last) = syllables.last_mut() {
        last.push_str(&tail);
    }
    syllables
}

/// How many of the consonants between two vowels go with the vowel after them.
fn onset(cons: &[Unit], language: Language) -> usize {
    let n = cons.len();
    let at = |back: usize| n.checked_sub(back).and_then(|i| cons.get(i));
    let (Some(last), prev) = (at(1), at(2)) else { return 1 };
    let Some(prev) = prev else { return 1 };
    let single = |u: &Unit| u.text.chars().filter(|c| c.is_alphabetic()).count() == 1;
    if language == Language::Spanish {
        let pair = single(prev)
            && single(last)
            && "pbfcgtdk".contains(prev.base)
            && (last.base == 'r' || (last.base == 'l' && prev.base != 't' && prev.base != 'd'));
        return if pair { 2 } else { 1 };
    }
    let sonorant = |c: char| "рлвнм".contains(c);
    let pair = prev.kind == Kind::Consonant
        && ((!sonorant(prev.base) && sonorant(last.base)) || ("сш".contains(prev.base) && "кпстхцч".contains(last.base)));
    if !pair {
        return 1;
    }
    match at(3) {
        Some(lead) if "сзш".contains(lead.base) && "кптбдг".contains(prev.base) && sonorant(last.base) => 3,
        _ => 2,
    }
}

fn units(core: &str, language: Language) -> Vec<Unit> {
    let letters: Vec<char> = core.chars().collect();
    let mut out: Vec<Unit> = Vec::new();
    let mut i = 0;
    while let Some(&c) = letters.get(i) {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let next = letters.get(i + 1).map(|n| n.to_lowercase().next().unwrap_or(*n));
        let attach = !lower.is_alphabetic() || matches!(lower, 'ь' | 'ъ');
        if attach && let Some(previous) = out.last_mut() {
            previous.text.push(c);
            i += 1;
            continue;
        }
        let (text, kind, base, strong, used) = if language == Language::Spanish {
            let base = match lower {
                'á' => 'a',
                'é' => 'e',
                'í' => 'i',
                'ó' => 'o',
                'ú' | 'ü' => 'u',
                other => other,
            };
            let digraph = matches!((lower, next), ('c', Some('h')) | ('l', Some('l')) | ('r', Some('r')));
            let silent_u = lower == 'u' && matches!(out.last().map(|u| u.base), Some('q' | 'g')) && matches!(next, Some('e' | 'i' | 'é' | 'í'));
            let after_qg = matches!(lower, 'q' | 'g')
                && matches!(next, Some('u'))
                && matches!(letters.get(i + 2).map(|n| n.to_lowercase().next().unwrap_or(*n)), Some('e' | 'i' | 'é' | 'í'));
            // "y" is a vowel only at the end of a word, or alone.
            let y = lower == 'y' && i + 1 == letters.len();
            if digraph || after_qg {
                let used = 2;
                (letters[i..i + used].iter().collect::<String>(), Kind::Consonant, base, false, used)
            } else if silent_u {
                (c.to_string(), Kind::Consonant, base, false, 1)
            } else if vowel(lower, language) || y {
                (c.to_string(), Kind::Vowel, if y { 'i' } else { base }, "aeoáéó".contains(lower), 1)
            } else {
                (c.to_string(), Kind::Consonant, base, false, 1)
            }
        } else if vowel(lower, language) {
            (c.to_string(), Kind::Vowel, lower, true, 1)
        } else if lower == 'й' {
            (c.to_string(), Kind::Glide, lower, false, 1)
        } else {
            (c.to_string(), Kind::Consonant, lower, false, 1)
        };
        let stressed = "íú".contains(lower);
        out.push(Unit { text, kind, base, strong, stressed });
        i += used;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str, language: Language) -> Vec<String> {
        pieces(text, language)
            .into_iter()
            .map(|p| match p {
                Piece::Syllable { text, .. } => text,
                Piece::Hold => "_".into(),
            })
            .collect()
    }

    #[test]
    fn ukrainian_words_are_cut_for_singing() {
        assert_eq!(words("вечірня зоря", Language::Auto), ["ве", "чір", "ня", "зо", "ря"]);
        assert_eq!(words("пісня земля сонце", Language::Ukrainian), ["пі", "сня", "зем", "ля", "сон", "це"]);
        assert_eq!(words("мій край", Language::Ukrainian), ["мій", "край"]);
        assert_eq!(words("м'яч", Language::Ukrainian), ["м'яч"]);
    }

    #[test]
    fn spanish_diphthongs_stay_together_and_hiatus_is_split() {
        assert_eq!(words("cielo", Language::Auto), ["cie", "lo"]);
        assert_eq!(words("poeta país", Language::Spanish), ["po", "e", "ta", "pa", "ís"]);
        assert_eq!(words("estrella que", Language::Spanish), ["es", "tre", "lla", "que"]);
    }

    #[test]
    fn typed_hyphens_win_and_a_trailing_hyphen_goes_on() {
        assert_eq!(words("ве-чір-ня зо-ря", Language::Auto), words("вечірня зоря", Language::Auto));
        assert_eq!(words("ве- чір- ня", Language::Auto), ["ве", "чір", "ня"]);
        let found = pieces("ве- чір- ня", Language::Auto);
        let kinds: Vec<&str> = found.iter().filter_map(|p| if let Piece::Syllable { syllabic, .. } = p { Some(*syllabic) } else { None }).collect();
        assert_eq!(kinds, ["begin", "middle", "end"]);
    }

    #[test]
    fn punctuation_stays_with_its_syllable_and_an_underscore_holds_a_note() {
        assert_eq!(words("«Зоря», _ ти", Language::Ukrainian), ["«Зо", "ря»,", "_", "ти"]);
    }
}
