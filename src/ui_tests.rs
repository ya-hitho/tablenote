//! The app as a person uses it: real keys and pointer events against a window with no screen.

use std::path::PathBuf;

use rune::prefs::Prefs;
use rune::{Env, GesturePhase, Key, KeyEvent, Mods, Runtime, WheelEvent};

use crate::app::App;
use crate::engine::{Format, Pos, Rect};
use crate::money::Money;
use crate::store::{self, Doc};
use crate::theme::ThemeMode;

fn money(n: f64) -> String {
    crate::money::Money::system().format(n, 2)
}

struct Window {
    rt: Runtime<App>,
    clipboard: rune::clipboard::MemoryClipboard,
}

fn pos(name: &str) -> Pos {
    let split = name.find(|c: char| c.is_ascii_digit()).unwrap();
    let col = name[..split]
        .bytes()
        .fold(0, |n, b| n * 26 + u32::from(b - b'A') + 1)
        - 1;
    Pos::new(col, name[split..].parse::<u32>().unwrap() - 1)
}

impl Window {
    fn open() -> Self {
        let app = crate::build(|| App::with(Prefs::memory()));
        let mut rt = app.headless_runtime((1180.0, 760.0), Env::new(false, 2.0));
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        let mut w = Self { rt, clipboard };
        w.frames(3);
        w
    }

    /// A window on a new, empty table.
    fn blank() -> Self {
        let mut w = Self::open();
        w.click("new");
        w
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn click(&mut self, key: &str) {
        self.rt.click(key);
        self.frames(2);
    }

    /// The middle of a cell in the window, whether or not it holds anything.
    fn at(&self, name: &str) -> (f32, f32) {
        crate::grid::cell_center(&self.rt.state, pos(name))
    }

    fn click_cell(&mut self, name: &str) {
        self.drag(self.at(name), self.at(name));
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.rt.pointer_move(from.0, from.1);
        self.rt.pointer_down(from.0, from.1);
        self.frames(1);
        if from != to {
            for i in 1..=4 {
                let t = i as f32 / 4.0;
                self.rt
                    .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                self.frames(1);
            }
        }
        self.rt.pointer_up(to.0, to.1);
        // Long enough that the next press isn't a double click.
        self.frames(40);
    }

    /// A trackpad scroll over an element: fingers land, move by each step, and lift, then the
    /// system coasts. Browsers send only the movement.
    fn trackpad(&mut self, key: &str, steps: &[(f32, f32)], phases: bool) {
        let (x, y) = self.rt.find(key).unwrap();
        self.rt.pointer_move(x, y);
        let send = |w: &mut Self, dx, dy, phase, momentum| {
            let mut ev = WheelEvent::new(dx, dy);
            ev = ev.phase(phase).momentum(momentum).precise(true);
            (ev.x, ev.y) = (x, y);
            w.rt.wheel_event(ev);
            w.frames(1);
        };
        if phases {
            send(self, 0.0, 0.0, GesturePhase::Began, false);
        }
        for (dx, dy) in steps {
            send(self, *dx, *dy, GesturePhase::Moved, false);
        }
        if phases {
            send(self, 0.0, 0.0, GesturePhase::Ended, false);
            let (dx, dy) = *steps.last().unwrap();
            send(self, 0.0, 0.0, GesturePhase::Began, true);
            send(self, dx, dy, GesturePhase::Moved, true);
            send(self, 0.0, 0.0, GesturePhase::Ended, true);
        }
        self.frames(40);
    }

    fn press(&mut self, key: Key, mods: Mods) {
        let mut event = KeyEvent::from(key);
        event.mods = mods;
        self.rt.key(event);
        self.frames(1);
    }

    fn cmd(&mut self, c: char) {
        self.press(Key::Command(c), Mods::CMD);
    }

    /// Types text a character at a time; `\n` is Return and `\t` is Tab.
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => self.press(Key::Enter, Mods::NONE),
                '\t' => self.press(Key::Tab, Mods::NONE),
                _ => self.press(Key::Text(c.to_string()), Mods::NONE),
            }
        }
    }

    /// A call from a local agent.
    #[cfg(unix)]
    fn agent(&mut self, tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let mut reply = Err("not run".into());
        self.rt
            .update(|app, tx| reply = crate::agent::call(app, tool, args, tx));
        self.frames(1);
        reply
    }

    fn input(&self, name: &str) -> &str {
        self.rt.state.sheet().input(pos(name))
    }

    fn shown(&self, name: &str) -> String {
        self.rt.state.calc.display(self.rt.state.sheet(), pos(name))
    }

    fn selected(&self) -> String {
        self.rt.state.sel().rect().to_string()
    }
}

#[test]
fn a_table_fills_in_from_the_keyboard_alone() {
    let mut w = Window::blank();
    w.keys("Item\tCost\nTea\t$4.50\nCake\t$6\nTotal\t=sum(b2:b3\n");
    assert_eq!(w.input("B4"), "=SUM(B2:B3)");
    assert_eq!(w.shown("B4"), money(10.5));
    // Return went back to the column the row began in.
    assert_eq!(w.selected(), "A5");
}

#[test]
fn return_completes_the_usual_function_first() {
    for (typed, name) in [("=su", "SUM"), ("=co", "COUNT"), ("=sub", "SUBSTITUTE")] {
        let mut w = Window::blank();
        w.keys(typed);
        w.keys("\n");
        assert_eq!(w.rt.state.input.text, format!("={name}("));
    }
}

#[test]
fn pressing_cells_while_writing_a_formula_names_them() {
    let mut w = Window::blank();
    w.keys("2\n3\n4\n=sum(");
    w.drag(w.at("A1"), w.at("A3"));
    w.keys(")*");
    w.click_cell("A2");
    // Another press replaces the reference just written.
    w.click_cell("A3");
    w.keys("\n");
    assert_eq!(
        (w.input("A4"), w.shown("A4").as_str()),
        ("=SUM(A1:A3)*A3", "36")
    );
    // With no formula waiting for a cell, a press finishes the entry and selects.
    w.keys("5");
    w.click_cell("C2");
    assert_eq!((w.input("A5"), w.selected().as_str()), ("5", "C2"));
}

#[test]
fn escape_and_undo_give_back_what_was_there() {
    let mut w = Window::blank();
    w.keys("one\n");
    w.click_cell("A1");
    w.keys("two");
    w.press(Key::Escape, Mods::NONE);
    assert!(w.rt.find("table-budget").is_some());
    assert_eq!(w.input("A1"), "one");
    w.keys("two\n");
    w.cmd('z');
    assert_eq!(w.input("A1"), "one");
    w.press(
        Key::Command('z'),
        Mods {
            shift: true,
            ..Mods::CMD
        },
    );
    assert_eq!(w.input("A1"), "two");
}

#[test]
fn a_copied_formula_follows_its_new_place_and_a_cut_one_does_not() {
    let mut w = Window::blank();
    w.keys("1\t10\t=A1+$B$1\n2\n");
    w.click_cell("C1");
    w.cmd('c');
    w.click_cell("C2");
    w.cmd('v');
    w.frames(2);
    assert_eq!((w.input("C2"), w.shown("C2").as_str()), ("=A2+$B$1", "12"));
    w.cmd('x');
    w.click_cell("E5");
    w.cmd('v');
    w.frames(2);
    assert_eq!((w.input("C2"), w.input("E5")), ("", "=A2+$B$1"));
}

#[test]
fn copy_values_copies_raw_unformatted_results_and_respects_selection() {
    let mut w = Window::blank();
    w.keys("Item\tAmount\tShare\nTea\t$4.50\t25%\nTotal\t=SUM(B2:B2)\t=B2*2\n");
    w.drag(w.at("B2"), w.at("C3"));
    let (x, y) = w.at("B2");
    w.rt.pointer_move(x, y);
    w.rt.secondary_down(x, y);
    w.rt.secondary_up(x, y);
    w.frames(2);
    if rune::popup_menu_supported() {
        w.rt.resolve_popup(Some("copy-values")).unwrap();
    } else {
        w.click("menu-item-copy-values");
    }
    w.frames(2);
    assert_eq!(
        w.clipboard.text().as_deref().map(String::as_str),
        Some("4.5\t0.25\n4.5\t9")
    );
    assert!(w.rt.state.clip.is_none());

    w.click_cell("B3");
    w.press(
        Key::Command('c'),
        Mods { shift: true, ..Mods::CMD },
    );
    w.frames(2);
    assert_eq!(
        w.clipboard.text().as_deref().map(String::as_str),
        Some("4.5")
    );
    assert!(w.rt.state.clip.is_none());
}

#[test]
fn rows_from_another_app_paste_as_cells() {
    let mut w = Window::blank();
    w.click_cell("B2");
    w.rt.paste("Name\tPaid\r\nSam\t$12\r\n");
    w.frames(2);
    assert_eq!(
        (
            w.input("B2"),
            w.input("C2"),
            w.input("B3"),
            w.shown("C3").as_str()
        ),
        ("Name", "Paid", "Sam", money(12.0).as_str())
    );
    assert_eq!(w.selected(), "B2:C3");
}

#[test]
fn dragging_the_fill_handle_continues_a_series() {
    let mut w = Window::blank();
    w.keys("10\n20\n");
    w.drag(w.at("A1"), w.at("A2"));
    let handle = w.rt.find("fill-handle").unwrap();
    w.drag(handle, w.at("A5"));
    assert_eq!(
        (w.shown("A3"), w.shown("A5"), w.shown("A6")),
        ("30".into(), "50".into(), String::new())
    );
    assert_eq!(w.selected(), "A1:A5");
    w.cmd('z');
    assert_eq!((w.input("A2"), w.input("A3")), ("20", ""));
}

#[test]
fn the_fill_handle_on_a_kept_header_row_drags_from_below_the_header() {
    let mut w = Window::blank();
    let days = crate::engine::date::weekday_names(false);
    w.keys(&format!("{}\n", days[0]));
    w.rt.update(|app, tx| {
        app.command("header", tx);
    });
    w.frames(2);
    w.click_cell("A1");
    // The lower part of the dot, which hangs below the header over row 2.
    let (x, y) = w.rt.find("fill-handle").unwrap();
    w.drag((x, y + 4.0), w.at("A3"));
    assert_eq!(
        (w.shown("A2"), w.shown("A3")),
        (days[1].to_string(), days[2].to_string())
    );
}

#[test]
fn wrapping_text_grows_the_row_and_changing_the_width_refits_it() {
    let mut w = Window::blank();
    w.keys("one two three four five six seven eight nine ten\n");
    w.click_cell("A1");
    w.rt.update(|app, _| app.doc_mut().sheet.set_width(0, 64.0));
    w.frames(2);
    let row_gap = |w: &Window| w.at("A2").1 - w.at("A1").1;
    let before = row_gap(&w);
    assert!((before - 26.0).abs() < 0.01, "{before}");
    w.click("wrap");
    assert!(w.rt.state.sheet().style(pos("A1")).wrap);
    let narrow = row_gap(&w);
    assert!(narrow > before + 20.0, "{narrow}");
    w.rt.update(|app, _| app.doc_mut().sheet.set_width(0, 320.0));
    w.frames(2);
    let wide = row_gap(&w);
    assert!(wide < narrow && wide >= 26.0, "{wide}");
    w.click("wrap");
    w.rt.update(|app, _| app.doc_mut().sheet.set_width(0, 64.0));
    w.frames(2);
    assert!(!w.rt.state.sheet().style(pos("A1")).wrap);
    assert!((row_gap(&w) - 26.0).abs() < 0.01);
}

#[test]
fn bold_gridlines_toggle_saves_with_the_table_and_undoes() {
    let mut w = Window::blank();
    w.keys("Item\tCost\n");
    assert!(!w.rt.state.sheet().bold_grid);
    w.click("gridlines");
    assert!(w.rt.state.sheet().bold_grid);
    let saved = store::Saved::of(w.rt.state.doc()).json();
    assert!(saved.contains(r#""bold_grid":true"#), "{saved}");
    let back = store::Saved::parse(&saved).unwrap().sheet();
    assert!(back.bold_grid);

    w.click("gridlines");
    assert!(!w.rt.state.sheet().bold_grid);
    let saved = store::Saved::of(w.rt.state.doc()).json();
    assert!(!saved.contains("bold_grid"), "{saved}");
    w.cmd('z');
    assert!(w.rt.state.sheet().bold_grid);
}

#[test]
fn bold_and_unbold_gridlines_for_selected_cells_from_the_context_menu() {
    let mut w = Window::blank();
    w.keys("A\tB\tC\n1\t2\t3\n");
    w.drag(w.at("A1"), w.at("B2"));
    let open = |w: &mut Window, id: &str| {
        let (x, y) = w.at("A1");
        w.rt.pointer_move(x, y);
        w.rt.secondary_down(x, y);
        w.rt.secondary_up(x, y);
        w.frames(2);
        if rune::popup_menu_supported() {
            w.rt.resolve_popup(Some(id)).unwrap();
        } else {
            w.click(&format!("menu-item-{id}"));
        }
        w.frames(2);
    };
    let bold = |w: &Window, name: &str| w.rt.state.sheet().style(pos(name)).bold_grid;
    open(&mut w, "bold-grid");
    assert!(["A1", "A2", "B1", "B2"].iter().all(|p| bold(&w, p)));
    assert!(!bold(&w, "C1"));
    let saved = store::Saved::of(w.rt.state.doc()).json();
    let back = store::Saved::parse(&saved).unwrap().sheet();
    assert!(["A1", "A2", "B1", "B2"].iter().all(|p| back.style(pos(p)).bold_grid));
    assert!(!back.style(pos("C1")).bold_grid);

    w.drag(w.at("A1"), w.at("B1"));
    open(&mut w, "unbold-grid");
    assert!(!bold(&w, "A1") && !bold(&w, "B1"));
    assert!(bold(&w, "A2") && bold(&w, "B2"));

    // The table-wide toolbar toggle remains independent of cell borders.
    assert!(!w.rt.state.sheet().bold_grid);
    w.click("gridlines");
    assert!(w.rt.state.sheet().bold_grid);
    assert!(bold(&w, "A2"));
}

#[test]
fn merging_cells_keeps_the_corner_and_selects_the_whole_area() {
    let mut w = Window::blank();
    w.keys("A\tB\tC\n1\t2\t3\n");
    w.drag(w.at("A1"), w.at("B2"));
    assert_eq!(w.selected(), "A1:B2");
    w.click("merge");
    let area = Rect::new(pos("A1"), pos("B2"));
    assert_eq!(w.rt.state.sheet().merges().values().next().copied(), Some(area));
    assert_eq!(w.input("A1"), "A");
    assert_eq!((w.input("B1"), w.input("A2"), w.input("B2")), ("", "", ""));
    assert_eq!(w.selected(), "A1:B2");
    w.click_cell("C3");
    w.click_cell("B2");
    assert_eq!(w.selected(), "A1:B2");
    w.click("merge");
    assert!(w.rt.state.sheet().merges().is_empty());
    assert_eq!((w.input("A1"), w.input("B1"), w.input("A2"), w.input("B2")), ("A", "", "", ""));
    w.cmd('z');
    assert_eq!(w.rt.state.sheet().merges().len(), 1);
    w.cmd('z');
    assert!(w.rt.state.sheet().merges().is_empty());
    assert_eq!((w.input("A1"), w.input("B1"), w.input("A2"), w.input("B2")), ("A", "B", "1", "2"));
}

#[test]
fn a_merged_area_is_saved_with_its_wrap_style() {
    let mut w = Window::blank();
    w.keys("long wrapped text here\tB\n");
    w.click_cell("A1");
    w.click("wrap");
    w.drag(w.at("A1"), w.at("B1"));
    w.click("merge");
    let saved = w.rt.state.doc();
    let back = store::Saved::parse(&store::Saved::of(saved).json())
        .unwrap()
        .sheet();
    assert_eq!(back.merges().values().next().copied(), Some(Rect::new(pos("A1"), pos("B1"))));
    assert!(back.style(pos("A1")).wrap);
    assert_eq!(back.input(pos("A1")), "long wrapped text here");
}

#[test]
fn a_column_drags_wider_and_undoes_in_one_step() {
    let mut w = Window::blank();
    let before = w.rt.state.sheet().width(0);
    let (x, y) = w.rt.find("resize-0").unwrap();
    w.drag((x, y), (x + 60.0, y));
    assert_eq!(w.rt.state.sheet().width(0), before + 60.0);
    w.cmd('z');
    assert_eq!(w.rt.state.sheet().width(0), before);
}

#[test]
fn dragging_a_selected_column_resizes_all_selected_columns() {
    let mut w = Window::blank();
    w.rt.update(|app, _| {
        let s = &mut app.doc_mut().sheet;
        s.set_width(0, 80.0);
        s.set_width(1, 120.0);
        s.set_width(2, 100.0);
    });
    w.frames(1);
    let a = w.rt.find("col-0").unwrap();
    let c = w.rt.find("col-2").unwrap();
    w.drag(a, c);
    let (x, y) = w.rt.find("resize-1").unwrap();
    w.drag((x, y), (x + 30.0, y));
    let widths = |w: &Window| [0, 1, 2, 3].map(|c| w.rt.state.sheet().width(c));
    assert_eq!(widths(&w), [150.0, 150.0, 150.0, 104.0]);
    w.cmd('z');
    assert_eq!(widths(&w), [80.0, 120.0, 100.0, 104.0]);
}

#[test]
fn dragging_selected_rows_resizes_all_selected_rows() {
    let mut w = Window::blank();
    w.keys("a\nb\nc\nd\n");
    w.rt.update(|app, _| {
        let s = &mut app.doc_mut().sheet;
        s.set_row_height(0, 30.0);
        s.set_row_height(1, 28.0);
        s.set_row_height(2, 34.0);
    });
    w.frames(1);
    let a = w.rt.find("row-1").unwrap();
    let c = w.rt.find("row-3").unwrap();
    w.drag(a, c);
    let (x, y) = w.rt.find("row-resize-1").unwrap();
    w.drag((x, y), (x, y + 22.0));
    let heights = |w: &Window| [0, 1, 2, 3, 4].map(|r| w.rt.state.sheet().row_height(r));
    assert_eq!(heights(&w), [30.0, 50.0, 50.0, 50.0, 26.0]);
    w.cmd('z');
    assert_eq!(heights(&w), [30.0, 28.0, 34.0, 26.0, 26.0]);
}

#[test]
fn a_selected_block_resizes_its_columns_and_rows_together() {
    let mut w = Window::blank();
    w.keys("A\tB\tC\tD\n1\t2\t3\t4\n5\t6\t7\t8\n9\t10\t11\t12\n");
    w.drag(w.at("A1"), w.at("C3"));
    let (x, y) = w.rt.find("resize-1").unwrap();
    w.drag((x, y), (x + 20.0, y));
    let widths = |w: &Window| [0, 1, 2, 3].map(|c| w.rt.state.sheet().width(c));
    assert_eq!(widths(&w), [124.0, 124.0, 124.0, 104.0]);
    let (x, y) = w.rt.find("row-resize-1").unwrap();
    w.drag((x, y), (x, y + 20.0));
    let heights = |w: &Window| [0, 1, 2, 3].map(|r| w.rt.state.sheet().row_height(r));
    assert_eq!(heights(&w), [46.0, 46.0, 46.0, 26.0]);
    assert_eq!(widths(&w), [124.0, 124.0, 124.0, 104.0]);
    w.cmd('z');
    assert_eq!(heights(&w), [26.0, 26.0, 26.0, 26.0]);
    assert_eq!(widths(&w), [124.0, 124.0, 124.0, 104.0]);
    w.cmd('z');
    assert_eq!(widths(&w), [104.0, 104.0, 104.0, 104.0]);
}

#[test]
fn a_menu_command_and_a_colour_apply_to_the_whole_selection() {
    let mut w = Window::blank();
    w.keys("0.5\n0.25\n");
    w.drag(w.at("A1"), w.at("A2"));
    w.click("format");
    if rune::popup_menu_supported() {
        w.rt.resolve_popup(Some("percent")).unwrap();
    } else {
        w.click("menu-item-percent");
    }
    w.frames(2);
    assert_eq!((w.shown("A1"), w.shown("A2")), ("50%".into(), "25%".into()));
    w.click("fill-color");
    w.click("tint-Green");
    let fill = |n| w.rt.state.sheet().style(pos(n)).fill;
    assert_eq!(
        (fill("A1"), fill("A2"), fill("A3")),
        (
            Some(crate::engine::Tint::Green),
            Some(crate::engine::Tint::Green),
            None
        )
    );
}

#[test]
fn hovering_more_offers_tailwind_colours_that_save_by_name() {
    let mut w = Window::blank();
    w.keys("Sky\n");
    w.click_cell("A1");
    w.click("fill-color");
    assert!(w.rt.find("tint-Sky 400").is_none());
    let (x, y) = w.rt.find("more-colors").unwrap();
    w.rt.pointer_move(x, y);
    w.frames(2);
    w.click("tint-Sky 400");
    assert_eq!(w.rt.state.popover, None);
    let fill = w.rt.state.sheet().style(pos("A1")).fill.unwrap();
    assert_eq!(fill.fixed(), Some(0x00BCFF));

    let saved = store::Saved::of(w.rt.state.doc()).json();
    assert!(saved.contains(r#""fill":"Sky 400""#), "{saved}");
    let back = store::Saved::parse(&saved).unwrap().sheet();
    assert_eq!(back.style(pos("A1")).fill, Some(fill));
}

#[test]
fn only_the_selected_directory_tables_are_listed() {
    let mut w = Window::open();
    let one = PathBuf::from("/tmp/tablenote-ui-one");
    let two = PathBuf::from("/tmp/tablenote-ui-two");
    let empty = PathBuf::from("/tmp/tablenote-ui-empty");
    w.rt.update(|app, tx| {
        app.add_directory(one.clone(), tx);
        app.add_directory(two.clone(), tx);
        // Adding directories keeps the local directory selected.
        assert_eq!(app.link.active, None);
        assert!(app.move_doc_to("trip", Some(one.clone()), tx));
        assert!(app.move_doc_to("budget", Some(two.clone()), tx));
        // The open sample moved with its directory; return to the local default for this check.
        assert!(app.select_directory(None, tx));
    });
    w.frames(3);
    assert_eq!(w.rt.state.link.active, None);
    let label = |w: &Window, key: &str| {
        w.rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
    };
    assert_eq!(label(&w, "dir-heading-local").as_deref(), Some("Local Default"));
    assert!(label(&w, &format!("dir-heading-{}", one.display())).is_none());
    // Local shows only local tables; moved tables are not listed here.
    assert!(w.rt.find("table-books").is_some());
    assert!(w.rt.find("table-trip").is_none());
    assert!(w.rt.find("table-budget").is_none());

    // Copying puts a separate table in the other directory, hidden from the selected one.
    w.click("table-books");
    w.click("more");
    w.rt
        .resolve_popup(Some(&format!("copy:{}", one.display())))
        .unwrap();
    w.frames(2);
    assert_eq!(w.rt.state.docs.len(), 5);
    let copy = w
        .rt
        .state
        .docs
        .iter()
        .find(|d| d.id != "books" && d.dir == Some(one.clone()))
        .unwrap()
        .id
        .clone();
    assert_ne!(copy, "trip");
    assert!(w.rt.find(&format!("table-{copy}")).is_none());

    // Selecting a directory shows only its tables and opens one of them.
    w.click("storage");
    w.click("dir:0");
    w.frames(2);
    assert_eq!(w.rt.state.link.active, Some(one.clone()));
    assert_eq!(
        label(&w, &format!("dir-heading-{}", one.display())).as_deref(),
        Some("tablenote-ui-one")
    );
    assert!(label(&w, "dir-heading-local").is_none());
    assert!(w.rt.find("table-trip").is_some());
    assert!(w.rt.find(&format!("table-{copy}")).is_some());
    assert!(w.rt.find("table-budget").is_none());
    assert!(w.rt.find("table-books").is_none());
    assert_eq!(w.rt.state.doc().dir, Some(one.clone()));

    // Moving the open table to another directory follows it there.
    w.click("table-trip");
    w.click("more");
    w.rt
        .resolve_popup(Some(&format!("move:{}", two.display())))
        .unwrap();
    w.frames(2);
    assert_eq!(w.rt.state.link.active, Some(two.clone()));
    assert_eq!(w.rt.state.doc().id, "trip");
    assert_eq!(w.rt.state.doc().dir, Some(two.clone()));
    assert!(label(&w, &format!("dir-heading-{}", two.display())).is_some());
    assert!(w.rt.find("table-trip").is_some());
    assert!(w.rt.find("table-budget").is_some());
    assert!(w.rt.find(&format!("table-{copy}")).is_none());

    // Back to the local default, which lists only local tables again.
    w.click("storage");
    w.click("dir:local");
    w.frames(2);
    assert_eq!(w.rt.state.link.active, None);
    assert_eq!(w.rt.state.doc().dir, None);
    assert!(w.rt.find("table-books").is_some());
    assert!(w.rt.find("table-trip").is_none());
    assert!(w.rt.find("table-budget").is_none());

    // Selecting an empty directory opens an empty table in it, so no other table shows.
    w.rt.update(|app, tx| app.add_directory(empty.clone(), tx));
    w.click("storage");
    w.click("dir:2");
    w.frames(2);
    assert_eq!(w.rt.state.link.active, Some(empty.clone()));
    let blank = w.rt.state.doc().id.clone();
    assert_eq!(w.rt.state.doc().dir, Some(empty.clone()));
    assert_eq!(w.rt.state.doc().title, "");
    assert!(w.rt.find(&format!("table-{blank}")).is_some());
    assert!(w.rt.find("table-books").is_none());
    assert!(w.rt.find("table-trip").is_none());
    w.frames(40);
    w.rt.update(|app, _| app.save());
    let saved = store::load(&w.rt.state.prefs).unwrap();
    assert_eq!(saved.iter().find(|d| d.id == blank).unwrap().dir, Some(empty.clone()));

    // Deleting the last table in a directory keeps an empty table in that same directory.
    w.rt.update(|app, tx| app.delete_doc(&blank, tx));
    w.frames(2);
    assert_eq!(w.rt.state.link.active, Some(empty.clone()));
    assert_eq!(w.rt.state.doc().dir, Some(empty.clone()));
    assert_ne!(w.rt.state.doc().id, blank);
    assert_eq!(w.rt.state.doc().title, "");
    assert!(w.rt.find(&format!("table-{}", w.rt.state.doc().id)).is_some());
    assert!(w.rt.find("table-books").is_none());

    // A deletion in this directory can still be undone.
    w.cmd('z');
    assert_eq!(w.rt.state.doc().id, blank);
    assert_eq!(w.rt.state.doc().dir, Some(empty));
}

#[cfg(unix)]
#[test]
fn a_press_connects_opencode_and_another_disconnects_it() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let home = std::env::temp_dir().join(format!("tablenote-connect-{}", std::process::id()));
    std::fs::remove_dir_all(&home).ok();
    let config_dir = home.join(".config/opencode");
    std::fs::create_dir_all(&config_dir).unwrap();
    let settings = config_dir.join("opencode.json");
    let kept = home.join("dotfiles.json");
    std::fs::write(
        &kept,
        "{\n  \"$schema\": \"https://opencode.ai/config.json\",\n  \"mcp\": {\n    \"servers\": {\n      \"other\": {\n        \"type\": \"local\",\n        \"command\": [\n          \"/bin/true\"\n        ]\n      }\n    }\n  }\n}",
    )
    .unwrap();
    std::fs::set_permissions(&kept, PermissionsExt::from_mode(0o600)).unwrap();
    symlink(&kept, &settings).unwrap();

    let mut w = Window::open();
    let connect = crate::connect::Connect::with_dir(
        home.clone(),
        config_dir.clone(),
        "/Apps/tablenote".into(),
    );
    w.rt.update(|app, _| app.connect = connect);
    w.rt.update(|app, tx| {
        app.command("agents", tx);
    });
    w.frames(3);
    assert!(w.rt.find("connect-OpenCode").is_some());

    w.click("connect-OpenCode");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&kept).unwrap()).unwrap();
    assert_eq!(
        saved["mcp"]["servers"]["tablenote"],
        serde_json::json!({"type": "local", "command": ["/Apps/tablenote", "mcp"]})
    );
    assert_eq!(saved["mcp"]["servers"]["other"]["command"][0], "/bin/true");
    assert_eq!(saved["$schema"], "https://opencode.ai/config.json");
    assert!(settings.is_symlink());
    assert!(w.rt.state.connect.agents[0].is_connected());
    let mode = std::fs::metadata(&kept).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    w.frames(40);
    w.click("connect-OpenCode");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&kept).unwrap()).unwrap();
    assert!(saved["mcp"]["servers"].get("tablenote").is_none());
    assert_eq!(saved["mcp"]["servers"]["other"]["type"], "local");
    assert!(!w.rt.state.connect.agents[0].is_connected());
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn quitting_does_not_wait_for_remote_directories() {
    use std::time::{Duration, Instant};

    use rune::{QuitReason, QuitResponse};

    // A remote-only setup quits without waiting on the worker or rclone.
    let mut w = Window::open();
    w.rt.update(|app, tx| {
        app.link.stall_worker();
        app.add_directory(PathBuf::from("rclone:slow:Tables"), tx);
    });
    let started = Instant::now();
    assert_eq!(w.rt.request_quit(QuitReason::User), QuitResponse::Quit);
    assert!(
        started.elapsed() < Duration::from_millis(60),
        "remote quit took {:?}",
        started.elapsed()
    );

    // Local folders get one brief bounded flush even when the worker is busy, and the
    // second close hook doesn't wait again.
    let mut w = Window::open();
    w.rt.update(|app, tx| {
        app.link.stall_worker();
        app.add_directory(PathBuf::from("/tmp/tablenote-close-local"), tx);
        app.add_directory(PathBuf::from("rclone:slow:Tables"), tx);
    });
    let started = Instant::now();
    assert_eq!(w.rt.request_quit(QuitReason::User), QuitResponse::Quit);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(100) && elapsed < Duration::from_millis(300),
        "local quit took {elapsed:?}"
    );
}

#[test]
fn footer_directory_label_does_not_overlap_recently_deleted() {
    let mut w = Window::open();
    let long = PathBuf::from("/tmp/Desa Kampung Baru Something Long/Tables");
    w.rt.update(|app, tx| {
        app.add_directory(long.clone(), tx);
        assert!(app.select_directory(Some(long), tx));
    });
    w.frames(2);
    let blank = w.rt.state.doc().id.clone();
    w.rt.update(|app, tx| app.delete_doc(&blank, tx));
    w.frames(2);
    assert!(w.rt.find("recently-deleted").is_some());
    let storage = w.rt.presented("storage").unwrap().0;
    let label = w.rt.presented("storage-label").unwrap().0;
    let deleted = w.rt.presented("recently-deleted").unwrap().0;
    let storage_right = storage[0] + storage[2];
    assert!(
        storage_right <= deleted[0],
        "storage button {storage:?} overlaps recently deleted {deleted:?}"
    );
    assert!(
        label[0] + label[2] <= deleted[0],
        "directory label {label:?} overlaps recently deleted {deleted:?}"
    );
}

#[test]
fn trouble_in_another_folder_is_shown_under_the_selected_place() {
    let mut w = Window::open();
    let other = PathBuf::from("/tmp/Desa Kampung Baru/Tables");
    w.rt.update(|app, tx| {
        app.add_directory(other.clone(), tx);
        let folder = app
            .link
            .folders
            .iter_mut()
            .find(|f| f.path == other)
            .unwrap();
        folder.trouble = Some("Folder not found".into());
        assert_eq!(
            app.storage_trouble().as_deref(),
            Some("Folder not found: Desa Kampung Baru")
        );
    });
    w.frames(2);
    let label = w.rt.presented("storage-label").unwrap().0;
    let trouble = w.rt.presented("storage-trouble").unwrap().0;
    assert!(trouble[2] > 0.0, "warning must not be squeezed out");
    assert!(
        trouble[1] >= label[1] + label[3],
        "warning {trouble:?} sits under the place {label:?}"
    );
}

#[test]
fn hovered_directory_rows_in_the_list_offer_a_remove_button() {
    let mut w = Window::open();
    assert!(w.rt.find("remove-directory").is_none());
    for dir in [
        PathBuf::from("/tmp/tablenote-ui-remove-local"),
        PathBuf::from("rclone:test:Tables"),
    ] {
        w.rt.update(|app, tx| {
            app.add_directory(dir.clone(), tx);
            assert!(app.select_directory(Some(dir.clone()), tx));
        });
        w.frames(2);
        assert!(w.rt.find("storage-panel").is_none());
        w.click("storage");
        assert!(w.rt.find("storage-panel").is_some());
        assert!(w.rt.find("remove-dir:0").is_none());
        let (x, y) = w.rt.find("dir:0").unwrap();
        w.rt.pointer_move(x, y);
        w.frames(2);
        assert!(w.rt.find("remove-dir:0").is_some());
        let (x, y) = w.rt.find("remove-dir:0").unwrap();
        w.rt.pointer_move(x, y);
        w.frames(2);
        assert!(w.rt.find("remove-dir:0").is_some());
        w.click("remove-dir:0");
        assert!(w.rt.find("storage-panel").is_none());
        assert!(w.rt.state.link.folders.is_empty());
        assert_eq!(w.rt.state.link.active, None);
        assert_eq!(w.rt.state.doc().dir, None);
        assert!(w.rt.state.docs.iter().all(|d| d.dir.is_none()));
    }
}

#[test]
fn hovering_add_remote_directory_opens_the_remote_list_to_the_right() {
    let mut w = Window::open();
    w.click("storage");
    if w.rt.find("storage-add-remote").is_none() {
        return;
    }
    let (x, y) = w.rt.find("storage-add-remote").unwrap();
    w.rt.pointer_move(x, y);
    w.frames(2);
    assert!(w.rt.find("storage-remote-panel").is_some());
    let trigger = w.rt.presented("storage-add-remote").unwrap().0;
    let flyout = w.rt.presented("storage-remote-panel").unwrap().0;
    assert!(
        flyout[0] >= trigger[0] + trigger[2] - 1.0,
        "remote list {flyout:?} should be right of {trigger:?}"
    );
    let key = w
        .rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|k| k.starts_with("rclone:"))
        .unwrap();
    let (x, y) = w.rt.find(&key).unwrap();
    w.rt.pointer_move(x, y);
    w.frames(2);
    assert!(w.rt.find("storage-remote-panel").is_some());

    // Moving away closes the remote list but keeps the directory list open.
    w.rt.pointer_move(900.0, 500.0);
    w.frames(2);
    assert!(w.rt.find("storage-remote-panel").is_none());
    assert!(w.rt.find("storage-panel").is_some());

    let (x, y) = w.rt.find("storage-add-remote").unwrap();
    w.rt.pointer_move(x, y);
    w.frames(2);
    assert!(w.rt.find("storage-remote-panel").is_some());
    w.click(&key);
    assert!(w.rt.state.popover.is_none());
    assert!(w.rt.find("storage-panel").is_none());
}

#[test]
fn recently_deleted_follows_the_selected_directory() {
    let mut w = Window::open();
    let trash_count = |w: &Window| -> Option<String> {
        w.rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("recently-deleted-label"))
            .and_then(|e| e.text)
    };
    for id in ["trip", "books"] {
        w.rt.update(|app, tx| app.delete_doc(id, tx));
    }
    w.frames(2);
    assert_eq!(trash_count(&w).as_deref(), Some("2"));

    // A directory with no deleted tables has no Recently Deleted button.
    let one = PathBuf::from("/tmp/tablenote-ui-deleted-dir");
    w.rt.update(|app, tx| {
        app.add_directory(one.clone(), tx);
        assert!(app.select_directory(Some(one.clone()), tx));
    });
    w.frames(2);
    assert_eq!(trash_count(&w), None);
    assert!(w.rt.find("recently-deleted").is_none());

    // Its own deleted table shows there, with its own count.
    let blank = w.rt.state.doc().id.clone();
    w.rt.update(|app, tx| app.delete_doc(&blank, tx));
    w.frames(2);
    assert_eq!(trash_count(&w).as_deref(), Some("1"));
    w.click("recently-deleted");
    assert!(w.rt.state.showing_deleted);
    assert!(w.rt.find(&format!("table-{blank}")).is_some());
    assert!(w.rt.find("table-trip").is_none());

    // Switching back to Local shows its own deleted tables, not the other directory's.
    w.click("storage");
    w.click("dir:local");
    w.frames(2);
    assert!(!w.rt.state.showing_deleted);
    assert_eq!(trash_count(&w).as_deref(), Some("2"));
    assert!(w.rt.find("table-budget").is_some());
    w.click("recently-deleted");
    assert!(w.rt.state.showing_deleted);
    assert!(w.rt.find("table-trip").is_some());
    assert!(w.rt.find("table-books").is_some());
    assert!(w.rt.find(&format!("table-{blank}")).is_none());

    // Restoring the last deleted table in this directory closes the deleted view, even
    // though another directory still has a deleted table.
    w.rt.update(|app, tx| app.restore("trip", tx));
    w.frames(2);
    assert!(w.rt.state.showing_deleted);
    assert_eq!(trash_count(&w).as_deref(), Some("1"));
    w.rt.update(|app, tx| app.restore("books", tx));
    w.frames(2);
    assert!(!w.rt.state.showing_deleted);
    assert!(w.rt.find("recently-deleted").is_none());
    assert!(w.rt.find("table-budget").is_some());

    // The other directory still has its own trash button and deleted table.
    w.click("storage");
    w.click("dir:0");
    w.frames(2);
    assert_eq!(trash_count(&w).as_deref(), Some("1"));
    w.click("recently-deleted");
    assert!(w.rt.find(&format!("table-{blank}")).is_some());
    w.rt.update(|app, tx| app.purge(&blank, tx));
    w.frames(2);
    assert!(!w.rt.state.showing_deleted);
    assert!(w.rt.find("recently-deleted").is_none());
}

#[test]
fn pinned_tables_come_first_in_their_directory() {
    let mut w = Window::open();
    assert!(w.rt.find("pinned-heading").is_none());
    w.click("table-books");
    w.click("more");
    w.rt.resolve_popup(Some("pin")).unwrap();
    w.frames(2);
    assert!(w.rt.state.doc().pinned);
    assert_eq!(w.rt.state.listed().next().unwrap().id, "books");
    assert!(w.rt.find("pinned-heading").is_some());

    w.click("table-trip");
    w.click("more");
    w.rt.resolve_popup(Some("pin")).unwrap();
    w.frames(2);
    let listed: Vec<(&str, bool)> =
        w.rt.state.listed().map(|d| (d.id.as_str(), d.pinned)).collect();
    assert_eq!(listed.len(), 4);
    assert!(listed[0].1 && listed[1].1);
    assert!(!listed[2].1 && !listed[3].1);
    assert!(w.rt.find("tables-heading").is_some());
    let saved = store::load(&w.rt.state.prefs).unwrap();
    assert!(saved.iter().find(|d| d.id == "trip").unwrap().pinned);
    assert!(saved.iter().find(|d| d.id == "books").unwrap().pinned);

    // Pinned state belongs to the directory: another directory starts with none pinned.
    let one = PathBuf::from("/tmp/tablenote-ui-pin-dir");
    w.rt.update(|app, tx| {
        app.add_directory(one.clone(), tx);
        assert!(app.move_doc_to("budget", Some(one.clone()), tx));
        assert!(app.select_directory(Some(one.clone()), tx));
    });
    w.frames(2);
    assert!(w.rt.find("pinned-heading").is_none());
    assert!(w.rt.find("table-budget").is_some());
    assert!(w.rt.find("table-trip").is_none());

    // Returning to the local directory restores its pinned tables first.
    w.click("storage");
    w.click("dir:local");
    w.frames(2);
    assert!(w.rt.find("pinned-heading").is_some());
    assert!(w.rt.find("table-trip").is_some());
    assert!(w.rt.find("table-budget").is_none());

    // Unpinning via the menu moves tables back below the pinned section.
    w.click("table-books");
    w.click("more");
    w.rt.resolve_popup(Some("pin")).unwrap();
    w.frames(2);
    assert!(!w.rt.state.docs.iter().find(|d| d.id == "books").unwrap().pinned);
    assert!(w.rt.state.listed().next().unwrap().id == "trip");
    assert!(w.rt.find("pinned-heading").is_some());
    w.click("table-trip");
    w.click("more");
    w.rt.resolve_popup(Some("pin")).unwrap();
    w.frames(2);
    assert!(w.rt.find("pinned-heading").is_none());
    assert!(w.rt.find("tables-heading").is_none());
}

#[test]
fn selected_columns_sort_by_any_one_of_them() {
    let mut w = Window::blank();
    let rows = "Item\tCost\tTwice\tNote\n\
                Tent\t45\t=B2*2\tn1\n\
                Stove\t300\t=B3*2\tn2\n\
                Lamp\t120\t=B4*2\tn3\n\
                Total\t=SUM(B2:B4)\t\t";
    w.rt.update(|app, tx| {
        app.paste(rows, tx);
        app.command("header", tx);
    });
    let column = |w: &Window, c: &str| {
        (1..=5)
            .map(|r| w.shown(&format!("{c}{r}")))
            .collect::<Vec<_>>()
    };
    let sort = |w: &mut Window, id: &str| {
        w.click("more");
        w.rt.resolve_popup(Some(id)).unwrap();
        w.frames(2);
    };
    // Whole columns, starting the drag in A.
    let (a, c) = (w.rt.find("col-0").unwrap(), w.rt.find("col-2").unwrap());
    w.drag(a, c);
    sort(&mut w, "sort-down:1");
    assert_eq!(column(&w, "A"), ["Item", "Stove", "Lamp", "Tent", "Total"]);
    assert_eq!(column(&w, "B"), ["Cost", "300", "120", "45", "465"]);
    assert_eq!(column(&w, "C")[1..4], ["600", "240", "90"]);
    // What isn't selected stays.
    assert_eq!(column(&w, "D")[1..4], ["n1", "n2", "n3"]);

    w.drag(w.at("A2"), w.at("C4"));
    sort(&mut w, "sort-up:1");
    assert_eq!(column(&w, "A")[1..4], ["Tent", "Lamp", "Stove"]);
    w.cmd('z');
    assert_eq!(column(&w, "A")[1..4], ["Stove", "Lamp", "Tent"]);
}

#[test]
fn dragging_to_the_grid_edge_keeps_scrolling_and_extending_the_selection() {
    let mut w = Window::blank();
    let start = w.at("A1");
    w.rt.pointer_move(start.0, start.1);
    w.rt.pointer_down(start.0, start.1);
    w.frames(1);
    let [vx, vy, vw, vh] = w.rt.state.viewport;
    let edge = (vx + vw - 1.0, vy + vh - 1.0);
    w.rt.pointer_move(edge.0, edge.1);
    w.frames(2);
    let first = (
        w.rt.state.sel().far,
        w.rt.state.scroll.get(),
    );
    w.frames(12);
    let far = w.rt.state.sel().far;
    let scroll = w.rt.state.scroll.get();
    assert!(
        far.col > first.0.col && far.row > first.0.row,
        "selection stayed at {far}, first {first:?}"
    );
    assert!(
        scroll[0] > first.1[0] && scroll[1] > first.1[1],
        "scroll stayed at {scroll:?}, first {:?}",
        first.1
    );
    w.rt.pointer_up(edge.0, edge.1);
    w.frames(1);
}

#[test]
fn holding_a_drag_just_inside_the_edge_does_not_keep_scrolling() {
    let mut w = Window::blank();
    let start = w.at("A1");
    let [_, vy, _, vh] = w.rt.state.viewport;
    let near = (start.0, vy + vh - 12.0);
    w.rt.pointer_move(start.0, start.1);
    w.rt.pointer_down(start.0, start.1);
    w.frames(1);
    w.rt.pointer_move(near.0, near.1);
    w.frames(5);
    let far = w.rt.state.sel().far;
    let scroll = w.rt.state.scroll.get();
    w.frames(60);
    assert_eq!(w.rt.state.sel().far, far, "selection kept growing at the edge");
    assert_eq!(w.rt.state.scroll.get(), scroll, "grid kept scrolling at the edge");
    w.rt.pointer_up(near.0, near.1);
    w.frames(1);
}

#[test]
fn shift_right_from_a_selected_column_keeps_the_view_in_place() {
    let mut w = Window::blank();
    w.click("col-0");
    let rows = w.rt.state.sheet().rows();
    assert_eq!(
        (w.rt.state.sel().active, w.rt.state.sel().far),
        (Pos::new(0, 0), Pos::new(0, rows - 1))
    );
    let before = w.rt.state.scroll.get();
    w.press(Key::Right, Mods { shift: true, ..Mods::NONE });
    assert_eq!(w.rt.state.sel().far, Pos::new(1, rows - 1));
    assert_eq!(w.rt.state.scroll.get()[1], before[1], "view jumped to the bottom row");
    // Down at the last row changes nothing, so the view stays too.
    w.press(Key::Down, Mods { shift: true, ..Mods::NONE });
    assert_eq!(w.rt.state.sel().far, Pos::new(1, rows - 1));
    assert_eq!(w.rt.state.scroll.get()[1], before[1]);
}

#[test]
fn shift_arrows_scroll_to_keep_the_far_selection_edge_in_view() {
    let mut w = Window::blank();
    for _ in 0..40 {
        w.press(Key::Down, Mods { shift: true, ..Mods::NONE });
    }
    w.frames(2);
    let far = w.rt.state.sel().far;
    assert_eq!(far, Pos::new(0, 40));
    assert!(w.rt.state.scroll.get()[1] > 0.0);
    let (_, y) = crate::grid::cell_center(&w.rt.state, far);
    let [_, vy, _, h] = w.rt.state.viewport;
    assert!(
        y > vy + 24.0 && y < vy + h,
        "far row at {y} outside {vy}..{}",
        vy + h
    );

    for _ in 0..20 {
        w.press(Key::Right, Mods { shift: true, ..Mods::NONE });
    }
    w.frames(2);
    let far = w.rt.state.sel().far;
    assert_eq!(far.col, 20);
    assert!(w.rt.state.scroll.get()[0] > 0.0);
    let (x, y) = crate::grid::cell_center(&w.rt.state, far);
    let [vx, _, vw, vh] = w.rt.state.viewport;
    assert!(
        x > vx && x < vx + vw && y > vy + 24.0 && y < vy + vh,
        "far cell at ({x}, {y}) outside {vx}..{} x {vy}..{}",
        vx + vw,
        vy + vh
    );
}

#[test]
fn arrow_keys_keep_cells_out_from_under_frozen_columns() {
    let mut w = Window::blank();
    w.click_cell("A1");
    w.rt.update(|app, tx| app.change(tx, |s| s.set_freeze(0, 1)));
    w.frames(2);
    for _ in 0..30 {
        w.press(Key::Right, Mods::NONE);
    }
    assert!(w.rt.state.scroll.get()[0] > 0.0);
    let frozen_w = w.rt.state.sheet().width(0);
    for _ in 0..30 {
        w.press(Key::Left, Mods::NONE);
        let p = w.rt.state.sel().active;
        if p.col >= 1 {
            let (x, _) = crate::grid::cell_center(&w.rt.state, p);
            let [vx, ..] = w.rt.state.viewport;
            let left = vx + crate::grid::GUTTER + frozen_w;
            assert!(x > left, "cell {p} at {x} is under frozen columns ending at {left}");
        }
    }
}

#[test]
fn a_far_cell_is_scrolled_to_and_drawn() {
    let mut w = Window::blank();
    for _ in 0..3 {
        w.press(Key::Down, Mods::CMD);
    }
    w.keys("end");
    w.press(Key::Tab, Mods::NONE);
    w.frames(3);
    let name = Pos::new(0, w.rt.state.sel().active.row).to_string();
    assert_eq!(w.input(&name), "end");
    let (_, y) = w.rt.find(&name).expect("the cell is on screen");
    assert!((100.0..760.0).contains(&y), "drawn at {y}");
    // The wheel brings the top back.
    let (x, y) = (700.0, 400.0);
    w.rt.pointer_move(x, y);
    for _ in 0..40 {
        w.rt.wheel(x, y, 2000.0);
        w.frames(1);
    }
    w.frames(60);
    w.click_cell("B2");
    assert_eq!(w.selected(), "B2");
}

#[test]
fn switching_tables_keeps_an_unfinished_entry_and_its_undo() {
    let mut w = Window::blank();
    w.keys("draft");
    w.click("table-budget");
    assert_eq!(w.rt.state.doc().title, "Monthly Budget");
    let id = w.rt.state.docs[0].id.clone();
    w.click(&format!("table-{id}"));
    assert_eq!(w.input("A1"), "draft");
    w.cmd('z');
    assert_eq!(w.input("A1"), "");
}

#[test]
fn renaming_updates_the_list_and_search_finds_it_by_its_cells() {
    let mut w = Window::blank();
    w.keys("quokka\n");
    w.click("title");
    w.keys("Zoo\n");
    assert_eq!(w.rt.state.docs[0].title, "Zoo");
    w.click("search");
    w.keys("quok");
    let found: Vec<&str> = w.rt.state.listed().map(|d| d.title.as_str()).collect();
    assert_eq!(found, ["Zoo"]);
}

#[test]
fn clicking_the_name_selects_it_and_a_second_click_places_the_caret() {
    let mut w = Window::open();
    assert_eq!(w.rt.state.doc().title, "Monthly Budget");
    w.click("title");
    w.keys("Trip");
    assert_eq!(w.rt.state.title.text, "Trip");
    // Inside the name already being edited, a click puts the caret among its letters.
    w.click("title");
    w.keys("s\n");
    let title = &w.rt.state.doc().title;
    assert_eq!((title.len(), title.replacen('s', "", 1).as_str()), (5, "Trip"));
}

#[test]
fn a_long_name_gives_way_to_the_tools_in_a_narrow_window() {
    let mut w = Window::open();
    w.click("title");
    w.keys("Kryptea Program and the Twelve Week Strength Plan\n");
    w.rt.set_viewport((1000.0, 760.0), 2.0);
    w.frames(3);
    let rect = |key: &str| {
        let els = w.rt.elements();
        els.into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect
    };
    let (name, format) = (rect("title"), rect("format"));
    assert!(name[0] + name[2] < format[0], "{name:?} runs under {format:?}");
}

#[test]
fn the_list_previews_what_formulas_in_the_first_column_show() {
    let mut w = Window::blank();
    w.keys("=C1\t\tBench press\n");
    let id = w.rt.state.docs[0].id.clone();
    let label = |w: &Window| {
        w.rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(&format!("table-{id}")))
            .and_then(|e| e.label)
            .unwrap()
    };
    assert_eq!(label(&w), "Untitled, Bench press");
    // Off screen, the table has no results of its own until it's opened.
    w.click("table-budget");
    assert_eq!(label(&w), "Untitled, Bench press");
}

#[test]
fn a_row_drags_taller_and_undoes_in_one_step() {
    let mut w = Window::blank();
    w.keys("A\tB\none\ttwo\n");
    let before = w.rt.state.sheet().row_height(0);
    let below = crate::grid::cell_center(&w.rt.state, pos("A2"));
    let (x, y) = w.rt.find("row-resize-0").unwrap();
    w.drag((x, y), (x, y + 40.0));
    assert_eq!(w.rt.state.sheet().row_height(0), before + 40.0);
    let moved = crate::grid::cell_center(&w.rt.state, pos("A2"));
    assert_eq!(moved.1 - below.1, 40.0);
    w.cmd('z');
    assert_eq!(w.rt.state.sheet().row_height(0), before);

    // On a zoomed sheet the drag follows the pointer, so the stored height changes less.
    w.rt.update(|app, tx| app.set_zoom(200, tx));
    w.frames(1);
    let before = w.rt.state.sheet().row_height(1);
    let (x, y) = w.rt.find("row-resize-1").unwrap();
    w.drag((x, y), (x, y + 20.0));
    assert_eq!(w.rt.state.sheet().row_height(1), before + 10.0);
}

#[test]
fn the_kept_header_row_resizes_from_its_corner_handle() {
    let mut w = Window::open();
    let before = w.rt.state.sheet().row_height(0);
    let (x, y) = w.rt.find("row-resize-0").unwrap();
    w.drag((x, y), (x, y + 20.0));
    assert_eq!(w.rt.state.sheet().row_height(0), before + 20.0);
    let moved = crate::grid::cell_center(&w.rt.state, pos("A2"));
    let expected = w.rt.state.viewport[1] + 24.0 + before + 20.0 + w.rt.state.sheet().row_height(1) / 2.0;
    assert!((moved.1 - expected).abs() < 0.01);
}

#[test]
fn fewer_decimals_reaches_whole_numbers() {
    let mut w = Window::blank();
    w.keys("300\n");
    w.click_cell("A1");
    w.rt.update(|app, tx| {
        app.command("accounting", tx);
    });
    w.frames(1);
    let m = Money::system();
    assert_eq!(w.shown("A1"), m.accounting_text(300.0, 2));
    w.click("fewer-decimals");
    assert_eq!(w.shown("A1"), m.accounting_text(300.0, 1));
    w.click("fewer-decimals");
    assert_eq!(w.shown("A1"), m.accounting_text(300.0, 0));
    assert!(!w.shown("A1").contains(m.decimal));
    w.click("fewer-decimals");
    assert_eq!(w.rt.state.sheet().style(pos("A1")).decimals, Some(0));
    for _ in 0..3 {
        w.click("more-decimals");
    }
    w.frames(1);
    assert_eq!(w.shown("A1"), m.accounting_text(300.0, 3));
}

#[test]
fn the_theme_can_be_chosen_and_is_saved() {
    let mut w = Window::blank();
    assert_eq!(w.rt.state.theme, ThemeMode::System);
    w.click("theme");
    if rune::popup_menu_supported() {
        w.rt.resolve_popup(Some("theme-light")).unwrap();
    } else {
        w.click("menu-item-theme-light");
    }
    w.frames(2);
    assert_eq!(w.rt.state.theme, ThemeMode::Light);
    assert_eq!(
        w.rt.state.prefs.get::<String>("theme").as_deref(),
        Some("light")
    );
    w.rt.update(|app, tx| {
        app.command("theme-dark", tx);
    });
    assert_eq!(w.rt.state.theme, ThemeMode::Dark);
    w.rt.update(|app, tx| {
        app.command("theme-dark-light", tx);
    });
    assert_eq!(w.rt.state.theme, ThemeMode::DarkLight);
    assert_eq!(
        w.rt.state.prefs.get::<String>("theme").as_deref(),
        Some("dark-light")
    );
    w.rt.update(|app, tx| {
        app.command("theme-system", tx);
    });
    assert_eq!(w.rt.state.theme, ThemeMode::System);
    assert_eq!(
        w.rt.state.prefs.get::<String>("theme").as_deref(),
        Some("system")
    );
    let mut saved = Prefs::memory();
    saved.set("theme", &"dark".to_string()).unwrap();
    assert_eq!(App::with(saved).theme, ThemeMode::Dark);
    let mut saved = Prefs::memory();
    saved
        .set("theme", &"dark-with-light-cells".to_string())
        .unwrap();
    assert_eq!(App::with(saved).theme, ThemeMode::DarkLight);
}

#[test]
fn dark_with_light_cells_keeps_dark_chrome_and_a_light_sheet() {
    let mut w = Window::open();
    w.rt.update(|app, tx| {
        app.command("theme-dark-light", tx);
    });
    w.frames(2);
    let dark = crate::theme::theme(true);
    let light = crate::theme::theme(false);
    let find = |key: &str| {
        w.rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
    };
    assert_eq!(find("main").fill, dark.bg);
    assert_eq!(find("sidebar").fill, dark.sidebar);
    assert_eq!(find("grid-scroll").fill, light.bg);
    assert_eq!(find("gutter").fill, light.header);
    assert_eq!(find("A1").text_color, Some(light.text));

    // Bold gridlines on the light cells use pure black, not dark mode's white.
    w.rt.update(|app, tx| {
        app.command("gridlines", tx);
    });
    w.frames(2);
    let ink = crate::grid::bold_grid_ink(&light);
    assert_eq!(ink, rune::Color::srgb(0x000000));
    let rules = w
        .rt
        .elements()
        .into_iter()
        .filter(|e| e.fill == ink)
        .count();
    assert!(rules > 0, "bold sheet rules draw black on the light cells");
}

#[test]
fn the_window_title_follows_the_open_table() {
    let mut w = Window::open();
    w.frames(3);
    assert_eq!(w.rt.state.window_title, "Monthly Budget - tablenote");
    w.click("title");
    w.keys("Trip\n");
    w.frames(3);
    assert_eq!(w.rt.state.window_title, "Trip - tablenote");
    w.click("table-trip");
    w.frames(3);
    assert_eq!(w.rt.state.window_title, "Lisbon in April - tablenote");
}

#[test]
fn zoom_changes_by_five_percent_per_key_and_stays_in_range() {
    let mut w = Window::blank();
    assert_eq!(w.rt.state.zoom, 100);
    let origin = crate::grid::cell_center(&w.rt.state, pos("A1"));
    w.cmd('=');
    assert_eq!(w.rt.state.zoom, 105);
    assert_eq!(w.rt.state.prefs.get::<u32>("zoom"), Some(105));
    let zoomed = crate::grid::cell_center(&w.rt.state, pos("A1"));
    assert!(zoomed.1 > origin.1 && zoomed.0 > origin.0);
    w.cmd('=');
    assert_eq!(w.rt.state.zoom, 110);
    w.cmd('-');
    assert_eq!(w.rt.state.zoom, 105);
    w.cmd('0');
    assert_eq!(w.rt.state.zoom, 100);
    for _ in 0..60 {
        w.press(Key::Command('='), Mods::CMD);
    }
    assert_eq!(w.rt.state.zoom, 400);
    for _ in 0..70 {
        w.press(Key::Command('-'), Mods::CMD);
    }
    assert_eq!(w.rt.state.zoom, 50);
    w.press(Key::Command('0'), Mods::CMD);
    assert_eq!(w.rt.state.zoom, 100);
}

#[test]
fn long_text_editor_keeps_the_caret_visible_in_a_frozen_column() {
    let mut w = Window::blank();
    w.rt.update(|app, tx| app.change(tx, |s| s.set_freeze(0, 1)));
    w.frames(2);
    w.click_cell("A2");
    let text = "This is a very long text that keeps going and going across many columns so the cursor has to stay visible while editing a frozen column";
    w.rt.update(|app, tx| {
        app.begin_edit(crate::edit::Place::Cell, Some(text), tx);
    });
    w.frames(3);
    let editor = w
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("editor"))
        .expect("editor is drawn");
    let caret = w.rt.input_caret("cell-input").expect("caret rect");
    let (ex, ew) = (editor.rect[0], editor.rect[2]);
    assert!(
        caret[0] >= ex - 0.5 && caret[0] + caret[2] <= ex + ew + 0.5,
        "caret {caret:?} outside editor {}..{}",
        ex,
        ex + ew
    );
    let [vx, _, vw, _] = w.rt.state.viewport;
    let pane_right = vx + vw;
    assert!(
        editor.rect[0] + editor.rect[2] <= pane_right + 1.0,
        "editor {}..{} runs past the screen edge {pane_right}",
        editor.rect[0],
        editor.rect[0] + editor.rect[2]
    );
    assert!(
        caret[0] + caret[2] <= pane_right + 0.5,
        "caret {caret:?} runs past the screen edge {pane_right}"
    );
}

#[test]
fn very_long_cell_text_wraps_and_grows_inside_the_screen() {
    let mut w = Window::blank();
    w.rt.update(|app, tx| app.change(tx, |s| s.set_freeze(0, 1)));
    w.frames(2);
    w.click_cell("A2");
    let text = "This is a very long text that keeps going and going across many columns and must wrap onto more lines instead of disappearing past the edge of the screen while the caret stays visible ".repeat(3);
    w.rt.update(|app, tx| {
        app.begin_edit(crate::edit::Place::Cell, Some(&text), tx);
    });
    w.frames(20);
    let editor = w
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("editor"))
        .expect("editor is drawn");
    let row_h = w.rt.state.sheet().row_height(1);
    assert!(
        editor.rect[3] > row_h * 2.0,
        "editor height {} did not grow to wrap, row {row_h}",
        editor.rect[3]
    );
    let [vx, vy, vw, vh] = w.rt.state.viewport;
    assert!(
        editor.rect[0] >= vx && editor.rect[0] + editor.rect[2] <= vx + vw + 1.0,
        "editor {:?} outside horizontal screen {vx}..{}",
        editor.rect,
        vx + vw
    );
    assert!(
        editor.rect[1] >= vy && editor.rect[1] + editor.rect[3] <= vy + vh + 1.0,
        "editor {:?} outside vertical screen {vy}..{}",
        editor.rect,
        vy + vh
    );
    let caret = w.rt.input_caret("cell-input").expect("caret rect");
    assert!(
        caret[0] >= editor.rect[0]
            && caret[0] + caret[2] <= editor.rect[0] + editor.rect[2]
            && caret[1] >= editor.rect[1]
            && caret[1] + caret[3] <= editor.rect[1] + editor.rect[3],
        "caret {caret:?} outside wrapped editor {:?}",
        editor.rect
    );

    // Very long text caps the box at the screen height and scrolls inside it.
    let huge = text.repeat(30);
    w.rt.update(|app, tx| app.cancel_edit(tx));
    w.frames(2);
    w.rt.update(|app, tx| {
        app.begin_edit(crate::edit::Place::Cell, Some(&huge), tx);
    });
    w.frames(20);
    let editor = w
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("editor"))
        .expect("editor is drawn");
    assert!(
        editor.rect[1] + editor.rect[3] <= vy + vh + 1.0,
        "scrolling editor {:?} runs past the bottom of the screen {}",
        editor.rect,
        vy + vh
    );
    let caret = w.rt.input_caret("cell-input").expect("caret rect");
    assert!(
        caret[0] >= editor.rect[0]
            && caret[0] + caret[2] <= editor.rect[0] + editor.rect[2]
            && caret[1] >= editor.rect[1]
            && caret[1] + caret[3] <= editor.rect[1] + editor.rect[3],
        "caret {caret:?} outside scrolling editor {:?}",
        editor.rect
    );
}

#[test]
fn long_text_in_a_bottom_row_still_wraps_inside_the_screen() {
    let mut w = Window::blank();
    let [vx, vy, vw, vh] = w.rt.state.viewport;
    let rows = w.rt.state.sheet().rows();
    let mut row = 0;
    while row + 1 < rows
        && crate::grid::cell_center(&w.rt.state, Pos::new(1, row + 1)).1 < vy + vh - 2.0
    {
        row += 1;
    }
    let p = Pos::new(1, row);
    let text = "This is a very long text near the bottom of the screen that must still wrap onto more lines and move up so the full text stays visible above the bottom edge";
    w.rt.update(|app, tx| {
        app.select(p, p);
        crate::grid::reveal(app, p, tx);
        app.begin_edit(crate::edit::Place::Cell, Some(text), tx);
    });
    w.frames(20);
    let editor = w
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("editor"))
        .expect("editor is drawn");
    let row_h = w.rt.state.sheet().row_height(row);
    assert!(
        editor.rect[3] > row_h * 1.5,
        "bottom-row editor height {} did not wrap, row {row_h}",
        editor.rect[3]
    );
    assert!(
        editor.rect[0] >= vx && editor.rect[0] + editor.rect[2] <= vx + vw + 1.0,
        "editor {:?} outside horizontal screen {vx}..{}",
        editor.rect,
        vx + vw
    );
    assert!(
        editor.rect[1] >= vy && editor.rect[1] + editor.rect[3] <= vy + vh + 1.0,
        "editor {:?} outside vertical screen {vy}..{}",
        editor.rect,
        vy + vh
    );
    let caret = w.rt.input_caret("cell-input").expect("caret rect");
    assert!(
        caret[1] >= editor.rect[1]
            && caret[1] + caret[3] <= editor.rect[1] + editor.rect[3],
        "caret {caret:?} outside bottom-row editor {:?}",
        editor.rect
    );
}

#[test]
fn freezing_at_a_cell_keeps_rows_and_columns_in_view() {
    let mut w = Window::blank();
    w.click_cell("C4");
    w.rt.update(|app, tx| {
        assert!(app.command("freeze-at", tx));
    });
    w.frames(3);
    assert_eq!(
        (w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols),
        (3, 2)
    );
    let col = |w: &Window, c: u32| w.rt.find(&format!("col-{c}")).unwrap();
    let row = |w: &Window, r: u32| w.rt.find(&format!("row-{r}")).unwrap();
    let (a0, a1, d) = (col(&w, 0), col(&w, 1), col(&w, 4));
    let (r0, r2, r7) = (row(&w, 0), row(&w, 2), row(&w, 7));
    w.rt.update(|_, tx| {
        tx.scroll_to_instant(crate::grid::SCROLLER, 120.0, 80.0);
    });
    w.frames(4);
    let scroll = w.rt.state.scroll.get();
    assert!(scroll[0] > 50.0 && scroll[1] > 50.0, "{scroll:?}");
    assert_eq!(col(&w, 0), a0, "first frozen column stays put");
    assert_eq!(col(&w, 1), a1, "second frozen column stays put");
    let moved = col(&w, 4);
    assert!(
        (moved.0 - (d.0 - scroll[0])).abs() < 0.5 && (moved.1 - d.1).abs() < 0.5,
        "a scrolling column follows the horizontal offset: {moved:?} vs {d:?}"
    );
    assert_eq!(row(&w, 0), r0, "first frozen row stays put");
    assert_eq!(row(&w, 2), r2, "last frozen row stays put");
    let moved = row(&w, 7);
    assert!(
        (moved.1 - (r7.1 - scroll[1])).abs() < 0.5 && (moved.0 - r7.0).abs() < 0.5,
        "a scrolling row follows the vertical offset: {moved:?} vs {r7:?}"
    );

    // Clicks map to the right cell in the frozen corner and in the scrolled body.
    w.click_cell("A2");
    assert_eq!(w.selected(), "A2");
    w.click_cell("D10");
    assert_eq!(w.selected(), "D10");
}

#[test]
fn fill_handles_show_in_every_frozen_pane() {
    let mut w = Window::blank();
    w.click_cell("C4");
    w.rt.update(|app, tx| {
        assert!(app.command("freeze-at", tx));
    });
    w.frames(3);
    for (cell, split) in [
        ("B2", false),
        ("B3", true),
        ("D3", true),
        ("B4", false),
        ("D4", false),
    ] {
        w.click_cell(cell);
        assert_eq!(w.selected(), cell);
        assert!(w.rt.find("fill-handle").is_some(), "{cell} has a handle top");
        assert_eq!(
            w.rt.find("fill-handle-below").is_some(),
            split,
            "{cell} handle split across the freeze boundary"
        );
    }
    // The handle in the frozen top-left corner fills down into the scrolling body.
    w.click_cell("A1");
    w.keys("1\n");
    w.click_cell("A1");
    let handle = w.rt.find("fill-handle").unwrap();
    w.drag(handle, w.at("A4"));
    assert_eq!(
        (w.input("A2"), w.input("A3"), w.input("A4")),
        ("1", "1", "1")
    );
}

#[test]
fn header_menus_and_more_menu_set_and_clear_freezes() {
    let mut w = Window::blank();
    // Right-clicking a row header freezes through that row.
    let (x, y) = w.rt.find("row-1").unwrap();
    w.rt.secondary_down(x, y);
    w.rt.secondary_up(x, y);
    w.frames(2);
    if rune::popup_menu_supported() {
        w.rt.resolve_popup(Some("freeze-rows:2")).unwrap();
    } else {
        w.click("menu-item-freeze-rows:2");
    }
    w.frames(2);
    assert_eq!(
        (w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols),
        (2, 0)
    );

    // Right-clicking a column header freezes through that column, keeping the frozen rows.
    let (x, y) = w.rt.find("col-1").unwrap();
    w.rt.secondary_down(x, y);
    w.rt.secondary_up(x, y);
    w.frames(2);
    if rune::popup_menu_supported() {
        w.rt.resolve_popup(Some("freeze-cols:2")).unwrap();
    } else {
        w.click("menu-item-freeze-cols:2");
    }
    w.frames(2);
    assert_eq!(
        (w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols),
        (2, 2)
    );

    let pick_more = |w: &mut Window, id: &str| {
        w.click("more");
        w.rt.resolve_popup(Some(id)).unwrap();
        w.frames(2);
    };
    pick_more(&mut w, "freeze-top-row");
    assert_eq!(
        (w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols),
        (1, 0)
    );
    pick_more(&mut w, "freeze-first-column");
    assert_eq!(
        (w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols),
        (0, 1)
    );
    pick_more(&mut w, "unfreeze");
    assert_eq!(
        (w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols),
        (0, 0)
    );
}

#[test]
fn freeze_state_saves_and_an_old_header_loads_as_one_frozen_row() {
    let mut w = Window::blank();
    w.click_cell("C4");
    w.rt.update(|app, tx| {
        assert!(app.command("freeze-at", tx));
    });
    w.frames(2);
    let saved = store::Saved::of(w.rt.state.doc()).json();
    let back = store::Saved::parse(&saved).unwrap().sheet();
    assert_eq!((back.frozen_rows, back.frozen_cols), (3, 2));
    w.cmd('z');
    assert_eq!(
        (w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols),
        (0, 0)
    );

    let old = r#"{"title":"Old","modified":1,"pinned":false,"header":true,"widths":[],"cells":[]}"#;
    let back = store::Saved::parse(old).unwrap().sheet();
    assert_eq!((back.frozen_rows, back.frozen_cols), (1, 0));
}

#[cfg(unix)]
#[test]
fn an_agent_can_pick_a_date_style() {
    let mut w = Window::blank();
    let id = w.rt.state.doc().id.clone();
    w.agent(
        "write_cells",
        serde_json::json!({"table": id, "start": "A1", "rows": [["2026-12-24"]]}),
    )
    .unwrap();
    w.agent(
        "format_cells",
        serde_json::json!({"table": id, "range": "A1", "date_style": "Iso"}),
    )
    .unwrap();
    assert_eq!(w.shown("A1"), "2026-12-24");
    assert_eq!(
        w.rt.state.sheet().style(pos("A1")).date_style,
        crate::engine::DateStyle::Iso
    );
    let err = w
        .agent(
            "format_cells",
            serde_json::json!({"table": id, "range": "A1", "date_style": "Nobody"}),
        )
        .unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn date_format_reveals_a_date_style_selector() {
    let mut w = Window::blank();
    w.keys("2026-12-24\t5\n");
    w.click_cell("A1");
    assert_eq!(w.rt.state.shown_format(), Format::Date);
    assert!(w.rt.find("date-style").is_some());
    let pick = |w: &mut Window, id: &str| {
        w.click("date-style");
        if rune::popup_menu_supported() {
            w.rt.resolve_popup(Some(id)).unwrap();
        } else {
            w.click(&format!("menu-item-{id}"));
        }
        w.frames(2);
    };
    pick(&mut w, "date-short");
    assert_eq!(w.shown("A1"), "24-12-26");
    assert_eq!(
        w.rt.state.sheet().style(pos("A1")).date_style,
        crate::engine::DateStyle::Short
    );
    pick(&mut w, "date-long");
    let serial = crate::engine::date::serial(2026, 12, 24);
    let long = crate::engine::date::pattern(serial, "dddd, dd mmmm yyyy").unwrap();
    assert_eq!(w.shown("A1"), long);
    pick(&mut w, "date-iso");
    assert_eq!(w.shown("A1"), "2026-12-24");
    pick(&mut w, "date-month-year");
    assert_eq!(
        w.shown("A1"),
        crate::engine::date::pattern(serial, "mmmm yyyy").unwrap()
    );
    let saved = store::Saved::of(w.rt.state.doc()).json();
    let back = store::Saved::parse(&saved).unwrap().sheet();
    assert_eq!(
        back.style(pos("A1")).date_style,
        crate::engine::DateStyle::MonthYear
    );
    assert_eq!(back.style(pos("A1")).format, Format::Date);

    // A non-date cell has no date selector; choosing Date brings it out.
    w.click_cell("B1");
    assert!(w.rt.find("date-style").is_none());
    w.click("format");
    if rune::popup_menu_supported() {
        w.rt.resolve_popup(Some("date")).unwrap();
    } else {
        w.click("menu-item-date");
    }
    w.frames(2);
    assert_eq!(w.rt.state.shown_format(), Format::Date);
    assert!(w.rt.find("date-style").is_some());
    assert_eq!(
        w.rt.state.sheet().style(pos("B1")).date_style,
        crate::engine::DateStyle::Medium
    );
}

#[test]
fn accounting_aligns_the_currency_at_the_left_edge() {
    let mut w = Window::blank();
    w.keys("Item\tCost\nTea\t120\nCake\t-52.8\nFree\t0\nTotal\t=SUM(B2:B4)\n");
    w.rt.update(|app, tx| {
        app.select(pos("B2"), pos("B4"));
        app.command("accounting", tx);
    });
    w.frames(2);
    assert_eq!(
        w.rt.state.sheet().style(pos("B2")).format,
        Format::Accounting
    );
    let syst = Money::system();
    assert_eq!(w.shown("B2"), syst.accounting_text(120.0, 2));
    assert_eq!(w.shown("B3"), syst.accounting_text(-52.8, 2));
    assert_eq!(w.shown("B4"), syst.accounting_text(0.0, 2));
    assert_eq!(w.shown("B5"), syst.accounting_text(67.2, 2));
    let keys: Vec<String> = w
        .rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .collect();
    assert!(keys.iter().any(|k| k == "B2-currency"));
    assert!(keys.iter().any(|k| k == "B5-currency"));
}

#[test]
fn a_saved_table_opens_as_it_was() {
    let mut prefs = Prefs::memory();
    let mut w = Window::open();
    w.click_cell("C3");
    w.keys("$500\n");
    w.rt.update(|app, _| app.doc_mut().sheet.set_row_height(2, 40.0));
    let doc = w.rt.state.doc();
    store::save(&mut prefs, doc);
    store::save_ids(&mut prefs, std::slice::from_ref(doc));
    let back: Vec<Doc> = store::load(&prefs).unwrap();
    assert_eq!((back.len(), back[0].title.as_str()), (1, "Monthly Budget"));
    assert_eq!(back[0].sheet.row_height(2), 40.0);
    assert!(back[0].sheet == doc.sheet);
}

#[test]
fn a_long_swipe_deletes_and_undo_puts_the_table_back() {
    for phases in [true, false] {
        let mut w = Window::open();
        let ids =
            |w: &Window| -> Vec<String> { w.rt.state.docs.iter().map(|d| d.id.clone()).collect() };
        let before = ids(&w);
        // Past the buttons, but not far enough to delete, which Notes takes about 3/4 of the row.
        w.trackpad("row-of-trip", &[(-40.0, 2.0); 4], phases);
        assert!(w.rt.state.swipe.is_open("trip") && ids(&w) == before);
        assert!(w.rt.take_haptics().is_empty());
        // Further, and the open table goes, with the next one opening in its place. A trackpad
        // taps once as the swipe gets far enough.
        w.trackpad("row-of-budget", &[(-60.0, 0.0); 4], phases);
        assert_eq!(w.rt.take_haptics().len(), 1);
        assert_eq!(ids(&w), ["trip", "mortgage", "books"]);
        assert_eq!(w.rt.state.doc().id, "trip");
        assert!(!w.rt.state.swipe.is_open("trip"));
        w.cmd('z');
        assert_eq!(ids(&w), before);
        assert_eq!(w.rt.state.doc().title, "Monthly Budget");
        // A press on an uncovered Delete still deletes too.
        w.trackpad("row-of-books", &[(-30.0, 0.0); 4], phases);
        w.click("Delete-books");
        assert_eq!(ids(&w), ["budget", "trip", "mortgage"]);
    }
}

#[test]
fn recently_deleted_keeps_tables_to_recover_or_delete_for_good() {
    let mut w = Window::open();
    for id in ["trip", "books"] {
        w.trackpad(&format!("row-of-{id}"), &[(-30.0, 0.0); 4], true);
        w.click(&format!("Delete-{id}"));
    }
    // An edit after deleting is what Undo takes back first.
    w.click_cell("A1");
    w.keys("x\n");
    w.cmd('z');
    assert!(w.rt.state.docs.iter().all(|d| d.id != "trip"));

    w.click("recently-deleted");
    let listed =
        |w: &Window| -> Vec<String> { w.rt.state.listed().map(|d| d.id.clone()).collect() };
    assert_eq!(listed(&w), ["books", "trip"]);
    assert!(w.rt.find("table-budget").is_none());
    // Here a long swipe only uncovers, since deleting is for good.
    w.trackpad("row-of-trip", &[(-60.0, 0.0); 4], true);
    assert!(w.rt.state.swipe.is_open("trip") && listed(&w).len() == 2);
    w.click("Recover-trip");
    assert_eq!(listed(&w), ["books"]);
    w.press(Key::Escape, Mods::NONE);
    assert!(w.rt.find("table-budget").is_some());
    let ids: Vec<&str> = w.rt.state.docs.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["budget", "trip", "mortgage"]);

    w.click("recently-deleted");
    w.trackpad("row-of-books", &[(-30.0, 0.0); 4], true);
    w.click("Delete-books");
    assert!(w.rt.state.deleted.is_empty() && !w.rt.state.showing_deleted);
    assert!(w.rt.find("recently-deleted").is_none());
    assert!(w.rt.state.prefs.get::<String>("table.books").is_none());
}

#[test]
fn a_deleted_table_is_kept_for_thirty_days() {
    let mut prefs = Prefs::memory();
    let now = 100 * store::KEEP_MS;
    let day = 86_400_000;
    let mut deleted = Vec::new();
    for (id, days) in [("old", 30), ("recent", 29)] {
        let doc = Doc::new(id.into(), id.into(), 0, Default::default());
        store::save(&mut prefs, &doc);
        deleted.push(store::Deleted {
            doc,
            at: now - days * day,
        });
    }
    store::save_deleted(&mut prefs, &deleted);
    let kept = store::load_deleted(&mut prefs, now);
    let kept: Vec<&str> = kept.iter().map(|d| d.doc.id.as_str()).collect();
    assert_eq!(kept, ["recent"]);
    assert!(prefs.get::<String>("table.old").is_none());
    assert_eq!(store::load_deleted(&mut prefs, now).len(), 1);
}

#[test]
fn a_small_swipe_a_scroll_or_a_press_leaves_the_list_closed() {
    let mut w = Window::open();
    w.trackpad("row-of-trip", &[(-3.0, 0.0); 5], true);
    assert!(!w.rt.state.swipe.is_open("trip"));
    w.trackpad("row-of-trip", &[(-20.0, -40.0); 5], true);
    assert!(!w.rt.state.swipe.is_open("trip"));
    w.trackpad("row-of-trip", &[(-30.0, 0.0); 4], true);
    // Pressing the uncovered row covers it again without opening the table.
    w.click("table-trip");
    assert!(!w.rt.state.swipe.is_open("trip"));
    assert_eq!(w.rt.state.doc().title, "Monthly Budget");
    // Swiping back closes it too.
    w.trackpad("row-of-trip", &[(-30.0, 0.0); 4], true);
    w.trackpad("row-of-trip", &[(30.0, 0.0); 4], true);
    assert!(!w.rt.state.swipe.is_open("trip"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn export_pdf_asks_for_a_path_and_writes_the_pdf() {
    let mut w = Window::blank();
    w.keys("Item\tCost\nTea\t12000\n");
    w.rt.update(|app, tx| {
        assert!(app.command("export-pdf", tx));
    });
    w.frames(2);
    let (kind, options) = w.rt.file_dialog().expect("the save dialog opens");
    assert_eq!(kind, rune::FileDialogKind::Save);
    assert_eq!(options.title, "Export PDF");
    assert_eq!(options.file_name.as_deref(), Some("Untitled.pdf"));
    let dir = std::env::temp_dir().join(format!("tablenote-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.pdf");
    w.rt.resolve_file_dialog(Some(path.clone())).unwrap();
    w.frames(4);
    let bytes = std::fs::read(&path).expect("the PDF is written");
    assert!(bytes.starts_with(b"%PDF-1.4\n"));
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Type /Page"));
    assert!(text.contains("/Count 1"));
    assert!(bytes.len() > 500, "expected a rendered page, got {} bytes", bytes.len());

    // Cancelling writes nothing and reports no error.
    w.rt.update(|app, tx| {
        app.command("export-pdf", tx);
    });
    w.frames(1);
    assert!(w.rt.file_dialog().is_some());
    let other = dir.join("cancelled.pdf");
    w.rt.resolve_file_dialog(None).unwrap();
    w.frames(2);
    assert!(!other.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn export_directory_xlsx_writes_pinned_first_and_only_the_selected_directory() {
    use crate::engine::Sheet;
    use calamine::{Reader, Xlsx, open_workbook};

    let mut w = Window::blank();
    let dir = std::env::temp_dir().join(format!(
        "tablenote-directory-xlsx-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let label = dir.file_name().unwrap().to_string_lossy().into_owned();
    w.rt.update(|app, tx| {
        app.add_directory(dir.clone(), tx);
        assert!(app.select_directory(Some(dir.clone()), tx));
        app.docs[0].title = "Budget".into();
        app.docs[0].sheet.enter(Pos::new(0, 0), "Item");
        let mut notes = Sheet::default();
        notes.enter(Pos::new(0, 0), "Note");
        let notes_id = app.add_doc_in("Notes", notes, Some(dir.clone()));
        if let Some(doc) = app.docs.iter_mut().find(|d| d.id == notes_id) {
            doc.pinned = true;
        }
        let mut outside = Sheet::default();
        outside.enter(Pos::new(0, 0), "Elsewhere");
        app.add_doc_in("Outside", outside, None);
        assert!(app.command("export-directory-xlsx", tx));
    });
    w.frames(2);
    let (kind, options) = w.rt.file_dialog().expect("the save dialog appears");
    assert_eq!(kind, rune::FileDialogKind::Save);
    assert_eq!(options.title, "Export Directory as XLSX");
    assert_eq!(
        options.file_name.as_deref(),
        Some(format!("{label}.xlsx").as_str())
    );
    assert_eq!(options.filters, vec![("Excel Workbook".into(), vec!["xlsx".into()])]);
    let path = dir.join("directory.xlsx");
    w.rt.resolve_file_dialog(Some(path.clone())).unwrap();
    w.frames(4);
    let bytes = std::fs::read(&path).expect("the workbook is written");
    assert!(bytes.starts_with(b"PK"));

    let save = dir.join("copy.xlsx");
    std::fs::write(&save, &bytes).unwrap();
    let mut book: Xlsx<_> = open_workbook::<Xlsx<_>, _>(&save).unwrap();
    assert_eq!(book.sheet_names(), ["Notes", "Budget"]);
    let budget = book.worksheet_range("Budget").unwrap();
    assert_eq!(budget.get_value((0, 0)), Some(&calamine::Data::String("Item".into())));
    assert!(book.worksheet_range("Outside").is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn import_spreadsheet_dialog_accepts_workbook_formats_and_csv() {
    let mut w = Window::blank();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workbook.xlsx");
    let before = w.rt.state.docs.len();
    w.rt.update(|app, tx| {
        assert!(app.command("import", tx));
    });
    w.frames(2);
    let (kind, options) = w.rt.file_dialog().expect("the open dialog appears");
    assert_eq!(kind, rune::FileDialogKind::Open);
    assert_eq!(options.title, "Import Spreadsheet");
    assert_eq!(
        options.filters,
        vec![(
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
            ]
        )]
    );
    w.rt.resolve_file_dialog(Some(src)).unwrap();
    w.frames(4);
    assert_eq!(w.rt.state.docs.len(), before + 4);
    assert_eq!(w.rt.state.doc().title, "Orçamento");
    assert_eq!((w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols), (1, 0));
    assert_eq!(w.input("B3"), "=SUM(B2:B2)*2");
    assert_eq!(w.shown("B3"), "9");

    let dir = std::env::temp_dir().join(format!("tablenote-import-csv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("budget.csv");
    std::fs::write(&csv, "Item,Cost\nTea,12000\n").unwrap();
    w.rt.update(|app, tx| {
        app.command("import", tx);
    });
    w.frames(2);
    w.rt.resolve_file_dialog(Some(csv)).unwrap();
    w.frames(4);
    assert_eq!(w.rt.state.docs.len(), before + 5);
    assert_eq!(w.rt.state.doc().title, "budget");
    assert_eq!((w.input("A1"), w.input("B2")), ("Item", "12000"));
    assert_eq!((w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols), (1, 0));

    let ods = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workbook.ods");
    w.rt.update(|app, tx| {
        app.command("import", tx);
    });
    w.frames(2);
    w.rt.resolve_file_dialog(Some(ods)).unwrap();
    w.frames(4);
    assert_eq!(w.rt.state.docs.len(), before + 9);
    assert_eq!(w.rt.state.doc().title, "Orçamento");
    assert_eq!(w.input("B3"), "=SUM(B2:B2)*2");
    assert_eq!(w.shown("B3"), "9");
    assert_eq!((w.rt.state.sheet().frozen_rows, w.rt.state.sheet().frozen_cols), (1, 0));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_empty_table_does_not_open_the_pdf_dialog() {
    let mut w = Window::blank();
    w.rt.update(|app, tx| {
        app.command("export-pdf", tx);
    });
    w.frames(2);
    assert!(w.rt.file_dialog().is_none());
}

#[test]
fn scrolling_is_smooth_but_stops_firmly() {
    let w = Window::open();
    assert!(w.rt.wheel_glide(), "wheel notches should ease smoothly");
    assert_eq!(
        w.rt.wheel_curve(),
        rune::WheelCurve::Spring(rune::Spring::new(0.12, 0.0)),
        "wheel easing should be a short, non-bouncing spring"
    );
    assert!(
        !w.rt.trackpad_momentum(),
        "trackpad scrolling should stop when the fingers lift"
    );
}

#[test]
fn a_wheel_notch_eases_quickly_and_lands_without_overshoot() {
    let mut w = Window::blank();
    w.frames(2);
    let [vx, vy, ..] = w.rt.state.viewport;
    let (x, y) = (vx + 200.0, vy + 200.0);
    w.rt.pointer_move(x, y);
    let before = w.rt.state.scroll.get()[1];
    let target = before + 120.0;
    let ev = WheelEvent::new(0.0, -120.0)
        .at(x, y)
        .notch(true)
        .ticks(Some(-1.0))
        .phase(GesturePhase::Moved);
    w.rt.wheel_event(ev);
    let mut frames = 0;
    let mut first = None;
    let mut peak = before;
    loop {
        let animating = w.rt.frame(1.0 / 60.0);
        frames += 1;
        let at = w.rt.state.scroll.get()[1];
        first.get_or_insert(at);
        peak = peak.max(at);
        if !animating {
            break;
        }
        assert!(frames < 60, "wheel ease never settled");
    }
    let first = first.unwrap();
    assert!(first > before && first < target, "first frame {first} should be partway to {target}");
    assert!(peak <= target + 0.05, "wheel ease overshot to {peak} past {target}");
    assert_eq!(w.rt.state.scroll.get()[1], target);
    assert!(frames <= 24, "wheel ease took {frames} frames to settle");
    w.rt.frame(1.0 / 60.0);
    assert_eq!(w.rt.state.scroll.get()[1], target, "scroll kept coasting after landing");
}

#[cfg(unix)]
mod agent {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_table_it_makes_waits_in_the_list_until_opened() {
        let mut w = Window::blank();
        w.keys("mine");
        let made = w
            .agent(
                "create_table",
                json!({"title": "Trip", "header": true, "rows": [
                    ["Item", "Each", "Count", "Total"],
                    ["Hotel", "$120", 3, "=b2*c2"],
                    ["Food", "$45.50", 4, "=b3*c3"],
                    ["Sum", null, null, "=sum(d2:d3"],
                ]}),
            )
            .unwrap();
        assert_eq!(made["results"]["D4"], money(542.0).as_str());
        // The person's half-typed cell is as they left it.
        assert_eq!(w.rt.state.input.text, "mine");
        assert_eq!(w.rt.state.docs[0].title, "Trip");
        assert_eq!(w.input("D4"), "");
        let id = &made["id"];
        assert!(w.agent("open_table", json!({"table": id})).is_err());

        w.press(Key::Enter, Mods::default());
        w.agent("open_table", json!({"table": id})).unwrap();
        assert_eq!(w.input("D4"), "=SUM(D2:D3)");
        let read = w
            .agent("read_table", json!({"table": id, "range": "B2:D2"}))
            .unwrap();
        assert_eq!(read["rows"], json!([[money(120.0), "3", money(360.0)]]));
        assert_eq!(read["inputs"], json!({"B2": "$120", "D2": "=B2*C2"}));
    }

    #[test]
    fn an_agent_reads_the_selected_cell_and_range() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        w.keys("Item\tCost\nTea\t$4.50\n");
        w.click_cell("B2");
        let sel = w.agent("get_selection", json!({})).unwrap();
        assert_eq!(sel["table"], id);
        assert_eq!(sel["active"], "B2");
        assert_eq!(sel["far"], "B2");
        assert_eq!(sel["range"], "B2");
        assert_eq!(sel["value"], money(4.5));

        w.rt.update(|app, _| app.select(pos("A1"), pos("B2")));
        let sel = w.agent("get_selection", json!({})).unwrap();
        assert_eq!(sel["active"], "A1");
        assert_eq!(sel["far"], "B2");
        assert_eq!(sel["range"], "A1:B2");
        assert_eq!(sel["value"], "Item");
    }

    #[test]
    fn an_agent_freezes_rows_and_columns_and_honors_the_old_header_flag() {
        let mut w = Window::blank();
        let made = w
            .agent("create_table", json!({
                "title": "Frozen",
                "rows": [["A", "B"], ["C", "D"]],
                "frozen_rows": 2,
                "frozen_cols": 1,
            }))
            .unwrap();
        let id = made["id"].clone();
        let read = w.agent("read_table", json!({"table": id})).unwrap();
        assert_eq!((read["frozen_rows"].as_u64(), read["frozen_cols"].as_u64()), (Some(2), Some(1)));

        w.agent("update_table", json!({"table": id, "frozen_cols": 0})).unwrap();
        let read = w.agent("read_table", json!({"table": id})).unwrap();
        assert_eq!((read["frozen_rows"].as_u64(), read["frozen_cols"].as_u64()), (Some(2), Some(0)));

        // The old header flag maps to one frozen row; an explicit frozen_rows wins over it.
        w.agent("update_table", json!({"table": id, "header": true})).unwrap();
        let read = w.agent("read_table", json!({"table": id})).unwrap();
        assert_eq!((read["frozen_rows"].as_u64(), read["header"].as_bool()), (Some(1), Some(true)));
        w.agent("update_table", json!({"table": id, "header": false, "frozen_rows": 2})).unwrap();
        let read = w.agent("read_table", json!({"table": id})).unwrap();
        assert_eq!(read["frozen_rows"].as_u64(), Some(2));
        w.agent("update_table", json!({"table": id, "header": false})).unwrap();
        let read = w.agent("read_table", json!({"table": id})).unwrap();
        assert_eq!((read["frozen_rows"].as_u64(), read["header"].as_bool()), (Some(0), Some(false)));

        let legacy = w
            .agent("create_table", json!({"title": "Legacy", "header": true, "rows": [["H"]]}))
            .unwrap();
        let read = w
            .agent("read_table", json!({"table": legacy["id"]}))
            .unwrap();
        assert_eq!(
            (read["frozen_rows"].as_u64(), read["frozen_cols"].as_u64()),
            (Some(1), Some(0))
        );
        let explicit = w
            .agent("create_table", json!({
                "title": "Explicit",
                "header": true,
                "frozen_rows": 0,
                "rows": [["H"]],
            }))
            .unwrap();
        let read = w
            .agent("read_table", json!({"table": explicit["id"]}))
            .unwrap();
        assert_eq!(read["frozen_rows"].as_u64(), Some(0));
    }

    #[test]
    fn its_edits_show_at_once_and_undo_one_call_at_a_time() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        w.agent("update_table", json!({"table": id, "title": "Live"}))
            .unwrap();
        w.agent(
            "write_cells",
            json!({"table": id, "start": "B2", "rows": [[1, true], [null, "=B2/0"]]}),
        )
        .unwrap();
        assert_eq!((w.shown("B2"), w.shown("C2")), ("1".into(), "TRUE".into()));
        assert_eq!(w.shown("C3"), "#DIV/0!");
        w.agent(
            "format_cells",
            json!({"table": id, "range": "B2:C2, D4", "fill": "Green", "bold": true}),
        )
        .unwrap();
        w.agent(
            "format_cells",
            json!({"table": id, "range": "B2", "fill": null}),
        )
        .unwrap();
        let style = |w: &Window, name| w.rt.state.sheet().style(pos(name));
        assert_eq!((style(&w, "B2").fill, style(&w, "B2").bold), (None, true));
        assert!(style(&w, "C2").fill.is_some());
        assert!(style(&w, "D4").bold && !style(&w, "C3").bold);

        w.cmd('z');
        w.cmd('z');
        assert!(!style(&w, "B2").bold && !style(&w, "D4").bold);
        w.cmd('z');
        assert_eq!(w.input("B2"), "");
        // A later save keeps the new name, which the title field must not put back.
        w.click("new");
        assert_eq!(w.rt.state.docs[1].title, "Live");
    }

    #[test]
    fn it_cannot_move_rows_under_a_cell_being_typed() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        w.agent(
            "update_table",
            json!({"table": id, "title": "Busy", "widths": {"B": 200}}),
        )
        .unwrap();
        assert_eq!(w.rt.state.sheet().width(1), 200.0);
        w.agent(
            "write_cells",
            json!({"table": id, "start": "A1", "rows": [[3], [1], [2], ["=SUM(A1:A3)"]]}),
        )
        .unwrap();
        w.click_cell("C1");
        w.keys("x");
        let insert = json!({"table": id, "at": "1", "count": 2});
        assert!(
            w.agent("insert_rows_or_columns", insert.clone())
                .unwrap_err()
                .contains("typing")
        );
        w.press(Key::Enter, Mods::default());
        assert_eq!(w.input("C1"), "x");

        w.agent("sort_rows", json!({"table": id, "column": "A"}))
            .unwrap();
        assert_eq!((w.input("A1"), w.input("A3")), ("1", "3"));
        assert_eq!(w.input("C3"), "x");
        w.agent("insert_rows_or_columns", insert).unwrap();
        assert_eq!(w.input("A6"), "=SUM(A3:A5)");
        w.agent("delete_rows_or_columns", json!({"table": id, "at": "B"}))
            .unwrap();
        assert_eq!(w.input("B5"), "x");
    }

    #[test]
    fn a_bad_call_says_what_is_wrong_and_changes_nothing() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        let before = w.rt.state.docs.len();
        for (tool, args, says) in [
            ("read_table", json!({"table": "Nope"}), "list_tables"),
            ("read_table", json!({"table": id, "range": "A1:"}), "range"),
            (
                "write_cells",
                json!({"table": id, "start": "ZZ99999", "rows": [["a"], ["b"], ["c"]]}),
                "past the last cell",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A2:ZZ100000", "bold": true}),
                "too many",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A1:J1000, A2001:J3000, A4001:J5000", "bold": true}),
                "too many",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A1, A3:", "bold": true}),
                "\"A3:\" isn’t a range",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A1", "colour": "Red"}),
                "colour",
            ),
            (
                "delete_rows_or_columns",
                json!({"table": id, "at": "0"}),
                "no row 0",
            ),
        ] {
            let error = w.agent(tool, args).unwrap_err();
            assert!(error.contains(says), "{tool}: {error}");
        }
        assert_eq!(w.rt.state.docs.len(), before);
        assert!(w.rt.state.sheet().cells().is_empty());
        assert!(w.rt.state.doc().undo.is_empty());
    }

    #[test]
    fn an_agent_can_wrap_and_merge_cells() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        w.agent(
            "write_cells",
            json!({"table": id, "start": "A1", "rows": [["A", "B", "C"]]}),
        )
        .unwrap();
        w.agent(
            "format_cells",
            json!({"table": id, "range": "A1:C1", "wrap": true}),
        )
        .unwrap();
        w.agent(
            "format_cells",
            json!({"table": id, "range": "B1:C1", "bold_grid": true}),
        )
        .unwrap();
        assert!(w.rt.state.sheet().style(pos("B1")).bold_grid);
        assert!(!w.rt.state.sheet().style(pos("A1")).bold_grid);
        w.agent("merge_cells", json!({"table": id, "range": "A1:B1"}))
            .unwrap();
        let sheet = w.rt.state.sheet();
        assert_eq!(sheet.merges().values().next().copied(), Some(Rect::new(pos("A1"), pos("B1"))));
        assert!(sheet.style(pos("A1")).wrap);
        assert_eq!((w.input("A1"), w.input("B1")), ("A", ""));
        let read = w
            .agent("read_table", json!({"table": id, "range": "A1:B1", "styles": true}))
            .unwrap();
        assert_eq!(read["merges"], json!(["A1:B1"]));
        assert_eq!(read["styles"]["A1"]["wrap"], json!(true));
        assert_eq!(read["rows"], json!([["A", ""]]));
        let back = store::Saved::parse(&store::Saved::of(w.rt.state.doc()).json())
            .unwrap()
            .sheet();
        assert_eq!(back.merges().len(), 1);
        assert!(back.style(pos("A1")).wrap);
        assert!(back.style(pos("C1")).bold_grid);

        w.agent("unmerge_cells", json!({"table": id, "range": "A1:B1"}))
            .unwrap();
        assert!(w.rt.state.sheet().merges().is_empty());
        assert_eq!(w.input("A1"), "A");
        w.agent(
            "format_cells",
            json!({"table": id, "range": "B1:C1", "bold_grid": false}),
        )
        .unwrap();
        assert!(!w.rt.state.sheet().style(pos("B1")).bold_grid);
        assert!(!w.rt.state.sheet().style(pos("C1")).bold_grid);
        let error = w
            .agent("merge_cells", json!({"table": id, "range": "C1"}))
            .unwrap_err();
        assert!(error.contains("two cells"), "{error}");
    }

    #[test]
    fn an_agent_exports_pdf_through_the_save_dialog() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};
        use std::time::Duration;

        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        w.agent(
            "write_cells",
            json!({"table": id, "start": "A1", "rows": [["Item", "Cost"], ["Tea", "12000"]]}),
        )
        .unwrap();
        let dir = std::env::temp_dir().join(format!("tablenote-agent-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent.pdf");
        let (send, recv) = mpsc::channel();
        let waiting = Arc::new(AtomicBool::new(false));
        let waiting_in = Arc::clone(&waiting);
        let table = id.clone();
        w.rt.update(move |app, tx| {
            let later = send.clone();
            if let Some(reply) = crate::agent::call_or_wait(
                app,
                "export_pdf",
                json!({"table": table}),
                tx,
                later,
                &waiting_in,
            ) {
                send.send(reply).ok();
            }
        });
        w.frames(2);
        assert!(waiting.load(Ordering::Acquire));
        let (kind, options) = w.rt.file_dialog().expect("the save dialog opens");
        assert_eq!(kind, rune::FileDialogKind::Save);
        assert_eq!(options.title, "Export PDF");
        w.rt.resolve_file_dialog(Some(path.clone())).unwrap();
        w.frames(4);
        let reply = recv.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(reply["path"], json!(path.to_string_lossy()));
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-1.4\n"));

        // Cancelling reports it plainly.
        let (send, recv) = mpsc::channel();
        let waiting = Arc::new(AtomicBool::new(false));
        let waiting_in = Arc::clone(&waiting);
        w.rt.update(move |app, tx| {
            let later = send.clone();
            if let Some(reply) = crate::agent::call_or_wait(
                app,
                "export_pdf",
                json!({"table": id}),
                tx,
                later,
                &waiting_in,
            ) {
                send.send(reply).ok();
            }
        });
        w.frames(2);
        assert!(w.rt.file_dialog().is_some());
        w.rt.resolve_file_dialog(None).unwrap();
        w.frames(2);
        let reply = recv.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(reply.unwrap_err(), "Export cancelled");

        // An empty table is refused at once without a dialog.
        let mut empty = Window::blank();
        let empty_id = empty.rt.state.doc().id.clone();
        let (send, _recv) = mpsc::channel();
        let waiting = Arc::new(AtomicBool::new(false));
        let waiting_in = Arc::clone(&waiting);
        let immediate = Arc::new(std::sync::Mutex::new(None));
        let slot = Arc::clone(&immediate);
        empty.rt.update(move |app, tx| {
            *slot.lock().unwrap() = crate::agent::call_or_wait(
                app,
                "export_pdf",
                json!({"table": empty_id}),
                tx,
                send.clone(),
                &waiting_in,
            );
        });
        empty.frames(1);
        assert!(!waiting.load(Ordering::Acquire));
        let error = immediate.lock().unwrap().take().unwrap().unwrap_err();
        assert!(error.contains("empty"), "{error}");
        assert!(empty.rt.file_dialog().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_agent_exports_the_selected_directory_as_xlsx() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};
        use std::time::Duration;

        assert!(
            crate::agent::tools()
                .iter()
                .any(|tool| tool["name"] == "export_directory_xlsx")
        );
        let mut w = Window::blank();
        let dir = std::env::temp_dir().join(format!(
            "tablenote-agent-xlsx-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("directory.xlsx");
        let table = w.rt.state.doc().id.clone();
        w.agent(
            "write_cells",
            json!({"table": table, "start": "A1", "rows": [["Item", "Cost"], ["Tea", "12000"]]}),
        )
        .unwrap();

        let (send, recv) = mpsc::channel();
        let waiting = Arc::new(AtomicBool::new(false));
        let waiting_in = Arc::clone(&waiting);
        w.rt.update(move |app, tx| {
            let later = send.clone();
            if let Some(reply) = crate::agent::call_or_wait(
                app,
                "export_directory_xlsx",
                json!({}),
                tx,
                later,
                &waiting_in,
            ) {
                send.send(reply).ok();
            }
        });
        w.frames(2);
        assert!(waiting.load(Ordering::Acquire));
        let (kind, options) = w.rt.file_dialog().expect("the save dialog opens");
        assert_eq!(kind, rune::FileDialogKind::Save);
        assert_eq!(options.title, "Export Directory as XLSX");
        assert_eq!(options.file_name.as_deref(), Some("Local Default.xlsx"));
        w.rt.resolve_file_dialog(Some(path.clone())).unwrap();
        w.frames(4);
        let reply = recv.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(reply["path"], json!(path.to_string_lossy()));
        assert!(std::fs::read(&path).unwrap().starts_with(b"PK"));

        // Cancelling reports it plainly.
        let (send, recv) = mpsc::channel();
        let waiting = Arc::new(AtomicBool::new(false));
        let waiting_in = Arc::clone(&waiting);
        w.rt.update(move |app, tx| {
            let later = send.clone();
            if let Some(reply) = crate::agent::call_or_wait(
                app,
                "export_directory_xlsx",
                json!({}),
                tx,
                later,
                &waiting_in,
            ) {
                send.send(reply).ok();
            }
        });
        w.frames(2);
        assert!(w.rt.file_dialog().is_some());
        w.rt.resolve_file_dialog(None).unwrap();
        w.frames(2);
        let reply = recv.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(reply.unwrap_err(), "Export cancelled");

        // Bad arguments are refused before the dialog.
        let (send, _recv) = mpsc::channel();
        let waiting = Arc::new(AtomicBool::new(false));
        let waiting_in = Arc::clone(&waiting);
        let immediate = Arc::new(std::sync::Mutex::new(None));
        let slot = Arc::clone(&immediate);
        w.rt.update(|app, tx| {
            *slot.lock().unwrap() = crate::agent::call_or_wait(
                app,
                "export_directory_xlsx",
                json!({"unexpected": true}),
                tx,
                send.clone(),
                &waiting_in,
            );
        });
        assert!(immediate.lock().unwrap().take().unwrap().is_err());
        assert!(!waiting.load(Ordering::Acquire));
        assert!(w.rt.file_dialog().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_agent_imports_a_workbook_into_the_selected_directory() {
        let mut w = Window::blank();
        let dir = PathBuf::from(format!(
            "/tmp/tablenote-xlsx-import-{}",
            std::process::id()
        ));
        w.rt.update(|app, tx| {
            app.add_directory(dir.clone(), tx);
            assert!(app.select_directory(Some(dir.clone()), tx));
        });
        w.frames(2);
        let before = w.rt.state.docs.len();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workbook.xlsx");
        let imported = w
            .agent("import_xlsx", json!({"path": src}))
            .unwrap();
        assert!(
            imported["warning"]
                .as_str()
                .unwrap()
                .contains("1 replaced")
        );
        assert!(
            imported["warning"]
                .as_str()
                .unwrap()
                .contains("1 without results")
        );
        let ids: Vec<String> = imported["tables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(w.rt.state.docs.len(), before + 4);
        assert_eq!(w.rt.state.doc().id, ids[0]);
        assert_eq!(w.rt.state.doc().title, "Orçamento");
        let titles: Vec<&str> = w.rt.state.docs[..4]
            .iter()
            .map(|d| d.title.as_str())
            .collect();
        assert_eq!(titles, ["Orçamento", "Resumo", "Hidden", "Empty"]);
        for (doc, id) in w.rt.state.docs[..4].iter().zip(&ids) {
            assert_eq!(&doc.id, id);
            assert_eq!(doc.dir, Some(dir.clone()));
            assert_eq!((doc.sheet.frozen_rows, doc.sheet.frozen_cols), (1, 0));
        }
    }

    #[test]
    fn an_agent_imports_ods_and_xls_workbooks() {
        let mut w = Window::blank();
        let before = w.rt.state.docs.len();
        for (i, file) in ["workbook.ods", "workbook.xls"].into_iter().enumerate() {
            let src =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(file);
            let imported = w.agent("import_xlsx", json!({"path": src})).unwrap();
            assert!(
                imported["warning"]
                    .as_str()
                    .unwrap()
                    .contains("replaced")
            );
            let ids = imported["tables"].as_array().unwrap();
            assert_eq!(ids.len(), 4, "{file}");
            assert_eq!(w.rt.state.docs.len(), before + 4 * (i + 1), "{file}");
            assert_eq!(w.rt.state.doc().title, "Orçamento", "{file}");
            assert_eq!(w.input("B3"), "=SUM(B2:B2)*2", "{file}");
            assert_eq!(w.shown("B3"), "9", "{file}");
        }
    }

    #[test]
    fn failed_workbook_import_adds_no_tables() {
        let mut w = Window::blank();
        let before = w.rt.state.docs.len();
        assert!(
            w.agent("import_xlsx", json!({"path": "relative.xlsx"}))
                .unwrap_err()
                .contains("absolute spreadsheet")
        );
        assert!(
            w.agent("import_xlsx", json!({"path": "/tmp/not-a-workbook.csv"}))
                .unwrap_err()
                .contains("absolute spreadsheet")
        );
        let dir = std::env::temp_dir().join(format!("tablenote-xlsx-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.xlsx");
        std::fs::write(&bad, b"not a workbook").unwrap();
        assert!(w.agent("import_xlsx", json!({"path": bad})).is_err());
        assert!(w.agent("import_xlsx", json!({"path": dir.join("missing.xlsx")})).is_err());
        assert_eq!(w.rt.state.docs.len(), before);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn edits_to_a_table_off_screen_are_saved() {
        let dir = std::env::temp_dir().join(format!("tables-agent-{}", std::process::id()));
        let path = dir.join("prefs.json");
        let mut app = App::with(Prefs::at(&path));
        let (open, other) = (app.docs[0].id.clone(), app.docs[2].id.clone());
        let mut tx = rune::Tx::default();
        for (table, text) in [(&other, "theirs"), (&open, "ours")] {
            let args = json!({"table": table, "start": "H90", "rows": [[text]]});
            crate::agent::call(&mut app, "write_cells", args, &mut tx).unwrap();
        }
        assert_eq!(app.doc().id, open);
        app.save();
        let docs = store::load(&Prefs::at(&path)).unwrap();
        let input = |id: &str| {
            let doc = docs.iter().find(|d| d.id == id).unwrap();
            doc.sheet.input(pos("H90")).to_string()
        };
        assert_eq!(
            (input(&other), input(&open)),
            ("theirs".into(), "ours".into())
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dragging_down_near_an_edge_keeps_the_column() {
        let mut w = Window::blank();
        w.rt.update(|app, tx| app.change(tx, |s| s.set_freeze(0, 2)));
        w.frames(2);
        let zoom = w.rt.state.zoom_factor();
        let sheet = w.rt.state.sheet();
        let col = 7u32;
        let fw: f32 = (0..2).map(|c| sheet.width(c)).sum::<f32>() * zoom;
        let sx: f32 = (0..col).map(|c| sheet.width(c)).sum::<f32>() * zoom - fw;
        w.rt.update(|_, tx| {
            tx.scroll_to_instant(crate::grid::SCROLLER, sx, 0.0);
        });
        w.frames(3);
        assert!((w.rt.state.scroll.get()[0] - sx).abs() < 1.0);
        let [vx, _, vw, _] = w.rt.state.viewport;
        let p2 = Pos::new(col, 1);
        let p3 = Pos::new(col, 2);
        let y2 = crate::grid::cell_center(&w.rt.state, p2).1;
        let y3 = crate::grid::cell_center(&w.rt.state, p3).1;

        // Pointer 2px inside the first scrolling column beside the frozen columns.
        let left_x = vx + crate::grid::GUTTER + fw + 2.0;
        w.rt.pointer_move(left_x, y2);
        w.rt.pointer_down(left_x, y2);
        w.frames(1);
        w.rt.pointer_move(left_x, y3);
        w.frames(30);
        assert_eq!(w.rt.state.sel().active, p2);
        assert_eq!(w.rt.state.sel().far, p3, "dragging down jumped columns");
        assert_eq!(
            w.rt.state.scroll.get()[0],
            sx,
            "dragging down scrolled sideways"
        );
        w.rt.pointer_up(left_x, y3);
        w.frames(2);

        // Same when the pointer is 2px inside the right edge of the grid.
        let right_x = vx + vw - 2.0;
        w.rt.pointer_move(right_x, y2);
        w.rt.pointer_down(right_x, y2);
        w.frames(1);
        let start = w.rt.state.sel().active;
        assert_eq!(start.row, 1);
        w.rt.pointer_move(right_x, y3);
        w.frames(30);
        assert_eq!(w.rt.state.sel().active, start);
        assert_eq!(
            w.rt.state.sel().far,
            Pos::new(start.col, 2),
            "dragging down at the right edge jumped columns"
        );
        assert_eq!(
            w.rt.state.scroll.get()[0],
            sx,
            "dragging down at the right edge scrolled sideways"
        );
        w.rt.pointer_up(right_x, y3);
        w.frames(2);
    }
}

