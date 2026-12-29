//! The "Built-in assistant" section: keys go to the key store, the check runs off the frame.

use std::sync::Arc;

use craft_assist::provider::{Header, Transport, TransportError};
use craft_assist::{AssistSettings, Assistant, KeyStore, MemoryKeys, ToolSupport};
use craft_assist_ui::SettingsSection;
use egui::Event;
use serde_json::{Value, json};

use crate::support::{Screen, look, says};

/// A local server that lists two models and calls the probe tool.
struct LocalServer;

impl Transport for LocalServer {
    fn post_json(&self, _: &str, _: &[Header], _: &Value) -> Result<Value, TransportError> {
        Ok(
            json!({"choices":[{"message":{"role":"assistant","tool_calls":[{"id":"c1","type":"function","function":{"name":"ping","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}),
        )
    }
    fn post_lines(&self, _: &str, _: &[Header], _: &Value, on_line: &mut dyn FnMut(&str) -> bool) -> Result<(), TransportError> {
        on_line(
            r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"ping","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}"#,
        );
        on_line("");
        on_line("data: [DONE]");
        on_line("");
        Ok(())
    }
    fn get_json(&self, _: &str, _: &[Header]) -> Result<Value, TransportError> {
        Ok(json!({"data":[{"id":"m1"},{"id":"m2"}]}))
    }
}

fn assistant(keys: Arc<MemoryKeys>) -> Assistant {
    Assistant::new(AssistSettings::default(), keys, Arc::new(LocalServer))
}

#[test]
fn the_check_fills_the_model_and_tool_support_without_blocking_the_frame() {
    let look = look();
    let mut screen = Screen::new();
    let mut assistant = assistant(Arc::new(MemoryKeys::default()));
    let mut section = SettingsSection::new();
    let mut changed = false;
    let mut show = |ui: &mut egui::Ui| changed |= section.show(ui, &look, &mut assistant);
    screen.click("Ollama", &mut show);
    screen.click("Add", &mut show);
    screen.click("Check connection", &mut show);
    for _ in 0..200 {
        screen.frame(Vec::new(), &mut show);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let output = screen.frame(Vec::new(), &mut show);
    drop(show);
    assert!(changed, "adding a connection changes the settings the app saves");
    let conn = assistant.settings.active_connection().cloned().unwrap();
    assert!(conn.is_local());
    assert_eq!(conn.tools, ToolSupport::Yes);
    assert_eq!(conn.model, "m1", "an empty model takes the first one listed");
    assert!(says(&output, "The connection works."));
}

#[test]
fn a_typed_key_goes_to_the_key_store_and_permission_can_be_withdrawn() {
    let look = look();
    let mut screen = Screen::new();
    let keys = Arc::new(MemoryKeys::default());
    let mut assistant = assistant(keys.clone());
    let mut section = SettingsSection::new();
    let mut show = |ui: &mut egui::Ui| {
        section.show(ui, &look, &mut assistant);
    };
    screen.click("Mistral", &mut show);
    screen.click("Add", &mut show);
    screen.click("Paste the key", &mut show);
    screen.frame(vec![Event::Text("sk-test-123".into())], &mut show);
    screen.click("Save key", &mut show);
    let output = screen.frame(Vec::new(), &mut show);
    drop(show);
    let id = assistant.settings.active.clone().unwrap();
    assert_eq!(keys.get(&id).unwrap().map(|k| k.expose().to_string()).as_deref(), Some("sk-test-123"));
    assert!(says(&output, "A key is saved"), "the section says a key is saved");
    assert!(!says(&output, "sk-test-123"), "the key is not kept in the field");

    let conn = assistant.settings.active_connection().cloned().unwrap();
    assistant.settings.grant_consent(&conn);
    let mut show = |ui: &mut egui::Ui| {
        section.show(ui, &look, &mut assistant);
    };
    screen.click("Withdraw permission", &mut show);
    drop(show);
    assert!(assistant.settings.needs_consent(&conn));
}
