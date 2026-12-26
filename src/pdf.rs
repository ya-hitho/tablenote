//! Exports a table to PDF: the used cells on white paper, with the page size following the
//! content.
//!
//! Each page is rasterized by Rune's offscreen renderer at 192 dpi (two pixels per UI unit) and
//! placed on a custom PDF page sized to the rows on it. Tall tables split between rows, repeating
//! the frozen rows, and wide tables scale down to fit the page width limit.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use rune::print::PrintPage;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::text::TextSystem;
use rune::{Align, Color, Cx, El, Env, Runtime, Shape, TextStyle, Tx, canvas, el, text};

use crate::app::{App, now_serial};
use crate::engine::sheet::{DEFAULT_ROW_HEIGHT, Sheet};
use crate::engine::{Calc, Format, HAlign, Pos, Rect, Value};
use crate::grid::{
    CELL_LINE, PAD, WRAP_PAD, bold_grid_hair, bold_grid_ink, grid_ink_on_fill, wrap_lines,
};
use crate::money::Money;
use crate::theme::{Theme, cell_font, text_width, theme};

/// Padding around the table on each page, in PDF points.
const PAD_PT: f32 = 18.0;
/// One UI unit prints at 96 per inch: 0.75 PDF points.
const PT_PER_UI: f32 = 0.75;
/// Pixels per UI unit when the table fits the page width.
const PIXELS_PER_UI: f32 = 2.0;
/// PDF points per raster pixel at that resolution (192 dpi).
const PT_PER_PIXEL: f32 = PT_PER_UI / PIXELS_PER_UI;
/// The largest page side, in PDF points (20 inches). A table wider than this scales down; a
/// taller one splits between rows.
const MAX_PAGE_PT: f32 = 1440.0;
/// The gridline thickness in UI units.
const HAIR: f32 = 0.5;

/// One page of the PDF and the raster render of it.
struct Page {
    /// Page width in PDF points, including padding.
    width_pt: f32,
    /// Page height in PDF points, including padding.
    height_pt: f32,
    /// Uniform padding in PDF points.
    pad_pt: f32,
    /// Pixels per UI unit for the offscreen render.
    scale: f32,
    /// Logical size given to the runtime.
    view: (f32, f32),
    /// Pixel size of the raster image.
    pixels: (u32, u32),
    draw: Vec<Draw>,
}

#[derive(Clone)]
enum Draw {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
    },
    Label {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        text: String,
        font: TextStyle,
        color: Color,
        align: Align,
        wrap: bool,
    },
    Spark {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        points: Vec<[f32; 2]>,
        color: Color,
    },
}

impl Page {
    fn view(&self) -> Vec<El> {
        self.draw
            .iter()
            .map(|op| match op {
                Draw::Rect {
                    x,
                    y,
                    w,
                    h,
                    color,
                } => el().absolute(*x, *y).size(*w, *h).fill(*color),
                Draw::Label {
                    x,
                    y,
                    w,
                    h,
                    text: shown,
                    font,
                    color,
                    align,
                    wrap,
                } => {
                    let mut e = text(shown.clone())
                        .font(*font)
                        .color(*color)
                        .align(*align)
                        .align_y(Align::Center)
                        .absolute(*x, *y)
                        .size(*w, *h)
                        .px(PAD);
                    e = if *wrap {
                        e.wrap_anywhere()
                    } else {
                        e.truncate_fade()
                    };
                    e
                }
                Draw::Spark {
                    x,
                    y,
                    w,
                    h,
                    points,
                    color,
                } => canvas(Shape::new().stroke(points.clone(), 1.5, *color))
                    .absolute(*x, *y)
                    .size(*w, *h)
                    .inert(),
            })
            .collect()
    }
}

fn page_view(page: &Page, _: &mut Cx<Page>) -> El {
    el().w_full()
        .h_full()
        .fill(Color::srgb(0xFF_FFFF))
        .children(page.view())
}

/// Builds a PDF of `sheet`. `title` names the document and becomes the PDF title.
pub fn build(sheet: &Sheet, title: &str) -> Result<Vec<u8>, String> {
    let (cols, rows) = sheet.used();
    if cols == 0 || rows == 0 {
        return Err("This table is empty.".into());
    }
    let mut calc = Calc::default();
    calc.run(sheet, now_serial());
    let pages = layout(sheet, &calc, cols, rows);
    let rasters = render(pages)?;
    encode(&rasters, if title.trim().is_empty() { "Untitled" } else { title })
}

/// Shows the save dialog, renders the table after a path is chosen, and reports the outcome.
pub fn export_dialog(
    tx: &mut Tx,
    sheet: Sheet,
    title: String,
    on_done: impl FnOnce(&mut Tx, Result<Option<PathBuf>, String>) + 'static,
) {
    if sheet.used() == (0, 0) {
        on_done(tx, Err("This table is empty.".into()));
        return;
    }
    let name = if title.is_empty() {
        "Untitled"
    } else {
        title.as_str()
    };
    let options = rune::FileDialogOptions {
        title: "Export PDF".into(),
        file_name: Some(format!("{}.pdf", name.replace(['/', ':'], "-"))),
        filters: vec![("PDF".into(), vec!["pdf".into()])],
        ..Default::default()
    };
    tx.save_file(options, move |_: &mut App, picked, tx| {
        let outcome = match picked {
            Ok(Some(path)) => build(&sheet, &title)
                .and_then(|bytes| {
                    std::fs::write(&path, bytes).map_err(|e| format!("Couldn’t export: {e}"))
                })
                .map(|()| Some(path)),
            Ok(None) => Ok(None),
            Err(e) => Err(format!("Couldn’t export: {}", e.0)),
        };
        on_done(tx, outcome);
    });
}

/// The page dimensions and drawing operations for each page of the table.
fn layout(sheet: &Sheet, calc: &Calc, cols: u32, rows: u32) -> Vec<Page> {
    let t = theme(false);
    let total_w: f32 = (0..cols).map(|c| sheet.width(c)).sum();
    let heights: Vec<f32> = (0..rows)
        .map(|r| row_height(sheet, calc, r))
        .collect();
    let max_content_pt = MAX_PAGE_PT - 2.0 * PAD_PT;
    let width_scale = (max_content_pt / (total_w * PT_PER_UI)).min(1.0);
    let base_pt_per_ui = PT_PER_UI * width_scale;

    let frozen = sheet.frozen_rows.min(rows);
    let repeated = frozen > 0
        && rows > frozen
        && !sheet
            .merges()
            .values()
            .any(|m| m.min.row < frozen && m.max.row >= frozen);
    let header_h: f32 = (0..frozen)
        .map(|r| heights[r as usize])
        .sum();
    let capacity = if repeated {
        (max_content_pt / base_pt_per_ui - header_h).max(
            heights
                .get(frozen as usize)
                .copied()
                .unwrap_or(DEFAULT_ROW_HEIGHT),
        )
    } else {
        max_content_pt / base_pt_per_ui
    };

    // Consecutive rows linked by a merged area stay on the same page.
    let merges: Vec<Rect> = sheet.merges().values().copied().collect();
    let start = if repeated { frozen } else { 0 };
    let mut blocks: Vec<(u32, u32, f32)> = Vec::new();
    let mut r = start;
    while r < rows {
        let mut end = r;
        loop {
            let mut next = end;
            for m in &merges {
                if m.min.row <= end && m.max.row > end {
                    next = next.max(m.max.row);
                }
            }
            if next == end {
                break;
            }
            end = next.min(rows - 1);
        }
        let h: f32 = (r..=end).map(|q| heights[q as usize]).sum();
        blocks.push((r, end, h));
        r = end + 1;
    }

    let mut groups: Vec<Vec<u32>> = Vec::new();
    let mut current: Vec<u32> = Vec::new();
    let mut data_h = 0.0;
    let frozen_row = |q: u32| repeated && q < frozen;
    if repeated {
        current.extend(0..frozen);
    }
    for (first, last, block_h) in blocks {
        let has_data = current.iter().any(|&q| !frozen_row(q));
        if has_data && data_h + block_h > capacity {
            groups.push(std::mem::take(&mut current));
            if repeated {
                current.extend(0..frozen);
            }
            data_h = 0.0;
        }
        for q in first..=last {
            current.push(q);
        }
        data_h += block_h;
    }
    if current.iter().any(|&q| !frozen_row(q)) || groups.is_empty() {
        groups.push(current);
    }

    groups
        .into_iter()
        .map(|page_rows| build_page(sheet, calc, &t, cols, &heights, &page_rows, base_pt_per_ui))
        .collect()
}

/// A row's height before zoom: its chosen height, or what its wrapped text needs.
pub(crate) fn row_height(sheet: &Sheet, calc: &Calc, row: u32) -> f32 {
    if let Some(h) = sheet.heights().get(&row) {
        return *h;
    }
    let mut need = DEFAULT_ROW_HEIGHT;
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
        let shown = calc.display(sheet, p);
        let lines = wrap_lines(&shown, room, cell.style.bold);
        let needed = lines as f32 * CELL_LINE + WRAP_PAD;
        let mut row_need = needed;
        if area.max.row > area.min.row {
            let others: f32 = (area.min.row + 1..=area.max.row)
                .map(|r| {
                    sheet
                        .heights()
                        .get(&r)
                        .copied()
                        .unwrap_or(DEFAULT_ROW_HEIGHT)
                })
                .sum();
            row_need = (needed - others).max(DEFAULT_ROW_HEIGHT);
        }
        need = need.max(row_need);
    }
    need
}

fn rect(draw: &mut Vec<Draw>, x: f32, y: f32, w: f32, h: f32, color: Color) {
    if w > 0.0 && h > 0.0 {
        draw.push(Draw::Rect { x, y, w, h, color });
    }
}

fn outline(draw: &mut Vec<Draw>, x: f32, y: f32, w: f32, h: f32, t: f32, color: Color) {
    rect(draw, x, y, w, t, color);
    rect(draw, x, y + h - t, w, t, color);
    rect(draw, x, y, t, h, color);
    rect(draw, x + w - t, y, t, h, color);
}

fn build_page(
    sheet: &Sheet,
    calc: &Calc,
    t: &Theme,
    cols: u32,
    heights: &[f32],
    rows: &[u32],
    base_pt_per_ui: f32,
) -> Page {
    let widths: Vec<f32> = (0..cols).map(|c| sheet.width(c)).collect();
    let mut xs = Vec::with_capacity(cols as usize + 1);
    let mut x = 0.0;
    for w in &widths {
        xs.push(x);
        x += *w;
    }
    let total_w = x;
    let content_h: f32 = rows.iter().map(|&r| heights[r as usize]).sum();
    let max_content_pt = MAX_PAGE_PT - 2.0 * PAD_PT;
    let pt_per_ui = base_pt_per_ui.min(max_content_pt / content_h.max(1.0));
    let scale = PIXELS_PER_UI * (pt_per_ui / PT_PER_UI);
    let max_pixels = ((MAX_PAGE_PT - 2.0 * PAD_PT) / PT_PER_PIXEL).floor();
    let pixels = (
        (total_w * scale).ceil().clamp(1.0, max_pixels) as u32,
        (content_h * scale).ceil().clamp(1.0, max_pixels) as u32,
    );
    let content_w_pt = pixels.0 as f32 * PT_PER_PIXEL;
    let content_h_pt = pixels.1 as f32 * PT_PER_PIXEL;
    let pad_pt = PAD_PT;
    let view = (pixels.0 as f32 / scale, pixels.1 as f32 / scale);

    let mut y = 0.0;
    let mut placed: Vec<(u32, f32, f32)> = Vec::with_capacity(rows.len());
    for &r in rows {
        let h = heights[r as usize];
        placed.push((r, y, h));
        y += h;
    }
    let row_at = |r: u32| placed.iter().find(|(source, _, _)| *source == r).copied();

    let mut draw = Vec::new();
    let line = if sheet.bold_grid {
        bold_grid_hair(HAIR)
    } else {
        HAIR
    };
    let ink = if sheet.bold_grid {
        bold_grid_ink(t)
    } else {
        t.line
    };

    // Cell fills.
    for &(r, ry, rh) in &placed {
        for c in 0..cols {
            let p = Pos::new(c, r);
            if sheet.merge_at(p).is_some() {
                continue;
            }
            let Some(cell) = sheet.cell(p) else {
                continue;
            };
            if let Some(tint) = cell.style.fill {
                draw.push(Draw::Rect {
                    x: xs[c as usize] - HAIR,
                    y: ry - HAIR,
                    w: widths[c as usize] + HAIR,
                    h: rh + HAIR,
                    color: t.fill(tint),
                });
            }
        }
    }

    // Gridlines.
    for (_, ry, rh) in &placed {
        let bottom = ry + rh;
        rect(&mut draw, 0.0, bottom - line, total_w, line, ink);
    }
    for c in 1..cols {
        let x = xs[c as usize] - line;
        rect(&mut draw, x, 0.0, line, content_h, ink);
    }

    // Coloured cells carry ruling that stands out against their fill.
    for &(r, ry, rh) in &placed {
        for c in 0..cols {
            let p = Pos::new(c, r);
            if sheet.merge_at(p).is_some() {
                continue;
            }
            let Some(cell) = sheet.cell(p) else {
                continue;
            };
            if let Some(tint) = cell.style.fill
                && !cell.style.bold_grid
            {
                let x = xs[c as usize];
                let left = if c == 0 { x } else { x - line };
                let top = if r == 0 || ry <= 0.0 { ry } else { ry - line };
                outline(
                    &mut draw,
                    left,
                    top,
                    x + widths[c as usize] - left,
                    ry + rh - top,
                    line,
                    grid_ink_on_fill(t, tint),
                );
            }
        }
    }

    // Outer border.
    if sheet.bold_grid {
        outline(&mut draw, 0.0, 0.0, total_w, content_h, line, ink);
    } else {
        outline(&mut draw, 0.0, 0.0, total_w, content_h, HAIR, t.edge);
    }

    // Merged areas cover the lines inside them.
    let mut merged_texts = Vec::new();
    for m in sheet.merges().values() {
        let Some((_, my, _)) = row_at(m.min.row) else {
            continue;
        };
        if row_at(m.max.row).is_none() {
            continue;
        }
        let complete = (m.min.row..=m.max.row).all(|r| row_at(r).is_some());
        if !complete {
            continue;
        }
        let mx = xs[m.min.col as usize];
        let mw: f32 = (m.min.col..=m.max.col)
            .map(|c| widths[c as usize])
            .sum();
        let mh: f32 = (m.min.row..=m.max.row)
            .map(|r| heights[r as usize])
            .sum();
        let style = sheet.style(m.min);
        let bg = style.fill.map_or(t.bg, |tint| t.fill(tint));
        let (edge, edge_ink) = if style.bold_grid {
            (bold_grid_hair(HAIR), bold_grid_ink(t))
        } else if let Some(tint) = style.fill {
            (line, grid_ink_on_fill(t, tint))
        } else {
            (line, ink)
        };
        let left = (mx - edge).max(0.0);
        let top = (my - edge).max(0.0);
        let w = mx + mw - left;
        let h = my + mh - top;
        rect(&mut draw, left, top, w, h, bg);
        outline(&mut draw, left, top, w, h, edge, edge_ink);
        if let Some(cell) = sheet.cell(m.min)
            && !cell.input.is_empty()
        {
            merged_texts.push((m.min, mx, my, mw, mh));
        }
    }

    // Selected cells with bold gridlines rule every edge, including shared edges.
    let bold_edge = bold_grid_hair(HAIR);
    let bold_ink = bold_grid_ink(t);
    for &(r, ry, rh) in &placed {
        for c in 0..cols {
            let p = Pos::new(c, r);
            if sheet.merge_at(p).is_some() {
                continue;
            }
            let Some(cell) = sheet.cell(p) else {
                continue;
            };
            if !cell.style.bold_grid {
                continue;
            }
            let x = xs[c as usize];
            let left = if c == 0 { x } else { x - bold_edge };
            let top = if r == 0 || ry <= 0.0 {
                ry
            } else {
                ry - bold_edge
            };
            outline(
                &mut draw,
                left,
                top,
                x + widths[c as usize] - left,
                ry + rh - top,
                bold_edge,
                bold_ink,
            );
        }
    }

    // Cell text.
    for &(r, ry, rh) in &placed {
        for c in 0..cols {
            let p = Pos::new(c, r);
            if sheet.merge_at(p).is_some() {
                continue;
            }
            let Some(cell) = sheet.cell(p) else {
                continue;
            };
            if cell.input.is_empty() {
                continue;
            }
            push_text(
                &mut draw,
                sheet,
                calc,
                t,
                p,
                xs[c as usize],
                ry,
                widths[c as usize],
                rh,
                cols,
                &widths,
                false,
            );
        }
    }
    for (p, mx, my, mw, mh) in merged_texts {
        push_text(
            &mut draw,
            sheet,
            calc,
            t,
            p,
            mx,
            my,
            mw,
            mh,
            cols,
            &widths,
            true,
        );
    }

    Page {
        width_pt: content_w_pt + 2.0 * pad_pt,
        height_pt: content_h_pt + 2.0 * pad_pt,
        pad_pt,
        scale,
        view,
        pixels,
        draw,
    }
}

#[allow(clippy::too_many_arguments)]
fn push_text(
    draw: &mut Vec<Draw>,
    sheet: &Sheet,
    calc: &Calc,
    t: &Theme,
    p: Pos,
    mut x: f32,
    y: f32,
    mut w: f32,
    h: f32,
    cols: u32,
    widths: &[f32],
    merged: bool,
) {
    let style = sheet.style(p);
    let computed = calc.values().get(&p);
    let value = computed.map_or(&Value::Empty, |c| &c.value);
    let ink = match (value, style.color) {
        (Value::Err(_), _) => t.danger,
        (_, Some(tint)) => t.ink(tint),
        _ => t.text_on(style.fill),
    };
    let align = style.align.unwrap_or(match value {
        Value::Num(_) => HAlign::Right,
        Value::Bool(_) | Value::Err(_) => HAlign::Center,
        _ => HAlign::Left,
    });
    let text_align = match align {
        HAlign::Left => Align::Start,
        HAlign::Center => Align::Center,
        HAlign::Right => Align::End,
    };
    let font = cell_font(style.bold, style.italic, 1.0);
    if let Value::Spark(ns) = value {
        let ink = match (style.color, style.fill) {
            (Some(tint), _) => t.ink(tint),
            (None, Some(_)) => t.text_on(style.fill),
            (None, None) => t.accent,
        };
        let margin = 6.0;
        let cell_h = h;
        let (left, right) = (PAD, (w - PAD).max(PAD));
        let step = (right - left) / (ns.len().max(2) - 1) as f32;
        let heights = crate::engine::value::heights(ns);
        let mut points: Vec<[f32; 2]> = heights
            .iter()
            .enumerate()
            .map(|(i, &sample)| {
                [
                    left + step * i as f32,
                    margin + (cell_h - 2.0 * margin).max(0.0) * (1.0 - sample as f32),
                ]
            })
            .collect();
        if let [[_, cy]] = points[..] {
            points.push([right, cy]);
        }
        draw.push(Draw::Spark {
            x,
            y,
            w,
            h,
            points,
            color: ink,
        });
        return;
    }
    let format = computed.map_or(Format::Auto, |c| c.format);
    if let Value::Num(n) = value
        && format == Format::Accounting
        && !style.wrap
    {
        let places = style.decimals.map_or(2, usize::from);
        let (mut symbol, mut amount) = Money::system().accounting_parts(*n, places);
        let room = (w - 2.0 * PAD).max(0.0);
        let gap = 6.0;
        let symbol_w = text_width(symbol, style.bold);
        let amount_w = text_width(&amount, style.bold);
        if symbol_w + gap + amount_w > room {
            amount = "###".into();
            if symbol_w + gap + text_width("###", style.bold) > room {
                symbol = "";
            }
        }
        if !symbol.is_empty() {
            draw.push(Draw::Label {
                x,
                y,
                w,
                h,
                text: symbol.to_string(),
                font,
                color: ink,
                align: Align::Start,
                wrap: false,
            });
        }
        draw.push(Draw::Label {
            x,
            y,
            w,
            h,
            text: amount,
            font,
            color: ink,
            align: Align::End,
            wrap: false,
        });
        return;
    }
    let mut shown = calc.display(sheet, p);
    let need = text_width(&shown, style.bold);
    let room = w - 2.0 * PAD;
    if let Value::Num(n) = value {
        if need > room && !style.wrap {
            shown = squeeze(*n, format, style.decimals, style.date_style, room, style.bold);
        }
    } else if need > room && align != HAlign::Center && !style.wrap && !merged {
        let free = |c: u32| {
            let q = Pos::new(c, p.row);
            sheet.input(q).is_empty() && sheet.merge_at(q).is_none()
        };
        let mut c = p.col;
        while need > w - 2.0 * PAD {
            if align == HAlign::Right {
                if c == 0 || !free(c - 1) {
                    break;
                }
                c -= 1;
                x -= widths[c as usize];
            } else {
                c += 1;
                if c >= cols || !free(c) {
                    break;
                }
                w += widths[c as usize];
            }
        }
    }
    draw.push(Draw::Label {
        x,
        y,
        w,
        h,
        text: shown,
        font,
        color: ink,
        align: text_align,
        wrap: style.wrap,
    });
}

/// A number too wide for its column, with fewer decimals until it fits, or `###`.
fn squeeze(
    n: f64,
    format: Format,
    decimals: Option<u8>,
    date_style: crate::engine::DateStyle,
    room: f32,
    bold: bool,
) -> String {
    if format == Format::Auto && decimals.is_none() {
        for digits in (1..10).rev() {
            let s = crate::engine::value::general_local(n, digits);
            let whole = s
                .trim_start_matches('-')
                .split('.')
                .next()
                .map_or(0, str::len);
            if whole > digits {
                break;
            }
            if text_width(&s, bold) <= room {
                return s;
            }
        }
    }
    let shown = crate::engine::value::display_with_date(&Value::Num(n), format, decimals, date_style);
    if text_width(&shown, bold) <= room + 5.0 {
        shown
    } else {
        "###".into()
    }
}

/// Renders each page to RGBA pixels with Rune's headless renderer.
fn render(pages: Vec<Page>) -> Result<Vec<(Page, PrintPage)>, String> {
    if pages.is_empty() {
        return Ok(Vec::new());
    }
    let gpu = Gpu::try_new(Gpu::instance(), None)
        .map_err(|e| format!("Couldn’t start the PDF renderer: {e}"))?;
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let failure = |e: rune::print::PrintError| format!("Couldn’t encode the PDF: {e}");
    let mut out = Vec::with_capacity(pages.len());
    for page in pages {
        let (scale, pixels) = (page.scale, page.pixels);
        let view = page.view;
        let mut rt = Runtime::with_text(
            page,
            page_view,
            view,
            Env::new(false, scale),
            TextSystem::new(&[], ("Inter", "ui-monospace")),
        );
        rt.frame(0.0);
        let target = Offscreen::new(&gpu.device, pixels.0, pixels.1);
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
        let rgba = target.read(&gpu.device);
        let raster = PrintPage::from_rgba(pixels.0, pixels.1, rgba).map_err(failure)?;
        out.push((rt.state, raster));
    }
    Ok(out)
}

/// Encodes one image page per raster page, each with its own MediaBox.
fn encode(pages: &[(Page, PrintPage)], title: &str) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("This table is empty.".into());
    }
    let page_count = pages.len();
    let total_objects = 3 + page_count * 3;
    let mut offsets: Vec<usize> = vec![0; total_objects + 1];
    let mut out = Vec::with_capacity(4096);
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    offsets[1] = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    offsets[2] = out.len();
    let mut kids = String::with_capacity(page_count * 8);
    for i in 0..page_count {
        if i > 0 {
            kids.push(' ');
        }
        write!(kids, "{} 0 R", 4 + i * 3).ok();
    }
    write!(
        out,
        "2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {page_count} >>\nendobj\n"
    )
    .ok();
    offsets[3] = out.len();
    let encoded_title = encode_pdf_text_string(title);
    write!(
        out,
        "3 0 obj\n<< /Title {encoded_title} /Producer (tablenote) >>\nendobj\n"
    )
    .ok();

    for (i, (page, raster)) in pages.iter().enumerate() {
        let page_id = 4 + i * 3;
        let content_id = 5 + i * 3;
        let image_id = 6 + i * 3;
        offsets[page_id] = out.len();
        write!(
            out,
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] \
             /Resources << /XObject << /Im0 {image_id} 0 R >> >> /Contents {content_id} 0 R >>\nendobj\n",
            fmt_pt(page.width_pt),
            fmt_pt(page.height_pt),
        )
        .ok();

        let draw_w = page.width_pt - 2.0 * page.pad_pt;
        let draw_h = page.height_pt - 2.0 * page.pad_pt;
        let content = format!(
            "q\n{} 0 0 {} {} {} cm\n/Im0 Do\nQ\n",
            fmt_pt(draw_w),
            fmt_pt(draw_h),
            fmt_pt(page.pad_pt),
            fmt_pt(page.pad_pt),
        );
        offsets[content_id] = out.len();
        write!(
            out,
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
            content.len()
        )
        .ok();

        let rgb = rgba_to_rgb_on_white(raster.rgba());
        let rle = rle_encode(&rgb);
        let (use_rle, bytes) = if rle.len() < rgb.len() {
            (true, rle.as_slice())
        } else {
            (false, rgb.as_slice())
        };
        let filter = if use_rle { " /Filter /RunLengthDecode" } else { "" };
        offsets[image_id] = out.len();
        write!(
            out,
            "{image_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} \
             /ColorSpace /DeviceRGB /BitsPerComponent 8{filter} /Length {} >>\nstream\n",
            raster.width(),
            raster.height(),
            bytes.len(),
        )
        .ok();
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    let xref_offset = out.len();
    write!(out, "xref\n0 {}\n0000000000 65535 f\r\n", total_objects + 1).ok();
    for &offset in &offsets[1..] {
        write!(out, "{offset:010} 00000 n\r\n").ok();
    }
    write!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        total_objects + 1
    )
    .ok();
    Ok(out)
}

fn rgba_to_rgb_on_white(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.as_chunks::<4>().0 {
        let alpha = u32::from(px[3]);
        for channel in [px[0], px[1], px[2]] {
            let mixed = (u32::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255;
            rgb.push(mixed as u8);
        }
    }
    rgb
}

fn rle_encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() / 2 + 16);
    let mut i = 0;
    let len = input.len();
    while i < len {
        let byte = input[i];
        let mut run = 1;
        while i + run < len && run < 128 && input[i + run] == byte {
            run += 1;
        }
        if run >= 3 {
            out.push((257 - run) as u8);
            out.push(byte);
            i += run;
            continue;
        }
        let start = i;
        i += run;
        while i < len && i - start < 128 {
            if i + 2 < len && input[i] == input[i + 1] && input[i] == input[i + 2] {
                break;
            }
            i += 1;
        }
        let lit = i - start;
        out.push((lit - 1) as u8);
        out.extend_from_slice(&input[start..i]);
    }
    out.push(128);
    out
}

fn encode_pdf_text_string(text: &str) -> String {
    if text.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
        let mut s = String::with_capacity(text.len() + 2);
        s.push('(');
        for ch in text.chars() {
            match ch {
                '\\' => s.push_str("\\\\"),
                '(' => s.push_str("\\("),
                ')' => s.push_str("\\)"),
                _ => s.push(ch),
            }
        }
        s.push(')');
        s
    } else {
        let mut s = String::with_capacity(text.len() * 4 + 6);
        s.push_str("<FEFF");
        for unit in text.encode_utf16() {
            write!(s, "{unit:04X}").ok();
        }
        s.push('>');
        s
    }
}

fn fmt_pt(v: f32) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-4 {
        (rounded.round() as i64).to_string()
    } else {
        let mut s = format!("{rounded:.2}");
        let keep = s.trim_end_matches('0').trim_end_matches('.').len();
        s.truncate(keep);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Tint;

    fn sample() -> Sheet {
        let mut sheet = Sheet::default();
        sheet.set_freeze(1, 0);
        sheet.set_width(0, 160.0);
        sheet.set_width(1, 120.0);
        sheet.enter(Pos::new(0, 0), "Item");
        sheet.enter(Pos::new(1, 0), "Total");
        sheet.restyle(Rect::new(Pos::new(0, 0), Pos::new(1, 0)), |s| {
            s.bold = true;
            s.fill = Some(Tint::Gray);
        });
        sheet.enter(Pos::new(0, 1), "Tea");
        sheet.enter(Pos::new(1, 1), "12.5");
        sheet.restyle(Rect::new(Pos::new(1, 1), Pos::new(1, 1)), |s| {
            s.format = Format::Accounting;
        });
        sheet
    }

    #[test]
    fn empty_table_is_refused() {
        let sheet = Sheet::default();
        assert_eq!(build(&sheet, "Empty").unwrap_err(), "This table is empty.");
    }

    #[test]
    fn single_page_follows_content_size() {
        let sheet = sample();
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let pages = layout(&sheet, &calc, 2, 2);
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        let w = 160.0 + 120.0;
        assert_eq!(page.pixels.0, (w * 2.0f32).ceil() as u32);
        // One header row and one data row, each 26 UI units high.
        assert_eq!(page.pixels.1, (52.0 * 2.0f32).ceil() as u32);
        assert_eq!(page.width_pt, page.pixels.0 as f32 * PT_PER_PIXEL + 2.0 * page.pad_pt);
        assert_eq!(page.height_pt, page.pixels.1 as f32 * PT_PER_PIXEL + 2.0 * page.pad_pt);
        assert_eq!(page.pad_pt, PAD_PT);
    }

    #[test]
    fn tiny_page_keeps_uniform_padding() {
        let mut sheet = Sheet::default();
        sheet.set_width(0, 32.0);
        sheet.set_row_height(0, 18.0);
        sheet.enter(Pos::new(0, 0), "x");
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let page = &layout(&sheet, &calc, 1, 1)[0];
        assert_eq!(page.pad_pt, PAD_PT);
        assert!((page.width_pt - (32.0 * PT_PER_UI + 2.0 * PAD_PT)).abs() < 0.01);
        assert!((page.height_pt - (18.0 * PT_PER_UI + 2.0 * PAD_PT)).abs() < 0.01);
    }

    #[test]
    fn tall_tables_split_rows_and_repeat_header() {
        let mut sheet = Sheet::default();
        sheet.set_freeze(1, 0);
        sheet.enter(Pos::new(0, 0), "Header");
        for r in 1..80 {
            sheet.enter(Pos::new(0, r), &format!("row {r}"));
        }
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let (cols, rows) = sheet.used();
        let pages = layout(&sheet, &calc, cols, rows);
        assert!(pages.len() >= 2, "80 rows should split, got {}", pages.len());
        let last = pages.last().unwrap();
        assert!(
            pages[0].height_pt > last.height_pt,
            "each page is only as tall as its rows: {} vs {}",
            pages[0].height_pt,
            last.height_pt
        );
        for page in &pages {
            let first = page.draw.iter().find_map(|d| match d {
                Draw::Label { text, .. } if text == "Header" => Some(()),
                _ => None,
            });
            assert!(first.is_some(), "every page repeats the header row");
            assert!(page.height_pt <= MAX_PAGE_PT + 0.01);
            assert!(page.width_pt <= MAX_PAGE_PT + 0.01);
            assert_eq!(
                page.height_pt,
                page.pixels.1 as f32 * PT_PER_PIXEL + 2.0 * page.pad_pt
            );
        }
    }

    #[test]
    fn tall_tables_repeat_every_frozen_row() {
        let mut sheet = Sheet::default();
        sheet.set_freeze(2, 1);
        sheet.enter(Pos::new(0, 0), "Title");
        sheet.enter(Pos::new(0, 1), "Header");
        for r in 2..90 {
            sheet.enter(Pos::new(0, r), &format!("row {r}"));
            sheet.enter(Pos::new(1, r), &r.to_string());
        }
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let (cols, rows) = sheet.used();
        let pages = layout(&sheet, &calc, cols, rows);
        assert!(pages.len() >= 2, "90 rows should split, got {}", pages.len());
        for page in &pages {
            for label in ["Title", "Header"] {
                assert!(
                    page.draw.iter().any(|d| matches!(d, Draw::Label { text, .. } if text == label)),
                    "every page repeats frozen row text {label:?}"
                );
            }
            assert!(page.height_pt <= MAX_PAGE_PT + 0.01);
        }
    }

    #[test]
    fn wide_tables_scale_down_to_maximum_page_width() {
        let mut sheet = Sheet::default();
        for c in 0..30 {
            sheet.enter(Pos::new(c, 0), "wide");
        }
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let (cols, rows) = sheet.used();
        let pages = layout(&sheet, &calc, cols, rows);
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        assert!((page.width_pt - MAX_PAGE_PT).abs() < 0.5, "{}", page.width_pt);
        assert!(page.scale < 2.0);
        assert!(page.pixels.0 <= 3744);
    }

    #[test]
    fn encoded_pdf_has_one_page_and_valid_header() {
        let mut sheet = Sheet::default();
        sheet.enter(Pos::new(0, 0), "X");
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let page = layout(&sheet, &calc, 1, 1).pop().unwrap();
        let rgba = vec![255u8; (page.pixels.0 * page.pixels.1 * 4) as usize];
        let raster = PrintPage::from_rgba(page.pixels.0, page.pixels.1, rgba).unwrap();
        let pdf = encode(&[(page, raster)], "Test").unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Count 1"));
        assert!(text.contains("/MediaBox [0 0 "));
        assert!(text.contains("/Title (Test)"));
        assert!(text.ends_with("%%EOF\n"));
    }

    fn rect_at(page: &Page, x: f32, y: f32, w: f32, h: f32, color: rune::Color) -> bool {
        page.draw.iter().any(|d| {
            matches!(
                d,
                Draw::Rect {
                    x: rx,
                    y: ry,
                    w: rw,
                    h: rh,
                    color: rc,
                } if (*rx - x).abs() < 0.01
                    && (*ry - y).abs() < 0.01
                    && (*rw - w).abs() < 0.01
                    && (*rh - h).abs() < 0.01
                    && *rc == color
            )
        })
    }

    #[test]
    fn bold_table_gridlines_are_thicker_and_pure_black_in_the_pdf() {
        let t = crate::theme::theme(false);
        let ink = crate::grid::bold_grid_ink(&t);
        let edge = crate::grid::bold_grid_hair(HAIR);
        assert_eq!(edge, 1.0);
        assert_eq!(ink, rune::Color::srgb(0x000000));

        let mut sheet = sample();
        sheet.bold_grid = true;
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let page = &layout(&sheet, &calc, 2, 2)[0];
        // The shared column line, a row line and the outer frame all thicken.
        assert!(rect_at(page, 160.0 - edge, 0.0, edge, 52.0, ink));
        assert!(rect_at(page, 0.0, 26.0 - edge, 280.0, edge, ink));
        assert!(rect_at(page, 280.0 - edge, 0.0, edge, 52.0, ink));

        let mut normal = sample();
        normal.bold_grid = false;
        let mut calc = Calc::default();
        calc.run(&normal, now_serial());
        let plain = &layout(&normal, &calc, 2, 2)[0];
        assert!(!rect_at(plain, 160.0 - edge, 0.0, edge, 52.0, ink));
        assert!(rect_at(plain, 160.0 - HAIR, 0.0, HAIR, 52.0, t.line));
        assert!(rect_at(plain, 0.0, 0.0, 280.0, HAIR, t.edge));
    }

    #[test]
    fn selected_cells_with_bold_gridlines_border_every_edge_in_the_pdf() {
        let t = crate::theme::theme(false);
        let ink = crate::grid::bold_grid_ink(&t);
        let edge = crate::grid::bold_grid_hair(HAIR);
        let mut sheet = Sheet::default();
        sheet.enter(Pos::new(0, 0), "One");
        sheet.enter(Pos::new(1, 0), "Two");
        sheet.restyle(Rect::new(Pos::new(0, 0), Pos::new(1, 0)), |s| {
            s.bold_grid = true;
        });
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let page = &layout(&sheet, &calc, 2, 1)[0];
        // Both selected cells draw the shared edge between them.
        assert!(rect_at(page, 103.0, 0.0, 1.0, 26.0, ink));
        assert!(rect_at(page, 0.0, 0.0, 104.0, edge, ink));
        assert!(rect_at(page, 103.0, 0.0, 105.0, edge, ink));
        assert!(rect_at(page, 0.0, 26.0 - edge, 104.0, edge, ink));
        assert!(rect_at(page, 207.0, 0.0, edge, 26.0, ink));
    }

    #[test]
    fn bold_table_gridlines_keep_fill_contrast_edges_in_the_pdf() {
        let t = crate::theme::theme(false);
        let mut sheet = Sheet::default();
        sheet.bold_grid = true;
        sheet.enter(Pos::new(0, 0), "Tea");
        sheet.restyle(Rect::new(Pos::new(0, 0), Pos::new(0, 0)), |s| {
            s.fill = Some(Tint::Gray);
        });
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let page = &layout(&sheet, &calc, 1, 1)[0];
        let contrast = crate::grid::grid_ink_on_fill(&t, Tint::Gray);
        let line = crate::grid::bold_grid_hair(HAIR);
        assert!(rect_at(page, 0.0, 0.0, line, 26.0, contrast));
        assert!(rect_at(page, 0.0, 26.0 - line, 104.0, line, contrast));
    }

    #[test]
    fn rendered_pdf_has_visible_text_ink() {
        if Gpu::try_new(Gpu::instance(), None).is_err() {
            return;
        }
        let sheet = sample();
        let pdf = build(&sheet, "Monthly").unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        let (cols, rows) = sheet.used();
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        let pages = layout(&sheet, &calc, cols, rows);
        let rendered = render(pages).unwrap();
        let (_, raster) = &rendered[0];
        let non_white = raster
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] < 240 || px[1] < 240 || px[2] < 240)
            .count();
        assert!(non_white > 50, "expected text and gridlines, got {non_white} pixels");
    }
}
