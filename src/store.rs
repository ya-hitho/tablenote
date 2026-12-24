//! The tables a person keeps, saved as they work: a preferences file natively, `localStorage` in
//! a browser.

use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;

use rune::prefs::Prefs;
use serde::{Deserialize, Serialize};

use crate::engine::{Cell, Pos, Rect, Sheet, Style};
#[cfg(not(target_arch = "wasm32"))]
use crate::sync::Synced;

pub struct Doc {
    pub id: String,
    pub title: String,
    /// The directory the table belongs to, or `None` for the local default.
    pub dir: Option<PathBuf>,
    /// Whether the table is pinned at the top of its directory.
    pub pinned: bool,
    /// Milliseconds since 1970, UTC.
    pub modified: i64,
    pub sheet: Sheet,
    pub undo: Vec<(Sheet, Selection)>,
    pub redo: Vec<(Sheet, Selection)>,
    pub sel: Selection,
}

/// The active cell, and the opposite corner of the rectangle selected from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub active: Pos,
    pub far: Pos,
}

impl Selection {
    pub const fn cell(p: Pos) -> Self {
        Self { active: p, far: p }
    }

    pub fn rect(&self) -> crate::engine::Rect {
        crate::engine::Rect::new(self.active, self.far)
    }
}

impl Doc {
    pub fn new(id: String, title: String, modified: i64, sheet: Sheet) -> Self {
        Self {
            id,
            title,
            dir: None,
            pinned: false,
            modified,
            sheet,
            undo: Vec::new(),
            redo: Vec::new(),
            sel: Selection::cell(Pos::new(0, 0)),
        }
    }

    /// Selects as much of `sel` as is on the sheet.
    pub fn select(&mut self, sel: Selection) {
        let (cols, rows) = (self.sheet.cols(), self.sheet.rows());
        let clamp = |p: Pos| Pos::new(p.col.min(cols - 1), p.row.min(rows - 1));
        self.sel = Selection {
            active: clamp(sel.active),
            far: clamp(sel.far),
        };
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A table as written to disk.
#[derive(Clone, Serialize, Deserialize)]
pub struct Saved {
    pub title: String,
    pub modified: i64,
    #[serde(default)]
    pub pinned: bool,
    /// Old files wrote whether the first row was kept; read it as one frozen row.
    #[serde(default, skip_serializing_if = "is_false")]
    header: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    frozen_rows: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    frozen_cols: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    bold_grid: bool,
    widths: Vec<(u32, f32)>,
    #[serde(default)]
    heights: Vec<(u32, f32)>,
    #[serde(default)]
    merges: Vec<(u32, u32, u32, u32)>,
    cells: Vec<(u32, u32, String, Style)>,
}

impl Saved {
    pub fn of(doc: &Doc) -> Self {
        Self {
            title: doc.title.clone(),
            modified: doc.modified,
            pinned: doc.pinned,
            header: false,
            frozen_rows: doc.sheet.frozen_rows,
            frozen_cols: doc.sheet.frozen_cols,
            bold_grid: doc.sheet.bold_grid,
            widths: doc.sheet.widths().iter().map(|(c, w)| (*c, *w)).collect(),
            heights: doc.sheet.heights().iter().map(|(r, h)| (*r, *h)).collect(),
            merges: doc
                .sheet
                .merges()
                .values()
                .map(|m| (m.min.col, m.min.row, m.max.col, m.max.row))
                .collect(),
            cells: doc
                .sheet
                .cells()
                .iter()
                .map(|(p, c)| (p.col, p.row, c.input.to_string(), c.style))
                .collect(),
        }
    }

    pub fn parse(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }

    pub fn json(&self) -> String {
        serde_json::to_string(self).expect("a table has no maps with odd keys")
    }

    pub fn sheet(self) -> Sheet {
        let mut sheet = Sheet::default();
        let rows = if self.frozen_rows == 0 && self.header {
            1
        } else {
            self.frozen_rows
        };
        sheet.set_freeze(rows, self.frozen_cols);
        sheet.bold_grid = self.bold_grid;
        for (col, w) in self.widths {
            sheet.set_width(col, w);
        }
        for (row, h) in self.heights {
            sheet.set_row_height(row, h);
        }
        for (col, row, input, style) in self.cells {
            sheet.put(
                Pos::new(col, row),
                Cell {
                    input: input.into(),
                    style,
                },
            );
        }
        for (c0, r0, c1, r1) in self.merges {
            let r = Rect::new(
                Pos::new(c0.min(crate::engine::refs::MAX_COLS - 1), r0.min(crate::engine::refs::MAX_ROWS - 1)),
                Pos::new(c1.min(crate::engine::refs::MAX_COLS - 1), r1.min(crate::engine::refs::MAX_ROWS - 1)),
            );
            sheet.add_merge(r);
        }
        sheet
    }
}

const IDS: &str = "tablenote";

fn key(id: &str) -> String {
    format!("table.{id}")
}

pub fn load(prefs: &Prefs) -> Option<Vec<Doc>> {
    let ids: String = prefs.get(IDS)?;
    let docs = ids.split_whitespace().filter_map(|id| {
        let saved = Saved::parse(&prefs.get::<String>(&key(id))?)?;
        let (title, modified, pinned) = (saved.title.clone(), saved.modified, saved.pinned);
        let mut doc = Doc::new(id.into(), title, modified, saved.sheet());
        doc.dir = load_dir(prefs, id);
        doc.pinned = pinned;
        Some(doc)
    });
    Some(docs.collect())
}

pub fn save(prefs: &mut Prefs, doc: &Doc) -> bool {
    prefs.set(&key(&doc.id), &Saved::of(doc).json()).is_ok()
}

/// Every table as written, by id.
#[cfg(not(target_arch = "wasm32"))]
pub fn raw(prefs: &Prefs) -> BTreeMap<String, String> {
    let ids: String = prefs.get(IDS).unwrap_or_default();
    ids.split_whitespace()
        .filter_map(|id| Some((id.to_string(), prefs.get(&key(id))?)))
        .collect()
}

fn dir_key(id: &str) -> String {
    format!("dir.{id}")
}

/// Where a table belongs, saved apart from the table's own file so other computers keep their
/// own paths.
pub fn load_dir(prefs: &Prefs, id: &str) -> Option<PathBuf> {
    prefs
        .get::<String>(&dir_key(id))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn save_dir(prefs: &mut Prefs, id: &str, dir: Option<&Path>) {
    match dir {
        Some(dir) => {
            prefs
                .set(&dir_key(id), &dir.to_string_lossy().into_owned())
                .ok();
        }
        None => {
            prefs.remove(&dir_key(id)).ok();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
const FOLDER: &str = "folder";
#[cfg(not(target_arch = "wasm32"))]
const SYNCED: &str = "synced";
#[cfg(not(target_arch = "wasm32"))]
const DIRECTORIES: &str = "directories";

#[cfg(not(target_arch = "wasm32"))]
#[derive(Serialize, Deserialize, Default)]
struct StoredFolders {
    #[serde(default)]
    folders: Vec<StoredFolder>,
    #[serde(default)]
    active: Option<PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Serialize, Deserialize)]
struct StoredFolder {
    path: PathBuf,
    #[serde(default)]
    synced: Synced,
}

/// The folder tables are kept in step with, and what was last agreed with it. The last flag says
/// this came from the old one-folder setting and its tables should be placed there.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_links(prefs: &Prefs) -> (Vec<(PathBuf, Synced)>, Option<PathBuf>, bool) {
    if let Some(text) = prefs.get::<String>(DIRECTORIES)
        && let Ok(saved) = serde_json::from_str::<StoredFolders>(&text)
    {
        let folders = saved
            .folders
            .into_iter()
            .map(|f| (f.path, f.synced))
            .collect();
        return (folders, saved.active, false);
    }
    let synced = prefs.get::<String>(SYNCED);
    let synced = synced.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    match prefs.get::<String>(FOLDER).map(PathBuf::from) {
        Some(path) => (vec![(path.clone(), synced)], Some(path), true),
        None => (Vec::new(), None, false),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_links(prefs: &mut Prefs, folders: &[(PathBuf, Synced)], active: Option<&Path>) {
    let saved = StoredFolders {
        folders: folders
            .iter()
            .map(|(path, synced)| StoredFolder {
                path: path.clone(),
                synced: synced.clone(),
            })
            .collect(),
        active: active.map(Path::to_path_buf),
    };
    prefs
        .set(
            DIRECTORIES,
            &serde_json::to_string(&saved).unwrap_or_default(),
        )
        .ok();
    prefs.remove(FOLDER).ok();
    prefs.remove(SYNCED).ok();
}

pub fn save_ids(prefs: &mut Prefs, docs: &[Doc]) -> bool {
    let ids: Vec<&str> = docs.iter().map(|d| d.id.as_str()).collect();
    prefs.set(IDS, &ids.join(" ")).is_ok()
}

pub fn remove(prefs: &mut Prefs, id: &str) -> bool {
    prefs.remove(&dir_key(id)).ok();
    prefs.remove(&key(id)).is_ok()
}

/// A deleted table, kept for a while in case it's wanted back.
pub struct Deleted {
    pub doc: Doc,
    /// When it was deleted, in milliseconds since 1970.
    pub at: i64,
}

/// The deleted tables, which keep their saved copies under the same keys as the others.
const DELETED: &str = "deleted";
/// How long a deleted table is kept.
pub const KEEP_MS: i64 = 30 * 86_400_000;

/// The deleted tables, newest first. Ones kept their full time are deleted for good.
pub fn load_deleted(prefs: &mut Prefs, now: i64) -> Vec<Deleted> {
    let list: String = prefs.get(DELETED).unwrap_or_default();
    let live: String = prefs.get(IDS).unwrap_or_default();
    let mut kept = Vec::new();
    for item in list.split_whitespace() {
        let Some((id, at)) = item.split_once(':') else {
            continue;
        };
        // One that came back from elsewhere is in the list again.
        if live.split_whitespace().any(|l| l == id) {
            continue;
        }
        let at = at.parse().unwrap_or(now);
        let saved = prefs.get::<String>(&key(id)).and_then(|s| Saved::parse(&s));
        match saved {
            Some(saved) if now - at < KEEP_MS => {
                let (title, modified, pinned) =
                    (saved.title.clone(), saved.modified, saved.pinned);
                let mut doc = Doc::new(id.into(), title, modified, saved.sheet());
                doc.dir = load_dir(prefs, id);
                doc.pinned = pinned;
                kept.push(Deleted { doc, at });
            }
            _ => drop(remove(prefs, id)),
        }
    }
    save_deleted(prefs, &kept);
    kept
}

pub fn save_deleted(prefs: &mut Prefs, deleted: &[Deleted]) -> bool {
    let list: Vec<String> = (deleted.iter())
        .map(|d| format!("{}:{}", d.doc.id, d.at))
        .collect();
    prefs.set(DELETED, &list.join(" ")).is_ok()
}
