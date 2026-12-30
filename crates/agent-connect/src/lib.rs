//! Connect an AI assistant to a Craft app without the command line.
//!
//! An assistant that speaks the Model Context Protocol (Claude Desktop, Grok Build, ...) starts an
//! app's MCP server from an entry in its own settings file. This crate finds that file, builds
//! the entry, shows what would change ([`Plan`]), saves a copy of the file and writes the entry
//! ([`Plan::apply`]). Nothing is written by [`plan`]; the caller shows the plan and asks first.
//!
//! The crate has no UI and no network. Paths come from an [`Env`], so tests and callers on any
//! platform say where the home and settings folders are.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// An assistant the crate knows how to configure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Client {
    /// The Claude desktop app (`claude_desktop_config.json`).
    ClaudeDesktop,
    /// Grok Build, which was called Cursor until December 2026 (still `~/.cursor/mcp.json`).
    Cursor,
}

impl Client {
    /// Every client, in the order a wizard lists them.
    pub const ALL: [Client; 2] = [Client::ClaudeDesktop, Client::Cursor];

    /// The name people know it by (English; callers translate it).
    pub fn name(self) -> &'static str {
        match self {
            Client::ClaudeDesktop => "Claude",
            Client::Cursor => "Grok Build",
        }
    }
}

/// The operating system, as far as settings locations go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    /// The system this build runs on (BSDs count as Linux).
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        }
    }
}

/// Where the user's folders are. [`Env::from_process`] reads them from the environment.
#[derive(Clone, Debug)]
pub struct Env {
    pub os: Os,
    pub home: PathBuf,
    /// Windows `%APPDATA%`; `None` elsewhere.
    pub app_data: Option<PathBuf>,
    /// Windows `%LOCALAPPDATA%`; `None` elsewhere. The Microsoft Store build of Claude keeps its
    /// settings below it.
    pub local_app_data: Option<PathBuf>,
    /// Linux `$XDG_CONFIG_HOME`, when set.
    pub xdg_config: Option<PathBuf>,
}

impl Env {
    /// Reads the home and settings folders of the running process; `None` without a home folder.
    pub fn from_process() -> Option<Env> {
        let os = Os::current();
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = if os == Os::Windows { var("USERPROFILE").or_else(|| var("HOME")) } else { var("HOME") }?;
        Some(Env { os, home, app_data: var("APPDATA"), local_app_data: var("LOCALAPPDATA"), xdg_config: var("XDG_CONFIG_HOME") })
    }
}

/// Where `client`'s settings file may be, most likely first. Claude from the Microsoft Store
/// keeps it in `%LOCALAPPDATA%\\Claude-Data\\<package>\\`, not in `%APPDATA%\\Claude`, which
/// is empty there; the folders of every such package are listed.
pub fn config_candidates(client: Client, env: &Env) -> Vec<PathBuf> {
    match client {
        Client::Cursor => vec![env.home.join(".cursor").join("mcp.json")],
        Client::ClaudeDesktop => {
            let mut found = Vec::new();
            let file = "claude_desktop_config.json";
            if env.os == Os::Windows {
                let local = env.local_app_data.clone().unwrap_or_else(|| env.home.join("AppData").join("Local"));
                if let Ok(entries) = fs::read_dir(local.join("Claude-Data")) {
                    let mut packages: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                    packages.sort();
                    found.extend(packages.into_iter().map(|p| p.join(file)));
                }
            }
            let folder = match env.os {
                Os::Windows => env.app_data.clone().unwrap_or_else(|| env.home.join("AppData").join("Roaming")),
                Os::MacOs => env.home.join("Library").join("Application Support"),
                Os::Linux => env.xdg_config.clone().unwrap_or_else(|| env.home.join(".config")),
            };
            found.push(folder.join("Claude").join(file));
            found
        }
    }
}

/// The settings file of `client`: the first candidate that exists, else the first candidate
/// whose folder exists, else the last (the classic location), which a write would create.
pub fn config_path(client: Client, env: &Env) -> PathBuf {
    let all = config_candidates(client, env);
    all.iter().find(|p| p.is_file()).or_else(|| all.iter().find(|p| p.parent().is_some_and(Path::is_dir))).or(all.last()).cloned().unwrap_or_default()
}

/// Whether `client` looks installed: its settings folder exists (the file may not yet).
pub fn is_installed(client: Client, env: &Env) -> bool {
    config_candidates(client, env).iter().any(|p| p.parent().is_some_and(Path::is_dir))
}

/// The MCP server an app offers: what the assistant runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerSpec {
    /// The entry name in the assistant's settings, such as `tinta-texto`.
    pub name: String,
    /// The app's CLI, by absolute path.
    pub command: PathBuf,
    /// Its arguments, such as `mcp` and the two folder flags.
    pub args: Vec<String>,
}

impl ServerSpec {
    /// The JSON the assistant's settings hold for this server.
    pub fn entry(&self) -> Value {
        let mut map = Map::new();
        map.insert("command".into(), Value::String(self.command.to_string_lossy().into_owned()));
        map.insert("args".into(), Value::Array(self.args.iter().cloned().map(Value::String).collect()));
        Value::Object(map)
    }

    /// A settings snippet to copy when the file can't be written: `{"mcpServers": {name: entry}}`.
    pub fn snippet(&self) -> String {
        let mut servers = Map::new();
        servers.insert(self.name.clone(), self.entry());
        let mut root = Map::new();
        root.insert("mcpServers".into(), Value::Object(servers));
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
    }

    /// The `claude mcp add` command for Claude Code, quoted for the platform's shell.
    pub fn claude_code_command(&self, os: Os) -> String {
        let mut parts = vec!["claude".to_string(), "mcp".into(), "add".into(), self.name.clone(), "--".into()];
        parts.push(self.command.to_string_lossy().into_owned());
        parts.extend(self.args.iter().cloned());
        parts.iter().map(|p| quote(p, os)).collect::<Vec<_>>().join(" ")
    }
}

fn quote(word: &str, os: Os) -> String {
    let plain = !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:\\=@+,".contains(c));
    if plain {
        return word.to_string();
    }
    if os == Os::Windows { format!("\"{}\"", word.replace('"', "\\\"")) } else { format!("'{}'", word.replace('\'', "'\\''")) }
}

/// Why a plan or write failed.
#[derive(Debug)]
pub enum Error {
    /// The settings file is not valid JSON (or not an object); nothing was changed.
    Unreadable(String),
    /// The file changed after the plan was made; make the plan again.
    Changed,
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreadable(why) => write!(f, "the settings file can't be read: {why}"),
            Error::Changed => f.write_str("the settings file changed while you looked at it"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// What connecting would do to an assistant's settings file.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The entry is not there: it will be added.
    Add,
    /// An entry of that name exists with other content: it will be replaced.
    Replace { old: Value },
    /// The same entry is already there: nothing to write.
    Unchanged,
}

/// A checked, not yet applied, change to one settings file.
#[derive(Clone, Debug)]
pub struct Plan {
    pub path: PathBuf,
    pub server: ServerSpec,
    pub change: Change,
    /// The file's text when planned, `None` when the file does not exist.
    before: Option<String>,
    /// The text that will be written.
    after: String,
}

impl Plan {
    /// The new text of the file, for a preview.
    pub fn new_text(&self) -> &str {
        &self.after
    }

    /// Writes the change. The file's old text is first saved beside it as `<name>.tinta-backup`
    /// (once: an older copy is not overwritten, so the first copy is always the person's own),
    /// then the new text replaces it in one step. Fails with [`Error::Changed`] when the file is
    /// no longer what was planned. Returns the backup's path, if one was made.
    pub fn apply(&self) -> Result<Option<PathBuf>, Error> {
        if self.change == Change::Unchanged {
            return Ok(None);
        }
        write_safely(&self.path, self.before.as_deref(), &self.after)
    }
}

/// Replaces the file at `path`, which must still hold `before` (`None`: not there yet), with
/// `after`. The old text is first saved beside it as `<name>.tinta-backup` (once: an older copy is
/// never overwritten, so the first copy is always the person's own), with the file's permissions.
/// The new text goes to a temporary file in the same folder, is flushed to disk, and replaces the
/// file in one step, with the old file's permissions. A link is followed, so the file it points
/// to is the one that changes. Returns the backup's path, if one was made.
fn write_safely(path: &Path, before: Option<&str>, after: &str) -> Result<Option<PathBuf>, Error> {
    use std::io::Write as _;
    let path = match fs::canonicalize(path) {
        Ok(real) => real,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(e) => return Err(e.into()),
    };
    if read_optional(&path)?.as_deref() != before {
        return Err(Error::Changed);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let permissions = fs::metadata(&path).ok().map(|m| m.permissions());
    let mut backup = None;
    if let Some(text) = before {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".tinta-backup");
        let copy = path.with_file_name(name);
        if !copy.exists() {
            fs::write(&copy, text)?;
            if let Some(p) = &permissions {
                fs::set_permissions(&copy, p.clone())?;
            }
            backup = Some(copy);
        }
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tinta-new");
    let tmp = path.with_file_name(tmp_name);
    let written = (|| -> io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(after.as_bytes())?;
        file.sync_all()?;
        if let Some(p) = &permissions {
            fs::set_permissions(&tmp, p.clone())?;
        }
        fs::rename(&tmp, &path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(backup)
}

fn read_optional(path: &Path) -> Result<Option<String>, Error> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Reads `path` and works out what adding `server` would change. Writes nothing. A missing or
/// empty file counts as `{}`; a file that is not a JSON object is [`Error::Unreadable`], and is
/// never replaced.
pub fn plan(path: &Path, server: &ServerSpec) -> Result<Plan, Error> {
    let before = read_optional(path)?;
    let mut root = match before.as_deref().map(str::trim) {
        None | Some("") => Value::Object(Map::new()),
        Some(text) => serde_json::from_str::<Value>(text).map_err(|e| Error::Unreadable(e.to_string()))?,
    };
    let Value::Object(top) = &mut root else {
        return Err(Error::Unreadable("it is not a JSON object".into()));
    };
    let servers = top.entry("mcpServers").or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(servers) = servers else {
        return Err(Error::Unreadable("\"mcpServers\" is not an object".into()));
    };
    let entry = server.entry();
    let change = match servers.get(&server.name) {
        None => Change::Add,
        Some(old) if *old == entry => Change::Unchanged,
        Some(old) => Change::Replace { old: old.clone() },
    };
    servers.insert(server.name.clone(), entry);
    let after = if change == Change::Unchanged {
        before.clone().unwrap_or_default()
    } else {
        let mut text = serde_json::to_string_pretty(&root).map_err(|e| Error::Unreadable(e.to_string()))?;
        text.push('\n');
        text
    };
    Ok(Plan { path: path.to_path_buf(), server: server.clone(), change, before, after })
}

/// Removes the entry `name`; other entries and keys stay. `Ok(false)` when it was not there.
/// The file is saved as a copy first, as in [`Plan::apply`].
pub fn disconnect(path: &Path, name: &str) -> Result<bool, Error> {
    let Some(text) = read_optional(path)? else { return Ok(false) };
    let mut root: Value = serde_json::from_str(&text).map_err(|e| Error::Unreadable(e.to_string()))?;
    let removed = root.get_mut("mcpServers").and_then(Value::as_object_mut).is_some_and(|servers| servers.remove(name).is_some());
    if !removed {
        return Ok(false);
    }
    let mut out = serde_json::to_string_pretty(&root).map_err(|e| Error::Unreadable(e.to_string()))?;
    out.push('\n');
    write_safely(path, Some(&text), &out)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
