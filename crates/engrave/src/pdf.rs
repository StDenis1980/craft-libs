//! The pages as one PDF: each is the page's SVG drawn as vectors, with the fonts embedded.

use std::sync::Arc;

use craft_pdf::write::svg::{Document, Limits, SvgSettings, usvg};

use crate::{Options, Page, SvgOptions, to_svg};

/// The fonts a PDF is set in. Nothing is read from the system.
#[derive(Clone, Copy, Debug)]
pub struct PdfFonts<'a> {
    /// A SMuFL music font.
    pub music: &'a [u8],
    /// Faces of the text font: regular first, then any bold and italic.
    pub text: &'a [&'a [u8]],
}

/// Why a PDF was not written.
#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    #[error("the {0} font could not be read")]
    Font(&'static str),
    #[error("the page size cannot be printed")]
    PageSize,
    #[error(transparent)]
    Page(#[from] craft_pdf::write::svg::Error),
    #[error("the PDF could not be written: {0}")]
    Write(String),
}

/// The family name of the first face `bytes` adds to `fonts`.
fn load(fonts: &mut usvg::fontdb::Database, bytes: &[u8]) -> Option<String> {
    let added = fonts.load_font_source(usvg::fontdb::Source::Binary(Arc::new(bytes.to_vec())));
    let face = fonts.face(*added.first()?)?;
    face.families.first().map(|(name, _)| name.clone())
}

/// Writes `pages` as a PDF of the paper size `options` describe.
pub fn to_pdf(pages: &[Page], options: &Options, fonts: PdfFonts<'_>) -> Result<Vec<u8>, PdfError> {
    let mut database = usvg::fontdb::Database::new();
    let music = load(&mut database, fonts.music).ok_or(PdfError::Font("music"))?;
    let mut text = None;
    for face in fonts.text {
        let family = load(&mut database, face).ok_or(PdfError::Font("text"))?;
        text.get_or_insert(family);
    }
    database.set_serif_family(text.ok_or(PdfError::Font("text"))?);
    let database = Arc::new(database);
    let points = options.space_mm * 72.0 / 25.4;
    let size = krilla::geom::Size::from_wh(options.width * points, options.height * points).ok_or(PdfError::PageSize)?;
    let settings = krilla::page::PageSettings::from_wh(size.width(), size.height()).ok_or(PdfError::PageSize)?;
    let mut document = krilla::Document::new();
    for page in pages {
        let svg = to_svg(page, options, &SvgOptions { font: None, font_family: &music });
        let parse = usvg::Options { fontdb: database.clone(), ..usvg::Options::default() };
        let drawing = Document::parse(svg.as_bytes(), Limits::default(), parse)?;
        let mut sheet = document.start_page_with(settings.clone());
        let mut surface = sheet.surface();
        let drawn = drawing.draw(&mut surface, size, SvgSettings::default());
        surface.finish();
        sheet.finish();
        drawn?;
    }
    document.finish().map_err(|error| PdfError::Write(format!("{error:?}")))
}
