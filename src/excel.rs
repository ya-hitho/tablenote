//! Read Excel workbooks into new tablenote tables.
//!
//! Workbook import is adapted from the XLSX importer in
//! [LenonCalsavara/tables-linux](https://github.com/LenonCalsavara/tables-linux) (`src/excel.rs`).

use std::path::Path;

use calamine::{DataRef, Reader, SheetType, Xlsx, open_workbook};
use rune::Tx;

use crate::app::App;
use crate::engine::{
    Cell, Format, HAlign, Pos, Sheet, Style,
    date,
    functions::FUNCTIONS,
    parse,
    refs::{MAX_COLS, MAX_ROWS},
};

pub fn is_xlsx(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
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

fn literal(value: DataRef<'_>) -> Cell {
    let (input, format) = match value {
        DataRef::DateTime(d) if d.is_datetime() => {
            let (y, m, day, h, min, s, ms) = d.to_ymd_hms_milli();
            let serial = date::serial(y.into(), m.into(), day.into())
                + (h as f64 * 3600.0 + min as f64 * 60.0 + s as f64 + ms as f64 / 1000.0) / 86400.0;
            (serial.to_string(), Format::Date)
        }
        DataRef::DateTime(d) => (d.as_f64().to_string(), Format::Number),
        DataRef::DateTimeIso(s) => match date::parse(&s) {
            Some(n) => (n.to_string(), Format::Date),
            None => (s, Format::Text),
        },
        DataRef::Int(_) | DataRef::Float(_) | DataRef::Bool(_) => {
            (calamine::Data::from(value).to_string(), Format::Auto)
        }
        _ => (calamine::Data::from(value).to_string(), Format::Text),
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
fn normalize(raw: &str) -> String {
    let raw = raw.strip_prefix('=').unwrap_or(raw);
    raw.split('"')
        .enumerate()
        .map(|(i, part)| {
            if i % 2 == 0 {
                part.replace("_xlfn.", "").replace("_xlws.", "")
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\"")
}

pub fn read(path: &Path) -> Result<Import, String> {
    if !is_xlsx(path) || !path.is_file() {
        return Err("Choose an existing .xlsx file.".into());
    }
    let mut book: Xlsx<_> = open_workbook(path).map_err(|e: calamine::XlsxError| e.to_string())?;
    let names: Vec<_> = book
        .sheets_metadata()
        .iter()
        .filter(|s| s.typ == SheetType::WorkSheet)
        .map(|s| s.name.clone())
        .collect();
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
            if row >= MAX_ROWS || col >= MAX_COLS {
                return Err(format!(
                    "{name} exceeds the tablenote limit of {MAX_ROWS} rows and {MAX_COLS} columns."
                ));
            }
            let empty = matches!(record.value, DataRef::Empty);
            let mut cell = literal(record.value);
            if let Some(raw) = record.formula {
                let formula = normalize(&raw);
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
            }
            if let Some(style) = styles.get(record.pos) {
                apply_style(&mut cell, style);
            }
            sheet.put(Pos::new(col, row), cell);
        }
        sheet.header = true;
        result.sheets.push((name, sheet));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excel_function_prefixes_do_not_change_quoted_strings() {
        let formula = normalize(r#"=_xlfn.XLOOKUP("_xlfn.",A1:A2,B1:B2)"#);
        assert_eq!(formula, r#"XLOOKUP("_xlfn.",A1:A2,B1:B2)"#);
        assert!(supported(&parse::parse(&formula).unwrap()));
    }

    #[test]
    fn only_xlsx_files_are_recognized() {
        assert!(is_xlsx(Path::new("Budget.XLSX")));
        assert!(!is_xlsx(Path::new("Budget.xlsm")));
        assert!(!is_xlsx(Path::new("Budget.csv")));
    }

    #[test]
    fn workbook_imports_each_worksheet_with_values_formulas_and_styles() {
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
        assert!(book.sheets.iter().all(|(_, s)| s.header));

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
}
