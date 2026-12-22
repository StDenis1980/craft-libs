//! Charts: the substream after a chart's Obj record ([MS-XLS] 2.1.7.20.5 Chart substream) names
//! the kind of chart (Bar, Line, Pie, Area, Scatter, Radar records), each series with the cells
//! of its name, values and categories (AI records holding a 3-D reference), and the title.
//! Only what a first drawing needs is read: formatting, axes' scaling, trendlines, error bars and
//! the plot layout are skipped.

use crate::Error;
use crate::formula::{Links, Mode, decode};
use crate::model::{CellRef, Chart, ChartKind, ChartSeries, ClientAnchor};
use crate::records::{Cursor, Record};

/// Charts one sheet keeps at most, and series in one chart.
pub(crate) const MAX_CHARTS: usize = 1024;
const MAX_SERIES: usize = 1024;
const MAX_TEXT: usize = 4096;

const SERIES: u16 = 0x1003;
const BAR: u16 = 0x1017;
const LINE: u16 = 0x1018;
const PIE: u16 = 0x1019;
const AREA: u16 = 0x101A;
const SCATTER: u16 = 0x101B;
const RADAR: u16 = 0x103E;
const RADAR_AREA: u16 = 0x1040;
const LEGEND: u16 = 0x1015;
const AI: u16 = 0x1051;
const SERIES_TEXT: u16 = 0x100D;
const TEXT: u16 = 0x1025;
const OBJECT_LINK: u16 = 0x1027;
const BEGIN: u16 = 0x1033;
const END: u16 = 0x1034;

/// Reads the records of one chart substream.
#[derive(Default)]
pub(crate) struct Reader {
    kind: Option<ChartKind>,
    legend: bool,
    series: Vec<ChartSeries>,
    title: Option<String>,
    /// Block nesting (Begin/End) and the depth at which a TEXT block opened, if one is open.
    depth: usize,
    text_depth: Option<usize>,
    /// The text of the open TEXT block and whether an ObjectLink named it the chart's title.
    block_text: Option<String>,
    is_title: bool,
}

impl Reader {
    pub(crate) fn record(&mut self, rec: &Record<'_>, links: &Links) -> Result<(), Error> {
        let mut c = Cursor::new(&rec.parts);
        match rec.id {
            BEGIN => self.depth += 1,
            END => {
                if self.text_depth == Some(self.depth) {
                    if self.is_title && self.title.is_none() {
                        self.title = self.block_text.take().filter(|t| !t.is_empty());
                    }
                    self.text_depth = None;
                    self.block_text = None;
                    self.is_title = false;
                }
                self.depth = self.depth.saturating_sub(1);
            }
            SERIES => {
                if self.series.len() < MAX_SERIES {
                    self.series.push(ChartSeries::default());
                }
            }
            LEGEND => self.legend = true,
            BAR => {
                c.skip(4)?;
                let flags = c.u16()?;
                let horizontal = flags & 1 != 0;
                let (stacked, percent) = (flags & 2 != 0, flags & 4 != 0);
                self.kind.get_or_insert(ChartKind::Bar { horizontal, stacked: stacked || percent, percent });
            }
            LINE => {
                let flags = c.u16()?;
                let (stacked, percent) = (flags & 1 != 0, flags & 2 != 0);
                self.kind.get_or_insert(ChartKind::Line { stacked: stacked || percent, percent });
            }
            AREA => {
                let flags = c.u16()?;
                let (stacked, percent) = (flags & 1 != 0, flags & 2 != 0);
                self.kind.get_or_insert(ChartKind::Area { stacked: stacked || percent, percent });
            }
            PIE => {
                c.skip(2)?;
                let donut = c.u16()?;
                self.kind.get_or_insert(if donut > 0 { ChartKind::Doughnut } else { ChartKind::Pie });
            }
            SCATTER => {
                c.skip(4)?;
                let flags = c.u16().unwrap_or(0);
                self.kind.get_or_insert(if flags & 1 != 0 { ChartKind::Bubble } else { ChartKind::Scatter });
            }
            RADAR | RADAR_AREA => {
                self.kind.get_or_insert(ChartKind::Radar);
            }
            TEXT => {
                self.text_depth = Some(self.depth + 1);
                self.block_text = None;
                self.is_title = false;
            }
            OBJECT_LINK => {
                // wLinkObj 1: the chart title.
                if c.u16()? == 1 && self.text_depth.is_some() {
                    self.is_title = true;
                }
            }
            AI => self.link(&mut c, links)?,
            SERIES_TEXT => {
                c.u16()?;
                let text = c.short_string().unwrap_or_default();
                if text.len() <= MAX_TEXT {
                    if self.text_depth.is_some() {
                        self.block_text = Some(text);
                    } else if let Some(s) = self.series.last_mut()
                        && s.name.is_none()
                        && s.name_ref.is_none()
                    {
                        s.name = Some(text).filter(|t| !t.is_empty());
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// AI ([MS-XLS] 2.4.1; id 0 name, 1 values, 2 categories, 3 bubble sizes): which part of a series (or the text) the following data stands for,
    /// and the reference to its cells.
    fn link(&mut self, c: &mut Cursor<'_, '_>, links: &Links) -> Result<(), Error> {
        let (id, rt) = (c.u8()?, c.u8()?);
        c.skip(4)?;
        let cce = usize::from(c.u16()?);
        if rt != 2 || cce == 0 || cce > c.remaining() {
            return Ok(());
        }
        let mut rgce = Vec::with_capacity(cce);
        for _ in 0..cce {
            rgce.push(c.u8()?);
        }
        let Ok(e) = decode(&rgce, &[], CellRef::new(0, 0), Mode::Cell, links) else { return Ok(()) };
        let text = crate::expr::print(&e);
        if text.len() > MAX_TEXT {
            return Ok(());
        }
        let Some(s) = self.series.last_mut() else { return Ok(()) };
        match id {
            0 => s.name_ref = Some(text),
            1 => s.values = Some(text),
            2 => s.categories = Some(text),
            _ => {}
        }
        Ok(())
    }

    /// The chart, when the substream named a kind and at least one series with values.
    pub(crate) fn finish(self, anchor: ClientAnchor) -> Option<Chart> {
        let kind = self.kind?;
        let series: Vec<ChartSeries> = self.series.into_iter().filter(|s| s.values.is_some()).collect();
        (!series.is_empty()).then_some(Chart { anchor, kind, title: self.title, legend: self.legend, series })
    }
}
