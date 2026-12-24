//! The tables a new user finds, chosen to show what the app is for.

use crate::engine::{Format, HAlign, Pos, Rect, Sheet, Style, Tint};
use crate::store::Doc;

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

fn build(rows: &[&[&str]], widths: &[f32]) -> Sheet {
    let mut s = Sheet::default();
    s.set_freeze(1, 0);
    for (r, row) in rows.iter().enumerate() {
        for (c, input) in row.iter().enumerate().filter(|(_, i)| !i.is_empty()) {
            s.enter(Pos::new(c as u32, r as u32), input);
        }
    }
    for (c, w) in widths.iter().enumerate() {
        s.set_width(c as u32, *w);
    }
    s
}

fn area(c0: u32, r0: u32, c1: u32, r1: u32) -> Rect {
    Rect::new(Pos::new(c0, r0), Pos::new(c1, r1))
}

fn head(s: &mut Sheet, cols: u32) {
    s.restyle(area(0, 0, cols - 1, 0), |st| {
        st.bold = true;
        st.fill = Some(Tint::Gray);
    });
}

pub fn all(now: i64) -> Vec<Doc> {
    vec![
        Doc::new(
            "budget".into(),
            "Monthly Budget".into(),
            now - 4 * MINUTE,
            budget(),
        ),
        Doc::new("trip".into(), "Lisbon in April".into(), now - DAY, trip()),
        Doc::new(
            "mortgage".into(),
            "Mortgage Calculator".into(),
            now - 3 * DAY,
            mortgage(),
        ),
        Doc::new(
            "books".into(),
            "Reading List".into(),
            now - 12 * DAY,
            books(),
        ),
    ]
}

fn budget() -> Sheet {
    let mut s = build(
        &[
            &[
                "Category", "Budget", "Actual", "Left", "Used", "", "Summary",
            ],
            &[
                "Rent",
                "2400",
                "2400",
                "=B2-C2",
                "=C2/B2",
                "",
                "Take-home pay",
                "6800",
            ],
            &[
                "Groceries",
                "650",
                "583.42",
                "=B3-C3",
                "=C3/B3",
                "",
                "Spent",
                "=C11",
            ],
            &[
                "Dining out",
                "300",
                "352.80",
                "=B4-C4",
                "=C4/B4",
                "",
                "Left over",
                "=H2-H3",
            ],
            &[
                "Utilities",
                "220",
                "241.10",
                "=B5-C5",
                "=C5/B5",
                "",
                "Savings rate",
                "=H4/H2",
            ],
            &[
                "Internet",
                "75",
                "75",
                "=B6-C6",
                "=C6/B6",
                "",
                "Over budget",
                "=COUNTIF(D2:D10,\"<0\")",
            ],
            &["Transport", "180", "121.50", "=B7-C7", "=C7/B7"],
            &["Subscriptions", "64", "58.97", "=B8-C8", "=C8/B8"],
            &["Health", "150", "40", "=B9-C9", "=C9/B9"],
            &["Fun", "250", "187.25", "=B10-C10", "=C10/B10"],
            &[
                "Total",
                "=SUM(B2:B10)",
                "=SUM(C2:C10)",
                "=SUM(D2:D10)",
                "=C11/B11",
            ],
        ],
        &[132.0, 100.0, 100.0, 100.0, 76.0, 36.0, 124.0, 104.0],
    );
    head(&mut s, 5);
    s.restyle(area(1, 1, 3, 10), |st| st.format = Format::Currency);
    s.restyle(area(7, 1, 7, 3), |st| st.format = Format::Currency);
    s.restyle(area(6, 0, 7, 0), |st| {
        st.bold = true;
        st.fill = Some(Tint::Green);
    });
    s.restyle(area(1, 0, 4, 0), |st| st.align = Some(HAlign::Right));
    s.restyle(area(4, 1, 4, 10), |st| {
        st.format = Format::Percent;
        st.decimals = Some(0);
    });
    s.restyle(area(7, 4, 7, 4), |st| {
        st.format = Format::Percent;
        st.decimals = Some(1);
    });
    s.restyle(area(0, 10, 4, 10), |st| st.bold = true);
    s.restyle(area(7, 3, 7, 3), |st| {
        st.bold = true;
        st.color = Some(Tint::Green);
    });
    for row in [3, 4] {
        s.restyle(area(3, row, 4, row), |st| st.color = Some(Tint::Red));
    }
    s
}

fn trip() -> Sheet {
    let mut s = build(
        &[
            &["Date", "Plan", "Where", "Cost", "Status"],
            &[
                "Apr 10, 2027",
                "Flight to Lisbon",
                "TAP 204",
                "612",
                "Booked",
            ],
            &[
                "Apr 11, 2027",
                "Tile museum and lunch",
                "Museu do Azulejo",
                "48",
                "Booked",
            ],
            &[
                "Apr 12, 2027",
                "Day trip to Sintra",
                "Rossio station",
                "95",
                "To book",
            ],
            &[
                "Apr 13, 2027",
                "Surf lesson",
                "Costa da Caparica",
                "70",
                "To book",
            ],
            &["Apr 14, 2027", "Fado and dinner", "Alfama", "110", "Idea"],
            &[
                "Apr 15, 2027",
                "Train to Porto",
                "Santa Apolónia",
                "38",
                "To book",
            ],
            &["Apr 18, 2027", "Flight home", "TAP 201", "0", "Booked"],
            &["", "", "Total", "=SUM(D2:D8)"],
            &["", "", "Per day", "=D9/(A8-A2+1)"],
        ],
        &[112.0, 188.0, 160.0, 92.0, 92.0],
    );
    head(&mut s, 5);
    s.restyle(area(3, 1, 3, 9), |st| st.format = Format::Currency);
    s.restyle(area(3, 0, 3, 0), |st| st.align = Some(HAlign::Right));
    s.restyle(area(2, 8, 3, 8), |st| st.bold = true);
    s.restyle(area(4, 0, 4, 7), |st| st.align = Some(HAlign::Center));
    for (row, tint) in [
        (1, Tint::Green),
        (2, Tint::Green),
        (3, Tint::Yellow),
        (4, Tint::Yellow),
        (5, Tint::Blue),
        (6, Tint::Yellow),
        (7, Tint::Green),
    ] {
        s.restyle(area(4, row, 4, row), |st| st.fill = Some(tint));
    }
    s
}

fn mortgage() -> Sheet {
    let mut rows: Vec<Vec<String>> = [
        [
            "Loan",
            "",
            "",
            "Month",
            "Payment",
            "Interest",
            "Principal",
            "Balance",
        ],
        [
            "Home price",
            "540000",
            "",
            "1",
            "=$B$8",
            "=B5*$B$6/12",
            "=E2-F2",
            "=B5-G2",
        ],
        [
            "Down payment",
            "20%",
            "",
            "2",
            "=$B$8",
            "=H2*$B$6/12",
            "=E3-F3",
            "=H2-G3",
        ],
        ["Cash needed", "=B2*B3", "", "", "", "", "", ""],
        ["Amount borrowed", "=B2-B4", "", "", "", "", "", ""],
        ["Interest rate", "6.25%", "", "", "", "", "", ""],
        ["Years", "30", "", "", "", "", "", ""],
        [
            "Monthly payment",
            "=-PMT(B6/12,B7*12,B5)",
            "",
            "",
            "",
            "",
            "",
            "",
        ],
        ["Total interest", "=B8*B7*12-B5", "", "", "", "", "", ""],
    ]
    .iter()
    .map(|r| r.iter().map(|s| s.to_string()).collect())
    .collect();
    for row in &mut rows[3..] {
        row.truncate(2);
    }
    let rows: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| r.iter().map(String::as_str).collect())
        .collect();
    let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
    let mut s = build(
        &rows,
        &[140.0, 112.0, 36.0, 68.0, 100.0, 100.0, 100.0, 116.0],
    );
    for row in [1, 3, 4, 7, 8] {
        s.restyle(area(1, row, 1, row), |st| st.format = Format::Currency);
    }
    s.fill(area(3, 1, 3, 2), area(3, 1, 3, 24));
    s.fill(area(4, 2, 7, 2), area(4, 2, 7, 24));
    let bold = |st: &mut Style| {
        st.bold = true;
        st.fill = Some(Tint::Gray);
    };
    s.restyle(area(0, 0, 1, 0), bold);
    s.restyle(area(3, 0, 7, 0), bold);
    s.restyle(area(3, 0, 7, 0), |st| st.align = Some(HAlign::Right));
    s.restyle(area(0, 7, 1, 7), |st| {
        st.bold = true;
        st.fill = Some(Tint::Green);
    });
    for cell in [area(1, 1, 1, 2), area(1, 5, 1, 6)] {
        s.restyle(cell, |st| st.color = Some(Tint::Blue));
    }
    s
}

fn books() -> Sheet {
    let mut s = build(
        &[
            &["Title", "Author", "Pages", "Status", "Rating"],
            &[
                "The Timeless Way of Building",
                "Christopher Alexander",
                "552",
                "Reading",
            ],
            &["Project Hail Mary", "Andy Weir", "476", "Done", "5"],
            &["Thinking in Systems", "Donella Meadows", "240", "Done", "4"],
            &[
                "The Left Hand of Darkness",
                "Ursula K. Le Guin",
                "304",
                "Next",
            ],
            &[
                "Shop Class as Soulcraft",
                "Matthew B. Crawford",
                "246",
                "Next",
            ],
            &["Piranesi", "Susanna Clarke", "272", "Done", "5"],
            &["", "", "", "", ""],
            &["Pages read", "=SUMIF(D2:D7,\"Done\",C2:C7)"],
            &["Average rating", "=ROUND(AVERAGE(E2:E7),1)"],
        ],
        &[212.0, 176.0, 72.0, 92.0, 72.0],
    );
    head(&mut s, 5);
    s.restyle(area(2, 0, 2, 0), |st| st.align = Some(HAlign::Right));
    s.restyle(area(4, 0, 4, 0), |st| st.align = Some(HAlign::Right));
    for (row, tint) in [
        (1, Tint::Blue),
        (2, Tint::Green),
        (3, Tint::Green),
        (4, Tint::Purple),
        (5, Tint::Purple),
        (6, Tint::Green),
    ] {
        s.restyle(area(3, row, 3, row), |st| st.fill = Some(tint));
    }
    s.restyle(area(1, 8, 1, 9), |st| st.align = Some(HAlign::Left));
    s
}
