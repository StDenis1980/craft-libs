//! A settings bundle: all of an application's settings in one file the user can keep and restore
//! after a reinstall or on another computer.
//!
//! The file is JSON, so it is easy to read and to carry between machines:
//!
//! ```json
//! { "format": "craft-settings", "version": 1, "app": "photocraft", "schemaVersion": 2, "settings": { … } }
//! ```
//!
//! The application names the keys that must never leave the machine (`exclude`: dotted paths such
//! as `mail.password`). They are left out of an export and, on import, keep the value this
//! computer has. Secrets belong in the platform keychain, not in settings; this list is a second
//! guard for anything that slipped in. Import is forgiving, like loading `config.toml`: a bundle
//! from an older build goes through [`Settings::migrate`], a value that does not fit is reset to
//! its default and reported, and keys the bundle lacks keep their current value. A bundle from a
//! newer build, another application or a different format is refused and nothing changes.
//!
//! ```
//! use craft_settings::bundle;
//! use craft_settings::Settings;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
//! #[serde(default)]
//! struct Prefs { theme: String, token: String }
//!
//! impl Settings for Prefs {
//!     const APP_ID: &'static str = "demo";
//!     const SCHEMA_VERSION: u32 = 1;
//! }
//!
//! let mine = Prefs { theme: "dark".into(), token: "secret".into() };
//! let text = bundle::export(&mine, &["token"]).unwrap();
//! assert!(!text.contains("secret"));
//!
//! let other_computer = Prefs { theme: String::new(), token: "theirs".into() };
//! let (restored, _) = bundle::import(&other_computer, &text, &["token"]).unwrap();
//! assert_eq!(restored.theme, "dark");
//! assert_eq!(restored.token, "theirs");
//! ```

use std::fmt;

use serde_json::{Map, Value, json};

use crate::Settings;
use crate::document::{self, deserialize_sections, merge_into};
use crate::error::SectionError;
use crate::migrate::{self, Upgrade};

/// The `format` of a bundle.
pub const FORMAT: &str = "craft-settings";
/// The bundle version this crate writes and reads.
pub const VERSION: u64 = 1;
/// Largest bundle [`import`] reads, in bytes.
pub const MAX_BUNDLE_BYTES: usize = 4 << 20;
/// Deepest nesting [`import`] reads; deeper values are refused as a bad file.
const MAX_DEPTH: usize = 32;

/// Why a bundle was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BundleError {
    /// Not a JSON document of the expected shape.
    BadFile,
    /// A `format` other than `craft-settings`.
    WrongFormat,
    /// Written by another application.
    WrongApp {
        /// The application the bundle is for.
        file: String,
    },
    /// Written by a newer build of this application's settings (`schemaVersion`), or a newer bundle `version`.
    NewerVersion(u64),
    /// Over [`MAX_BUNDLE_BYTES`].
    TooLarge,
    /// An upgrade step of an older bundle failed.
    Migrate(String),
    /// The settings could not be written as a bundle.
    Serialize(String),
}

impl fmt::Display for BundleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadFile => f.write_str("not a settings file"),
            Self::WrongFormat => f.write_str("not a settings file of this suite"),
            Self::WrongApp { file } => write!(f, "settings of another application ({file})"),
            Self::NewerVersion(v) => write!(f, "settings from a newer version (format {v})"),
            Self::TooLarge => f.write_str("settings file too large"),
            Self::Migrate(e) => write!(f, "older settings could not be upgraded: {e}"),
            Self::Serialize(e) => write!(f, "settings could not be written: {e}"),
        }
    }
}

impl std::error::Error for BundleError {}

/// What an import changed besides the values themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// The `schemaVersion` of an older bundle that was upgraded.
    pub migrated_from: Option<u32>,
    /// Values that did not fit and were reset to their defaults.
    pub reset: Vec<SectionError>,
}

/// `value` as a bundle, without the `exclude`d keys.
pub fn export<T: Settings>(value: &T, exclude: &[&str]) -> Result<String, BundleError> {
    let mut doc = document::new_document(T::SCHEMA_VERSION);
    merge_into(&mut doc, value).map_err(|e| BundleError::Serialize(e.to_string()))?;
    let mut settings: Value = toml_edit::de::from_document(doc).map_err(|e| BundleError::Serialize(e.to_string()))?;
    if let Some(map) = settings.as_object_mut() {
        map.remove("schema_version");
        for path in exclude {
            remove_path(map, path);
        }
    }
    let bundle = json!({
        "format": FORMAT,
        "version": VERSION,
        "app": T::APP_ID,
        "schemaVersion": T::SCHEMA_VERSION,
        "settings": settings,
    });
    serde_json::to_string_pretty(&bundle).map_err(|e| BundleError::Serialize(e.to_string()))
}

/// The settings `text` describes laid over `current`. Keys the bundle lacks, and the `exclude`d
/// keys, keep their value in `current`.
pub fn import<T: Settings>(current: &T, text: &str, exclude: &[&str]) -> Result<(T, ImportReport), BundleError> {
    if text.len() > MAX_BUNDLE_BYTES {
        return Err(BundleError::TooLarge);
    }
    let root: Value = serde_json::from_str(text).map_err(|_| BundleError::BadFile)?;
    let Some(root) = root.as_object() else {
        return Err(BundleError::BadFile);
    };
    if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(BundleError::WrongFormat);
    }
    match root.get("version").and_then(Value::as_u64) {
        Some(VERSION) => {}
        Some(newer) if newer > VERSION => return Err(BundleError::NewerVersion(newer)),
        _ => return Err(BundleError::BadFile),
    }
    match root.get("app").and_then(Value::as_str) {
        Some(app) if app == T::APP_ID => {}
        Some(app) => return Err(BundleError::WrongApp { file: app.chars().take(64).collect() }),
        None => return Err(BundleError::BadFile),
    }
    let Some(Value::Object(settings)) = root.get("settings") else {
        return Err(BundleError::BadFile);
    };
    if depth(&Value::Object(settings.clone())) > MAX_DEPTH {
        return Err(BundleError::BadFile);
    }
    // A bundle without `schemaVersion` is taken as current, like a hand-written config.toml.
    let schema = root.get("schemaVersion").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());

    let mut settings = settings.clone();
    for path in exclude {
        remove_path(&mut settings, path);
    }
    let mut incoming = toml_edit::ser::to_document(&strip_nulls(Value::Object(settings))).map_err(|e| BundleError::Serialize(e.to_string()))?;
    document::expand_inline_tables(incoming.as_table_mut());
    if let Some(schema) = schema {
        document::set_schema_version(&mut incoming, schema);
    }
    let mut report = ImportReport::default();
    match migrate::upgrade::<T>(&mut incoming).map_err(|e| BundleError::Migrate(e.to_string()))? {
        Upgrade::Current => {}
        Upgrade::Migrated { from } => report.migrated_from = Some(from),
        Upgrade::Newer { file } => return Err(BundleError::NewerVersion(u64::from(file))),
    }

    // Lay the bundle over what this computer has, so a key the bundle lacks keeps its value.
    let mut doc = document::new_document(T::SCHEMA_VERSION);
    merge_into(&mut doc, current).map_err(|e| BundleError::Serialize(e.to_string()))?;
    overlay(doc.as_table_mut(), incoming.as_table());
    document::set_schema_version(&mut doc, T::SCHEMA_VERSION);
    let (value, reset) = deserialize_sections::<T>(&doc);
    report.reset = reset;
    Ok((value, report))
}

/// Copies `from` over `into`: tables merge key by key, any other value replaces.
fn overlay(into: &mut toml_edit::Table, from: &toml_edit::Table) {
    for (key, item) in from.iter() {
        if key == "schema_version" {
            continue;
        }
        match (into.get_mut(key), item.as_table()) {
            (Some(existing), Some(table)) if existing.is_table() => {
                if let Some(target) = existing.as_table_mut() {
                    overlay(target, table);
                }
            }
            _ => {
                into.insert(key, item.clone());
            }
        }
    }
}

fn remove_path(map: &mut Map<String, Value>, path: &str) {
    match path.split_once('.') {
        None => {
            map.remove(path);
        }
        Some((head, rest)) => {
            if let Some(Value::Object(child)) = map.get_mut(head) {
                remove_path(child, rest);
            }
        }
    }
}

/// TOML has no null: a null value is a key that is not there.
fn strip_nulls(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, strip_nulls(v))).collect()),
        Value::Array(items) => Value::Array(items.into_iter().filter(|v| !v.is_null()).map(strip_nulls).collect()),
        other => other,
    }
}

fn depth(value: &Value) -> usize {
    match value {
        Value::Object(map) => 1 + map.values().map(depth).max().unwrap_or(0),
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}
