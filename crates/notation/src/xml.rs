//! The `<note>` elements of a part, as pieces of the file's text that can be changed one by one.

use std::ops::Range;

use craft_xml::{Event, Options};

/// The children of `<note>` in the order MusicXML requires.
const ORDER: [&str; 25] = [
    "grace",
    "cue",
    "chord",
    "pitch",
    "unpitched",
    "rest",
    "duration",
    "tie",
    "instrument",
    "footnote",
    "level",
    "voice",
    "type",
    "dot",
    "accidental",
    "time-modification",
    "stem",
    "notehead",
    "notehead-text",
    "staff",
    "beam",
    "notations",
    "lyric",
    "play",
    "listen",
];

struct Child {
    /// What stands before the element: indentation and comments.
    lead: String,
    name: String,
    xml: String,
}

pub(crate) struct NoteXml {
    /// The element in the text it was read from; empty for a new one.
    pub range: Range<usize>,
    open: String,
    children: Vec<Child>,
    tail: String,
    /// What starts the line the element is on.
    indent: String,
    removed: bool,
    changed: bool,
    /// New notes to write after this one.
    pub after: Vec<NoteXml>,
}

impl NoteXml {
    pub fn rest(ticks: u64, value: &str, voice: &str, staff: Option<u8>) -> Self {
        let mut note = NoteXml {
            range: 0..0,
            open: "<note>".into(),
            children: Vec::new(),
            tail: String::new(),
            indent: String::new(),
            removed: false,
            changed: true,
            after: Vec::new(),
        };
        note.set("rest", "<rest/>".into());
        note.set("duration", format!("<duration>{ticks}</duration>"));
        note.set("voice", format!("<voice>{}</voice>", craft_xml::esc(voice)));
        note.set("type", format!("<type>{value}</type>"));
        if let Some(staff) = staff {
            note.set("staff", format!("<staff>{staff}</staff>"));
        }
        note
    }

    /// A `<note>` element on its own.
    pub fn read(xml: &str) -> Option<NoteXml> {
        read_note(xml, 0..xml.len())
    }

    /// The same note, to be written elsewhere.
    pub fn copy(&self) -> NoteXml {
        NoteXml {
            range: 0..0,
            open: self.open.clone(),
            children: self.children.iter().map(|c| Child { lead: c.lead.clone(), name: c.name.clone(), xml: c.xml.clone() }).collect(),
            tail: self.tail.clone(),
            indent: self.indent.clone(),
            removed: false,
            changed: true,
            after: Vec::new(),
        }
    }

    /// The rest of a note tied over: its pitch and place, without what is said once.
    pub fn continuation(&self) -> NoteXml {
        let mut note = self.chord_copy();
        if !self.has("chord") {
            note.drop_all(&["chord"]);
        }
        note
    }

    /// Whether a tie `start`s or `stop`s here.
    pub fn ties(&self, end: &str) -> bool {
        let marked = |xml: &str| xml.contains(&format!("type=\"{end}\"")) || xml.contains(&format!("type='{end}'"));
        self.children.iter().any(|c| c.name == "tie" && marked(&c.xml))
    }

    /// Makes a rest the one that stands for its whole measure.
    pub fn whole_measure(&mut self) {
        self.set("rest", "<rest measure=\"yes\"/>".into());
    }

    /// Makes a rest one of its written value, not of a whole measure.
    pub fn plain_rest(&mut self) {
        self.set("rest", "<rest/>".into());
    }

    pub fn render(&self) -> String {
        let mut out = self.open.clone();
        for child in &self.children {
            out.push_str(&child.lead);
            out.push_str(&child.xml);
        }
        out.push_str(&self.tail);
        out.push_str("</note>");
        out
    }

    /// The change to make to the text, if there is one.
    pub fn patch(&self, text: &str) -> Option<(Range<usize>, String)> {
        if !self.changed && self.after.is_empty() {
            return None;
        }
        let mut out = if self.removed { String::new() } else { self.render() };
        for (i, new) in self.after.iter().enumerate() {
            if i > 0 || !self.removed {
                out.push_str(&self.indent);
            }
            out.push_str(&new.render());
        }
        let mut range = self.range.clone();
        if self.removed && self.after.is_empty() {
            // Take the line's indentation with it.
            if text.get(..range.start).is_some_and(|before| before.ends_with(&self.indent)) {
                range.start -= self.indent.len();
            }
        }
        Some((range, out))
    }

    pub fn remove(&mut self) {
        self.removed = true;
        self.changed = true;
    }

    /// Whether an element of this name is a child or inside one.
    pub fn has(&self, name: &str) -> bool {
        let tag = format!("<{name}");
        self.children.iter().any(|c| c.xml.match_indices(&tag).any(|(at, _)| c.xml[at + tag.len()..].starts_with(['>', ' ', '/'])))
    }

    pub fn drop_all(&mut self, names: &[&str]) {
        let before = self.children.len();
        self.children.retain(|c| !names.contains(&c.name.as_str()));
        self.changed |= self.children.len() != before;
    }

    /// Puts `lyric` in place of the first verse's syllable, leaving other verses.
    pub fn sing(&mut self, lyric: Option<String>) {
        self.sing_verse(1, lyric, false);
    }

    /// Puts `lyric` in place of the syllable of verse `verse`, leaving other verses. A `fresh`
    /// syllable does not keep the extension line of the one it replaces.
    pub fn sing_verse(&mut self, verse: u8, lyric: Option<String>, fresh: bool) {
        let first = |c: &Child| {
            let tag = c.xml.split('>').next().unwrap_or_default();
            let number = tag.split_once("number=").map(|n| n.1.trim_start_matches(['"', '\'']).split(['"', '\'']).next().unwrap_or_default());
            c.name == "lyric" && if verse == 1 { number.is_none_or(first_verse) } else { number.is_some_and(|n| n == verse.to_string()) }
        };
        let at = self.children.iter().position(first);
        match (at, lyric) {
            (Some(at), Some(xml)) => {
                if let Some(child) = self.children.get_mut(at) {
                    let xml = rewritten(&child.xml, &xml, fresh);
                    self.changed |= child.xml != xml;
                    child.xml = xml;
                }
            }
            (Some(at), None) => {
                self.children.remove(at);
                self.changed = true;
            }
            (None, Some(xml)) => {
                // Before the other verses, `play` and `listen`.
                let after = if verse == 1 {
                    self.children.iter().position(|c| matches!(c.name.as_str(), "lyric" | "play" | "listen"))
                } else {
                    // After the verses before it.
                    self.children
                        .iter()
                        .rposition(|c| c.name == "lyric")
                        .map(|i| i + 1)
                        .or_else(|| self.children.iter().position(|c| matches!(c.name.as_str(), "play" | "listen")))
                };
                let at = after.unwrap_or(self.children.len());
                let lead = self.children.get(at.saturating_sub(1)).map(|c| c.lead.clone()).unwrap_or_default();
                self.children.insert(at, Child { lead, name: "lyric".into(), xml });
                self.changed = true;
            }
            (None, None) => {}
        }
    }

    /// Replaces the first child of this name, or adds one where MusicXML wants it.
    pub fn set(&mut self, name: &str, xml: String) {
        self.changed = true;
        if let Some(child) = self.children.iter_mut().find(|c| c.name == name) {
            child.xml = xml;
            return;
        }
        let rank = |name: &str| ORDER.iter().position(|n| *n == name).unwrap_or(ORDER.len());
        let at = self.children.iter().position(|c| rank(&c.name) > rank(name)).unwrap_or(self.children.len());
        // It goes on a line of its own where its neighbours are on lines of their own.
        let lead = self.children.first().map(|c| c.lead.clone()).unwrap_or_default();
        self.children.insert(at, Child { lead, name: name.into(), xml });
    }

    /// Writes these beams in place of the note's own, leaving a note that has them alone.
    pub fn beam(&mut self, beams: &[(u8, &str)]) {
        let wanted: Vec<String> = beams.iter().map(|(number, kind)| format!("<beam number=\"{number}\">{kind}</beam>")).collect();
        if self.children.iter().filter(|c| c.name == "beam").map(|c| &c.xml).eq(wanted.iter()) {
            return;
        }
        self.drop_all(&["beam"]);
        let rank = |name: &str| ORDER.iter().position(|n| *n == name).unwrap_or(ORDER.len());
        let at = self.children.iter().position(|c| rank(&c.name) > rank("beam")).unwrap_or(self.children.len());
        let lead = self.children.first().map(|c| c.lead.clone()).unwrap_or_default();
        for (i, xml) in wanted.into_iter().enumerate() {
            self.children.insert(at + i, Child { lead: lead.clone(), name: "beam".into(), xml });
        }
        self.changed = true;
    }

    pub fn set_dots(&mut self, dots: u8) {
        self.drop_all(&["dot"]);
        for _ in 0..dots {
            let rank = ORDER.iter().position(|n| *n == "dot").unwrap_or(0);
            let at = self.children.iter().position(|c| ORDER.iter().position(|n| *n == c.name).is_some_and(|r| r > rank));
            let lead = self.children.first().map(|c| c.lead.clone()).unwrap_or_default();
            self.children.insert(at.unwrap_or(self.children.len()), Child { lead, name: "dot".into(), xml: "<dot/>".into() });
        }
        self.changed = true;
    }

    pub fn set_length(&mut self, ticks: u64, value: &str, dots: u8) {
        // A rest that filled its measure is an ordinary rest from now on.
        if let Some(rest) = self.children.iter_mut().find(|c| c.name == "rest") {
            rest.xml = rest.xml.replace(" measure=\"yes\"", "");
        }
        self.set("duration", format!("<duration>{ticks}</duration>"));
        self.set("type", format!("<type>{value}</type>"));
        self.set_dots(dots);
    }

    /// Drops the `start` or `stop` end of a tie, both as sound and as drawn.
    pub fn untie(&mut self, end: &str) {
        let marked = |xml: &str| xml.contains(&format!("type=\"{end}\"")) || xml.contains(&format!("type='{end}'"));
        self.children.retain(|c| !(c.name == "tie" && marked(&c.xml)));
        self.filter_notations(|name, xml| !(name == "tied" && marked(xml)));
        self.changed = true;
    }

    fn filter_notations(&mut self, keep: impl Fn(&str, &str) -> bool) {
        self.children.retain_mut(|c| {
            if c.name != "notations" {
                return true;
            }
            let Some(parts) = elements(&c.xml, 1) else { return true };
            let mut any = false;
            let mut out = c.xml.clone();
            for (name, range) in parts.iter().rev() {
                if keep(name, &c.xml[range.clone()]) {
                    any = true;
                } else {
                    out.replace_range(range.clone(), "");
                }
            }
            c.xml = out;
            any
        });
    }

    /// Takes away the fermata, or the articulation of this name, leaving the others.
    pub fn unmark(&mut self, mark: &str) {
        if mark == "fermata" {
            self.filter_notations(|name, _| name != "fermata");
        } else {
            for child in self.children.iter_mut().filter(|c| c.name == "notations") {
                let Some(groups) = elements(&child.xml, 1) else { continue };
                // From the end, so that the ranges before stay where they are.
                for (_, group) in groups.iter().rev().filter(|g| g.0 == mark_group(mark)) {
                    let inner = child.xml.get(group.clone()).unwrap_or_default().to_string();
                    let Some(marks) = elements(&inner, 1) else { continue };
                    let mut left = inner.clone();
                    for (_, range) in marks.iter().rev().filter(|m| m.0 == mark) {
                        left.replace_range(range.clone(), "");
                    }
                    if marks.iter().all(|m| m.0 == mark) {
                        child.xml.replace_range(group.clone(), "");
                    } else {
                        child.xml.replace_range(group.clone(), &left);
                    }
                }
            }
            // A `notations` left with nothing in it goes too.
            self.filter_notations(|_, _| true);
        }
        self.changed = true;
    }

    /// Drops the `start` or `stop` end of the slur `number`.
    pub fn unslur(&mut self, end: &str, number: u8) {
        self.filter_notations(|name, xml| {
            let has = |key: &str, value: &str| xml.contains(&format!("{key}=\"{value}\"")) || xml.contains(&format!("{key}='{value}'"));
            let numbered = has("number", &number.to_string()) || (number == 1 && !xml.contains("number="));
            !(name == "slur" && has("type", end) && numbered)
        });
        self.changed = true;
    }

    /// Takes off what stands where the note's sound ends, the end of a slur and a fermata,
    /// and returns it. The end of a slur stays when a new one of the same number starts here.
    pub fn take_ends(&mut self) -> Vec<String> {
        fn is(xml: &str, key: &str, value: &str) -> bool {
            xml.contains(&format!("{key}=\"{value}\"")) || xml.contains(&format!("{key}='{value}'"))
        }
        fn number(xml: &str) -> &str {
            xml.split_once("number=").and_then(|n| n.1.trim_start_matches(['"', '\'']).split(['"', '\'']).next()).unwrap_or("1")
        }
        let marks: Vec<(String, String)> = self
            .children
            .iter()
            .filter(|c| c.name == "notations")
            .filter_map(|c| Some((c, elements(&c.xml, 1)?)))
            .flat_map(|(c, parts)| parts.into_iter().filter_map(|(name, range)| Some((name, c.xml.get(range)?.to_string()))))
            .collect();
        let starts: Vec<&str> = marks.iter().filter(|(name, xml)| name == "slur" && is(xml, "type", "start")).map(|(_, xml)| number(xml)).collect();
        let ends: Vec<String> = marks
            .iter()
            .filter(|(name, xml)| name == "fermata" || (name == "slur" && is(xml, "type", "stop") && !starts.contains(&number(xml))))
            .map(|(_, xml)| xml.clone())
            .collect();
        if !ends.is_empty() {
            self.filter_notations(|_, xml| !ends.iter().any(|end| end == xml));
            self.changed = true;
        }
        ends
    }

    pub fn make_rest(&mut self) {
        self.drop_all(&["pitch", "unpitched", "chord", "tie", "accidental", "stem", "notehead", "notehead-text", "beam", "lyric"]);
        self.filter_notations(|name, _| matches!(name, "slur" | "tuplet" | "fermata"));
        self.set("rest", "<rest/>".into());
    }

    /// What the first note of a chord holds for the whole chord.
    pub fn carried(&self) -> Vec<(String, String)> {
        let shared = |c: &&Child| matches!(c.name.as_str(), "beam" | "lyric" | "notations");
        self.children.iter().filter(shared).map(|c| (c.name.clone(), c.xml.clone())).collect()
    }

    /// The same note again, to follow it as part of its chord.
    pub fn chord_copy(&self) -> NoteXml {
        let own = |c: &&Child| !matches!(c.name.as_str(), "chord" | "tie" | "accidental" | "beam" | "lyric" | "notations" | "notehead-text");
        let mut note = NoteXml {
            range: 0..0,
            open: "<note>".into(),
            children: self.children.iter().filter(own).map(|c| Child { lead: c.lead.clone(), name: c.name.clone(), xml: c.xml.clone() }).collect(),
            tail: self.tail.clone(),
            indent: self.indent.clone(),
            removed: false,
            changed: true,
            after: Vec::new(),
        };
        note.set("chord", "<chord/>".into());
        note
    }

    /// Adds the `start` or `stop` end of a tie, both as sound and as drawn.
    pub fn tie(&mut self, end: &str) {
        let rank = |name: &str| ORDER.iter().position(|n| *n == name).unwrap_or(ORDER.len());
        let at = self.children.iter().position(|c| rank(&c.name) > rank("tie")).unwrap_or(self.children.len());
        let lead = self.children.first().map(|c| c.lead.clone()).unwrap_or_default();
        self.children.insert(at, Child { lead, name: "tie".into(), xml: format!("<tie type=\"{end}\"/>") });
        self.notate(format!("<tied type=\"{end}\"/>"));
    }

    /// Adds a mark to the note's `<notations>`, making them if there are none.
    pub fn notate(&mut self, mark: String) {
        let open = self.children.iter_mut().find(|c| c.name == "notations" && c.xml.ends_with("</notations>"));
        match open {
            Some(notations) => {
                let close = notations.xml.len() - "</notations>".len();
                notations.xml.insert_str(close, &mark);
                self.changed = true;
            }
            None => self.set("notations", format!("<notations>{mark}</notations>")),
        }
    }

    /// Counts the note as one of three played in the time of two; `end` marks the first and
    /// the last of the group.
    /// Counts the note as one of `actual` in the time of `normal`.
    pub fn tuplet(&mut self, (actual, normal): (u32, u32), end: Option<&str>) {
        self.set(
            "time-modification",
            format!("<time-modification><actual-notes>{actual}</actual-notes><normal-notes>{normal}</normal-notes></time-modification>"),
        );
        if let Some(end) = end {
            self.notate(format!("<tuplet type=\"{end}\"/>"));
        }
    }

    /// Stops counting the note as one of a group.
    pub fn untriplet(&mut self) {
        self.drop_all(&["time-modification"]);
        self.filter_notations(|name, _| name != "tuplet");
    }

    /// Becomes the first note of its chord.
    pub fn take_over(&mut self, carried: Vec<(String, String)>) {
        self.drop_all(&["chord"]);
        for (name, xml) in carried {
            if self.children.iter().any(|c| c.name == name) {
                continue;
            }
            self.set(&name, xml);
        }
    }
}

/// Whether a `number` of a lyric names the first verse: "1", or as some programs write it,
/// "part1verse1".
pub(crate) fn first_verse(number: &str) -> bool {
    number == "1" || number.ends_with("verse1")
}

/// The lyric `old` with the syllable of `new`: its number, place and extension line stay.
fn rewritten(old: &str, new: &str, fresh: bool) -> String {
    let (Some(open), Some(parts), Some(inner)) =
        (old.find('>').and_then(|i| old.get(..=i)), elements(old, 1), new.split_once('>').and_then(|n| n.1.strip_suffix("</lyric>")))
    else {
        return new.to_string();
    };
    if open.ends_with("/>") {
        return new.to_string();
    }
    let kept: String = parts
        .iter()
        .filter(|p| !matches!(p.0.as_str(), "syllabic" | "text" | "elision") && !(fresh && p.0 == "extend"))
        .filter_map(|p| old.get(p.1.clone()))
        .collect();
    format!("{open}{inner}{kept}</lyric>")
}

/// The elements at `depth` below the start of `xml`, with where each sits.
fn elements(xml: &str, depth: usize) -> Option<Vec<(String, Range<usize>)>> {
    let mut events = Options::default().events(xml.as_bytes());
    let mut open = 0;
    let mut start = 0;
    let mut found = Vec::new();
    loop {
        let event = events.next().ok()?;
        let span = events.span();
        match event {
            None => return Some(found),
            Some(Event::Start { .. }) => {
                if open == depth {
                    start = span.start;
                }
                open += 1;
            }
            Some(Event::End { name }) => {
                open -= 1;
                if open == depth {
                    found.push((name, start..span.end));
                }
            }
            Some(_) => {}
        }
    }
}

/// The notes of every measure of part `part`.
pub(crate) fn scan(text: &str, part: usize) -> Option<Vec<Vec<NoteXml>>> {
    let mut events = Options::default().events(text.as_bytes());
    let mut open: Vec<String> = Vec::new();
    let mut parts = 0usize;
    let mut measures: Vec<Vec<NoteXml>> = Vec::new();
    let mut start = 0;
    loop {
        let event = events.next().ok()?;
        let span = events.span();
        match event {
            None => return Some(measures),
            Some(Event::Start { name, .. }) => {
                match (open.len(), name.as_str()) {
                    (1, "part") => parts += 1,
                    (2, "measure") if parts == part + 1 && open.last().is_some_and(|n| n == "part") => measures.push(Vec::new()),
                    (3, "note") => start = span.start,
                    _ => {}
                }
                open.push(name);
            }
            Some(Event::End { .. }) => {
                let name = open.pop()?;
                if open.len() == 3 && name == "note" && parts == part + 1 && open.last().is_some_and(|n| n == "measure") {
                    measures.last_mut()?.push(read_note(text, start..span.end)?);
                }
            }
            Some(_) => {}
        }
    }
}

fn read_note(text: &str, range: Range<usize>) -> Option<NoteXml> {
    let whole = text.get(range.clone())?;
    let parts = elements(whole, 1)?;
    let head = whole.find('>')? + 1;
    let close = whole.rfind("</")?;
    let mut end = head;
    let mut children = Vec::new();
    for (name, at) in parts {
        children.push(Child { lead: whole.get(end..at.start)?.into(), name, xml: whole.get(at.clone())?.into() });
        end = at.end;
    }
    let before = text.get(..range.start)?;
    let indent = before.rfind('\n').map(|at| &before[at..]).filter(|s| s.trim().is_empty()).unwrap_or_default();
    Some(NoteXml {
        open: whole.get(..head)?.into(),
        tail: whole.get(end..close)?.into(),
        indent: indent.strip_prefix('\n').map_or_else(String::new, |rest| format!("\n{rest}")),
        children,
        range,
        removed: false,
        changed: false,
        after: Vec::new(),
    })
}

/// The text with part `part` counting `by` times as many divisions to the beat.
pub(crate) fn rescale(text: &str, part: usize, by: u64) -> Option<String> {
    let mut events = Options::default().events(text.as_bytes());
    let mut open = 0;
    let mut parts = 0usize;
    let mut numbers = Vec::new();
    let mut counting = None;
    loop {
        let event = events.next().ok()?;
        let span = events.span();
        match event {
            None => break,
            Some(Event::Start { name, .. }) => {
                if open == 1 && name == "part" {
                    parts += 1;
                }
                if parts == part + 1 && matches!(name.as_str(), "divisions" | "duration" | "offset") {
                    counting = Some(span.end);
                }
                open += 1;
            }
            Some(Event::End { .. }) => {
                open -= 1;
                if let Some(start) = counting.take() {
                    numbers.push(start..span.start);
                }
            }
            Some(_) => {}
        }
    }
    let mut out = text.to_string();
    for range in numbers.into_iter().rev() {
        let old: i64 = text.get(range.clone())?.trim().parse().ok()?;
        out.replace_range(range, &old.checked_mul(i64::try_from(by).ok()?)?.to_string());
    }
    Some(out)
}

/// The element of `<notations>` a mark is written in.
pub(crate) fn mark_group(mark: &str) -> &'static str {
    match mark {
        "trill-mark" | "turn" | "inverted-turn" | "mordent" | "inverted-mordent" => "ornaments",
        "up-bow" | "down-bow" => "technical",
        _ => "articulations",
    }
}
