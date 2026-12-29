//! The "Built-in assistant" section of Settings › AI.
//!
//! The page itself, its "Outside assistant" section and the "AI" chip belong to the page's crate;
//! this section is one function it calls.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use craft_ai_core::SecretString;
use craft_assist::{AssistError, Assistant, CheckReport, ConnectionConfig, PRESETS, ToolSupport};
use egui::{RichText, TextEdit, Ui};

use crate::prompt::{Destination, destination_mark};
use crate::{Look, announce, labelled};

type CheckResult = Result<CheckReport, AssistError>;

struct CheckJob {
    id: String,
    rx: Receiver<CheckResult>,
}

/// The section's state between frames. Keys typed here go to the key store and are not kept.
#[derive(Default)]
pub struct SettingsSection {
    selected: Option<String>,
    key_input: String,
    key_present: BTreeMap<String, bool>,
    models: BTreeMap<String, Vec<String>>,
    check: Option<CheckJob>,
    result: Option<(String, bool)>,
    preset: usize,
    limit_text: Option<String>,
    news: String,
}

impl SettingsSection {
    /// A fresh section.
    pub fn new() -> Self {
        Self::default()
    }

    /// True while a connection check runs.
    pub fn is_checking(&self) -> bool {
        self.check.is_some()
    }

    /// Shows the section. Returns true when `assistant.settings` changed; the app saves them.
    pub fn show(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &mut Assistant) -> bool {
        let mut changed = self.collect_check(look, assistant);
        if self.check.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        announce(ui, ui.scope_id().with("craft-assist-settings-news"), &self.news);
        ui.heading(look.t("Built-in assistant"));
        ui.label(
            RichText::new(look.t("Ask for changes to the open document from inside the program. Off until you turn it on."))
                .color(look.palette.weak_text),
        );
        changed |= ui.checkbox(&mut assistant.settings.enabled, look.t("Turn on the built-in assistant")).changed();
        ui.add_space(6.0);
        changed |= self.show_connections(ui, look, assistant);
        changed |= self.show_add(ui, look, assistant);
        let selected = self.selected.clone().or_else(|| assistant.settings.active.clone());
        if let Some(index) = selected.and_then(|id| assistant.settings.connections.iter().position(|c| c.id == id)) {
            ui.separator();
            changed |= self.show_connection(ui, look, assistant, index);
        }
        ui.separator();
        changed |= self.show_limits(ui, look, assistant);
        changed
    }

    fn show_connections(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &mut Assistant) -> bool {
        let mut changed = false;
        if assistant.settings.connections.is_empty() {
            ui.label(look.t("No connection yet. Add one below: a local model keeps everything on this computer."));
            return false;
        }
        ui.label(RichText::new(look.t("Connections")).strong());
        let mut choose = None;
        for conn in &assistant.settings.connections {
            ui.horizontal(|ui| {
                let active = assistant.settings.active.as_deref() == Some(conn.id.as_str());
                let label = if active { look.t1("{} (in use)", &conn.label) } else { conn.label.clone() };
                if ui.radio(active, label).clicked() {
                    choose = Some(conn.id.clone());
                }
                destination_mark(ui, look, &Destination { label: conn.model.clone(), local: conn.is_local() });
            });
        }
        if let Some(id) = choose {
            assistant.settings.active = Some(id.clone());
            self.selected = Some(id);
            self.result = None;
            changed = true;
        }
        changed
    }

    fn show_add(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &mut Assistant) -> bool {
        let mut changed = false;
        ui.label(RichText::new(look.t("Add a connection:")).strong());
        ui.horizontal_wrapped(|ui| {
            for (i, preset) in PRESETS.iter().enumerate() {
                ui.selectable_value(&mut self.preset, i, preset.name);
            }
        });
        if ui.button(look.t("Add")).clicked()
            && let Some(preset) = PRESETS.get(self.preset)
        {
            let id = assistant.settings.new_id(preset.key);
            assistant.settings.connections.push(preset.connection(id.clone()));
            if assistant.settings.active.is_none() {
                assistant.settings.active = Some(id.clone());
            }
            self.selected = Some(id);
            self.news = look.t1("{} added.", preset.name);
            changed = true;
        }
        changed
    }

    fn show_connection(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &mut Assistant, index: usize) -> bool {
        let mut changed = false;
        let Some(conn) = assistant.settings.connections.get(index).cloned() else {
            return false;
        };
        ui.label(RichText::new(look.t1("Connection: {}", &conn.label)).strong());
        let mut edited = conn.clone();
        egui::Grid::new(("craft-assist-conn", &conn.id)).num_columns(2).show(ui, |ui| {
            let l = ui.label(look.t("Name"));
            labelled(ui.text_edit_singleline(&mut edited.label), &l);
            ui.end_row();
            let l = ui.label(look.t("Address"));
            labelled(ui.text_edit_singleline(&mut edited.endpoint), &l);
            ui.end_row();
            let l = ui.label(look.t("Model"));
            self.model_field(ui, &l, &mut edited);
            ui.end_row();
        });
        if edited != conn {
            if edited.endpoint != conn.endpoint || edited.model != conn.model {
                edited.tools = ToolSupport::Unknown;
            }
            if let Some(slot) = assistant.settings.connections.get_mut(index) {
                *slot = edited.clone();
            }
            changed = true;
        }
        if let Some(preset) = PRESETS.iter().find(|p| p.endpoint == edited.endpoint) {
            let text = if edited.needs_key { look.t("Where to get a key") } else { look.t("Get the program") };
            ui.hyperlink_to(text, preset.help_url);
        }
        if edited.needs_key {
            self.key_field(ui, look, assistant, &edited.id);
        }
        changed |= self.check_row(ui, look, assistant, &edited);
        changed |= self.consent_row(ui, look, assistant, &edited);
        if ui.button(look.t("Remove this connection")).clicked() {
            let _ = assistant.keys().delete(&edited.id);
            assistant.settings.remove_connection(&edited.id);
            self.key_present.remove(&edited.id);
            self.selected = None;
            self.news = look.t1("{} removed.", &edited.label);
            changed = true;
        }
        changed
    }

    fn model_field(&mut self, ui: &mut Ui, label: &egui::Response, conn: &mut ConnectionConfig) {
        let listed = self.models.get(&conn.id).cloned().unwrap_or_default();
        if listed.is_empty() {
            labelled(ui.add(TextEdit::singleline(&mut conn.model).hint_text("model-id")), label);
            return;
        }
        ui.vertical(|ui| {
            labelled(ui.add(TextEdit::singleline(&mut conn.model).hint_text("model-id")), label);
            let current = conn.model.clone();
            let filter = current.to_lowercase();
            egui::ScrollArea::vertical().id_salt(("craft-assist-models", &conn.id)).max_height(120.0).show(ui, |ui| {
                for m in listed.iter().filter(|m| filter.is_empty() || m.to_lowercase().contains(&filter) || **m == current) {
                    if ui.selectable_label(*m == current, m).clicked() {
                        conn.model.clone_from(m);
                    }
                }
            });
        });
    }

    fn key_field(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &Assistant, id: &str) {
        let present = *self.key_present.entry(id.to_string()).or_insert_with(|| matches!(assistant.keys().get(id), Ok(Some(_))));
        ui.horizontal(|ui| {
            let label = ui.label(look.t("API key"));
            let hint = if present { look.t("Saved. Type a new key to replace it.") } else { look.t("Paste the key") };
            labelled(ui.add(TextEdit::singleline(&mut self.key_input).password(true).hint_text(hint)), &label);
            if ui.add_enabled(!self.key_input.trim().is_empty(), egui::Button::new(look.t("Save key"))).clicked() {
                let key = SecretString::new(std::mem::take(&mut self.key_input).trim());
                match assistant.keys().set(id, &key) {
                    Ok(()) => {
                        self.key_present.insert(id.to_string(), true);
                        self.news = look.t("Key saved in the system keychain.");
                    }
                    Err(e) => self.news = format!("{} {}", look.t(e.summary()), e.message),
                }
            }
            if present && ui.button(look.t("Delete key")).clicked() && assistant.keys().delete(id).is_ok() {
                self.key_present.insert(id.to_string(), false);
                self.news = look.t("Key deleted.");
            }
        });
        let state = if present { look.t("A key is saved for this connection.") } else { look.t("No key saved.") };
        ui.label(RichText::new(state).color(look.palette.weak_text));
    }

    fn check_row(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &Assistant, conn: &ConnectionConfig) -> bool {
        ui.horizontal(|ui| {
            let running = self.check.as_ref().is_some_and(|j| j.id == conn.id);
            let button = ui
                .add_enabled(self.check.is_none(), egui::Button::new(look.t("Check connection")))
                .on_hover_text(look.t("Lists the models and sends one short test message. No document text is sent."));
            if button.clicked() {
                self.start_check(look, assistant, conn);
            }
            if running {
                ui.spinner();
                ui.label(look.t("Checking…"));
            }
        });
        if let Some((text, ok)) = &self.result {
            let colour = if *ok { look.palette.text } else { look.palette.error };
            ui.label(RichText::new(text).color(colour));
        }
        let tools = match conn.tools {
            ToolSupport::Yes => look.t("This model can use the program's commands."),
            ToolSupport::No => look.t("This model can only answer in text; it cannot change the document."),
            ToolSupport::Unknown => look.t("Not checked yet whether this model can use the program's commands."),
        };
        ui.label(RichText::new(tools).color(look.palette.weak_text));
        false
    }

    fn start_check(&mut self, look: &Look<'_>, assistant: &Assistant, conn: &ConnectionConfig) {
        let checker = match assistant.checker(conn) {
            Ok(c) => c,
            Err(e) => {
                self.result = Some((format!("{} {}", look.t(e.summary()), e.message), false));
                return;
            }
        };
        let (tx, rx) = channel();
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::thread::spawn(move || {
                let _ = tx.send(checker.run());
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = tx.send(checker.run());
        }
        self.result = None;
        self.check = Some(CheckJob { id: conn.id.clone(), rx });
    }

    /// Takes a finished check's result into the settings.
    fn collect_check(&mut self, look: &Look<'_>, assistant: &mut Assistant) -> bool {
        let Some(job) = &self.check else {
            return false;
        };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(AssistError::new(craft_assist::ErrorKind::Network, "")),
        };
        let id = job.id.clone();
        self.check = None;
        let Some(conn) = assistant.settings.connections.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        match result {
            Ok(report) => {
                conn.tools = match report.tools {
                    Some(true) => ToolSupport::Yes,
                    Some(false) => ToolSupport::No,
                    None => ToolSupport::Unknown,
                };
                if conn.model.is_empty() {
                    conn.model = report.model;
                }
                let text = if report.models.is_empty() && conn.model.is_empty() {
                    look.t("The provider answered but lists no models. Type the model name.")
                } else {
                    look.t("The connection works.")
                };
                self.models.insert(id, report.models);
                self.result = Some((text, true));
            }
            Err(e) => {
                self.result = Some((format!("{} {}", look.t(e.summary()), e.message), false));
            }
        }
        self.news = self.result.as_ref().map(|r| r.0.clone()).unwrap_or_default();
        true
    }

    fn consent_row(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &mut Assistant, conn: &ConnectionConfig) -> bool {
        if conn.is_local() {
            ui.label(RichText::new(look.t("Local: the text stays on this computer.")).color(look.palette.weak_text));
            return false;
        }
        if assistant.settings.needs_consent(conn) {
            ui.label(RichText::new(look.t("You will be asked before the first text is sent to this provider.")).color(look.palette.weak_text));
            return false;
        }
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(look.t("You allowed sending text to this provider.")).color(look.palette.warning));
            if ui.button(look.t("Withdraw permission")).clicked() {
                assistant.settings.revoke_consent(&conn.id);
                self.news = look.t("Permission withdrawn.");
                changed = true;
            }
        });
        changed
    }

    fn show_limits(&mut self, ui: &mut Ui, look: &Look<'_>, assistant: &mut Assistant) -> bool {
        let mut changed = false;
        changed |= ui
            .checkbox(
                &mut assistant.settings.apply_small_edits,
                look.t("Apply small edits (spelling, formatting) without asking; Undo still reverts them"),
            )
            .changed();
        let text = self.limit_text.get_or_insert_with(|| assistant.settings.monthly_token_limit.map(|n| n.to_string()).unwrap_or_default());
        ui.horizontal(|ui| {
            let label = ui.label(look.t("Monthly limit, in tokens (empty: no limit)"));
            let response = labelled(ui.add(TextEdit::singleline(text).desired_width(120.0)), &label);
            if response.changed() {
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                *text = digits.clone();
                let limit = digits.parse::<u64>().ok();
                if limit != assistant.settings.monthly_token_limit {
                    assistant.settings.monthly_token_limit = limit;
                    changed = true;
                }
            }
        });
        let used = assistant.settings.ledger.used(&craft_assist::settings::current_month());
        ui.label(RichText::new(look.t1("Used this month: {} tokens", &used.to_string())).color(look.palette.weak_text));
        changed
    }
}
