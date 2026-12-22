//! `render SCORE.musicxml FONT.otf OUT_PREFIX`: writes `OUT_PREFIX-1.svg`, … one per page.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [score, font, out] = args.as_slice() else { return Err("usage: render SCORE.musicxml FONT.otf OUT_PREFIX".into()) };
    let score = craft_notation::import_musicxml(&std::fs::read(score)?)?.score;
    let font = std::fs::read(font)?;
    let options = craft_engrave::Options::for_score(&score);
    for (number, page) in craft_engrave::engrave(&score, &options)?.iter().enumerate() {
        let svg = craft_engrave::to_svg(page, &options, &craft_engrave::SvgOptions { font: Some(&font), font_family: "" });
        std::fs::write(format!("{out}-{}.svg", number + 1), svg)?;
    }
    Ok(())
}
