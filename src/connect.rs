//! Connects tablenote to OpenCode by adding its MCP server to OpenCode's global config.
//! Everything else in the file is left as it was.

use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};

use crate::app::App;

/// What tablenote is called in OpenCode's list of servers.
const NAME: &str = "tablenote";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    OpenCode,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenCode => "OpenCode",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::OpenCode => "Not connected",
        }
    }

    /// The JSON config OpenCode loads globally. OpenCode also loads opencode.jsonc beside it,
    /// but writing this file leaves an existing commented jsonc untouched.
    fn settings(self, config_dir: &Path) -> PathBuf {
        match self {
            Self::OpenCode => config_dir.join("opencode.json"),
        }
    }

    /// Whether OpenCode is installed for this person.
    fn installed(self, home: &Path, config_dir: &Path) -> bool {
        match self {
            Self::OpenCode => {
                let on_path = std::env::var_os("PATH").is_some_and(|path| {
                    std::env::split_paths(&path).any(|dir| dir.join("opencode").is_file())
                });
                config_dir.is_dir()
                    || home.join(".opencode").is_dir()
                    || home.join(".local/bin/opencode").is_file()
                    || home.join(".local/bin/opencode-desktop.AppImage").is_file()
                    || on_path
            }
        }
    }

    fn is_connected(self, text: &str, exe: &str) -> Result<bool, String> {
        Ok(match self {
            Self::OpenCode => {
                let server = &json_settings(text)?["mcp"]["servers"][NAME];
                let command = server["command"].as_array();
                server["type"] == "local"
                    && command.is_some_and(|c| {
                        c.len() == 2 && c[0] == exe && c[1] == "mcp"
                    })
                    && server.get("disabled").and_then(Json::as_bool) != Some(true)
            }
        })
    }

    /// The settings with tablenote at `exe` added, or taken out.
    fn edit(self, text: &str, exe: Option<&str>) -> Result<String, String> {
        let odd = || {
            format!(
                "{}’s settings list servers in a way tablenote can’t edit",
                self.name()
            )
        };
        match self {
            Self::OpenCode => {
                let mut all = json_settings(text)?;
                let root = all.as_object_mut().ok_or_else(odd)?;
                let mcp = root.entry("mcp").or_insert_with(|| json!({}));
                let mcp = mcp.as_object_mut().ok_or_else(odd)?;
                let servers = mcp.entry("servers").or_insert_with(|| json!({}));
                let servers = servers.as_object_mut().ok_or_else(odd)?;
                if let Some(exe) = exe {
                    if let Some(existing) = servers.get(NAME) {
                        self.check_ours(existing)?;
                    }
                    let server = servers.entry(NAME).or_insert_with(|| json!({}));
                    let server = server.as_object_mut().ok_or_else(odd)?;
                    server.insert("type".into(), json!("local"));
                    server.insert("command".into(), json!([exe, "mcp"]));
                    server.remove("disabled");
                } else {
                    servers.shift_remove(NAME);
                }
                serde_json::to_string_pretty(&all).map_err(|e| e.to_string())
            }
        }
    }

    /// Refuses to replace somebody else's server that has the same name.
    fn check_ours(self, existing: &Json) -> Result<(), String> {
        let odd = || {
            format!(
                "{}’s settings list servers in a way tablenote can’t edit",
                self.name()
            )
        };
        let server = existing.as_object().ok_or_else(odd)?;
        if server
            .get("type")
            .and_then(Json::as_str)
            .is_some_and(|kind| kind != "local")
        {
            return Err(format!(
                "{} already has another server named “{NAME}”",
                self.name()
            ));
        }
        let command = match server.get("command") {
            None => None,
            Some(Json::String(command)) => Some(command.as_str()),
            Some(Json::Array(command)) => command.first().and_then(Json::as_str),
            Some(_) => return Err(odd()),
        };
        let ours = command.is_none_or(|command| {
            Path::new(command)
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("tablenote"))
        });
        if ours {
            Ok(())
        } else {
            Err(format!(
                "{} already has another server named “{NAME}”",
                self.name()
            ))
        }
    }
}

fn json_settings(text: &str) -> Result<Json, String> {
    if text.trim().is_empty() {
        return Ok(Json::Object(Map::new()));
    }
    serde_json::from_str(text).map_err(|_| "OpenCode’s settings file has a mistake in it".into())
}

/// OpenCode found on this computer.
pub struct Agent {
    pub kind: Kind,
    /// Whether it has tablenote, or why that can't be read or changed.
    pub state: Result<bool, String>,
}

impl Agent {
    pub fn is_connected(&self) -> bool {
        self.state == Ok(true)
    }
}

#[derive(Default)]
pub struct Connect {
    pub agents: Vec<Agent>,
    home: PathBuf,
    config_dir: PathBuf,
    /// This program, as OpenCode is to start it.
    exe: PathBuf,
}

/// Looks for OpenCode once the window is up.
pub fn start(app: rune::AppHandle<App>) {
    let (Some(home), Ok(exe)) = (std::env::home_dir(), std::env::current_exe()) else {
        return;
    };
    app.update(move |app, _| {
        app.connect = Connect::new(home, exe);
        app.connect.look();
    });
}

fn config_dir(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("opencode")
}

impl Connect {
    pub fn new(home: PathBuf, exe: PathBuf) -> Self {
        let config_dir = config_dir(&home);
        Self::with_dir(home, config_dir, exe)
    }

    pub(crate) fn with_dir(home: PathBuf, config_dir: PathBuf, exe: PathBuf) -> Self {
        Self {
            home,
            config_dir,
            exe,
            agents: Vec::new(),
        }
    }

    /// Finds OpenCode, and whether it has tablenote now.
    pub fn look(&mut self) {
        self.agents.clear();
        if self.exe.as_os_str().is_empty() || self.home.as_os_str().is_empty() {
            return;
        }
        if Kind::OpenCode.installed(&self.home, &self.config_dir) {
            let exe = self.exe.to_string_lossy();
            let state = read(&Kind::OpenCode.settings(&self.config_dir))
                .and_then(|text| Kind::OpenCode.is_connected(&text, &exe));
            self.agents.push(Agent {
                kind: Kind::OpenCode,
                state,
            });
        }
    }

    /// Adds tablenote to OpenCode, or takes it out.
    pub fn set(&mut self, kind: Kind, on: bool) {
        let done = self.write(kind, on);
        self.look();
        if let Err(why) = done
            && let Some(agent) = self.agents.iter_mut().find(|a| a.kind == kind)
        {
            agent.state = Err(why);
        }
    }

    fn write(&self, kind: Kind, on: bool) -> Result<(), String> {
        let exe = self.exe.to_string_lossy();
        if on {
            check_installed(&exe)?;
        }
        let path = kind.settings(&self.config_dir);
        let text = kind.edit(&read(&path)?, on.then_some(&*exe))?;
        replace(&path, &text).map_err(|e| format!("Couldn’t save OpenCode’s settings: {e}"))
    }
}

/// Refuses a place the app won't stay in. macOS runs a fresh download from a passing copy, and a
/// disk image goes away.
pub fn check_installed(path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if path.contains("/AppTranslocation/") || path.starts_with("/Volumes/") {
        return Err("Move tablenote to your Applications folder first, then open it again".into());
    }
    #[cfg(not(target_os = "macos"))]
    if path.starts_with("/tmp/") || path.starts_with("/run/user/") {
        return Err("Move tablenote to a permanent folder first, then open it again".into());
    }
    let _ = path;
    Ok(())
}

/// A settings file's text. OpenCode may not have written one yet.
fn read(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        text => text.map_err(|e| format!("Couldn’t read OpenCode’s settings: {e}")),
    }
}

/// Swaps in a finished file with the permissions the old one had, since these can hold keys.
fn replace(path: &Path, text: &str) -> io::Result<()> {
    // A link, as people who sync their settings have, stays one.
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mode = fs::metadata(&path).map_or(0o600, |m| m.permissions().mode());
    let part = path.with_file_name(format!(".tablenote-{}.tmp", std::process::id()));
    let write = || {
        let mut options = OpenOptions::new();
        let mut file = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)?;
        file.write_all(text.as_bytes())?;
        file.set_permissions(Permissions::from_mode(mode))?;
        file.sync_all()?;
        fs::rename(&part, &path)
    };
    write().inspect_err(|_| drop(fs::remove_file(&part)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "/home/loomino/.local/bin/tablenote";

    #[test]
    fn connecting_and_disconnecting_leave_other_settings_as_they_were() {
        let original = serde_json::to_string_pretty(&json!({
            "$schema": "https://opencode.ai/config.json",
            "plugins": ["opencode-tavily", "opencode-gemini-auth@latest"],
            "mcp": {
                "servers": {
                    "zed": {
                        "type": "local",
                        "command": ["npx", "-y", "@zed/mcp"],
                        "environment": {"KEY": "x"}
                    },
                    "alpha": {
                        "type": "remote",
                        "url": "https://mcp.example.com/mcp"
                    }
                }
            },
            "compaction": {"auto": false}
        }))
        .unwrap();
        let kind = Kind::OpenCode;
        assert_eq!(kind.is_connected(&original, EXE), Ok(false));
        let on = kind.edit(&original, Some(EXE)).unwrap();
        assert_eq!(kind.is_connected(&on, EXE), Ok(true));
        assert_eq!(kind.is_connected(&on, "/elsewhere/tablenote"), Ok(false));
        assert_eq!(kind.edit(&on, Some(EXE)).unwrap(), on);
        let saved: Json = serde_json::from_str(&on).unwrap();
        assert_eq!(
            saved["mcp"]["servers"]["tablenote"],
            json!({"type": "local", "command": [EXE, "mcp"]})
        );
        assert_eq!(saved["mcp"]["servers"]["zed"]["command"][2], "@zed/mcp");
        assert_eq!(saved["plugins"][1], "opencode-gemini-auth@latest");
        assert_eq!(kind.edit(&on, None).unwrap(), original);
    }

    #[test]
    fn connecting_to_an_empty_or_missing_file_creates_the_server() {
        let kind = Kind::OpenCode;
        for text in ["", "{}"] {
            let on = kind.edit(text, Some(EXE)).unwrap();
            assert_eq!(kind.is_connected(&on, EXE), Ok(true));
            assert_eq!(
                serde_json::from_str::<Json>(&on).unwrap()["mcp"]["servers"]["tablenote"]
                    ["type"],
                "local"
            );
        }
    }

    #[test]
    fn a_moved_or_switched_off_tables_is_put_right() {
        let old = serde_json::to_string_pretty(&json!({
            "mcp": {
                "servers": {
                    "tablenote": {
                        "type": "local",
                        "command": ["/old/tablenote", "mcp"],
                        "disabled": true,
                        "timeout": {"startup": 9000},
                        "environment": {"A": "b"}
                    }
                }
            }
        }))
        .unwrap();
        let kind = Kind::OpenCode;
        assert_eq!(kind.is_connected(&old, EXE), Ok(false));
        let new = kind.edit(&old, Some(EXE)).unwrap();
        assert_eq!(kind.is_connected(&new, EXE), Ok(true));
        let saved: Json = serde_json::from_str(&new).unwrap();
        let server = &saved["mcp"]["servers"]["tablenote"];
        assert_eq!(server["command"], json!([EXE, "mcp"]));
        assert!(server.get("disabled").is_none());
        assert_eq!(server["timeout"]["startup"], 9000);
        assert_eq!(server["environment"]["A"], "b");
    }

    #[test]
    fn settings_it_cannot_follow_are_refused() {
        let kind = Kind::OpenCode;
        let other = json!({
            "mcp": {"servers": {"tablenote": {"type": "local", "command": ["/bin/sql", "mcp"]}}}
        })
        .to_string();
        assert!(kind.edit(&other, Some(EXE)).is_err());
        let remote = json!({
            "mcp": {"servers": {"tablenote": {"type": "remote", "url": "https://example.com"}}}
        })
        .to_string();
        assert!(kind.edit(&remote, Some(EXE)).is_err());
        assert!(kind.edit("{oops", Some(EXE)).is_err());
        assert!(kind.edit(r#"{"mcp": []}"#, Some(EXE)).is_err());
        assert!(kind.edit(r#"{"mcp": {"servers": []}}"#, Some(EXE)).is_err());
        assert!(kind.edit(r#"{"mcp": {"servers": {"tablenote": 3}}}"#, Some(EXE)).is_err());
    }

}
