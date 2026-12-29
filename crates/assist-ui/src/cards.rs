//! Cards that stop and ask: a risky tool call, and the first request to a remote provider.

use craft_assist::Approval;
use craft_assist::tools::Effect;
use egui::{RichText, Ui};

use crate::{Look, card};

/// What a tool call may do, in the person's words.
pub(crate) fn effect_text(look: &Look<'_>, effect: Effect) -> String {
    match effect {
        Effect::ReadOnly => look.t("Reads the document"),
        Effect::Edits => look.t("Changes the copy of the document"),
        Effect::Replaces => look.t("Replaces the whole document copy"),
        Effect::Files => look.t("Reads or writes files on this computer"),
    }
}

/// "Allow this step?" for a call the policy holds for the person. Returns `Some(true)` for
/// Allow, `Some(false)` for Skip.
pub fn approval_card(ui: &mut Ui, look: &Look<'_>, approval: &Approval) -> Option<bool> {
    card(ui, look, look.palette.warning, |ui| {
        ui.label(RichText::new(look.t("Allow this step?")).strong().color(look.palette.text));
        ui.label(RichText::new(&approval.title).color(look.palette.text));
        ui.label(RichText::new(effect_text(look, approval.effect)).color(look.palette.warning));
        ui.collapsing(look.t("Details"), |ui| {
            ui.label(RichText::new(&approval.arguments).monospace().color(look.palette.weak_text));
        });
        let mut answer = None;
        ui.horizontal(|ui| {
            if ui.button(look.t("Allow")).clicked() {
                answer = Some(true);
            }
            if ui.button(look.t("Skip")).clicked() {
                answer = Some(false);
            }
        });
        answer
    })
}

/// What the person chose on the consent card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsentAction {
    /// Send text to this provider from now on (until revoked in Settings › AI).
    Allow,
    /// Switch to a local model instead.
    UseLocal,
    /// Not now.
    Cancel,
}

/// The first request to a remote provider: what leaves the machine and where it goes.
/// `terms_url` links the provider's data terms; `local_available` offers a local model instead.
pub fn consent_card(
    ui: &mut Ui,
    look: &Look<'_>,
    provider: &str,
    endpoint: &str,
    terms_url: Option<&str>,
    local_available: bool,
) -> Option<ConsentAction> {
    card(ui, look, look.palette.warning, |ui| {
        ui.label(RichText::new(look.t1("Send text to {}?", provider)).strong().color(look.palette.text));
        ui.label(look.t("Your request and the parts of the document shown as chips are sent to this provider. \
             Its own terms decide how long it keeps them."));
        ui.label(RichText::new(endpoint).monospace().color(look.palette.weak_text));
        if let Some(url) = terms_url {
            ui.hyperlink_to(look.t("Provider's data terms"), url);
        }
        let mut action = None;
        ui.horizontal(|ui| {
            if ui.button(look.t("Allow")).clicked() {
                action = Some(ConsentAction::Allow);
            }
            if local_available && ui.button(look.t("Use a local model instead")).clicked() {
                action = Some(ConsentAction::UseLocal);
            }
            if ui.button(look.t("Not now")).clicked() {
                action = Some(ConsentAction::Cancel);
            }
        });
        action
    })
}
