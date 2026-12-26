//! What a local agent can do to the tables. Each call is one step a person can undo.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use rune::Tx;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value as Json, json};

use crate::app::{App, now_serial};
use crate::edit::tidy;
use crate::engine::functions::FUNCTIONS;
use crate::engine::refs::{MAX_COLS, MAX_ROWS, col_index};
use crate::engine::{
    Calc, DateStyle, Format, HAlign, Pos, Rect, Sheet, Splice, Style, Tint, Value, col_name, parse,
};

/// The most cells one read returns.
const READ_LIMIT: u32 = 5_000;
/// The most cells one call may format beyond the ones in use, each of which it creates.
const FORMAT_LIMIT: u64 = 20_000;
/// The most formula results or errors one edit reports.
const REPORT_LIMIT: usize = 100;

pub type Reply = Result<Json, String>;

pub fn instructions() -> String {
    let names: Vec<&str> = FUNCTIONS.iter().map(|f| f.name).collect();
    format!(
        "tablenote is a small spreadsheet app on this computer. Edits appear in its window at once, \
         and the person can undo each call with Ctrl-Z. Cells are named as in Excel: B2, A1:C9, \
         A:A. Use formulas for anything computed, so the table stays live. Right after \
         create_table, call open_table, so the person watches it take shape. The title already \
         shows above the cells, so leave it out of them. =SPARK(B2:M2) draws a small trend line \
         inside its cell; there are no charts or formulas that read other tables. Use \
         merge_cells and unmerge_cells for merged areas, and format_cells with wrap for wrapped \
         text. export_pdf opens the save dialog for the person to choose where to save a PDF. \
         export_directory_xlsx saves every table in the selected directory as worksheets of one \
         Excel workbook. import_xlsx adds a new table for every worksheet of a spreadsheet \
         workbook. Functions: {}.",
        names.join(", ")
    )
}

pub fn tools() -> Vec<Json> {
    let table = json!({"type": "string", "description": "The table's id, from list_tables or create_table."});
    let rows = json!({
        "type": "array",
        "items": {"type": "array", "items": {"type": ["string", "number", "boolean", "null"]}},
        "description": "Rows of cells, entered as if typed. \"=SUM(B2:B9)\" is a formula; \"Rp1.200\", \
            \"$1,200\", \"12%\" and \"2026-03-01\" also set the cell's format. Start text with ' to \
            keep it as text. null leaves a cell as it is and \"\" empties it."
    });
    let named = Tint::ALL.map(Tint::name).join(", ");
    let tint = |what: &str| {
        json!({
            "type": ["string", "null"],
            "description": format!(
                "{what} color: {named}, which suit light and dark mode, or a fixed one: Black, \
                 White, or a Tailwind color such as \"Sky 400\"."
            ),
        })
    };
    let tool = |name: &str, about: &str, reads: bool, required: &[&str], properties: Json| {
        json!({
            "name": name,
            "description": about,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            },
            "annotations": {"readOnlyHint": reads, "openWorldHint": false},
        })
    };
    vec![
        tool(
            "list_tables",
            "List every table's id and name, most recently edited first, and which one is on screen.",
            true,
            &[],
            json!({}),
        ),
        tool(
            "get_selection",
            "Read the active cell, selected range and active cell's value in the table on screen.",
            true,
            &[],
            json!({}),
        ),
        tool(
            "read_table",
            "Read a table's cells. `rows` holds what each cell shows. `inputs` holds what was \
             entered, such as the formula, for cells where that differs.",
            true,
            &["table"],
            json!({
                "table": table,
                "range": {"type": "string", "description": "Such as A1:D20. Default: every cell in use."},
                "styles": {"type": "boolean", "description": "Also return formatting. Default: false."},
            }),
        ),
        tool(
            "create_table",
            "Make a new table, optionally with cells from A1 and frozen rows or columns.",
            false,
            &["title"],
            json!({
                "title": {"type": "string"},
                "rows": rows,
                "frozen_rows": {"type": "integer", "minimum": 0, "description": "Rows kept in view at the top and out of sorting. Default: 0."},
                "frozen_cols": {"type": "integer", "minimum": 0, "description": "Columns kept in view at the left. Default: 0."},
                "header": {"type": "boolean", "description": "Legacy alias for frozen_rows: 1 when true, 0 when false. Ignored when frozen_rows is given."},
            }),
        ),
        tool(
            "write_cells",
            "Write a block of cells. Returns the results of the formulas written and any errors \
             now in the table.",
            false,
            &["table", "start", "rows"],
            json!({
                "table": table,
                "start": {"type": "string", "description": "The block's top left cell, such as B2."},
                "rows": rows,
            }),
        ),
        tool(
            "format_cells",
            "Change how cells look. Only the properties given change; null clears one.",
            false,
            &["table", "range"],
            json!({
                "table": table,
                "range": {"type": "string", "description": "Such as A1:D1, or B:B for a column's cells in use. Separate several with commas, such as A2:D2,A4:D4,A6:D6, to format them all in one step."},
                "bold": {"type": "boolean"},
                "italic": {"type": "boolean"},
                "align": {"enum": ["Left", "Center", "Right", null]},
                "color": tint("Text"),
                "fill": tint("Background"),
                "format": {"enum": ["Auto", "Number", "Currency", "Accounting", "Percent", "Date", "Text"]},
                "date_style": {"enum": ["Short", "Medium", "Long", "Iso", "DayMonthYear", "MonthYear"], "description": "How a date is written. Implies format Date unless format is given."},
                "decimals": {"type": ["integer", "null"], "minimum": 0, "maximum": 10},
                "wrap": {"type": "boolean", "description": "Wrap text inside the cell. Default: unchanged."},
                "bold_grid": {"type": "boolean", "description": "Draw bold grid lines on all edges of the cell. Default: unchanged."},
            }),
        ),
        tool(
            "merge_cells",
            "Merge a range of cells into one. The top-left cell's content is kept.",
            false,
            &["table", "range"],
            json!({
                "table": table,
                "range": {"type": "string", "description": "At least two cells, such as A1:B2."},
            }),
        ),
        tool(
            "unmerge_cells",
            "Unmerge any merged cells that overlap a range. Each merged area keeps its top-left cell.",
            false,
            &["table", "range"],
            json!({
                "table": table,
                "range": {"type": "string", "description": "Such as A1:B2, or a single cell inside a merged area."},
            }),
        ),
        tool(
            "insert_rows_or_columns",
            "Insert empty rows or columns. Formulas follow the cells they name.",
            false,
            &["table", "at"],
            json!({
                "table": table,
                "at": {"type": "string", "description": "A row number such as \"3\" or a column letter such as \"C\". The new ones go before it."},
                "count": {"type": "integer", "minimum": 1, "description": "Default: 1."},
            }),
        ),
        tool(
            "delete_rows_or_columns",
            "Delete whole rows or columns with everything in them. Formulas follow the cells they \
             name.",
            false,
            &["table", "at"],
            json!({
                "table": table,
                "at": {"type": "string", "description": "The first one to delete: a row number such as \"3\" or a column letter such as \"C\"."},
                "count": {"type": "integer", "minimum": 1, "description": "Default: 1."},
            }),
        ),
        tool(
            "sort_rows",
            "Sort rows by one column.",
            false,
            &["table", "column"],
            json!({
                "table": table,
                "column": {"type": "string", "description": "Such as C."},
                "descending": {"type": "boolean", "description": "Default: false."},
                "range": {"type": "string", "description": "The cells to reorder, such as A2:D20. Default: the rows filled in from the top of the column, without the header or a total beneath them."},
            }),
        ),
        tool(
            "update_table",
            "Rename a table, freeze rows or columns, or set column widths.",
            false,
            &["table"],
            json!({
                "table": table,
                "title": {"type": "string"},
                "frozen_rows": {"type": "integer", "minimum": 0, "description": "Rows kept in view at the top and out of sorting."},
                "frozen_cols": {"type": "integer", "minimum": 0, "description": "Columns kept in view at the left."},
                "header": {"type": "boolean", "description": "Legacy alias for frozen_rows: 1 when true, 0 when false. Ignored when frozen_rows is given."},
                "widths": {
                    "type": "object",
                    "additionalProperties": {"type": "number", "minimum": 32, "maximum": 800},
                    "description": "Points by column, such as {\"A\": 180}. New columns are 104.",
                },
            }),
        ),
        tool(
            "open_table",
            "Show a table in the window.",
            false,
            &["table"],
            json!({"table": table}),
        ),
        tool(
            "export_pdf",
            "Export a table as a PDF whose page size follows the content. Opens a save dialog \
             so the person chooses where to save it. Returns the saved path, or \"Export \
             cancelled\" when the person cancels.",
            false,
            &["table"],
            json!({
                "table": table,
            }),
        ),
        tool(
            "export_directory_xlsx",
            "Export every table in the selected directory as worksheets in one XLSX workbook, \
             pinned tables first. Opens a save dialog so the person chooses where to save it. \
             Returns the saved path, or \"Export cancelled\" when the person cancels.",
            false,
            &[],
            json!({}),
        ),
        tool(
            "import_xlsx",
            "Import every worksheet from an absolute local spreadsheet path (.xlsx, .xlsm, \
             .xlsb, .xls or .ods) into new tables. Returns table IDs in sheet order and any \
             formula warnings.",
            false,
            &["path"],
            json!({
                "path": {"type": "string", "description": "Absolute path to a local .xlsx, .xlsm, .xlsb, .xls or .ods file."},
            }),
        ),
    ]
}

type Rows = Vec<Vec<Json>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    table: String,
    range: Option<String>,
    #[serde(default)]
    styles: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    title: String,
    #[serde(default)]
    rows: Rows,
    frozen_rows: Option<u32>,
    frozen_cols: Option<u32>,
    header: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    table: String,
    start: String,
    rows: Rows,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restyle {
    table: String,
    range: String,
    bold: Option<bool>,
    italic: Option<bool>,
    #[serde(default, deserialize_with = "given")]
    align: Option<Option<HAlign>>,
    #[serde(default, deserialize_with = "given")]
    color: Option<Option<Tint>>,
    #[serde(default, deserialize_with = "given")]
    fill: Option<Option<Tint>>,
    format: Option<Format>,
    date_style: Option<DateStyle>,
    #[serde(default, deserialize_with = "given")]
    decimals: Option<Option<u8>>,
    wrap: Option<bool>,
    bold_grid: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Merge {
    table: String,
    range: String,
}

/// Tells a property set to null from one left out.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lines {
    table: String,
    at: String,
    count: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sort {
    table: String,
    column: String,
    #[serde(default)]
    descending: bool,
    range: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    table: String,
    title: Option<String>,
    frozen_rows: Option<u32>,
    frozen_cols: Option<u32>,
    header: Option<bool>,
    #[serde(default)]
    widths: BTreeMap<String, f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    table: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    table: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportDirectory {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportXlsx {
    path: String,
}

/// Runs one tool.
pub fn call(app: &mut App, tool: &str, args: Json, tx: &mut Tx) -> Reply {
    match tool {
        "list_tables" => Ok(list(app)),
        "get_selection" => get_selection(app),
        "read_table" => read(app, from(args)?),
        "create_table" => create(app, from(args)?, tx),
        "write_cells" => write(app, from(args)?, tx),
        "format_cells" => format(app, from(args)?, tx),
        "merge_cells" => join(app, from(args)?, true, tx),
        "unmerge_cells" => join(app, from(args)?, false, tx),
        "insert_rows_or_columns" => lines(app, from(args)?, false, tx),
        "delete_rows_or_columns" => lines(app, from(args)?, true, tx),
        "sort_rows" => sort(app, from(args)?, tx),
        "update_table" => update(app, from(args)?, tx),
        "open_table" => open(app, from(args)?, tx),
        "export_pdf" => {
            Err("export_pdf asks the person where to save, so it runs asynchronously.".into())
        }
        "export_directory_xlsx" => Err(
            "export_directory_xlsx asks the person where to save, so it runs asynchronously."
                .into(),
        ),
        "import_xlsx" => import_xlsx(app, from(args)?, tx),
        _ => Err(format!("There is no tool named {tool}.")),
    }
}

/// Runs a tool that answers now, or starts one that waits for a save dialog and answers on
/// `later`. `deferred` is set before returning `None`.
pub fn call_or_wait(
    app: &mut App,
    tool: &str,
    args: Json,
    tx: &mut Tx,
    later: Sender<Reply>,
    deferred: &AtomicBool,
) -> Option<Reply> {
    let respond = move |outcome: Result<Option<PathBuf>, String>| match outcome {
        Ok(Some(path)) => Ok(json!({"path": path.to_string_lossy()})),
        Ok(None) => Err("Export cancelled".into()),
        Err(e) => Err(e),
    };
    match tool {
        "export_pdf" => {
            let a: Export = match from(args) {
                Ok(a) => a,
                Err(e) => return Some(Err(e)),
            };
            let i = match find(app, &a.table) {
                Ok(i) => i,
                Err(e) => return Some(Err(e)),
            };
            let sheet = app.docs[i].sheet.clone();
            if sheet.used() == (0, 0) {
                return Some(Err("This table is empty.".into()));
            }
            let title = app.docs[i].title.clone();
            deferred.store(true, Ordering::Release);
            crate::pdf::export_dialog(tx, sheet, title, move |_tx, outcome| {
                later.send(respond(outcome)).ok();
            });
            None
        }
        "export_directory_xlsx" => {
            if let Err(e) = from::<ExportDirectory>(args) {
                return Some(Err(e));
            }
            let tables = crate::xlsx::tables(app);
            if tables.is_empty() {
                return Some(Err("This directory has no tables.".into()));
            }
            let directory = app.active_directory_label();
            deferred.store(true, Ordering::Release);
            crate::xlsx::export_dialog(tx, tables, directory, move |_tx, outcome| {
                later.send(respond(outcome)).ok();
            });
            None
        }
        _ => Some(call(app, tool, args, tx)),
    }
}

fn from<T: DeserializeOwned>(args: Json) -> Result<T, String> {
    serde_json::from_value(args).map_err(|e| e.to_string())
}

fn import_xlsx(app: &mut App, a: ImportXlsx, tx: &mut Tx) -> Reply {
    let path = std::path::PathBuf::from(a.path);
    if !path.is_absolute() || !crate::excel::is_spreadsheet(&path) {
        return Err(
            "An absolute spreadsheet path (.xlsx, .xlsm, .xlsb, .xls or .ods) is required.".into(),
        );
    }
    not_typing(app, app.open)?;
    let book = crate::excel::read(&path)?;
    let warning = book.warning();
    let ids = book.insert(app, tx);
    Ok(json!({"tables": ids, "warning": warning}))
}

/// The index of a table. Names repeat, so only an id will do.
fn find(app: &App, id: &str) -> Result<usize, String> {
    app.docs
        .iter()
        .position(|d| d.id == id)
        .ok_or_else(|| format!("There is no table with the id {id:?}. Call list_tables for ids."))
}

/// Refuses to move cells around under a half-typed entry, which would land in the wrong place.
fn not_typing(app: &App, i: usize) -> Result<(), String> {
    if i == app.open && app.editing.is_some() {
        return Err("The person is typing in a cell of this table. Try again shortly.".into());
    }
    Ok(())
}

fn rect(range: &str) -> Result<Rect, String> {
    let input = format!("={}", range.trim());
    match parse::references(&input)[..] {
        [(r, ref span)] if *span == (1..input.len()) => Ok(r.rect()),
        _ => Err(format!(
            "{range:?} isn’t a range. Write one like B2 or A1:D20."
        )),
    }
}

fn cell(name: &str) -> Result<Pos, String> {
    let r = rect(name)?;
    if r.is_single() {
        Ok(r.min)
    } else {
        Err(format!("{name:?} isn’t a single cell."))
    }
}

fn column(name: &str) -> Result<u32, String> {
    col_index(name.trim()).ok_or_else(|| format!("{name:?} isn’t a column. Write one like C."))
}

/// The cells from A1 to the last one in use.
fn used(sheet: &Sheet) -> Option<Rect> {
    let (cols, rows) = sheet.used();
    (cols > 0).then(|| Rect::new(Pos::new(0, 0), Pos::new(cols - 1, rows - 1)))
}

/// Runs `f` with a table's sheet and its current results.
fn with_results<T>(app: &App, i: usize, f: impl FnOnce(&Sheet, &Calc) -> T) -> T {
    let sheet = &app.docs[i].sheet;
    if i == app.open {
        return f(sheet, &app.calc);
    }
    let mut calc = Calc::default();
    calc.run(sheet, now_serial());
    f(sheet, &calc)
}

fn list(app: &App) -> Json {
    let tables = app.docs.iter().enumerate().map(|(i, d)| {
        json!({
            "id": d.id,
            "title": d.title,
            "used": used(&d.sheet).map(|r| r.to_string()),
            "on_screen": i == app.open,
        })
    });
    json!({"tables": tables.collect::<Vec<_>>()})
}

fn get_selection(app: &App) -> Reply {
    let doc = app.doc();
    let sel = doc.sel;
    Ok(json!({
        "table": doc.id,
        "title": doc.title,
        "active": sel.active.to_string(),
        "far": sel.far.to_string(),
        "range": sel.rect().to_string(),
        "value": app.calc.display(&doc.sheet, sel.active),
    }))
}

fn read(app: &App, a: Read) -> Reply {
    let i = find(app, &a.table)?;
    let asked = a.range.as_deref().map(rect).transpose()?;
    Ok(with_results(app, i, |sheet, calc| {
        let doc = &app.docs[i];
        let mut out = json!({
            "id": doc.id,
            "title": doc.title,
            "frozen_rows": sheet.frozen_rows,
            "frozen_cols": sheet.frozen_cols,
            "header": sheet.frozen_rows > 0,
            "used": used(sheet).map(|r| r.to_string()),
        });
        if !sheet.merges().is_empty() {
            out["merges"] = json!(sheet.merges().values().map(|m| m.to_string()).collect::<Vec<_>>());
        }
        let wanted = used(sheet).and_then(|u| {
            let r = asked.unwrap_or(u);
            (r.min.col <= u.max.col && r.min.row <= u.max.row).then(|| {
                let max = Pos::new(r.max.col.min(u.max.col), r.max.row.min(u.max.row));
                Rect::new(r.min, max)
            })
        });
        let Some(mut r) = wanted else {
            out["rows"] = json!([]);
            return out;
        };
        let last = r.max.row;
        r.max.row = last.min(r.min.row + (READ_LIMIT / r.cols()).max(1) - 1);
        let (mut inputs, mut styles) = (Map::new(), Map::new());
        let rows: Vec<Vec<String>> = (r.min.row..=r.max.row)
            .map(|row| {
                (r.min.col..=r.max.col)
                    .map(|col| {
                        let p = Pos::new(col, row);
                        let shown = calc.display(sheet, p);
                        if sheet.input(p) != shown {
                            inputs.insert(p.to_string(), json!(sheet.input(p)));
                        }
                        if a.styles && sheet.style(p) != Style::default() {
                            styles.insert(p.to_string(), json!(sheet.style(p)));
                        }
                        shown
                    })
                    .collect()
            })
            .collect();
        out["range"] = json!(r.to_string());
        out["rows"] = json!(rows);
        out["inputs"] = Json::Object(inputs);
        if a.styles {
            out["styles"] = Json::Object(styles);
        }
        if r.max.row < last {
            let rest = Rect::new(
                Pos::new(r.min.col, r.max.row + 1),
                Pos::new(r.max.col, last),
            );
            out["more"] = json!(format!("Read {rest} for the rest."));
        }
        out
    }))
}

/// The cells `rows` covers from `start`, or `None` when there are none.
fn block(start: Pos, rows: &Rows) -> Result<Option<Rect>, String> {
    let (w, h) = (rows.iter().map(Vec::len).max().unwrap_or(0), rows.len());
    if w == 0 {
        return Ok(None);
    }
    if start.col as usize + w > MAX_COLS as usize || start.row as usize + h > MAX_ROWS as usize {
        return Err(format!(
            "That runs past the last cell a table can have, {}.",
            Pos::new(MAX_COLS - 1, MAX_ROWS - 1)
        ));
    }
    let max = Pos::new(start.col + w as u32 - 1, start.row + h as u32 - 1);
    Ok(Some(Rect::new(start, max)))
}

fn enter(sheet: &mut Sheet, start: Pos, rows: &Rows) {
    for (r, row) in rows.iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            let input = match value {
                Json::Null => continue,
                Json::String(s) => tidy(s),
                Json::Bool(b) => b.to_string().to_uppercase(),
                other => other.to_string(),
            };
            sheet.enter(Pos::new(start.col + c as u32, start.row + r as u32), &input);
        }
    }
}

/// What an agent needs to check an edit: the formulas it wrote, and every error in the table.
fn report(app: &App, id: &str, wrote: Option<Rect>) -> Reply {
    let i = find(app, id)?;
    Ok(with_results(app, i, |sheet, calc| {
        let mut out = json!({"id": id, "title": app.docs[i].title});
        if let Some(r) = wrote {
            let results: Map<String, Json> = sheet
                .filled(r)
                .into_iter()
                .filter(|p| sheet.cell(*p).is_some_and(|c| c.is_formula()))
                .take(REPORT_LIMIT)
                .map(|p| (p.to_string(), json!(calc.display(sheet, p))))
                .collect();
            out["range"] = json!(r.to_string());
            out["results"] = Json::Object(results);
        }
        let errors: Map<String, Json> = calc
            .values()
            .iter()
            .filter_map(|(p, c)| match c.value {
                Value::Err(e) => Some((
                    p.to_string(),
                    json!(format!("{} {}", e.text(), e.explain())),
                )),
                _ => None,
            })
            .take(REPORT_LIMIT)
            .collect();
        if !errors.is_empty() {
            out["errors"] = Json::Object(errors);
        }
        out
    }))
}

fn create(app: &mut App, a: Create, tx: &mut Tx) -> Reply {
    let start = Pos::new(0, 0);
    let wrote = block(start, &a.rows)?;
    let mut sheet = Sheet::default();
    enter(&mut sheet, start, &a.rows);
    let frozen_rows = a
        .frozen_rows
        .unwrap_or_else(|| u32::from(a.header.unwrap_or(false)));
    sheet.set_freeze(frozen_rows, a.frozen_cols.unwrap_or(0));
    app.add_doc(a.title.trim(), sheet);
    app.touched_at(0, tx);
    let id = app.docs[0].id.clone();
    report(app, &id, wrote)
}

fn write(app: &mut App, a: Write, tx: &mut Tx) -> Reply {
    let i = find(app, &a.table)?;
    let start = cell(&a.start)?;
    let wrote = block(start, &a.rows)?;
    let id = app.docs[i].id.clone();
    app.change_at(i, tx, |s| enter(s, start, &a.rows));
    report(app, &id, wrote)
}

fn format(app: &mut App, a: Restyle, tx: &mut Tx) -> Reply {
    let i = find(app, &a.table)?;
    let sheet = &app.docs[i].sheet;
    let rects = a
        .range
        .split(',')
        .map(|range| Ok(sheet.trim(rect(range.trim())?)))
        .collect::<Result<Vec<_>, String>>()?;
    let u = used(sheet);
    let new: u64 = rects
        .iter()
        .filter(|r| !u.is_some_and(|u| u.contains(r.max)))
        .map(|r| u64::from(r.cols()) * u64::from(r.rows()))
        .sum();
    if new > FORMAT_LIMIT {
        return Err(format!(
            "{} is too many cells to format at once.",
            a.range.trim()
        ));
    }
    if a.decimals.flatten().is_some_and(|d| d > 10) {
        return Err("decimals goes up to 10.".into());
    }
    let id = app.docs[i].id.clone();
    app.change_at(i, tx, |s| {
        for &r in &rects {
            s.restyle(r, |st| {
                st.bold = a.bold.unwrap_or(st.bold);
                st.italic = a.italic.unwrap_or(st.italic);
                st.align = a.align.unwrap_or(st.align);
                st.color = a.color.unwrap_or(st.color);
                st.fill = a.fill.unwrap_or(st.fill);
                if let Some(format) = a.format {
                    st.format = format;
                    st.decimals = None;
                }
                if let Some(style) = a.date_style {
                    st.date_style = style;
                    if a.format.is_none() {
                        st.format = Format::Date;
                    }
                }
                st.decimals = a.decimals.unwrap_or(st.decimals);
                st.wrap = a.wrap.unwrap_or(st.wrap);
                st.bold_grid = a.bold_grid.unwrap_or(st.bold_grid);
            })
        }
    });
    report(app, &id, None)
}

fn join(app: &mut App, a: Merge, merge: bool, tx: &mut Tx) -> Reply {
    let i = find(app, &a.table)?;
    let sheet = &app.docs[i].sheet;
    let r = sheet.trim(rect(&a.range)?);
    if merge {
        if r.is_single() {
            return Err("A merged area needs at least two cells.".into());
        }
        if sheet.crosses_frozen_rows(r) {
            return Err("Can’t merge across frozen rows. Unfreeze panes or merge inside one pane.".into());
        }
        if u64::from(r.cols()) * u64::from(r.rows()) > FORMAT_LIMIT {
            return Err(format!("{} is too many cells to merge at once.", a.range.trim()));
        }
    }
    let id = app.docs[i].id.clone();
    app.change_at(i, tx, |s| {
        if merge {
            s.merge(r);
        } else {
            s.unmerge(r);
        }
    });
    report(app, &id, None)
}

fn lines(app: &mut App, a: Lines, delete: bool, tx: &mut Tx) -> Reply {
    let i = find(app, &a.table)?;
    not_typing(app, i)?;
    let row = a.at.trim().parse::<u32>().ok();
    let (cols, at) = match row {
        Some(n) if (1..=MAX_ROWS).contains(&n) => (false, n - 1),
        Some(n) => return Err(format!("There is no row {n}.")),
        None => (true, column(&a.at)?),
    };
    let max = if cols { MAX_COLS } else { MAX_ROWS };
    let count = a.count.unwrap_or(1).min(max);
    let in_use = app.docs[i].sheet.used();
    let in_use = if cols { in_use.0 } else { in_use.1 };
    if !delete && in_use + count > max {
        return Err("That would push cells off the end of the table.".into());
    }
    let count = i64::from(count) * if delete { -1 } else { 1 };
    let id = app.docs[i].id.clone();
    app.change_at(i, tx, |s| s.splice(Splice { cols, at, count }));
    report(app, &id, None)
}

fn sort(app: &mut App, a: Sort, tx: &mut Tx) -> Reply {
    let i = find(app, &a.table)?;
    not_typing(app, i)?;
    let col = column(&a.column)?;
    let sheet = &app.docs[i].sheet;
    let region = match &a.range {
        Some(range) => {
            let r = rect(range)?;
            let (cols, rows) = sheet.used();
            if !(r.min.col..=r.max.col).contains(&col) {
                return Err(format!("{r} doesn’t include column {}.", col_name(col)));
            }
            let max = Pos::new(
                r.max.col.min(cols.max(1) - 1),
                r.max.row.min(rows.max(1) - 1),
            );
            (r.min.col <= max.col && r.min.row < max.row).then(|| Rect::new(r.min, max))
        }
        None => sheet.sort_region(Pos::new(col, sheet.frozen_rows)),
    };
    let region = region.ok_or("There aren’t two filled rows there to sort.")?;
    let values = with_results(app, i, |_, calc| calc.values().clone());
    let id = app.docs[i].id.clone();
    app.change_at(i, tx, |s| s.sort(region, col, a.descending, &values));
    let mut out = report(app, &id, None)?;
    out["sorted"] = json!(region.to_string());
    Ok(out)
}

fn update(app: &mut App, a: Update, tx: &mut Tx) -> Reply {
    let i = find(app, &a.table)?;
    let id = app.docs[i].id.clone();
    let widths = a
        .widths
        .iter()
        .map(|(name, w)| Ok((column(name)?, *w)))
        .collect::<Result<Vec<_>, String>>()?;
    if let Some(title) = &a.title {
        app.rename_at(i, title.trim(), tx)?;
    }
    let i = find(app, &id)?;
    let old_rows = app.docs[i].sheet.frozen_rows;
    let old_cols = app.docs[i].sheet.frozen_cols;
    let frozen_rows = a
        .frozen_rows
        .or_else(|| a.header.map(u32::from))
        .unwrap_or(old_rows);
    let frozen_cols = a.frozen_cols.unwrap_or(old_cols);
    app.change_at(i, tx, |s| {
        s.set_freeze(frozen_rows, frozen_cols);
        for (col, w) in widths {
            s.set_width(col, w);
        }
    });
    report(app, &id, None)
}

fn open(app: &mut App, a: Open, tx: &mut Tx) -> Reply {
    let i = find(app, &a.table)?;
    not_typing(app, app.open)?;
    let id = app.docs[i].id.clone();
    app.select_doc(&id, tx);
    Ok(json!({"id": id}))
}
