//! Cell positions, rectangles, and A1-style references as they appear in formula text.

use std::fmt;

/// The largest sheet a reference may name.
pub const MAX_ROWS: u32 = 100_000;
pub const MAX_COLS: u32 = 702;

/// A cell's zero-based position. Ordered by column first, so a column range is one contiguous
/// slice of a `BTreeMap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub col: u32,
    pub row: u32,
}

impl Pos {
    pub const fn new(col: u32, row: u32) -> Self {
        Self { col, row }
    }
}

impl fmt::Display for Pos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", col_name(self.col), self.row + 1)
    }
}

/// An inclusive rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub min: Pos,
    pub max: Pos,
}

impl Rect {
    pub fn new(a: Pos, b: Pos) -> Self {
        Self {
            min: Pos::new(a.col.min(b.col), a.row.min(b.row)),
            max: Pos::new(a.col.max(b.col), a.row.max(b.row)),
        }
    }

    pub fn cell(p: Pos) -> Self {
        Self { min: p, max: p }
    }

    pub fn cols(&self) -> u32 {
        self.max.col - self.min.col + 1
    }

    pub fn rows(&self) -> u32 {
        self.max.row - self.min.row + 1
    }

    pub fn contains(&self, p: Pos) -> bool {
        (self.min.col..=self.max.col).contains(&p.col)
            && (self.min.row..=self.max.row).contains(&p.row)
    }

    pub fn is_single(&self) -> bool {
        self.min == self.max
    }

    /// Every position, row by row.
    pub fn iter(&self) -> impl Iterator<Item = Pos> + use<> {
        let r = *self;
        (r.min.row..=r.max.row)
            .flat_map(move |row| (r.min.col..=r.max.col).map(move |col| Pos::new(col, row)))
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_single() {
            write!(f, "{}", self.min)
        } else {
            write!(f, "{}:{}", self.min, self.max)
        }
    }
}

/// `0 -> A`, `25 -> Z`, `26 -> AA`.
pub fn col_name(mut col: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.iter().rev().map(|&b| b as char).collect()
}

pub fn col_index(name: &str) -> Option<u32> {
    if name.is_empty() || name.len() > 3 {
        return None;
    }
    let mut n = 0u32;
    for b in name.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        n = n * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1;
    }
    (n <= MAX_COLS).then(|| n - 1)
}

/// One coordinate of a reference: `$` makes it absolute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    pub at: u32,
    pub abs: bool,
}

/// One corner of a reference. `A:A` has no rows and `1:1` has no columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corner {
    pub col: Option<Axis>,
    pub row: Option<Axis>,
}

/// A reference as written: `B2`, `$B$2:C9`, `A:A`, or `3:4`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference {
    pub start: Corner,
    pub end: Option<Corner>,
}

impl Reference {
    /// The cells it names, open sides running to the sheet's edge.
    pub fn rect(&self) -> Rect {
        let end = self.end.unwrap_or(self.start);
        let lo = |a: Option<Axis>| a.map_or(0, |a| a.at);
        let hi = |a: Option<Axis>, max: u32| a.map_or(max - 1, |a| a.at);
        Rect::new(
            Pos::new(lo(self.start.col), lo(self.start.row)),
            Pos::new(hi(end.col, MAX_COLS), hi(end.row, MAX_ROWS)),
        )
    }

    /// Moves the relative coordinates, as copying a formula does. `None` once any leaves the sheet.
    pub fn shifted(&self, dcol: i64, drow: i64) -> Option<Self> {
        let axis = |a: Option<Axis>, d: i64, max: u32| match a {
            Some(a) if !a.abs => {
                let at = i64::from(a.at) + d;
                (0..i64::from(max)).contains(&at).then_some(Some(Axis {
                    at: at as u32,
                    abs: false,
                }))
            }
            other => Some(other),
        };
        let corner = |c: Corner| {
            Some(Corner {
                col: axis(c.col, dcol, MAX_COLS)?,
                row: axis(c.row, drow, MAX_ROWS)?,
            })
        };
        Some(Self {
            start: corner(self.start)?,
            end: match self.end {
                Some(c) => Some(corner(c)?),
                None => None,
            },
        })
    }

    /// Follows the cells it names as rows or columns are inserted or deleted. `None` when every
    /// cell it named is gone.
    pub fn spliced(&self, edit: Splice) -> Option<Self> {
        let pick = |c: Corner| if edit.cols { c.col } else { c.row };
        let put = |mut c: Corner, at: u32| {
            let axis = if edit.cols { &mut c.col } else { &mut c.row };
            if let Some(a) = axis {
                a.at = at;
            }
            c
        };
        let Some(a) = pick(self.start) else {
            return Some(*self);
        };
        let Some(end) = self.end else {
            return edit.moved(a.at).map(|at| Self {
                start: put(self.start, at),
                end: None,
            });
        };
        let Some(b) = pick(end) else {
            return Some(*self);
        };
        let (lo, hi) = (a.at.min(b.at), a.at.max(b.at));
        let (lo, hi) = match edit.count {
            n if n >= 0 => (edit.moved(lo)?, edit.moved(hi)?),
            n => {
                let gone_end = edit.at + n.unsigned_abs() as u32;
                if lo >= edit.at && hi < gone_end {
                    return None;
                }
                (
                    edit.moved(lo).unwrap_or(edit.at),
                    edit.moved(hi).unwrap_or(edit.at.wrapping_sub(1)),
                )
            }
        };
        let (s, e) = if a.at <= b.at { (lo, hi) } else { (hi, lo) };
        Some(Self {
            start: put(self.start, s),
            end: Some(put(end, e)),
        })
    }
}

/// Rows or columns inserted (`count > 0`) before `at`, or deleted (`count < 0`) from `at` on.
#[derive(Clone, Copy, Debug)]
pub struct Splice {
    pub cols: bool,
    pub at: u32,
    pub count: i64,
}

impl Splice {
    /// Where index `i` lands, or `None` if it was deleted.
    pub fn moved(&self, i: u32) -> Option<u32> {
        if i < self.at {
            return Some(i);
        }
        if self.count < 0 && i64::from(i) < i64::from(self.at) - self.count {
            return None;
        }
        Some((i64::from(i) + self.count) as u32)
    }

    pub fn moved_pos(&self, p: Pos) -> Option<Pos> {
        if self.cols {
            Some(Pos::new(self.moved(p.col)?, p.row))
        } else {
            Some(Pos::new(p.col, self.moved(p.row)?))
        }
    }
}

impl fmt::Display for Corner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(c) = self.col {
            write!(f, "{}{}", if c.abs { "$" } else { "" }, col_name(c.at))?;
        }
        if let Some(r) = self.row {
            write!(f, "{}{}", if r.abs { "$" } else { "" }, r.at + 1)?;
        }
        Ok(())
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.start)?;
        if let Some(end) = self.end {
            write!(f, ":{end}")?;
        }
        Ok(())
    }
}
