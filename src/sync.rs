//! Keeps each table in step with its directory: the local default, or one of any number of
//! folders such as Dropbox or iCloud Drive carries between computers. Each table is one file in
//! the folder it belongs to.
//!
//! The app always works from its own copy, so it opens at once and works offline. A thread
//! compares that copy with the folder and with what the two last agreed on, which tells an edit
//! here from an edit there. A table changed on both sides is kept twice.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use rune::{AppHandle, PopupItem, PopupMenu, Tx};
use serde::Deserialize;

use crate::app::App;
use crate::store::{self, Saved};

const EXT: &str = "table";
/// How often the folder is checked for changes from elsewhere.
const TICK: Duration = Duration::from_secs(2);
/// How long a changed folder must hold still before it's read, so half-copied files aren't.
const SETTLE: Duration = Duration::from_millis(700);
/// How long quitting waits for the last edits to reach local folders. Remote directories
/// sync on the next launch instead of blocking the close.
const FLUSH: Duration = Duration::from_millis(120);
/// How often an rclone remote directory is checked for changes.
const REMOTE_TICK: Duration = Duration::from_secs(15);
/// rclone directory paths in prefs and table assignments start with this.
const RCLONE_PREFIX: &str = "rclone:";

/// What each table held, as a hash, when this Mac and the folder last agreed.
pub type Synced = BTreeMap<String, u64>;

/// One folder the app keeps some tables in step with.
pub struct Folder {
    pub path: PathBuf,
    pub synced: Synced,
    /// Why the folder can't be used right now.
    pub trouble: Option<String>,
}

/// The app's side of the connections. The local default directories are always available as
/// `None`; these are the folders chosen by the person.
#[derive(Default)]
pub struct Link {
    pub folders: Vec<Folder>,
    /// Where new tables go, `None` for the local default.
    pub active: Option<PathBuf>,
    /// Why a folder could not be added or opened.
    pub notice: Option<String>,
    /// Quitting already flushed what it will wait for.
    left: bool,
    worker: Option<Sender<Msg>>,
    #[cfg(test)]
    test_inbox: Option<Receiver<Msg>>,
}

impl Link {
    /// A worker that never answers, as when rclone is busy on a remote. Tests only.
    #[cfg(test)]
    pub(crate) fn stall_worker(&mut self) {
        let (send, inbox) = channel();
        self.worker = Some(send);
        self.test_inbox = Some(inbox);
    }
}

enum Msg {
    /// The tables as saved, after any change to them: one snapshot per folder.
    Saved(Vec<Snapshot>),
    /// Add this folder, or a new one inside it.
    Choose(PathBuf),
    /// Add an rclone remote, with its tables in `Tables` unless its root already has tables.
    ChooseRclone(String),
    /// Write what can be written now.
    Flush(Sender<()>),
}

#[derive(Clone)]
pub struct Snapshot {
    pub dir: PathBuf,
    synced: Synced,
    tables: BTreeMap<String, String>,
}

/// What a round of comparing asks of the app.
pub struct Work {
    dir: PathBuf,
    synced: Synced,
    changes: Vec<Change>,
    trouble: Option<String>,
}

struct Change {
    id: String,
    /// What the app had when compared. If that has moved on, the change waits for another round.
    had: Option<String>,
    to: To,
}

enum To {
    Take(Saved),
    /// Take the folder's version, and keep this Mac's as a second table.
    KeepBoth(Saved),
    Remove,
}

type Stamp = (String, u64);

/// The worker's side: what it has seen in the folder.
#[derive(Default)]
pub struct Syncer {
    seen: BTreeMap<String, Stamp>,
    /// Files as last read, with the stamp they had. `None` for one that can't be read.
    files: BTreeMap<String, (Stamp, Option<Saved>)>,
    synced: Synced,
    trouble: Option<String>,
    /// When a remote directory was last checked.
    last_remote: Option<Instant>,
    /// There is more to do without waiting for a change.
    pub again: bool,
}

impl Syncer {
    pub fn new(synced: Synced) -> Self {
        Self {
            synced,
            again: true,
            ..Self::default()
        }
    }

    /// Compares the folder with the app's tables, and writes what changed here. Returns what the
    /// app has to do, if anything. `now` skips waiting for a changed folder to hold still.
    pub fn round(&mut self, snap: &Snapshot, now: bool) -> Option<Work> {
        let force = now || self.again;
        self.again = false;
        let before = (self.synced.clone(), self.trouble.clone());
        let changes = match self.compare(snap, now, force) {
            Ok(changes) => changes,
            Err(e) => {
                self.trouble = Some(explain(&e));
                Vec::new()
            }
        };
        let changed = !changes.is_empty() || before != (self.synced.clone(), self.trouble.clone());
        changed.then(|| Work {
            dir: snap.dir.clone(),
            synced: self.synced.clone(),
            changes,
            trouble: self.trouble.clone(),
        })
    }

    fn compare(&mut self, snap: &Snapshot, now: bool, force: bool) -> io::Result<Vec<Change>> {
        let remote = rclone_spec(&snap.dir).is_some();
        if remote && !force
            && self
                .last_remote
                .is_some_and(|at| at.elapsed() < REMOTE_TICK)
        {
            return Ok(Vec::new());
        }
        if remote {
            self.last_remote = Some(Instant::now());
        }
        let found = target_scan(&snap.dir)?;
        if found != self.seen {
            self.seen = found;
            if !now {
                self.again = true;
                return Ok(Vec::new());
            }
        }
        if self.adopt_strays(&snap.dir)? {
            self.again = true;
            return Ok(Vec::new());
        }
        self.read(&snap.dir);
        self.trouble = None;
        if self.files.values().any(|(_, f)| f.is_none()) {
            self.trouble = Some("Some tables can’t be read yet".into());
        }
        if self.files.is_empty() {
            // The app never leaves a folder empty, so this one was reset or swapped. Fill it
            // again instead of taking every table to be deleted.
            self.synced.clear();
        }

        let mut changes = Vec::new();
        let mut gone = Vec::new();
        let ids: BTreeSet<&String> = (snap.tables.keys())
            .chain(self.files.keys())
            .chain(self.synced.keys())
            .collect();
        for id in ids.into_iter().cloned().collect::<Vec<_>>() {
            let there = match self.files.get(&id) {
                Some((_, None)) => continue,
                Some((_, Some(saved))) => Some(saved.clone()),
                None => None,
            };
            let had = snap.tables.get(&id).cloned();
            let here = had.as_deref().and_then(Saved::parse);
            if had.is_some() && here.is_none() {
                continue;
            }
            let (a, b) = (here.as_ref().map(hash), there.as_ref().map(hash));
            let base = self.synced.get(&id).copied();
            if a == b {
                match a {
                    Some(h) => self.synced.insert(id, h),
                    None => self.synced.remove(&id),
                };
                continue;
            }
            // Something changed on one side is newer than something deleted on the other.
            let ours = b == base || (b.is_none() && a != base);
            let theirs = a == base || (a.is_none() && b != base);
            match (here, there) {
                (Some(_), _) if ours => self.write(&snap.dir, &id, had.as_deref(), a)?,
                (None, _) if ours => gone.push(id),
                (_, Some(there)) if theirs => changes.push(Change {
                    id,
                    had,
                    to: To::Take(there),
                }),
                (_, None) => changes.push(Change {
                    id,
                    had,
                    to: To::Remove,
                }),
                (_, Some(there)) => changes.push(Change {
                    id,
                    had,
                    to: To::KeepBoth(there),
                }),
            }
        }
        // After the writes, so the folder is never empty in between.
        for id in gone {
            if self.unchanged(&snap.dir, &id) {
                target_remove(&snap.dir, &name(&id))?;
                self.seen.remove(&name(&id));
                self.files.remove(&id);
                self.synced.remove(&id);
            }
        }
        Ok(changes)
    }

    /// The app made these changes, so both sides now agree on them.
    pub fn accepted(&mut self, work: &[(String, Option<u64>)]) {
        for (id, hash) in work {
            match hash {
                Some(h) => self.synced.insert(id.clone(), *h),
                None => self.synced.remove(id),
            };
        }
    }

    /// Reads the files whose stamps moved.
    fn read(&mut self, dir: &Path) {
        let mut files = BTreeMap::new();
        for (name, stamp) in &self.seen {
            // A file iCloud has yet to download, as macOS 13 shows it.
            if let Some(id) = name.strip_prefix('.') {
                let id = id.split('.').next().unwrap_or_default();
                files.insert(id.to_string(), (stamp.clone(), None));
                continue;
            }
            let id = stem(name);
            let kept = self.files.remove(id);
            let entry = kept
                .filter(|(s, f)| s == stamp && f.is_some())
                .unwrap_or_else(|| {
                    let text = target_read(dir, name).ok();
                    (stamp.clone(), text.as_deref().and_then(Saved::parse))
                });
            files.insert(id.to_string(), entry);
        }
        self.files = files;
    }

    /// Gives files that aren't named for an id, such as `budget (conflicted copy).table`, a table
    /// of their own. Every Mac picks the same name, so they don't each make one.
    fn adopt_strays(&mut self, dir: &Path) -> io::Result<bool> {
        let mut any = false;
        for filename in self.seen.keys().filter(|n| !n.starts_with('.')) {
            let was = stem(filename);
            let id = tidy_id(was);
            if id == was || id.is_empty() {
                continue;
            }
            let Some(mut saved) = target_read(dir, filename).ok().and_then(|t| Saved::parse(&t))
            else {
                continue;
            };
            let to = name(&id);
            if target_stamp(dir, &to).is_err() {
                saved.title = copy_title(&saved.title);
                target_write(dir, &to, saved.json().as_bytes())?;
            }
            target_remove(dir, filename)?;
            any = true;
        }
        Ok(any)
    }

    /// Whether a file is still as it was when compared.
    fn unchanged(&mut self, dir: &Path, id: &str) -> bool {
        let same = target_stamp(dir, &name(id)).ok().as_ref() == self.seen.get(&name(id));
        self.again |= !same;
        same
    }

    fn write(
        &mut self,
        dir: &Path,
        id: &str,
        json: Option<&str>,
        hash: Option<u64>,
    ) -> io::Result<()> {
        let (Some(json), Some(hash)) = (json, hash) else {
            return Ok(());
        };
        if !self.unchanged(dir, id) {
            return Ok(());
        }
        let filename = name(id);
        target_write(dir, &filename, json.as_bytes())?;
        let stamp = target_stamp(dir, &filename)?;
        self.seen.insert(filename, stamp.clone());
        self.files.insert(id.into(), (stamp, Saved::parse(json)));
        self.synced.insert(id.into(), hash);
        Ok(())
    }
}

fn name(id: &str) -> String {
    format!("{id}.{EXT}")
}

fn stem(name: &str) -> &str {
    name.strip_suffix(&format!(".{EXT}")).unwrap_or(name)
}

/// Swaps in a finished file, so nothing ever sees half of one.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let part = path.with_file_name(format!(".tablenote-{}.tmp", std::process::id()));
    std::fs::write(&part, bytes)
        .and_then(|()| std::fs::rename(&part, path))
        .inspect_err(|_| drop(std::fs::remove_file(&part)))
}

#[cfg(test)]
fn file(dir: &Path, id: &str) -> PathBuf {
    dir.join(name(id))
}

fn stamp(path: &Path) -> io::Result<Stamp> {
    let meta = std::fs::metadata(path)?;
    Ok((format!("{:?}", meta.modified().ok()), meta.len()))
}

/// Whether a file name is a table file (or an iCloud placeholder for one).
fn is_table_name(name: &str) -> bool {
    match name.strip_prefix('.') {
        Some(rest) => rest.ends_with(&format!(".{EXT}.icloud")),
        None => name.ends_with(&format!(".{EXT}")),
    }
}

/// The table files in a local folder.
fn scan(dir: &Path) -> io::Result<BTreeMap<String, Stamp>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_table_name(&name) && let Ok(stamp) = stamp(&entry.path()) {
            found.insert(name, stamp);
        }
    }
    Ok(found)
}

/// The rclone remote spec (`remote:path`) a directory stands for, if it is remote.
fn rclone_spec(dir: &Path) -> Option<String> {
    dir.to_str()
        .and_then(|s| s.strip_prefix(RCLONE_PREFIX))
        .map(str::to_string)
}

fn rclone_dir(spec: &str) -> PathBuf {
    PathBuf::from(format!("{RCLONE_PREFIX}{spec}"))
}

/// The path of file `name` inside a remote directory spec.
fn rclone_file(spec: &str, name: &str) -> String {
    let base = spec.trim_end_matches('/');
    if base.ends_with(':') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

/// Names an rclone remote directory for the directory list.
fn rclone_label(spec: &str) -> String {
    let (remote, path) = spec.split_once(':').unwrap_or((spec, ""));
    let path = path.trim_matches('/');
    if path.is_empty() || path.eq_ignore_ascii_case("Tables") {
        remote.to_string()
    } else if let Some(parent) = path.strip_suffix("/Tables") {
        format!("{remote}:{parent}")
    } else {
        format!("{remote}:{path}")
    }
}

/// The configured rclone remote names, such as `gdrive` from `gdrive:`.
fn rclone_remotes() -> Vec<String> {
    let Ok(output) = rclone_command().arg("listremotes").output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().strip_suffix(':'))
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
static TEST_RCLONE_CONFIG: std::sync::Mutex<Option<PathBuf>> =
    std::sync::Mutex::new(None);

fn rclone_command() -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new("rclone");
    #[cfg(test)]
    if let Ok(config) = TEST_RCLONE_CONFIG.lock()
        && let Some(path) = config.as_ref()
    {
        cmd.arg("--config").arg(path);
    }
    cmd
}

fn rclone_output(args: &[&str]) -> io::Result<Output> {
    let output = rclone_command()
        .args(args)
        .output()
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                io::Error::other("Rclone is not installed")
            } else {
                e
            }
        })?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(rclone_failure(&output))
    }
}

fn rclone_failure(output: &Output) -> io::Error {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("rclone failed")
        .trim();
    let detail = if detail.chars().count() > 120 {
        format!("{}…", detail.chars().take(119).collect::<String>())
    } else {
        detail.to_string()
    };
    let lower = stderr.to_lowercase();
    let kind = if lower.contains("not found")
        || lower.contains("doesn't exist")
        || lower.contains("does not exist")
        || lower.contains("no such file")
    {
        io::ErrorKind::NotFound
    } else if lower.contains("permission") || lower.contains("forbidden") {
        io::ErrorKind::PermissionDenied
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, format!("Rclone: {detail}"))
}

#[derive(Deserialize)]
struct RcloneEntry {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Size", default)]
    size: u64,
    #[serde(rename = "ModTime", default)]
    mod_time: String,
    #[serde(rename = "IsDir", default)]
    is_dir: bool,
}

fn rclone_entry_stamp(entry: &RcloneEntry) -> Stamp {
    (entry.mod_time.clone(), entry.size)
}

fn rclone_list(spec: &str) -> io::Result<Vec<RcloneEntry>> {
    let out = rclone_output(&["lsjson", "--max-depth", "1", "--files-only", spec])?;
    serde_json::from_slice(&out.stdout)
        .map_err(|e| io::Error::other(format!("Rclone: unreadable listing: {e}")))
}

fn rclone_stat(spec: &str) -> io::Result<Stamp> {
    let out = rclone_output(&["lsjson", "--stat", spec])?;
    let entry: RcloneEntry = serde_json::from_slice(&out.stdout)
        .map_err(|e| io::Error::other(format!("Rclone: unreadable file details: {e}")))?;
    Ok(rclone_entry_stamp(&entry))
}

fn rclone_upload_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "tablenote-rclone-{}-{n}.tmp",
        std::process::id()
    ))
}

/// Reads, writes and lists a directory, whether local or an rclone remote.
fn target_scan(dir: &Path) -> io::Result<BTreeMap<String, Stamp>> {
    let Some(spec) = rclone_spec(dir) else {
        return scan(dir);
    };
    let mut found = BTreeMap::new();
    for entry in rclone_list(&spec)? {
        if !entry.is_dir && is_table_name(&entry.name) {
            found.insert(entry.name.clone(), rclone_entry_stamp(&entry));
        }
    }
    Ok(found)
}

fn target_stamp(dir: &Path, name: &str) -> io::Result<Stamp> {
    if let Some(spec) = rclone_spec(dir) {
        rclone_stat(&rclone_file(&spec, name))
    } else {
        stamp(&dir.join(name))
    }
}

fn target_read(dir: &Path, name: &str) -> io::Result<String> {
    if let Some(spec) = rclone_spec(dir) {
        let out = rclone_output(&["cat", &rclone_file(&spec, name)])?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        std::fs::read_to_string(dir.join(name))
    }
}

fn target_write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let Some(spec) = rclone_spec(dir) else {
        return write_whole(&dir.join(name), bytes);
    };
    let temp = rclone_upload_path();
    std::fs::write(&temp, bytes)?;
    let dest = rclone_file(&spec, name);
    let result = rclone_output(&["copyto", "--ignore-times", &temp.to_string_lossy(), &dest]);
    drop(std::fs::remove_file(&temp));
    result.map(|_| ())
}

fn target_remove(dir: &Path, name: &str) -> io::Result<()> {
    if let Some(spec) = rclone_spec(dir) {
        rclone_output(&["deletefile", &rclone_file(&spec, name)]).map(|_| ())
    } else {
        std::fs::remove_file(dir.join(name))
    }
}

fn target_rename(dir: &Path, from: &str, to: &str) -> io::Result<()> {
    if let Some(spec) = rclone_spec(dir) {
        let (from, to) = (rclone_file(&spec, from), rclone_file(&spec, to));
        rclone_output(&["moveto", &from, &to]).map(|_| ())
    } else {
        std::fs::rename(dir.join(from), dir.join(to))
    }
}

fn tidy_id(stem: &str) -> String {
    stem.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn copy_title(title: &str) -> String {
    let title = if title.is_empty() { "Untitled" } else { title };
    format!("{title} (copy)")
}

/// FNV-1a over everything but the edit time. Saved between runs, so it can't be Rust's own
/// hasher, which may change.
fn hash(saved: &Saved) -> u64 {
    let mut saved = saved.clone();
    saved.modified = 0;
    saved.json().bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn explain(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "Folder not found".into(),
        io::ErrorKind::PermissionDenied => "No permission for this folder".into(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "The disk is full".into(),
        _ => {
            let message = e.to_string();
            if message.starts_with("Rclone") {
                message
            } else {
                "Can’t use this folder right now".into()
            }
        }
    }
}

/// The folder tables go in when a person picks `dir`: a new one inside it, unless it's already
/// one for tables.
fn settle_on(dir: &Path) -> io::Result<PathBuf> {
    // Google Drive's own files sit one level down.
    let mine = dir.join("My Drive");
    let dir = if in_cloud_storage(dir) && mine.is_dir() {
        mine
    } else {
        dir.to_path_buf()
    };
    let already = dir.file_name().is_some_and(|n| n == "Tables") || !scan(&dir)?.is_empty();
    let dir = if already { dir } else { dir.join("Tables") };
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The remote directory tables go in when a person picks rclone remote `remote`: the remote's
/// root when it already holds tables, otherwise a `Tables` folder there.
fn settle_on_rclone(remote: &str) -> io::Result<PathBuf> {
    let root_spec = format!("{remote}:");
    let root = rclone_dir(&root_spec);
    if !target_scan(&root)?.is_empty() {
        return Ok(root);
    }
    let spec = format!("{remote}:Tables");
    rclone_output(&["mkdir", &spec])?;
    Ok(rclone_dir(&spec))
}

fn in_cloud_storage(dir: &Path) -> bool {
    dir.parent()
        .is_some_and(|p| p.ends_with("Library/CloudStorage"))
}

/// `GoogleDrive-me@example.com` as people know it.
fn service(folder: &str) -> String {
    match folder.split('-').next().unwrap_or(folder) {
        "GoogleDrive" => "Google Drive".into(),
        name => name.into(),
    }
}

/// The synced drives on this computer.
fn drives() -> Vec<(String, PathBuf)> {
    let Some(home) = std::env::home_dir() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let icloud = home.join("Library/Mobile Documents/com~apple~CloudDocs");
        if icloud.is_dir() {
            found.push(("iCloud Drive".to_string(), icloud));
        }
    }
    let mut others: Vec<(String, PathBuf)> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        others = std::fs::read_dir(home.join("Library/CloudStorage"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
            .filter(|(name, _)| !name.starts_with('.'))
            .collect();
    }
    let dropbox = home.join("Dropbox");
    if dropbox.is_dir() && !others.iter().any(|(n, _)| service(n) == "Dropbox") {
        others.push(("Dropbox".into(), dropbox));
    }
    #[cfg(not(target_os = "macos"))]
    for name in [
        "Nextcloud",
        "ownCloud",
        "Google Drive",
        "GoogleDrive",
        "pCloudDrive",
        "Proton Drive",
    ] {
        let path = home.join(name);
        let label = if name == "GoogleDrive" {
            "Google Drive"
        } else {
            name
        };
        if path.is_dir()
            && !others
                .iter()
                .any(|(n, p)| service(n) == label && (n == label || p == &path))
        {
            others.push((label.into(), path));
        }
    }
    others.sort();
    let twice = |name: &str| others.iter().filter(|(n, _)| service(n) == name).count() > 1;
    found.extend(others.iter().map(|(folder, path)| {
        let name = service(folder);
        let shown = match folder.split_once('-') {
            Some((_, account)) if twice(&name) => format!("{name} ({account})"),
            _ => name,
        };
        (shown, path.clone())
    }));
    found
}

/// What to call the place a folder is in.
fn place(dir: &Path) -> String {
    if let Some(spec) = rclone_spec(dir) {
        return rclone_label(&spec);
    }
    let parts: Vec<String> = dir
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if parts.iter().any(|p| p == "com~apple~CloudDocs") {
        return "iCloud Drive".into();
    }
    if let Some(i) = parts.iter().position(|p| p == "CloudStorage")
        && let Some(folder) = parts.get(i + 1)
    {
        return service(folder);
    }
    if parts.iter().any(|p| p == "Dropbox") {
        return "Dropbox".into();
    }
    #[cfg(not(target_os = "macos"))]
    for name in ["Nextcloud", "ownCloud", "Google Drive", "pCloudDrive", "Proton Drive"] {
        if parts.iter().any(|p| p == name) {
            return name.into();
        }
    }
    match &parts[..] {
        [.., parent, last] if last == "Tables" && parent != "/" => parent.clone(),
        [.., last] => last.clone(),
        [] => String::new(),
    }
}

/// Starts the thread that does the reading and writing.
pub fn start(app: AppHandle<App>) {
    let (send, inbox) = channel();
    let handle = app.clone();
    app.update(move |app, _| {
        app.link.worker = Some(send);
        app.tables_saved();
    });
    std::thread::spawn(move || work(&handle, &inbox));
}

fn work(app: &AppHandle<App>, inbox: &Receiver<Msg>) {
    let mut snaps: BTreeMap<PathBuf, Snapshot> = BTreeMap::new();
    let mut syncers: BTreeMap<PathBuf, Syncer> = BTreeMap::new();
    loop {
        // Without a folder there is nothing to watch, and the thread sleeps.
        let busy = syncers.values().any(|s| s.again);
        let first = if snaps.is_empty() {
            inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            inbox.recv_timeout(if busy { SETTLE } else { TICK })
        };
        let mut flushed = Vec::new();
        let mut fresh = false;
        let mut next = match first {
            Ok(msg) => Some(msg),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        while let Some(msg) = next {
            match msg {
                Msg::Saved(list) => {
                    fresh = true;
                    let paths: BTreeSet<PathBuf> =
                        list.iter().map(|snap| snap.dir.clone()).collect();
                    syncers.retain(|path, _| paths.contains(path));
                    for snap in &list {
                        if !syncers.contains_key(&snap.dir) {
                            syncers.insert(snap.dir.clone(), Syncer::new(snap.synced.clone()));
                        }
                    }
                    snaps = list.into_iter().map(|snap| (snap.dir.clone(), snap)).collect();
                }
                Msg::Choose(picked) => {
                    let dir = settle_on(&picked);
                    app.update(move |app, tx| match dir {
                        Ok(dir) => app.add_directory(dir, tx),
                        Err(e) => {
                            app.link.notice = Some(explain(&e));
                            tx.instant();
                        }
                    });
                }
                Msg::ChooseRclone(remote) => {
                    let dir = settle_on_rclone(&remote);
                    app.update(move |app, tx| match dir {
                        Ok(dir) => app.add_directory(dir, tx),
                        Err(e) => {
                            app.link.notice = Some(explain(&e));
                            tx.instant();
                        }
                    });
                }
                Msg::Flush(done) => flushed.push(done),
            }
            next = inbox.try_recv().ok();
        }
        if snaps.is_empty() {
            continue;
        }
        let flushing = !flushed.is_empty();
        let now = flushing || fresh;
        let mut works = Vec::new();
        for (path, snap) in &snaps {
            if flushing && rclone_spec(path).is_some() {
                continue;
            }
            if let Some(syncer) = syncers.get_mut(path)
                && let Some(work) = syncer.round(snap, now)
            {
                works.push((path.clone(), work));
            }
        }
        if flushing {
            // The round wrote what this computer had yet to give each local folder, so quitting
            // can continue. Remotes and incoming changes wait for the next run.
            for done in flushed {
                done.send(()).ok();
            }
            continue;
        }
        for (path, work) in works {
            let (send, reply) = channel();
            app.update(move |app, tx| drop(send.send(app.absorb(work, tx))));
            match reply.recv_timeout(Duration::from_secs(10)) {
                Ok((done, all)) => {
                    if let Some(syncer) = syncers.get_mut(&path) {
                        syncer.accepted(&done);
                        syncer.again |= !all;
                    }
                }
                Err(_) => {
                    if let Some(syncer) = syncers.get_mut(&path) {
                        syncer.again = true;
                    }
                }
            }
        }
    }
}

impl App {
    /// Tells the worker about the tables as just saved, one snapshot per configured folder.
    pub fn tables_saved(&self) {
        if let Some(worker) = &self.link.worker {
            worker.send(Msg::Saved(self.snapshots())).ok();
        }
    }

    pub fn snapshots(&self) -> Vec<Snapshot> {
        let raw = store::raw(&self.prefs);
        self.link
            .folders
            .iter()
            .map(|folder| {
                let tables = (self.docs.iter())
                    .filter(|d| d.dir.as_deref() == Some(folder.path.as_path()))
                    .filter_map(|d| {
                        Some((d.id.clone(), raw.get(&d.id)?.clone()))
                    })
                    .collect();
                Snapshot {
                    dir: folder.path.clone(),
                    synced: folder.synced.clone(),
                    tables,
                }
            })
            .collect()
    }

    /// Waits, briefly, for edits to reach local folders before quitting. Remote directories are
    /// left for the next launch so closing never waits on rclone or the network.
    pub fn flush(&mut self) {
        if self.link.left {
            return;
        }
        self.link.left = true;
        if let Some(worker) = &self.link.worker
            && self
                .link
                .folders
                .iter()
                .any(|folder| rclone_spec(&folder.path).is_none())
        {
            let (done, wait) = channel();
            if worker.send(Msg::Flush(done)).is_ok() {
                wait.recv_timeout(FLUSH).ok();
            }
        }
    }

    fn persist_links(&mut self) {
        let folders: Vec<(PathBuf, Synced)> = self
            .link
            .folders
            .iter()
            .map(|f| (f.path.clone(), f.synced.clone()))
            .collect();
        store::save_links(&mut self.prefs, &folders, self.link.active.as_deref());
    }

    pub fn load_link(&mut self) {
        let (folders, active, legacy) = store::load_links(&self.prefs);
        let legacy_dir = if legacy {
            active.clone().or_else(|| folders.first().map(|(path, _)| path.clone()))
        } else {
            None
        };
        self.link.folders = folders
            .into_iter()
            .map(|(path, synced)| Folder {
                path,
                synced,
                trouble: None,
            })
            .collect();
        self.link.active = active.filter(|path| {
            self.link.folders.iter().any(|folder| folder.path == *path)
        });
        if let Some(dir) = legacy_dir {
            for doc in &mut self.docs {
                if doc.dir.is_none() {
                    doc.dir = Some(dir.clone());
                    store::save_dir(&mut self.prefs, &doc.id, Some(&dir));
                }
            }
            for deleted in &mut self.deleted {
                if deleted.doc.dir.is_none() {
                    deleted.doc.dir = Some(dir.clone());
                    store::save_dir(&mut self.prefs, &deleted.doc.id, Some(&dir));
                }
            }
            if self.link.active.is_none() && !self.link.folders.is_empty() {
                self.link.active = Some(dir);
            }
            self.persist_links();
        }
    }

    /// Moves every table into `dir`, adding the folder if needed. This is the old single-folder
    /// behaviour, kept for callers that used it; the directory commands move one table at a time.
    #[cfg(test)]
    pub fn keep_in(&mut self, dir: Option<PathBuf>) {
        self.link.notice = None;
        if let Some(dir) = &dir
            && !self.link.folders.iter().any(|f| f.path == *dir)
        {
            let baseline: Synced = crate::samples::all(crate::app::now_ms())
                .iter()
                .filter(|sample| {
                    (self.docs.iter()).any(|d| {
                        d.id == sample.id && hash(&Saved::of(d)) == hash(&Saved::of(sample))
                    })
                })
                .map(|d| (d.id.clone(), hash(&Saved::of(d))))
                .collect();
            self.link.folders.push(Folder {
                path: dir.clone(),
                synced: baseline,
                trouble: None,
            });
        }
        self.link.active = dir.clone();
        for doc in &mut self.docs {
            doc.dir = dir.clone();
            store::save_dir(&mut self.prefs, &doc.id, dir.as_deref());
        }
        for deleted in &mut self.deleted {
            deleted.doc.dir = dir.clone();
            store::save_dir(&mut self.prefs, &deleted.doc.id, dir.as_deref());
        }
        self.persist_links();
        self.tables_saved();
    }

    /// Adds a folder to the list of directories. The current directory stays selected.
    pub fn add_directory(&mut self, dir: PathBuf, tx: &mut Tx) {
        self.link.notice = None;
        if !self.link.folders.iter().any(|f| f.path == dir) {
            self.link.folders.push(Folder {
                path: dir,
                synced: Synced::new(),
                trouble: None,
            });
            self.persist_links();
            self.tables_saved();
        }
        tx.instant();
    }

    /// Selects a directory, showing only its tables and where new tables go. Opens the newest
    /// table there, or an empty table when the directory has none.
    pub fn select_directory(&mut self, dir: Option<PathBuf>, tx: &mut Tx) -> bool {
        if let Some(path) = &dir
            && !self.link.folders.iter().any(|f| f.path == *path)
        {
            return false;
        }
        self.settle(tx);
        self.link.notice = None;
        if self.link.active != dir {
            self.link.active = dir.clone();
            self.showing_deleted = false;
            self.persist_links();
        }
        self.ensure_open_in_dir(dir, tx);
        self.tables_saved();
        tx.instant();
        true
    }

    /// Removes one of the added directories by its place in the directory list.
    pub fn remove_directory_at(&mut self, index: usize, tx: &mut Tx) -> bool {
        let Some(dir) = self.link.folders.get(index).map(|folder| folder.path.clone()) else {
            return false;
        };
        self.remove_directory(&dir, tx)
    }

    /// Forgets a configured directory and its tables here, leaving the real folder or remote
    /// untouched. When it was selected, Local Default takes over.
    fn remove_directory(&mut self, dir: &Path, tx: &mut Tx) -> bool {
        if !self.link.folders.iter().any(|folder| folder.path == dir) {
            return false;
        }
        self.settle(tx);
        self.swipe.close();
        let active_removed = self.link.active.as_deref() == Some(dir);
        let open_id = self.doc().id.clone();
        let removed: BTreeSet<String> = self
            .docs
            .iter()
            .filter(|doc| doc.dir.as_deref() == Some(dir))
            .map(|doc| doc.id.clone())
            .collect();
        self.docs.retain(|doc| doc.dir.as_deref() != Some(dir));
        for id in &removed {
            store::remove(&mut self.prefs, id);
        }
        self.unsaved.retain(|id| !removed.contains(id));
        self.undeletes.retain(|id| !removed.contains(id));
        let removed_deleted: Vec<String> = self
            .deleted
            .iter()
            .filter(|entry| entry.doc.dir.as_deref() == Some(dir))
            .map(|entry| entry.doc.id.clone())
            .collect();
        if !removed_deleted.is_empty() {
            self.deleted
                .retain(|entry| entry.doc.dir.as_deref() != Some(dir));
            for id in &removed_deleted {
                store::remove(&mut self.prefs, id);
            }
            store::save_deleted(&mut self.prefs, &self.deleted);
        }
        store::save_ids(&mut self.prefs, &self.docs);
        self.link.folders.retain(|folder| folder.path != dir);
        if active_removed {
            self.link.active = None;
            self.link.notice = None;
            self.showing_deleted = false;
        }
        self.persist_links();
        let open_gone = self.docs.iter().all(|doc| doc.id != open_id);
        let index = if active_removed || open_gone {
            match self.docs.iter().position(|doc| doc.dir.is_none()) {
                Some(i) => i,
                None => {
                    self.add_blank_in(None);
                    self.docs.iter().position(|doc| doc.dir.is_none()).unwrap_or(0)
                }
            }
        } else {
            self.docs.iter().position(|doc| doc.id == open_id).unwrap_or(0)
        };
        self.show(index);
        self.tables_saved();
        tx.scroll_to_instant(crate::grid::SCROLLER, 0.0, 0.0);
        tx.blur();
        tx.instant();
        true
    }

    /// What the selected directory is called in the sidebar heading.
    pub fn active_directory_label(&self) -> String {
        match self.link.active.as_deref() {
            Some(path) => self.folder_label(path),
            None => "Local Default".into(),
        }
    }

    /// Whether the selected directory is an rclone remote rather than a local folder.
    pub fn active_is_remote(&self) -> bool {
        self.link
            .active
            .as_deref()
            .is_some_and(|path| rclone_spec(path).is_some())
    }

    /// The directories a table can move or copy to: the local default, then each configured folder.
    pub fn directories(&self) -> Vec<(Option<PathBuf>, String)> {
        let mut out = vec![(None, "Local Default".to_string())];
        for folder in &self.link.folders {
            out.push((Some(folder.path.clone()), self.folder_label(&folder.path)));
        }
        out
    }

    fn folder_label(&self, path: &Path) -> String {
        let base = place(path);
        let same = self
            .link
            .folders
            .iter()
            .filter(|f| place(&f.path) == base)
            .count();
        if same > 1 {
            path.display().to_string()
        } else {
            base
        }
    }

    /// The directory a table belongs to, if it is not in the local default.
    pub fn doc_dir(&self, id: &str) -> Option<PathBuf> {
        self.docs.iter().find(|d| d.id == id).and_then(|d| d.dir.clone())
    }

    fn valid_directory(&self, target: Option<PathBuf>) -> Option<Option<PathBuf>> {
        match target {
            None => Some(None),
            Some(path) => self
                .link
                .folders
                .iter()
                .any(|f| f.path == path)
                .then_some(Some(path)),
        }
    }

    /// Moves one table to another directory, leaving the table open where it is.
    pub fn move_doc_to(&mut self, id: &str, target: Option<PathBuf>, tx: &mut Tx) -> bool {
        self.settle(tx);
        let Some(target) = self.valid_directory(target) else {
            return false;
        };
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return false;
        };
        if self.docs[i].dir == target {
            return false;
        }
        self.docs[i].dir = target.clone();
        store::save_dir(&mut self.prefs, id, target.as_deref());
        // Moving the open table carries the view with it, so it stays in the selected directory.
        if self.doc().id == id && self.link.active != target {
            self.link.active = target;
            self.showing_deleted = false;
            self.persist_links();
        }
        self.tables_saved();
        tx.instant();
        true
    }

    /// Copies one table into another directory as a new table, keeping its title and contents.
    pub fn copy_doc_to(&mut self, id: &str, target: Option<PathBuf>, tx: &mut Tx) -> bool {
        self.settle(tx);
        let Some(target) = self.valid_directory(target) else {
            return false;
        };
        let Some((title, sheet, origin, pinned)) =
            self.docs.iter().find(|d| d.id == id).map(|d| {
                (
                    d.title.clone(),
                    d.sheet.clone(),
                    d.dir.clone(),
                    d.pinned,
                )
            })
        else {
            return false;
        };
        if origin == target {
            return false;
        }
        self.add_doc_in(&title, sheet, target);
        self.docs[0].pinned = pinned;
        let doc = &self.docs[0];
        store::save(&mut self.prefs, doc);
        store::save_ids(&mut self.prefs, &self.docs);
        self.tables_saved();
        tx.instant();
        true
    }

    /// Takes in what changed in one folder. Returns what it made of each table, and whether that
    /// was everything.
    pub fn absorb(&mut self, work: Work, tx: &mut Tx) -> (Vec<(String, Option<u64>)>, bool) {
        if !self
            .link
            .folders
            .iter()
            .any(|f| f.path == work.dir)
        {
            return (Vec::new(), true);
        }
        let dir = Some(work.dir.clone());
        let mut done = Vec::new();
        let total = work.changes.len();
        let saved = store::raw(&self.prefs);
        for change in work.changes {
            let id = &change.id;
            // The same table id can exist in another directory, such as a folder added with
            // tables from another computer while local samples keep their ids. Keep both: the
            // folder's table gets a fresh id and the folder's file is renamed to match.
            if matches!(change.to, To::Take(_))
                && self.docs.iter().any(|d| d.id == *id && d.dir != dir)
                && let To::Take(there) = change.to
            {
                let hash = hash(&there);
                let title = there.title.clone();
                let new_id = self.add_doc_in(&title, there.sheet(), dir.clone());
                if let Some(copy) = self.docs.iter().find(|d| d.id == new_id) {
                    store::save(&mut self.prefs, copy);
                }
                let from = name(id);
                let to = name(&new_id);
                if target_stamp(&work.dir, &from).is_err() {
                    done.push((change.id, Some(hash)));
                } else if target_rename(&work.dir, &from, &to).is_ok() {
                    done.push((change.id, None));
                } else {
                    done.push((change.id, Some(hash)));
                }
                continue;
            }
            let busy = self.doc().id == *id && (self.editing.is_some() || self.is_renaming());
            let wrong_dir = self
                .docs
                .iter()
                .any(|d| d.id == *id && d.dir != dir);
            let stale = self.is_unsaved(id) || saved.get(id) != change.had.as_ref() || wrong_dir;
            if stale || (busy && matches!(change.to, To::Remove)) {
                continue;
            }
            let hash = match change.to {
                To::Remove => {
                    if let Some(i) = self.docs.iter().position(|d| d.id == *id) {
                        self.remove_doc(i, tx);
                    }
                    None
                }
                To::Take(there) => {
                    let hash = hash(&there);
                    self.take_from(id, there, dir.clone());
                    Some(hash)
                }
                To::KeepBoth(there) => {
                    if let Some(d) = self.docs.iter().find(|d| d.id == *id) {
                        let (title, sheet) = (copy_title(&d.title), d.sheet.clone());
                        self.add_doc_in(&title, sheet, dir.clone());
                        store::save(&mut self.prefs, &self.docs[0]);
                    }
                    let hash = hash(&there);
                    self.take_from(id, there, dir.clone());
                    Some(hash)
                }
            };
            done.push((change.id, hash));
        }
        if !done.is_empty() {
            let open = self.doc().id.clone();
            (self.docs).sort_by_key(|d| std::cmp::Reverse(d.modified));
            self.open = self.docs.iter().position(|d| d.id == open).unwrap_or(0);
            store::save_ids(&mut self.prefs, &self.docs);
            tx.instant();
        }
        let mut redraw = false;
        if let Some(folder) = self.link.folders.iter_mut().find(|f| f.path == work.dir) {
            folder.synced = work.synced;
            for (id, hash) in &done {
                match hash {
                    Some(h) => folder.synced.insert(id.clone(), *h),
                    None => folder.synced.remove(id),
                };
            }
            redraw = folder.trouble != work.trouble;
            folder.trouble = work.trouble;
        }
        self.persist_links();
        self.tables_saved();
        if redraw {
            tx.instant();
        }
        let all = done.len() == total;
        (done, all)
    }

    /// Where local tables are kept, as `~/.config/tablenote`.
    fn local_place(&self) -> String {
        let Some(path) = self.prefs.path() else {
            return "~/.config/tablenote".into();
        };
        let dir = path.parent().unwrap_or(path);
        if let Some(home) = std::env::home_dir()
            && let Ok(rest) = dir.strip_prefix(&home)
        {
            return format!("~/{}", rest.display());
        }
        dir.display().to_string()
    }

    /// Where the footer says tables or new tables are kept.
    pub fn place(&self) -> String {
        match self.link.active.as_deref() {
            Some(path) => self.folder_label(path),
            None => self.local_place(),
        }
    }

    /// Why the active folder, another folder, or adding a folder had trouble. Trouble in another
    /// folder names that folder, so it isn't mistaken for the active one.
    pub fn storage_trouble(&self) -> Option<String> {
        if let Some(notice) = &self.link.notice {
            return Some(notice.clone());
        }
        if let Some(active) = self.link.active.as_deref()
            && let Some(folder) = self.link.folders.iter().find(|f| f.path == active)
            && let Some(trouble) = &folder.trouble
        {
            return Some(trouble.clone());
        }
        let mut others = self.link.folders.iter().filter_map(|folder| {
            folder
                .trouble
                .as_ref()
                .map(|trouble| format!("{trouble}: {}", self.folder_label(&folder.path)))
        });
        let first = others.next()?;
        Some(match others.count() {
            0 => first,
            more => format!("{first} (+{more})"),
        })
    }

    pub fn place_menu(&self) -> PopupMenu {
        let active = self.link.active.as_deref();
        let local = format!("Local Default ({})", self.local_place());
        let mut menu = PopupMenu::new()
            .item(PopupItem::new("heading:local", "Local Directories").enabled(false))
            .item(PopupItem::new("dir:local", local).checked(active.is_none()));
        for (i, folder) in self.link.folders.iter().enumerate() {
            if rclone_spec(&folder.path).is_some() {
                continue;
            }
            menu = menu.item(self.folder_item(i, folder, active));
        }
        let remote_folders: Vec<(usize, &Folder)> = (self.link.folders.iter().enumerate())
            .filter(|(_, folder)| rclone_spec(&folder.path).is_some())
            .collect();
        if !remote_folders.is_empty() {
            menu = menu
                .separator()
                .item(PopupItem::new("heading:remote", "Remote Directories").enabled(false));
            for (i, folder) in remote_folders {
                menu = menu.item(self.folder_item(i, folder, active));
            }
        }
        menu = menu
            .separator()
            .item(PopupItem::new("folder", "Add Local Directory…"));
        for (name, root) in drives() {
            if self
                .link
                .folders
                .iter()
                .any(|folder| folder.path == root || folder.path.starts_with(&root))
            {
                continue;
            }
            menu = menu.item(PopupItem::new(
                format!("drive:{}", root.display()),
                format!("Add {name}"),
            ));
        }
        let remotes = rclone_remotes();
        if !remotes.is_empty() {
            let items: Vec<PopupItem> = remotes
                .into_iter()
                .map(|remote| PopupItem::new(format!("rclone:{remote}"), remote))
                .collect();
            menu = menu.submenu("Add Remote Directory", PopupMenu::new().items(items));
        }
        let active_local = active.is_none_or(|path| rclone_spec(path).is_none());
        if active_local && (active.is_some() || !self.link.folders.is_empty()) {
            menu = menu
                .separator()
                .item(PopupItem::new("show-folder", "Show Folder"));
        }
        menu
    }

    fn folder_item(&self, i: usize, folder: &Folder, active: Option<&Path>) -> PopupItem {
        let mut label = self.folder_label(&folder.path);
        if let Some(trouble) = &folder.trouble {
            label = format!("{label} — {trouble}");
        }
        PopupItem::new(format!("dir:{i}"), label).checked(active == Some(folder.path.as_path()))
    }

    pub fn pick_place(&mut self, id: &str, tx: &mut Tx) {
        self.settle(tx);
        match id {
            "local" | "dir:local" => {
                self.select_directory(None, tx);
            }
            "folder" => {
                let options = rune::FileDialogOptions {
                    title: "Add a local table directory".into(),
                    confirm_label: Some("Add Local Directory".into()),
                    ..Default::default()
                };
                tx.open_folder(options, |s: &mut Self, picked, _| {
                    if let Ok(Some(dir)) = picked {
                        s.choose(dir);
                    }
                });
            }
            "show-folder" => {
                let dir = self
                    .link
                    .active
                    .clone()
                    .or_else(|| {
                        self.prefs
                            .path()
                            .and_then(|p| p.parent().map(Path::to_path_buf))
                    })
                    .or_else(|| self.link.folders.first().map(|f| f.path.clone()));
                if let Some(dir) = dir
                    && rclone_spec(&dir).is_none()
                {
                    let opener = if cfg!(target_os = "macos") {
                        "open"
                    } else {
                        "xdg-open"
                    };
                    std::process::Command::new(opener).arg(dir).spawn().ok();
                }
            }
            _ => {
                if let Some(remote) = id.strip_prefix("rclone:") {
                    self.choose_rclone(remote.to_string());
                } else if let Some(root) = id.strip_prefix("drive:") {
                    self.choose(PathBuf::from(root));
                } else if let Some(i) = id
                    .strip_prefix("dir:")
                    .and_then(|n| n.parse::<usize>().ok())
                    && let Some(path) = self.link.folders.get(i).map(|f| f.path.clone())
                {
                    self.select_directory(Some(path), tx);
                }
            }
        }
    }

    fn choose(&self, dir: PathBuf) {
        if let Some(worker) = &self.link.worker {
            worker.send(Msg::Choose(dir)).ok();
        }
    }

    fn choose_rclone(&self, remote: String) {
        if let Some(worker) = &self.link.worker {
            worker.send(Msg::ChooseRclone(remote)).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use rune::prefs::Prefs;

    use super::*;
    use crate::engine::{Pos, Sheet};
    use crate::store::Doc;

    /// One computer: its app and its workers, run by hand.
    struct Mac {
        app: App,
        syncers: BTreeMap<PathBuf, Syncer>,
        tx: Tx,
    }

    struct Shared(PathBuf);

    impl Shared {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("tables-{test}-{}", std::process::id()));
            std::fs::remove_dir_all(&dir).ok();
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn files(&self) -> Vec<String> {
            scan(&self.0).unwrap().into_keys().collect()
        }
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    impl Mac {
        fn new() -> Self {
            Self {
                app: App::with(Prefs::memory()),
                syncers: BTreeMap::new(),
                tx: Tx::default(),
            }
        }

        fn joined(shared: &Shared) -> Self {
            let mut mac = Self::new();
            mac.join(&shared.0);
            mac.sync();
            mac
        }

        fn join(&mut self, dir: &Path) {
            self.app.keep_in(Some(dir.into()));
            self.restart();
        }

        /// Adds another folder to the app without moving any existing table.
        fn add_dir(&mut self, dir: &Path) {
            self.app.add_directory(dir.into(), &mut self.tx);
            self.restart();
        }

        /// Loses everything the workers had in memory.
        fn restart(&mut self) {
            self.app.load_link();
            self.syncers = self
                .app
                .link
                .folders
                .iter()
                .map(|f| (f.path.clone(), Syncer::new(f.synced.clone())))
                .collect();
        }

        fn round(&mut self) {
            for snap in self.app.snapshots() {
                let Some(syncer) = self.syncers.get_mut(&snap.dir) else {
                    continue;
                };
                if let Some(work) = syncer.round(&snap, false) {
                    let dir = work.dir.clone();
                    let (done, _) = self.app.absorb(work, &mut self.tx);
                    if let Some(syncer) = self.syncers.get_mut(&dir) {
                        syncer.accepted(&done);
                    }
                }
            }
        }

        fn sync(&mut self) {
            self.app.save();
            for _ in 0..4 {
                self.round();
            }
        }

        fn round_now(&mut self) {
            for snap in self.app.snapshots() {
                let Some(syncer) = self.syncers.get_mut(&snap.dir) else {
                    continue;
                };
                if let Some(work) = syncer.round(&snap, true) {
                    let dir = work.dir.clone();
                    let (done, _) = self.app.absorb(work, &mut self.tx);
                    if let Some(syncer) = self.syncers.get_mut(&dir) {
                        syncer.accepted(&done);
                    }
                }
            }
        }

        fn sync_now(&mut self) {
            self.app.save();
            for _ in 0..4 {
                self.round_now();
            }
        }

        fn trouble(&self) -> Option<String> {
            self.app.storage_trouble()
        }

        fn set(&mut self, id: &str, cell: &str) {
            let i = self.app.docs.iter().position(|d| d.id == id).unwrap();
            self.app
                .change_at(i, &mut self.tx, |s| s.enter(Pos::new(20, 0), cell));
        }

        fn doc(&self, id: &str) -> Option<&Doc> {
            self.app.docs.iter().find(|d| d.id == id)
        }

        fn cell(&self, id: &str) -> &str {
            self.doc(id).unwrap().sheet.input(Pos::new(20, 0))
        }

        fn delete(&mut self, id: &str) {
            self.app.delete_doc(id, &mut self.tx);
        }
    }

    #[test]
    fn edits_new_tables_and_deletions_travel_both_ways() {
        let shared = Shared::new("travel");
        let (mut a, mut b) = (Mac::joined(&shared), Mac::joined(&shared));
        assert_eq!((a.app.docs.len(), b.app.docs.len()), (4, 4));

        a.set("books", "from a");
        b.set("trip", "from b");
        a.app.new_doc("Fresh", Sheet::default(), &mut a.tx);
        let fresh = a.app.doc().id.clone();
        a.sync();
        b.sync();
        a.sync();
        assert_eq!((b.cell("books"), a.cell("trip")), ("from a", "from b"));
        assert_eq!(b.doc(&fresh).unwrap().title, "Fresh");

        b.delete("mortgage");
        b.sync();
        a.sync();
        assert!(a.doc("mortgage").is_none());
        assert_eq!(a.app.docs.len(), 4);
        assert_eq!(shared.files().len(), 4);
    }

    #[test]
    fn a_table_changed_on_both_is_kept_twice_even_after_a_restart() {
        let shared = Shared::new("both");
        let (mut a, mut b) = (Mac::joined(&shared), Mac::joined(&shared));
        a.set("trip", "a's");
        b.set("trip", "b's");
        a.sync();
        b.app.save();
        b.restart();
        b.sync();
        a.sync();
        for mac in [&a, &b] {
            assert_eq!(mac.cell("trip"), "a's");
            let copy = mac.app.docs.iter().find(|d| d.title.ends_with("(copy)"));
            assert_eq!(mac.cell(&copy.unwrap().id), "b's");
            assert_eq!(mac.app.docs.len(), 5);
        }
    }

    #[test]
    fn an_edit_outlives_a_deletion_elsewhere() {
        let shared = Shared::new("outlive");
        let (mut a, mut b) = (Mac::joined(&shared), Mac::joined(&shared));
        a.delete("trip");
        b.set("trip", "wanted");
        a.sync();
        b.sync();
        a.sync();
        assert_eq!(a.cell("trip"), "wanted");
        assert!(a.app.deleted.is_empty());

        a.set("books", "wanted");
        b.delete("books");
        a.sync();
        b.sync();
        assert_eq!(b.cell("books"), "wanted");
    }

    #[test]
    fn a_missing_or_emptied_folder_deletes_nothing() {
        let shared = Shared::new("missing");
        let mut a = Mac::joined(&shared);
        let away = shared.0.with_extension("away");
        std::fs::rename(&shared.0, &away).unwrap();
        a.set("trip", "offline");
        a.sync();
        assert_eq!(a.app.docs.len(), 4);
        assert_eq!(a.trouble().as_deref(), Some("Folder not found"));
        assert!(!shared.0.exists());

        std::fs::rename(&away, &shared.0).unwrap();
        a.sync();
        assert_eq!(a.trouble(), None);
        assert_eq!(Mac::joined(&shared).cell("trip"), "offline");

        for name in shared.files() {
            std::fs::remove_file(shared.0.join(name)).unwrap();
        }
        a.sync();
        assert_eq!((a.app.docs.len(), shared.files().len()), (4, 4));
    }

    #[test]
    fn trouble_in_another_folder_names_that_folder() {
        let one = Shared::new("trouble-one");
        let two = Shared::new("trouble-two");
        let three = Shared::new("trouble-three");
        let mut a = Mac::joined(&one);
        a.add_dir(&two.0);
        a.add_dir(&three.0);
        a.sync();
        assert_eq!(a.trouble(), None);

        let away = |dir: &Path| dir.with_extension("away");
        std::fs::rename(&two.0, away(&two.0)).unwrap();
        std::fs::rename(&three.0, away(&three.0)).unwrap();
        a.sync();
        let first = place(&two.0);
        let expected = format!("Folder not found: {first} (+1)");
        assert_eq!(a.trouble().as_deref(), Some(expected.as_str()));

        // The active folder's own trouble stays short, beside its own name in the footer.
        assert!(a.app.select_directory(Some(two.0.clone()), &mut a.tx));
        assert_eq!(a.trouble().as_deref(), Some("Folder not found"));

        std::fs::rename(away(&two.0), &two.0).unwrap();
        std::fs::rename(away(&three.0), &three.0).unwrap();
        a.sync();
        assert_eq!(a.trouble(), None);
    }

    #[test]
    fn a_second_mac_takes_the_folders_tables_without_its_own_samples() {
        let shared = Shared::new("samples");
        let mut a = Mac::joined(&shared);
        a.delete("trip");
        a.set("budget", "mine");
        a.sync();
        let mut b = Mac::new();
        b.set("books", "kept");
        b.app.save();
        b.join(&shared.0);
        b.sync();
        a.sync();
        for mac in [&a, &b] {
            assert!(mac.doc("trip").is_none());
            assert_eq!(mac.cell("budget"), "mine");
            assert_eq!(mac.app.docs.len(), 4);
        }
        let copy = a.app.docs.iter().find(|d| d.title == "Reading List (copy)");
        assert_eq!(a.cell(&copy.unwrap().id), "kept");
    }

    #[test]
    fn a_services_conflicted_copy_becomes_a_table_and_a_broken_file_is_left_alone() {
        let shared = Shared::new("stray");
        let (mut a, mut b) = (Mac::joined(&shared), Mac::joined(&shared));
        std::fs::copy(
            file(&shared.0, "trip"),
            shared
                .0
                .join("trip (Adam's conflicted copy 2026-12-22).table"),
        )
        .unwrap();
        let books = file(&shared.0, "books");
        std::fs::write(&books, "{\"title\": \"Rea").unwrap();
        std::fs::write(shared.0.join("notes.json"), "{}").unwrap();
        a.set("books", "newer");
        a.sync();
        b.sync();
        for mac in [&a, &b] {
            let copies = (mac.app.docs.iter()).filter(|d| d.title == "Lisbon in April (copy)");
            assert_eq!(copies.count(), 1);
            assert_eq!(mac.app.docs.len(), 5);
            assert!(mac.trouble().is_some());
        }
        assert!(std::fs::read_to_string(&books).unwrap().ends_with("Rea"));
        assert!(shared.0.join("notes.json").exists());
    }

    #[test]
    fn a_change_waits_for_edits_not_yet_saved_and_never_closes_a_cell() {
        let shared = Shared::new("typing");
        let (mut a, mut b) = (Mac::joined(&shared), Mac::joined(&shared));
        let open = b.app.doc().id.clone();
        b.app
            .begin_edit(crate::edit::Place::Cell, Some("half"), &mut b.tx);
        a.set(&open, "from a");
        a.sync();
        b.sync();
        assert_eq!(b.cell(&open), "from a");
        assert!(b.app.editing.is_some());
        assert_eq!(b.app.input.text, "half");

        a.delete(&open);
        a.sync();
        b.sync();
        assert!(b.app.editing.is_some());
        b.app.commit(&mut b.tx);
        b.sync();
        a.sync();
        assert_eq!(a.cell(&open), "from a");
    }

    #[test]
    fn tables_move_and_copy_between_directories() {
        let one = Shared::new("dirs-one");
        let two = Shared::new("dirs-two");
        let mut a = Mac::joined(&one);
        assert_eq!(one.files().len(), 4);
        a.add_dir(&two.0);
        assert_eq!(a.app.link.folders.len(), 2);
        assert_eq!(a.app.link.active, Some(one.0.clone()));
        a.sync();
        assert!(two.files().is_empty());

        // Move trip into the second directory.
        assert!(a.app.move_doc_to("trip", Some(two.0.clone()), &mut a.tx));
        assert_eq!(a.app.doc_dir("trip"), Some(two.0.clone()));
        assert_eq!(a.app.docs.len(), 4);
        a.sync();
        assert!(!one.files().contains(&name("trip")));
        assert!(two.files().contains(&name("trip")));
        assert_eq!((one.files().len(), two.files().len()), (3, 1));

        // Copy books into the second directory as a separate table there.
        let books_title = a.doc("books").unwrap().title.clone();
        assert!(a.app.copy_doc_to("books", Some(two.0.clone()), &mut a.tx));
        a.sync();
        assert_eq!(a.app.docs.len(), 5);
        let copy = a
            .app
            .docs
            .iter()
            .find(|d| d.id != "books" && d.title == books_title && d.dir == Some(two.0.clone()))
            .unwrap();
        assert_eq!(copy.sheet.input(Pos::new(20, 0)), "");
        let copy_id = copy.id.clone();
        assert!(two.files().contains(&name(&copy_id)));
        assert_eq!((one.files().len(), two.files().len()), (3, 2));

        // Moving back into the local default removes the folder's copy and keeps it locally.
        assert!(a.app.move_doc_to("trip", None, &mut a.tx));
        a.sync();
        assert_eq!(a.app.doc_dir("trip"), None);
        assert!(!two.files().contains(&name("trip")));
        assert_eq!(a.doc("trip").unwrap().title, "Lisbon in April");
        assert!(two.files().contains(&name(&copy_id)));

        // Moving to a folder that was never added does nothing.
        assert!(!a
            .app
            .move_doc_to("trip", Some(PathBuf::from("/not/a/dir")), &mut a.tx));
        assert_eq!(a.app.doc_dir("trip"), None);
    }

    #[test]
    fn removing_a_directory_forgets_it_and_leaves_its_files() {
        let shared = Shared::new("remove-local");
        let mut a = Mac::joined(&shared);
        assert_eq!(shared.files().len(), 4);
        assert_eq!(a.app.link.active, Some(shared.0.clone()));
        assert!(a.app.remove_directory_at(0, &mut a.tx));
        assert!(a.app.link.folders.is_empty());
        assert_eq!(a.app.link.active, None);
        assert_eq!(shared.files().len(), 4);
        assert_eq!(a.app.docs.len(), 1);
        assert_eq!(a.app.doc().dir, None);
        let trip = std::fs::read_to_string(file(&shared.0, "trip")).unwrap();
        assert!(trip.contains("Lisbon in April"));

        // Adding the directory again picks its untouched tables back up.
        a.add_dir(&shared.0);
        a.sync();
        assert_eq!(a.app.docs.len(), 5);
        assert_eq!(a.doc("trip").map(|d| d.dir.clone()), Some(Some(shared.0.clone())));

        // A folder can also be removed while Local Default is selected.
        assert!(a.app.select_directory(None, &mut a.tx));
        assert!(a.app.remove_directory_at(0, &mut a.tx));
        assert!(a.app.link.folders.is_empty());
        assert_eq!(a.app.link.active, None);
        assert!(!a.app.remove_directory_at(0, &mut a.tx));
    }

    #[test]
    fn removing_a_remote_directory_keeps_remote_files() {
        let Some(test) = RcloneTest::new("remove-remote") else {
            return;
        };
        let dir = settle_on_rclone("test").unwrap();
        let mut a = Mac::new();
        a.join(&dir);
        a.sync_now();
        let remote = test.root.join("Tables");
        assert_eq!(remote.read_dir().unwrap().count(), 4);
        assert!(a.app.remove_directory_at(0, &mut a.tx));
        assert!(a.app.link.folders.is_empty());
        assert_eq!(a.app.link.active, None);
        assert_eq!(remote.read_dir().unwrap().count(), 4);
        assert!(a.app.docs.iter().all(|d| d.dir.is_none()));

        a.add_dir(&dir);
        a.sync_now();
        assert_eq!(a.app.link.folders.len(), 1);
        assert_eq!(a.doc("trip").map(|d| d.dir.clone()), Some(Some(dir.clone())));
    }

    #[test]
    fn a_new_mac_adding_a_folder_keeps_its_local_samples_and_takes_the_folder_tables() {
        let shared = Shared::new("collide");
        let a = Mac::joined(&shared);
        assert_eq!(shared.files().len(), 4);
        let mut b = Mac::new();
        b.add_dir(&shared.0);
        b.sync();
        // The new Mac keeps its four local samples and receives the folder's four tables.
        assert_eq!(b.app.docs.len(), 8);
        assert_eq!(
            b.app
                .docs
                .iter()
                .filter(|d| d.dir == Some(shared.0.clone()))
                .count(),
            4
        );
        assert_eq!(shared.files().len(), 4);
        let ids: BTreeSet<&str> = b.app.docs.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids.len(), 8);
        // Another pass does not duplicate anything.
        b.sync();
        assert_eq!(b.app.docs.len(), 8);
        assert_eq!(shared.files().len(), 4);
        // The tables keep their contents under their new ids.
        let trip = b.app.docs.iter().find(|d| d.id == "trip").unwrap();
        assert_eq!(trip.dir, None);
        assert_eq!(a.doc("trip").unwrap().title, trip.title);
    }

    #[test]
    fn directories_and_assignments_survive_a_restart() {
        let prefs = tempfile_path("dirs-persist");
        let one = Shared::new("persist-one");
        let two = Shared::new("persist-two");
        {
            let mut app = App::with(Prefs::at(&prefs));
            let mut tx = Tx::default();
            app.add_directory(one.0.clone(), &mut tx);
            app.add_directory(two.0.clone(), &mut tx);
            assert!(app.move_doc_to("trip", Some(one.0.clone()), &mut tx));
            assert!(app.move_doc_to("budget", Some(two.0.clone()), &mut tx));
            assert!(app.copy_doc_to("books", Some(two.0.clone()), &mut tx));
            assert!(app.select_directory(Some(one.0.clone()), &mut tx));
            app.save();
        }
        let app = App::with(Prefs::at(&prefs));
        assert_eq!(app.link.folders.len(), 2);
        assert_eq!(app.link.active, Some(one.0.clone()));
        assert_eq!(app.doc_dir("trip"), Some(one.0.clone()));
        assert_eq!(app.doc_dir("budget"), Some(two.0.clone()));
        assert_eq!(app.doc_dir("books"), None);
        let copies = app
            .docs
            .iter()
            .filter(|d| d.title == app.docs.iter().find(|x| x.id == "books").unwrap().title)
            .count();
        assert_eq!(copies, 2);
        assert_eq!(app.docs.len(), 5);
        let _ = std::fs::remove_file(&prefs);
    }

    fn tempfile_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tablenote-prefs-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("prefs.json")
    }

    #[test]
    fn pinned_state_travels_with_the_table() {
        let shared = Shared::new("pin-sync");
        let (mut a, mut b) = (Mac::joined(&shared), Mac::joined(&shared));
        a.app.toggle_pin("trip", &mut a.tx);
        a.sync();
        b.sync();
        assert!(a.doc("trip").unwrap().pinned);
        assert!(b.doc("trip").unwrap().pinned);
        assert!(!b.doc("books").unwrap().pinned);
        let saved = Saved::parse(&std::fs::read_to_string(file(&shared.0, "trip")).unwrap())
            .unwrap();
        assert!(saved.pinned);
    }

    struct RcloneTest {
        _lock: std::sync::MutexGuard<'static, ()>,
        root: PathBuf,
        _dir: PathBuf,
    }

    static RCLONE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    impl RcloneTest {
        fn new(test: &str) -> Option<Self> {
            if std::process::Command::new("rclone")
                .arg("version")
                .output()
                .is_err()
            {
                return None;
            }
            let lock = RCLONE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let dir = std::env::temp_dir().join(format!(
                "tablenote-rclone-{test}-{}",
                std::process::id()
            ));
            std::fs::remove_dir_all(&dir).ok();
            let root = dir.join("store");
            std::fs::create_dir_all(&root).unwrap();
            let config = dir.join("rclone.conf");
            std::fs::write(
                &config,
                format!("[test]\ntype = alias\nremote = {}\n", root.display()),
            )
            .unwrap();
            *super::TEST_RCLONE_CONFIG.lock().unwrap() = Some(config);
            Some(Self {
                _lock: lock,
                root,
                _dir: dir,
            })
        }
    }

    impl Drop for RcloneTest {
        fn drop(&mut self) {
            *super::TEST_RCLONE_CONFIG.lock().unwrap() = None;
            std::fs::remove_dir_all(self.root.parent().unwrap()).ok();
        }
    }

    #[test]
    fn an_rclone_remote_works_like_a_folder() {
        let Some(test) = RcloneTest::new("roundtrip") else {
            return;
        };
        assert_eq!(rclone_remotes(), vec!["test".to_string()]);
        // An empty remote gets a Tables folder; its label is the remote's name.
        let dir = settle_on_rclone("test").unwrap();
        assert_eq!(dir, rclone_dir("test:Tables"));
        assert_eq!(place(&dir), "test");
        assert!(test.root.join("Tables").is_dir());
        target_write(&dir, "one.table", b"first").unwrap();
        assert_eq!(target_read(&dir, "one.table").unwrap(), "first");
        assert!(target_scan(&dir).unwrap().contains_key("one.table"));
        let stamp_before = target_stamp(&dir, "one.table").unwrap();
        target_write(&dir, "one.table", b"second").unwrap();
        assert_eq!(target_read(&dir, "one.table").unwrap(), "second");
        assert_ne!(target_stamp(&dir, "one.table").unwrap(), stamp_before);
        target_rename(&dir, "one.table", "two.table").unwrap();
        assert!(!target_scan(&dir).unwrap().contains_key("one.table"));
        assert!(target_scan(&dir).unwrap().contains_key("two.table"));
        target_remove(&dir, "two.table").unwrap();
        assert!(target_scan(&dir).unwrap().is_empty());

        // A remote root that already holds tables is used directly.
        let root = rclone_dir("test:");
        target_write(&root, "a.table", b"{}").unwrap();
        assert_eq!(settle_on_rclone("test").unwrap(), root);
        assert_eq!(place(&root), "test");
    }

    #[test]
    fn tables_sync_with_an_rclone_remote() {
        let Some(test) = RcloneTest::new("sync") else {
            return;
        };
        let dir = settle_on_rclone("test").unwrap();
        let mut a = Mac::new();
        a.join(&dir);
        a.sync_now();
        let remote = test.root.join("Tables");
        let read = |id: &str| std::fs::read_to_string(remote.join(format!("{id}.table")));
        assert_eq!(remote.read_dir().unwrap().count(), 4);
        assert!(read("trip").unwrap().contains("\"title\":\"Lisbon in April\""));

        // A local edit reaches the remote.
        a.set("trip", "from a");
        a.sync_now();
        assert!(read("trip").unwrap().contains("from a"));

        // An edit put in the remote from outside arrives in the app.
        let changed = read("trip").unwrap().replace("from a", "from remote");
        std::fs::write(remote.join("trip.table"), changed).unwrap();
        a.sync_now();
        assert_eq!(a.cell("trip"), "from remote");
        assert!(a.app.editing.is_none());

        // Deleting a table locally removes its remote file.
        a.delete("mortgage");
        a.sync_now();
        assert!(!remote.join("mortgage.table").exists());
        assert_eq!(remote.read_dir().unwrap().count(), 3);

        // Removing a table remotely removes it here.
        std::fs::remove_file(remote.join("books.table")).unwrap();
        a.sync_now();
        assert!(a.doc("books").is_none());
    }

    #[test]
    fn quitting_flushes_local_folders_once_within_a_short_budget() {
        use std::time::{Duration, Instant};

        let mut app = App::with(Prefs::memory());
        let (worker, inbox) = channel();
        app.link.worker = Some(worker);
        app.link.folders.push(Folder {
            path: rclone_dir("test:Tables"),
            synced: Synced::new(),
            trouble: None,
        });
        // A remote-only setup doesn't wait for rclone or message the worker at all.
        let started = Instant::now();
        app.flush();
        assert!(started.elapsed() < Duration::from_millis(40));
        assert!(inbox.try_recv().is_err());

        // With a local folder and a busy worker, the wait is bounded to the short budget.
        app.link.left = false;
        app.link.folders.push(Folder {
            path: PathBuf::from("/tmp/tablenote-flush-local"),
            synced: Synced::new(),
            trouble: None,
        });
        let started = Instant::now();
        app.flush();
        let waited = started.elapsed();
        assert!(waited >= FLUSH);
        assert!(waited < FLUSH + Duration::from_millis(200), "waited {waited:?}");
        assert!(inbox.try_recv().is_ok());

        // on_close and on_quit both call leave; the second flush is a no-op.
        let started = Instant::now();
        app.flush();
        assert!(started.elapsed() < Duration::from_millis(30));
        assert!(inbox.try_recv().is_err());
    }

    #[test]
    fn directories_are_grouped_and_named_without_a_counter() {
        let Some(_test) = RcloneTest::new("menu") else {
            return;
        };
        let mut a = Mac::new();
        let local = PathBuf::from("/tmp/tablenote-menu-local");
        let remote = settle_on_rclone("test").unwrap();
        a.app.add_directory(local.clone(), &mut a.tx);
        a.app.add_directory(remote.clone(), &mut a.tx);
        assert!(a.app.select_directory(Some(local), &mut a.tx));
        assert_eq!(a.app.place(), "tablenote-menu-local");
        assert!(!a.app.active_is_remote());
        assert!(a.app.select_directory(Some(remote.clone()), &mut a.tx));
        assert_eq!(a.app.place(), "test");
        assert!(a.app.active_is_remote());

        let menu = a.app.place_menu();
        let mut order = Vec::new();
        let mut remote_picker = None;
        for entry in menu.entries() {
            match entry {
                rune::PopupEntry::Item(item) => {
                    order.push((
                        item.id().to_string(),
                        item.title().to_string(),
                        item.is_enabled(),
                    ));
                }
                rune::PopupEntry::Submenu { title, menu, .. } if title == "Add Remote Directory" => {
                    remote_picker = Some(
                        menu.entries()
                            .iter()
                            .filter_map(|entry| match entry {
                                rune::PopupEntry::Item(item) => Some(item.title().to_string()),
                                _ => None,
                            })
                            .collect::<Vec<_>>(),
                    );
                }
                _ => {}
            }
        }
        let pos = |id: &str| order.iter().position(|(got, _, _)| got == id).unwrap();
        assert!(pos("heading:local") < pos("dir:local"));
        assert!(pos("dir:local") < pos("dir:0"));
        assert!(pos("dir:0") < pos("heading:remote"));
        assert!(pos("heading:remote") < pos("dir:1"));
        assert!(!order[pos("heading:local")].2);
        assert!(!order[pos("heading:remote")].2);
        assert_eq!(order[pos("heading:local")].1, "Local Directories");
        assert_eq!(order[pos("heading:remote")].1, "Remote Directories");
        assert_eq!(order[pos("folder")].1, "Add Local Directory…");
        assert_eq!(order[pos("dir:1")].1, "test");
        assert!(order.iter().all(|(_, title, _)| !title.contains("dirs)")));
        assert!(order.iter().all(|(id, _, _)| id != "Add rclone Remote"));
        let remotes = remote_picker.expect("Add Remote Directory submenu");
        assert!(remotes.iter().any(|r| r == "test"));
    }

    #[test]
    fn picking_a_drive_makes_a_folder_and_picking_that_folder_reuses_it() {
        let shared = Shared::new("pick");
        let dir = settle_on(&shared.0).unwrap();
        assert_eq!(dir, shared.0.join("Tables"));
        assert_eq!(settle_on(&shared.0).unwrap(), dir);
        assert_eq!(settle_on(&dir).unwrap(), dir);
        assert!(settle_on(&shared.0.join("gone")).is_err());
        let at = |p: &str| place(Path::new(p));
        assert_eq!(
            at("/Users/t/Library/CloudStorage/GoogleDrive-t@x.com/My Drive/Tables"),
            "Google Drive"
        );
        assert_eq!(
            at("/Users/t/Library/Mobile Documents/com~apple~CloudDocs/Tables"),
            "iCloud Drive"
        );
        assert_eq!(at("/Users/t/Dropbox (Work)/Tables"), "Dropbox (Work)");
    }
}
