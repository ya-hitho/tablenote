//! Evaluates one formula against already computed cells, and works out how its result reads.

use std::cell::Cell;
use std::collections::BTreeMap;

use super::functions;
use super::parse::{Expr, Op};
use super::refs::{Pos, Rect};
use super::value::{ErrorKind, Format, Value};

/// A cell's result and the format it shows in when the user hasn't chosen one.
#[derive(Clone, Debug, PartialEq)]
pub struct Computed {
    pub value: Value,
    pub format: Format,
}

pub type Values = BTreeMap<Pos, Computed>;

pub struct Env<'a> {
    pub values: &'a Values,
    /// One past the last row and column holding anything, bounding `A:A`.
    pub used: (u32, u32),
    /// The formula's own cell.
    pub at: Pos,
    /// The local date and time as a serial.
    pub now: f64,
    pub seed: &'a Cell<u64>,
}

/// A function argument: ranges stay ranges so functions can treat blanks and text in them as
/// spreadsheets do.
#[derive(Clone, Debug)]
pub enum Arg {
    Val(Value),
    Range(Rect),
    Missing,
}

pub type Res<T> = Result<T, ErrorKind>;

impl Env<'_> {
    pub fn get(&self, p: Pos) -> Value {
        self.values
            .get(&p)
            .map_or(Value::Empty, |c| c.value.clone())
    }

    /// The rect cut to the part of the sheet in use.
    pub fn clip(&self, r: Rect) -> Option<Rect> {
        let (cols, rows) = self.used;
        (r.min.col < cols && r.min.row < rows).then(|| Rect {
            min: r.min,
            max: Pos::new(r.max.col.min(cols - 1), r.max.row.min(rows - 1)),
        })
    }

    /// The non-empty cells in a rect, column by column.
    pub fn filled(&self, r: Rect) -> impl Iterator<Item = (Pos, &Value)> {
        self.clip(r).into_iter().flat_map(move |r| {
            (r.min.col..=r.max.col).flat_map(move |c| {
                self.values
                    .range(Pos::new(c, r.min.row)..=Pos::new(c, r.max.row))
                    .filter(|(_, v)| v.value != Value::Empty)
                    .map(|(p, v)| (*p, &v.value))
            })
        })
    }

    pub fn eval(&self, e: &Expr) -> Value {
        self.try_eval(e).unwrap_or_else(Value::Err)
    }

    pub fn arg(&self, e: &Expr) -> Arg {
        match e {
            Expr::Missing => Arg::Missing,
            Expr::Ref(r) => Arg::Range(r.rect()),
            e => Arg::Val(self.eval(e)),
        }
    }

    pub fn scalar(&self, a: &Arg) -> Value {
        match a {
            Arg::Val(v) => v.clone(),
            Arg::Missing => Value::Empty,
            Arg::Range(r) if r.is_single() => self.get(r.min),
            Arg::Range(_) => Value::Err(ErrorKind::Value),
        }
    }

    fn try_eval(&self, e: &Expr) -> Res<Value> {
        Ok(match e {
            Expr::Num(n) => Value::Num(*n),
            Expr::Str(s) => Value::text(s.as_str()),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Err(e) => Value::Err(*e),
            Expr::Missing => Value::Empty,
            Expr::Ref(_) => self.scalar(&self.arg(e)),
            Expr::Neg(a) => Value::num(-self.eval(a).as_num()?),
            Expr::Plus(a) => self.eval(a),
            Expr::Percent(a) => Value::num(self.eval(a).as_num()? / 100.0),
            Expr::Binary(op, a, b) => self.binary(*op, &self.eval(a), &self.eval(b))?,
            Expr::Call(name, args) => functions::call(self, name, args)?,
        })
    }

    fn binary(&self, op: Op, a: &Value, b: &Value) -> Res<Value> {
        for v in [a, b] {
            if let Value::Err(e) = v {
                return Err(*e);
            }
        }
        Ok(match op {
            Op::Add => Value::num(a.as_num()? + b.as_num()?),
            Op::Sub => Value::num(a.as_num()? - b.as_num()?),
            Op::Mul => Value::num(a.as_num()? * b.as_num()?),
            Op::Div => {
                let d = b.as_num()?;
                if d == 0.0 {
                    a.as_num()?;
                    return Err(ErrorKind::Div0);
                }
                Value::num(a.as_num()? / d)
            }
            Op::Pow => Value::num(a.as_num()?.powf(b.as_num()?)),
            Op::Concat => Value::text(format!("{}{}", a.as_text()?, b.as_text()?)),
            Op::Eq => Value::Bool(a.compare(b).is_eq()),
            Op::Ne => Value::Bool(a.compare(b).is_ne()),
            Op::Lt => Value::Bool(a.compare(b).is_lt()),
            Op::Le => Value::Bool(a.compare(b).is_le()),
            Op::Gt => Value::Bool(a.compare(b).is_gt()),
            Op::Ge => Value::Bool(a.compare(b).is_ge()),
        })
    }

    /// The format a formula's result takes from the cells it reads: a sum of dollars is dollars.
    pub fn format_of(&self, e: &Expr) -> Format {
        use Format::{Accounting, Auto, Currency, Date, Percent, Text};
        let or = |a: Format, b: Format| if a == Auto { b } else { a };
        let is_money = |f: Format| matches!(f, Currency | Accounting);
        let money = |a: Format, b: Format| {
            if a == Accounting || b == Accounting {
                Accounting
            } else {
                Currency
            }
        };
        match e {
            Expr::Ref(r) => self.range_format(r.rect()),
            Expr::Neg(a) | Expr::Plus(a) => self.format_of(a),
            Expr::Percent(_) => Percent,
            Expr::Binary(op, a, b) => {
                let (a, b) = (self.format_of(a), self.format_of(b));
                match op {
                    Op::Sub if a == Date && b == Date => Auto,
                    Op::Add | Op::Sub => or(a, b),
                    Op::Mul if is_money(a) || is_money(b) => money(a, b),
                    Op::Mul if a == Percent => b,
                    Op::Mul if b == Percent => a,
                    Op::Mul => or(a, b),
                    Op::Div if a == b => Auto,
                    Op::Div | Op::Pow => a,
                    _ => Auto,
                }
            }
            Expr::Call(name, args) => {
                let first = |from: usize, to: usize| {
                    args.iter()
                        .take(to)
                        .skip(from)
                        .map(|a| self.format_of(a))
                        .find(|f| *f != Auto)
                        .unwrap_or(Auto)
                };
                match name.as_str() {
                    "SUM" | "AVERAGE" | "MIN" | "MAX" | "MEDIAN" | "MODE" | "IFERROR" | "IFNA" => {
                        first(0, args.len())
                    }
                    "ROUND" | "ROUNDUP" | "ROUNDDOWN" | "CEILING" | "FLOOR" | "INT" | "TRUNC"
                    | "ABS" | "LARGE" | "SMALL" | "STDEV" | "SUMIFS" | "AVERAGEIFS" | "MINIFS"
                    | "MAXIFS" | "INDEX" => first(0, 1),
                    "SUMIF" | "AVERAGEIF" => first(if args.len() > 2 { 2 } else { 0 }, args.len()),
                    "SUMPRODUCT" if first(0, args.len()) != Auto => {
                        let all: Vec<_> = args.iter().map(|a| self.format_of(a)).collect();
                        if all.contains(&Accounting) {
                            Accounting
                        } else if all.contains(&Currency) {
                            Currency
                        } else {
                            Auto
                        }
                    }
                    "IF" => first(1, 3),
                    "CHOOSE" | "IFS" => first(1, 2),
                    "XLOOKUP" => first(2, 3),
                    "VLOOKUP" => match (args.get(1), args.get(2)) {
                        (Some(Expr::Ref(r)), Some(Expr::Num(n))) if *n >= 1.0 => {
                            let r = r.rect();
                            let col = r.min.col + *n as u32 - 1;
                            self.range_format(Rect::new(
                                Pos::new(col, r.min.row),
                                Pos::new(col, r.max.row),
                            ))
                        }
                        _ => Auto,
                    },
                    "TODAY" | "NOW" | "DATE" | "EDATE" | "EOMONTH" => Date,
                    "PMT" | "FV" | "PV" | "NPV" => Currency,
                    _ => Auto,
                }
            }
            _ => Auto,
        }
        .pipe(|f| if f == Text { Auto } else { f })
    }

    /// The first format found near the top of a range, which is enough for a column of like values.
    fn range_format(&self, r: Rect) -> Format {
        self.filled(r)
            .take(8)
            .filter_map(|(p, _)| self.values.get(&p))
            .filter(|c| matches!(c.value, Value::Num(_)))
            .map(|c| c.format)
            .find(|f| *f != Format::Auto)
            .unwrap_or_default()
    }
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl Pipe for Format {}
