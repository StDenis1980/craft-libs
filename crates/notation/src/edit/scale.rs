//! Making the music of a measure longer or shorter by a power of two: lengths, written values
//! and tempo marks together.

/// The written values, shortest first.
const VALUES: [&str; 14] =
    ["1024th", "512th", "256th", "128th", "64th", "32nd", "16th", "eighth", "quarter", "half", "whole", "breve", "long", "maxima"];

/// The written value `by` steps longer (shorter if negative); `None` when there is none.
fn shifted(value: &str, by: i32) -> Option<&'static str> {
    let at = i32::try_from(VALUES.iter().position(|v| *v == value)?).ok()?;
    VALUES.get(usize::try_from(at.checked_add(by)?).ok()?).copied()
}

/// Calls `change` with the text inside each `<name>` element of `xml` (one that has
/// attributes too, but not a self-closing one) and puts what it returns in its place.
/// `None` from `change` stops it, and so does a tag that is never closed.
fn each(xml: &str, name: &str, mut change: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        let after = rest.get(at + open.len()..)?;
        let first = after.chars().next();
        if !matches!(first, Some('>' | ' ' | '\n' | '\t' | '\r')) {
            // Another element that begins with the same letters.
            out.push_str(rest.get(..at + open.len())?);
            rest = after;
            continue;
        }
        let end = after.find('>')?;
        let tag_end = at + open.len() + end + 1;
        if after.get(..end)?.ends_with('/') {
            out.push_str(rest.get(..tag_end)?);
            rest = rest.get(tag_end..)?;
            continue;
        }
        let inner_end = rest.get(tag_end..)?.find(&close)? + tag_end;
        out.push_str(rest.get(..tag_end)?);
        out.push_str(&change(rest.get(tag_end..inner_end)?)?);
        out.push_str(&close);
        rest = rest.get(inner_end + close.len()..)?;
    }
    out.push_str(rest);
    Some(out)
}

/// What scaling a measure did.
pub(super) struct Scaled {
    pub xml: String,
    /// Tempo marks it carried over to the new lengths.
    pub tempo_marks: usize,
}

/// The measure with its lengths times `times / per` (`times` and `per` are powers of two,
/// `shift` is how many written values longer that is), where `per` is already taken out
/// of the divisions: a value `v` written in the measure becomes `v / per * times`.
/// With `tempo`, the tempo marks follow so that the music sounds as fast as it did.
/// `None` when a value or a note cannot be written.
pub(super) fn measure(xml: &str, times: u64, per: u64, shift: i32, tempo: bool) -> Option<Scaled> {
    let length = |v: &str| -> Option<String> {
        // An `<offset>` may be negative (a mark placed before its note).
        let n: i64 = v.trim().parse().ok()?;
        Some((n / i64::try_from(per).ok()?).checked_mul(i64::try_from(times).ok()?)?.to_string())
    };
    let mut out = each(xml, "duration", length)?;
    out = each(&out, "offset", length)?;
    out = each(&out, "note", |note| {
        if note.contains("<grace") {
            return Some(note.to_string());
        }
        let mut note = each(note, "type", |v| shifted(v.trim(), shift).map(str::to_string))?;
        for name in ["normal-type", "tuplet-type"] {
            note = each(&note, name, |v| shifted(v.trim(), shift).map(str::to_string))?;
        }
        Some(note)
    })?;
    let mut marks = 0;
    if tempo {
        out = each(&out, "metronome", |m| {
            marks += 1;
            // The same beats a minute of a longer note.
            each(m, "beat-unit", |v| shifted(v.trim(), shift).map(str::to_string))
        })?;
        out = scale_tempo(&out, times, per, &mut marks)?;
    }
    Some(Scaled { xml: out, tempo_marks: marks })
}

/// `tempo="…"` of `<sound>`, in quarter notes a minute, times `times / per`.
fn scale_tempo(xml: &str, times: u64, per: u64, marks: &mut usize) -> Option<String> {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find("<sound") {
        let tag_end = rest.get(at..)?.find('>')? + at;
        let tag = rest.get(at..tag_end)?;
        out.push_str(rest.get(..at)?);
        match tag.split_once("tempo=\"") {
            Some((before, value)) => {
                let (number, after) = value.split_once('"')?;
                let tempo: f64 = number.trim().parse().ok()?;
                let scaled = tempo * f64::from(u32::try_from(times).ok()?) / f64::from(u32::try_from(per).ok()?);
                if !scaled.is_finite() || scaled <= 0.0 {
                    return None;
                }
                *marks += 1;
                out.push_str(&format!("{before}tempo=\"{}\"{after}", format!("{scaled:.2}").trim_end_matches('0').trim_end_matches('.')));
            }
            None => out.push_str(tag),
        }
        rest = rest.get(tag_end..)?;
    }
    out.push_str(rest);
    Some(out)
}
