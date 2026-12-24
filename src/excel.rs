//! Read spreadsheet workbooks into new tablenote tables.
//!
//! The XLSX importer is adapted from
//! [LenonCalsavara/tables-linux](https://github.com/LenonCalsavara/tables-linux) (`src/excel.rs`).

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use calamine::{Data, DataRef, Ods, Reader, SheetType, Xls, Xlsb, Xlsx, open_workbook};
use rune::Tx;

use crate::app::App;
use crate::engine::{
    Cell, Format, HAlign, Pos, Sheet, Style,
    date,
    functions::FUNCTIONS,
    parse,
    refs::{MAX_COLS, MAX_ROWS},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Xlsx,
    Xls,
    Xlsb,
    Ods,
}

fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?;
    match ext.to_ascii_lowercase().as_str() {
        "xlsx" | "xlsm" => Some(Kind::Xlsx),
        "xls" => Some(Kind::Xls),
        "xlsb" => Some(Kind::Xlsb),
        "ods" => Some(Kind::Ods),
        _ => None,
    }
}

pub fn is_spreadsheet(path: &Path) -> bool {
    kind(path).is_some()
}

#[derive(Default)]
pub struct Import {
    sheets: Vec<(String, Sheet)>,
    cached: usize,
    missing: usize,
}

impl Import {
    pub fn warning(&self) -> Option<String> {
        (self.cached + self.missing > 0).then(|| {
            format!(
                "Unsupported formulas: {} replaced by saved results (possibly outdated), {} without results kept as text.",
                self.cached, self.missing
            )
        })
    }

    pub fn insert(self, app: &mut App, tx: &mut Tx) -> Vec<String> {
        let mut ids = Vec::new();
        for (name, sheet) in self.sheets.into_iter().rev() {
            app.new_doc(&name, sheet, tx);
            ids.push(app.doc().id.clone());
        }
        ids.reverse();
        ids
    }
}

fn supported(expr: &parse::Expr) -> bool {
    use parse::Expr::*;
    match expr {
        Call(name, args) => {
            FUNCTIONS.iter().any(|f| f.name.eq_ignore_ascii_case(name))
                && args.iter().all(supported)
        }
        Neg(a) | Plus(a) | Percent(a) => supported(a),
        Binary(_, a, b) => supported(a) && supported(b),
        Err(_) => false,
        _ => true,
    }
}

fn literal(value: &Data) -> Cell {
    let (input, format) = match value {
        Data::DateTime(d) if d.is_datetime() => {
            let (y, m, day, h, min, s, ms) = d.to_ymd_hms_milli();
            let serial = date::serial(y.into(), m.into(), day.into())
                + (h as f64 * 3600.0 + min as f64 * 60.0 + s as f64 + ms as f64 / 1000.0) / 86400.0;
            (serial.to_string(), Format::Date)
        }
        Data::DateTime(d) => (d.as_f64().to_string(), Format::Number),
        Data::DateTimeIso(s) => match date::parse(s) {
            Some(n) => (n.to_string(), Format::Date),
            None => (s.clone(), Format::Text),
        },
        Data::Int(_) | Data::Float(_) | Data::Bool(_) => (value.to_string(), Format::Auto),
        Data::Empty => (String::new(), Format::Auto),
        _ => (value.to_string(), Format::Text),
    };
    Cell {
        input: input.into(),
        style: Style {
            format,
            ..Default::default()
        },
    }
}

fn apply_style(cell: &mut Cell, source: &calamine::Style) {
    use calamine::HorizontalAlignment as Align;
    if let Some(font) = &source.font {
        cell.style.bold = font.is_bold();
        cell.style.italic = font.is_italic();
    }
    cell.style.align = match source.alignment.as_ref().map(|a| &a.horizontal) {
        Some(Align::Left) => Some(HAlign::Left),
        Some(Align::Center) => Some(HAlign::Center),
        Some(Align::Right) => Some(HAlign::Right),
        _ => None,
    };
    if cell.style.format == Format::Auto
        && let Some(n) = &source.number_format
    {
        let code = n.format_code.split(';').next().unwrap_or_default();
        if matches!(n.format_id, Some(9 | 10)) || code.contains('%') {
            cell.style.format = Format::Percent;
            cell.style.decimals = Some(code.split_once('.').map_or(0, |(_, fraction)| {
                fraction.chars().take_while(|c| *c == '0').count().min(10) as u8
            }));
        }
    }
}

// Excel marks newer functions with a prefix that tablenote doesn't use.
// Leave string literals (including doubled quotes) unchanged.
fn normalize(raw: &str, kind: Kind) -> String {
    let raw = if kind == Kind::Ods {
        raw.strip_prefix("of:=")
            .or_else(|| raw.strip_prefix("msoxl:="))
            .unwrap_or(raw)
    } else {
        raw
    };
    let raw = raw.strip_prefix('=').unwrap_or(raw);
    let formula = raw
        .split('"')
        .enumerate()
        .map(|(i, part)| {
            if i % 2 == 0 {
                part.replace("_xlfn.", "").replace("_xlws.", "")
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\"");
    if kind == Kind::Ods {
        ods_refs(&formula)
    } else {
        formula
    }
}

// OpenFormula writes references as [.B2], [.B2:.B3] or [$Sheet.B2].
// Only same-sheet references map directly to tablenote's syntax.
fn ods_refs(formula: &str) -> String {
    let mut out = String::with_capacity(formula.len());
    let mut chars = formula.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if c == '"' {
            in_string = !in_string;
            out.push(c);
        } else if c == '[' && !in_string {
            let mut inner = String::new();
            let mut closed = false;
            for n in chars.by_ref() {
                if n == ']' {
                    closed = true;
                    break;
                }
                inner.push(n);
            }
            if closed
                && let Some(translated) = ods_reference(&inner)
            {
                out.push_str(&translated);
            } else {
                out.push('[');
                out.push_str(&inner);
                if closed {
                    out.push(']');
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn ods_reference(inner: &str) -> Option<String> {
    let mut translated = Vec::new();
    for part in inner.split(':') {
        let part = part.strip_prefix('.')?;
        if !is_cell_ref(part) {
            return None;
        }
        translated.push(part);
    }
    (!translated.is_empty()).then(|| translated.join(":"))
}

fn is_cell_ref(s: &str) -> bool {
    let mut chars = s.chars().peekable();
    if matches!(chars.peek(), Some('$')) {
        chars.next();
    }
    let mut letters = 0;
    while matches!(chars.peek(), Some(c) if c.is_ascii_alphabetic()) {
        chars.next();
        letters += 1;
    }
    if letters == 0 || letters > 3 {
        return false;
    }
    if matches!(chars.peek(), Some('$')) {
        chars.next();
    }
    let mut digits = 0;
    while matches!(chars.peek(), Some(c) if c.is_ascii_digit()) {
        chars.next();
        digits += 1;
    }
    digits > 0 && chars.peek().is_none()
}

fn formula_cell(
    mut cell: Cell,
    empty: bool,
    raw: Option<&str>,
    kind: Kind,
    result: &mut Import,
) -> Cell {
    let Some(raw) = raw else { return cell };
    let formula = normalize(raw, kind);
    if parse::parse(&formula).is_ok_and(|expr| supported(&expr)) {
        cell.input = format!("={formula}").into();
        if cell.style.format != Format::Date {
            cell.style.format = Format::Auto;
        }
    } else if empty {
        result.missing += 1;
        cell.input = format!("={formula}").into();
        cell.style.format = Format::Text;
    } else {
        result.cached += 1;
    }
    cell
}

fn worksheet_names(book: &[calamine::Sheet]) -> Vec<String> {
    book.iter()
        .filter(|s| s.typ == SheetType::WorkSheet)
        .map(|s| s.name.clone())
        .collect()
}

fn check_position(name: &str, row: u32, col: u32) -> Result<(), String> {
    if row >= MAX_ROWS || col >= MAX_COLS {
        return Err(format!(
            "{name} exceeds the tablenote limit of {MAX_ROWS} rows and {MAX_COLS} columns."
        ));
    }
    Ok(())
}

pub fn read(path: &Path) -> Result<Import, String> {
    let Some(kind) = kind(path) else {
        return Err("Choose an existing spreadsheet file.".into());
    };
    if !path.is_file() {
        return Err("Choose an existing spreadsheet file.".into());
    }
    match kind {
        Kind::Xlsx => read_xlsx(path),
        Kind::Xls => read_other::<Xls<BufReader<File>>>(path, kind),
        Kind::Xlsb => read_other::<Xlsb<BufReader<File>>>(path, kind),
        Kind::Ods => read_other::<Ods<BufReader<File>>>(path, kind),
    }
}

fn read_xlsx(path: &Path) -> Result<Import, String> {
    let mut book: Xlsx<_> = open_workbook::<Xlsx<_>, _>(path).map_err(|e| e.to_string())?;
    let names = worksheet_names(book.sheets_metadata());
    if names.is_empty() {
        return Err("No worksheets found.".into());
    }
    let mut result = Import::default();
    for name in names {
        let mut sheet = Sheet::default();
        let styles = book.worksheet_style(&name).map_err(|e| e.to_string())?;
        let mut reader = book
            .worksheet_cells_reader(&name)
            .map_err(|e| e.to_string())?;
        while let Some(record) = reader.next_cell_with_formula().map_err(|e| e.to_string())? {
            let (row, col) = record.pos;
            if record.formula.is_none() && matches!(record.value, DataRef::Empty) {
                continue;
            }
            check_position(&name, row, col)?;
            let empty = matches!(record.value, DataRef::Empty);
            let mut cell = formula_cell(
                literal(&Data::from(record.value)),
                empty,
                record.formula.as_deref(),
                Kind::Xlsx,
                &mut result,
            );
            if let Some(style) = styles.get(record.pos) {
                apply_style(&mut cell, style);
            }
            sheet.put(Pos::new(col, row), cell);
        }
        sheet.set_freeze(1, 0);
        result.sheets.push((name, sheet));
    }
    Ok(result)
}

fn read_other<R>(path: &Path, kind: Kind) -> Result<Import, String>
where
    R: Reader<BufReader<File>>,
    R::Error: std::fmt::Display,
{
    let mut book: R = open_workbook::<R, _>(path).map_err(|e| e.to_string())?;
    let names = worksheet_names(book.sheets_metadata());
    if names.is_empty() {
        return Err("No worksheets found.".into());
    }
    let mut result = Import::default();
    for name in names {
        let mut sheet = Sheet::default();
        let values = book.worksheet_range(&name).map_err(|e| e.to_string())?;
        let formulas = book
            .worksheet_formula(&name)
            .map_err(|e| e.to_string())?;
        if let Some((start_row, start_col)) = values.start() {
            for (r, c, value) in values.used_cells() {
                let row = start_row + r as u32;
                let col = start_col + c as u32;
                check_position(&name, row, col)?;
                let raw = formulas
                    .get_value((row, col))
                    .filter(|f| !f.is_empty())
                    .map(String::as_str);
                let cell = formula_cell(literal(value), false, raw, kind, &mut result);
                sheet.put(Pos::new(col, row), cell);
            }
        }
        if let Some((start_row, start_col)) = formulas.start() {
            for (r, c, raw) in formulas.used_cells() {
                let row = start_row + r as u32;
                let col = start_col + c as u32;
                if values
                    .get_value((row, col))
                    .is_some_and(|value| !matches!(value, Data::Empty))
                {
                    continue;
                }
                check_position(&name, row, col)?;
                let cell = formula_cell(
                    literal(&Data::Empty),
                    true,
                    Some(raw.as_str()),
                    kind,
                    &mut result,
                );
                sheet.put(Pos::new(col, row), cell);
            }
        }
        sheet.set_freeze(1, 0);
        result.sheets.push((name, sheet));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excel_function_prefixes_do_not_change_quoted_strings() {
        let formula = normalize(r#"=_xlfn.XLOOKUP("_xlfn.",A1:A2,B1:B2)"#, Kind::Xlsx);
        assert_eq!(formula, r#"XLOOKUP("_xlfn.",A1:A2,B1:B2)"#);
        assert!(supported(&parse::parse(&formula).unwrap()));
    }

    #[test]
    fn ods_references_become_table_references() {
        let formula = normalize("of:=SUM([.B2:.B2])*2", Kind::Ods);
        assert_eq!(formula, "SUM(B2:B2)*2");
        assert!(parse::parse(&formula).is_ok_and(|expr| supported(&expr)));
        let external = normalize("of:=[$Orçamento.B3]", Kind::Ods);
        assert_eq!(external, "[$Orçamento.B3]");
        assert!(parse::parse(&external).is_err());
    }

    #[test]
    fn spreadsheet_files_are_recognized() {
        for name in ["Budget.XLSX", "Budget.xlsm", "Budget.xlsb", "Budget.xls", "Budget.ods"] {
            assert!(is_spreadsheet(Path::new(name)), "{name}");
        }
        assert!(!is_spreadsheet(Path::new("Budget.csv")));
        assert!(!is_spreadsheet(Path::new("Budget.numbers")));
    }

    #[test]
    fn xlsm_extension_uses_the_xlsx_reader() {
        let fixture = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/workbook.xlsx"
        ));
        let temp = std::env::temp_dir().join(format!(
            "tablenote-import-{}.xlsm",
            std::process::id()
        ));
        std::fs::copy(fixture, &temp).unwrap();
        let book = read(&temp).unwrap();
        assert_eq!(book.sheets.len(), 4);
        assert_eq!(book.sheets[0].0, "Orçamento");
        std::fs::remove_file(&temp).ok();
    }

    #[test]
    fn xlsx_workbook_imports_each_worksheet_with_values_formulas_and_styles() {
        use crate::engine::Value;
        use crate::engine::Calc;

        let fixture = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/workbook.xlsx"
        ));
        let book = read(fixture).unwrap();
        assert_eq!(
            book.warning().as_deref(),
            Some(
                "Unsupported formulas: 1 replaced by saved results (possibly outdated), 1 without results kept as text."
            )
        );
        assert_eq!(book.sheets.len(), 4);
        let names: Vec<&str> = book.sheets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Orçamento", "Resumo", "Hidden", "Empty"]);
        assert!(book.sheets.iter().all(|(_, s)| s.frozen_rows == 1 && s.frozen_cols == 0));

        let pos = |col, row| Pos::new(col, row);
        let budget = &book.sheets[0].1;
        assert_eq!(budget.input(pos(0, 0)), "Item");
        assert!(budget.style(pos(0, 0)).bold);
        assert_eq!(budget.input(pos(1, 1)), "4.5");
        assert_eq!(budget.input(pos(1, 2)), "=SUM(B2:B2)*2");
        assert!(budget.cell(pos(1, 2)).unwrap().is_formula());
        let mut calc = Calc::default();
        calc.run(budget, 0.0);
        assert_eq!(calc.value(pos(1, 2)), Value::Num(9.0));
        let percent = budget.style(pos(2, 1));
        assert!(percent.bold && percent.italic);
        assert_eq!(percent.format, Format::Percent);
        assert_eq!(percent.decimals, Some(2));
        assert_eq!(budget.input(pos(1, 3)), "00042");
        assert_eq!(budget.style(pos(1, 3)).format, Format::Text);
        assert_eq!(budget.input(pos(1, 4)), "=1+2");
        assert!(!budget.cell(pos(1, 4)).unwrap().is_formula());
        assert_eq!(budget.input(pos(1, 5)), "true");
        assert_eq!(budget.style(pos(1, 6)).format, Format::Date);
        assert_eq!(budget.style(pos(3, 1)).align, Some(HAlign::Right));

        let summary = &book.sheets[1].1;
        assert_eq!(summary.input(pos(0, 0)), "9");
        assert_eq!(summary.style(pos(0, 0)).format, Format::Text);
        assert!(!summary.cell(pos(0, 0)).unwrap().is_formula());
        assert_eq!(summary.input(pos(0, 1)), "=UNSUPPORTEDFORMULA(1)");
        assert_eq!(summary.style(pos(0, 1)).format, Format::Text);
        assert!(!summary.cell(pos(0, 1)).unwrap().is_formula());

        assert_eq!(book.sheets[2].1.input(pos(0, 0)), "7");
        assert_eq!(book.sheets[3].1.used(), (0, 0));
    }

    #[test]
    fn ods_and_xls_workbooks_import_values_dates_and_formulas() {
        use crate::engine::{Calc, Value};

        for file in ["workbook.ods", "workbook.xls"] {
            let fixture =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(file);
            let book = read(&fixture).unwrap();
            assert!(
                book.warning()
                    .as_deref()
                    .is_some_and(|w| w.contains("replaced")),
                "{file}"
            );
            assert_eq!(book.sheets.len(), 4, "{file}");
            let names: Vec<&str> = book.sheets.iter().map(|(n, _)| n.as_str()).collect();
            assert_eq!(names, ["Orçamento", "Resumo", "Hidden", "Empty"], "{file}");
            assert!(book.sheets.iter().all(|(_, s)| s.frozen_rows == 1 && s.frozen_cols == 0));

            let pos = |col, row| Pos::new(col, row);
            let budget = &book.sheets[0].1;
            assert_eq!(budget.input(pos(0, 0)), "Item", "{file}");
            assert_eq!(budget.input(pos(1, 1)), "4.5", "{file}");
            assert_eq!(budget.input(pos(1, 2)), "=SUM(B2:B2)*2", "{file}");
            assert!(budget.cell(pos(1, 2)).unwrap().is_formula(), "{file}");
            let mut calc = Calc::default();
            calc.run(budget, 0.0);
            assert_eq!(calc.value(pos(1, 2)), Value::Num(9.0), "{file}");
            assert_eq!(budget.input(pos(1, 3)), "00042", "{file}");
            assert_eq!(budget.style(pos(1, 6)).format, Format::Date, "{file}");

            let summary = &book.sheets[1].1;
            assert_eq!(summary.input(pos(0, 0)), "9", "{file}");
            assert!(!summary.cell(pos(0, 0)).unwrap().is_formula(), "{file}");
            assert_eq!(book.sheets[2].1.input(pos(0, 0)), "7", "{file}");
            assert_eq!(book.sheets[3].1.used(), (0, 0), "{file}");
        }
    }

    #[test]
    fn xlsb_workbooks_import_cell_values() {
        let fixture = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/float_values.xlsb"
        ));
        let book = read(fixture).unwrap();
        assert_eq!(book.sheets.len(), 1);
        let (name, sheet) = &book.sheets[0];
        assert_eq!(name, "Sheet1");
        let values: Vec<&str> = (0..5)
            .map(|row| sheet.input(Pos::new(0, row)))
            .collect();
        assert_eq!(
            &values[..4],
            ["1.23", "12.34", "123.45", "1234.56"],
            "{values:?}"
        );
        assert_eq!((sheet.frozen_rows, sheet.frozen_cols), (1, 0));
    }
}
