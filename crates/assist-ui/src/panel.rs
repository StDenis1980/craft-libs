//! The side panel: the conversation of one document, with the prompt bar at its foot.

use craft_assist::{Ask, Change, Status, ToolOutcome};
use egui::{Key, RichText, ScrollArea, Ui};

use crate::cards::{approval_card, effect_text};
use crate::prompt::{Destination, PromptAction, PromptBar};
use crate::proposal::{ProposalAction, ProposalCursor, proposal_bar};
use crate::{Look, announce};

/// One line of the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// What the person asked.
    User(String),
    /// What the assistant answered.
    Assistant(String),
    /// A step the assistant took: its title, what it may do, and what happened, in words.
    Step {
        /// The tool's title.
        title: String,
        /// What happened.
        result: String,
    },
    /// A note from the program: an error, a stop, a limit.
    Note(String),
}

/// What the person did in the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelAction {
    /// A new request.
    Submit(Ask),
    /// A follow-up on the proposal ("Refine…").
    Refine(String),
    /// Stop the running request.
    Stop,
    /// The answer to "Allow this step?".
    Answer(bool),
    /// A choice on the proposal bar (other than Refine, which the panel handles).
    Proposal(ProposalAction),
    /// Close the panel.
    Close,
}

/// What the panel shows this frame, from the app's session.
pub struct PanelView<'a> {
    /// Where the text goes.
    pub destination: &'a Destination,
    /// The running request's status, if there is one.
    pub status: Option<&'a Status>,
    /// The proposal waiting for the person: the model's closing words and the changes.
    pub proposal: Option<(&'a str, &'a [Change])>,
}

/// The panel's state, one per open document.
#[derive(Clone, Debug, Default)]
pub struct AssistPanel {
    /// The conversation.
    pub entries: Vec<Entry>,
    /// The prompt bar at the foot.
    pub prompt: PromptBar,
    refining: bool,
    cursor: ProposalCursor,
    news: String,
}

impl AssistPanel {
    /// An empty panel.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a request the app started.
    pub fn push_ask(&mut self, ask: &Ask) {
        self.entries.push(Entry::User(ask.prompt.clone()));
        self.cursor = ProposalCursor::default();
    }

    /// Records how a request ended. Call when the session's poll reports anything but work in
    /// progress; the news is read to a screen reader.
    pub fn record(&mut self, look: &Look<'_>, status: &Status, has_proposal: bool) {
        match status {
            Status::Done(outcome) => {
                for tool in &outcome.tools {
                    let result = match &tool.outcome {
                        ToolOutcome::Ran => effect_text(look, tool.effect),
                        ToolOutcome::Failed(e) => look.t1("Failed: {}", e),
                        ToolOutcome::Declined => look.t("Skipped by you"),
                        ToolOutcome::Refused => look.t("Not allowed in this program"),
                    };
                    self.entries.push(Entry::Step { title: tool.title.clone(), result });
                }
                if !outcome.reply.is_empty() {
                    self.entries.push(Entry::Assistant(outcome.reply.clone()));
                }
                if outcome.stopped_at_limit {
                    self.entries.push(Entry::Note(look.t("Stopped at the step limit; what was done so far is kept.")));
                }
                self.news = if has_proposal { look.t("The assistant proposes changes.") } else { look.t("The assistant answered.") };
            }
            Status::Failed(e) => {
                let text = if e.message.is_empty() { look.t(e.summary()) } else { format!("{} {}", look.t(e.summary()), e.message) };
                self.entries.push(Entry::Note(text.clone()));
                self.news = text;
            }
            Status::Cancelled => {
                self.entries.push(Entry::Note(look.t("Stopped.")));
                self.news = look.t("Stopped.");
            }
            Status::Approval(_) => self.news = look.t("The assistant asks to allow a step."),
            Status::Working { .. } => {}
        }
    }

    /// Records a proposal the person accepted or rejected, or one applied at once.
    pub fn note(&mut self, text: String) {
        self.news.clone_from(&text);
        self.entries.push(Entry::Note(text));
    }

    /// Shows the panel. Escape closes it unless a field uses the key.
    pub fn show(&mut self, ui: &mut Ui, look: &Look<'_>, view: &PanelView<'_>) -> Option<PanelAction> {
        let mut action = None;
        announce(ui, ui.scope_id().with("craft-assist-news"), &self.news);
        let busy = matches!(view.status, Some(Status::Working { .. } | Status::Approval(_)));
        let foot = 120.0;
        ScrollArea::vertical().stick_to_bottom(true).max_height((ui.available_height() - foot).max(80.0)).show(ui, |ui| {
            self.show_entries(ui, look);
            match view.status {
                Some(Status::Working { text, tool }) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let doing = tool.as_deref().map_or_else(|| look.t("Thinking…"), |t| look.t1("Using: {}", t));
                        ui.label(RichText::new(doing).color(look.palette.weak_text));
                        if ui.button(look.t("Stop")).clicked() {
                            action = Some(PanelAction::Stop);
                        }
                    });
                    if !text.is_empty() {
                        ui.label(RichText::new(text).color(look.palette.text));
                    }
                }
                Some(Status::Approval(approval)) => {
                    if let Some(allow) = approval_card(ui, look, approval) {
                        action = Some(PanelAction::Answer(allow));
                    }
                }
                _ => {}
            }
            if let Some((reply, changes)) = view.proposal.filter(|_| !busy) {
                match proposal_bar(ui, look, reply, changes, &mut self.cursor) {
                    Some(ProposalAction::Refine) => {
                        self.refining = true;
                        self.prompt.focus();
                    }
                    Some(other) => action = Some(PanelAction::Proposal(other)),
                    None => {}
                }
            }
        });
        ui.separator();
        if self.refining && view.proposal.is_some() {
            ui.label(RichText::new(look.t("Refine the proposal")).color(look.palette.weak_text));
        } else {
            self.refining = false;
        }
        match self.prompt.show(ui, look, view.destination, busy) {
            Some(PromptAction::Submit(ask)) if self.refining => {
                self.refining = false;
                self.entries.push(Entry::User(ask.prompt.clone()));
                action = Some(PanelAction::Refine(ask.prompt));
            }
            Some(PromptAction::Submit(ask)) => {
                self.push_ask(&ask);
                action = Some(PanelAction::Submit(ask));
            }
            Some(PromptAction::Close) => action = action.or(Some(PanelAction::Close)),
            None => {}
        }
        if action.is_none() && busy && ui.input(|i| i.key_pressed(Key::Escape)) {
            action = Some(PanelAction::Stop);
        }
        action
    }

    fn show_entries(&self, ui: &mut Ui, look: &Look<'_>) {
        for entry in &self.entries {
            match entry {
                Entry::User(text) => {
                    ui.label(RichText::new(look.t("You")).small().color(look.palette.weak_text));
                    ui.label(RichText::new(text).color(look.palette.text));
                }
                Entry::Assistant(text) => {
                    ui.label(RichText::new(look.t("Assistant")).small().color(look.palette.weak_text));
                    ui.label(RichText::new(text).color(look.palette.text));
                }
                Entry::Step { title, result } => {
                    ui.label(RichText::new(format!("• {title}: {result}")).small().color(look.palette.weak_text));
                }
                Entry::Note(text) => {
                    ui.label(RichText::new(text).color(look.palette.warning));
                }
            }
            ui.add_space(4.0);
        }
    }
}
