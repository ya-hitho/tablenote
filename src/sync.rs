//! Keeps the tables in step with a folder, such as one Dropbox or iCloud Drive carries between
//! Macs. Each table is one file there.
//!
//! The app always works from its own copy, so it opens at once and works offline. A thread
//! compares that copy with the folder and with what the two last agreed on, which tells an edit
//! here from an edit there. A table changed on both sides is kept twice.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, SystemTime};

use rune::{AppHandle, PopupItem, PopupMenu, Tx};

use crate::app::{App, now_ms};
use crate::samples;
use crate::store::{self, Saved};

const EXT: &str = "table";
/// How often the folder is checked for changes from elsewhere.
const TICK: Duration = Duration::from_secs(2);
/// How long a changed folder must hold still before it's read, so half-copied files aren't.
const SETTLE: Duration = Duration::from_millis(700);
/// How long quitting waits for the last edits to reach the folder.
const FLUSH: Duration = Duration::from_secs(2);

/// What each table held, as a hash, when this Mac and the folder last agreed.
pub type Synced = BTreeMap<String, u64>;

/// The app's side of the connection.
#[derive(Default)]
pub struct Link {
    pub dir: Option<PathBuf>,
    /// Why the folder can't be used right now.
    pub trouble: Option<String>,
    synced: Synced,
    worker: Option<Sender<Msg>>,
}

enum Msg {
    /// The tables as saved, after any change to them. `None` when there is no folder.
    Saved(Option<Snapshot>),
    /// Keep tables in this folder, or a new one inside it.
    Choose(PathBuf),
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

type Stamp = (Option<SystemTime>, u64);

/// The worker's side: what it has seen in the folder.
#[derive(Default)]
pub struct Syncer {
    seen: BTreeMap<String, Stamp>,
    /// Files as last read, with the stamp they had. `None` for one that can't be read.
    files: BTreeMap<String, (Stamp, Option<Saved>)>,
    synced: Synced,
    trouble: Option<String>,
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
        self.again = false;
        let before = (self.synced.clone(), self.trouble.clone());
        let changes = match self.compare(snap, now) {
            Ok(changes) => changes,
            Err(e) => {
                self.trouble = Some(explain(&e).into());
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

    fn compare(&mut self, snap: &Snapshot, now: bool) -> io::Result<Vec<Change>> {
        let found = scan(&snap.dir)?;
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
                std::fs::remove_file(file(&snap.dir, &id))?;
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
                files.insert(id.to_string(), (*stamp, None));
                continue;
            }
            let id = stem(name);
            let kept = self.files.remove(id);
            let entry = kept
                .filter(|(s, f)| s == stamp && f.is_some())
                .unwrap_or_else(|| {
                    let text = std::fs::read_to_string(dir.join(name)).ok();
                    (*stamp, text.as_deref().and_then(Saved::parse))
                });
            files.insert(id.to_string(), entry);
        }
        self.files = files;
    }

    /// Gives files that aren't named for an id, such as `budget (conflicted copy).table`, a table
    /// of their own. Every Mac picks the same name, so they don't each make one.
    fn adopt_strays(&mut self, dir: &Path) -> io::Result<bool> {
        let mut any = false;
        for name in self.seen.keys().filter(|n| !n.starts_with('.')) {
            let was = stem(name);
            let id = tidy_id(was);
            if id == was || id.is_empty() {
                continue;
            }
            let from = dir.join(name);
            let Some(mut saved) =
                (std::fs::read_to_string(&from).ok()).and_then(|t| Saved::parse(&t))
            else {
                continue;
            };
            let to = file(dir, &id);
            if !to.exists() {
                saved.title = copy_title(&saved.title);
                write_whole(&to, saved.json().as_bytes())?;
            }
            std::fs::remove_file(&from)?;
            any = true;
        }
        Ok(any)
    }

    /// Whether a file is still as it was when compared.
    fn unchanged(&mut self, dir: &Path, id: &str) -> bool {
        let same = stamp(&file(dir, id)).ok().as_ref() == self.seen.get(&name(id));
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
        let path = file(dir, id);
        write_whole(&path, json.as_bytes())?;
        let stamp = stamp(&path)?;
        self.seen.insert(name(id), stamp);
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

fn file(dir: &Path, id: &str) -> PathBuf {
    dir.join(name(id))
}

fn stamp(path: &Path) -> io::Result<Stamp> {
    let meta = std::fs::metadata(path)?;
    Ok((meta.modified().ok(), meta.len()))
}

/// The table files in a folder.
fn scan(dir: &Path) -> io::Result<BTreeMap<String, Stamp>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let table = match name.strip_prefix('.') {
            Some(rest) => rest.ends_with(&format!(".{EXT}.icloud")),
            None => name.ends_with(&format!(".{EXT}")),
        };
        if table && let Ok(stamp) = stamp(&entry.path()) {
            found.insert(name, stamp);
        }
    }
    Ok(found)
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

fn explain(e: &io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::NotFound => "Folder not found",
        io::ErrorKind::PermissionDenied => "No permission for this folder",
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "The disk is full",
        _ => "Can’t use this folder right now",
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
    let mut snap: Option<Snapshot> = None;
    let mut syncer = Syncer::default();
    loop {
        // Without a folder there is nothing to watch, and the thread sleeps.
        let first = if snap.is_none() {
            inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            inbox.recv_timeout(if syncer.again { SETTLE } else { TICK })
        };
        let mut flushed = Vec::new();
        let mut next = match first {
            Ok(msg) => Some(msg),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        while let Some(msg) = next {
            match msg {
                Msg::Saved(new) => {
                    let dir = |s: &Option<Snapshot>| s.as_ref().map(|s| s.dir.clone());
                    if dir(&new) != dir(&snap) {
                        let synced = new.as_ref().map(|s| s.synced.clone());
                        syncer = Syncer::new(synced.unwrap_or_default());
                    }
                    snap = new;
                }
                Msg::Choose(picked) => {
                    let dir = settle_on(&picked);
                    app.update(move |app, _| match dir {
                        Ok(dir) => app.keep_in(Some(dir)),
                        Err(e) => app.link.trouble = Some(explain(&e).into()),
                    });
                }
                Msg::Flush(done) => flushed.push(done),
            }
            next = inbox.try_recv().ok();
        }
        let Some(current) = &snap else { continue };
        let work = syncer.round(current, !flushed.is_empty());
        if !flushed.is_empty() {
            // The app is quitting and waiting. What it has yet to take, it takes next time.
            for done in flushed {
                done.send(()).ok();
            }
            continue;
        }
        if let Some(work) = work {
            let (send, reply) = channel();
            app.update(move |app, tx| drop(send.send(app.absorb(work, tx))));
            match reply.recv_timeout(Duration::from_secs(10)) {
                Ok((done, all)) => {
                    syncer.accepted(&done);
                    syncer.again |= !all;
                }
                Err(_) => syncer.again = true,
            }
        }
    }
}

impl App {
    /// Tells the worker about the tables as just saved.
    pub fn tables_saved(&self) {
        if let Some(worker) = &self.link.worker {
            worker.send(Msg::Saved(self.snapshot())).ok();
        }
    }

    pub fn snapshot(&self) -> Option<Snapshot> {
        Some(Snapshot {
            dir: self.link.dir.clone()?,
            synced: self.link.synced.clone(),
            tables: store::raw(&self.prefs),
        })
    }

    /// Waits, briefly, for edits to reach the folder before quitting.
    pub fn flush(&self) {
        if let (Some(worker), Some(_)) = (&self.link.worker, &self.link.dir) {
            let (done, wait) = channel();
            if worker.send(Msg::Flush(done)).is_ok() {
                wait.recv_timeout(FLUSH).ok();
            }
        }
    }

    /// Keeps tables in step with `dir`, or only on this computer. Files in a folder it leaves
    /// stay there for other computers that use it.
    pub fn keep_in(&mut self, dir: Option<PathBuf>) {
        self.link.trouble = None;
        if dir == self.link.dir {
            return;
        }
        // Samples nobody has touched give way to whatever the folder has.
        self.link.synced = samples::all(now_ms())
            .iter()
            .filter(|sample| {
                (self.docs.iter())
                    .any(|d| d.id == sample.id && hash(&Saved::of(d)) == hash(&Saved::of(sample)))
            })
            .map(|d| (d.id.clone(), hash(&Saved::of(d))))
            .collect();
        self.link.dir = dir;
        store::save_link(&mut self.prefs, self.link.dir.as_deref(), &self.link.synced);
        self.tables_saved();
    }

    pub fn load_link(&mut self) {
        (self.link.dir, self.link.synced) = store::load_link(&self.prefs);
    }

    /// Takes in what changed in the folder. Returns what it made of each table, and whether that
    /// was everything.
    pub fn absorb(&mut self, work: Work, tx: &mut Tx) -> (Vec<(String, Option<u64>)>, bool) {
        if self.link.dir.as_ref() != Some(&work.dir) {
            return (Vec::new(), true);
        }
        let mut done = Vec::new();
        let total = work.changes.len();
        let saved = store::raw(&self.prefs);
        for change in work.changes {
            let id = &change.id;
            let busy = self.doc().id == *id && (self.editing.is_some() || self.is_renaming());
            let stale = self.is_unsaved(id) || saved.get(id) != change.had.as_ref();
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
                    self.take(id, there);
                    Some(hash)
                }
                To::KeepBoth(there) => {
                    if let Some(d) = self.docs.iter().find(|d| d.id == *id) {
                        let (title, sheet) = (copy_title(&d.title), d.sheet.clone());
                        self.add_doc(&title, sheet);
                        store::save(&mut self.prefs, &self.docs[0]);
                    }
                    let hash = hash(&there);
                    self.take(id, there);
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
        self.link.synced = work.synced;
        for (id, hash) in &done {
            match hash {
                Some(h) => self.link.synced.insert(id.clone(), *h),
                None => self.link.synced.remove(id),
            };
        }
        self.link.trouble = work.trouble;
        store::save_link(&mut self.prefs, self.link.dir.as_deref(), &self.link.synced);
        self.tables_saved();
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

    pub fn place(&self) -> String {
        (self.link.dir.as_deref()).map_or_else(|| self.local_place(), place)
    }

    pub fn place_menu(&self) -> PopupMenu {
        let here = self.link.dir.as_deref();
        let within = |root: &Path| here.is_some_and(|dir| dir.starts_with(root));
        let drives = drives();
        let local = format!("Local Default ({})", self.local_place());
        let mut menu = PopupMenu::new()
            .item(PopupItem::new("local", local).checked(here.is_none()))
            .separator();
        for (name, root) in &drives {
            let id = format!("drive:{}", root.display());
            menu = menu.item(PopupItem::new(id, name).checked(within(root)));
        }
        if let Some(dir) = here.filter(|_| !drives.iter().any(|(_, root)| within(root))) {
            menu = menu.item(PopupItem::new("same", place(dir)).checked(true));
        }
        menu = menu.item(PopupItem::new("folder", "Choose Folder…"));
        if here.is_some() {
            menu = menu
                .separator()
                .item(PopupItem::new("show-folder", "Show Folder"));
        }
        menu
    }

    pub fn pick_place(&mut self, id: &str, tx: &mut Tx) {
        self.settle(tx);
        match id {
            "local" => self.keep_in(None),
            "folder" => {
                let options = rune::FileDialogOptions {
                    title: "Keep tables in a folder".into(),
                    confirm_label: Some("Keep Tables Here".into()),
                    ..Default::default()
                };
                tx.open_folder(options, |s: &mut Self, picked, _| {
                    if let Ok(Some(dir)) = picked {
                        s.choose(dir);
                    }
                });
            }
            "show-folder" => {
                if let Some(dir) = &self.link.dir {
                    let opener = if cfg!(target_os = "macos") {
                        "open"
                    } else {
                        "xdg-open"
                    };
                    std::process::Command::new(opener).arg(dir).spawn().ok();
                }
            }
            _ => {
                if let Some(root) = id.strip_prefix("drive:").map(PathBuf::from)
                    && !(self.link.dir.as_ref()).is_some_and(|dir| dir.starts_with(&root))
                {
                    self.choose(root);
                }
            }
        }
    }

    fn choose(&self, dir: PathBuf) {
        if let Some(worker) = &self.link.worker {
            worker.send(Msg::Choose(dir)).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use rune::prefs::Prefs;

    use super::*;
    use crate::engine::{Pos, Sheet};
    use crate::store::Doc;

    /// One computer: its app and its worker, run by hand.
    struct Mac {
        app: App,
        syncer: Syncer,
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
                syncer: Syncer::default(),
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

        /// Loses everything the worker had in memory.
        fn restart(&mut self) {
            self.app.load_link();
            self.syncer = Syncer::new(self.app.link.synced.clone());
        }

        fn round(&mut self) {
            let snap = self.app.snapshot().unwrap();
            if let Some(work) = self.syncer.round(&snap, false) {
                let (done, _) = self.app.absorb(work, &mut self.tx);
                self.syncer.accepted(&done);
            }
        }

        fn sync(&mut self) {
            self.app.save();
            for _ in 0..4 {
                self.round();
            }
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
        assert_eq!(a.app.link.trouble.as_deref(), Some("Folder not found"));
        assert!(!shared.0.exists());

        std::fs::rename(&away, &shared.0).unwrap();
        a.sync();
        assert_eq!(a.app.link.trouble, None);
        assert_eq!(Mac::joined(&shared).cell("trip"), "offline");

        for name in shared.files() {
            std::fs::remove_file(shared.0.join(name)).unwrap();
        }
        a.sync();
        assert_eq!((a.app.docs.len(), shared.files().len()), (4, 4));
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
            assert!(mac.app.link.trouble.is_some());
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
