//! The proposal bar: a finished request's edits, waiting for the person.

use craft_assist::Change;
use egui::{Key, RichText, Ui};

use crate::{Look, card};

/// What the person did with the proposal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalAction {
    /// Apply every change as one undo step.
    AcceptAll,
    /// Drop the changes.
    Reject,
    /// Show this change in the document (its index in the list; the app scrolls to its location).
    Show(usize),
    /// Ask a follow-up on the same copy.
    Refine,
}

/// Which change the "next change" key is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProposalCursor {
    /// Index of the change shown last, if any.
    pub current: Option<usize>,
}

impl ProposalCursor {
    /// Moves to the next change, wrapping round, and returns it.
    pub fn next(&mut self, count: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let next = self.current.map_or(0, |c| (c + 1) % count);
        self.current = Some(next);
        Some(next)
    }
}

/// Shows the proposal bar. Keys while the panel has focus: Ctrl+Enter accepts all, Alt+N shows
/// the next change. Escape is left to the app, which may close the panel.
pub fn proposal_bar(ui: &mut Ui, look: &Look<'_>, reply: &str, changes: &[Change], cursor: &mut ProposalCursor) -> Option<ProposalAction> {
    card(ui, look, look.palette.accent, |ui| {
        let count = changes.len();
        ui.label(RichText::new(look.t1("Proposed changes: {}", &count.to_string())).strong().color(look.palette.text));
        if !reply.is_empty() {
            ui.label(RichText::new(reply).color(look.palette.text));
        }
        let mut action = None;
        for (i, change) in changes.iter().enumerate() {
            let selected = cursor.current == Some(i);
            if ui.selectable_label(selected, &change.summary).clicked() {
                cursor.current = Some(i);
                action = Some(ProposalAction::Show(i));
            }
        }
        ui.horizontal_wrapped(|ui| {
            let accept = ui.button(RichText::new(look.t("Accept all")).strong()).on_hover_text(look.t("Ctrl+Enter. One undo step."));
            if accept.clicked() {
                action = Some(ProposalAction::AcceptAll);
            }
            if ui.button(look.t("Reject")).clicked() {
                action = Some(ProposalAction::Reject);
            }
            if count > 1 && ui.button(look.t("Next change")).on_hover_text("Alt+N").clicked() {
                action = cursor.next(count).map(ProposalAction::Show);
            }
            if ui.button(look.t("Refine…")).clicked() {
                action = Some(ProposalAction::Refine);
            }
        });
        let (ctrl_enter, alt_n) = ui.input(|i| (i.modifiers.command && i.key_pressed(Key::Enter), i.modifiers.alt && i.key_pressed(Key::N)));
        if action.is_none() && ctrl_enter {
            action = Some(ProposalAction::AcceptAll);
        } else if action.is_none() && alt_n {
            action = cursor.next(count).map(ProposalAction::Show);
        }
        action
    })
}
