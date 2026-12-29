//! Settings rules: consent, addresses, the ledger, and the checks before a request.

use std::sync::Arc;

use craft_ai_core::SecretString;
use craft_assist::settings::UsageLedger;
use craft_assist::{AssistSettings, Assistant, ErrorKind, KeyStore, MemoryKeys, PRESETS, Usage};

use crate::support::Recorded;

fn preset(key: &str) -> craft_assist::ConnectionConfig {
    PRESETS.iter().find(|p| p.key == key).unwrap().connection(key)
}

#[test]
fn consent_is_needed_for_remote_connections_and_follows_the_address() {
    let mut s = AssistSettings::default();
    let mut cloud = preset("mistral");
    let local = preset("ollama");
    assert!(s.needs_consent(&cloud));
    assert!(!s.needs_consent(&local), "text that stays on this machine needs no consent");
    s.grant_consent(&cloud);
    assert!(!s.needs_consent(&cloud));
    cloud.endpoint = "https://mistral.example.net/v1".into();
    assert!(s.needs_consent(&cloud), "a new address asks again");
}

#[test]
fn only_real_loopback_counts_as_local_and_plain_http_must_be_loopback() {
    let mut c = preset("ollama");
    c.model = "llama".into();
    assert!(c.validate().is_ok());
    c.endpoint = "http://localhost.example.com:11434/v1".into();
    assert!(!c.is_local());
    assert!(c.validate().is_err(), "plain http to another machine is refused");
    c.endpoint = "https://localhost.example.com/v1".into();
    assert!(c.validate().is_ok());
    assert!(!c.is_local());
}

#[test]
fn the_ledger_starts_over_each_month_and_the_limit_applies_to_this_month() {
    let mut s = AssistSettings { monthly_token_limit: Some(100), ..AssistSettings::default() };
    s.ledger.add("2027-01", Usage { input_tokens: 80, output_tokens: 30 });
    assert!(s.over_limit("2027-01"));
    assert!(!s.over_limit("2027-02"));
    let mut l = UsageLedger::default();
    l.add("2027-01", Usage { input_tokens: 5, output_tokens: 0 });
    l.add("2027-02", Usage { input_tokens: 1, output_tokens: 0 });
    assert_eq!(l.used("2027-02"), 1);
    assert_eq!(l.used("2027-01"), 0);
}

#[test]
fn settings_survive_a_round_trip_and_newer_files_are_not_misread() {
    let mut s = AssistSettings { enabled: true, ..AssistSettings::default() };
    s.connections.push(preset("anthropic"));
    s.active = Some("anthropic".into());
    assert_eq!(AssistSettings::from_json(&s.to_json()).unwrap(), s);
    let newer = s.to_json().replace("\"version\": 1", "\"version\": 9");
    assert!(AssistSettings::from_json(&newer).is_err());
}

#[test]
fn a_request_passes_every_check_before_anything_is_sent() {
    let keys = Arc::new(MemoryKeys::default());
    let transport = Arc::new(Recorded::default());
    let mut s = AssistSettings::default();
    s.connections.push(preset("mistral"));
    s.active = Some("mistral".into());
    let mut a = Assistant::new(s, keys.clone(), transport.clone());
    let kind = |a: &Assistant| a.ready().err().map(|e| e.kind);

    assert_eq!(kind(&a), Some(ErrorKind::NotConfigured), "off until the person turns it on");
    a.settings.enabled = true;
    assert_eq!(kind(&a), Some(ErrorKind::ConsentNeeded));
    let conn = a.settings.active_connection().unwrap().clone();
    a.settings.grant_consent(&conn);
    assert_eq!(kind(&a), None);
    assert_eq!(a.provider_for(&conn).err().map(|e| e.kind), Some(ErrorKind::MissingKey));
    keys.set("mistral", &SecretString::new("k")).unwrap();
    assert!(a.provider_for(&conn).is_ok());
    a.settings.monthly_token_limit = Some(1);
    a.record_usage(Usage { input_tokens: 1, output_tokens: 1 });
    assert_eq!(kind(&a), Some(ErrorKind::Limit));
    assert!(transport.sent.lock().unwrap().is_empty(), "no check sent anything");
}

#[test]
fn removing_the_active_connection_picks_another_and_forgets_its_consent() {
    let mut s = AssistSettings::default();
    let m = preset("mistral");
    s.grant_consent(&m);
    s.connections.push(m);
    s.connections.push(preset("ollama"));
    s.active = Some("mistral".into());
    s.remove_connection("mistral");
    assert_eq!(s.active.as_deref(), Some("ollama"));
    assert!(s.consents.is_empty());
    assert_eq!(s.new_id("ollama"), "ollama-2");
}
