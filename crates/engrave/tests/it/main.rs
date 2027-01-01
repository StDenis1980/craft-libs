use craft_engrave::{Error, Item, Options, Page, SvgOptions, engrave, to_svg};
#[cfg(feature = "pdf")]
use craft_engrave::{PdfError, PdfFonts, to_pdf};
use craft_notation::{Score, import_musicxml};

fn score(measure: &str, measures: usize) -> Score {
    let mut xml =
        String::from(r#"<score-partwise><part-list><score-part id="P1"><part-name>A &lt; B</part-name></score-part></part-list><part id="P1">"#);
    for i in 0..measures {
        let divisions = if i == 0 { "<attributes><divisions>256</divisions></attributes>" } else { "" };
        xml.push_str(&format!(r#"<measure number="{}">{divisions}{measure}</measure>"#, i + 1));
    }
    xml.push_str("</part></score-partwise>");
    import_musicxml(xml.as_bytes()).unwrap().score
}

fn glyphs(pages: &[Page], wanted: char) -> Vec<(f32, f32)> {
    let items = pages.iter().flat_map(|p| &p.items);
    items.filter_map(|i| if let Item::Glyph { x, y, code, .. } = i { (*code == wanted).then_some((*x, *y)) } else { None }).collect()
}

fn note(extra: &str, step: &str, duration: u32, kind: &str) -> String {
    format!("<note {extra}><pitch><step>{step}</step><octave>4</octave></pitch><duration>{duration}</duration><type>{kind}</type></note>")
}

const BLACK_HEAD: char = '\u{E0A4}';
const THREE: char = '\u{E883}';

#[test]
fn every_printed_note_is_on_a_page() {
    let measure = note("", "C", 256, "quarter").repeat(3) + &note(r#"print-object="no""#, "D", 256, "quarter");
    let options = Options::default();
    let pages = engrave(&score(&measure, 120), &options).unwrap();
    assert!(pages.len() > 1);
    let heads = glyphs(&pages, BLACK_HEAD);
    assert_eq!(heads.len(), 360, "hidden notes take time but are not drawn");
    assert!(heads.iter().all(|(x, y)| *x > 0.0 && *x < options.width && *y > 0.0 && *y < options.height));
}

/// Exporters split a beat of 256 into 85 + 85 + 86, which must still read as one triplet.
#[test]
fn a_rounded_triplet_gets_one_number() {
    let triplet = |d| {
        note("", "E", d, "eighth")
            .replace("</type>", "</type><time-modification><actual-notes>3</actual-notes><normal-notes>2</normal-notes></time-modification>")
    };
    let measure = triplet(85) + &triplet(85) + &triplet(86);
    let pages = engrave(&score(&measure.repeat(2), 1), &Options::default()).unwrap();
    assert_eq!(glyphs(&pages, THREE).len(), 2);
}

#[test]
fn syllables_do_not_run_into_each_other() {
    let sung = note("", "C", 64, "16th").replace("</note>", "<lyric><text>throughout</text></lyric></note>");
    let pages = engrave(&score(&sung.repeat(4), 1), &Options::default()).unwrap();
    let xs: Vec<f32> =
        pages[0].items.iter().filter_map(|i| if let Item::Text { x, text, .. } = i { (text == "throughout").then_some(*x) } else { None }).collect();
    assert_eq!(xs.len(), 4);
    assert!(xs.windows(2).all(|w| w[1] - w[0] > 6.0), "{xs:?}");
}

#[test]
fn svg_escapes_text_and_embeds_the_font() {
    let options = Options::default();
    let mut titled = score(&note("", "C", 1024, "whole"), 1);
    titled.title = "A < B".to_string();
    let pages = engrave(&titled, &options).unwrap();
    let svg = to_svg(&pages[0], &options, &SvgOptions { font: Some(b"font"), font_family: "" });
    assert!(svg.contains("A &lt; B"));
    assert!(svg.contains("base64,Zm9udA==)"));
}

#[test]
fn the_files_line_and_page_breaks_are_kept() {
    let whole = note("", "C", 1024, "whole");
    let broken = |print: &str| {
        let mut score = score(&whole, 4);
        let measure = &mut score.parts[0].measures[2];
        measure.new_system = print == "system";
        measure.new_page = print == "page";
        engrave(&score, &Options::default()).unwrap()
    };
    let rows = |pages: &[Page]| {
        let heads = glyphs(pages, '\u{E0A2}');
        heads.windows(2).filter(|w| w[1].1 > w[0].1).count() + 1
    };
    assert_eq!(rows(&broken("")), 1);
    assert_eq!(rows(&broken("system")), 2);
    assert_eq!(rows(&broken("page")), 2);
    assert_eq!(broken("page").len(), 1, "a page break is not kept on a nearly empty page");
}

#[cfg(feature = "pdf")]
#[test]
fn a_pdf_has_the_pages_of_the_score_and_needs_its_fonts() {
    const FACE: &[u8] = include_bytes!("../../../font-subset/tests/data/abeezee/ABeeZee-Regular.ttf");
    let options = Options::default();
    let pages = engrave(&score(&note("", "C", 1024, "whole"), 120), &options).unwrap();
    let fonts = PdfFonts { music: FACE, text: &[FACE] };
    let pdf = to_pdf(&pages, &options, fonts).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    let count = format!("/Count {}", pages.len());
    assert!(pdf.windows(count.len()).any(|w| w == count.as_bytes()), "{count}");
    assert!(matches!(to_pdf(&pages, &options, PdfFonts { music: b"no font", text: &[FACE] }), Err(PdfError::Font("music"))));
}

#[test]
fn a_short_last_line_ends_with_its_staves_and_needs_no_superscript_glyphs() {
    let chord = "<harmony><root><root-step>G</root-step></root><kind>dominant</kind></harmony>";
    let options = Options::default();
    let pages = engrave(&score(&format!("{chord}{}", note("", "C", 1024, "whole")), 1), &options).unwrap();
    let right = options.width - options.margin;
    let lines = pages[0].items.iter().filter_map(|item| match item {
        Item::Line { x1, y1, x2, y2, .. } if y1 == y2 && x2 - x1 > 10.0 => Some(*x2),
        _ => None,
    });
    let ends: Vec<f32> = lines.collect();
    assert!(!ends.is_empty() && ends.iter().all(|&end| end < right - 1.0), "{ends:?}");
    let svg = to_svg(&pages[0], &options, &SvgOptions::default());
    assert!(!svg.contains('⁷') && svg.contains(">7</tspan>"), "{svg}");
}

/// Absurd but importable values are refused or drawn; they never panic or loop.
#[test]
fn hostile_scores() {
    let options = Options::default();
    assert!(matches!(engrave(&Score::default(), &options), Err(Error::Empty)));
    let measure = r#"<attributes><key><fifths>127</fifths></key><time><beats>4294967295+4294967295</beats><beat-type>4</beat-type></time>
        <clef><sign>G</sign><line>255</line><clef-octave-change>-128</clef-octave-change></clef></attributes>
        <note><pitch><step>C</step><alter>1e30</alter><octave>127</octave></pitch><duration>1</duration><type>1024th</type><dot/><beam number="255">begin</beam></note>
        <note><chord/><pitch><step>C</step><octave>-128</octave></pitch><duration>1</duration></note>
        <note><rest/><duration>1</duration><time-modification><actual-notes>0</actual-notes><normal-notes>0</normal-notes></time-modification></note>"#;
    let pages = engrave(&score(measure, 2), &options).unwrap();
    assert!(pages.iter().map(|p| p.items.len()).sum::<usize>() < 2000);
    let small = Options { width: 10.0, ..options };
    assert!(matches!(engrave(&score(measure, 1), &small), Err(Error::PageTooSmall)));
    let nan = Options { height: f32::NAN, ..options };
    let _ = engrave(&score(measure, 1), &nan);
}

#[test]
fn each_head_names_its_note_and_sits_where_its_pitch_puts_it() {
    let chord = note("", "G", 1, "quarter").replace("<pitch>", "<chord/><pitch>");
    let rest = "<note><rest/><duration>1</duration></note>";
    let bar = format!("{}{chord}{rest}{}", note("", "C", 1, "quarter"), note("", "E", 1, "quarter"));
    let score = score(&bar, 1);
    let pages = engrave(&score, &Options::default()).unwrap();
    let heads = &pages[0].heads;
    assert_eq!(heads.iter().map(|h| h.note.note).collect::<std::collections::BTreeSet<_>>().len(), 4, "the rest has one too");
    let at = |index| heads.iter().find(|h| h.note.note == index).unwrap();
    // C, then G a fifth above in the same column, then E further on and between them.
    assert!(at(1).y < at(3).y && at(3).y < at(0).y);
    assert!(at(3).x > at(2).x && at(2).x > at(0).x);
}

fn pages_of(measure: &str, measures: usize) -> Vec<Page> {
    engrave(&score(measure, measures), &Options::default()).unwrap()
}

#[test]
fn an_octave_line_writes_the_notes_under_it_an_octave_away() {
    let shift = |kind: &str| format!(r#"<direction><direction-type><octave-shift type="{kind}" size="8"/></direction-type></direction>"#);
    let quarter = note("", "C", 256, "quarter");
    let bar = format!("{quarter}{}{quarter}{}{quarter}", shift("down"), shift("stop"));
    let heads = glyphs(&pages_of(&bar, 1), BLACK_HEAD);
    assert!(heads[1].1 > heads[0].1, "8va is written lower: {heads:?}");
    assert_eq!(heads[2].1, heads[0].1, "and only up to its end");
}

#[test]
fn a_small_staff_has_its_lines_closer_together() {
    let gap = |attributes: &str| {
        let pages = pages_of(&format!("{attributes}{}", note("", "C", 1024, "whole")), 1);
        let mut lines: Vec<f32> = pages[0]
            .items
            .iter()
            .filter_map(|i| if let Item::Line { x1, y1, x2, y2, .. } = i { (y1 == y2 && x2 - x1 > 5.0).then_some(*y1) } else { None })
            .collect();
        lines.truncate(2);
        lines[1] - lines[0]
    };
    let small = r#"<attributes><staff-details><staff-lines>5</staff-lines><staff-size scaling="55">55</staff-size></staff-details></attributes>"#;
    assert!(gap(small) < 0.6 * gap(""));
}

#[test]
fn a_beam_between_two_staves_replaces_the_flags() {
    let beamed = |staff: u8, octave: u8, kind: &str| {
        format!(
            "<note><pitch><step>C</step><octave>{octave}</octave></pitch><duration>128</duration><voice>1</voice><type>eighth</type><staff>{staff}</staff><beam number=\"1\">{kind}</beam></note>"
        )
    };
    let bar = format!("<attributes><staves>2</staves></attributes>{}{}", beamed(1, 5, "begin"), beamed(2, 3, "end"));
    let pages = pages_of(&bar, 1);
    let flags = pages[0].items.iter().filter(|i| matches!(i, Item::Glyph { code, .. } if ('\u{E240}'..='\u{E24F}').contains(code))).count();
    let beams = pages[0].items.iter().filter(|i| matches!(i, Item::Polygon(_))).count();
    assert_eq!((flags, beams), (0, 1));
}

#[test]
fn a_word_over_a_tempo_mark_is_not_printed_on_it() {
    let words = |kind: &str| format!("<direction><direction-type>{kind}</direction-type></direction>");
    let tempo = words("<metronome><beat-unit>half</beat-unit><per-minute>66</per-minute></metronome>");
    let bar = format!("{}{tempo}{}", words("<words>Adagio</words>"), note("", "C", 1024, "whole"));
    let pages = pages_of(&bar, 1);
    let y = |wanted: &str| {
        pages[0].items.iter().find_map(|i| if let Item::Text { y, text, .. } = i { (text == wanted).then_some(*y) } else { None }).unwrap()
    };
    assert!((y("Adagio") - y("= 66")).abs() > 1.0);
    assert_eq!(glyphs(&pages, '\u{ECA3}').len(), 1, "the tempo counts halves");
}

#[test]
fn staves_stand_as_far_apart_as_the_file_says() {
    let piano = |print: &str| {
        let note = |staff: u8| {
            format!("<note><pitch><step>C</step><octave>4</octave></pitch><duration>1024</duration><type>whole</type><staff>{staff}</staff></note>")
        };
        let bar = format!("{print}<attributes><staves>2</staves></attributes>{}<backup><duration>1024</duration></backup>{}", note(1), note(2));
        let heads = glyphs(&pages_of(&bar, 1), '\u{E0A2}');
        heads[1].1 - heads[0].1
    };
    let far = r#"<print><staff-layout number="2"><staff-distance>150</staff-distance></staff-layout></print>"#;
    assert!(piano(far) > piano("") + 5.0);
}

#[test]
fn a_chord_symbol_clears_the_note_under_it() {
    let chord = "<harmony><root><root-step>G</root-step></root><kind>dominant</kind></harmony>";
    let name = |pages: &[Page]| {
        let found = pages.iter().flat_map(|p| &p.items).find_map(|i| match i {
            Item::Text { y, text, .. } if text.starts_with('G') => Some(*y),
            _ => None,
        });
        found.unwrap()
    };
    let over = |octave: u32| {
        let note = format!("<note><pitch><step>C</step><octave>{octave}</octave></pitch><duration>4</duration><type>whole</type></note>");
        let pages = pages_of(&format!("{chord}{note}"), 1);
        (name(&pages), pages.first().unwrap().heads.first().unwrap().y)
    };
    let (usual, _) = over(5);
    let (raised, head) = over(7);
    assert!(raised < usual);
    assert!(raised < head - 0.5, "the name's baseline stands over the head");
}

#[test]
fn a_hairpin_and_a_pedal_go_under_low_notes() {
    let mark = |kind: &str| format!("<direction><direction-type>{kind}</direction-type></direction>");
    let low = "<note><pitch><step>C</step><octave>2</octave></pitch><duration>4</duration><type>whole</type></note>";
    let bar = format!("{}{}{low}{}", mark("<wedge type=\"crescendo\"/>"), mark("<pedal type=\"start\"/>"), mark("<wedge type=\"stop\"/>"));
    let pages = pages_of(&bar, 1);
    let page = pages.first().unwrap();
    let head = page.heads.first().unwrap().y;
    let pedal = glyphs(&pages, '\u{E650}').first().unwrap().1;
    assert!(pedal > head + 0.5, "the pedal sign stands under the head");
    let hairpin = page.items.iter().filter_map(|i| match i {
        Item::Line { y1, y2, .. } if (y2 - y1).abs() > 0.1 && (y2 - y1).abs() < 1.0 => Some(y1.min(*y2)),
        _ => None,
    });
    let tops: Vec<f32> = hairpin.collect();
    assert_eq!(tops.len(), 2);
    assert!(tops.iter().all(|y| *y > head), "the hairpin runs under the head");
}

#[test]
fn ornaments_are_drawn_and_a_delayed_turn_follows_its_note() {
    let note = |marks: &str| {
        format!("<note><pitch><step>C</step><octave>5</octave></pitch><duration>2</duration><type>half</type><notations>{marks}</notations></note>")
    };
    let bar = format!(
        "{}{}",
        note("<ornaments><delayed-turn/><tremolo type=\"single\">2</tremolo></ornaments>"),
        note("<ornaments><inverted-turn/></ornaments><articulations><caesura/></articulations>")
    );
    let pages = pages_of(&bar, 1);
    for code in ['\u{E567}', '\u{E568}', '\u{E221}', '\u{E4D1}'] {
        assert_eq!(glyphs(&pages, code).len(), 1, "{code:?}");
    }
    let head = pages.first().unwrap().heads.first().unwrap().x;
    assert!(glyphs(&pages, '\u{E567}').first().unwrap().0 > head + 1.0);
}

#[test]
fn fermatas_bow_marks_and_trill_lines_are_drawn_clear_of_the_stem() {
    let note = |step: &str, marks: &str| {
        format!(
            "<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>1</duration><type>quarter</type><notations>{marks}</notations></note>"
        )
    };
    let bar = format!(
        "{}{}{}{}<barline location=\"right\"><fermata type=\"inverted\"/></barline>",
        note("A", "<fermata>angled</fermata>"),
        note("G", "<fermata type=\"inverted\"/><technical><up-bow/></technical>"),
        note("F", "<ornaments><trill-mark/><wavy-line type=\"start\"/></ornaments>"),
        note("E", "<ornaments><wavy-line type=\"stop\"/></ornaments>"),
    );
    let pages = pages_of(&bar, 1);
    for code in ['\u{E4C4}', '\u{E612}', '\u{E566}'] {
        assert_eq!(glyphs(&pages, code).len(), 1, "{code:?}");
    }
    // One under its note and one under the bar line.
    assert_eq!(glyphs(&pages, '\u{E4C1}').len(), 2);
    assert!(glyphs(&pages, '\u{EAA4}').len() > 1);
    let height = |code: char| glyphs(&pages, code).first().unwrap().1;
    assert!((height('\u{EAA4}') - height('\u{E566}')).abs() < 3.0, "the line runs on from the tr");
    let page = pages.first().unwrap();
    let stem_tip = page.items.iter().filter_map(|i| match i {
        Item::Line { x1, y1, x2, y2, .. } if (x1 - x2).abs() < 0.01 && (y1 - y2).abs() > 2.0 && (y1 - y2).abs() < 4.0 => Some(y1.min(*y2)),
        _ => None,
    });
    let first = stem_tip.into_iter().next().unwrap();
    assert!(glyphs(&pages, '\u{E4C4}').first().unwrap().1 < first - 0.5, "the pause stands over the stem");
}

#[test]
fn a_tremolo_between_two_notes_has_its_strokes_and_no_tuplet_number() {
    let note = |step: &str, end: &str| {
        format!(
            "<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>2</duration><type>half</type>\
             <time-modification><actual-notes>2</actual-notes><normal-notes>1</normal-notes></time-modification>\
             <notations><ornaments><tremolo type=\"{end}\">3</tremolo></ornaments></notations></note>"
        )
    };
    let pages = pages_of(&format!("{}{}", note("C", "start"), note("E", "stop")), 1);
    let page = pages.first().unwrap();
    let strokes: Vec<_> = page.items.iter().filter_map(|i| if let Item::Polygon(points) = i { Some(points) } else { None }).collect();
    assert_eq!(strokes.len(), 3);
    let (first, second) = (page.heads.first().unwrap().x, page.heads.last().unwrap().x);
    assert!(strokes.iter().flat_map(|s| s.iter()).all(|p| p.0 > first && p.0 < second + 1.0), "between the two notes");
    assert!(glyphs(&pages, '\u{E882}').is_empty());
}

#[test]
fn lettering_follows_the_sizes_the_file_asks_for() {
    let sizes = |points: u32| {
        let xml = format!(
            r#"<score-partwise><defaults><scaling><millimeters>7</millimeters><tenths>40</tenths></scaling>
            <page-layout><page-height>1700</page-height><page-width>1200</page-width></page-layout>
            <word-font font-size="{points}"/></defaults>
            <credit><credit-words font-size="{points}" justify="center">Song</credit-words></credit>
            <work><work-title>Song</work-title></work>
            <part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list><part id="P1"><measure number="1">
            <attributes><divisions>1</divisions></attributes><harmony><root><root-step>C</root-step></root><kind>major</kind></harmony>
            {}</measure></part></score-partwise>"#,
            note("", "C", 4, "whole")
        );
        let score = import_musicxml(xml.as_bytes()).unwrap().score;
        let pages = engrave(&score, &Options::for_score(&score)).unwrap();
        let of = |wanted: &str| {
            pages[0].items.iter().find_map(|i| if let Item::Text { size, text, .. } = i { (text == wanted).then_some(*size) } else { None })
        };
        (of("Song").unwrap(), of("C").unwrap())
    };
    let (small, large) = (sizes(9), sizes(18));
    assert!(large.0 > small.0 && large.1 > small.1, "{small:?} {large:?}");
}

#[test]
fn a_long_legal_notice_is_printed_once_at_the_end() {
    let pages_with = |rights: &str| {
        let whole = note("", "C", 4, "whole");
        let measures: String = (1..=200).map(|n| format!(r#"<measure number="{n}">{whole}</measure>"#)).collect();
        let xml = format!(
            r#"<score-partwise><identification><rights>{rights}</rights></identification>
            <part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list><part id="P1">{measures}</part></score-partwise>"#
        );
        let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
        let carries = |p: &Page| p.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "One"));
        (pages.iter().filter(|p| carries(p)).count(), carries(pages.last().unwrap()), pages.len())
    };
    let (short, on_last, pages) = pages_with("One");
    assert!(pages > 1 && short == pages && on_last);
    let (long, on_last, _) = pages_with("One\nTwo\nThree");
    assert!(long == 1 && on_last);
}

#[test]
fn a_part_name_the_file_hides_is_not_printed_and_takes_no_room() {
    let engraved = |hide: &str| {
        let names: String =
            ["P1", "P2"].iter().map(|id| format!(r#"<score-part id="{id}"><part-name {hide}>Flute</part-name></score-part>"#)).collect();
        let whole = note("", "C", 4, "whole");
        let parts: String = ["P1", "P2"].iter().map(|id| format!(r#"<part id="{id}"><measure number="1">{whole}</measure></part>"#)).collect();
        let xml = format!("<score-partwise><part-list>{names}</part-list>{parts}</score-partwise>");
        let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
        let named = pages[0].items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "Flute"));
        let left = pages[0].items.iter().filter_map(|i| if let Item::Line { x1, .. } = i { Some(*x1) } else { None }).fold(f32::MAX, f32::min);
        (named, left)
    };
    let (shown, hidden) = (engraved(""), engraved(r#"print-object="no""#));
    assert!(shown.0 && !hidden.0 && hidden.1 < shown.1, "{shown:?} {hidden:?}");
}

fn text_y(pages: &[Page], wanted: &str) -> f32 {
    let found = pages[0].items.iter().find_map(|i| match i {
        Item::Text { y, text, .. } if text.contains(wanted) => Some(*y),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no {wanted}"))
}

#[test]
fn a_chord_name_stays_under_the_words_and_tempo_of_its_moment() {
    let said = |x: &str| format!(r#"<direction placement="above"><direction-type>{x}</direction-type></direction>"#);
    let measure = said("<rehearsal>Bridge</rehearsal>")
        + &said("<metronome><beat-unit>quarter</beat-unit><per-minute>132</per-minute></metronome>")
        + &said("<words>Allegro</words>")
        + "<harmony><root><root-step>F</root-step></root><kind>major</kind></harmony>"
        + &note("", "C", 1024, "whole");
    let pages = pages_of(&measure, 1);
    let chord = text_y(&pages, "F");
    let (words, tempo, mark) = (text_y(&pages, "Allegro"), text_y(&pages, "= 132"), text_y(&pages, "Bridge"));
    assert!(chord - words > 1.0 && chord - tempo > 1.0, "{chord} {words} {tempo}");
    assert!(mark < words.min(tempo) - 1.0, "the rehearsal mark is on top: {mark} {words} {tempo}");
}

#[test]
fn a_dynamic_stays_under_the_head_of_a_low_note() {
    let measure = r#"<direction placement="below"><direction-type><dynamics><f/></dynamics></direction-type></direction>"#.to_string()
        + &note("", "C", 1024, "whole").replace("<octave>4", "<octave>3");
    let pages = pages_of(&measure, 1);
    let head = glyphs(&pages, '\u{E0A2}')[0].1;
    let f = glyphs(&pages, '\u{E522}')[0].1;
    // An f rises 1.8 spaces over its baseline, a head half a space under its middle.
    assert!(f - 1.8 >= head + 0.5, "{head} {f}");
}

#[test]
fn a_breath_mark_goes_over_the_bracket_of_a_triplet() {
    let three = |extra: &str| {
        note("", "G", 85, "eighth").replace(
            "</type>",
            &format!("</type><time-modification><actual-notes>3</actual-notes><normal-notes>2</normal-notes></time-modification>{extra}"),
        )
    };
    let breath = "<notations><articulations><breath-mark/></articulations></notations>";
    let pages = pages_of(&(three("") + &three(breath) + &three("")), 1);
    let (number, mark) = (glyphs(&pages, THREE)[0].1, glyphs(&pages, '\u{E4CE}')[0].1);
    assert!(number - mark > 1.0, "{number} {mark}");
}

#[test]
fn a_pedal_said_twice_at_one_moment_gets_one_sign() {
    let pedal = |line: &str| format!(r#"<direction><direction-type><pedal type="start" line="{line}"/></direction-type></direction>"#);
    let pages = pages_of(&(pedal("no") + &pedal("yes") + &note("", "C", 1024, "whole")), 1);
    assert_eq!(glyphs(&pages, '\u{E650}').len(), 1);
}

#[test]
fn a_slur_goes_over_the_fermata_it_passes() {
    let high = |notations: &str| {
        note("", "E", 256, "quarter").replace("<octave>4", "<octave>5").replace("</note>", &format!("<notations>{notations}</notations></note>"))
    };
    let measure = high(r#"<slur type="start" number="1"/>"#) + &high("<fermata/>") + &high("") + &high(r#"<slur type="stop" number="1"/>"#);
    let pages = pages_of(&measure, 1);
    let fermata = glyphs(&pages, '\u{E4C0}')[0];
    let slur = pages[0].items.iter().find_map(|i| match i {
        Item::Curve { x1, y1, x2, y2, height } => Some((*x1, *y1, *x2, *y2, *height)),
        _ => None,
    });
    let (x1, y1, x2, y2, height) = slur.unwrap();
    let t = (fermata.0 + 0.6 - x1) / (x2 - x1);
    let at = y1 + (y2 - y1) * t * t * (3.0 - 2.0 * t) + 3.0 * t * (1.0 - t) * height;
    // A fermata rises about 1.3 spaces from where it is set.
    assert!(at < fermata.1 - 1.1, "slur at {at}, fermata {}", fermata.1);
}

#[test]
fn jazz_slides_stand_beside_their_head_and_a_shake_over_it() {
    let marked = note("", "C", 1024, "whole")
        .replace("</note>", "<notations><articulations><scoop/><falloff/></articulations><ornaments><shake/></ornaments></notations></note>");
    let pages = pages_of(&marked, 1);
    let head = glyphs(&pages, '\u{E0A2}')[0];
    let (scoop, fall, shake) = (glyphs(&pages, '\u{E5D0}')[0], glyphs(&pages, '\u{E5D8}')[0], glyphs(&pages, '\u{E56E}')[0]);
    assert!(scoop.0 < head.0 && fall.0 > head.0, "{scoop:?} {head:?} {fall:?}");
    assert!(shake.1 < head.1 - 1.0, "{shake:?} {head:?}");
}

#[test]
fn a_slur_broken_over_two_lines_goes_over_the_fermatas_of_both() {
    let high = |notations: &str| {
        note("", "E", 512, "half").replace("<octave>4", "<octave>5").replace("</note>", &format!("<notations>{notations}</notations></note>"))
    };
    let new_line = r#"<print new-system="yes"/>"#;
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>256</divisions></attributes>{}{}</measure><measure number="2">{new_line}{}{}</measure></part></score-partwise>"#,
        high(r#"<slur type="start" number="1"/>"#),
        high("<fermata/>"),
        high("<fermata/>"),
        high(r#"<slur type="stop" number="1"/>"#),
    );
    let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
    let curves: Vec<_> = pages[0]
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Curve { x1, y1, x2, y2, height } => Some((*x1, *y1, *x2, *y2, *height)),
            _ => None,
        })
        .collect();
    assert_eq!(curves.len(), 2);
    for (x, y) in glyphs(&pages, '\u{E4C0}') {
        // The half of the slur on this fermata's line.
        let (x1, y1, x2, y2, height) = *curves.iter().min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs())).unwrap();
        let t = (x + 0.6 - x1) / (x2 - x1);
        let at = y1 + (y2 - y1) * t * t * (3.0 - 2.0 * t) + 3.0 * t * (1.0 - t) * height;
        assert!(at < y - 1.1, "slur at {at}, fermata {y}");
    }
}

#[test]
fn a_tie_broken_over_two_lines_starts_after_the_clef() {
    let tied = |end: &str| note("", "B", 512, "half").replace("</note>", &format!("<tie type=\"{end}\"/></note>"));
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>256</divisions></attributes>{}</measure><measure number="2"><print new-system="yes"/>{}</measure></part></score-partwise>"#,
        tied("start"),
        tied("stop"),
    );
    let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
    let second = pages[0].items.iter().filter_map(|i| if let Item::Curve { x1, y1, .. } = i { Some((*x1, *y1)) } else { None });
    let (x, _) = second.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    let clef = glyphs(&pages, '\u{E050}').into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    assert!(x > clef.0 + 2.5, "tie starts at {x}, clef at {}", clef.0);
}

#[test]
fn a_slur_over_notes_with_stems_both_ways_goes_above_them() {
    // A stem up under the middle line, then a stem down above it.
    let slurred = |octave: &str, kind: &str| {
        note("", "A", 512, "half")
            .replace("<octave>4", octave)
            .replace("</note>", &format!(r#"<notations><slur type="{kind}" number="1"/></notations></note>"#))
    };
    let pages = pages_of(&(slurred("<octave>4", "start") + &slurred("<octave>5", "stop")), 1);
    let height = pages[0].items.iter().find_map(|i| if let Item::Curve { height, .. } = i { Some(*height) } else { None });
    assert!(height.unwrap() < 0.0, "the slur bows downwards: {height:?}");
}

#[test]
fn a_long_foot_line_is_made_to_fit_the_page() {
    let options = Options::default();
    let mut long = score(&note("", "C", 1024, "whole"), 1);
    long.footer = vec!["All rights reserved. ".repeat(12)];
    let pages = engrave(&long, &options).unwrap();
    let (size, text) = pages[0]
        .items
        .iter()
        .find_map(|i| if let Item::Text { size, text, .. } = i { (text.len() > 100).then_some((*size, text)) } else { None })
        .unwrap();
    assert!(size * 0.45 * (text.len() as f32) < options.width, "size {size}");
}

#[test]
fn a_last_line_the_file_filled_reaches_the_margin() {
    let options = Options::default();
    let reach = |width: &str| {
        let xml = format!(
            r#"<score-partwise><part-list><score-part id="P1"><part-name/></score-part></part-list><part id="P1"><measure number="1" {width}><note><rest measure="yes"/><duration>4</duration></note></measure></part></score-partwise>"#
        );
        let score = import_musicxml(xml.as_bytes()).unwrap().score;
        let pages = engrave(&score, &options).unwrap();
        pages[0].items.iter().filter_map(|i| if let Item::Line { x2, .. } = i { Some(*x2) } else { None }).fold(0.0, f32::max)
    };
    let margin = options.width - options.margin;
    assert!((reach(r#"width="10000""#) - margin).abs() < 1.0);
    assert!(reach(r#"width="100""#) < margin / 2.0);
}

#[test]
fn a_signature_repeated_by_the_file_is_not_drawn_again() {
    let measure = "<attributes><time><beats>3</beats><beat-type>4</beat-type></time></attributes>".to_string() + &note("", "C", 768, "half");
    let pages = pages_of(&measure, 40);
    assert_eq!(glyphs(&pages, '\u{E083}').len(), 1, "one 3 over the 4, at the start");
}

#[test]
fn a_repeat_ends_with_a_heavy_line_though_the_file_names_no_style() {
    let measure = note("", "C", 1024, "whole") + r#"<barline location="right"><repeat direction="backward"/></barline>"#;
    let pages = pages_of(&(measure), 2);
    let heavy = pages[0].items.iter().filter(|i| matches!(i, Item::Line { width, x1, x2, .. } if *width > 0.4 && x1 == x2)).count();
    assert_eq!(heavy, 2);
}

#[test]
fn a_group_of_instruments_gets_a_bracket_and_runs_its_barlines_through() {
    let part = |id: &str| format!(r#"<part id="{id}"><measure number="1"><note><rest measure="yes"/><duration>4</duration></note></measure></part>"#);
    let uprights = |barline: &str| {
        let xml = format!(
            r#"<score-partwise><part-list><part-group type="start" number="1"><group-symbol>bracket</group-symbol>{barline}</part-group><score-part id="P1"><part-name/></score-part><score-part id="P2"><part-name/></score-part><part-group type="stop" number="1"/></part-list>{}{}</score-partwise>"#,
            part("P1"),
            part("P2")
        );
        let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
        assert_eq!(glyphs(&pages, '\u{E003}').len(), 1);
        // The barlines at the right, which are thin upright lines away from the left margin.
        pages[0]
            .items
            .iter()
            .filter_map(
                |i| if let Item::Line { x1, y1, y2, x2, width } = i { (x1 == x2 && *x1 > 20.0 && *width < 0.2).then_some(y2 - y1) } else { None },
            )
            .count()
    };
    assert_eq!(uprights("<group-barline>yes</group-barline>"), uprights("") + 1);
}

#[test]
fn a_segno_a_coda_and_a_fingering_are_drawn() {
    let xml = r#"<score-partwise><part-list><score-part id="P1"><part-name>Flute</part-name></score-part></part-list><part id="P1"><measure number="1">
        <attributes><divisions>1</divisions><time><beats>2</beats><beat-type>4</beat-type></time></attributes>
        <direction><direction-type><segno/></direction-type></direction>
        <note><pitch><step>E</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type>
            <notations><technical><fingering>3</fingering></technical></notations></note>
        <direction><direction-type><coda/></direction-type></direction>
        <note><pitch><step>F</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type></note>
    </measure></part></score-partwise>"#;
    let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
    let items: Vec<_> = pages.iter().flat_map(|p| &p.items).collect();
    let has = |wanted: char| items.iter().any(|i| matches!(i, Item::Glyph { code, .. } if *code == wanted));
    assert!(has('\u{E047}') && has('\u{E048}'));
    assert!(items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "3")));
}

#[test]
fn a_rest_leaves_the_way_of_the_other_voice() {
    let note = note("", "B", 1024, "whole").replace("<type>", "<voice>1</voice><type>");
    let rest = r#"<backup><duration>1024</duration></backup><note><rest measure="yes"/><duration>1024</duration><voice>2</voice></note>"#;
    let options = Options::default();
    let alone = engrave(&score(r#"<note><rest measure="yes"/><duration>1024</duration></note>"#, 1), &options).unwrap();
    let beside = engrave(&score(&format!("{note}{rest}"), 1), &options).unwrap();
    // Under the first voice, so further down the page.
    let height = |pages: &[Page]| glyphs(pages, '\u{E4E3}')[0].1;
    assert!(height(&beside) > height(&alone));
}

#[test]
fn an_ending_bracket_goes_over_a_high_note_and_its_mark() {
    let high = note("", "E", 1024, "whole").replace("<octave>4", "<octave>6").replace("</note>", "<notations><fermata/></notations></note>");
    let bar = |kind: &str| format!(r#"<barline><ending number="1" type="{kind}"/></barline>"#);
    let pages = pages_of(&(bar("start") + &high + &bar("stop")), 1);
    let fermata = glyphs(&pages, '\u{E4C0}')[0];
    // The number of the ending and the bracket with it stand above the sign.
    assert!(text_y(&pages, "1.") < fermata.1 - 1.3, "{} {}", text_y(&pages, "1."), fermata.1);
}

#[test]
fn a_key_that_changes_with_the_line_is_announced_and_then_starts_the_line() {
    let flat = '\u{E260}';
    let sharp = '\u{E262}';
    let break_line = r#"<print new-system="yes"/>"#;
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1">
        <measure number="1"><attributes><divisions>1</divisions><key><fifths>2</fifths></key></attributes><note><rest/><duration>4</duration></note></measure>
        <measure number="2">{break_line}<attributes><key><fifths>-1</fifths></key></attributes><note><rest/><duration>4</duration></note></measure>
        </part></score-partwise>"#
    );
    let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
    let (flats, sharps) = (glyphs(&pages, flat), glyphs(&pages, sharp));
    // The flat stands at the end of the first line and again at the start of the second,
    // where the two sharps of the old key are not repeated.
    assert_eq!((flats.len(), sharps.len()), (2, 2), "{flats:?} {sharps:?}");
}

#[test]
fn the_dots_that_open_a_repeat_do_not_lie_on_the_first_note() {
    let repeat = r#"<barline location="left"><bar-style>heavy-light</bar-style><repeat direction="forward"/></barline>"#;
    let pages = pages_of(&(repeat.to_owned() + &note("", "B", 1024, "quarter")), 2);
    let head = glyphs(&pages, BLACK_HEAD)[0].0;
    let dot = glyphs(&pages, '\u{E044}')[0].0;
    assert!(head - dot > 1.0, "{head} {dot}");
}

#[test]
fn a_hairpin_stays_with_its_staff_over_a_high_note_of_the_one_below() {
    let wedge = |kind: &str| format!(r#"<direction placement="below"><direction-type><wedge type="{kind}"/></direction-type></direction>"#);
    let pitched = |octave: &str, step: &str| note("", step, 1024, "whole").replace("<octave>4", octave);
    let part = |id: &str, body: String| {
        format!(r#"<part id="{id}"><measure number="1"><attributes><divisions>256</divisions></attributes>{body}</measure></part>"#)
    };
    let xml = format!(
        r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part><score-part id="P2"><part-name>B</part-name></score-part></part-list>{}{}</score-partwise>"#,
        part("P1", wedge("crescendo") + &pitched("<octave>5", "C") + &wedge("stop")),
        part("P2", pitched("<octave>5", "F"))
    );
    let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
    let mut heads = glyphs(&pages, '\u{E0A2}');
    heads.sort_by(|a, b| a.1.total_cmp(&b.1));
    let lines = pages[0].items.iter().filter_map(|i| match i {
        Item::Line { y1, y2, .. } if y1 != y2 && (y1 - y2).abs() < 1.5 => Some(y1.max(*y2)),
        _ => None,
    });
    let lowest = lines.fold(f32::MIN, f32::max);
    // The lower staff's note sits on its top line; the hairpin ends well above it.
    assert!(lowest > f32::MIN && lowest < heads[1].1 - 1.8, "{lowest} {heads:?}");
}

#[test]
fn staves_move_apart_for_notes_far_on_ledger_lines() {
    let part = |id: &str, step: &str, octave: u8| {
        format!(
            r#"<part id="{id}"><measure number="1"><attributes><divisions>1</divisions></attributes><note><pitch><step>{step}</step><octave>{octave}</octave></pitch><duration>4</duration><type>whole</type></note></measure></part>"#
        )
    };
    let apart = |upper: u8, lower: u8| {
        let xml = format!(
            r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part><score-part id="P2"><part-name>B</part-name></score-part></part-list>{}{}</score-partwise>"#,
            part("P1", "C", upper),
            part("P2", "C", lower)
        );
        let pages = engrave(&import_musicxml(xml.as_bytes()).unwrap().score, &Options::default()).unwrap();
        let mut heads = glyphs(&pages, '\u{E0A2}');
        heads.sort_by(|a, b| a.1.total_cmp(&b.1));
        heads[1].1 - heads[0].1
    };
    // Low above high: the usual distance would print one over the other.
    assert!(apart(3, 6) > 1.0, "{}", apart(3, 6));
}

#[test]
fn lettering_that_lies_on_lettering_is_found() {
    let plain = engrave(&score(&note("", "C", 4, "whole"), 1), &Options::default()).unwrap();
    assert_eq!(craft_engrave::crowded(&plain), Vec::new());
    // The same page with one word put on another beside the note.
    let mut pages = plain;
    let head = pages[0].heads[0];
    for dx in [0.0, 0.5] {
        let text = "expressively".into();
        let anchor = craft_engrave::Anchor::Start;
        pages[0].items.push(Item::Text { x: head.x + dx, y: head.y - 5.0, size: 1.7, anchor, bold: false, italic: true, text });
    }
    assert_eq!(craft_engrave::crowded(&pages), vec![(0, head.note)]);
}

#[test]
fn marks_on_one_note_stand_apart_with_the_dot_nearest() {
    let high = "<note><pitch><step>A</step><octave>5</octave></pitch><duration>4</duration><voice>1</voice><type>whole</type><notations>\
        <fermata/><ornaments><mordent/></ornaments><articulations><strong-accent/><staccato/></articulations></notations></note>";
    let xml = format!(
        "<score-partwise><part-list><score-part id=\"P1\"><part-name>F</part-name></score-part></part-list><part id=\"P1\">\
         <measure number=\"1\"><attributes><divisions>1</divisions></attributes>{high}</measure></part></score-partwise>"
    );
    let score = import_musicxml(xml.as_bytes()).unwrap().score;
    let pages = engrave(&score, &Options::default()).unwrap();
    // Staccato, marcato, mordent and fermata, each higher than the one before by a clear step.
    let heights: Vec<f32> = ['\u{E4A2}', '\u{E4AC}', '\u{E56D}', '\u{E4C0}'].iter().map(|code| glyphs(&pages, *code)[0].1).collect();
    assert!(heights.windows(2).all(|pair| pair[0] - pair[1] >= 0.7), "{heights:?}");
}

mod turns {
    use super::*;
    use craft_engrave::page_turns;

    const REST: &str = "<note><rest measure=\"yes\"/><duration>1024</duration></note>";

    /// Measures of four quarter notes, with the measures in `silent` resting, and a break
    /// before the measures in `breaks`.
    fn part(measures: usize, silent: &[usize], breaks: &[usize]) -> Score {
        let notes = note("", "C", 256, "quarter").repeat(4);
        let mut xml =
            String::from(r#"<score-partwise><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list><part id="P1">"#);
        for i in 0..measures {
            let head = if i == 0 { "<attributes><divisions>256</divisions></attributes>" } else { "" };
            let print = if breaks.contains(&i) { r#"<print new-page="yes"/>"# } else { "" };
            let body = if silent.contains(&i) { REST } else { notes.as_str() };
            xml.push_str(&format!(r#"<measure number="{}">{print}{head}{body}</measure>"#, i + 1));
        }
        xml.push_str("</part></score-partwise>");
        import_musicxml(xml.as_bytes()).unwrap().score
    }

    /// The first measure of each page.
    fn firsts(score: &Score, options: &Options) -> Vec<usize> {
        let pages = engrave(score, options).unwrap();
        pages.iter().filter_map(|p| p.heads.iter().map(|h| h.note.measure).min()).collect()
    }

    #[test]
    fn a_right_hand_page_is_cut_short_where_a_rest_lets_the_player_turn() {
        let options = Options::default();
        let plain = part(200, &[], &[]);
        let firsts_plain = firsts(&plain, &options);
        assert!(firsts_plain.len() >= 3, "{firsts_plain:?}");
        let end_of_first = firsts_plain[1];
        // A whole measure of rest a few measures before the page would have ended.
        let rest = end_of_first - 4;
        let score = part(200, &[rest], &[]);
        let uncut = firsts(&score, &options)[1];
        assert!(uncut > rest + 1, "the page goes on past the rest");
        let turns = page_turns(&score, &options).unwrap();
        let first = turns.proposed.first().unwrap();
        assert_eq!(first.page, 1);
        assert!((rest..=rest + 1).contains(&first.measure), "{turns:?}");
        assert!(first.quarters >= 3.0);
        // Laid out with the proposed break, the first page ends at the rest.
        let mut cut = score.clone();
        cut.parts[0].measures[first.measure].new_page = true;
        assert_eq!(firsts(&cut, &options)[1], first.measure);
        // Nothing is proposed for the left-hand page after it.
        assert!(turns.proposed.iter().all(|t| t.page % 2 == 1));
        // The score that was given is as it was.
        assert!(score.parts[0].measures.iter().all(|m| !m.new_page));
    }

    #[test]
    fn a_page_that_already_ends_at_a_rest_or_at_a_break_asked_for_is_left_alone() {
        let options = Options::default();
        let end_of_first = firsts(&part(200, &[], &[]), &options)[1];
        // The rest is where the page ends anyway.
        let at_rest = part(200, &[end_of_first - 1, end_of_first], &[]);
        let ends = firsts(&at_rest, &options)[1];
        assert!(((end_of_first - 1)..=(end_of_first + 1)).contains(&ends), "the page still ends at the rests: {ends}");
        assert!(page_turns(&at_rest, &options).unwrap().proposed.iter().all(|t| t.page != 1));
        // A break written by hand wins over a better place.
        let manual = part(200, &[end_of_first - 4], &[end_of_first]);
        let turns = page_turns(&manual, &options).unwrap();
        assert!(turns.proposed.iter().all(|t| t.page != 1), "{turns:?}");
        // With no rest anywhere the page is reported as not solved.
        let busy = page_turns(&part(200, &[], &[]), &options).unwrap();
        assert!(busy.proposed.is_empty() && busy.unsolved.contains(&1));
    }
}
