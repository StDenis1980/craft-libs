//! The prompt bar from the keyboard.

use craft_assist::Chip;
use craft_assist_ui::{Destination, PromptAction, PromptBar};
use egui::{Event, Key};

use crate::support::{Screen, controls, key, look, says};

fn chip(label: &str) -> Chip {
    Chip { label: label.into(), text: format!("text of {label}") }
}

#[test]
fn typing_and_enter_ask_with_the_chips_left_and_empty_the_bar() {
    let mut screen = Screen::new();
    let mut bar = PromptBar::new(vec![chip("Selection: 2 paragraphs"), chip("Sheet1!A1:B4")]);
    let dest = Destination { label: "Mistral".into(), local: false };
    let mut last = None;
    let look = look();
    let mut show = |ui: &mut egui::Ui| {
        if let Some(a) = bar.show(ui, &look, &dest, false) {
            last = Some(a);
        }
    };
    let output = screen.frame(Vec::new(), &mut show);
    assert!(says(&output, "Cloud: Mistral"), "where the text goes is said in words");
    screen.click("Remove Sheet1!A1:B4", &mut show);
    screen.frame(vec![Event::Text("make it formal".into())], &mut show);
    screen.frame(vec![key(Key::Enter)], &mut show);
    drop(show);

    let Some(PromptAction::Submit(ask)) = last else { panic!("Enter should ask, got {last:?}") };
    assert_eq!(ask.prompt, "make it formal");
    assert_eq!(ask.chips.len(), 1, "the removed chip is not sent");
    assert_eq!(ask.chips[0].label, "Selection: 2 paragraphs");
    assert!(bar.text.is_empty() && bar.chips.is_empty(), "the bar is empty after asking");
}

#[test]
fn escape_closes_and_a_busy_bar_does_not_ask() {
    let mut screen = Screen::new();
    let mut bar = PromptBar::new(Vec::new());
    let dest = Destination { label: "Ollama".into(), local: true };
    let look = look();
    let mut actions = Vec::new();
    let mut show = |ui: &mut egui::Ui| actions.extend(bar.show(ui, &look, &dest, true));
    screen.frame(Vec::new(), &mut show);
    screen.frame(vec![Event::Text("x".into())], &mut show);
    let output = screen.frame(vec![key(Key::Enter)], &mut show);
    assert!(!controls(&output).is_empty());
    drop(show);
    assert!(!actions.iter().any(|a| matches!(a, PromptAction::Submit(_))), "no request while one runs");

    let mut bar = PromptBar::new(Vec::new());
    let mut actions = Vec::new();
    let mut show = |ui: &mut egui::Ui| actions.extend(bar.show(ui, &look, &dest, false));
    screen.frame(Vec::new(), &mut show);
    screen.frame(vec![key(Key::Escape)], &mut show);
    drop(show);
    assert_eq!(actions, vec![PromptAction::Close]);
}

#[test]
fn in_a_narrow_panel_the_field_keeps_most_of_the_width() {
    let mut screen = Screen::new();
    let mut bar = PromptBar::new(Vec::new());
    let dest = Destination { label: "a-rather-long-local-model-name:latest".into(), local: true };
    let look = look();
    let mut show = |ui: &mut egui::Ui| {
        ui.allocate_ui(egui::vec2(320.0, 400.0), |ui| {
            ui.set_max_width(320.0);
            bar.show(ui, &look, &dest, false);
        });
    };
    screen.frame(Vec::new(), &mut show);
    let output = screen.frame(Vec::new(), &mut show);
    let field = crate::support::seen(&output).into_iter().find(|s| s.role == egui::accesskit::Role::TextInput).map(|s| s.width());
    assert!(field.unwrap_or(0.0) > 250.0, "the field is {field:?} wide in a 320 px panel");
    assert!(says(&output, "a-rather-long-local-model-name:latest"), "the destination is shown whole");
}
