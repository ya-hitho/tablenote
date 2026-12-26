//! Commands from keys, menus and the toolbar, and moving around the grid.

use rune::{Key, KeyEvent, PopupItem, PopupMenu, Tx};

use crate::app::{App, Clip, Popover};
use crate::edit::Place;
use crate::engine::{
    Cell, DateStyle, Format, HAlign, Pos, Rect, Splice, Style, Tint, Value, col_name, delimited,
};
use crate::grid;
use crate::money::Money;
use crate::store::Selection;
use crate::theme::ThemeMode;

impl App {
    pub fn select(&mut self, active: Pos, far: Pos) {
        self.doc_mut().select(Selection { active, far });
        self.popover = None;
    }

    /// Moves the active cell, or the selection's far corner when extending.
    pub fn go(&mut self, step: (i32, i32), extend: bool, tx: &mut Tx) {
        let sel = self.sel();
        let sheet = self.sheet();
        let start = if extend { sel.far } else { sel.active };
        let mut to = grid::step(sheet, start, step);
        let mut active = to;
        if extend {
            to = grid::extent_point(sheet, to, sel.active);
            active = sel.active;
        } else if let Some(m) = sheet.merge_at(to) {
            active = m.min;
            to = m.max;
        }
        self.select(active, to);
        self.tab_from = None;
        if extend {
            grid::reveal_axes(
                self,
                to,
                to.col != sel.far.col,
                to.row != sel.far.row,
                tx,
            );
        } else {
            grid::reveal(self, active, tx);
        }
    }

    /// Jumps to the end of the run of filled cells, as Command-arrow does.
    fn jump(&mut self, step: (i32, i32), extend: bool, tx: &mut Tx) {
        let sel = self.sel();
        let sheet = self.sheet();
        let filled = |p: Pos| !sheet.input(p).is_empty();
        let mut p = if extend { sel.far } else { sel.active };
        let first = grid::step(sheet, p, step);
        let within = filled(p) && filled(first);
        p = first;
        loop {
            let next = grid::step(sheet, p, step);
            if next == p || (within && !filled(next)) || (!within && filled(p)) {
                break;
            }
            p = next;
        }
        self.select(if extend { sel.active } else { p }, p);
        if extend {
            grid::reveal_axes(
                self,
                p,
                p.col != sel.far.col,
                p.row != sel.far.row,
                tx,
            );
        } else {
            grid::reveal(self, p, tx);
        }
    }

    /// After Return: down a row, back to where a run of Tabs began.
    pub fn next_row(&mut self, back: bool, tx: &mut Tx) {
        let from = self.tab_from.take();
        if let Some(col) = from.filter(|_| !back) {
            let row = self.sel().active.row;
            self.select(Pos::new(col, row), Pos::new(col, row));
        }
        self.go((0, if back { -1 } else { 1 }), false, tx);
    }

    pub fn next_col(&mut self, back: bool, tx: &mut Tx) {
        let from = self.tab_from.unwrap_or(self.sel().active.col);
        self.go((if back { -1 } else { 1 }, 0), false, tx);
        self.tab_from = Some(from);
    }

    /// Keys no text field took.
    pub fn key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.swipe.close();
        let (shift, cmd) = (ev.mods.shift, ev.mods.cmd);
        if let Key::Command(c) = &ev.key {
            let id = match (c, shift) {
                ('n', false) => "new",
                ('=', _) | ('+', _) => "zoom-in",
                ('-', _) | ('_', _) => "zoom-out",
                ('0', _) => "zoom-reset",
                ('\\', _) => "sidebar",
                _ if tx.text_focused() => return false,
                ('o', false) => "import",
                ('e', true) => "export",
                ('z', false) => "undo",
                ('z', true) | ('y', _) => "redo",
                ('c', true) => "copy-values",
                ('c', false) => "copy",
                ('x', _) => "cut",
                ('b', _) => "bold",
                ('i', _) => "italic",
                ('d', _) => "fill-down",
                ('r', _) => "fill-right",
                ('a', _) => "select-all",
                _ => return false,
            };
            return self.command(id, tx);
        }
        if tx.text_focused() || self.editing.is_some() {
            return false;
        }
        if let Some(step) = grid::arrow(&ev.key) {
            if cmd {
                self.jump(step, shift, tx);
            } else {
                self.go(step, shift, tx);
            }
            return true;
        }
        let page = grid::page_rows(self);
        match &ev.key {
            Key::Text(t) if !cmd && !ev.mods.ctrl && !t.chars().any(char::is_control) => {
                self.begin_edit(Place::Cell, Some(t), tx);
            }
            Key::Enter | Key::Function(2) => self.begin_edit(Place::Cell, None, tx),
            Key::Tab => self.next_col(shift, tx),
            Key::Backspace | Key::Delete => return self.command("clear", tx),
            Key::PageDown => self.go((0, page), shift, tx),
            Key::PageUp => self.go((0, -page), shift, tx),
            Key::Home => self.go((-(crate::engine::refs::MAX_COLS as i32), 0), shift, tx),
            Key::Escape if self.popover.is_some() => self.popover = None,
            Key::Escape if self.showing_deleted => self.showing_deleted = false,
            Key::Escape => self.clip = None,
            _ => return false,
        }
        true
    }

    /// Runs a named command. Menus, keys and the toolbar all come here.
    pub fn command(&mut self, id: &str, tx: &mut Tx) -> bool {
        self.popover = None;
        // These leave a cell being edited as it is.
        match id {
            "sidebar" => {
                self.sidebar = !self.sidebar;
                return true;
            }
            "zoom-in" | "zoom-out" | "zoom-reset" => {
                let delta = match id {
                    "zoom-in" => 5,
                    "zoom-out" => -5,
                    _ => 100 - self.zoom as i32,
                };
                self.zoom_by(delta, tx);
                return true;
            }
            "theme-system" | "theme-light" | "theme-dark" | "theme-dark-light" => {
                let theme = match id {
                    "theme-light" => ThemeMode::Light,
                    "theme-dark" => ThemeMode::Dark,
                    "theme-dark-light" => ThemeMode::DarkLight,
                    _ => ThemeMode::System,
                };
                self.set_theme(theme, tx);
                return true;
            }
            "deleted" => {
                self.swipe.close();
                self.sidebar = true;
                self.showing_deleted =
                    !self.showing_deleted && self.deleted_in_active_dir() > 0;
                return true;
            }
            #[cfg(unix)]
            "agents" => {
                // The panel opens from the sidebar.
                self.sidebar = true;
                self.connect.look();
                self.popover = Some(Popover::Agents);
                return true;
            }
            "sum" | "average" | "count" | "min" | "max" if self.editing.is_none() => {
                self.total(id, tx);
                return true;
            }
            _ => self.commit(tx),
        }
        let r = self.sel().rect();
        let rows = |at, count| Splice {
            cols: false,
            at,
            count,
        };
        let cols = |at, count| Splice {
            cols: true,
            at,
            count,
        };
        let (w, h) = (i64::from(r.cols()), i64::from(r.rows()));
        match id {
            "new" => self.new_doc("", Default::default(), tx),
            "undo" | "redo" => self.undo(tx, id == "redo"),
            "copy" | "cut" => self.copy(id == "cut", tx),
            "copy-values" => self.copy_values(tx),
            "paste" => tx.request_paste(),
            "clear" => self.change(tx, |s| s.clear(r)),
            "clear-style" => self.change(tx, |s| s.restyle(r, |st| *st = Style::default())),
            "select-all" => {
                let last = Pos::new(self.sheet().cols() - 1, self.sheet().rows() - 1);
                self.select(Pos::new(0, 0), last);
            }
            "bold" => {
                let on = !self.style().bold;
                self.restyle(tx, move |st| st.bold = on);
            }
            "italic" => {
                let on = !self.style().italic;
                self.restyle(tx, move |st| st.italic = on);
            }
            "left" => self.align(HAlign::Left, tx),
            "center" => self.align(HAlign::Center, tx),
            "right" => self.align(HAlign::Right, tx),
            "auto" => self.format(Format::Auto, tx),
            "number" => self.format(Format::Number, tx),
            "currency" => self.format(Format::Currency, tx),
            "accounting" => self.format(Format::Accounting, tx),
            "percent" => self.format(Format::Percent, tx),
            "date" => self.format(Format::Date, tx),
            "date-short" => self.date_style(DateStyle::Short, tx),
            "date-medium" => self.date_style(DateStyle::Medium, tx),
            "date-long" => self.date_style(DateStyle::Long, tx),
            "date-iso" => self.date_style(DateStyle::Iso, tx),
            "date-slash" => self.date_style(DateStyle::DayMonthYear, tx),
            "date-month-year" => self.date_style(DateStyle::MonthYear, tx),
            "text" => self.format(Format::Text, tx),
            "more-decimals" => self.decimals(1, tx),
            "fewer-decimals" => self.decimals(-1, tx),
            "wrap" => {
                let on = !self.style().wrap;
                self.restyle(tx, move |st| st.wrap = on);
            }
            "gridlines" => {
                let on = !self.sheet().bold_grid;
                self.change(tx, move |s| s.bold_grid = on);
            }
            "bold-grid" => self.restyle(tx, |st| st.bold_grid = true),
            "unbold-grid" => self.restyle(tx, |st| st.bold_grid = false),
            "merge" => self.toggle_merge(tx),
            "unmerge" => {
                let r = self.sheet().trim(self.sel().rect());
                self.change(tx, |s| {
                    s.unmerge(r);
                });
            }
            "row-above" => self.change(tx, |s| s.splice(rows(r.min.row, h))),
            "row-below" => self.change(tx, |s| s.splice(rows(r.max.row + 1, h))),
            "col-left" => self.change(tx, |s| s.splice(cols(r.min.col, w))),
            "col-right" => self.change(tx, |s| s.splice(cols(r.max.col + 1, w))),
            "delete-rows" => {
                self.change(tx, |s| s.splice(rows(r.min.row, -h)));
                let active = self.sel().active;
                self.select(
                    Pos::new(active.col, r.min.row),
                    Pos::new(active.col, r.min.row),
                );
            }
            "delete-cols" => {
                self.change(tx, |s| s.splice(cols(r.min.col, -w)));
                let active = self.sel().active;
                self.select(
                    Pos::new(r.min.col, active.row),
                    Pos::new(r.min.col, active.row),
                );
            }
            "sort-up" | "sort-down" => self.sort(self.sel().active.col, id == "sort-down", tx),
            "freeze-at" => {
                let p = self.sel().active;
                self.freeze(p.row, p.col, tx);
            }
            "freeze-top-row" => self.freeze(1, 0, tx),
            "freeze-first-column" => self.freeze(0, 1, tx),
            "unfreeze" => self.freeze(0, 0, tx),
            "header" => {
                let rows = if self.sheet().frozen_rows == 0 { 1 } else { 0 };
                let cols = self.sheet().frozen_cols;
                self.freeze(rows, cols, tx);
            }
            "fill-down" => self.fill_edge(true, tx),
            "fill-right" => self.fill_edge(false, tx),
            "copy-csv" => tx.copy(self.csv()),
            #[cfg(not(target_arch = "wasm32"))]
            "import" => self.import(tx),
            #[cfg(not(target_arch = "wasm32"))]
            "export" => self.export(tx),
            #[cfg(not(target_arch = "wasm32"))]
            "export-pdf" => self.export_pdf(tx),
            #[cfg(not(target_arch = "wasm32"))]
            "export-directory-xlsx" => self.export_directory_xlsx(tx),
            #[cfg(not(target_arch = "wasm32"))]
            "folder" => self.pick_place(id, tx),
            "duplicate" => {
                let id = self.doc().id.clone();
                self.duplicate_doc(&id, tx);
            }
            "delete" => {
                let id = self.doc().id.clone();
                self.delete_doc(&id, tx);
            }
            _ => {
                let Some((way, arg)) = id.split_once(':') else {
                    return false;
                };
                let Ok(n) = arg.parse::<u32>() else {
                    return false;
                };
                match way {
                    "sort-up" | "sort-down" => self.sort(n, way == "sort-down", tx),
                    "freeze-rows" => {
                        let cols = self.sheet().frozen_cols;
                        self.freeze(n, cols, tx);
                    }
                    "freeze-cols" => {
                        let rows = self.sheet().frozen_rows;
                        self.freeze(rows, n, tx);
                    }
                    _ => return false,
                }
            },
        }
        true
    }

    /// The active cell's style, which the toolbar shows.
    pub fn style(&self) -> Style {
        self.sheet().style(self.sel().active)
    }

    /// The active cell's format, including one a formula took from its inputs.
    pub fn shown_format(&self) -> Format {
        self.calc
            .values()
            .get(&self.sel().active)
            .map_or(self.style().format, |c| c.format)
    }

    /// How the active cell writes its date.
    pub fn shown_date_style(&self) -> DateStyle {
        self.style().date_style
    }

    fn freeze(&mut self, rows: u32, cols: u32, tx: &mut Tx) {
        self.change(tx, |s| s.set_freeze(rows, cols));
    }

    pub fn restyle(&mut self, tx: &mut Tx, f: impl Fn(&mut Style)) {
        let r = self.sel().rect();
        self.change(tx, |s| s.restyle(r, f));
    }

    /// Merges the selection, or splits it when it is already one merged area.
    fn toggle_merge(&mut self, tx: &mut Tx) {
        let sel = self.sel().rect();
        let r = self.sheet().trim(sel);
        if let Some(m) = self.sheet().merge_at(self.sel().active)
            && (m == sel || m == r)
        {
            self.change(tx, |s| {
                s.unmerge(m);
            });
            return;
        }
        if r.is_single() {
            return;
        }
        self.change(tx, |s| {
            s.merge(r);
        });
        if let Some(m) = self.sheet().merge_at(r.min) {
            self.select(m.min, m.max);
        }
    }

    fn align(&mut self, a: HAlign, tx: &mut Tx) {
        let next = (self.style().align != Some(a)).then_some(a);
        self.restyle(tx, move |st| st.align = next);
    }

    fn format(&mut self, format: Format, tx: &mut Tx) {
        self.restyle(tx, move |st| {
            st.format = format;
            st.decimals = None;
        });
    }

    fn date_style(&mut self, style: DateStyle, tx: &mut Tx) {
        self.restyle(tx, move |st| {
            st.format = Format::Date;
            st.date_style = style;
        });
    }

    pub fn tint(&mut self, fill: bool, tint: Option<Tint>, tx: &mut Tx) {
        self.commit(tx);
        self.restyle(tx, move |st| {
            if fill {
                st.fill = tint
            } else {
                st.color = tint
            }
        });
        self.popover = None;
    }

    fn decimals(&mut self, by: i8, tx: &mut Tx) {
        let style = self.style();
        let format = self.shown_format();
        let shown = self.calc.display(self.sheet(), self.sel().active);
        // Currency and accounting use the locale's decimal mark; the other formats use a dot.
        let mark = match format {
            Format::Currency | Format::Accounting => Money::system().decimal,
            _ => '.',
        };
        let places = match style.decimals {
            Some(d) => d,
            None => shown
                .rsplit_once(mark)
                .map_or(0, |(_, f)| f.bytes().take_while(u8::is_ascii_digit).count())
                as u8,
        };
        let next = (i16::from(places) + i16::from(by)).clamp(0, 10) as u8;
        self.restyle(tx, move |st| st.decimals = Some(next));
    }

    /// Sorts the selected rows by one of their columns, or the rows around a single cell.
    fn sort(&mut self, col: u32, descending: bool, tx: &mut Tx) {
        let sel = self.sel();
        let r = self.sheet().trim(sel.rect());
        let region = if r.rows() > 1 && r.cols() > 1 {
            self.sheet().sort_within(r)
        } else {
            self.sheet().sort_region(Pos::new(col, sel.active.row))
        };
        if let Some(region) = region {
            let values = self.calc.values().clone();
            self.change(tx, |s| s.sort(region, col, descending, &values));
        }
    }

    /// Copies the selection's first row or column over the rest of it, or into a single cell from
    /// its neighbour.
    fn fill_edge(&mut self, down: bool, tx: &mut Tx) {
        let r = self.sel().rect();
        let (src, dst) = if down {
            let top = if r.rows() == 1 {
                r.min.row.saturating_sub(1)
            } else {
                r.min.row
            };
            let row = |a, b| Rect::new(Pos::new(r.min.col, a), Pos::new(r.max.col, b));
            (row(top, top), row(top, r.max.row))
        } else {
            let left = if r.cols() == 1 {
                r.min.col.saturating_sub(1)
            } else {
                r.min.col
            };
            let col = |a, b| Rect::new(Pos::new(a, r.min.row), Pos::new(b, r.max.row));
            (col(left, left), col(left, r.max.col))
        };
        self.change(tx, |s| s.fill(src, dst));
    }

    /// Totals the selection beneath it, or starts a total of the numbers above the active cell.
    fn total(&mut self, id: &str, tx: &mut Tx) {
        let name = id.to_uppercase();
        let r = self.sheet().trim(self.sel().rect());
        let numbers = self.calc.summary(r).numbers;
        if !r.is_single() && numbers > 0 {
            let row = r.max.row + 1;
            let cols: Vec<u32> = (r.min.col..=r.max.col)
                .filter(|c| {
                    self.calc
                        .summary(Rect::new(Pos::new(*c, r.min.row), Pos::new(*c, r.max.row)))
                        .numbers
                        > 0
                })
                .collect();
            self.change(tx, |s| {
                for col in &cols {
                    let above = Rect::new(Pos::new(*col, r.min.row), Pos::new(*col, r.max.row));
                    s.enter(Pos::new(*col, row), &format!("={name}({above})"));
                }
            });
            let to = Pos::new(cols[0], row);
            self.select(to, to);
            grid::reveal(self, to, tx);
            return;
        }
        let at = self.sel().active;
        let number = |row: u32| matches!(self.calc.value(Pos::new(at.col, row)), Value::Num(_));
        let mut top = at.row;
        while top > 0 && number(top - 1) {
            top -= 1;
        }
        if top < at.row {
            let above = Rect::new(Pos::new(at.col, top), Pos::new(at.col, at.row - 1));
            self.begin_edit(Place::Cell, Some(&format!("={name}({above})")), tx);
        } else {
            self.begin_edit(Place::Cell, Some(&format!("={name}(")), tx);
        }
    }

    fn copy(&mut self, cut: bool, tx: &mut Tx) {
        let rect = self.sheet().trim(self.sel().rect());
        let rows = (rect.min.row..=rect.max.row).map(|r| {
            (rect.min.col..=rect.max.col)
                .map(|c| self.calc.display(self.sheet(), Pos::new(c, r)))
                .collect()
        });
        let text = delimited::write(rows, '\t');
        let cells = rect
            .iter()
            .map(|p| self.sheet().cell(p).cloned().unwrap_or_default())
            .collect();
        let merges = self
            .sheet()
            .merges()
            .values()
            .filter(|m| rect.contains(m.min) && rect.contains(m.max))
            .copied()
            .collect();
        tx.copy(text.clone());
        self.clip = Some(Clip {
            text,
            doc: self.doc().id.clone(),
            rect,
            cells,
            merges,
            cut,
        });
    }

    /// Copies the selection's raw values without cell formatting or formulas.
    fn copy_values(&mut self, tx: &mut Tx) {
        let rect = self.sheet().trim(self.sel().rect());
        let rows = (rect.min.row..=rect.max.row).map(|r| {
            (rect.min.col..=rect.max.col)
                .map(|c| crate::engine::value::raw(&self.calc.value(Pos::new(c, r))))
                .collect()
        });
        tx.copy(delimited::write(rows, '\t'));
        self.clip = None;
    }

    pub fn paste(&mut self, text: &str, tx: &mut Tx) {
        self.commit(tx);
        let at = self.sel().rect();
        // Line endings may come back changed from the system clipboard.
        let same = |a: &str, b: &str| {
            a.replace("\r\n", "\n").trim_end_matches('\n') == b.trim_end_matches('\n')
        };
        let clip = self.clip.take().filter(|c| same(text, &c.text));
        // A copy pastes again and again; a cut moves its cells once.
        self.clip = clip.clone().filter(|c| !c.cut);
        let landed = if let Some(c) = clip {
            let (w, h) = (c.rect.cols(), c.rect.rows());
            // A copy repeats to fill a selection that is a multiple of its size.
            let dst = self.sheet().trim(at);
            let tiles = !c.cut && dst.cols().is_multiple_of(w) && dst.rows().is_multiple_of(h);
            let max = if tiles {
                dst.max
            } else {
                Pos::new(at.min.col + w - 1, at.min.row + h - 1)
            };
            let dst = Rect::new(at.min, max);
            let (cells, cut, src, merges) = (c.cells, c.cut && c.doc == self.doc().id, c.rect, c.merges);
            self.change(tx, |s| {
                if cut {
                    s.unmerge(src);
                    for p in src.iter() {
                        s.put(p, Cell::default());
                    }
                }
                s.unmerge(dst);
                for p in dst.iter() {
                    let (dc, dr) = ((p.col - dst.min.col) % w, (p.row - dst.min.row) % h);
                    let mut cell = cells[(dr * w + dc) as usize].clone();
                    if cell.is_formula() && !cut {
                        let (dcol, drow) = (
                            i64::from(p.col) - i64::from(src.min.col + dc),
                            i64::from(p.row) - i64::from(src.min.row + dr),
                        );
                        cell.input =
                            crate::engine::parse::shift_input(&cell.input, dcol, drow).into();
                    }
                    s.put(p, cell);
                }
                for tile_r in (0..dst.rows()).step_by(h as usize) {
                    for tile_c in (0..dst.cols()).step_by(w as usize) {
                        for m in &merges {
                            let c0 = dst.min.col + tile_c + (m.min.col - src.min.col);
                            let r0 = dst.min.row + tile_r + (m.min.row - src.min.row);
                            let c1 = dst.min.col + tile_c + (m.max.col - src.min.col);
                            let r1 = dst.min.row + tile_r + (m.max.row - src.min.row);
                            let target = Rect::new(Pos::new(c0, r0), Pos::new(c1, r1));
                            if dst.contains(target.min) && dst.contains(target.max) {
                                s.merge(target);
                            }
                        }
                    }
                }
            });
            dst
        } else {
            let rows = delimited::read(text, '\t');
            let w = rows.iter().map(Vec::len).max().unwrap_or(1) as u32;
            // One copied value fills the whole selection.
            let single = rows.len() == 1 && w == 1;
            let dst = if single {
                self.sheet().trim(at)
            } else {
                Rect::new(
                    at.min,
                    Pos::new(at.min.col + w - 1, at.min.row + rows.len() as u32 - 1),
                )
            };
            self.change(tx, |s| {
                s.unmerge(dst);
                if single {
                    dst.iter().for_each(|p| s.enter(p, &rows[0][0]));
                    return;
                }
                for (r, row) in rows.iter().enumerate() {
                    for (c, input) in row.iter().enumerate() {
                        s.enter(
                            Pos::new(dst.min.col + c as u32, dst.min.row + r as u32),
                            input,
                        );
                    }
                }
            });
            dst
        };
        self.select(landed.min, landed.max);
    }

    /// The table as shown, for other spreadsheets.
    fn csv(&self) -> String {
        let (cols, rows) = self.sheet().used();
        let row = |r| {
            (0..cols)
                .map(|c| self.calc.display(self.sheet(), Pos::new(c, r)))
                .collect()
        };
        delimited::write((0..rows).map(row), ',')
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn import(&mut self, tx: &mut Tx) {
        let options = rune::FileDialogOptions {
            title: "Import Spreadsheet".into(),
            filters: vec![(
                "Spreadsheets".into(),
                vec![
                    "xlsx".into(),
                    "xlsm".into(),
                    "xlsb".into(),
                    "xls".into(),
                    "ods".into(),
                    "csv".into(),
                    "tsv".into(),
                    "txt".into(),
                ],
            )],
            ..Default::default()
        };
        tx.open_file(options, |s: &mut Self, picked, tx| {
            let Ok(Some(path)) = picked else { return };
            if let Err(e) = s.import_path(&path, tx) {
                rune::MessageDialog::new("Couldn’t import spreadsheet")
                    .detail(format!("{} — {e}", path.display()))
                    .show();
            }
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn import_path(&mut self, path: &std::path::Path, tx: &mut Tx) -> Result<(), String> {
        if crate::excel::is_spreadsheet(path) {
            let book = crate::excel::read(path)?;
            let warning = book.warning();
            book.insert(self, tx);
            if let Some(warning) = warning {
                rune::MessageDialog::new("Workbook imported with changes")
                    .detail(warning)
                    .show();
            }
            return Ok(());
        }
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let sep = match ext.as_str() {
            "csv" => ',',
            "tsv" | "txt" => '\t',
            _ => {
                return Err(
                    "Supported files: XLSX, XLSM, XLSB, XLS, ODS, CSV, TSV and TXT.".into(),
                );
            }
        };
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&bytes);
        let mut sheet = crate::engine::Sheet::default();
        for (r, row) in delimited::read(&text, sep).iter().enumerate() {
            for (c, input) in row.iter().enumerate().filter(|(_, i)| !i.is_empty()) {
                sheet.enter(Pos::new(c as u32, r as u32), input);
            }
        }
        sheet.set_freeze(1, 0);
        let title = path
            .file_stem()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.new_doc(&title, sheet, tx);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export(&mut self, tx: &mut Tx) {
        let name = if self.doc().title.is_empty() {
            "Untitled"
        } else {
            &self.doc().title
        };
        let options = rune::FileDialogOptions {
            title: "Export CSV".into(),
            file_name: Some(format!("{}.csv", name.replace(['/', ':'], "-"))),
            ..Default::default()
        };
        let csv = self.csv();
        tx.save_file(options, move |_: &mut Self, picked, tx| {
            if let Ok(Some(path)) = picked
                && let Err(e) = std::fs::write(&path, csv)
            {
                tx.announce(format!("Couldn’t export: {e}"), rune::LiveRegion::Assertive);
            }
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export_pdf(&mut self, tx: &mut Tx) {
        let sheet = self.sheet().clone();
        let title = self.doc().title.clone();
        crate::pdf::export_dialog(tx, sheet, title, |tx, result| {
            if let Err(e) = result {
                tx.announce(e, rune::LiveRegion::Assertive);
            }
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export_directory_xlsx(&mut self, tx: &mut Tx) {
        let tables = crate::xlsx::tables(self);
        let directory = self.active_directory_label();
        crate::xlsx::export_dialog(tx, tables, directory, |tx, result| {
            if let Err(e) = result {
                tx.announce(e, rune::LiveRegion::Assertive);
            }
        });
    }
}

fn directory_value(target: &Option<std::path::PathBuf>) -> String {
    match target {
        None => "local".into(),
        Some(path) => path.to_string_lossy().into_owned(),
    }
}

fn directory_from_token(token: &str) -> Option<Option<std::path::PathBuf>> {
    if token == "local" {
        Some(None)
    } else if token.is_empty() {
        None
    } else {
        Some(Some(std::path::PathBuf::from(token)))
    }
}

/// The directories a table can move or copy to, leaving out where it already is.
fn directory_menu(app: &App, id: &str, prefix: &str) -> PopupMenu {
    let current = app.doc_dir(id);
    let mut menu = PopupMenu::new();
    let mut any = false;
    for (target, label) in app.directories() {
        if target == current {
            continue;
        }
        any = true;
        menu = menu.item(PopupItem::new(
            format!("{prefix}:{}", directory_value(&target)),
            label,
        ));
    }
    if !any {
        menu = menu.item(PopupItem::new(format!("{prefix}:none"), "No Other Directories"));
    }
    menu
}

fn pin_label(app: &App, id: &str) -> &'static str {
    if app.docs.iter().any(|d| d.id == id && d.pinned) {
        "Unpin Table"
    } else {
        "Pin Table"
    }
}

/// The menu on a table in the list.
pub fn entry_menu(app: &App, id: &str) -> PopupMenu {
    PopupMenu::new()
        .item(PopupItem::new("pin", pin_label(app, id)))
        .separator()
        .item(PopupItem::new("duplicate", "Duplicate"))
        .separator()
        .submenu("Move to Directory", directory_menu(app, id, "move"))
        .submenu("Copy to Directory", directory_menu(app, id, "copy"))
        .separator()
        .item(PopupItem::new("delete", "Delete").destructive(true))
}

/// Runs an item from a table's menu. Returns whether it took the item.
pub fn entry_pick(s: &mut App, id: &str, picked: Option<&str>, tx: &mut Tx) -> bool {
    match picked {
        Some("pin") => {
            s.toggle_pin(id, tx);
            true
        }
        Some("duplicate") => {
            s.duplicate_doc(id, tx);
            true
        }
        Some("delete") => {
            s.delete_doc(id, tx);
            true
        }
        Some(picked) => {
            let target = picked
                .strip_prefix("move:")
                .map(|token| ("move", directory_from_token(token)))
                .or_else(|| {
                    picked
                        .strip_prefix("copy:")
                        .map(|token| ("copy", directory_from_token(token)))
                });
            match target {
                Some((way, Some(target))) => {
                    if way == "move" {
                        s.move_doc_to(id, target, tx);
                    } else {
                        s.copy_doc_to(id, target, tx);
                    }
                    true
                }
                Some((_, None)) => false,
                None => false,
            }
        }
        None => false,
    }
}

/// Adds `(id, title)` pairs to a menu, with a separator at each empty id.
fn add(menu: PopupMenu, items: &[(&str, &str)]) -> PopupMenu {
    items.iter().fold(menu, |m, (id, title)| {
        if id.is_empty() {
            m.separator()
        } else {
            m.item(PopupItem::new(*id, *title))
        }
    })
}

/// Adds the sort commands, which ask for the column when several are selected.
fn add_sorts(menu: PopupMenu, app: &App) -> PopupMenu {
    let sheet = app.sheet();
    let r = sheet.trim(app.sel().rect());
    let ways = [
        ("sort-up", "Sort Ascending"),
        ("sort-down", "Sort Descending"),
    ];
    if r.cols() == 1 {
        return add(menu, &ways);
    }
    ways.into_iter().fold(menu, |m, (id, title)| {
        let columns = (r.min.col..=r.max.col).map(|c| {
            let heading = Pos::new(c, 0);
            let mut name = format!("Column {}", col_name(c));
            if sheet.frozen_rows > 0 && !sheet.input(heading).is_empty() {
                name = format!("{name} ({})", app.calc.display(sheet, heading));
            }
            PopupItem::new(format!("{id}:{c}"), name)
        });
        m.submenu(format!("{title} By"), PopupMenu::new().items(columns))
    })
}

pub fn cell_menu(app: &App) -> PopupMenu {
    cell_menu_with(app, true)
}

fn cell_menu_with(app: &App, freeze: bool) -> PopupMenu {
    let r = app.sel().rect();
    let rows = if r.rows() == 1 {
        "Delete Row".into()
    } else {
        format!("Delete {} Rows", r.rows())
    };
    let cols = if r.cols() == 1 {
        "Delete Column".into()
    } else {
        format!("Delete {} Columns", r.cols())
    };
    let m = add(
        PopupMenu::new(),
        &[
            ("cut", "Cut"),
            ("copy", "Copy"),
            ("copy-values", "Copy Values"),
            ("paste", "Paste"),
            ("", ""),
            ("row-above", "Insert Row Above"),
            ("row-below", "Insert Row Below"),
            ("col-left", "Insert Column Before"),
            ("col-right", "Insert Column After"),
            ("", ""),
        ],
    );
    let m = add_sorts(m, app);
    let m = add(m, &[("", "")])
        .item(PopupItem::new("wrap", "Wrap Text").checked(app.style().wrap))
        .item(PopupItem::new("bold-grid", "Bold Gridlines").checked(app.style().bold_grid))
        .item(PopupItem::new("unbold-grid", "Unbold Gridlines"))
        .item(PopupItem::new("merge", merge_label(app)));
    let m = if freeze {
        let sheet = app.sheet();
        let active = app.sel().active;
        let frozen = sheet.frozen_rows > 0 || sheet.frozen_cols > 0;
        let freeze_at = PopupItem::new("freeze-at", format!("Freeze at {active}"))
            .checked(sheet.frozen_rows == active.row && sheet.frozen_cols == active.col);
        let m = m.separator().item(freeze_at);
        if frozen {
            m.item(PopupItem::new("unfreeze", "Unfreeze Panes"))
        } else {
            m
        }
    } else {
        m
    };
    add(
        m,
        &[
            ("", ""),
            ("clear", "Clear Contents"),
            ("clear-style", "Clear Formatting"),
            ("delete-rows", &rows),
            ("delete-cols", &cols),
        ],
    )
}

/// Puts a freeze command at the head of a cell menu for a row or column header.
fn with_freeze_first(item: PopupItem, menu: PopupMenu) -> PopupMenu {
    let mut out = PopupMenu::new().item(item).separator();
    out.entries.extend(menu.entries);
    out
}

pub fn row_menu(app: &App, row: u32) -> PopupMenu {
    let count = row + 1;
    let item = PopupItem::new(
        format!("freeze-rows:{count}"),
        format!("Freeze Through Row {count}"),
    )
    .checked(app.sheet().frozen_rows == count);
    with_freeze_first(item, cell_menu_with(app, false))
}

pub fn column_menu(app: &App, col: u32) -> PopupMenu {
    let count = col + 1;
    let item = PopupItem::new(
        format!("freeze-cols:{count}"),
        format!("Freeze Through Column {}", col_name(col)),
    )
    .checked(app.sheet().frozen_cols == count);
    with_freeze_first(item, cell_menu_with(app, false))
}

fn merge_label(app: &App) -> &'static str {
    let sel = app.sel().rect();
    let r = app.sheet().trim(sel);
    let merged = app
        .sheet()
        .merge_at(app.sel().active)
        .is_some_and(|m| m == sel || m == r);
    if merged { "Unmerge Cells" } else { "Merge Cells" }
}

pub fn format_menu(app: &App) -> PopupMenu {
    let now = app.shown_format();
    let item = |id: &str, title: &str, f: Format| PopupItem::new(id, title).checked(now == f);
    PopupMenu::new()
        .item(item("auto", "Automatic", Format::Auto))
        .item(item("number", "Number", Format::Number))
        .item(item("currency", "Currency", Format::Currency))
        .item(item("accounting", "Accounting", Format::Accounting))
        .item(item("percent", "Percent", Format::Percent))
        .item(item("date", "Date", Format::Date))
        .item(item("text", "Plain Text", Format::Text))
}

pub fn date_style_menu(app: &App) -> PopupMenu {
    let now = app.shown_date_style();
    let entries = DateStyle::ALL.into_iter().map(|style| {
        let id = match style {
            DateStyle::Short => "date-short",
            DateStyle::Medium => "date-medium",
            DateStyle::Long => "date-long",
            DateStyle::Iso => "date-iso",
            DateStyle::DayMonthYear => "date-slash",
            DateStyle::MonthYear => "date-month-year",
        };
        PopupItem::new(id, format!("{} ({})", style.label(), style.pattern()))
            .checked(now == style)
    });
    PopupMenu::new().items(entries)
}

pub fn theme_menu(app: &App) -> PopupMenu {
    let item = |id: &str, title: &str, mode: ThemeMode| {
        PopupItem::new(id, title).checked(app.theme == mode)
    };
    PopupMenu::new()
        .item(item("theme-system", "System", ThemeMode::System))
        .item(item("theme-light", "Light", ThemeMode::Light))
        .item(item("theme-dark", "Dark", ThemeMode::Dark))
        .item(item(
            "theme-dark-light",
            "Dark with Light Cells",
            ThemeMode::DarkLight,
        ))
}

pub fn zoom_menu() -> PopupMenu {
    PopupMenu::new()
        .item(PopupItem::new("zoom-in", "Zoom In"))
        .item(PopupItem::new("zoom-out", "Zoom Out"))
        .item(PopupItem::new("zoom-reset", "Reset Zoom"))
}

pub fn total_menu() -> PopupMenu {
    add(
        PopupMenu::new(),
        &[
            ("sum", "Sum"),
            ("average", "Average"),
            ("count", "Count"),
            ("min", "Minimum"),
            ("max", "Maximum"),
        ],
    )
}

pub fn more_menu(app: &App) -> PopupMenu {
    let sheet = app.sheet();
    let m = PopupMenu::new()
        .item(
            PopupItem::new("freeze-top-row", "Freeze Top Row")
                .checked(sheet.frozen_rows == 1 && sheet.frozen_cols == 0),
        )
        .item(
            PopupItem::new("freeze-first-column", "Freeze First Column")
                .checked(sheet.frozen_rows == 0 && sheet.frozen_cols == 1),
        );
    let m = if sheet.frozen_rows > 0 || sheet.frozen_cols > 0 {
        m.item(PopupItem::new("unfreeze", "Unfreeze Panes"))
    } else {
        m
    };
    let m = m.separator();
    let m = add_sorts(m, app).separator();
    #[cfg(not(target_arch = "wasm32"))]
    let m = m
        .item(PopupItem::new("import", "Import Spreadsheet…"))
        .item(PopupItem::new("export", "Export CSV…"))
        .item(PopupItem::new("export-pdf", "Export PDF…"))
        .item(PopupItem::new(
            "export-directory-xlsx",
            "Export Directory as XLSX…",
        ));
    let id = &app.doc().id;
    m.item(PopupItem::new("copy-csv", "Copy Table as CSV"))
        .separator()
        .item(PopupItem::new("pin", pin_label(app, id)))
        .submenu("Move to Directory", directory_menu(app, id, "move"))
        .submenu("Copy to Directory", directory_menu(app, id, "copy"))
        .separator()
        .item(PopupItem::new("duplicate", "Duplicate Table"))
        .item(PopupItem::new("delete", "Delete Table").destructive(true))
}
