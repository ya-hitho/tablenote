use super::date;
use super::functions::FUNCTIONS;
use super::*;

/// Noon on Monday, 21 December 2026.
fn now() -> f64 {
    date::serial(2026, 12, 21) + 0.5
}

fn pos(a1: &str) -> Pos {
    parse::references(&format!("={a1}"))[0].0.rect().min
}

fn rect(a1: &str) -> Rect {
    parse::references(&format!("={a1}"))[0].0.rect()
}

fn sheet(cells: &[(&str, &str)]) -> Sheet {
    let mut s = Sheet::default();
    for (p, input) in cells {
        s.enter(pos(p), input);
    }
    s
}

fn calc(s: &Sheet) -> Calc {
    let mut c = Calc::default();
    c.run(s, now());
    c
}

fn shown(s: &Sheet, p: &str) -> String {
    calc(s).display(s, pos(p))
}

fn money(n: f64) -> String {
    crate::money::Money::system().format(n, 2)
}

/// A plain number written with a dot, made local for this machine's numeric locale.
fn local(want: &str) -> String {
    crate::money::NumberStyle::system().localize(want)
}

fn local_separators(want: &str) -> String {
    let style = crate::money::NumberStyle::system();
    want.chars()
        .map(|c| match c {
            ',' => style.group,
            '.' => style.decimal,
            c => c,
        })
        .collect()
}

fn date_at(y: i64, m: i64, d: i64) -> String {
    date::display(date::serial(y, m, d)).unwrap_or_default()
}

/// What a formula shows on its own, or beside a small table of data.
fn show(formula: &str) -> String {
    let s = sheet(&[
        ("A1", "Fruit"),
        ("B1", "Qty"),
        ("C1", "Price"),
        ("A2", "Apple"),
        ("B2", "3"),
        ("C2", "1.5"),
        ("A3", "Pear"),
        ("B3", "10"),
        ("C3", "2"),
        ("A4", "Apricot"),
        ("B4", "7"),
        ("C4", "0.25"),
        ("A5", "Plum"),
        ("C5", "4"),
        ("Z1", formula),
    ]);
    shown(&s, "Z1")
}

fn check(cases: &[(&str, &str)]) {
    let wrong: Vec<_> = cases
        .iter()
        .map(|(f, want)| {
            let want = expected(want);
            let got = show(f);
            (*f, want, got)
        })
        .filter(|(_, want, got)| want != got)
        .collect();
    assert!(wrong.is_empty(), "(formula, expected, got): {wrong:#?}");
}

/// Plain decimal expectations are written with a dot; compare them with the locale mark.
fn expected(want: &str) -> String {
    let plain = want.strip_prefix('-').unwrap_or(want);
    let plain = plain.strip_suffix('%').unwrap_or(plain);
    let digits = plain
        .split_once('.')
        .is_some_and(|(a, b)| {
            !a.is_empty()
                && !b.is_empty()
                && a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
        });
    if digits { local(want) } else { want.to_string() }
}

#[test]
fn spark_keeps_the_numbers_and_reads_as_blocks_in_text() {
    // Text and blanks in the range are left out, and errors come through.
    check(&[
        ("=SPARK(B1:B5)", "▁█▅"),
        ("=SPARK(A1:A5)", ""),
        ("=SPARK(2,2)", "▅▅"),
        ("=SPARK(B2:C2,1/0)", "#DIV/0!"),
        ("=SPARK(B2:B4)+1", "#VALUE!"),
        ("=IF(B2>1,SPARK(C2:C4),0)", "▆█▁"),
    ]);
    // A long run is thinned without losing its one spike or where it ends.
    let mut s = sheet(&[("B1", "=SPARK(A:A)")]);
    for r in 0..5000 {
        let n = match r {
            2503 => "90",
            4999 => "45",
            _ => "0",
        };
        s.enter(Pos::new(0, r), n);
    }
    let Value::Spark(ns) = calc(&s).value(pos("B1")) else {
        panic!("not a line");
    };
    assert!(ns.len() < 250 && ns.contains(&90.0), "{}", ns.len());
    assert_eq!(ns.last(), Some(&45.0));
}

#[test]
fn operators_follow_spreadsheet_precedence() {
    check(&[
        ("=1+2*3", "7"),
        ("=(1+2)*3", "9"),
        ("=-2^2", "4"),
        ("=2^3^2", "64"),
        ("=2^-1", "0.5"),
        ("=10-4-3", "3"),
        ("=50%*8", "4"),
        ("=1+2&3+4", "37"),
        ("=1&2=\"12\"", "TRUE"),
        ("=0.1+0.2=0.3", "TRUE"),
        ("=0.1+0.2", "0.3"),
        ("=\"a\"=\"A\"", "TRUE"),
        ("=\"say \"\"hi\"\"\"", "say \"hi\""),
        ("=1/3", "0.3333333333"),
        ("=B2<>B3", "TRUE"),
        ("=\"5\"+1", "6"),
    ]);
}

#[test]
fn errors_name_what_went_wrong() {
    check(&[
        ("=1/0", "#DIV/0!"),
        ("=A2+1", "#VALUE!"),
        ("=NOPE(1)", "#NAME?"),
        ("=nope", "#NAME?"),
        ("=SQRT(-1)", "#NUM!"),
        ("=1+", "#ERROR!"),
        ("=SUM(1,2", "#ERROR!"),
        ("=SUM(1/0,2)", "#DIV/0!"),
        ("=IFERROR(1/0,\"none\")", "none"),
        ("=VLOOKUP(\"Kiwi\",A2:C5,2,FALSE)", "#N/A"),
        ("=VLOOKUP(\"Pear\",A2:C5,4,FALSE)", "#REF!"),
        ("=AVERAGE(D1:D9)", "#DIV/0!"),
    ]);
}

#[test]
fn functions_match_known_results() {
    let text_money = local_separators("$1,234.50");
    check(&[
        ("=SUM(B2:B5)", "20"),
        ("=SUM(B:B)", "20"),
        ("=sum(b2:b4, 5)", "25"),
        ("=AVERAGE(B2:B5)", "6.666666667"),
        ("=COUNT(A1:C5)", "7"),
        ("=COUNTA(A1:C5)", "14"),
        ("=COUNTBLANK(A1:C5)", "1"),
        ("=MEDIAN(C2:C5)", "1.75"),
        ("=MODE(1,2,2,3,3)", "2"),
        ("=STDEV(2,4,4,4,5,5,7,9)", "2.138089935"),
        ("=LARGE(C2:C5,2)", "2"),
        ("=SMALL(C2:C5,2)", "1.5"),
        ("=RANK(7,B2:B5)", "2"),
        ("=SUMPRODUCT(B2:B5,C2:C5)", "26.25"),
        ("=COUNTIF(A2:A5,\"ap*\")", "2"),
        ("=COUNTIF(B2:B5,\">=7\")", "2"),
        ("=COUNTIF(B2:B5,\"\")", "1"),
        ("=SUMIF(A2:A5,\"Pear\",C2:C5)", "2"),
        ("=SUMIF(B2:B5,\">3\")", "17"),
        ("=SUMIFS(B2:B5,A2:A5,\"a*\",C2:C5,\"<1\")", "7"),
        ("=AVERAGEIF(B2:B5,\">3\",C2:C5)", "1.125"),
        ("=MAXIFS(C2:C5,B2:B5,\"<8\")", "1.5"),
        ("=ROUND(1.005,2)", "1.01"),
        ("=ROUND(-2.5,0)", "-3"),
        ("=ROUND(1234.5,-2)", "1200"),
        ("=ROUNDUP(3.141,2)", "3.15"),
        ("=ROUNDDOWN(-3.149,2)", "-3.14"),
        ("=ROUNDUP(1.1*3,1)", "3.3"),
        ("=CEILING(7,5)", "10"),
        ("=FLOOR(0.3,0.1)", "0.3"),
        ("=INT(-1.5)", "-2"),
        ("=MOD(-3,5)", "2"),
        ("=LOG10(1000)", "3"),
        ("=LOG(8,2)", "3"),
        ("=IF(B2>2,\"yes\",\"no\")", "yes"),
        ("=IF(B2>5,1)", "FALSE"),
        ("=IF(TRUE,,2)", "0"),
        ("=IFS(B2>5,\"a\",B2>1,\"b\")", "b"),
        ("=SWITCH(B2,1,\"x\",3,\"y\",\"z\")", "y"),
        ("=AND(B2>1,B3>1)", "TRUE"),
        ("=OR(B2>5,NOT(TRUE))", "FALSE"),
        ("=ISBLANK(B5)", "TRUE"),
        ("=VLOOKUP(\"pear\",A2:C5,3,FALSE)", "2"),
        ("=HLOOKUP(\"Qty\",A1:C5,3,FALSE)", "10"),
        ("=XLOOKUP(\"Plum\",A2:A5,C2:C5)", "4"),
        ("=XLOOKUP(\"Kiwi\",A2:A5,C2:C5,\"?\")", "?"),
        ("=INDEX(A2:C5,2,3)", "2"),
        ("=INDEX(C2:C5,MATCH(\"Apricot\",A2:A5,0))", "0.25"),
        ("=CHOOSE(2,\"a\",\"b\")", "b"),
        ("=ROW(B7)", "7"),
        ("=COLUMN()", "26"),
        ("=ROWS(A2:C5)*COLUMNS(A2:C5)", "12"),
        ("=CONCAT(A2,\" \",B2)", "Apple 3"),
        ("=TEXTJOIN(\", \",TRUE,A2:A5)", "Apple, Pear, Apricot, Plum"),
        ("=LEFT(A2,2)&RIGHT(A2,1)", "Ape"),
        ("=MID(\"abcdef\",2,3)", "bcd"),
        ("=LEN(\"café\")", "4"),
        ("=PROPER(\"o'neil and SONS\")", "O'Neil And Sons"),
        ("=TRIM(\"  a   b \")", "a b"),
        ("=SUBSTITUTE(\"a-b-c\",\"-\",\"+\")", "a+b+c"),
        ("=FIND(\"P\",\"apPle\")", "3"),
        ("=SEARCH(\"P\",\"apPle\",3)", "3"),
        ("=TEXT(1234.5,\"$#,##0.00\")", text_money.as_str()),
        ("=TEXT(0.256,\"0.0%\")", "25.6%"),
        ("=TEXT(7,\"000\")", "007"),
        (
            "=TEXT(DATE(2026,3,9),\"dddd, mmmm d, yyyy\")",
            date::pattern(date::serial(2026, 3, 9), "dddd, mmmm d, yyyy")
                .unwrap()
                .as_str(),
        ),
        ("=REPT(\"ab\",3)", "ababab"),
        ("=REPT(\"ab\",99999999)", "#VALUE!"),
    ]);
}

#[test]
fn dates_are_serial_numbers() {
    assert_eq!(
        date::serial(1900, 3, 1),
        61.0,
        "the serial Excel and Sheets agree on"
    );
    assert_eq!(date::serial(2024, 2, 29), 45351.0);
    check(&[
        ("=TODAY()", date_at(2026, 12, 21).as_str()),
        ("=NOW()", date::display(now()).unwrap().as_str()),
        ("=DATE(2024,2,29)", date_at(2024, 2, 29).as_str()),
        ("=DATE(2025,14,1)", date_at(2026, 2, 1).as_str()),
        ("=EDATE(DATE(2024,1,31),1)", date_at(2024, 2, 29).as_str()),
        ("=EOMONTH(DATE(2023,1,15),1)", date_at(2023, 2, 28).as_str()),
        ("=DATE(2026,12,25)-TODAY()", "4"),
        ("=TODAY()+4", date_at(2026, 12, 25).as_str()),
        ("=WEEKDAY(TODAY())", "2"),
        ("=WEEKDAY(TODAY(),2)", "1"),
        ("=NETWORKDAYS(DATE(2026,12,21),DATE(2027,1,3))", "10"),
        ("=NETWORKDAYS(DATE(2026,12,19),DATE(2026,12,21))", "1"),
        ("=YEAR(TODAY())*100+MONTH(TODAY())", "202612"),
    ]);
}

#[test]
fn loan_functions_match_published_figures() {
    // A 30-year, $400,000 mortgage at 6.5%.
    let m = money;
    check(&[
        ("=PMT(6.5%/12,360,400000)", &m(-2528.27)),
        ("=PMT(0,10,1000)", &m(-100.0)),
        ("=FV(5%,10,-100)", &m(1257.79)),
        ("=PV(5%,10,-100)", &m(772.17)),
        ("=NPV(10%,-10000,3000,4200,6800)", &m(1188.44)),
    ]);
}

#[test]
fn every_listed_function_is_implemented() {
    assert!(
        FUNCTIONS.windows(2).all(|w| w[0].name < w[1].name),
        "autocomplete lists are in order"
    );
    let missing: Vec<_> = FUNCTIONS
        .iter()
        .map(|f| f.name)
        .filter(|n| show(&format!("={n}(1,1,1)")) == "#NAME?")
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn typed_text_becomes_the_value_it_looks_like() {
    let m = money;
    let style = crate::money::NumberStyle::system();
    let slash = if date::day_first() {
        date::serial(2026, 9, 3)
    } else {
        date::serial(2026, 3, 9)
    };
    for (input, want) in [
        ("$1,200", m(1200.0)),
        ("-$5.5", m(-5.5)),
        ("Rp2.400", m(2400.0)),
        ("Rp1.200,50", m(1200.5)),
        ("-Rp5,5", m(-5.5)),
        ("12.5%", local("12.5%")),
        ("1,234.5", style.grouped(1234.5, 1)),
        ("007", "7".into()),
        ("'007", "007".into()),
        ("1e3", "1000".into()),
        ("true", "TRUE".into()),
        ("2026-03-09", date::display(date::serial(2026, 3, 9)).unwrap()),
        ("3/9/26", date::display(slash).unwrap()),
        (
            "9 March 2026",
            date::display(date::serial(2026, 3, 9)).unwrap(),
        ),
        ("2026-02-30", "2026-02-30".into()),
        ("1,2", "1,2".into()),
        ("inf", "inf".into()),
        ("555-1234", "555-1234".into()),
        ("12345678901", "12345678901".into()),
    ] {
        assert_eq!(
            shown(&sheet(&[("A1", input)]), "A1"),
            want,
            "typing {input:?}"
        );
    }
    let grouped_input = format!("1{}234{}5", style.group, style.decimal);
    assert_eq!(
        shown(&sheet(&[("A1", &grouped_input)]), "A1"),
        style.grouped(1234.5, 1),
        "typing a number in the system locale's own format"
    );
    let mut s = sheet(&[]);
    s.restyle(rect("A1"), |st| st.format = Format::Percent);
    s.enter(pos("A1"), "5");
    assert_eq!(
        shown(&s, "A1"),
        "5%",
        "a bare number in a percent cell is a percentage"
    );
    s.restyle(rect("B1"), |st| st.format = Format::Text);
    s.enter(pos("B1"), "00501");
    assert_eq!(
        shown(&s, "B1"),
        "00501",
        "a text cell keeps a zip code's zeros"
    );
}

#[test]
fn results_take_the_format_of_what_they_total() {
    let s = sheet(&[
        ("A1", "$10"),
        ("A2", "$30"),
        ("A3", "=SUM(A1:A2)"),
        ("A4", "=A3*10%"),
        ("A5", "=A1/A2"),
        ("A6", "=COUNT(A1:A2)"),
        ("B1", "2026-12-25"),
        ("B2", "=B1+7"),
        ("B3", "=B2-B1"),
    ]);
    assert_eq!(shown(&s, "A3"), money(40.0));
    assert_eq!(shown(&s, "A4"), money(4.0), "through another formula");
    assert_eq!(
        shown(&s, "A5"),
        local("0.3333333333"),
        "dollars over dollars is a ratio"
    );
    assert_eq!(shown(&s, "A6"), "2");
    assert_eq!(shown(&s, "B2"), date_at(2027, 1, 1));
    assert_eq!(shown(&s, "B3"), "7");
}

#[test]
fn numbers_and_dates_follow_the_system_locale() {
    let style = crate::money::NumberStyle::system();
    assert_eq!(
        value::display(&Value::Num(1234.5), Format::Auto, None),
        style.localize("1234.5")
    );
    assert_eq!(
        value::display(&Value::Num(1234.5), Format::Number, Some(2)),
        style.grouped(1234.5, 2)
    );
    assert_eq!(
        value::display(&Value::Num(0.125), Format::Percent, None),
        format!("{}%", style.localize("12.5"))
    );
    let slash = date::parse("3/9/26").unwrap();
    let expected = if date::day_first() {
        date::serial(2026, 9, 3)
    } else {
        date::serial(2026, 3, 9)
    };
    assert_eq!(slash, expected);
    assert_eq!(date::parse("21 Des 2026"), Some(date::serial(2026, 12, 21)));
    let shown = date::display(date::serial(2026, 12, 21)).unwrap();
    let short = date::month_names(true)[11];
    assert!(shown.contains(short), "{shown:?} missing {short:?}");
    if date::day_first() {
        assert!(shown.starts_with("21 "), "{shown:?}");
    } else {
        assert!(shown.starts_with(short), "{shown:?}");
    }
}

#[test]
fn date_styles_write_the_chosen_form() {
    let day = date::serial(2026, 12, 24);
    let cases = [
        (DateStyle::Short, "24-12-26".to_string()),
        (DateStyle::Medium, date::display(day).unwrap()),
        (
            DateStyle::Long,
            date::pattern(day, "dddd, dd mmmm yyyy").unwrap(),
        ),
        (DateStyle::Iso, "2026-12-24".to_string()),
        (DateStyle::DayMonthYear, "24/12/2026".to_string()),
        (
            DateStyle::MonthYear,
            date::pattern(day, "mmmm yyyy").unwrap(),
        ),
    ];
    for (style, expected) in &cases {
        assert_eq!(style.format(day).as_deref(), Some(expected.as_str()));
        assert_eq!(
            value::display_with_date(
                &Value::Num(day),
                Format::Date,
                None,
                *style
            ),
            *expected
        );
        let mut s = sheet(&[("A1", "2026-12-24")]);
        s.restyle(rect("A1"), |st| {
            st.format = Format::Date;
            st.date_style = *style;
        });
        assert_eq!(shown(&s, "A1"), *expected);
    }
    assert_eq!(date::DateStyle::ALL.len(), 6);
}

#[test]
fn accounting_shows_the_symbol_separately_from_the_amount() {
    let mut s = sheet(&[
        ("A1", "1200"),
        ("A2", "-52.8"),
        ("A3", "0"),
        ("A4", "=SUM(A1:A3)"),
    ]);
    s.restyle(rect("A1:A3"), |st| st.format = Format::Accounting);
    let c = calc(&s);
    let m = crate::money::Money::system();
    assert_eq!(c.display(&s, pos("A1")), m.accounting_text(1200.0, 2));
    assert_eq!(c.display(&s, pos("A2")), m.accounting_text(-52.8, 2));
    assert_eq!(c.display(&s, pos("A3")), m.accounting_text(0.0, 2));
    assert_eq!(c.display(&s, pos("A4")), m.accounting_text(1147.2, 2));
}

#[test]
fn custom_row_heights_follow_inserted_and_deleted_rows() {
    let mut s = Sheet::default();
    s.set_row_height(2, 50.0);
    s.splice(Splice {
        cols: false,
        at: 1,
        count: 2,
    });
    assert_eq!(s.row_height(4), 50.0);
    s.splice(Splice {
        cols: false,
        at: 0,
        count: -2,
    });
    assert_eq!(s.row_height(2), 50.0);
}

#[test]
fn circular_formulas_say_so_and_others_still_compute() {
    let s = sheet(&[
        ("A1", "=B1"),
        ("B1", "=C1+1"),
        ("C1", "=A1"),
        ("D1", "=D1"),
        ("E1", "=F1+G1"),
        ("F1", "=G1"),
        ("G1", "2"),
    ]);
    for p in ["A1", "B1", "C1", "D1"] {
        assert_eq!(shown(&s, p), "#CIRC!", "{p}");
    }
    assert_eq!(shown(&s, "E1"), "4", "two paths to one cell is not a loop");
}

#[test]
fn a_very_long_chain_of_formulas_computes() {
    let mut s = Sheet::default();
    s.enter(Pos::new(0, 0), "1");
    // Entered so that evaluation meets the far end first.
    for r in 1..20_000 {
        s.enter(Pos::new(0, r), &format!("=A{r}+1"));
    }
    s.enter(Pos::new(1, 0), "=A20000");
    assert_eq!(calc(&s).value(Pos::new(1, 0)), Value::Num(20_000.0));
    let nested = format!("={}1{}", "(".repeat(5000), ")".repeat(5000));
    assert_eq!(
        show(&nested),
        "#ERROR!",
        "absurd nesting is refused, not a crash"
    );
}

#[test]
fn copied_formulas_shift_only_relative_references() {
    let shift = |f: &str| parse::shift_input(f, 1, 2);
    assert_eq!(shift("=A1+$A1+A$1+$A$1"), "=B3+$A3+B$1+$A$1");
    assert_eq!(shift("=SUM(A1:B2, C:C, 3:3)"), "=SUM(B3:C4, D:D, 5:5)");
    assert_eq!(shift("=\"A1\"&LOG10(A1)"), "=\"A1\"&LOG10(B3)");
    assert_eq!(parse::shift_input("=A1+B5", -1, 0), "=#REF!+A5");
}

#[test]
fn formulas_follow_inserted_and_deleted_rows() {
    let base = sheet(&[
        ("A1", "1"),
        ("A2", "2"),
        ("A3", "3"),
        ("A4", "4"),
        ("C1", "=SUM(A1:A4)"),
        ("C2", "=A3"),
        ("C3", "=SUM($A$2:A3)"),
        ("C4", "=SUM(A:A)"),
    ]);
    let edited = |at, count| {
        let mut s = base.clone();
        s.splice(Splice {
            cols: false,
            at,
            count,
        });
        s
    };
    let s = edited(1, 2);
    assert_eq!(s.input(pos("C1")), "=SUM(A1:A6)");
    assert_eq!(s.input(pos("C4")), "=A5");
    assert_eq!(shown(&s, "C1"), "10");

    let s = edited(2, -1);
    assert_eq!(s.input(pos("C1")), "=SUM(A1:A3)");
    assert_eq!(s.input(pos("C2")), "=#REF!");
    assert_eq!(s.input(pos("C3")), "=SUM(A:A)", "row 4 moved up");
    assert_eq!(shown(&s, "C1"), "7");

    let s = edited(1, -2);
    assert_eq!(s.input(pos("C1")), "=SUM(A1:A2)");
    let mut s = base.clone();
    s.splice(Splice {
        cols: false,
        at: 0,
        count: -2,
    });
    assert_eq!(
        s.input(pos("C1")),
        "=SUM($A$1:A1)",
        "a range losing its first rows starts at the cut"
    );

    let mut s = base;
    s.set_width(2, 200.0);
    s.splice(Splice {
        cols: true,
        at: 0,
        count: 1,
    });
    assert_eq!(s.input(pos("D1")), "=SUM(B1:B4)");
    assert_eq!(s.width(3), 200.0);
}

#[test]
fn sorting_moves_whole_rows_and_leaves_headers_and_totals() {
    let mut s = sheet(&[
        ("A1", "Item"),
        ("B1", "Cost"),
        ("C1", "With tax"),
        ("A2", "Tent"),
        ("B2", "300"),
        ("C2", "=B2*2"),
        ("A3", "Stove"),
        ("B3", "45"),
        ("C3", "=B3*2"),
        ("A4", "Lamp"),
        ("B4", "120"),
        ("C4", "=B4*2"),
        ("A5", "Total"),
        ("B5", "=SUM(B2:B4)"),
    ]);
    s.set_freeze(1, 0);
    let region = s.sort_region(pos("B3")).unwrap();
    assert_eq!(region, rect("A2:C4"));
    s.sort(region, 1, false, calc(&s).values());
    let col = |c: &str| {
        (2..=5)
            .map(|r| shown(&s, &format!("{c}{r}")))
            .collect::<Vec<_>>()
    };
    assert_eq!(col("A"), ["Stove", "Lamp", "Tent", "Total"]);
    assert_eq!(col("B"), ["45", "120", "300", "465"]);
    assert_eq!(col("C")[..3], ["90", "240", "600"]);
}

#[test]
fn freezing_clamps_and_keeps_frozen_rows_out_of_sorts_and_merges() {
    let mut s = sheet(&[
        ("A1", "Report"),
        ("A2", "Name"),
        ("B2", "Cost"),
        ("A3", "Tent"),
        ("B3", "300"),
        ("A4", "Stove"),
        ("B4", "45"),
        ("A5", "Lamp"),
        ("B5", "120"),
    ]);
    s.set_freeze(2, 1);
    assert_eq!((s.frozen_rows, s.frozen_cols), (2, 1));
    let region = s.sort_region(pos("B3")).unwrap();
    assert_eq!(region, rect("A3:B5"));
    assert_eq!(s.sort_within(rect("A1:B5")), Some(rect("A3:B5")));
    assert_eq!(s.sort_within(rect("A1:B2")), None);
    s.sort(region, 1, false, calc(&s).values());
    assert_eq!(shown(&s, "A1"), "Report");
    assert_eq!(shown(&s, "A2"), "Name");
    assert_eq!(shown(&s, "A3"), "Stove");
    assert_eq!(shown(&s, "A4"), "Lamp");
    assert_eq!(shown(&s, "A5"), "Tent");

    let mut m = Sheet::default();
    m.enter(pos("A1"), "a");
    m.enter(pos("A2"), "b");
    m.enter(pos("A3"), "c");
    m.set_freeze(2, 0);
    assert!(m.merge(rect("A2:A3")).is_none());
    assert!(m.merges().is_empty());
    assert_eq!(m.merge(rect("A1:A2")), Some(rect("A1:A2")));
    m.set_freeze(999, 999);
    assert_eq!((m.frozen_rows, m.frozen_cols), (m.rows() - 1, m.cols() - 1));
}

#[test]
fn filling_continues_sequences() {
    let filled = |cells: &[(&str, &str)], src: &str, dst: &str| {
        let mut s = sheet(cells);
        s.fill(rect(src), rect(dst));
        rect(dst)
            .iter()
            .map(|p| calc(&s).display(&s, p))
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(filled(&[("A1", "5")], "A1", "A1:A3"), "5 5 5");
    assert_eq!(
        filled(&[("A1", "1"), ("A2", "3")], "A1:A2", "A1:A4"),
        "1 3 5 7"
    );
    assert_eq!(
        filled(&[("A3", "1"), ("A4", "3")], "A3:A4", "A1:A4"),
        "-3 -1 1 3",
        "upward"
    );
    assert_eq!(
        filled(&[("A1", "Week 9")], "A1", "A1:C1"),
        "Week 9 Week 10 Week 11"
    );
    let months = date::month_names(true);
    assert_eq!(
        filled(&[("A1", "Nov")], "A1", "A1:C1"),
        format!("{} {} {}", &months[10][..3], &months[11][..3], &months[0][..3])
    );
    assert_eq!(
        filled(&[("A1", "2026-12-31")], "A1", "A1:A2"),
        format!("{} {}", date_at(2026, 12, 31), date_at(2027, 1, 1))
    );
    assert_eq!(
        filled(&[("A1", "x"), ("A2", "y")], "A1:A2", "A1:A5"),
        "x y x y x"
    );
    assert_eq!(
        filled(&[("A1", "2"), ("A2", "3"), ("B1", "=A1*10")], "B1", "B1:B2"),
        "20 30"
    );
}

#[test]
fn delimited_text_round_trips() {
    let rows = vec![
        vec!["a".to_string(), "b,\"c\"".into()],
        vec!["line\nbreak".into(), String::new()],
    ];
    assert_eq!(
        delimited::read(&delimited::write(rows.clone(), ','), ','),
        rows
    );
    assert_eq!(
        delimited::read("1\t2\r\n3\t4\r\n", '\t'),
        [["1", "2"], ["3", "4"]]
    );
    assert_eq!(delimited::read("5\" pipe\tx", '\t'), [["5\" pipe", "x"]]);
}

#[test]
fn column_names_round_trip() {
    for (i, name) in [
        (0, "A"),
        (25, "Z"),
        (26, "AA"),
        (51, "AZ"),
        (52, "BA"),
        (701, "ZZ"),
    ] {
        assert_eq!(col_name(i), name);
        assert_eq!(refs::col_index(name), Some(i));
    }
}
