//! The side panel: proposals, refining, and what a screen reader hears.

use craft_assist::{Change, Outcome, Status, Usage};
use craft_assist_ui::{AssistPanel, Destination, PanelAction, PanelView, ProposalAction};
use egui::{Event, Key};

use crate::support::{Screen, key, live_text, look};

fn changes() -> Vec<Change> {
    vec![
        Change { summary: "Paragraph 1 rewritten".into(), location: Some("p:1".into()) },
        Change { summary: "Paragraph 2 rewritten".into(), location: Some("p:2".into()) },
    ]
}

fn done(reply: &str) -> Status {
    Status::Done(Outcome { reply: reply.into(), edited: true, usage: Usage::default(), tools: Vec::new(), stopped_at_limit: false })
}

#[test]
fn a_finished_request_is_announced_and_its_proposal_accepted_or_refined() {
    let look = look();
    let mut screen = Screen::new();
    let mut panel = AssistPanel::new();
    let dest = Destination { label: "Ollama".into(), local: true };
    let changes = changes();
    panel.record(&look, &done("Made both formal."), true);
    let mut actions = Vec::new();
    let mut show = |ui: &mut egui::Ui| {
        let view = PanelView { destination: &dest, status: None, proposal: Some(("Made both formal.", &changes)) };
        actions.extend(panel.show(ui, &look, &view));
    };
    let output = screen.frame(Vec::new(), &mut show);
    assert!(live_text(&output).iter().any(|t| t.contains("proposes changes")), "the news is read out: {:?}", live_text(&output));

    screen.click("Next change", &mut show);
    screen.click("Accept all", &mut show);
    screen.click("Refine…", &mut show);
    screen.frame(Vec::new(), &mut show);
    screen.frame(vec![Event::Text("shorter".into())], &mut show);
    screen.frame(vec![key(Key::Enter)], &mut show);
    drop(show);

    assert_eq!(
        actions,
        vec![PanelAction::Proposal(ProposalAction::Show(0)), PanelAction::Proposal(ProposalAction::AcceptAll), PanelAction::Refine("shorter".into()),],
        "a follow-up after Refine… refines instead of starting over"
    );
}

#[test]
fn a_running_request_can_be_stopped_by_button_and_by_escape() {
    let look = look();
    let mut screen = Screen::new();
    let mut panel = AssistPanel::new();
    let dest = Destination { label: "Mistral".into(), local: false };
    let status = Status::Working { text: "Draft…".into(), tool: Some("set_paragraph".into()) };
    let mut actions = Vec::new();
    let mut show = |ui: &mut egui::Ui| {
        let view = PanelView { destination: &dest, status: Some(&status), proposal: None };
        actions.extend(panel.show(ui, &look, &view));
    };
    screen.click("Stop", &mut show);
    screen.frame(vec![key(Key::Escape)], &mut show);
    drop(show);
    assert_eq!(actions.iter().filter(|a| **a == PanelAction::Stop).count(), 2, "{actions:?}");
}
