//! The prompt bar: one line at the selection, or at the foot of the panel.

use craft_assist::{Ask, Chip};
use egui::{Key, RichText, TextEdit, Ui};

use crate::Look;

/// Where the text goes, shown beside the prompt so the person knows before asking.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Destination {
    /// The connection's name.
    pub label: String,
    /// True when the text stays on this machine.
    pub local: bool,
}

/// What the person did in the prompt bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptAction {
    /// Enter: ask this.
    Submit(Ask),
    /// Escape: close the bar.
    Close,
}

/// The prompt bar's state.
#[derive(Clone, Debug, Default)]
pub struct PromptBar {
    /// The text typed so far.
    pub text: String,
    /// The context chips; the person can remove them.
    pub chips: Vec<Chip>,
    /// Whether the whole document may be read, not only the selection.
    pub whole_document: bool,
    focus: bool,
}

impl PromptBar {
    /// An empty bar with these chips.
    pub fn new(chips: Vec<Chip>) -> Self {
        Self { chips, focus: true, ..Self::default() }
    }

    /// Moves the keyboard focus to the text field on the next frame.
    pub fn focus(&mut self) {
        self.focus = true;
    }

    /// Shows the bar. `busy` disables asking while a request runs.
    pub fn show(&mut self, ui: &mut Ui, look: &Look<'_>, destination: &Destination, busy: bool) -> Option<PromptAction> {
        let mut action = None;
        self.show_chips(ui, look);
        // Label above and the field at full width, so a narrow side panel keeps room to type.
        let label = ui.label(look.t("Ask the assistant"));
        let hint = look.t("What should I do? Enter to ask, Esc to close");
        let edit = TextEdit::singleline(&mut self.text).hint_text(hint).desired_width(ui.available_width()).interactive(!busy);
        let response = crate::labelled(ui.add(edit), &label);
        if std::mem::take(&mut self.focus) {
            response.request_focus();
        }
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let escape = ui.input(|i| i.key_pressed(Key::Escape)) && (response.has_focus() || response.lost_focus());
        ui.horizontal_wrapped(|ui| {
            let ask = ui.add_enabled(!busy && !self.text.trim().is_empty(), egui::Button::new(look.t("Ask")));
            if (enter || ask.clicked()) && !busy && !self.text.trim().is_empty() {
                action = Some(PromptAction::Submit(self.take()));
                self.focus = true;
            } else if escape {
                action = Some(PromptAction::Close);
            }
            ui.checkbox(&mut self.whole_document, look.t("Whole document"));
            destination_mark(ui, look, destination);
        });
        action
    }

    fn show_chips(&mut self, ui: &mut Ui, look: &Look<'_>) {
        if self.chips.is_empty() {
            return;
        }
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(look.t("Sent with the request:")).color(look.palette.weak_text));
            for (i, chip) in self.chips.iter().enumerate() {
                ui.label(RichText::new(&chip.label).color(look.palette.text));
                let name = look.t1("Remove {}", &chip.label);
                let x = ui.small_button("×").on_hover_text(&name);
                ui.ctx().accesskit_node_builder(x.id, |node| node.set_label(name.as_str()));
                if x.clicked() {
                    remove = Some(i);
                }
            }
        });
        if let Some(i) = remove {
            self.chips.remove(i);
            self.focus = true;
        }
    }

    /// Takes the request out of the bar, leaving it empty with its chips gone.
    pub fn take(&mut self) -> Ask {
        Ask { prompt: std::mem::take(&mut self.text).trim().to_string(), chips: std::mem::take(&mut self.chips), whole_document: self.whole_document }
    }
}

/// "Local · Model" or "Cloud: Provider", in words, so colour is not the only signal.
pub fn destination_mark(ui: &mut Ui, look: &Look<'_>, destination: &Destination) {
    let (text, colour) = if destination.local {
        (look.t1("Local: {}", &destination.label), look.palette.weak_text)
    } else {
        (look.t1("Cloud: {}", &destination.label), look.palette.warning)
    };
    // Wraps instead of being cut off in a narrow panel.
    ui.add(egui::Label::new(RichText::new(text).color(colour)).wrap()).on_hover_text(if destination.local {
        look.t("The text stays on this computer.")
    } else {
        look.t("The text is sent to this provider.")
    });
}
