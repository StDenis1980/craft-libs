//! craft-assist-ui: the parts of the built-in assistant a person sees, on egui.
//!
//! | Part | What it is |
//! |---|---|
//! | [`PromptBar`] | the one-line request at the selection: chips of what is sent, where it goes, Enter to ask |
//! | [`AssistPanel`] | the side panel: the conversation, streamed answers, tool activity, Stop, the prompt bar |
//! | [`proposal_bar`] | Accept all · Reject · Next change · Refine, under a finished request with edits |
//! | [`approval_card`] | "Allow this step?" for a tool that replaces the document or touches files |
//! | [`consent_card`] | the first request to a remote provider: what is sent where, Allow or use a local model |
//! | [`SettingsSection`] | the "Built-in assistant" section of Settings › AI |
//! | [`ChipState`] | what the shared "AI" status chip shows for the built-in assistant |
//!
//! The app gives every part a [`Look`]: its translator (English text is the key) and a
//! [`Palette`] built from its theme tokens. Nothing here changes the document: parts return what
//! the person did, and the app runs it through its commands.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![warn(missing_docs)]

mod cards;
mod chip;
mod panel;
mod prompt;
mod proposal;
mod settings;

pub use cards::{ConsentAction, approval_card, consent_card};
pub use chip::ChipState;
pub use panel::{AssistPanel, Entry, PanelAction, PanelView};
pub use prompt::{Destination, PromptAction, PromptBar, destination_mark};
pub use proposal::{ProposalAction, ProposalCursor, proposal_bar};
pub use settings::SettingsSection;

use egui::{Color32, Id, Rect, Response, Role, Sense, Ui, Vec2, WidgetInfo};

/// Colours from the app's theme tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Panel and card background.
    pub surface: Color32,
    /// Card borders and separators.
    pub border: Color32,
    /// Body text.
    pub text: Color32,
    /// Secondary text (hints, the destination mark).
    pub weak_text: Color32,
    /// The accent: the primary button, chips.
    pub accent: Color32,
    /// Warnings: text leaving the machine, a step that needs approval.
    pub warning: Color32,
    /// Errors.
    pub error: Color32,
}

impl Palette {
    /// A palette from egui's visuals, for apps that keep their tokens there.
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        Self {
            surface: v.panel_fill,
            border: v.widgets.noninteractive.bg_stroke.color,
            text: v.text_color(),
            weak_text: v.weak_text_color(),
            accent: v.selection.bg_fill,
            warning: v.warn_fg_color,
            error: v.error_fg_color,
        }
    }
}

/// What every part needs from the app.
pub struct Look<'a> {
    /// Translates an English text into the interface language.
    pub tr: &'a dyn Fn(&str) -> String,
    /// The colours.
    pub palette: Palette,
}

impl Look<'_> {
    /// The translation of `text`.
    pub fn t(&self, text: &str) -> String {
        (self.tr)(text)
    }

    /// The translation of `text` with `{}` replaced by `value`.
    pub fn t1(&self, text: &str, value: &str) -> String {
        self.t(text).replacen("{}", value, 1)
    }
}

/// A polite live region that reads `text` to a screen reader when it changes, so news away from
/// the focus (an answer arrived, a proposal is ready) is announced. Takes no space.
pub fn announce(ui: &mut Ui, id: Id, text: &str) {
    let rect = Rect::from_min_size(ui.cursor().min, Vec2::ZERO);
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Status, true, text));
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_live(egui::accesskit::Live::Polite);
        node.set_live_atomic();
    });
}

/// A framed card in the palette's colours, with a border so it does not rely on fill alone.
pub(crate) fn card<R>(ui: &mut Ui, look: &Look<'_>, edge: Color32, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(look.palette.surface).stroke(egui::Stroke::new(1.0, edge)).corner_radius(6.0).inner_margin(8.0).show(ui, body).inner
}

/// Names a text field by its visible label for screen readers.
pub(crate) fn labelled(response: Response, label: &Response) -> Response {
    response.labelled_by(label.id)
}
