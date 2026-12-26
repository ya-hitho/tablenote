//! Typing into a cell: the formula being written, pointing at cells to name them, and
//! completing function names.

use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::app::App;
use crate::engine::functions::{COMMON, FUNCTIONS, Function};
use crate::engine::parse::{self, Tok};
use crate::engine::refs::Reference;
use crate::engine::{Pos, Rect};
use crate::grid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Cell,
    Bar,
}

pub struct Editing {
    pub pos: Pos,
    pub place: Place,
    /// Started by typing over the cell, so arrow keys finish the entry instead of moving the
    /// caret.
    pub fresh: bool,
    /// The last reference written by pointing: where it starts and its text. The next one
    /// replaces it while the caret is still at its end.
    pointed: Option<(usize, String)>,
    /// The cells `pointed` names, from the first one pressed.
    point: (Pos, Pos),
    /// The highlighted completion.
    pub pick: usize,
}

impl Place {
    pub fn key(self) -> &'static str {
        match self {
            Self::Cell => "cell-input",
            Self::Bar => "bar-input",
        }
    }
}

impl App {
    /// Edits the active cell. `typed` replaces what it holds; `None` keeps it.
    pub fn begin_edit(&mut self, place: Place, typed: Option<&str>, tx: &mut Tx) {
        let pos = self.sel().active;
        self.popover = None;
        let text = typed.unwrap_or_else(|| self.sheet().input(pos)).to_string();
        let end = text.len();
        self.input = TextEdit::new(text);
        self.input.set_caret(end);
        self.doc_mut().sel = match self.sheet().merge_at(pos) {
            Some(m) => crate::store::Selection {
                active: m.min,
                far: m.max,
            },
            None => crate::store::Selection::cell(pos),
        };
        self.editing = Some(Editing {
            pos,
            place,
            fresh: typed.is_some(),
            pointed: None,
            point: (pos, pos),
            pick: 0,
        });
        grid::reveal(self, pos, tx);
        tx.focus(place.key(), false);
        tx.instant();
    }

    /// Keeps what was typed. Without an edit in progress, does nothing.
    pub fn commit(&mut self, tx: &mut Tx) {
        let Some(e) = self.editing.take() else { return };
        let text = tidy(&self.input.text);
        if text != self.sheet().input(e.pos) {
            self.change(tx, |s| s.enter(e.pos, &text));
        }
        tx.blur();
        tx.instant();
    }

    pub fn cancel_edit(&mut self, tx: &mut Tx) {
        self.editing = None;
        tx.blur();
        tx.instant();
    }

    fn caret(&self) -> usize {
        self.input.range().1
    }

    /// Whether pressing a cell now names it in the formula rather than selecting it.
    pub fn can_point(&self) -> bool {
        let Some(e) = &self.editing else { return false };
        let (text, caret) = (&self.input.text, self.caret());
        if !text.starts_with('=') || caret == 0 {
            return false;
        }
        if let Some((start, s)) = &e.pointed
            && caret == start + s.len()
            && text.get(*start..caret) == Some(s)
        {
            return true;
        }
        let before = text[..caret].trim_end().chars().next_back();
        let after = text[caret..].chars().next();
        before.is_some_and(|c| "=+-*/^&(,;<>:".contains(c))
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '$')
    }

    /// Writes the cells from `a` to `b` at the caret, over the ones last pointed at.
    pub fn point_at(&mut self, a: Pos, b: Pos, tx: &mut Tx) {
        let Some(e) = &mut self.editing else { return };
        let caret = self.input.range().1;
        let start = match &e.pointed {
            Some((start, s)) if caret == start + s.len() => *start,
            _ => caret,
        };
        let text = Rect::new(a, b).to_string();
        self.input.set_selection(start, caret);
        self.input.insert(&text);
        e.pointed = Some((start, text));
        e.point = (a, b);
        tx.focus(e.place.key(), false);
    }

    /// Function names starting with the word at the caret.
    pub fn completions(&self) -> Vec<&'static Function> {
        if self.editing.is_none() || !self.input.text.starts_with('=') {
            return Vec::new();
        }
        let word = word_before(&self.input.text[..self.caret()]).to_ascii_uppercase();
        if word.is_empty()
            || !word.starts_with(|c: char| c.is_ascii_alphabetic())
            || self.input.text[self.caret()..].starts_with('(')
        {
            return Vec::new();
        }
        let mut found: Vec<_> = FUNCTIONS
            .iter()
            .filter(|f| f.name.starts_with(&word))
            .collect();
        found.sort_by_key(|f| {
            COMMON
                .iter()
                .position(|c| *c == f.name)
                .unwrap_or(COMMON.len())
        });
        found.truncate(7);
        found
    }

    /// The function whose arguments the caret is among.
    pub fn signature(&self) -> Option<&'static Function> {
        self.editing.as_ref()?;
        let head = self.input.text.get(..self.caret())?.strip_prefix('=')?;
        let mut open: Vec<Option<String>> = Vec::new();
        let mut last = None;
        for t in parse::tokenize(head).0 {
            match t.tok {
                Tok::Open => open.push(last.take()),
                Tok::Close => {
                    open.pop();
                }
                Tok::Name(n) => {
                    last = Some(n);
                    continue;
                }
                _ => {}
            }
            last = None;
        }
        let name = open.into_iter().rev().flatten().next()?;
        FUNCTIONS.iter().find(|f| f.name == name)
    }

    pub fn complete(&mut self, f: &Function, tx: &mut Tx) {
        let caret = self.caret();
        let start = caret - word_before(&self.input.text[..caret]).len();
        self.input.set_selection(start, caret);
        self.input.insert(&format!("{}(", f.name));
        if let Some(e) = &mut self.editing {
            e.pick = 0;
            tx.focus(e.place.key(), false);
        }
    }

    /// Keys while a cell is being edited, before the text field sees them.
    pub fn edit_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let place = self.editing.as_ref().map(|e| e.place);
        let plain_mods = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
        if place == Some(Place::Cell)
            && plain_mods
            && matches!(&ev.key, Key::Text(t) if t == " ")
            && self.dash_to_bullet()
        {
            return true;
        }
        let options = self.completions();
        let can_point = self.can_point();
        let Some(e) = &mut self.editing else {
            return false;
        };
        let pick = e.pick.min(options.len().saturating_sub(1));
        let arrow = grid::arrow(&ev.key);
        match &ev.key {
            Key::Escape => self.cancel_edit(tx),
            Key::Enter | Key::Tab if !options.is_empty() && !ev.mods.shift => {
                self.complete(options[pick], tx)
            }
            Key::Enter if ev.mods.shift && place == Some(Place::Cell) => {
                if self.newline_in_list() {
                    return true;
                }
                return false;
            }
            Key::Enter if place == Some(Place::Cell) => {
                self.commit(tx);
                self.next_row(false, tx);
            }
            Key::Enter => {
                self.commit(tx);
                self.next_row(ev.mods.shift, tx);
            }
            Key::Tab => {
                self.commit(tx);
                self.next_col(ev.mods.shift, tx);
            }
            Key::Down if !options.is_empty() => e.pick = (pick + 1) % options.len(),
            Key::Up if !options.is_empty() => e.pick = (pick + options.len() - 1) % options.len(),
            Key::Function(2) => e.fresh = !e.fresh,
            Key::Function(4) => self.cycle_absolute(),
            _ if arrow.is_some()
                && e.fresh
                && e.place == Place::Cell
                && !ev.mods.cmd
                && !ev.mods.alt =>
            {
                let step = arrow.expect("checked by the guard");
                if can_point {
                    let continuing = e.pointed.is_some();
                    let (a, b) = if continuing { e.point } else { (e.pos, e.pos) };
                    let sheet = self.sheet();
                    let to = grid::step(sheet, b, step);
                    self.point_at(if ev.mods.shift && continuing { a } else { to }, to, tx);
                    grid::reveal(self, to, tx);
                } else if self.input.text.starts_with('=') {
                    return false;
                } else {
                    self.commit(tx);
                    self.go(step, false, tx);
                }
            }
            _ => {
                e.pick = 0;
                return false;
            }
        }
        true
    }

    /// Replaces a line's leading `-` with a bullet when Space follows it.
    fn dash_to_bullet(&mut self) -> bool {
        let (a, b) = self.input.range();
        if a != b || a == 0 {
            return false;
        }
        let text = &self.input.text;
        if text.starts_with('=') {
            return false;
        }
        let line_start = text[..a].rfind('\n').map_or(0, |i| i + 1);
        let Some(indent) = text[line_start..a].strip_suffix('-') else {
            return false;
        };
        if !indent.chars().all(|c| c == ' ' || c == '\t') {
            return false;
        }
        let line_end = text[a..].find('\n').map_or(text.len(), |i| a + i);
        if a != line_end {
            return false;
        }
        self.input.set_selection(a - 1, a);
        self.input.insert("• ");
        true
    }

    /// The list marker on the caret's line and its span, when the caret can continue it.
    fn list_at_caret(&self) -> Option<(usize, usize, ListMarker, usize)> {
        let (a, b) = self.input.range();
        if a != b {
            return None;
        }
        let text = &self.input.text;
        if text.starts_with('=') {
            return None;
        }
        let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
        let end = text[a..].find('\n').map_or(text.len(), |i| a + i);
        let marker = ListMarker::parse(&text[start..end])?;
        let content = start + marker.content_start;
        if a < content {
            return None;
        }
        Some((start, end, marker, content))
    }

    /// Shift+Enter breaks a list item into the next bullet or number.
    fn newline_in_list(&mut self) -> bool {
        let Some((start, end, marker, content)) = self.list_at_caret() else {
            return false;
        };
        if content == end {
            let bare_number = !self.input.text[start..end].ends_with([' ', '\t']);
            if bare_number {
                let next = marker.next(&self.input.text[start..start + marker.indent]);
                self.input.insert(&format!(" {next}"));
                return true;
            }
            self.input.set_selection(start, end);
            self.input.insert("");
            return true;
        }
        let next = marker.next(&self.input.text[start..start + marker.indent]);
        self.input.insert(&next);
        true
    }

    /// F4 steps the reference at the caret through `A1`, `$A$1`, `A$1`, `$A1`.
    fn cycle_absolute(&mut self) {
        let caret = self.caret();
        let found = parse::references(&self.input.text)
            .into_iter()
            .find(|(_, s)| s.start <= caret && caret <= s.end);
        let Some((mut r, span)) = found else { return };
        let next = |col: bool, row: bool| match (col, row) {
            (false, false) => (true, true),
            (true, true) => (false, true),
            (false, true) => (true, false),
            (true, false) => (false, false),
        };
        let abs = |r: &Reference| {
            (
                r.start.col.is_some_and(|a| a.abs),
                r.start.row.is_some_and(|a| a.abs),
            )
        };
        let (col, row) = next(abs(&r).0, abs(&r).1);
        for corner in [Some(&mut r.start), r.end.as_mut()].into_iter().flatten() {
            if let Some(a) = &mut corner.col {
                a.abs = col;
            }
            if let Some(a) = &mut corner.row {
                a.abs = row;
            }
        }
        self.input.set_selection(span.start, span.end);
        self.input.insert(&r.to_string());
    }
}

enum ListKind {
    Bullet,
    Number(u64),
}

struct ListMarker {
    indent: usize,
    content_start: usize,
    kind: ListKind,
}

impl ListMarker {
    fn parse(line: &str) -> Option<Self> {
        let indent = line
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        let rest = &line[indent..];
        let (kind, prefix, after) = if let Some(after) = rest.strip_prefix('•') {
            (ListKind::Bullet, "•".len(), after)
        } else if let Some(after) = rest.strip_prefix('-') {
            (ListKind::Bullet, 1, after)
        } else {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            (ListKind::Number(rest[..digits].parse().ok()?), digits + 1, rest[digits..].strip_prefix('.')?)
        };
        if !after.is_empty() && !after.starts_with([' ', '\t']) {
            return None;
        }
        let spaces = after
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        Some(Self {
            indent,
            content_start: indent + prefix + spaces,
            kind,
        })
    }

    fn next(&self, indent: &str) -> String {
        let marker = match self.kind {
            ListKind::Bullet => "• ".to_string(),
            ListKind::Number(n) => format!("{}. ", n.saturating_add(1)),
        };
        format!("\n{indent}{marker}")
    }
}

fn word_before(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '.')
        .last()
        .map_or(text.len(), |(i, _)| i);
    &text[start..]
}

/// Capitalizes a formula's names and references, and closes parentheses left open at its end.
pub fn tidy(input: &str) -> String {
    let Some(body) = input.strip_prefix('=').filter(|b| !b.trim().is_empty()) else {
        return input.into();
    };
    let (tokens, complete) = parse::tokenize(body);
    if !complete {
        return input.into();
    }
    let mut out = String::from("=");
    let mut last = 0;
    let mut open = 0usize;
    for t in tokens {
        out.push_str(&body[last..t.span.start]);
        last = t.span.end;
        match &t.tok {
            Tok::Ref(r) => out.push_str(&r.to_string()),
            Tok::Name(n) => out.push_str(n),
            _ => out.push_str(&body[t.span]),
        }
        match t.tok {
            Tok::Open => open += 1,
            Tok::Close => open = open.saturating_sub(1),
            _ => {}
        }
    }
    out.push_str(&body[last..]);
    out.extend(std::iter::repeat_n(')', open));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_formulas_are_tidied() {
        assert_eq!(tidy("=sum(a1:b2"), "=SUM(A1:B2)");
        assert_eq!(
            tidy("=if(a1>1, \"yes (ok\", round(b$2"),
            "=IF(A1>1, \"yes (ok\", ROUND(B$2))"
        );
        assert_eq!(tidy("=\"open"), "=\"open");
        assert_eq!(tidy("sum(a1"), "sum(a1");
    }
}
