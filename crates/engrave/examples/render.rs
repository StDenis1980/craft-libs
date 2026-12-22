//! `render SCORE.musicxml FONT.otf OUT_PREFIX [TEXT.ttf…]`: writes `OUT_PREFIX-1.svg`, … one per
//! page. With text fonts and the `pdf` feature it writes `OUT_PREFIX.pdf` as well.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [score, font, out, text @ ..] = args.as_slice() else { return Err("usage: render SCORE.musicxml FONT.otf OUT_PREFIX [TEXT.ttf…]".into()) };
    let score = craft_notation::import_musicxml(&std::fs::read(score)?)?.score;
    let font = std::fs::read(font)?;
    let options = craft_engrave::Options::for_score(&score);
    let pages = craft_engrave::engrave(&score, &options)?;
    for (number, page) in pages.iter().enumerate() {
        let svg = craft_engrave::to_svg(page, &options, &craft_engrave::SvgOptions { font: Some(&font), font_family: "" });
        std::fs::write(format!("{out}-{}.svg", number + 1), svg)?;
    }
    if !text.is_empty() {
        write_pdf(&pages, &options, &font, text, out)?;
    }
    Ok(())
}

#[cfg(feature = "pdf")]
fn write_pdf(
    pages: &[craft_engrave::Page],
    options: &craft_engrave::Options,
    music: &[u8],
    text: &[String],
    out: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let faces = text.iter().map(std::fs::read).collect::<Result<Vec<_>, _>>()?;
    let faces: Vec<&[u8]> = faces.iter().map(Vec::as_slice).collect();
    let pdf = craft_engrave::to_pdf(pages, options, craft_engrave::PdfFonts { music, text: &faces })?;
    std::fs::write(format!("{out}.pdf"), pdf)?;
    Ok(())
}

#[cfg(not(feature = "pdf"))]
fn write_pdf(_: &[craft_engrave::Page], _: &craft_engrave::Options, _: &[u8], _: &[String], _: &str) -> Result<(), Box<dyn std::error::Error>> {
    Err("build with `--features pdf` to write a PDF".into())
}
