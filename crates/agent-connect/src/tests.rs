use super::*;

fn spec() -> ServerSpec {
    ServerSpec {
        name: "tinta-texto".into(),
        command: PathBuf::from("/opt/tinta/wordcraft-cli"),
        args: vec!["mcp".into(), "--automation-read-root".into(), "/home/a b/Agents".into()],
    }
}

#[test]
fn keeps_the_persons_other_settings_and_servers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    fs::write(&path, r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#).unwrap();
    let plan = plan(&path, &spec()).unwrap();
    assert_eq!(plan.change, Change::Add);
    plan.apply().unwrap();
    let now: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(now["theme"], "dark");
    assert_eq!(now["mcpServers"]["other"]["command"], "x");
    assert_eq!(now["mcpServers"]["tinta-texto"], spec().entry());
}

#[test]
fn saves_the_first_copy_once_and_connecting_twice_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    let original = r#"{"mcpServers":{}}"#;
    fs::write(&path, original).unwrap();
    let backup = plan(&path, &spec()).unwrap().apply().unwrap().unwrap();
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
    let again = plan(&path, &spec()).unwrap();
    assert_eq!(again.change, Change::Unchanged);
    assert!(again.apply().unwrap().is_none());
}

#[test]
fn a_changed_entry_is_reported_as_a_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    fs::write(&path, r#"{"mcpServers":{"tinta-texto":{"command":"old"}}}"#).unwrap();
    assert!(matches!(plan(&path, &spec()).unwrap().change, Change::Replace { .. }));
}

#[test]
fn a_broken_file_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    fs::write(&path, "{ not json").unwrap();
    assert!(matches!(plan(&path, &spec()), Err(Error::Unreadable(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
}

#[test]
fn a_file_edited_after_the_plan_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    fs::write(&path, "{}").unwrap();
    let plan = plan(&path, &spec()).unwrap();
    fs::write(&path, r#"{"new":1}"#).unwrap();
    assert!(matches!(plan.apply(), Err(Error::Changed)));
    assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"new":1}"#);
}

#[test]
fn a_missing_file_and_folder_are_created() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Claude").join("c.json");
    assert!(plan(&path, &spec()).unwrap().apply().unwrap().is_none());
    assert!(path.is_file());
}

#[test]
fn disconnect_removes_only_our_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    fs::write(&path, r#"{"mcpServers":{"tinta-texto":{"command":"a"},"other":{"command":"b"}}}"#).unwrap();
    assert!(disconnect(&path, "tinta-texto").unwrap());
    let now: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert!(now["mcpServers"].get("tinta-texto").is_none());
    assert!(now["mcpServers"].get("other").is_some());
    assert!(!disconnect(&path, "tinta-texto").unwrap());
}

#[test]
fn settings_files_sit_where_each_system_keeps_them() {
    let env = |os| Env { os, home: "/h".into(), app_data: Some("/h/AppData/Roaming".into()), local_app_data: None, xdg_config: None };
    assert!(config_path(Client::ClaudeDesktop, &env(Os::Windows)).starts_with("/h/AppData/Roaming/Claude"));
    assert!(config_path(Client::ClaudeDesktop, &env(Os::MacOs)).starts_with("/h/Library/Application Support/Claude"));
    assert!(config_path(Client::ClaudeDesktop, &env(Os::Linux)).starts_with("/h/.config/Claude"));
}

#[test]
fn shell_commands_quote_what_needs_it() {
    let unix = spec().claude_code_command(Os::Linux);
    assert!(unix.contains("'/home/a b/Agents'"));
    let win = spec().claude_code_command(Os::Windows);
    assert!(win.contains("\"/home/a b/Agents\""));
}

#[cfg(unix)]
#[test]
fn permissions_and_links_are_kept() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.json");
    let link = dir.path().join("link.json");
    fs::write(&real, "{}").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&real, &link).unwrap();
    let backup = plan(&link, &spec()).unwrap().apply().unwrap().unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert!(fs::read_to_string(&real).unwrap().contains("tinta-texto"));
    assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(backup).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn store_build_of_claude_on_windows_is_found_where_it_keeps_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("Local").join("Claude-Data").join("Claude_abc");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("claude_desktop_config.json"), "{}").unwrap();
    let env = Env {
        os: Os::Windows,
        home: dir.path().into(),
        app_data: Some(dir.path().join("Roaming")),
        local_app_data: Some(dir.path().join("Local")),
        xdg_config: None,
    };
    assert_eq!(config_path(Client::ClaudeDesktop, &env), package.join("claude_desktop_config.json"));
    assert!(is_installed(Client::ClaudeDesktop, &env));
}
