//! Exports every table in one directory as an Excel workbook, one worksheet per table.

use std::collections::HashSet;
use std::path::PathBuf;

use rune::{Color as RuneColor, Tx};
use rust_xlsxwriter::{
    Color as XColor, Format as XFormat, FormatAlign, FormatBorder, Formula, Workbook, Worksheet,
    XlsxError,
};

use crate::app::{App, now_serial};
use crate::engine::{
    Calc, Cell, DateStyle, Format, HAlign, Pos, Sheet, Style, Tint, Value, date, parse,
};
use crate::money::{Money, NumberStyle};
use crate::theme::{Theme, theme};

/// One table ready to write: its title, cells and computed results.
pub struct Table {
    title: String,
    sheet: Sheet,
    calc: Calc,
}

/// The tables in the selected directory, pinned ones first, in the sidebar's order.
pub fn tables(app: &App) -> Vec<Table> {
    let active = app.link.active.clone();
    let mut docs: Vec<_> = app.docs.iter().filter(|d| d.dir == active).collect();
    docs.sort_by_key(|d| !d.pinned);
    docs.into_iter()
        .map(|doc| {
            let mut calc = Calc::default();
            calc.run(&doc.sheet, now_serial());
            Table {
                title: doc.title.clone(),
                sheet: doc.sheet.clone(),
                calc,
            }
        })
        .collect()
}

/// Builds a workbook from the tables, in order. Each table becomes one worksheet.
pub fn build(tables: &[Table]) -> Result<Vec<u8>, String> {
    if tables.is_empty() {
        return Err("This directory has no tables.".into());
    }
    let names = worksheet_names(tables);
    let mut workbook = Workbook::new();
    for (table, name) in tables.iter().zip(names) {
        let worksheet = workbook.add_worksheet();
        worksheet
            .set_name(name.as_str())
            .map_err(workbook_error)?;
        fill(worksheet, table).map_err(workbook_error)?;
    }
    workbook.save_to_buffer().map_err(workbook_error)
}

fn workbook_error(error: XlsxError) -> String {
    format!("Couldn’t write workbook: {error}")
}

/// Shows the save dialog, builds the workbook after a path is chosen, and reports the outcome.
pub fn export_dialog(
    tx: &mut Tx,
    tables: Vec<Table>,
    directory: String,
    on_done: impl FnOnce(&mut Tx, Result<Option<PathBuf>, String>) + 'static,
) {
    if tables.is_empty() {
        on_done(tx, Err("This directory has no tables.".into()));
        return;
    }
    let options = rune::FileDialogOptions {
        title: "Export Directory as XLSX".into(),
        file_name: Some(file_name(&directory)),
        filters: vec![("Excel Workbook".into(), vec!["xlsx".into()])],
        ..Default::default()
    };
    tx.save_file(options, move |_: &mut App, picked, tx| {
        let outcome = match picked {
            Ok(Some(path)) => build(&tables)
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

fn file_name(directory: &str) -> String {
    let clean: String = directory
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '\0' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let clean = clean.trim().trim_matches(['.', ' ']);
    if clean.is_empty() {
        "tablenote.xlsx".into()
    } else {
        format!("{clean}.xlsx")
    }
}

fn worksheet_names(tables: &[Table]) -> Vec<String> {
    let mut used = HashSet::new();
    let mut names = Vec::with_capacity(tables.len());
    for table in tables {
        let cleaned: String = table
            .title
            .chars()
            .map(|c| match c {
                '[' | ']' | ':' | '*' | '?' | '/' | '\\' | '\0' => ' ',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        let cleaned = cleaned
            .trim()
            .trim_matches(|c| c == '\'' || c == ' ');
        let base: String = if cleaned.is_empty() {
            "Sheet".into()
        } else {
            cleaned.chars().take(31).collect()
        };
        let base = base.trim_matches(|c| c == '\'' || c == ' ').to_string();
        let base = if base.is_empty() { "Sheet".into() } else { base };
        let mut name = base.clone();
        let mut next = 2;
        while used.contains(&name.to_lowercase()) {
            let suffix = format!(" ({next})");
            let keep = 31usize.saturating_sub(suffix.len());
            let stem: String = base.chars().take(keep).collect();
            let stem = stem.trim_matches(|c| c == '\'' || c == ' ');
            name = format!("{stem}{suffix}");
            next += 1;
        }
        used.insert(name.to_lowercase());
        names.push(name);
    }
    names
}

fn fill(worksheet: &mut Worksheet, table: &Table) -> Result<(), XlsxError> {
    let sheet = &table.sheet;
    let calc = &table.calc;
    let theme = theme(false);
    let (cols, rows) = sheet.used();

    if sheet.frozen_rows > 0 || sheet.frozen_cols > 0 {
        worksheet.set_freeze_panes(sheet.frozen_rows, sheet.frozen_cols as u16)?;
    }
    for col in 0..cols {
        let width = (sheet.width(col) / 7.0).clamp(2.0, 255.0);
        worksheet.set_column_width(col as u16, width)?;
    }
    for row in 0..rows {
        let points = (crate::pdf::row_height(sheet, calc, row) * 0.75).clamp(1.0, 409.0);
        worksheet.set_row_height(row, points)?;
    }

    // Merged areas first, then their top-left cell is written with its real value below.
    for m in sheet.merges().values() {
        let format = cell_format(sheet, calc, m.min, &theme);
        worksheet.merge_range(
            m.min.row,
            m.min.col as u16,
            m.max.row,
            m.max.col as u16,
            "",
            &format,
        )?;
    }
    for (p, cell) in sheet.cells() {
        if let Some(m) = sheet.merge_at(*p)
            && m.min != *p
        {
            continue;
        }
        write_cell(worksheet, *p, cell, sheet, calc, &theme)?;
    }

    // A table-wide bold ruling also covers empty cells inside a modest used range.
    if sheet.bold_grid
        && cols > 0
        && rows > 0
        && u64::from(cols) * u64::from(rows) <= 50_000
    {
        for row in 0..rows {
            for col in 0..cols {
                let p = Pos::new(col, row);
                if sheet.cell(p).is_some() {
                    continue;
                }
                if let Some(m) = sheet.merge_at(p)
                    && m.min != p
                {
                    continue;
                }
                let format = cell_format(sheet, calc, p, &theme);
                worksheet.write_blank(row, col as u16, &format)?;
            }
        }
    }
    Ok(())
}

fn write_cell(
    worksheet: &mut Worksheet,
    p: Pos,
    cell: &Cell,
    sheet: &Sheet,
    calc: &Calc,
    theme: &Theme,
) -> Result<(), XlsxError> {
    let row = p.row;
    let col = p.col as u16;
    let format = cell_format(sheet, calc, p, theme);
    let value = calc.value(p);
    if cell.input.is_empty() {
        worksheet.write_blank(row, col, &format)?;
        return Ok(());
    }
    if cell.is_formula() && can_export_formula(cell) {
        let formula = Formula::new(cell.input.as_ref()).set_result(cached_result(&value));
        worksheet.write_formula_with_format(row, col, formula, &format)?;
        return Ok(());
    }
    if cell.is_formula() {
        worksheet.write_string_with_format(row, col, calc.display(sheet, p), &format)?;
        return Ok(());
    }
    match value {
        Value::Num(n) if n.is_finite() => {
            worksheet.write_number_with_format(row, col, n, &format)?;
        }
        Value::Num(_) => {
            worksheet.write_string_with_format(row, col, calc.display(sheet, p), &format)?;
        }
        Value::Bool(b) => {
            worksheet.write_boolean_with_format(row, col, b, &format)?;
        }
        Value::Text(text) => {
            worksheet.write_string_with_format(row, col, text.as_ref(), &format)?;
        }
        Value::Empty => {
            worksheet.write_blank(row, col, &format)?;
        }
        Value::Err(kind) => {
            worksheet.write_string_with_format(row, col, kind.text(), &format)?;
        }
        Value::Spark(_) => {
            worksheet.write_string_with_format(row, col, calc.display(sheet, p), &format)?;
        }
    }
    Ok(())
}

/// Excel doesn’t have SPARK, so those cells export their drawn result as text.
fn can_export_formula(cell: &Cell) -> bool {
    let raw = cell.input.strip_prefix('=').unwrap_or(&cell.input);
    parse::parse(raw).is_ok_and(|expr| !uses_spark(&expr))
}

fn uses_spark(expr: &parse::Expr) -> bool {
    use parse::Expr::*;
    match expr {
        Call(name, args) => {
            name.eq_ignore_ascii_case("SPARK") || args.iter().any(uses_spark)
        }
        Neg(a) | Plus(a) | Percent(a) => uses_spark(a),
        Binary(_, a, b) => uses_spark(a) || uses_spark(b),
        _ => false,
    }
}

/// The result Excel shows until it recalculates the formula on opening.
fn cached_result(value: &Value) -> String {
    match value {
        Value::Empty => "0".into(),
        Value::Num(n) if n.is_finite() => n.to_string(),
        Value::Num(_) => "#NUM!".into(),
        Value::Text(text) => text.to_string(),
        Value::Bool(true) => "TRUE".into(),
        Value::Bool(false) => "FALSE".into(),
        Value::Err(kind) => kind.text().into(),
        Value::Spark(_) => value.as_text().map_or_else(|_| String::new(), |s| s.to_string()),
    }
}

fn cell_format(sheet: &Sheet, calc: &Calc, p: Pos, theme: &Theme) -> XFormat {
    let style = sheet.style(p);
    let format = calc
        .values()
        .get(&p)
        .map_or(style.format, |computed| computed.format);
    let shown = calc.display(sheet, p);
    let mut out = XFormat::new().set_align(FormatAlign::VerticalCenter);
    if style.bold {
        out = out.set_bold();
    }
    if style.italic {
        out = out.set_italic();
    }
    if style.wrap {
        out = out.set_text_wrap();
    }
    if let Some(align) = style.align {
        out = out.set_align(match align {
            HAlign::Left => FormatAlign::Left,
            HAlign::Center => FormatAlign::Center,
            HAlign::Right => FormatAlign::Right,
        });
    }
    if let Some(fill) = style.fill {
        out = out.set_background_color(xcolor(theme.fill(fill)));
    }
    if let Some(color) = style.color {
        out = out.set_font_color(xcolor(theme.ink(color)));
    } else if style.fill.and_then(Tint::fixed).is_some() {
        out = out.set_font_color(xcolor(theme.text_on(style.fill)));
    }
    if sheet.bold_grid || style.bold_grid {
        out = out
            .set_border(FormatBorder::Medium)
            .set_border_color(XColor::RGB(0x00_0000));
    }
    if let Some(code) = number_format(style, format, &shown, calc.value(p))
        && !code.is_empty()
    {
        out = out.set_num_format(code);
    }
    out
}

fn xcolor(color: RuneColor) -> XColor {
    let hex = color.hex();
    let rgb = u32::from_str_radix(&hex[1..7], 16).unwrap_or(0);
    XColor::RGB(rgb)
}

fn number_format(style: Style, format: Format, shown: &str, value: Value) -> Option<String> {
    match format {
        Format::Auto => style.decimals.map(fixed_number),
        Format::Number => {
            let decimal = NumberStyle::system().decimal;
            let places = style
                .decimals
                .or_else(|| places_after(shown, decimal, "").map(|n| n as u8));
            if shown.contains('E') || shown.contains('e') {
                return None;
            }
            Some(grouped_number(usize::from(places.unwrap_or(0))))
        }
        Format::Currency => Some(currency_format(
            &Money::system(),
            usize::from(style.decimals.unwrap_or(2)),
        )),
        Format::Accounting => Some(accounting_format(
            &Money::system(),
            usize::from(style.decimals.unwrap_or(2)),
        )),
        Format::Percent => {
            let decimal = NumberStyle::system().decimal;
            let places = style
                .decimals
                .or_else(|| places_after(shown, decimal, "%").map(|n| n as u8))
                .unwrap_or(2);
            Some(format!(
                "{}%",
                grouped_number(usize::from(places.min(10)))
            ))
        }
        Format::Date => {
            let mut code = style.date_style.pattern().to_string();
            if style.date_style == DateStyle::Medium
                && let Value::Num(serial) = value
                && serial.rem_euclid(1.0) > 0.0
            {
                let shown = date::display(serial).unwrap_or_default();
                if shown.contains("AM") || shown.contains("PM") {
                    code.push_str(" h:mm AM/PM");
                } else {
                    code.push_str(" hh:mm");
                }
            }
            Some(code)
        }
        Format::Text => None,
    }
}

fn fixed_number(places: u8) -> String {
    if places == 0 {
        "0".into()
    } else {
        format!("0.{}", "0".repeat(usize::from(places)))
    }
}

fn grouped_number(places: usize) -> String {
    if places == 0 {
        "#,##0".into()
    } else {
        format!("#,##0.{}", "0".repeat(places))
    }
}

fn symbol_code(money: &Money) -> String {
    format!("\"{}\"", money.symbol.replace('"', "\"\""))
}

fn currency_format(money: &Money, places: usize) -> String {
    let number = grouped_number(places);
    let symbol = symbol_code(money);
    match (money.suffix, money.space) {
        (false, false) => format!("{symbol}{number}"),
        (false, true) => format!("{symbol} {number}"),
        (true, false) => format!("{number}{symbol}"),
        (true, true) => format!("{number} {symbol}"),
    }
}

fn accounting_format(money: &Money, places: usize) -> String {
    let number = grouped_number(places);
    let symbol = symbol_code(money);
    format!(
        "_({symbol}* {number}_);_({symbol}* ({number});_({symbol}* \"-\"??_);_(@_)"
    )
}

/// How many digits the displayed text shows after its decimal mark.
fn places_after(shown: &str, decimal: char, suffix: &str) -> Option<usize> {
    let text = shown.strip_suffix(suffix).unwrap_or(shown);
    let (_, fraction) = text.rsplit_once(decimal)?;
    Some(
        fraction
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .count()
            .min(10),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{HAlign, Rect};

    fn table(title: &str, sheet: Sheet) -> Table {
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        Table {
            title: title.into(),
            sheet,
            calc,
        }
    }

    fn read(bytes: &[u8], name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "tablenote-xlsx-export-{}-{}",
            std::process::id(),
            now_serial().to_bits()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.xlsx"));
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    #[test]
    fn builds_one_worksheet_per_table_with_values_formulas_and_styles() {
        use std::io::Read;
        use calamine::{Data, Reader, Xlsx, open_workbook};

        let mut budget = Sheet::default();
        for (p, input) in [
            (Pos::new(0, 0), "Item"),
            (Pos::new(1, 0), "Cost"),
            (Pos::new(2, 0), "Share"),
            (Pos::new(0, 1), "Tea"),
            (Pos::new(1, 1), "1200"),
            (Pos::new(2, 1), "12.5%"),
            (Pos::new(0, 2), "Cake"),
            (Pos::new(1, 2), "2400"),
            (Pos::new(2, 2), "2026-12-21"),
            (Pos::new(0, 3), "Total"),
            (Pos::new(1, 3), "=SUM(B2:B3)"),
            (Pos::new(2, 3), "=SPARK(B2:B3)"),
            (Pos::new(0, 4), "Merged note"),
        ] {
            budget.enter(p, input);
        }
        budget.restyle(Rect::new(Pos::new(0, 0), Pos::new(2, 0)), |s| {
            s.bold = true;
            s.fill = Some(Tint::Blue);
            s.align = Some(HAlign::Center);
        });
        budget.restyle(Rect::new(Pos::new(1, 1), Pos::new(1, 1)), |s| {
            s.format = Format::Currency;
        });
        budget.restyle(Rect::new(Pos::new(1, 2), Pos::new(1, 2)), |s| {
            s.format = Format::Accounting;
            s.decimals = Some(0);
        });
        budget.restyle(Rect::new(Pos::new(2, 1), Pos::new(2, 1)), |s| {
            s.format = Format::Percent;
            s.decimals = Some(2);
            s.italic = true;
        });
        budget.restyle(Rect::new(Pos::new(2, 2), Pos::new(2, 2)), |s| {
            s.format = Format::Date;
            s.date_style = DateStyle::Iso;
        });
        budget.restyle(Rect::new(Pos::new(0, 4), Pos::new(0, 4)), |s| {
            s.wrap = true;
            s.bold_grid = true;
        });
        budget.merge(Rect::new(Pos::new(0, 4), Pos::new(1, 4)));
        budget.set_width(0, 180.0);
        budget.set_row_height(4, 42.0);
        budget.set_freeze(1, 1);
        budget.bold_grid = true;

        let mut other = Sheet::default();
        other.enter(Pos::new(0, 0), "7");
        let tables = vec![table("Budget", budget), table("Budget", other), table("Blank", Sheet::default())];
        let names = worksheet_names(&tables);
        assert_eq!(names, ["Budget", "Budget (2)", "Blank"]);
        let bytes = build(&tables).unwrap();
        let (dir, path) = read(&bytes, "workbook");
        let mut book: Xlsx<_> = open_workbook::<Xlsx<_>, _>(&path).unwrap();
        let sheet_names = book.sheet_names();
        assert_eq!(sheet_names, ["Budget", "Budget (2)", "Blank"]);

        let range = book.worksheet_range("Budget").unwrap();
        assert_eq!(range.get_value((0, 0)), Some(&Data::String("Item".into())));
        assert_eq!(
            range.get_value((4, 0)),
            Some(&Data::String("Merged note".into()))
        );
        assert_eq!(range.get_value((1, 1)), Some(&Data::Float(1200.0)));
        assert_eq!(range.get_value((1, 2)), Some(&Data::Float(0.125)));
        assert_eq!(range.get_value((2, 1)), Some(&Data::Float(2400.0)));
        assert_eq!(range.get_value((3, 1)), Some(&Data::Float(3600.0)));
        assert!(matches!(range.get_value((3, 2)), Some(Data::String(s)) if !s.is_empty()));

        let formulas = book.worksheet_formula("Budget").unwrap();
        assert_eq!(
            formulas.get_value((3, 1)).map(String::as_str),
            Some("SUM(B2:B3)")
        );
        assert!(formulas.get_value((3, 2)).is_none());

        let styles = book.worksheet_style("Budget").unwrap();
        let header = styles.get((0, 0)).unwrap();
        let font = header.font.as_ref().unwrap();
        assert_eq!(font.weight, calamine::FontWeight::Bold);
        assert_eq!(header.alignment.as_ref().unwrap().horizontal, calamine::HorizontalAlignment::Center);
        assert!(header.fill.is_some());
        let percent = styles.get((1, 2)).unwrap();
        assert_eq!(percent.font.as_ref().unwrap().style, calamine::FontStyle::Italic);
        let percent_code = percent.number_format.as_ref().unwrap().format_code.clone();
        assert!(percent_code.contains('%') && percent_code.contains("0.00"), "{percent_code}");
        let currency_code = styles.get((1, 1)).unwrap().number_format.as_ref().unwrap().format_code.clone();
        assert!(currency_code.contains("Rp") && currency_code.contains("#,##0.00"), "{currency_code}");
        let accounting_code = styles.get((2, 1)).unwrap().number_format.as_ref().unwrap().format_code.clone();
        assert!(accounting_code.contains("Rp") && accounting_code.contains("#,##0"), "{accounting_code}");
        assert!(!accounting_code.contains("#,##0.0"), "{accounting_code}");
        let date_code = styles.get((2, 2)).unwrap().number_format.as_ref().unwrap().format_code.clone();
        assert_eq!(date_code, "yyyy-mm-dd");
        let merged = styles.get((4, 0)).unwrap();
        assert!(merged.alignment.as_ref().unwrap().wrap_text);
        assert_eq!(merged.borders.as_ref().unwrap().top.style, calamine::BorderStyle::Medium);
        let note = styles.get((4, 1)).unwrap();
        assert_eq!(note.borders.as_ref().unwrap().top.style, calamine::BorderStyle::Medium);
        let plain = styles.get((0, 1)).unwrap();
        assert_eq!(plain.borders.as_ref().unwrap().top.style, calamine::BorderStyle::Medium);
        assert!(styles.get((0, 5)).is_none());

        let second = book.worksheet_range("Budget (2)").unwrap();
        assert_eq!(second.get_value((0, 0)), Some(&Data::Float(7.0)));
        assert!(book.worksheet_range("Blank").unwrap().rows().next().is_none());

        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains(r#"state="frozen""#), "{xml}");
        assert!(xml.contains(r#"xSplit="1""#) && xml.contains(r#"ySplit="1""#), "{xml}");
        assert!(xml.contains(r#"customWidth="1""#), "{xml}");
        assert!(xml.contains(r#"ht="31.5""#), "{xml}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sheet_names_are_sanitized_unique_and_within_excel_limits() {
        let tables: Vec<Table> = [
            "A/B:C*D?E[F]G\\H",
            "'quoted'",
            "A very long worksheet title that Excel would reject",
            "A very long worksheet title that Excel would reject",
            "History",
            "",
        ]
        .into_iter()
        .map(|title| table(title, Sheet::default()))
        .collect();
        let names = worksheet_names(&tables);
        assert_eq!(names[0], "A B C D E F G H");
        assert_eq!(names[1], "quoted");
        assert!(names.iter().all(|n| !n.is_empty() && n.chars().count() <= 31));
        assert_eq!(names[2].chars().count(), 31);
        assert!(names[2].starts_with("A very long worksheet title"));
        assert_eq!(names[3].chars().count(), 31);
        assert!(names[3].ends_with(" (2)"));
        assert_ne!(names[2], names[3]);
        assert_eq!(names[4], "History");
        assert_eq!(names[5], "Sheet");
        let lower: HashSet<_> = names.iter().map(|n| n.to_lowercase()).collect();
        assert_eq!(lower.len(), names.len());
    }

    #[test]
    fn empty_directory_is_refused_and_cached_formula_results_are_written() {
        assert_eq!(build(&[]).unwrap_err(), "This directory has no tables.");
        let mut sheet = Sheet::default();
        sheet.enter(Pos::new(0, 0), "2");
        sheet.enter(Pos::new(1, 0), "=A1*3");
        let t = vec![table("Numbers", sheet)];
        let bytes = build(&t).unwrap();
        let (dir, path) = read(&bytes, "formula");
        use calamine::{Data, Reader, Xlsx, open_workbook};
        let mut book: Xlsx<_> = open_workbook::<Xlsx<_>, _>(&path).unwrap();
        let range = book.worksheet_range("Numbers").unwrap();
        assert_eq!(range.get_value((0, 1)), Some(&Data::Float(6.0)));
        let formulas = book.worksheet_formula("Numbers").unwrap();
        assert_eq!(formulas.get_value((0, 1)).map(String::as_str), Some("A1*3"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
