//! The grid: where cells are, what the pointer does to them, and how they draw.
//!
//! Only what's in view is built, and an empty cell builds nothing: the ruling is one set of lines
//! and the selection one box, however large the sheet.

use rune::{
    Align, Color, Cursor, Drag, El, Key, Phase, PointerPress, Shape, Spring, Tx, auto_grow, canvas,
    col, el, text, text_input,
};
use rune_kit::{Kit, ScrollBar};

use crate::actions;
use crate::app::{App, Hold};
use crate::edit::Place;
use crate::engine::{Format, HAlign, Pos, Rect, Sheet, Tint, Value, col_name, parse, value};
use crate::money::Money;
use crate::theme::{Theme, cell_font, font, text_width as base_text_width};

/// The strip of column letters.
pub const HEAD_H: f32 = 24.0;
/// The strip of row numbers.
pub const GUTTER: f32 = 44.0;
pub(crate) const PAD: f32 = 7.0;
pub const SCROLLER: &str = "grid-scroll";
/// Rows and columns drawn past each edge, so a small scroll rebuilds nothing.
const SPARE: u32 = 6;

/// A half-open range of rows and columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Band {
    pub cols: (u32, u32),
    pub rows: (u32, u32),
}

fn zoom(app: &App) -> f32 {
    app.zoom_factor()
}

fn col_x(app: &App, col: u32) -> f32 {
    let sheet = app.sheet();
    (0..col).map(|c| sheet.width(c)).sum::<f32>() * zoom(app)
}

fn col_w(app: &App, col: u32) -> f32 {
    app.sheet().width(col) * zoom(app)
}

fn col_at(app: &App, x: f32) -> u32 {
    let sheet = app.sheet();
    let z = zoom(app);
    let mut edge = 0.0;
    for c in 0..sheet.cols() {
        edge += sheet.width(c) * z;
        if x < edge {
            return c;
        }
    }
    sheet.cols() - 1
}

/// The first row that scrolls, below any frozen rows.
fn first_row(sheet: &Sheet) -> u32 {
    sheet.frozen_rows
}

/// The top of `row` among the frozen rows, before zoom.
fn frozen_row_y(app: &App, row: u32) -> f32 {
    (0..row)
        .map(|r| raw_row_height(app, r))
        .sum::<f32>()
        * zoom(app)
}

fn gutter(_app: &App) -> f32 {
    GUTTER
}

fn head_h(_app: &App) -> f32 {
    HEAD_H
}

fn pad(app: &App) -> f32 {
    PAD * zoom(app)
}

fn text_width(app: &App, s: &str, bold: bool) -> f32 {
    base_text_width(s, bold) * zoom(app)
}

fn cell_font_for(app: &App, bold: bool, italic: bool) -> rune::TextStyle {
    cell_font(bold, italic, zoom(app))
}

/// A wrapped cell's line height before zoom, matching Rune's default 1.25 line height.
pub(crate) const CELL_LINE: f32 = 13.0 * 1.25;
/// Space above and below the lines of a wrapped cell.
pub(crate) const WRAP_PAD: f32 = 8.0;

/// How many lines `text` takes when wrapped to `width`, at the cell font.
pub(crate) fn wrap_lines(text: &str, width: f32, bold: bool) -> usize {
    let width = width.max(1.0);
    let mut total = 0;
    for para in text.split('\n') {
        if para.is_empty() {
            total += 1;
            continue;
        }
        let chars: Vec<char> = para.chars().collect();
        let mut start = 0;
        while start < chars.len() {
            let mut i = start;
            let mut w = 0.0;
            let mut last_break = None;
            while i < chars.len() {
                let cw = base_text_width(&chars[i].to_string(), bold);
                if w + cw > width && i > start {
                    break;
                }
                w += cw;
                i += 1;
                if chars[i - 1] == ' ' {
                    last_break = Some(i);
                }
            }
            if i < chars.len() && let Some(b) = last_break {
                i = b;
            }
            total += 1;
            start = i.max(start + 1);
        }
    }
    total.max(1)
}

/// The needed height of a wrapped row, unless a custom height was chosen.
fn auto_row_height(app: &App, row: u32) -> f32 {
    let sheet = app.sheet();
    let mut need = crate::engine::sheet::DEFAULT_ROW_HEIGHT;
    let Some(cols) = sheet.wraps().get(&row) else {
        return need;
    };
    for &col in cols {
        let p = Pos::new(col, row);
        let Some(cell) = sheet.cell(p) else {
            continue;
        };
        if !cell.style.wrap {
            continue;
        }
        let area = sheet.merge_at(p).unwrap_or_else(|| Rect::cell(p));
        if area.min != p {
            continue;
        }
        let span: f32 = (area.min.col..=area.max.col)
            .map(|c| sheet.width(c))
            .sum();
        let room = (span - 2.0 * PAD).max(1.0);
        let shown = app.calc.display(sheet, p);
        let lines = wrap_lines(&shown, room, cell.style.bold);
        let needed = lines as f32 * CELL_LINE + WRAP_PAD;
        let mut row_need = needed;
        if area.max.row > area.min.row {
            let others: f32 = (area.min.row + 1..=area.max.row)
                .map(|r| sheet.heights().get(&r).copied().unwrap_or(crate::engine::sheet::DEFAULT_ROW_HEIGHT))
                .sum();
            row_need = (needed - others).max(crate::engine::sheet::DEFAULT_ROW_HEIGHT);
        }
        need = need.max(row_need);
    }
    need
}

/// A row's height before zoom: its chosen height, or the height its wrapped text needs.
fn raw_row_height(app: &App, row: u32) -> f32 {
    let sheet = app.sheet();
    if let Some(h) = sheet.heights().get(&row) {
        return *h;
    }
    auto_row_height(app, row)
}

fn row_height(app: &App, row: u32) -> f32 {
    raw_row_height(app, row) * zoom(app)
}

/// The top of `row` in the scrolling body, measured from the first scrolling row.
fn body_y(app: &App, row: u32) -> f32 {
    let sheet = app.sheet();
    let from = first_row(sheet);
    if row <= from {
        return 0.0;
    }
    (from..row).map(|r| raw_row_height(app, r)).sum::<f32>() * zoom(app)
}

fn body_height(app: &App) -> f32 {
    let sheet = app.sheet();
    let from = first_row(sheet);
    (from..sheet.rows())
        .map(|r| raw_row_height(app, r))
        .sum::<f32>()
        * zoom(app)
}

fn strip_height(app: &App) -> f32 {
    let sheet = app.sheet();
    let from = first_row(sheet);
    head_h(app) + frozen_row_y(app, from)
}

fn row_at(app: &App, y: f32) -> u32 {
    let sheet = app.sheet();
    let from = first_row(sheet);
    let z = zoom(app);
    let mut y = y.max(0.0);
    for r in from..sheet.rows() {
        let h = raw_row_height(app, r) * z;
        if y < h {
            return r;
        }
        y -= h;
    }
    sheet.rows() - 1
}

/// The rows and columns of the scrolling panes that fall in the viewport.
fn visible(app: &App) -> Band {
    let [sx, sy] = app.scroll.get();
    let [_, _, w, h] = app.viewport;
    let sheet = app.sheet();
    let fc = sheet.frozen_cols;
    let fw = col_x(app, fc);
    let room = (w - gutter(app) - fw).max(0.0);
    let start = col_at(app, sx + fw).max(fc).min(sheet.cols() - 1);
    let end = if room > 0.0 {
        (col_at(app, sx + fw + room) + 1).min(sheet.cols())
    } else {
        start
    };
    Band {
        cols: (start, end.max(start)),
        rows: (
            row_at(app, sy),
            row_at(app, sy + (h - strip_height(app)).max(0.0)) + 1,
        ),
    }
}

/// How many rows a Page Up or Page Down key moves.
pub fn page_rows(app: &App) -> i32 {
    let v = visible(app);
    ((v.rows.1 - v.rows.0).max(2) as i32) - 1
}

/// The middle of a cell in window coordinates, for tests and pointer helpers.
#[cfg(test)]
pub fn cell_center(app: &App, p: Pos) -> (f32, f32) {
    let [vx, vy, ..] = app.viewport;
    let [sx, sy] = app.scroll.get();
    let sheet = app.sheet();
    let x = if p.col < sheet.frozen_cols {
        vx + gutter(app) + col_x(app, p.col) + col_w(app, p.col) / 2.0
    } else {
        vx + gutter(app) + col_x(app, p.col) + col_w(app, p.col) / 2.0 - sx
    };
    let y = if p.row < sheet.frozen_rows {
        vy + head_h(app) + frozen_row_y(app, p.row) + row_height(app, p.row) / 2.0
    } else {
        vy + strip_height(app) + body_y(app, p.row) + row_height(app, p.row) / 2.0 - sy
    };
    (x, y)
}

pub fn band(app: &App) -> Band {
    let v = visible(app);
    let sheet = app.sheet();
    Band {
        cols: (
            v.cols.0
                .saturating_sub(SPARE / 2)
                .max(sheet.frozen_cols),
            (v.cols.1 + SPARE / 2).min(sheet.cols()),
        ),
        rows: (
            v.rows.0.saturating_sub(SPARE * 2).max(first_row(sheet)),
            (v.rows.1 + SPARE * 2).min(sheet.rows()),
        ),
    }
}

fn band_covers(app: &App) -> bool {
    let (v, b) = (visible(app), app.band);
    b.cols.0 <= v.cols.0 && v.cols.1 <= b.cols.1 && b.rows.0 <= v.rows.0 && v.rows.1 <= b.rows.1
}

pub fn arrow(key: &Key) -> Option<(i32, i32)> {
    match key {
        Key::Left => Some((-1, 0)),
        Key::Right => Some((1, 0)),
        Key::Up => Some((0, -1)),
        Key::Down => Some((0, 1)),
        _ => None,
    }
}

pub fn step(sheet: &Sheet, p: Pos, (dc, dr): (i32, i32)) -> Pos {
    let (mut col, mut row) = (p.col, p.row);
    if let Some(m) = sheet.merge_at(p) {
        if dc > 0 {
            col = m.max.col;
        } else if dc < 0 {
            col = m.min.col;
        }
        if dr > 0 {
            row = m.max.row;
        } else if dr < 0 {
            row = m.min.row;
        }
    }
    let to =
        |at: u32, d: i32, n: u32| (i64::from(at) + i64::from(d)).clamp(0, i64::from(n) - 1) as u32;
    sheet.anchor(Pos::new(to(col, dc, sheet.cols()), to(row, dr, sheet.rows())))
}

/// The far corner of a merged area under `p` for a selection anchored at `anchor`.
pub fn extent_point(sheet: &Sheet, p: Pos, anchor: Pos) -> Pos {
    let Some(m) = sheet.merge_at(p) else {
        return p;
    };
    let col = if anchor.col <= m.min.col {
        m.max.col
    } else if anchor.col >= m.max.col {
        m.min.col
    } else {
        m.max.col
    };
    let row = if anchor.row <= m.min.row {
        m.max.row
    } else if anchor.row >= m.max.row {
        m.min.row
    } else {
        m.max.row
    };
    Pos::new(col, row)
}

/// Scrolls just far enough to show a cell.
pub fn reveal(app: &mut App, p: Pos, tx: &mut Tx) {
    reveal_axes(app, p, true, true, tx);
}

/// Scrolls just far enough to show the chosen axes of a cell. Extending a selection keeps the
/// other axis where it was, so a whole-column selection does not jump to its last row.
pub fn reveal_axes(app: &mut App, p: Pos, x_axis: bool, y_axis: bool, tx: &mut Tx) {
    let sheet = app.sheet();
    let z = zoom(app);
    let [sx, sy] = app.scroll.get();
    let [_, _, w, h] = app.viewport;
    let nudge = |at: f32, lo: f32, hi: f32, room: f32| {
        if lo < at || hi - lo > room {
            lo
        } else if hi > at + room {
            hi - room
        } else {
            at
        }
    };
    // Room past the cell for the fill handle, which hangs 6pt over its corner. The last row and
    // column have no handle, and nothing to scroll past.
    let hang = |at: u32, n: u32| if at + 1 < n { 6.0 * z } else { 0.0 };
    let fw = col_x(app, sheet.frozen_cols);
    let x = if !x_axis || p.col < sheet.frozen_cols {
        sx
    } else {
        // Scrolling columns start after the frozen ones, which stay over the viewport's left edge.
        let x0 = col_x(app, p.col) - fw;
        nudge(
            sx,
            x0,
            x0 + col_w(app, p.col) + hang(p.col, sheet.cols()),
            (w - gutter(app) - fw).max(0.0),
        )
    };
    let y = if !y_axis || p.row < first_row(sheet) {
        sy
    } else {
        let y0 = body_y(app, p.row);
        nudge(
            sy,
            y0,
            y0 + row_height(app, p.row) + hang(p.row, sheet.rows()),
            h - strip_height(app),
        )
    };
    if [x, y] != [sx, sy] {
        app.scroll.set([x, y]);
        tx.scroll_to_instant(SCROLLER, x, y);
    }
    app.band = band(app);
}

/// Where in the grid a press began, which decides what dragging does.
#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Body,
    /// The column letters, and the cells of frozen rows under them.
    Strip,
    Gutter,
    Corner,
}

/// The frozen row under a point measured down from just below the column letters.
fn frozen_row_at(app: &App, y: f32) -> u32 {
    let sheet = app.sheet();
    let z = zoom(app);
    let mut y = y.max(0.0);
    for r in 0..sheet.frozen_rows {
        let h = raw_row_height(app, r) * z;
        if y < h {
            return r;
        }
        y -= h;
    }
    sheet.frozen_rows.saturating_sub(1)
}

/// The cell under a point in the window.
fn cell_at(app: &App, x: f32, y: f32, _from: Zone) -> Pos {
    let sheet = app.sheet();
    let [vx, vy, ..] = app.viewport;
    let [sx, sy] = app.scroll.get();
    let top = strip_height(app);
    let wx = x - vx - gutter(app);
    let col = if sheet.frozen_cols > 0 && wx < col_x(app, sheet.frozen_cols) {
        col_at(app, wx)
    } else {
        col_at(app, wx + sx)
    };
    let wy = y - vy;
    let row = if wy < top {
        frozen_row_at(app, wy - head_h(app))
    } else {
        row_at(app, wy - top + sy)
    };
    Pos::new(col, row)
}

fn pointer(app: &mut App, d: &mut Drag, tx: &mut Tx, zone: Zone) {
    let [x, y] = d.window;
    let raw = cell_at(app, x, y, zone);
    let (last_col, last_row) = (app.sheet().cols() - 1, app.sheet().rows() - 1);
    match d.phase {
        Phase::Down => {
            app.swipe.close();
            let letters = zone == Zone::Strip && y - app.viewport[1] < head_h(app);
            let anchor = app.sheet().anchor(raw);
            if app.can_point() {
                app.hold = Some(Hold::Point(anchor));
                let (a, b) = match zone {
                    Zone::Gutter => (Pos::new(0, anchor.row), Pos::new(last_col, anchor.row)),
                    _ => (anchor, anchor),
                };
                app.point_at(a, b, tx);
                return;
            }
            app.settle(tx);
            app.tab_from = None;
            let from = app.sel().active;
            let extend = d.press_mods.shift;
            let hold = match zone {
                Zone::Corner => {
                    app.select(Pos::new(0, 0), Pos::new(last_col, last_row));
                    return;
                }
                Zone::Gutter => {
                    app.select(
                        Pos::new(0, if extend { from.row } else { raw.row }),
                        Pos::new(last_col, raw.row),
                    );
                    Hold::Rows
                }
                Zone::Strip if letters => {
                    app.select(
                        Pos::new(if extend { from.col } else { raw.col }, 0),
                        Pos::new(raw.col, last_row),
                    );
                    Hold::Columns
                }
                _ => {
                    if extend {
                        let far = extent_point(app.sheet(), raw, from);
                        app.select(from, far);
                    } else if let Some(m) = app.sheet().merge_at(anchor) {
                        app.select(m.min, m.max);
                    } else {
                        app.select(anchor, anchor);
                    }
                    if d.clicks == 2 {
                        app.begin_edit(Place::Cell, None, tx);
                        return;
                    }
                    Hold::Select
                }
            };
            app.hold = Some(hold);
        }
        Phase::Move => {
            let active = app.sel().active;
            let p = app.sheet().anchor(raw);
            match app.hold {
                Some(Hold::Select) => {
                    let far = extent_point(app.sheet(), raw, active);
                    app.select(active, far);
                }
                Some(Hold::Columns) => {
                    app.select(Pos::new(active.col, 0), Pos::new(raw.col, last_row))
                }
                Some(Hold::Rows) => app.select(Pos::new(0, active.row), Pos::new(last_col, raw.row)),
                Some(Hold::Point(a)) if a != p || app.can_point() => app.point_at(a, p, tx),
                _ => return,
            }
            follow(app, d, p, tx);
        }
        Phase::Up => app.hold = None,
    }
}

/// How close to the grid's edge the pointer must be for a drag to scroll it. It stays narrow so
/// dragging to a cell near the edge does not start scrolling before the pointer reaches the edge.
const DRAG_EDGE: f32 = 4.0;
/// How far the pointer must move toward an edge before a drag scrolls that way.
const DRAG_SLOP: f32 = 4.0;

/// Keeps scrolling while a drag is held near or past the grid's edge.
fn follow(app: &mut App, d: &Drag, p: Pos, tx: &mut Tx) {
    let [x, y, w, h] = app.viewport;
    let [px, py] = d.window;
    let sheet = app.sheet();
    let left = x + gutter(app) + col_x(app, sheet.frozen_cols);
    let top = y + strip_height(app);
    // Only scroll along an axis the pointer has moved along, so dragging straight down from a
    // cell near the left edge never scrolls the columns sideways.
    let mut dx = if px < left && d.dx < -DRAG_SLOP {
        -1
    } else if px > x + w - DRAG_EDGE && d.dx > DRAG_SLOP {
        1
    } else {
        0
    };
    let mut dy = if py < top && d.dy < -DRAG_SLOP {
        -1
    } else if py > y + h - DRAG_EDGE && d.dy > DRAG_SLOP {
        1
    } else {
        0
    };
    match app.hold {
        Some(Hold::Columns) => dy = 0,
        Some(Hold::Rows) => dx = 0,
        _ => {}
    }
    if dx == 0 && dy == 0 {
        return;
    }
    let to = match app.hold {
        Some(Hold::Columns) => Pos::new(p.col, visible(app).rows.0),
        Some(Hold::Rows) => Pos::new(visible(app).cols.0, p.row),
        _ => p,
    };
    let before = app.scroll.get();
    reveal(app, to, tx);
    if app.scroll.get() == before {
        // The cell at the edge is already fully shown; move one cell toward the edge.
        let sheet = app.sheet();
        let next = step(sheet, to, (dx, dy));
        if next == to {
            return;
        }
        reveal(app, next, tx);
    }
    if app.scroll.get() != before {
        tx.drag_repeat_after(std::time::Duration::from_millis(60));
    }
}

/// The block the fill handle would cover with the pointer over `p`: the source grown along
/// whichever axis the pointer is furthest along.
fn fill_target(src: Rect, p: Pos) -> Rect {
    let past = |at: u32, lo: u32, hi: u32| {
        if at < lo {
            lo - at
        } else {
            at.saturating_sub(hi)
        }
    };
    let down = past(p.row, src.min.row, src.max.row);
    let across = past(p.col, src.min.col, src.max.col);
    if down == 0 && across == 0 {
        src
    } else if down >= across {
        Rect::new(
            Pos::new(src.min.col, src.min.row.min(p.row)),
            Pos::new(src.max.col, src.max.row.max(p.row)),
        )
    } else {
        Rect::new(
            Pos::new(src.min.col.min(p.col), src.min.row),
            Pos::new(src.max.col.max(p.col), src.max.row),
        )
    }
}

fn fill_drag(app: &mut App, d: &mut Drag, tx: &mut Tx) {
    let src = app.sel().rect();
    let p = cell_at(app, d.window[0], d.window[1], Zone::Body);
    match d.phase {
        Phase::Down => app.hold = Some(Hold::Fill(src)),
        Phase::Move => {
            app.hold = Some(Hold::Fill(fill_target(src, p)));
            follow(app, d, p, tx);
        }
        Phase::Up => {
            if let Some(Hold::Fill(dst)) = app.hold.take()
                && dst != src
                && !d.cancelled
            {
                app.change(tx, |s| s.fill(src, dst));
                app.select(dst.min, dst.max);
            }
        }
    }
}

/// The columns a column resize covers: just `col`, or the selected columns when the selection
/// spans several columns. A selection of only whole rows does not turn the resize into a bulk one.
fn resized_cols(app: &App, col: u32) -> (u32, u32) {
    let r = app.sel().rect();
    let sheet = app.sheet();
    let all_rows = r.min.row == 0 && r.max.row + 1 == sheet.rows();
    let all_cols = r.min.col == 0 && r.max.col + 1 == sheet.cols();
    let only_rows = all_cols && !all_rows;
    if r.cols() > 1 && (r.min.col..=r.max.col).contains(&col) && !only_rows {
        (r.min.col, r.max.col)
    } else {
        (col, col)
    }
}

/// The rows a row resize covers: just `row`, or the selected rows when the selection spans
/// several rows. A selection of only whole columns does not turn the resize into a bulk one.
fn resized_rows(app: &App, row: u32) -> (u32, u32) {
    let r = app.sel().rect();
    let sheet = app.sheet();
    let all_rows = r.min.row == 0 && r.max.row + 1 == sheet.rows();
    let all_cols = r.min.col == 0 && r.max.col + 1 == sheet.cols();
    let only_cols = all_rows && !all_cols;
    if r.rows() > 1 && (r.min.row..=r.max.row).contains(&row) && !only_cols {
        (r.min.row, r.max.row)
    } else {
        (row, row)
    }
}

fn resize(app: &mut App, d: &mut Drag, tx: &mut Tx, col: u32) {
    let cols = resized_cols(app, col);
    match d.phase {
        Phase::Down if d.clicks == 2 => {
            let widths: Vec<(u32, f32)> = (cols.0..=cols.1)
                .map(|c| (c, fitted_width(app, c)))
                .collect();
            app.change(tx, |s| {
                for (c, w) in widths {
                    s.set_width(c, w);
                }
            });
        }
        Phase::Down => {
            app.resize_before = Some(app.sheet().clone());
            app.hold = Some(Hold::Resize {
                col,
                from: app.sheet().width(col),
            });
        }
        Phase::Move => {
            if let Some(Hold::Resize { from, .. }) = app.hold {
                let w = from + d.dx / zoom(app);
                {
                    let sheet = &mut app.doc_mut().sheet;
                    for c in cols.0..=cols.1 {
                        sheet.set_width(c, w);
                    }
                }
                app.band = band(app);
                tx.instant();
            }
        }
        Phase::Up => {
            // The drag changed the widths as it went; replay the selection as one change to undo.
            if let Some(before) = app.resize_before.take() {
                let to = app.sheet().width(col);
                let changed = (cols.0..=cols.1).any(|c| app.sheet().width(c) != before.width(c));
                if changed {
                    app.doc_mut().sheet = before;
                    app.change(tx, |s| {
                        for c in cols.0..=cols.1 {
                            s.set_width(c, to);
                        }
                    });
                }
                app.hold = None;
                tx.instant();
            }
        }
    }
}

fn resize_row(app: &mut App, d: &mut Drag, tx: &mut Tx, row: u32) {
    let rows = resized_rows(app, row);
    match d.phase {
        Phase::Down if d.clicks == 2 => {
            app.change(tx, |s| {
                for r in rows.0..=rows.1 {
                    s.reset_row_height(r);
                }
            });
        }
        Phase::Down => {
            app.resize_before = Some(app.sheet().clone());
            app.hold = Some(Hold::ResizeRow {
                row,
                from: raw_row_height(app, row),
            });
        }
        Phase::Move => {
            if let Some(Hold::ResizeRow { from, .. }) = app.hold {
                let h = from + d.dy / zoom(app);
                {
                    let sheet = &mut app.doc_mut().sheet;
                    for r in rows.0..=rows.1 {
                        sheet.set_row_height(r, h);
                    }
                }
                app.band = band(app);
                tx.instant();
            }
        }
        Phase::Up => {
            if let Some(before) = app.resize_before.take() {
                let to = app.sheet().row_height(row);
                let changed = (rows.0..=rows.1).any(|r| app.sheet().row_height(r) != before.row_height(r));
                if changed {
                    app.doc_mut().sheet = before;
                    app.change(tx, |s| {
                        for r in rows.0..=rows.1 {
                            s.set_row_height(r, to);
                        }
                    });
                }
                app.hold = None;
                tx.instant();
            }
        }
    }
}

fn fitted_width(app: &App, col: u32) -> f32 {
    let sheet = app.sheet();
    let all = Rect::new(Pos::new(col, 0), Pos::new(col, sheet.rows()));
    let widest = sheet
        .filled(all)
        .into_iter()
        .map(|p| base_text_width(&app.calc.display(sheet, p), sheet.style(p).bold))
        .fold(0.0, f32::max);
    if widest == 0.0 {
        crate::engine::sheet::DEFAULT_COL_WIDTH
    } else {
        widest + 2.0 * PAD + 4.0
    }
}

fn context_menu(app: &mut App, at: PointerPress, tx: &mut Tx, zone: Zone) {
    let p = cell_at(app, at.x, at.y, zone);
    app.settle(tx);
    let sheet = app.sheet();
    let last = Pos::new(sheet.cols() - 1, sheet.rows() - 1);
    let letters = zone == Zone::Strip && at.y - app.viewport[1] < head_h(app);
    if !app.sel().rect().contains(p) {
        match zone {
            Zone::Gutter => app.select(Pos::new(0, p.row), Pos::new(last.col, p.row)),
            _ if letters => app.select(Pos::new(p.col, 0), Pos::new(p.col, last.row)),
            _ if let Some(m) = app.sheet().merge_at(p) => app.select(m.min, m.max),
            _ => app.select(p, p),
        }
    }
    let menu = match zone {
        Zone::Gutter => actions::row_menu(app, p.row),
        Zone::Strip if letters => actions::column_menu(app, p.col),
        _ => actions::cell_menu(app),
    };
    tx.popup_menu(menu, at, |s: &mut App, id, tx| {
        if let Some(id) = id {
            s.command(id, tx);
        }
    });
}

/// Which rows and columns of cells a layer shows, and where its first row sits.
#[derive(Clone, Copy)]
struct Layer {
    rows: (u32, u32),
    cols: (u32, u32),
    /// The row at y = 0 and the y it starts at.
    origin: (u32, f32),
}

impl Layer {
    fn y(&self, app: &App, row: u32) -> f32 {
        self.origin.1
            + (self.origin.0..row)
                .map(|r| raw_row_height(app, r))
                .sum::<f32>()
                * zoom(app)
    }
}

fn boxed(app: &App, layer: Layer, r: Rect) -> El {
    let x = col_x(app, r.min.col);
    let w = col_x(app, r.max.col + 1) - x;
    let top = r.min.row.max(layer.rows.0).min(layer.rows.1);
    let bottom = (r.max.row + 1).max(top).min(layer.rows.1);
    let y = layer.y(app, top);
    el().absolute(x, y)
        .size(w, (layer.y(app, bottom) - y).max(0.0))
        .inert()
}

/// Whether any of `r` is in the layer's rows and columns.
fn meets(layer: Layer, r: Rect) -> bool {
    r.min.row < layer.rows.1
        && r.max.row >= layer.rows.0
        && r.min.col < layer.cols.1
        && r.max.col >= layer.cols.0
}

/// Fills, text, ruling, selection and editor for one pane of cells. The four panes are the
/// frozen corner, frozen rows, frozen columns and the scrolling body; when nothing is frozen
/// only the top strip and the body draw.
pub(crate) fn bold_grid_hair(hair: f32) -> f32 {
    hair * 2.0
}

pub(crate) fn bold_grid_ink(t: &Theme) -> Color {
    Color::srgb(if t.dark { 0xFFFFFF } else { 0x000000 })
}

fn grid_hair(app: &App, hair: f32) -> f32 {
    if app.sheet().bold_grid {
        bold_grid_hair(hair)
    } else {
        hair
    }
}

fn grid_line(app: &App, t: &Theme) -> Color {
    if app.sheet().bold_grid {
        bold_grid_ink(t)
    } else {
        t.line
    }
}

/// Grid ruling over a cell's fill, light or dark enough to stand out against that fill.
pub(crate) fn grid_ink_on_fill(t: &Theme, fill: Tint) -> Color {
    let c = t.fill(fill);
    let light = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    if light > 0.18 {
        Color::BLACK.alpha(0.16)
    } else {
        Color::WHITE.alpha(0.10)
    }
}

fn layer(app: &App, t: &Theme, hair: f32, layer: Layer) -> Vec<El> {
    let sheet = app.sheet();
    let (fr, fc) = (sheet.frozen_rows, sheet.frozen_cols);
    let cols = layer.cols;
    if cols.0 >= cols.1 || layer.rows.0 >= layer.rows.1 {
        return Vec::new();
    }
    let rows_frozen = fr > 0 && layer.rows.0 < fr;
    let cols_frozen = fc > 0 && layer.cols.0 < fc;
    let (x0, x1) = (col_x(app, cols.0), col_x(app, cols.1));
    let (y0, y1) = (layer.y(app, layer.rows.0), layer.y(app, layer.rows.1));
    let line = grid_hair(app, hair);
    let ink = grid_line(app, t);
    let mut out = Vec::new();
    let mut fills = Vec::new();
    let mut lines = Vec::new();
    let mut fill_borders = Vec::new();
    let mut borders = Vec::new();

    for row in layer.rows.0..layer.rows.1 {
        lines.push(
            el().absolute(x0, layer.y(app, row + 1) - line)
                .size(x1 - x0, line)
                .fill(ink),
        );
    }
    let mut x = x0;
    for c in cols.0..cols.1 {
        x += col_w(app, c);
        lines.push(el().absolute(x - line, y0).size(line, y1 - y0).fill(ink));
    }

    let editing = app.editing.as_ref().map(|e| e.pos);
    let mut texts = Vec::new();
    let mut x = x0;
    for c in cols.0..cols.1 {
        let w = col_w(app, c);
        for (p, cell) in sheet
            .cells()
            .range(Pos::new(c, layer.rows.0)..Pos::new(c, layer.rows.1))
        {
            if sheet.merge_at(*p).is_some() {
                continue;
            }
            let y = layer.y(app, p.row);
            let h = row_height(app, p.row);
            if let Some(tint) = cell.style.fill {
                fills.push(
                    el().absolute(x - hair, y - hair)
                        .size(w + hair, h + hair)
                        .fill(t.fill(tint)),
                );
                if !cell.style.bold_grid {
                    let left = if p.col == 0 { x } else { x - line };
                    let top = if p.row == 0 { y } else { y - line };
                    fill_borders.push(
                        el().absolute(left, top)
                            .size(x + w - left, y + h - top)
                            .border(line, grid_ink_on_fill(t, tint)),
                    );
                }
            }
            if cell.style.bold_grid {
                let edge = bold_grid_hair(hair);
                let left = if p.col == 0 { x } else { x - edge };
                let top = if p.row == 0 { y } else { y - edge };
                borders.push(
                    el().absolute(left, top)
                        .size(x + w - left, y + h - top)
                        .border(edge, bold_grid_ink(t)),
                );
            }
            if !cell.input.is_empty() && editing != Some(*p) {
                texts.extend(cell_text(app, t, *p, x, y, w, h));
            }
        }
        x += w;
    }
    // Coloured cells sit under the ruling, so their fills never hide the grid.
    out.extend(fills);
    out.extend(lines);
    out.extend(fill_borders);
    if !sheet.merges().is_empty() {
        let mut merged_texts = Vec::new();
        for m in sheet.merges().values() {
            if !meets(layer, *m) {
                continue;
            }
            let owns_text = (fr > 0 && m.min.row < fr) == rows_frozen
                && (fc > 0 && m.min.col < fc) == cols_frozen;
            let mx = col_x(app, m.min.col);
            let mw = col_x(app, m.max.col + 1) - mx;
            let my = layer.y(app, m.min.row);
            let mh = layer.y(app, m.max.row + 1) - my;
            let style = sheet.style(m.min);
            let bg = style.fill.map_or(t.bg, |tint| t.fill(tint));
            let (edge, edge_ink) = if style.bold_grid {
                (bold_grid_hair(hair), bold_grid_ink(t))
            } else if let Some(tint) = style.fill {
                (line, grid_ink_on_fill(t, tint))
            } else {
                (line, ink)
            };
            let left = if style.bold_grid && m.min.col == 0 {
                mx
            } else {
                mx - edge
            };
            let top = if style.bold_grid && m.min.row == 0 {
                my
            } else {
                my - edge
            };
            out.push(
                el().absolute(left, top)
                    .size(mx + mw - left, my + mh - top)
                    .fill(bg)
                    .border(edge, edge_ink),
            );
            if owns_text
                && let Some(cell) = sheet.cell(m.min)
                && !cell.input.is_empty()
                && editing != Some(m.min)
            {
                merged_texts.extend(cell_text(app, t, m.min, mx, my, mw, mh));
            }
        }
        texts.extend(merged_texts);
    }
    out.extend(borders);
    // Long text entered left of the view still runs into it. A scrolling pane ignores cells
    // tucked under the frozen columns.
    let pane_start = if cols_frozen { 0 } else { fc };
    for row in layer.rows.0..layer.rows.1 {
        let before = cols.0 > pane_start
            && sheet
                .cells()
                .range(Pos::new(pane_start, row)..Pos::new(cols.0, row))
                .next_back()
                .is_some();
        if before
            && sheet.input(Pos::new(cols.0, row)).is_empty()
            && let Some(p) = (pane_start..cols.0)
                .rev()
                .map(|c| Pos::new(c, row))
                .find(|p| !sheet.input(*p).is_empty() && sheet.merge_at(*p).is_none())
        {
            texts.extend(cell_text(
                app,
                t,
                p,
                col_x(app, p.col),
                layer.y(app, row),
                col_w(app, p.col),
                row_height(app, row),
            ));
        }
    }
    out.extend(texts);
    out.extend(marks(app, t, layer));
    if let Some(e) = &app.editing
        && (layer.rows.0..layer.rows.1).contains(&e.pos.row)
        && (layer.cols.0..layer.cols.1).contains(&e.pos.col)
    {
        out.push(editor(app, t, layer, e.pos, e.place));
    }
    out
}

fn cell_text(app: &App, t: &Theme, p: Pos, x: f32, y: f32, w: f32, h: f32) -> Vec<El> {
    let sheet = app.sheet();
    let style = sheet.style(p);
    let computed = app.calc.values().get(&p);
    let value = computed.map_or(&Value::Empty, |c| &c.value);
    let ink = match (value, style.color) {
        (Value::Err(_), _) => t.danger,
        (_, Some(tint)) => t.ink(tint),
        _ => t.text_on(style.fill),
    };
    if let Value::Spark(ns) = value {
        let ink = match (style.color, style.fill) {
            (Some(tint), _) => t.ink(tint),
            (None, Some(_)) => t.text_on(style.fill),
            (None, None) => t.accent,
        };
        return vec![
            canvas(spark(app, ns, w, h, ink))
                .key(p.to_string())
                .label(app.calc.display(sheet, p))
                .absolute(x, y)
                .size(w, h)
                .inert(),
        ];
    }
    let format = computed.map_or(Format::Auto, |c| c.format);
    if let Value::Num(n) = value
        && format == Format::Accounting
        && !style.wrap
    {
        let places = style.decimals.map_or(2, usize::from);
        let (mut symbol, mut amount) = Money::system().accounting_parts(*n, places);
        let room = (w - 2.0 * pad(app)).max(0.0);
        let gap = 6.0 * zoom(app);
        let symbol_w = text_width(app, symbol, style.bold);
        let amount_w = text_width(app, &amount, style.bold);
        if symbol_w + gap + amount_w > room {
            amount = "###".into();
            if symbol_w + gap + text_width(app, "###", style.bold) > room {
                symbol = "";
            }
        }
        let font = cell_font_for(app, style.bold, style.italic);
        let mut out = Vec::new();
        if !symbol.is_empty() {
            out.push(
                text(symbol.to_string())
                    .key(format!("{p}-currency"))
                    .a11y_hidden()
                    .font(font)
                    .color(ink)
                    .align(Align::Start)
                    .align_y(Align::Center)
                    .truncate_fade()
                    .absolute(x, y)
                    .size(w, h)
                    .px(pad(app))
                    .inert(),
            );
        }
        out.push(
            text(amount)
                .key(p.to_string())
                .label(app.calc.display(sheet, p))
                .font(font)
                .color(ink)
                .align(Align::End)
                .align_y(Align::Center)
                .truncate_fade()
                .absolute(x, y)
                .size(w, h)
                .px(pad(app))
                .inert(),
        );
        return out;
    }
    let mut shown = app.calc.display(sheet, p);
    let align = style.align.unwrap_or(match value {
        Value::Num(_) => HAlign::Right,
        Value::Bool(_) | Value::Err(_) => HAlign::Center,
        _ => HAlign::Left,
    });
    let need = text_width(app, &shown, style.bold);
    let room = w - 2.0 * pad(app);
    let (mut x, mut w) = (x, w);
    let merged = sheet.merge_at(p).is_some();
    if let Value::Num(n) = value {
        if need > room && !style.wrap {
            shown = squeeze(
                app,
                *n,
                format,
                style.decimals,
                style.date_style,
                room,
                style.bold,
            );
        }
    } else if need > room && align != HAlign::Center && !style.wrap && !merged {
        // Text runs on over empty neighbours.
        let free = |c: u32| {
            let q = Pos::new(c, p.row);
            sheet.input(q).is_empty()
                && sheet.merge_at(q).is_none()
                && app.editing.as_ref().is_none_or(|e| e.pos != q)
        };
        let mut c = p.col;
        while need > w - 2.0 * pad(app) {
            if align == HAlign::Right {
                if c == 0 || !free(c - 1) {
                    break;
                }
                c -= 1;
                x -= col_w(app, c);
            } else {
                c += 1;
                if c >= sheet.cols() || !free(c) {
                    break;
                }
            }
            w += col_w(app, c);
        }
    }
    let mut e = text(shown)
        .key(p.to_string())
        .font(cell_font_for(app, style.bold, style.italic))
        .color(ink)
        .align(match align {
            HAlign::Left => Align::Start,
            HAlign::Center => Align::Center,
            HAlign::Right => Align::End,
        })
        .align_y(Align::Center)
        .absolute(x, y)
        .size(w, h)
        .px(pad(app));
    e = if style.wrap {
        e.wrap_anywhere()
    } else {
        e.truncate_fade()
    };
    vec![e.inert()]
}

/// A line through `ns` across a cell `w` wide, flat when there is only one.
fn spark(app: &App, ns: &[f64], w: f32, height: f32, ink: Color) -> Shape {
    let margin = 6.0 * zoom(app);
    let pad = pad(app);
    let (left, right) = (pad, (w - pad).max(pad));
    let step = (right - left) / (ns.len().max(2) - 1) as f32;
    let mut points: Vec<[f32; 2]> = (value::heights(ns).into_iter().enumerate())
        .map(|(i, h)| {
            let y = margin + (height - 2.0 * margin).max(0.0) * (1.0 - h as f32);
            [left + step * i as f32, y]
        })
        .collect();
    if let [[_, y]] = points[..] {
        points.push([right, y]);
    }
    Shape::new().stroke(points, 1.5 * zoom(app), ink)
}

/// A number too wide for its column, with fewer decimals until it fits, or `###`.
fn squeeze(
    app: &App,
    n: f64,
    format: Format,
    decimals: Option<u8>,
    date_style: crate::engine::DateStyle,
    room: f32,
    bold: bool,
) -> String {
    if format == Format::Auto && decimals.is_none() {
        for digits in (1..10).rev() {
            let s = value::general_local(n, digits);
            let whole = s
                .trim_start_matches('-')
                .split('.')
                .next()
                .map_or(0, str::len);
            if whole > digits {
                break;
            }
            if text_width(app, &s, bold) <= room {
                return s;
            }
        }
    }
    let shown = value::display_with_date(&Value::Num(n), format, decimals, date_style);
    // The width is an estimate, so allow a little over before giving up on the number.
    if text_width(app, &shown, bold) <= room + 5.0 * zoom(app) {
        shown
    } else {
        "###".into()
    }
}

/// The selection, the fill preview, the copied block, and references in the open formula.
fn marks(app: &App, t: &Theme, layer: Layer) -> Vec<El> {
    let mut out = Vec::new();
    let sheet = app.sheet();
    let (fr, fc) = (sheet.frozen_rows, sheet.frozen_cols);
    let sel = app.sel();
    let r = sel.rect();
    if let Some(c) = &app.clip
        && c.doc == app.doc().id
        && meets(layer, c.rect)
    {
        out.push(
            boxed(app, layer, c.rect)
                .key("copied")
                .border(1.0, t.accent.alpha(0.55))
                .radius(2.0),
        );
    }
    if let Some(e) = &app.editing {
        if app.input.text.starts_with('=') {
            for (i, (reference, _)) in parse::references(&app.input.text).iter().enumerate() {
                let r = app.sheet().trim(clamp(app, reference.rect()));
                if meets(layer, r) {
                    let c = t.reference(i);
                    out.push(
                        boxed(app, layer, r)
                            .key(format!("ref-{i}"))
                            .fill(c.alpha(0.08))
                            .border(1.5, c)
                            .radius(2.0),
                    );
                }
            }
        }
        if e.place == Place::Bar && meets(layer, Rect::cell(e.pos)) {
            out.push(
                boxed(app, layer, Rect::cell(e.pos))
                    .key("selection")
                    .border(2.0, t.accent)
                    .radius(2.0),
            );
        }
        return out;
    }
    let pane_rows_frozen = fr > 0 && layer.rows.0 < fr;
    let pane_cols_frozen = fc > 0 && layer.cols.0 < fc;
    let handle = handle_corner(app);
    let boundary = fr > 0 && handle.is_some_and(|p| p.row + 1 == fr);
    // The lower half of a handle on the last frozen row hangs below the top strip, in the
    // scrolling body. The matching upper half is drawn with the top strip in `view`.
    if boundary
        && !pane_rows_frozen
        && !pane_cols_frozen
        && let Some(p) = handle.filter(|p| p.col >= fc)
    {
        let at = (col_x(app, p.col + 1), layer.y(app, p.row + 1));
        out.push(
            fill_handle(t, at)
                .key("fill-handle-below")
                .label("Fill handle")
                .sticky_top(strip_height(app) - 8.0),
        );
    }
    if !meets(layer, r) {
        return out;
    }
    if !r.is_single() {
        out.push(
            boxed(app, layer, r)
                .key("range")
                .fill(t.accent.alpha(if t.dark { 0.16 } else { 0.09 })),
        );
        let active_merged = app
            .sheet()
            .merge_at(sel.active)
            .is_some_and(|m| m == r);
        if !active_merged && meets(layer, Rect::cell(sel.active)) {
            let one = boxed(app, layer, Rect::cell(sel.active));
            out.push(one.key("active").border(1.0, t.accent.alpha(0.6)));
        }
    }
    out.push(
        boxed(app, layer, r)
            .key("selection")
            .border(2.0, t.accent)
            .radius(2.0),
    );
    if let Some(Hold::Fill(dst)) = app.hold
        && meets(layer, dst)
    {
        out.push(
            boxed(app, layer, dst)
                .key("fill")
                .fill(t.accent.alpha(0.06))
                .border(1.0, t.accent)
                .radius(2.0),
        );
    }
    let owns_corner = handle.filter(|p| {
        let row_ok = (fr > 0 && p.row < fr) == pane_rows_frozen;
        let col_ok = (fc > 0 && p.col < fc) == pane_cols_frozen;
        row_ok && col_ok
    });
    if !boundary
        && !pane_cols_frozen
        && let Some(p) = owns_corner
        && meets(layer, Rect::cell(p))
        && let Some(at) = handle.map(|q| (col_x(app, q.col + 1), layer.y(app, q.row + 1)))
    {
        out.push(
            fill_handle(t, at)
                .key("fill-handle")
                .label("Fill handle"),
        );
    }
    out
}

/// Where the fill handle goes: the selection's bottom-right cell, unless a cell is open or the
/// selection reaches the last row or column.
fn handle_corner(app: &App) -> Option<Pos> {
    let r = app.sel().rect();
    let whole = r.max.row + 1 == app.sheet().rows() || r.max.col + 1 == app.sheet().cols();
    (app.editing.is_none() && !whole).then_some(r.max)
}

/// A small dot in a larger target, centred on the selection's bottom-right corner at `(x, y)`.
fn fill_handle(t: &Theme, (x, y): (f32, f32)) -> El {
    el().absolute(x - 8.0, y - 8.0)
        .size(14.0, 14.0)
        .center()
        .cursor(Cursor::Crosshair)
        .on_drag(fill_drag)
        .child(
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(t.accent)
                .border(1.5, t.bg),
        )
}

fn clamp(app: &App, r: Rect) -> Rect {
    let last = Pos::new(app.sheet().cols() - 1, app.sheet().rows() - 1);
    let cut = |p: Pos| Pos::new(p.col.min(last.col), p.row.min(last.row));
    Rect {
        min: cut(r.min),
        max: cut(r.max),
    }
}

fn editor(app: &App, t: &Theme, layer: Layer, p: Pos, place: Place) -> El {
    let sheet = app.sheet();
    let style = sheet.style(p);
    let area = sheet.merge_at(p).unwrap_or_else(|| Rect::cell(p));
    let x = col_x(app, area.min.col);
    let w = col_x(app, area.max.col + 1) - x;
    let y = layer.y(app, area.min.row);
    let h = layer.y(app, area.max.row + 1) - y;
    let z = zoom(app);
    // Typing in the cell covers its fill.
    let fill = style.fill.filter(|_| place == Place::Bar);
    let ink = style.color.map_or(t.text_on(fill), |c| t.ink(c));
    let font = cell_font_for(app, style.bold, style.italic);
    if place == Place::Bar {
        let shown = text(app.input.text.clone()).font(font).color(ink);
        return shown
            .truncate_fade()
            .align_y(Align::Center)
            .absolute(x, y)
            .size(w, h)
            .px(pad(app))
            .inert();
    }
    // Grows with its text, to the edge of the visible pane. A frozen pane clips its cells, and a
    // cell at the edge can start with less room than its own width; keeping the editor inside
    // the pane lets the wrapped field grow and keep the caret visible.
    let (pane_l, pane_r) = if sheet.frozen_cols > 0 && layer.cols.1 <= sheet.frozen_cols {
        (
            0.0,
            (app.viewport[2] - gutter(app) - 8.0).max(1.0),
        )
    } else {
        let sx = app.scroll.get()[0];
        (
            sx + col_x(app, sheet.frozen_cols),
            sx + app.viewport[2] - gutter(app) - 8.0,
        )
    };
    let want = text_width(app, &app.input.text, style.bold) + 2.0 * pad(app) + 16.0 * z;
    let desired = want.max(w);
    let pane_w = (pane_r - pane_l).max(1.0);
    let (left, width) = if x >= pane_l && pane_r - x >= w.min(pane_w) {
        (x, desired.min(pane_r - x))
    } else {
        let width = desired.min(pane_w);
        (x.min(pane_r - width).max(pane_l), width)
    };
    let line_h = CELL_LINE * z;
    let font = cell_font_for(app, style.bold, style.italic).lh(line_h);
    let top = if area.min.row < sheet.frozen_rows {
        app.viewport[1] + head_h(app) + frozen_row_y(app, area.min.row)
    } else {
        app.viewport[1] + strip_height(app) + body_y(app, area.min.row) - app.scroll.get()[1]
    };
    let pane_top = app.viewport[1] + head_h(app) - 1.0;
    let bottom = app.viewport[1] + app.viewport[3] - 8.0;
    let vpad = ((h - line_h) * 0.5).max(0.0);
    let inner_w = (width - 2.0 * (pad(app) + 1.0) - 2.0).max(1.0) / z;
    let needed = wrap_lines(&app.input.text, inner_w, style.bold).max(1);
    let avail = (bottom - pane_top).max(line_h + 2.0 * vpad + 4.0);
    let max_lines = (((avail - 2.0 * vpad - 4.0) / line_h).floor() as usize).max(1);
    let reserve = needed + usize::from(needed > 1);
    let wanted = (reserve as f32 * line_h + 2.0 * vpad + 4.0).min(avail);
    let screen_top = top - 1.0;
    let target_top = (bottom - wanted).min(screen_top).max(pane_top);
    let y = y - (screen_top - target_top).max(0.0);
    let field = text_input(&app.input, font)
        .key(Place::Cell.key())
        .label(format!("Edit {p}"))
        .wrap_anywhere()
        .color(ink)
        .caret(t.accent, t.accent.alpha(0.25))
        .no_focus_ring()
        .reveal_caret_on_focus(true)
        .w_full()
        .px(pad(app) + 1.0)
        .on_edit(|s: &mut App| &mut s.input)
        .on_input_key(App::edit_key);
    col().key("editor")
        .absolute(left - 1.0, y)
        .w(width + 2.0)
        .py(vpad)
        .fill(t.bg)
        .border(2.0, t.accent)
        .radius(4.0)
        .shadow(2.0, 10.0, t.shadow)
        .child(auto_grow(field, 1, max_lines))
}

fn row_handle(t: &Theme, row: u32, y: f32, gutter: f32, grab: f32) -> El {
    el().key(format!("row-resize-{row}"))
        .absolute(0.0, y)
        .size(gutter, grab)
        .center()
        .cursor(Cursor::ResizeRow)
        .hover_group()
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| resize_row(s, d, tx, row))
        .child(
            el().size((gutter - 8.0).max(4.0), 2.0)
                .radius(1.0)
                .fill(t.accent)
                .group_opacity(0.0, 1.0),
        )
}

fn letters(app: &App, t: &Theme, cols: (u32, u32)) -> Vec<El> {
    let sel = app.sel().rect();
    let mut out = Vec::new();
    let head = head_h(app);
    for c in cols.0..cols.1 {
        let x = col_x(app, c);
        let w = col_w(app, c);
        let on = (sel.min.col..=sel.max.col).contains(&c);
        out.push(
            heading(t, on, col_name(c))
                .key(format!("col-{c}"))
                .label(format!("Column {}", col_name(c)))
                .absolute(x, 0.0)
                .size(w, head),
        );
        out.push(
            el().key(format!("resize-{c}"))
                .absolute(x + w - 5.0, 0.0)
                .size(9.0, head)
                .center()
                .cursor(Cursor::ResizeColumn)
                .hover_group()
                .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| resize(s, d, tx, c))
                .child(
                    el().size(2.0, (head - 8.0).max(2.0))
                        .radius(1.0)
                        .fill(t.accent)
                        .group_opacity(0.0, 1.0),
                ),
        );
    }
    out
}

fn row_headers(
    app: &App,
    t: &Theme,
    rows: (u32, u32),
    y_of: impl Fn(&App, u32) -> f32,
    gutter_w: f32,
) -> Vec<El> {
    let sel = app.sel().rect();
    let mut out = Vec::new();
    for r in rows.0..rows.1 {
        let y = y_of(app, r);
        let h = row_height(app, r);
        let grab = (h * 0.35).clamp(5.0, 9.0);
        let on = (sel.min.row..=sel.max.row).contains(&r);
        out.push(
            heading(t, on, (r + 1).to_string())
                .key(format!("row-{r}"))
                .label(format!("Row {}", r + 1))
                .absolute(0.0, y)
                .size(gutter_w, h),
        );
        out.push(row_handle(t, r, y + h - grab, gutter_w, grab));
    }
    out
}

fn heading(t: &Theme, on: bool, label: String) -> El {
    let (ink, weight) = if on {
        (t.accent, 600.0)
    } else {
        (t.muted, 500.0)
    };
    let e = text(label)
        .font(font(11.0, weight))
        .color(ink)
        .align(Align::Center)
        .align_y(Align::Center);
    if on {
        e.fill(t.accent.alpha(if t.dark { 0.18 } else { 0.10 }))
    } else {
        e
    }
}

pub fn view(app: &App, t: &Theme, kit: &Kit, hair: f32) -> El {
    let sheet = app.sheet();
    let editing = app.editing.as_ref().map(|e| e.pos);
    let (fr, fc) = (sheet.frozen_rows, sheet.frozen_cols);
    let width = col_x(app, sheet.cols());
    let top = strip_height(app);
    let height = body_height(app);
    let gutter_w = gutter(app);
    let head = head_h(app);
    let frozen_w = col_x(app, fc);
    let rule = |x: f32, y: f32, w: f32, h: f32, c: Color| el().absolute(x, y).size(w, h).fill(c);

    let main_cols = (
        app.band.cols.0.max(fc),
        app.band.cols.1.min(sheet.cols()),
    );
    let main_rows = (
        app.band.rows.0.max(fr),
        app.band.rows.1.min(sheet.rows()),
    );
    let frozen_rows = (0, fr);
    let frozen_cols = (0, fc);

    let body = el()
        .key("cells")
        .role("grid")
        .label("Cells")
        .absolute(gutter_w, 0.0)
        .size(width, height)
        .cursor(Cursor::Default)
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Body))
        .on_secondary_press(|s: &mut App, at, tx| context_menu(s, at, tx, Zone::Body))
        .children(layer(
            app,
            t,
            hair,
            Layer {
                rows: main_rows,
                cols: main_cols,
                origin: (fr, 0.0),
            },
        ));

    let numbers = row_headers(app, t, main_rows, body_y, gutter_w);
    let gutter_el = el()
        .key("gutter")
        .size(gutter_w, height)
        .fill(t.header)
        .sticky_left(0.0)
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Gutter))
        .on_secondary_press(|s: &mut App, at, tx| context_menu(s, at, tx, Zone::Gutter))
        .children(numbers)
        .child(rule(gutter_w - hair, 0.0, hair, height, t.edge));

    let mut rows_el = el().key("rows").size(gutter_w + width, height).child(body);
    if fc > 0 {
        let frozen_body = el()
            .key("frozen-cells")
            .absolute(gutter_w, 0.0)
            .size(frozen_w, height)
            .fill(t.bg)
            .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Body))
            .on_secondary_press(|s: &mut App, at, tx| context_menu(s, at, tx, Zone::Body))
            .children(layer(
                app,
                t,
                hair,
                Layer {
                    rows: main_rows,
                    cols: frozen_cols,
                    origin: (fr, 0.0),
                },
            ));
        // A long editor may extend past the frozen pane so its text stays on screen.
        let frozen_body = if editing.is_some_and(|p| p.col < fc && p.row >= fr) {
            frozen_body
        } else {
            frozen_body.clip_soft(0.0)
        };
        let mut body_left = el()
            .key("frozen-left")
            .absolute(0.0, 0.0)
            .size(gutter_w + frozen_w, height)
            .sticky_left(0.0)
            .child(frozen_body)
            .child(rule(gutter_w + frozen_w - hair, 0.0, hair, height, t.edge));
        if let Some(p) = handle_corner(app) {
            let row_frozen = fr > 0 && p.row < fr;
            let col_frozen = fc > 0 && p.col < fc;
            if col_frozen {
                let cx = gutter_w + col_x(app, p.col + 1);
                if row_frozen {
                    if p.row + 1 == fr {
                        body_left = body_left.child(
                            fill_handle(t, (cx, 0.0))
                                .key("fill-handle-below")
                                .label("Fill handle")
                                .sticky_top(strip_height(app) - 8.0),
                        );
                    }
                } else {
                    let cy = body_y(app, p.row + 1);
                    body_left = body_left.child(
                        fill_handle(t, (cx, cy))
                            .key("fill-handle")
                            .label("Fill handle"),
                    );
                }
            }
        }
        rows_el = rows_el.child(body_left);
    }
    rows_el = rows_el.child(gutter_el);

    let mut strip = el()
        .key("strip")
        .absolute(gutter_w, 0.0)
        .size(width, top)
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Strip))
        .on_secondary_press(|s: &mut App, at, tx| context_menu(s, at, tx, Zone::Strip));
    if !editing.is_some_and(|p| p.row < fr && p.col >= fc) {
        strip = strip.clip_soft(0.0);
    }
    strip = strip.children(letters(app, t, main_cols));
    if fr > 0 {
        strip = strip
            .child(rule(0.0, head - hair, width, hair, t.edge))
            .children(layer(
                app,
                t,
                hair,
                Layer {
                    rows: frozen_rows,
                    cols: main_cols,
                    origin: (0, head),
                },
            ));
    }

    let corner = el()
        .key("corner")
        .label("Select all")
        .size(gutter_w, head)
        .fill(t.header)
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Corner))
        .child(rule(gutter_w - hair, 0.0, hair, head, t.edge));
    let mut head_left = el()
        .key("frozen-head")
        .absolute(0.0, 0.0)
        .size(gutter_w + frozen_w, top)
        .sticky_left(0.0)
        .child(corner);
    if fc > 0 {
        let frozen_letters = el()
            .key("frozen-letters")
            .absolute(gutter_w, 0.0)
            .size(frozen_w, head)
            .fill(t.header)
            .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Strip))
            .on_secondary_press(|s: &mut App, at, tx| context_menu(s, at, tx, Zone::Strip))
            .children(letters(app, t, frozen_cols));
        head_left = head_left.child(frozen_letters);
    }
    if fr > 0 {
        let frozen_numbers = row_headers(app, t, frozen_rows, frozen_row_y, gutter_w);
        let frozen_gutter = el()
            .key("frozen-gutter")
            .absolute(0.0, head)
            .size(gutter_w, top - head)
            .fill(t.header)
            .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Gutter))
            .on_secondary_press(|s: &mut App, at, tx| context_menu(s, at, tx, Zone::Gutter))
            .children(frozen_numbers)
            .child(rule(gutter_w - hair, 0.0, hair, top - head, t.edge));
        head_left = head_left.child(frozen_gutter);
    }
    if fr > 0 && fc > 0 {
        let frozen_top = el()
            .key("frozen-top")
            .absolute(gutter_w, head)
            .size(frozen_w, top - head)
            .fill(t.bg)
            .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| pointer(s, d, tx, Zone::Strip))
            .on_secondary_press(|s: &mut App, at, tx| context_menu(s, at, tx, Zone::Strip))
            .children(layer(
                app,
                t,
                hair,
                Layer {
                    rows: frozen_rows,
                    cols: frozen_cols,
                    origin: (0, 0.0),
                },
            ));
        let frozen_top = if editing.is_some_and(|p| p.row < fr && p.col < fc) {
            frozen_top
        } else {
            frozen_top.clip_soft(0.0)
        };
        head_left = head_left.child(frozen_top);
    }
    if fr > 0 {
        head_left = head_left.child(rule(0.0, head - hair, gutter_w + frozen_w, hair, t.edge));
    }
    head_left = head_left.child(rule(gutter_w - hair, 0.0, hair, top, t.edge));
    if fc > 0 {
        head_left = head_left.child(rule(
            gutter_w + frozen_w - hair,
            0.0,
            hair,
            top,
            t.edge,
        ));
    }
    if let Some(p) = handle_corner(app) {
        let row_frozen = fr > 0 && p.row < fr;
        let col_frozen = fc > 0 && p.col < fc;
        if row_frozen && col_frozen {
            let cx = gutter_w + col_x(app, p.col + 1);
            if p.row + 1 < fr {
                let cy = head + frozen_row_y(app, p.row + 1);
                head_left = head_left.child(
                    fill_handle(t, (cx, cy))
                        .key("fill-handle")
                        .label("Fill handle"),
                );
            } else {
                head_left = head_left.child(
                    el().absolute(cx - 8.0, top - 8.0)
                        .size(14.0, 8.0)
                        .clip_soft(0.0)
                        .child(
                            fill_handle(t, (8.0, 8.0))
                                .key("fill-handle")
                                .label("Fill handle"),
                        ),
                );
            }
        }
    }

    let mut head_el = el()
        .key("head")
        .size(gutter_w + width, top)
        .fill(t.bg)
        .sticky_top(0.0)
        .child(
            el().absolute(0.0, 0.0)
                .size(gutter_w + width, head)
                .fill(t.header),
        )
        .child(strip)
        .child(head_left)
        .child(rule(0.0, top - hair, gutter_w + width, hair, t.edge));
    // The top half of a handle on the last frozen row, over the divider; the body draws the
    // half that hangs below it.
    if let Some(p) = handle_corner(app)
        && fr > 0
        && p.row + 1 == fr
        && p.col >= fc
    {
        let x = gutter_w + col_x(app, p.col + 1);
        head_el = head_el.child(
            el().absolute(x - 8.0, top - 8.0)
                .size(14.0, 8.0)
                .clip_soft(0.0)
                .child(
                    fill_handle(t, (8.0, 8.0))
                        .key("fill-handle")
                        .label("Fill handle"),
                ),
        );
    }

    let content = col()
        .key("sheet")
        .w(gutter_w + width)
        .h(top + height)
        .child(head_el)
        .child(rows_el)
        .on_layout_tx(|s: &mut App, _, tx| {
            if band_covers(s) {
                tx.live_only();
            } else {
                s.band = band(s);
                tx.instant();
            }
        })
        // Nothing in the sheet moves or fades: every change lands in the next frame.
        .instant_changes()
        .motion(Spring::NONE);

    let scroll = app.scroll.clone();
    col()
        .key(SCROLLER)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(t.bg)
        .scroll_xy()
        .on_scroll_offset(move |at| scroll.set([at.offset[0].max(0.0), at.offset[1].max(0.0)]))
        .on_layout_tx(|s: &mut App, r, tx| {
            let same = s.viewport == r;
            s.viewport = r;
            if same || band_covers(s) {
                tx.live_only();
            } else {
                s.band = band(s);
            }
        })
        .child(content)
        .scroll_bars_xy(kit)
}

#[cfg(test)]
mod tests {
    use rune::prefs::Prefs;

    use super::*;

    #[test]
    fn zoom_scales_cells_but_not_header_chrome() {
        let mut app = App::with(Prefs::memory());
        app.zoom = 200;
        assert_eq!(gutter(&app), GUTTER);
        assert_eq!(head_h(&app), HEAD_H);
        assert_eq!(col_w(&app, 0), app.sheet().width(0) * 2.0);
        assert_eq!(row_height(&app, 0), app.sheet().row_height(0) * 2.0);
        app.zoom = 50;
        assert_eq!(gutter(&app), GUTTER);
        assert_eq!(head_h(&app), HEAD_H);
        assert_eq!(col_w(&app, 0), app.sheet().width(0) * 0.5);
        assert_eq!(row_height(&app, 0), app.sheet().row_height(0) * 0.5);
    }

    #[test]
    fn grid_ruling_over_coloured_cells_uses_contrasting_ink() {
        for dark in [false, true] {
            let t = crate::theme::theme(dark);
            let on_black = grid_ink_on_fill(&t, crate::engine::Tint::Black);
            assert_eq!(on_black, rune::Color::WHITE.alpha(0.10));
            let on_white = grid_ink_on_fill(&t, crate::engine::Tint::White);
            assert_eq!(on_white, rune::Color::BLACK.alpha(0.16));
        }
        let dark = crate::theme::theme(true);
        assert_eq!(
            grid_ink_on_fill(&dark, crate::engine::Tint::Green),
            rune::Color::WHITE.alpha(0.10)
        );
        let light = crate::theme::theme(false);
        assert_eq!(
            grid_ink_on_fill(&light, crate::engine::Tint::Green),
            rune::Color::BLACK.alpha(0.16)
        );
    }

    #[test]
    fn bold_gridlines_double_cell_rule_thickness_and_use_pure_monochrome() {
        let mut app = App::with(Prefs::memory());
        for dark in [false, true] {
            let t = crate::theme::theme(dark);
            assert_eq!(grid_hair(&app, 1.0), 1.0);
            assert_eq!(grid_line(&app, &t), t.line);
            app.doc_mut().sheet.bold_grid = true;
            assert_eq!(grid_hair(&app, 1.0), 2.0);
            assert_eq!(grid_hair(&app, 0.5), 1.0);
            let expected = if dark { 0xFFFFFF } else { 0x000000 };
            assert_eq!(grid_line(&app, &t), rune::Color::srgb(expected));
            app.doc_mut().sheet.bold_grid = false;
        }
    }
}
