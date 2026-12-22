//! Integration tests of craft-settings: bundles.

use super::common::Prefs;
use crate::bundle::{self, BundleError};

fn dark_prefs() -> Prefs {
    let mut p = Prefs::default();
    p.appearance.theme = super::common::Theme::Dark;
    p.general.language = "uk".into();
    p.general.recent = vec!["/home/me/private.txt".into()];
    p
}

#[test]
fn a_bundle_restores_settings_on_a_fresh_install() {
    let text = bundle::export(&dark_prefs(), &[]).unwrap();
    let (restored, report) = bundle::import(&Prefs::default(), &text, &[]).unwrap();
    assert_eq!(restored, dark_prefs());
    assert!(report.reset.is_empty() && report.migrated_from.is_none());
}

#[test]
fn excluded_keys_neither_leave_nor_arrive() {
    let text = bundle::export(&dark_prefs(), &["general.recent"]).unwrap();
    assert!(!text.contains("private.txt"), "{text}");

    let mut here = Prefs::default();
    here.general.recent = vec!["local".into()];
    // A hostile bundle that carries the excluded key anyway.
    let sneaky = bundle::export(&dark_prefs(), &[]).unwrap();
    let (restored, _) = bundle::import(&here, &sneaky, &["general.recent"]).unwrap();
    assert_eq!(restored.general.recent, vec!["local".to_string()]);
    assert_eq!(restored.general.language, "uk");
}

#[test]
fn keys_the_bundle_lacks_keep_this_computers_value() {
    let text = r#"{"format":"craft-settings","version":1,"app":"testcraft","settings":{"general":{"language":"es"}}}"#;
    let mut here = Prefs::default();
    here.general.autosave_minutes = 20;
    let (restored, _) = bundle::import(&here, text, &[]).unwrap();
    assert_eq!(restored.general.language, "es");
    assert_eq!(restored.general.autosave_minutes, 20);
}

#[test]
fn an_older_bundle_is_upgraded_and_a_bad_value_is_reset_alone() {
    // Schema 1 stored the theme as `appearance.dark`.
    let old = r#"{"format":"craft-settings","version":1,"app":"testcraft","schemaVersion":1,"settings":{"appearance":{"dark":true},"general":{"language":"de"}}}"#;
    let (restored, report) = bundle::import(&Prefs::default(), old, &[]).unwrap();
    assert_eq!(report.migrated_from, Some(1));
    assert_eq!(restored.appearance.theme, super::common::Theme::Dark);
    assert_eq!(restored.general.language, "de");

    let bad = r#"{"format":"craft-settings","version":1,"app":"testcraft","settings":{"general":{"autosave_minutes":"soon","language":"fr"}}}"#;
    let (restored, report) = bundle::import(&Prefs::default(), bad, &[]).unwrap();
    assert_eq!(restored.general.language, "fr");
    assert_eq!(restored.general.autosave_minutes, Prefs::default().general.autosave_minutes);
    assert_eq!(report.reset.len(), 1);
}

#[test]
fn files_that_are_not_for_this_app_change_nothing() {
    let p = Prefs::default();
    let wrap = |extra: &str| format!(r#"{{"format":"craft-settings","version":1,"app":"testcraft",{extra}"settings":{{}}}}"#);
    assert_eq!(bundle::import(&p, "nope", &[]).unwrap_err(), BundleError::BadFile);
    assert_eq!(bundle::import(&p, "[]", &[]).unwrap_err(), BundleError::BadFile);
    assert_eq!(bundle::import(&p, r#"{"format":"craft-keymap"}"#, &[]).unwrap_err(), BundleError::WrongFormat);
    let other = r#"{"format":"craft-settings","version":1,"app":"othercraft","settings":{}}"#;
    assert!(matches!(bundle::import(&p, other, &[]).unwrap_err(), BundleError::WrongApp { .. }));
    assert_eq!(bundle::import(&p, &wrap(r#""schemaVersion":99,"#), &[]).unwrap_err(), BundleError::NewerVersion(99));
    let future = r#"{"format":"craft-settings","version":2,"app":"testcraft","settings":{}}"#;
    assert_eq!(bundle::import(&p, future, &[]).unwrap_err(), BundleError::NewerVersion(2));
    let deep = format!(r#"{{"format":"craft-settings","version":1,"app":"testcraft","settings":{}1{}}}"#, "{\"a\":".repeat(100), "}".repeat(100));
    assert_eq!(bundle::import(&p, &deep, &[]).unwrap_err(), BundleError::BadFile);
    let huge = " ".repeat(bundle::MAX_BUNDLE_BYTES + 1);
    assert_eq!(bundle::import(&p, &huge, &[]).unwrap_err(), BundleError::TooLarge);
}

#[test]
fn the_store_applies_a_bundle_and_saves_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut store, _) = super::common::open_in(tmp.path());
    let text = bundle::export(&dark_prefs(), &[]).unwrap();
    store.import_bundle(&text, &[]).unwrap();
    assert_eq!(store.get().general.language, "uk");
    store.flush().unwrap();
    assert!(super::common::read_config(tmp.path()).contains("language = \"uk\""));
    assert!(store.import_bundle("nope", &[]).is_err());
    assert_eq!(store.get().general.language, "uk");
}
