//! Cell editing keys: line breaks and automatic bullet and numbered lists.

use rune::prefs::Prefs;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::app::App;
use crate::engine::Pos;

struct Window {
    rt: Runtime<App>,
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
    fn blank() -> Self {
        let app = crate::build(|| App::with(Prefs::memory()));
        let mut rt = app.headless_runtime((1180.0, 760.0), Env::new(false, 2.0));
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        rt.click("new");
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        Self { rt }
    }

    fn press(&mut self, key: Key, mods: Mods) {
        let mut event = KeyEvent::from(key);
        event.mods = mods;
        self.rt.key(event);
        self.rt.frame(1.0 / 60.0);
    }

    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => self.press(Key::Enter, Mods::NONE),
                '\t' => self.press(Key::Tab, Mods::NONE),
                _ => self.press(Key::Text(c.to_string()), Mods::NONE),
            }
        }
    }

    fn shift_enter(&mut self) {
        self.press(
            Key::Enter,
            Mods {
                shift: true,
                ..Mods::NONE
            },
        );
    }

    fn input(&self, name: &str) -> &str {
        self.rt.state.sheet().input(pos(name))
    }
}

#[test]
fn shift_enter_adds_a_line_break_and_wraps_the_cell() {
    let mut w = Window::blank();
    w.keys("line one");
    w.shift_enter();
    w.keys("line two\n");
    assert_eq!(w.input("A1"), "line one\nline two");
    assert!(w.rt.state.sheet().style(pos("A1")).wrap);
}

#[test]
fn shift_enter_inside_a_bullet_adds_the_next_bullet() {
    let mut w = Window::blank();
    w.keys("- one");
    w.shift_enter();
    w.keys("two\n");
    assert_eq!(w.input("A1"), "• one\n• two");
}

#[test]
fn shift_enter_continues_numbering() {
    let mut w = Window::blank();
    w.keys("1. first");
    w.shift_enter();
    w.keys("second");
    w.shift_enter();
    w.keys("third\n");
    assert_eq!(w.input("A1"), "1. first\n2. second\n3. third");
}

#[test]
fn shift_enter_on_an_empty_item_ends_the_list() {
    let mut w = Window::blank();
    w.keys("- one");
    w.shift_enter();
    w.shift_enter();
    w.keys("after\n");
    assert_eq!(w.input("A1"), "• one\nafter");
}

#[test]
fn dash_and_space_start_a_bullet_and_shift_enter_continues_it() {
    let mut w = Window::blank();
    w.keys("- milk");
    w.shift_enter();
    w.keys("bread\n");
    assert_eq!(w.input("A1"), "• milk\n• bread");
    assert!(w.rt.state.sheet().style(pos("A1")).wrap);
}

#[test]
fn a_dash_before_digits_stays_text() {
    let mut w = Window::blank();
    w.keys("-5\n");
    assert_eq!(w.input("A1"), "-5");
}

#[test]
fn numbered_items_increment_on_shift_enter() {
    let mut w = Window::blank();
    w.keys("1. first");
    w.shift_enter();
    w.keys("second");
    w.shift_enter();
    w.keys("third\n");
    assert_eq!(w.input("A1"), "1. first\n2. second\n3. third");
    assert!(w.rt.state.sheet().style(pos("A1")).wrap);
}

#[test]
fn return_commits_a_list_item_without_adding_another() {
    let mut w = Window::blank();
    w.keys("1. only\n");
    assert_eq!(w.input("A1"), "1. only");
}

#[test]
fn shift_enter_after_a_bare_number_starts_numbering() {
    let mut w = Window::blank();
    w.keys("1.");
    w.shift_enter();
    w.keys("second\n");
    assert_eq!(w.input("A1"), "1. \n2. second");
}
