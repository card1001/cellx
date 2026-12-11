//! Measures: named aggregate expressions in a small DAX subset
//! (`docs/design/data-model.md` §5).
//!
//! ```text
//! measure := expr
//! expr    := term (('+'|'-') term)*
//! term    := factor (('*'|'/') factor)*
//! factor  := number | '[' measure ']' | function | '(' expr ')' | '-' factor
//! function:= SUM(t[c]) | AVERAGE(t[c]) | MIN(t[c]) | MAX(t[c]) | COUNT(t[c])
//!          | COUNTROWS(t) | DISTINCTCOUNT(t[c]) | DISTINCTCOUNTNOBLANK(t[c])
//!          | DIVIDE(expr, expr [, expr]) | CALCULATE(expr [, filter]*) | BLANK()
//! filter  := t[c] op constant | t[c] IN { constant, … } | ALL(t) | ALL(t[c])
//! ```
//!
//! A measure is split into **aggregate items** (`SUM(sales[amount])` under
//! the CALCULATE filters around it), each computed by SQL over its column's
//! table joined along the relationships, and the **arithmetic** on top,
//! worked out per cell afterwards with DAX's blank rules (blank + 5 = 5,
//! blank × 5 = blank, `DIVIDE` by zero or blank gives the alternate result).
//!
//! The filter context of a cell is the pivot's row and column items, its
//! report filters and a card's condition. A CALCULATE column condition
//! replaces the context's condition on the same column, `ALL(t[c])` removes
//! it and `ALL(t)` removes every condition on `t` and the tables `t` reaches
//! (DAX's expanded table). An item whose row field condition was removed is
//! computed without grouping by that field and repeats over its items.

use std::collections::{HashMap, HashSet};

use crate::data::ColumnKind;
use crate::error::{CellxError, Result};
use crate::extras::DateGroup;
use crate::model::Measure;
use crate::objects::key_text;
use crate::value::Scalar;
use crate::workbook::Workbook;

// ------------------------------------------------------------------ syntax

#[derive(Clone, Debug, PartialEq)]
pub enum MeasureExpr {
    Number(f64),
    Blank,
    /// `[name]`: another measure.
    Measure(String),
    Neg(Box<MeasureExpr>),
    Binary(BinOp, Box<MeasureExpr>, Box<MeasureExpr>),
    /// `SUM(t[c])` …; `column` is `None` only for `COUNTROWS(t)`.
    Aggregate {
        func: AggFunc,
        table: String,
        column: Option<String>,
    },
    Divide(Box<MeasureExpr>, Box<MeasureExpr>, Option<Box<MeasureExpr>>),
    Calculate(Box<MeasureExpr>, Vec<FilterArg>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AggFunc {
    Sum,
    Average,
    Min,
    Max,
    Count,
    CountRows,
    DistinctCount,
    DistinctCountNoBlank,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FilterArg {
    Compare {
        table: String,
        column: String,
        op: CompareOp,
        value: Constant,
    },
    In {
        table: String,
        column: String,
        values: Vec<Constant>,
    },
    AllTable(String),
    AllColumn {
        table: String,
        column: String,
    },
}

impl FilterArg {
    /// The column a condition sets (not `ALL`).
    fn condition_column(&self) -> Option<(&str, &str)> {
        match self {
            FilterArg::Compare { table, column, .. } | FilterArg::In { table, column, .. } => {
                Some((table, column))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CompareOp {
    fn sql(self) -> &'static str {
        match self {
            CompareOp::Eq => "=",
            CompareOp::Ne => "<>",
            CompareOp::Lt => "<",
            CompareOp::Le => "<=",
            CompareOp::Gt => ">",
            CompareOp::Ge => ">=",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Constant {
    Number(f64),
    Text(String),
    Bool(bool),
    Date(i32, u32, u32),
    Blank,
}

/// A syntax error and where it is (a character index into the expression).
#[derive(Clone, Debug, PartialEq)]
pub struct MeasureParseError {
    pub position: usize,
    pub message: String,
}

impl MeasureParseError {
    fn into_error(self, what: &str) -> CellxError {
        CellxError::Bridge(format!(
            "{what} {}번째 글자: {}",
            self.position + 1,
            self.message
        ))
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    /// `'table name'`
    Quoted(String),
    /// `[column]` or `[measure]`
    Bracket(String),
    LParen,
    RParen,
    LBrace,
    RBrace,
    Comma,
    Plus,
    Minus,
    Star,
    Slash,
    Cmp(CompareOp),
    End,
}

fn perr(position: usize, message: impl Into<String>) -> MeasureParseError {
    MeasureParseError {
        position,
        message: message.into(),
    }
}

fn lex(src: &str) -> std::result::Result<Vec<(Tok, usize)>, MeasureParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    // A closing quote character with `qq` as its escape.
    let quoted = |i: &mut usize, close: char| -> Option<String> {
        let mut s = String::new();
        *i += 1;
        while *i < chars.len() {
            if chars[*i] == close {
                if chars.get(*i + 1) == Some(&close) {
                    s.push(close);
                    *i += 2;
                    continue;
                }
                *i += 1;
                return Some(s);
            }
            s.push(chars[*i]);
            *i += 1;
        }
        None
    };
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let tok = match c {
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            '{' => Tok::LBrace,
            '}' => Tok::RBrace,
            ',' => Tok::Comma,
            '+' => Tok::Plus,
            '-' => Tok::Minus,
            '*' => Tok::Star,
            '/' => Tok::Slash,
            '=' => {
                if chars.get(i + 1) == Some(&'=') {
                    return Err(perr(i, "'=='는 지원하지 않습니다. '='를 쓰세요"));
                }
                Tok::Cmp(CompareOp::Eq)
            }
            '<' => match chars.get(i + 1) {
                Some('=') => {
                    i += 1;
                    Tok::Cmp(CompareOp::Le)
                }
                Some('>') => {
                    i += 1;
                    Tok::Cmp(CompareOp::Ne)
                }
                _ => Tok::Cmp(CompareOp::Lt),
            },
            '>' => match chars.get(i + 1) {
                Some('=') => {
                    i += 1;
                    Tok::Cmp(CompareOp::Ge)
                }
                _ => Tok::Cmp(CompareOp::Gt),
            },
            '"' => {
                let s = quoted(&mut i, '"').ok_or_else(|| perr(start, "닫는 \"가 없습니다"))?;
                out.push((Tok::Str(s), start));
                continue;
            }
            '\'' => {
                let s = quoted(&mut i, '\'').ok_or_else(|| perr(start, "닫는 '가 없습니다"))?;
                out.push((Tok::Quoted(s), start));
                continue;
            }
            '[' => {
                let s = quoted(&mut i, ']').ok_or_else(|| perr(start, "닫는 ]가 없습니다"))?;
                if s.trim().is_empty() {
                    return Err(perr(start, "[ ] 안에 이름이 없습니다"));
                }
                out.push((Tok::Bracket(s), start));
                continue;
            }
            c if c.is_ascii_digit()
                || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) =>
            {
                let mut j = i;
                while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.') {
                    j += 1;
                }
                if j < chars.len() && (chars[j] == 'e' || chars[j] == 'E') {
                    let mut k = j + 1;
                    if k < chars.len() && (chars[k] == '+' || chars[k] == '-') {
                        k += 1;
                    }
                    if k < chars.len() && chars[k].is_ascii_digit() {
                        while k < chars.len() && chars[k].is_ascii_digit() {
                            k += 1;
                        }
                        j = k;
                    }
                }
                let text: String = chars[i..j].iter().collect();
                let n: f64 = text
                    .parse()
                    .map_err(|_| perr(start, format!("숫자가 올바르지 않습니다: {text}")))?;
                i = j;
                out.push((Tok::Num(n), start));
                continue;
            }
            c if c.is_alphabetic() || c == '_' => {
                let mut j = i;
                while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                let s: String = chars[i..j].iter().collect();
                i = j;
                out.push((Tok::Ident(s), start));
                continue;
            }
            other => return Err(perr(i, format!("알 수 없는 글자: {other}"))),
        };
        i += 1;
        out.push((tok, start));
    }
    out.push((Tok::End, chars.len()));
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    at: usize,
}

type PResult<T> = std::result::Result<T, MeasureParseError>;

const FUNCTIONS: &str = "SUM, AVERAGE, MIN, MAX, COUNT, COUNTROWS, DISTINCTCOUNT, DISTINCTCOUNTNOBLANK, DIVIDE, CALCULATE, BLANK";

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.at].0
    }

    fn peek2(&self) -> &Tok {
        &self.toks[(self.at + 1).min(self.toks.len() - 1)].0
    }

    fn pos(&self) -> usize {
        self.toks[self.at].1
    }

    fn next(&mut self) -> Tok {
        let t = self.toks[self.at].0.clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        t
    }

    fn expect(&mut self, tok: Tok, what: &str) -> PResult<()> {
        if *self.peek() == tok {
            self.next();
            Ok(())
        } else {
            Err(perr(self.pos(), format!("{what}이(가) 와야 합니다")))
        }
    }

    fn expr(&mut self) -> PResult<MeasureExpr> {
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => return Ok(left),
            };
            self.next();
            let right = self.term()?;
            left = MeasureExpr::Binary(op, Box::new(left), Box::new(right));
        }
    }

    fn term(&mut self) -> PResult<MeasureExpr> {
        let mut left = self.factor()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                _ => return Ok(left),
            };
            self.next();
            let right = self.factor()?;
            left = MeasureExpr::Binary(op, Box::new(left), Box::new(right));
        }
    }

    fn factor(&mut self) -> PResult<MeasureExpr> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Num(n) => {
                self.next();
                Ok(MeasureExpr::Number(n))
            }
            Tok::Minus => {
                self.next();
                Ok(MeasureExpr::Neg(Box::new(self.factor()?)))
            }
            Tok::Plus => {
                self.next();
                self.factor()
            }
            Tok::LParen => {
                self.next();
                let e = self.expr()?;
                self.expect(Tok::RParen, "')'")?;
                Ok(e)
            }
            Tok::Bracket(name) => {
                self.next();
                Ok(MeasureExpr::Measure(name.trim().to_string()))
            }
            Tok::Ident(name) if *self.peek2() == Tok::LParen => {
                self.next();
                self.function(&name, pos)
            }
            Tok::Ident(_) | Tok::Quoted(_) if matches!(self.peek2(), Tok::Bracket(_)) => {
                Err(perr(pos, "열은 SUM 같은 집계 함수 안에서만 쓸 수 있습니다"))
            }
            Tok::Ident(name) => Err(perr(pos, format!("알 수 없는 이름: {name}"))),
            Tok::End => Err(perr(pos, "식이 끝났습니다. 값이 와야 합니다")),
            _ => Err(perr(pos, "값이 와야 합니다")),
        }
    }

    fn table_name(&mut self) -> PResult<String> {
        match self.next() {
            Tok::Ident(s) | Tok::Quoted(s) => Ok(s),
            _ => Err(perr(
                self.toks[self.at.saturating_sub(1)].1,
                "표 이름이 와야 합니다",
            )),
        }
    }

    fn column_ref(&mut self) -> PResult<(String, String)> {
        let pos = self.pos();
        let table = self
            .table_name()
            .map_err(|_| perr(pos, "표[열]이 와야 합니다"))?;
        match self.next() {
            Tok::Bracket(c) => Ok((table, c)),
            _ => Err(perr(pos, "표[열]이 와야 합니다")),
        }
    }

    fn function(&mut self, name: &str, pos: usize) -> PResult<MeasureExpr> {
        let upper = name.to_uppercase();
        self.expect(Tok::LParen, "'('")?;
        let agg = match upper.as_str() {
            "SUM" => Some(AggFunc::Sum),
            "AVERAGE" => Some(AggFunc::Average),
            "MIN" => Some(AggFunc::Min),
            "MAX" => Some(AggFunc::Max),
            "COUNT" => Some(AggFunc::Count),
            "DISTINCTCOUNT" => Some(AggFunc::DistinctCount),
            "DISTINCTCOUNTNOBLANK" => Some(AggFunc::DistinctCountNoBlank),
            _ => None,
        };
        let e = if let Some(func) = agg {
            let (table, column) = self.column_ref()?;
            MeasureExpr::Aggregate {
                func,
                table,
                column: Some(column),
            }
        } else {
            match upper.as_str() {
                "COUNTROWS" => {
                    let p = self.pos();
                    let table = self.table_name()?;
                    if matches!(self.peek(), Tok::Bracket(_)) {
                        return Err(perr(p, "COUNTROWS에는 열이 아니라 표를 넣습니다"));
                    }
                    MeasureExpr::Aggregate {
                        func: AggFunc::CountRows,
                        table,
                        column: None,
                    }
                }
                "DIVIDE" => {
                    let a = self.expr()?;
                    self.expect(Tok::Comma, "','")?;
                    let b = self.expr()?;
                    let alt = if *self.peek() == Tok::Comma {
                        self.next();
                        Some(Box::new(self.expr()?))
                    } else {
                        None
                    };
                    MeasureExpr::Divide(Box::new(a), Box::new(b), alt)
                }
                "CALCULATE" => {
                    let e = self.expr()?;
                    let mut filters = Vec::new();
                    while *self.peek() == Tok::Comma {
                        self.next();
                        filters.push(self.filter()?);
                    }
                    MeasureExpr::Calculate(Box::new(e), filters)
                }
                "BLANK" => MeasureExpr::Blank,
                _ => {
                    return Err(perr(
                        pos,
                        format!("지원하지 않는 함수입니다: {name} (지원: {FUNCTIONS})"),
                    ))
                }
            }
        };
        self.expect(Tok::RParen, "')'")?;
        Ok(e)
    }

    fn filter(&mut self) -> PResult<FilterArg> {
        let pos = self.pos();
        if let Tok::Ident(n) = self.peek().clone() {
            if n.eq_ignore_ascii_case("ALL") && *self.peek2() == Tok::LParen {
                self.next();
                self.next();
                let table = self.table_name()?;
                let f = if let Tok::Bracket(c) = self.peek().clone() {
                    self.next();
                    FilterArg::AllColumn { table, column: c }
                } else {
                    FilterArg::AllTable(table)
                };
                self.expect(Tok::RParen, "')'")?;
                return Ok(f);
            }
            if *self.peek2() == Tok::LParen {
                return Err(perr(
                    pos,
                    format!("CALCULATE의 조건으로는 표[열] 비교와 ALL만 쓸 수 있습니다: {n}"),
                ));
            }
        }
        let (table, column) = self.column_ref()?;
        match self.peek().clone() {
            Tok::Cmp(op) => {
                self.next();
                let value = self.constant()?;
                Ok(FilterArg::Compare {
                    table,
                    column,
                    op,
                    value,
                })
            }
            Tok::Ident(n) if n.eq_ignore_ascii_case("IN") => {
                self.next();
                self.expect(Tok::LBrace, "'{'")?;
                let mut values = vec![self.constant()?];
                while *self.peek() == Tok::Comma {
                    self.next();
                    values.push(self.constant()?);
                }
                self.expect(Tok::RBrace, "'}'")?;
                Ok(FilterArg::In {
                    table,
                    column,
                    values,
                })
            }
            _ => Err(perr(
                self.pos(),
                "비교 연산자(=, <>, <, <=, >, >=)나 IN이 와야 합니다",
            )),
        }
    }

    fn constant(&mut self) -> PResult<Constant> {
        let pos = self.pos();
        match self.next() {
            Tok::Num(n) => Ok(Constant::Number(n)),
            Tok::Minus => match self.next() {
                Tok::Num(n) => Ok(Constant::Number(-n)),
                _ => Err(perr(pos, "숫자가 와야 합니다")),
            },
            Tok::Str(s) => Ok(Constant::Text(s)),
            Tok::Ident(n) => {
                let upper = n.to_uppercase();
                match upper.as_str() {
                    "TRUE" | "FALSE" => {
                        if *self.peek() == Tok::LParen {
                            self.next();
                            self.expect(Tok::RParen, "')'")?;
                        }
                        Ok(Constant::Bool(upper == "TRUE"))
                    }
                    "BLANK" => {
                        self.expect(Tok::LParen, "'('")?;
                        self.expect(Tok::RParen, "')'")?;
                        Ok(Constant::Blank)
                    }
                    "DATE" => {
                        self.expect(Tok::LParen, "'('")?;
                        let mut parts = Vec::new();
                        for k in 0..3 {
                            if k > 0 {
                                self.expect(Tok::Comma, "','")?;
                            }
                            let p = self.pos();
                            match self.next() {
                                Tok::Num(n) if n.fract() == 0.0 && n >= 0.0 => parts.push(n as i64),
                                _ => return Err(perr(p, "DATE에는 정수 연·월·일이 와야 합니다")),
                            }
                        }
                        self.expect(Tok::RParen, "')'")?;
                        let (y, m, d) = (parts[0], parts[1], parts[2]);
                        if !(1..=9999).contains(&y)
                            || !(1..=12).contains(&m)
                            || !(1..=31).contains(&d)
                        {
                            return Err(perr(pos, "DATE의 연·월·일이 범위를 벗어났습니다"));
                        }
                        Ok(Constant::Date(y as i32, m as u32, d as u32))
                    }
                    _ => Err(perr(
                        pos,
                        format!(
                            "상수(숫자, \"텍스트\", TRUE, FALSE, DATE, BLANK())가 와야 합니다: {n}"
                        ),
                    )),
                }
            }
            _ => Err(perr(
                pos,
                "상수(숫자, \"텍스트\", TRUE, FALSE, DATE, BLANK())가 와야 합니다",
            )),
        }
    }
}

/// Parses a measure expression. A leading `=` is allowed.
pub fn parse_measure(src: &str) -> std::result::Result<MeasureExpr, MeasureParseError> {
    let mut toks = lex(src)?;
    if toks.first().map(|t| &t.0) == Some(&Tok::Cmp(CompareOp::Eq)) {
        toks.remove(0);
    }
    let mut p = Parser { toks, at: 0 };
    let e = p.expr()?;
    if *p.peek() != Tok::End {
        return Err(perr(p.pos(), "식이 여기서 끝나야 합니다"));
    }
    Ok(e)
}

/// The measures an expression names directly.
pub fn referenced_measures(e: &MeasureExpr) -> Vec<String> {
    fn walk(e: &MeasureExpr, out: &mut Vec<String>) {
        match e {
            MeasureExpr::Measure(n) => {
                if !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
                    out.push(n.clone());
                }
            }
            MeasureExpr::Neg(a) => walk(a, out),
            MeasureExpr::Binary(_, a, b) => {
                walk(a, out);
                walk(b, out);
            }
            MeasureExpr::Divide(a, b, c) => {
                walk(a, out);
                walk(b, out);
                if let Some(c) = c {
                    walk(c, out);
                }
            }
            MeasureExpr::Calculate(a, _) => walk(a, out),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(e, &mut out);
    out
}

// -------------------------------------------------------------- arithmetic

/// The arithmetic over aggregate items, evaluated per cell.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Calc {
    Num(f64),
    Blank,
    Item(usize),
    Neg(Box<Calc>),
    Bin(BinOp, Box<Calc>, Box<Calc>),
    Divide(Box<Calc>, Box<Calc>, Option<Box<Calc>>),
}

/// A DAX value: a number or blank (`None`). Division by zero gives an
/// infinite or NaN number, as in DAX; cells show those as `#DIV/0!`.
pub(crate) type Value = Option<f64>;

impl Calc {
    pub(crate) fn eval(&self, item: &dyn Fn(usize) -> Value) -> Value {
        match self {
            Calc::Num(n) => Some(*n),
            Calc::Blank => None,
            Calc::Item(i) => item(*i),
            Calc::Neg(a) => a.eval(item).map(|v| -v),
            Calc::Bin(op, a, b) => arith(*op, a.eval(item), b.eval(item)),
            Calc::Divide(a, b, alt) => {
                let d = b.eval(item);
                match d {
                    Some(d) if d != 0.0 => a.eval(item).map(|n| n / d),
                    _ => alt.as_ref().and_then(|c| c.eval(item)),
                }
            }
        }
    }
}

/// DAX blank rules: blank + x = x, x − blank = x, blank − x = −x, blank ×
/// x = blank, blank / x = blank, x / blank = x / 0, blank op blank = blank.
pub(crate) fn arith(op: BinOp, a: Value, b: Value) -> Value {
    match (op, a, b) {
        (_, None, None) => None,
        (BinOp::Add, Some(x), None) | (BinOp::Add, None, Some(x)) => Some(x),
        (BinOp::Sub, Some(x), None) => Some(x),
        (BinOp::Sub, None, Some(x)) => Some(-x),
        (BinOp::Mul, _, None) | (BinOp::Mul, None, _) => None,
        (BinOp::Div, None, Some(_)) => None,
        (BinOp::Div, Some(x), None) => Some(x / 0.0),
        (BinOp::Add, Some(x), Some(y)) => Some(x + y),
        (BinOp::Sub, Some(x), Some(y)) => Some(x - y),
        (BinOp::Mul, Some(x), Some(y)) => Some(x * y),
        (BinOp::Div, Some(x), Some(y)) => Some(x / y),
    }
}

/// A cell value for a DAX value.
pub(crate) fn value_scalar(v: Value) -> Scalar {
    match v {
        None => Scalar::Empty,
        Some(n) if n.is_finite() => Scalar::Number(n),
        Some(_) => Scalar::Error("#DIV/0!".into()),
    }
}

// --------------------------------------------------------------- compiling

/// One aggregate over a data sheet column under the CALCULATE filters
/// around it (outermost first). Names are as the data sheets spell them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub func: AggFunc,
    pub table: String,
    pub column: Option<String>,
    pub steps: Vec<Vec<FilterArg>>,
}

/// Values compiled together: one arithmetic per value over shared items.
#[derive(Default, Debug)]
pub(crate) struct Program {
    pub calcs: Vec<Calc>,
    pub items: Vec<Item>,
    /// Column kinds of the columns CALCULATE conditions compare, by lower-case (table, column).
    kinds: HashMap<(String, String), ColumnKind>,
}

impl Program {
    fn item(&mut self, item: Item) -> Calc {
        let i = match self.items.iter().position(|x| *x == item) {
            Some(i) => i,
            None => {
                self.items.push(item);
                self.items.len() - 1
            }
        };
        Calc::Item(i)
    }

    /// A plain column aggregate (a pivot value that is not a measure).
    pub(crate) fn add_column(&mut self, func: AggFunc, table: String, column: String) {
        let c = self.item(Item {
            func,
            table,
            column: Some(column),
            steps: Vec::new(),
        });
        self.calcs.push(c);
    }
}

fn bad(message: impl Into<String>) -> CellxError {
    CellxError::Bridge(message.into())
}

fn lc(t: &str, c: &str) -> (String, String) {
    (t.to_lowercase(), c.to_lowercase())
}

/// A field that slices values: a pivot row or column field.
pub(crate) struct Slicer {
    pub table: String,
    pub column: String,
    pub group: Option<DateGroup>,
}

/// A condition from outside the measures (a pivot report filter or a card
/// condition): rows whose column, as text, is one of `values`.
pub(crate) struct OuterFilter {
    pub table: String,
    pub column: String,
    pub values: Vec<String>,
}

/// Evaluated values for every pivot position, keyed as `pivot_query` keys them.
pub(crate) struct MeasureCells {
    pub row_keys: Vec<Vec<Scalar>>,
    pub col_keys: Vec<Scalar>,
    pub cells: HashMap<(String, String), Vec<Scalar>>,
    pub row_totals: HashMap<String, Vec<Scalar>>,
    pub col_totals: HashMap<String, Vec<Scalar>>,
    pub grand: Vec<Scalar>,
}

/// A condition left on an item after its CALCULATE filters.
#[derive(Clone, Debug)]
enum Ctx {
    Slicer(usize),
    Outer(usize),
    Added(FilterArg),
}

/// One SQL query: items over the same base table with the same conditions.
struct Query {
    base: String,
    /// Slicer fields kept (bit i = slicer i).
    kept: u64,
    outer: Vec<usize>,
    added: Vec<FilterArg>,
    items: Vec<usize>,
    /// grouped slicer mask → key → (key values by slicer index, aggregates).
    results: HashMap<u64, HashMap<String, (Vec<(usize, Scalar)>, Vec<Value>)>>,
}

fn row_id(vals: &[Scalar]) -> String {
    vals.iter().map(key_text).collect::<Vec<_>>().join("\u{1f}")
}

fn agg_sql(func: AggFunc, x: &str) -> String {
    match func {
        AggFunc::Sum => format!("SUM(TRY_CAST({x} AS DOUBLE))"),
        AggFunc::Average => format!("AVG(TRY_CAST({x} AS DOUBLE))"),
        AggFunc::Min => format!("MIN(TRY_CAST({x} AS DOUBLE))"),
        AggFunc::Max => format!("MAX(TRY_CAST({x} AS DOUBLE))"),
        AggFunc::Count => format!("CAST(COUNT({x}) AS DOUBLE)"),
        AggFunc::CountRows => "CAST(COUNT(*) AS DOUBLE)".into(),
        // DAX DISTINCTCOUNT counts the blank value as one more.
        AggFunc::DistinctCount => {
            format!("CAST(COUNT(DISTINCT {x}) + MAX(CASE WHEN {x} IS NULL THEN 1 ELSE 0 END) AS DOUBLE)")
        }
        AggFunc::DistinctCountNoBlank => format!("CAST(COUNT(DISTINCT {x}) AS DOUBLE)"),
    }
}

fn is_count(func: AggFunc) -> bool {
    matches!(
        func,
        AggFunc::Count
            | AggFunc::CountRows
            | AggFunc::DistinctCount
            | AggFunc::DistinctCountNoBlank
    )
}

/// The value a blank compares as, for a column kind (DAX compares blank as
/// zero, empty text or FALSE).
fn zero_sql(kind: ColumnKind) -> Option<&'static str> {
    match kind {
        ColumnKind::Number => Some("0"),
        ColumnKind::Text => Some("''"),
        ColumnKind::Bool => Some("FALSE"),
        ColumnKind::Date => Some("DATE '1899-12-30'"),
        ColumnKind::Timestamp => Some("TIMESTAMP '1899-12-30 00:00:00'"),
        ColumnKind::Other => None,
    }
}

fn constant_sql(c: &Constant, kind: ColumnKind, label: &str) -> Result<String> {
    let mismatch = |what: &str| {
        bad(format!(
            "CALCULATE 조건 {label}: 이 열은 {what}와(과) 비교할 수 없습니다"
        ))
    };
    Ok(match (c, kind) {
        (Constant::Blank, k) => zero_sql(k).ok_or_else(|| mismatch("BLANK()"))?.to_string(),
        (Constant::Number(n), ColumnKind::Number) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                format!("{n:e}")
            }
        }
        (Constant::Number(_), _) => return Err(mismatch("숫자")),
        (Constant::Text(s), ColumnKind::Text) => format!("'{}'", s.replace('\'', "''")),
        (Constant::Text(_), _) => return Err(mismatch("텍스트")),
        (Constant::Bool(b), ColumnKind::Bool) => if *b { "TRUE" } else { "FALSE" }.into(),
        (Constant::Bool(_), _) => return Err(mismatch("TRUE·FALSE")),
        (Constant::Date(y, m, d), ColumnKind::Date) => format!("DATE '{y:04}-{m:02}-{d:02}'"),
        (Constant::Date(y, m, d), ColumnKind::Timestamp) => {
            format!("TIMESTAMP '{y:04}-{m:02}-{d:02} 00:00:00'")
        }
        (Constant::Date(..), _) => return Err(mismatch("DATE")),
    })
}

/// Whether a column of this kind can be compared with the constants.
fn check_kind(table: &str, column: &str, kind: ColumnKind, values: &[Constant]) -> Result<()> {
    let label = format!("{table}[{column}]");
    if zero_sql(kind).is_none() {
        return Err(bad(format!(
            "CALCULATE 조건 {label}: 이 열의 형식은 비교할 수 없습니다"
        )));
    }
    for v in values {
        constant_sql(v, kind, &label)?;
    }
    Ok(())
}

impl Workbook {
    fn measure_table(&mut self, table: &str) -> Result<String> {
        self.data()
            .canonical_table(table)
            .ok_or_else(|| CellxError::UnknownTable(table.to_string()))
    }

    fn measure_column(
        &mut self,
        table: &str,
        column: &str,
    ) -> Result<(String, String, ColumnKind)> {
        let t = self.measure_table(table)?;
        let c = self.data().column(&t, column)?;
        Ok((t, c.name, c.kind))
    }

    fn resolve_filter(&mut self, f: &FilterArg, prog: &mut Program) -> Result<FilterArg> {
        Ok(match f {
            FilterArg::Compare {
                table,
                column,
                op,
                value,
            } => {
                let (t, c, k) = self.measure_column(table, column)?;
                check_kind(&t, &c, k, std::slice::from_ref(value))?;
                prog.kinds.insert(lc(&t, &c), k);
                FilterArg::Compare {
                    table: t,
                    column: c,
                    op: *op,
                    value: value.clone(),
                }
            }
            FilterArg::In {
                table,
                column,
                values,
            } => {
                let (t, c, k) = self.measure_column(table, column)?;
                check_kind(&t, &c, k, values)?;
                prog.kinds.insert(lc(&t, &c), k);
                FilterArg::In {
                    table: t,
                    column: c,
                    values: values.clone(),
                }
            }
            FilterArg::AllTable(t) => FilterArg::AllTable(self.measure_table(t)?),
            FilterArg::AllColumn { table, column } => {
                let (t, c, _) = self.measure_column(table, column)?;
                FilterArg::AllColumn {
                    table: t,
                    column: c,
                }
            }
        })
    }

    /// Splits an expression into items and arithmetic, inlining the
    /// measures it names (`stack`: the measures being inlined, for cycles).
    fn expand(
        &mut self,
        e: &MeasureExpr,
        measures: &[Measure],
        stack: &mut Vec<String>,
        steps: &[Vec<FilterArg>],
        prog: &mut Program,
    ) -> Result<Calc> {
        Ok(match e {
            MeasureExpr::Number(n) => Calc::Num(*n),
            MeasureExpr::Blank => Calc::Blank,
            MeasureExpr::Neg(a) => {
                Calc::Neg(Box::new(self.expand(a, measures, stack, steps, prog)?))
            }
            MeasureExpr::Binary(op, a, b) => Calc::Bin(
                *op,
                Box::new(self.expand(a, measures, stack, steps, prog)?),
                Box::new(self.expand(b, measures, stack, steps, prog)?),
            ),
            MeasureExpr::Divide(a, b, c) => Calc::Divide(
                Box::new(self.expand(a, measures, stack, steps, prog)?),
                Box::new(self.expand(b, measures, stack, steps, prog)?),
                match c {
                    Some(c) => Some(Box::new(self.expand(c, measures, stack, steps, prog)?)),
                    None => None,
                },
            ),
            MeasureExpr::Aggregate {
                func,
                table,
                column,
            } => {
                let (table, column) = match column {
                    Some(c) => {
                        let (t, c, _) = self.measure_column(table, c)?;
                        (t, Some(c))
                    }
                    None => (self.measure_table(table)?, None),
                };
                prog.item(Item {
                    func: *func,
                    table,
                    column,
                    steps: steps.to_vec(),
                })
            }
            MeasureExpr::Calculate(inner, filters) => {
                let mut resolved = Vec::with_capacity(filters.len());
                for f in filters {
                    resolved.push(self.resolve_filter(f, prog)?);
                }
                let mut deeper = steps.to_vec();
                if !resolved.is_empty() {
                    deeper.push(resolved);
                }
                self.expand(inner, measures, stack, &deeper, prog)?
            }
            MeasureExpr::Measure(name) => {
                let m = measures
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(name))
                    .ok_or_else(|| bad(format!("측정값이 없습니다: [{name}]")))?;
                if stack.iter().any(|s| s.eq_ignore_ascii_case(&m.name)) {
                    return Err(bad(format!(
                        "측정값이 순환 참조합니다: {} → [{}]",
                        stack.join(" → "),
                        m.name
                    )));
                }
                let parsed = parse_measure(&m.expression)
                    .map_err(|e| e.into_error(&format!("측정값 [{}]의 식", m.name)))?;
                stack.push(m.name.clone());
                let out = self.expand(&parsed, measures, stack, steps, prog);
                stack.pop();
                out?
            }
        })
    }

    /// Adds a value that is a measure (by name) to a program.
    pub(crate) fn compile_measure(&mut self, name: &str, prog: &mut Program) -> Result<()> {
        let measures = self.data_model().measures.clone();
        let calc = self.expand(
            &MeasureExpr::Measure(name.to_string()),
            &measures,
            &mut Vec::new(),
            &[],
            prog,
        )?;
        prog.calcs.push(calc);
        Ok(())
    }

    /// The canonical name of a saved measure.
    pub(crate) fn measure_name(&self, name: &str) -> Result<String> {
        self.data_model()
            .measures
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(name.trim()))
            .map(|m| m.name.clone())
            .ok_or_else(|| bad(format!("측정값이 없습니다: [{}]", name.trim())))
    }

    /// Adds (no `old_name`) or changes a measure. The name must be new among
    /// the measures and the data sheets' column names; the expression must
    /// parse, name existing tables, columns and measures, and not refer to
    /// itself. Renaming updates the pivots and cards that show it; it is
    /// refused while another measure refers to the old name.
    pub fn save_measure(&mut self, old_name: Option<&str>, measure: Measure) -> Result<Measure> {
        let name = measure.name.trim().to_string();
        if name.is_empty() {
            return Err(bad("측정값 이름을 입력하세요"));
        }
        if name.contains(['[', ']']) {
            return Err(bad("측정값 이름에는 [ ]를 쓸 수 없습니다"));
        }
        let old = match old_name {
            Some(o) => Some(self.measure_name(o)?),
            None => None,
        };
        let is_old = |n: &str| old.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(n));
        if self
            .data_model()
            .measures
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(&name) && !is_old(&m.name))
        {
            return Err(bad(format!("같은 이름의 측정값이 있습니다: {name}")));
        }
        for t in self.tables()? {
            if let Some(c) = t
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&name))
            {
                return Err(bad(format!(
                    "측정값 이름이 열 이름과 같습니다: {}[{}]",
                    t.name, c.name
                )));
            }
        }
        let table = self.measure_table(&measure.table)?;
        let parsed = parse_measure(&measure.expression).map_err(|e| e.into_error("식"))?;
        let saved = Measure {
            name: name.clone(),
            table,
            expression: measure.expression.trim().to_string(),
            decimals: measure.decimals,
        };
        if let Some(o) = &old {
            if !o.eq_ignore_ascii_case(&name) {
                let users: Vec<String> = self
                    .data_model()
                    .measures
                    .iter()
                    .filter(|m| !m.name.eq_ignore_ascii_case(o))
                    .filter(|m| {
                        parse_measure(&m.expression).is_ok_and(|e| {
                            referenced_measures(&e)
                                .iter()
                                .any(|r| r.eq_ignore_ascii_case(o))
                        })
                    })
                    .map(|m| format!("[{}]", m.name))
                    .collect();
                if !users.is_empty() {
                    return Err(bad(format!(
                        "다른 측정값이 [{o}]을(를) 참조해 이름을 바꿀 수 없습니다: {}",
                        users.join(", ")
                    )));
                }
            }
        }
        // Check the expression against the model with this measure in place.
        let mut measures: Vec<Measure> = self
            .data_model()
            .measures
            .iter()
            .filter(|m| !is_old(&m.name))
            .cloned()
            .collect();
        measures.push(saved.clone());
        let mut prog = Program::default();
        self.expand(&parsed, &measures, &mut vec![name.clone()], &[], &mut prog)?;

        if let Some(o) = &old {
            if *o != name {
                for p in &mut self.pivots {
                    for v in &mut p.values {
                        if v.measure
                            .as_deref()
                            .is_some_and(|m| m.eq_ignore_ascii_case(o))
                        {
                            v.measure = Some(name.clone());
                            v.field = name.clone();
                        }
                    }
                }
                for d in &mut self.dashboards {
                    for item in &mut d.items {
                        if let crate::dashboard::Widget::Card {
                            measure: Some(m), ..
                        } = &mut item.widget
                        {
                            if m.eq_ignore_ascii_case(o) {
                                *m = name.clone();
                            }
                        }
                    }
                }
            }
        }
        self.set_measures(measures);
        Ok(saved)
    }

    /// Deletes a measure; refused while another measure refers to it.
    pub fn delete_measure(&mut self, name: &str) -> Result<()> {
        let name = self.measure_name(name)?;
        let users: Vec<String> = self
            .data_model()
            .measures
            .iter()
            .filter(|m| !m.name.eq_ignore_ascii_case(&name))
            .filter(|m| {
                parse_measure(&m.expression).is_ok_and(|e| {
                    referenced_measures(&e)
                        .iter()
                        .any(|r| r.eq_ignore_ascii_case(&name))
                })
            })
            .map(|m| format!("[{}]", m.name))
            .collect();
        if !users.is_empty() {
            return Err(bad(format!(
                "다른 측정값이 [{name}]을(를) 참조합니다: {}",
                users.join(", ")
            )));
        }
        let measures = self
            .data_model()
            .measures
            .iter()
            .filter(|m| m.name != name)
            .cloned()
            .collect();
        self.set_measures(measures);
        Ok(())
    }

    /// The value of an expression over all rows (no filters), for the
    /// measure dialog's preview.
    pub fn measure_preview(&mut self, expression: &str) -> Result<Scalar> {
        let parsed = parse_measure(expression).map_err(|e| e.into_error("식"))?;
        let measures = self.data_model().measures.clone();
        let mut prog = Program::default();
        let calc = self.expand(&parsed, &measures, &mut Vec::new(), &[], &mut prog)?;
        prog.calcs.push(calc);
        let cells = self.evaluate_program(&prog, &[], 0, false, &[])?;
        Ok(cells.grand.into_iter().next().unwrap_or(Scalar::Empty))
    }

    /// The value of a measure under card conditions (no slicers).
    pub(crate) fn measure_total(&mut self, name: &str, filters: &[OuterFilter]) -> Result<Scalar> {
        let mut prog = Program::default();
        self.compile_measure(name, &mut prog)?;
        let cells = self.evaluate_program(&prog, &[], 0, false, filters)?;
        Ok(cells.grand.into_iter().next().unwrap_or(Scalar::Empty))
    }

    /// Evaluates compiled values for every position of a pivot whose first
    /// `nr` slicers are row fields and, with `has_c`, the last one the column
    /// field. Rows and columns whose values are all blank are left out.
    pub(crate) fn evaluate_program(
        &mut self,
        prog: &Program,
        slicers: &[Slicer],
        nr: usize,
        has_c: bool,
        outer: &[OuterFilter],
    ) -> Result<MeasureCells> {
        let nf = slicers.len();
        debug_assert_eq!(nf, nr + usize::from(has_c));
        let row_bits: u64 = (0..nr).map(|i| 1u64 << i).sum();
        let c_bit: u64 = if has_c { 1 << nr } else { 0 };
        // The grouping of each kind of position: cells, row totals, column totals, grand total.
        let mut kinds: Vec<u64> = Vec::new();
        if nr > 0 && has_c {
            kinds.push(row_bits | c_bit);
        }
        if nr > 0 {
            kinds.push(row_bits);
        }
        if has_c {
            kinds.push(c_bit);
        }
        kinds.push(0);

        // Each item's conditions after its CALCULATE filters, grouped into queries.
        let mut queries: Vec<Query> = Vec::new();
        let mut item_at: Vec<(usize, usize)> = Vec::with_capacity(prog.items.len());
        for (ii, item) in prog.items.iter().enumerate() {
            let mut ctx: Vec<Ctx> = (0..nf)
                .map(Ctx::Slicer)
                .chain((0..outer.len()).map(Ctx::Outer))
                .collect();
            let column_of = |c: &Ctx| -> (String, String) {
                match c {
                    Ctx::Slicer(i) => lc(&slicers[*i].table, &slicers[*i].column),
                    Ctx::Outer(i) => lc(&outer[*i].table, &outer[*i].column),
                    Ctx::Added(f) => {
                        let (t, c) = f.condition_column().expect("conditions only");
                        lc(t, c)
                    }
                }
            };
            for step in &item.steps {
                for f in step {
                    match f {
                        FilterArg::Compare { table, column, .. }
                        | FilterArg::In { table, column, .. }
                        | FilterArg::AllColumn { table, column } => {
                            let key = lc(table, column);
                            ctx.retain(|c| column_of(c) != key);
                        }
                        FilterArg::AllTable(t) => {
                            let reach = self.model_reach(t);
                            ctx.retain(|c| !reach.contains(&column_of(c).0));
                        }
                    }
                }
                ctx.extend(
                    step.iter()
                        .filter(|f| f.condition_column().is_some())
                        .cloned()
                        .map(Ctx::Added),
                );
            }
            let mut kept = 0u64;
            let mut kept_outer = Vec::new();
            let mut added = Vec::new();
            for c in ctx {
                match c {
                    Ctx::Slicer(i) => kept |= 1 << i,
                    Ctx::Outer(i) => kept_outer.push(i),
                    Ctx::Added(f) => added.push(f),
                }
            }
            kept_outer.sort_unstable();
            let found = queries.iter().position(|q| {
                q.base.eq_ignore_ascii_case(&item.table)
                    && q.kept == kept
                    && q.outer == kept_outer
                    && q.added == added
            });
            let qi = match found {
                Some(qi) => qi,
                None => {
                    queries.push(Query {
                        base: item.table.clone(),
                        kept,
                        outer: kept_outer,
                        added,
                        items: Vec::new(),
                        results: HashMap::new(),
                    });
                    queries.len() - 1
                }
            };
            item_at.push((qi, queries[qi].items.len()));
            queries[qi].items.push(ii);
        }

        for q in &mut queries {
            self.run_measure_query(q, prog, slicers, outer, &kinds)?;
        }

        // Row and column items: those the queries grouped by, or else every
        // value the fields take.
        let mut row_keys: Vec<Vec<Scalar>> = Vec::new();
        let mut col_keys: Vec<Scalar> = Vec::new();
        let mut row_seen: HashSet<String> = HashSet::new();
        let mut col_seen: HashSet<String> = HashSet::new();
        let (mut rows_found, mut cols_found) = (false, false);
        for q in &queries {
            for (mask, entries) in &q.results {
                if nr > 0 && mask & row_bits == row_bits {
                    rows_found = true;
                    for (vals, _) in entries.values() {
                        let rk: Vec<Scalar> = vals
                            .iter()
                            .filter(|(i, _)| *i < nr)
                            .map(|(_, v)| v.clone())
                            .collect();
                        if row_seen.insert(row_id(&rk)) {
                            row_keys.push(rk);
                        }
                    }
                }
                if has_c && mask & c_bit != 0 {
                    cols_found = true;
                    for (vals, _) in entries.values() {
                        if let Some((_, v)) = vals.iter().find(|(i, _)| *i == nr) {
                            if col_seen.insert(key_text(v)) {
                                col_keys.push(v.clone());
                            }
                        }
                    }
                }
            }
        }
        if nr > 0 && !rows_found {
            row_keys = self.slicer_values(&slicers[..nr], outer)?;
        }
        if has_c && !cols_found {
            col_keys = self
                .slicer_values(&slicers[nr..], outer)?
                .into_iter()
                .map(|mut k| k.remove(0))
                .collect();
        }

        let nv = prog.calcs.len();
        let values_at = |mask: u64, rk: &[Scalar], ck: &Scalar| -> Vec<Scalar> {
            let key_of = |slot: usize| -> Scalar {
                if slot < nr {
                    rk[slot].clone()
                } else {
                    ck.clone()
                }
            };
            let item_value = |ii: usize| -> Value {
                let (qi, local) = item_at[ii];
                let q = &queries[qi];
                let m = mask & q.kept;
                let key = row_id(
                    &(0..nf)
                        .filter(|i| m & (1 << i) != 0)
                        .map(key_of)
                        .collect::<Vec<_>>(),
                );
                q.results
                    .get(&m)
                    .and_then(|e| e.get(&key))
                    .and_then(|(_, v)| v[local])
            };
            prog.calcs
                .iter()
                .map(|c| value_scalar(c.eval(&item_value)))
                .collect()
        };
        let empty = |v: &[Scalar]| v.iter().all(|s| matches!(s, Scalar::Empty));
        let mut cells = HashMap::new();
        let mut row_totals = HashMap::new();
        let mut col_totals = HashMap::new();
        let none = Scalar::Empty;
        for rk in &row_keys {
            for ck in &col_keys {
                let v = values_at(row_bits | c_bit, rk, ck);
                if !empty(&v) {
                    cells.insert((row_id(rk), key_text(ck)), v);
                }
            }
            let v = values_at(row_bits, rk, &none);
            row_totals.insert(row_id(rk), v);
        }
        for ck in &col_keys {
            col_totals.insert(key_text(ck), values_at(c_bit, &[], ck));
        }
        let grand = if nv == 0 {
            Vec::new()
        } else {
            values_at(0, &[], &none)
        };
        // Hide rows and columns whose values are all blank.
        row_keys.retain(|rk| {
            let id = row_id(rk);
            !row_totals.get(&id).is_none_or(|v| empty(v))
                || col_keys
                    .iter()
                    .any(|ck| cells.contains_key(&(id.clone(), key_text(ck))))
        });
        col_keys.retain(|ck| {
            let k = key_text(ck);
            !col_totals.get(&k).is_none_or(|v| empty(v))
                || row_keys
                    .iter()
                    .any(|rk| cells.contains_key(&(row_id(rk), k.clone())))
        });
        Ok(MeasureCells {
            row_keys,
            col_keys,
            cells,
            row_totals,
            col_totals,
            grand,
        })
    }

    /// Runs one query: its items grouped by every needed subset of its kept
    /// slicers.
    fn run_measure_query(
        &mut self,
        q: &mut Query,
        prog: &Program,
        slicers: &[Slicer],
        outer: &[OuterFilter],
        kinds: &[u64],
    ) -> Result<()> {
        let kept_idx: Vec<usize> = (0..slicers.len())
            .filter(|i| q.kept & (1 << i) != 0)
            .collect();
        let mut tables: Vec<String> = Vec::new();
        for i in &kept_idx {
            tables.push(slicers[*i].table.clone());
        }
        for i in &q.outer {
            tables.push(outer[*i].table.clone());
        }
        for f in &q.added {
            tables.push(f.condition_column().expect("conditions").0.to_string());
        }
        let refs: Vec<&str> = tables.iter().map(String::as_str).collect();
        let plan = self.model_join(&q.base, &refs).map_err(|e| match e {
            CellxError::Bridge(m) => bad(format!(
                "{m}. 값(측정값)의 표에서 행·열·필터 필드와 CALCULATE 조건의 표로 관계가 이어져야 합니다"
            )),
            other => other,
        })?;
        let col = |t: &str, c: &str| plan.column_sql(t, c).expect("joined table");
        let mut select: Vec<String> = Vec::new();
        for i in &kept_idx {
            let s = &slicers[*i];
            let raw = col(&s.table, &s.column);
            let expr = match s.group {
                Some(g) => crate::objects::date_group_sql(&raw, g),
                None => raw,
            };
            select.push(format!("{expr} AS _f{i}"));
        }
        let mut aggs = Vec::new();
        for (k, ii) in q.items.iter().enumerate() {
            let item = &prog.items[*ii];
            match &item.column {
                Some(c) => {
                    select.push(format!("{} AS _c{k}", col(&item.table, c)));
                    aggs.push(agg_sql(item.func, &format!("_c{k}")));
                }
                None => aggs.push(agg_sql(item.func, "")),
            }
        }
        if select.is_empty() {
            select.push("1 AS _one".into());
        }
        let text = |v: &str| format!("'{}'", v.replace('\'', "''"));
        let mut conditions = Vec::new();
        for i in &q.outer {
            let f = &outer[*i];
            let list = f
                .values
                .iter()
                .map(|v| text(v))
                .collect::<Vec<_>>()
                .join(", ");
            conditions.push(format!(
                "COALESCE(CAST({} AS VARCHAR), '') IN ({list})",
                col(&f.table, &f.column)
            ));
        }
        for f in &q.added {
            let (t, c) = f.condition_column().expect("conditions");
            let kind = prog
                .kinds
                .get(&lc(t, c))
                .copied()
                .unwrap_or(ColumnKind::Other);
            let label = format!("{t}[{c}]");
            let zero = zero_sql(kind).ok_or_else(|| {
                bad(format!(
                    "CALCULATE 조건 {label}: 이 열의 형식은 비교할 수 없습니다"
                ))
            })?;
            let lhs = format!("COALESCE({}, {zero})", col(t, c));
            conditions.push(match f {
                FilterArg::Compare { op, value, .. } => {
                    format!("{lhs} {} {}", op.sql(), constant_sql(value, kind, &label)?)
                }
                FilterArg::In { values, .. } => {
                    let list = values
                        .iter()
                        .map(|v| constant_sql(v, kind, &label))
                        .collect::<Result<Vec<_>>>()?;
                    format!("{lhs} IN ({})", list.join(", "))
                }
                _ => unreachable!(),
            });
        }
        let filtered = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };
        let source = format!(
            "(SELECT {} FROM {}{filtered}) AS _m",
            select.join(", "),
            plan.from_sql()
        );
        let nk = kept_idx.len();
        let sql = if nk == 0 {
            format!("SELECT 0 AS _g, {} FROM {source}", aggs.join(", "))
        } else {
            let names: Vec<String> = kept_idx.iter().map(|i| format!("_f{i}")).collect();
            let mut sets: Vec<u64> = Vec::new();
            for k in kinds {
                let s = k & q.kept;
                if !sets.contains(&s) {
                    sets.push(s);
                }
            }
            let sets_sql: Vec<String> = sets
                .iter()
                .map(|s| {
                    let f: Vec<&str> = kept_idx
                        .iter()
                        .zip(&names)
                        .filter(|(i, _)| s & (1 << **i) != 0)
                        .map(|(_, n)| n.as_str())
                        .collect();
                    format!("({})", f.join(", "))
                })
                .collect();
            format!(
                "SELECT {}, GROUPING({}) AS _g, {} FROM {source} GROUP BY GROUPING SETS ({})",
                names.join(", "),
                names.join(", "),
                aggs.join(", "),
                sets_sql.join(", ")
            )
        };
        let (_, rows, _) = self.data().rows(&sql, &[], 5_000_000)?;
        for row in rows {
            let g = match &row[nk] {
                Scalar::Number(n) => *n as u64,
                _ => 0,
            };
            // GROUPING(a, b, …): the first field is the highest bit, set when not grouped.
            let mut mask = 0u64;
            let mut key_vals = Vec::new();
            for (j, i) in kept_idx.iter().enumerate() {
                if g & (1 << (nk - 1 - j)) == 0 {
                    mask |= 1 << i;
                    key_vals.push((*i, row[j].clone()));
                }
            }
            let vals: Vec<Value> = q
                .items
                .iter()
                .enumerate()
                .map(|(k, ii)| match &row[nk + 1 + k] {
                    Scalar::Number(n) if is_count(prog.items[*ii].func) && *n == 0.0 => None,
                    Scalar::Number(n) => Some(*n),
                    _ => None,
                })
                .collect();
            let key = row_id(&key_vals.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>());
            q.results
                .entry(mask)
                .or_default()
                .insert(key, (key_vals, vals));
        }
        Ok(())
    }

    /// Every combination of values the fields take: from each table that
    /// reaches all of them (their own tables, and the many sides, whose
    /// unmatched keys give the blank item), under the outer conditions that
    /// table reaches.
    fn slicer_values(
        &mut self,
        fields: &[Slicer],
        outer: &[OuterFilter],
    ) -> Result<Vec<Vec<Scalar>>> {
        let tables: Vec<&str> = fields.iter().map(|s| s.table.as_str()).collect();
        let mut candidates: Vec<String> = Vec::new();
        for t in fields.iter().map(|s| s.table.clone()).chain(
            self.data_model()
                .relationships
                .iter()
                .map(|r| r.from_table.clone()),
        ) {
            if !candidates.iter().any(|c| c.eq_ignore_ascii_case(&t)) {
                candidates.push(t);
            }
        }
        let mut first_err = None;
        let mut out: Vec<Vec<Scalar>> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut found = false;
        for c in candidates {
            if let Err(e) = self.model_join(&c, &tables) {
                first_err.get_or_insert(e);
                continue;
            }
            found = true;
            // Outer conditions on tables this one reaches.
            let mut all_tables: Vec<&str> = tables.clone();
            let mut usable = Vec::new();
            for f in outer {
                let mut t = all_tables.clone();
                t.push(&f.table);
                if self.model_join(&c, &t).is_ok() {
                    all_tables = t;
                    usable.push(f);
                }
            }
            let plan = self.model_join(&c, &all_tables)?;
            let mut select = Vec::new();
            for (k, s) in fields.iter().enumerate() {
                let raw = plan.column_sql(&s.table, &s.column).expect("joined table");
                let expr = match s.group {
                    Some(g) => crate::objects::date_group_sql(&raw, g),
                    None => raw,
                };
                select.push(format!("{expr} AS _f{k}"));
            }
            let text = |v: &str| format!("'{}'", v.replace('\'', "''"));
            let conditions: Vec<String> = usable
                .iter()
                .map(|f| {
                    let list = f
                        .values
                        .iter()
                        .map(|v| text(v))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(
                        "COALESCE(CAST({} AS VARCHAR), '') IN ({list})",
                        plan.column_sql(&f.table, &f.column).expect("joined")
                    )
                })
                .collect();
            let filtered = if conditions.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", conditions.join(" AND "))
            };
            let sql = format!(
                "SELECT DISTINCT {} FROM {}{filtered}",
                select.join(", "),
                plan.from_sql()
            );
            let (_, rows, _) = self.data().rows(&sql, &[], 1_000_000)?;
            for r in rows {
                if seen.insert(row_id(&r)) {
                    out.push(r);
                }
            }
        }
        if found {
            Ok(out)
        } else {
            Err(first_err.unwrap_or_else(|| bad("필드의 값을 찾을 수 없습니다")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extras::{Aggregate, PivotFilter, PivotValue};
    use crate::objects::tests::{model_book, model_pivot};

    #[test]
    fn parses_the_subset() {
        let e = parse_measure("= sum(sales[amount]) + 2 * -[Other] / 4").unwrap();
        let sum = MeasureExpr::Aggregate {
            func: AggFunc::Sum,
            table: "sales".into(),
            column: Some("amount".into()),
        };
        let rhs = MeasureExpr::Binary(
            BinOp::Div,
            Box::new(MeasureExpr::Binary(
                BinOp::Mul,
                Box::new(MeasureExpr::Number(2.0)),
                Box::new(MeasureExpr::Neg(Box::new(MeasureExpr::Measure(
                    "Other".into(),
                )))),
            )),
            Box::new(MeasureExpr::Number(4.0)),
        );
        assert_eq!(
            e,
            MeasureExpr::Binary(BinOp::Add, Box::new(sum), Box::new(rhs))
        );

        let e = parse_measure("CALCULATE(COUNTROWS('판매 표'), '판매 표'[지역] IN {\"서울\", \"부산\"}, t[d] >= DATE(2026, 1, 31), ALL(c), ALL(c[x]), t[b] = TRUE, t[n] <> BLANK(), t[v] < -1.5)").unwrap();
        let MeasureExpr::Calculate(inner, filters) = e else {
            panic!()
        };
        assert_eq!(
            *inner,
            MeasureExpr::Aggregate {
                func: AggFunc::CountRows,
                table: "판매 표".into(),
                column: None
            }
        );
        assert_eq!(
            filters,
            vec![
                FilterArg::In {
                    table: "판매 표".into(),
                    column: "지역".into(),
                    values: vec![Constant::Text("서울".into()), Constant::Text("부산".into())]
                },
                FilterArg::Compare {
                    table: "t".into(),
                    column: "d".into(),
                    op: CompareOp::Ge,
                    value: Constant::Date(2026, 1, 31)
                },
                FilterArg::AllTable("c".into()),
                FilterArg::AllColumn {
                    table: "c".into(),
                    column: "x".into()
                },
                FilterArg::Compare {
                    table: "t".into(),
                    column: "b".into(),
                    op: CompareOp::Eq,
                    value: Constant::Bool(true)
                },
                FilterArg::Compare {
                    table: "t".into(),
                    column: "n".into(),
                    op: CompareOp::Ne,
                    value: Constant::Blank
                },
                FilterArg::Compare {
                    table: "t".into(),
                    column: "v".into(),
                    op: CompareOp::Lt,
                    value: Constant::Number(-1.5)
                },
            ]
        );
        let e = parse_measure("DIVIDE([a], [b], 0) - 'it''s'[x]]y] * 0").unwrap_err();
        assert_eq!(e.message, "열은 SUM 같은 집계 함수 안에서만 쓸 수 있습니다");
        assert_eq!(
            parse_measure("DISTINCTCOUNT('it''s'[x]]y])").unwrap(),
            MeasureExpr::Aggregate {
                func: AggFunc::DistinctCount,
                table: "it's".into(),
                column: Some("x]y".into())
            }
        );
        assert_eq!(
            referenced_measures(
                &parse_measure("DIVIDE([a], CALCULATE([B] + [A], ALL(t)))").unwrap()
            ),
            vec!["a", "B"]
        );
    }

    #[test]
    fn parse_errors_say_where() {
        let at = |s: &str| {
            let e = parse_measure(s).unwrap_err();
            (e.position, e.message)
        };
        assert_eq!(at("SUM(sales[amount]").0, 17);
        assert_eq!(
            at("SUMX(t, t[a])"),
            (
                0,
                format!("지원하지 않는 함수입니다: SUMX (지원: {FUNCTIONS})")
            )
        );
        assert_eq!(at("1 + ").0, 4);
        assert_eq!(at("SUM(t[a]) SUM(t[b])").0, 10);
        assert_eq!(at("CALCULATE([m], FILTER(t, 1))").0, 15);
        assert_eq!(at("COUNTROWS(t[a])").0, 10);
        assert_eq!(at("CALCULATE([m], t[a] = x)").0, 22);
        assert_eq!(at("[m] == 1").0, 4);
        assert_eq!(at("SUM(t[a]) # 2").0, 10);
        assert_eq!(at("CALCULATE([m], t[d] = DATE(2026, 13, 1))").0, 22);
        assert!(parse_measure("\"abc").is_err());
        assert!(parse_measure("[]").is_err());
    }

    #[test]
    fn blank_arithmetic_follows_dax() {
        use BinOp::*;
        assert_eq!(arith(Add, None, Some(5.0)), Some(5.0));
        assert_eq!(arith(Add, None, None), None);
        assert_eq!(arith(Sub, None, Some(5.0)), Some(-5.0));
        assert_eq!(arith(Sub, Some(5.0), None), Some(5.0));
        assert_eq!(arith(Mul, None, Some(5.0)), None);
        assert_eq!(arith(Div, None, Some(5.0)), None);
        assert_eq!(arith(Div, None, None), None);
        assert_eq!(arith(Div, Some(5.0), None), Some(f64::INFINITY));
        assert!(arith(Div, Some(0.0), Some(0.0)).unwrap().is_nan());
        let item = |i: usize| [Some(6.0), None, Some(0.0)][i];
        let div = |a, b, alt: Option<Calc>| {
            Calc::Divide(
                Box::new(Calc::Item(a)),
                Box::new(Calc::Item(b)),
                alt.map(Box::new),
            )
        };
        assert_eq!(div(0, 2, None).eval(&item), None, "DIVIDE by zero is blank");
        assert_eq!(
            div(0, 1, Some(Calc::Num(-1.0))).eval(&item),
            Some(-1.0),
            "or the alternate result"
        );
        assert_eq!(div(1, 0, None).eval(&item), None);
        assert_eq!(div(2, 0, None).eval(&item), Some(0.0));
        assert_eq!(
            value_scalar(Some(f64::INFINITY)),
            Scalar::Error("#DIV/0!".into())
        );
        assert_eq!(value_scalar(None), Scalar::Empty);
    }

    fn measure(wb: &mut Workbook, name: &str, expression: &str) {
        wb.save_measure(
            None,
            Measure {
                name: name.into(),
                table: "sales".into(),
                expression: expression.into(),
                decimals: None,
            },
        )
        .unwrap();
    }

    fn mpivot(rows: &[&str], columns: Option<&str>, values: &[&str]) -> crate::extras::PivotDef {
        let mut p = model_pivot(rows, columns, &[], 1);
        for v in values {
            p.values.push(if let Some(m) = v.strip_prefix('=') {
                PivotValue {
                    field: String::new(),
                    agg: Aggregate::Sum,
                    measure: Some(m.to_string()),
                }
            } else {
                let (f, agg) = v.split_once(':').unwrap();
                let agg = match agg {
                    "sum" => Aggregate::Sum,
                    "count" => Aggregate::Count,
                    _ => Aggregate::CountDistinct,
                };
                PivotValue {
                    field: f.into(),
                    agg,
                    measure: None,
                }
            });
        }
        p
    }

    fn grid(wb: &Workbook, p: &crate::extras::PivotDef) -> Vec<Vec<String>> {
        (0..p.extent.0)
            .map(|r| {
                (0..p.extent.1)
                    .map(|c| wb.value(p.sheet, p.row + r, p.col + c).unwrap().display())
                    .collect()
            })
            .collect()
    }

    // model_book: sales (sid, cid, pid, amount, day) — amounts 5, 7, 1, 2, 4 for
    // customers 10, 10, 11, 99 (no match), NULL; products p1, p2, p1, p1, p2.
    // customers: 10 서울, 11 부산, 12 서울. products: p1 A, p2 B.

    #[test]
    fn measures_are_saved_checked_and_previewed() {
        let mut wb = model_book();
        let v0 = wb.model_version();
        measure(&mut wb, "매출", "SUM(Sales[AMOUNT])");
        assert!(wb.model_version() > v0);
        assert_eq!(wb.measure_preview("[매출]").unwrap(), Scalar::Number(19.0));
        assert_eq!(
            wb.measure_preview("DIVIDE([매출], COUNTROWS(sales))")
                .unwrap(),
            Scalar::Number(3.8)
        );
        assert_eq!(
            wb.measure_preview("COUNT(customers[region]) + DISTINCTCOUNT(sales[cid]) * 10")
                .unwrap(),
            Scalar::Number(43.0)
        );
        assert_eq!(
            wb.measure_preview("DISTINCTCOUNTNOBLANK(sales[cid])")
                .unwrap(),
            Scalar::Number(3.0)
        );
        assert_eq!(
            wb.measure_preview("CALCULATE([매출], customers[region] = \"서울\")")
                .unwrap(),
            Scalar::Number(12.0)
        );
        assert_eq!(
            wb.measure_preview("CALCULATE(SUM(sales[amount]), sales[cid] = BLANK())")
                .unwrap(),
            Scalar::Number(4.0)
        );
        assert_eq!(
            wb.measure_preview("CALCULATE(SUM(sales[amount]), sales[day] < DATE(2026, 2, 1))")
                .unwrap(),
            Scalar::Number(7.0)
        );
        assert_eq!(
            wb.measure_preview("CALCULATE(SUM(sales[amount]), sales[sid] > 99)")
                .unwrap(),
            Scalar::Empty,
            "no rows: blank"
        );
        assert_eq!(
            wb.measure_preview("CALCULATE(COUNTROWS(sales), sales[sid] > 99) + 1")
                .unwrap(),
            Scalar::Number(1.0)
        );
        assert_eq!(
            wb.measure_preview("1/0").unwrap(),
            Scalar::Error("#DIV/0!".into())
        );

        let err = |wb: &mut Workbook, name: &str, e: &str| {
            wb.save_measure(
                None,
                Measure {
                    name: name.into(),
                    table: "sales".into(),
                    expression: e.into(),
                    decimals: None,
                },
            )
            .unwrap_err()
            .to_string()
        };
        assert!(err(&mut wb, "매출", "1").contains("같은 이름의 측정값"));
        assert!(err(&mut wb, "Amount", "1").contains("열 이름과 같습니다"));
        assert!(err(&mut wb, "x", "SUM(sales[nope])").contains("sales[nope]"));
        assert!(err(&mut wb, "x", "SUM(sales[amount]").contains("18번째 글자"));
        assert!(err(&mut wb, "x", "[없음] + 1").contains("측정값이 없습니다"));
        assert!(err(&mut wb, "x", "[x] + 1").contains("순환"));
        assert!(err(&mut wb, "x", "CALCULATE([매출], customers[region] = 1)").contains("숫자"));
        assert!(err(
            &mut wb,
            "x",
            "CALCULATE([매출], sales[day] = \"2026-01-05\")"
        )
        .contains("텍스트"));
        measure(&mut wb, "두배", "[매출] * 2");
        // A cycle through another measure.
        let e = wb
            .save_measure(
                Some("매출"),
                Measure {
                    name: "매출".into(),
                    table: "sales".into(),
                    expression: "[두배]".into(),
                    decimals: None,
                },
            )
            .unwrap_err();
        assert!(e.to_string().contains("순환"), "{e}");
        // Renaming a measure another one uses, and deleting it, are refused.
        assert!(wb
            .save_measure(
                Some("매출"),
                Measure {
                    name: "판매".into(),
                    table: "sales".into(),
                    expression: "SUM(sales[amount])".into(),
                    decimals: None
                }
            )
            .unwrap_err()
            .to_string()
            .contains("[두배]"));
        assert!(wb
            .delete_measure("매출")
            .unwrap_err()
            .to_string()
            .contains("[두배]"));
        wb.delete_measure("두배").unwrap();
        wb.delete_measure("매출").unwrap();
        assert!(wb.data_model().measures.is_empty());
        assert!(wb
            .measure_preview("CALCULATE(COUNTROWS(sales), customers[region] = 1)")
            .unwrap_err()
            .to_string()
            .contains("숫자"));
    }

    #[test]
    fn pivot_values_from_measures_with_calculate_and_all() {
        let mut wb = model_book();
        measure(&mut wb, "매출", "SUM(sales[amount])");
        measure(
            &mut wb,
            "비율",
            "DIVIDE([매출], CALCULATE([매출], ALL(customers)))",
        );
        measure(
            &mut wb,
            "서울",
            "CALCULATE([매출], customers[region] = \"서울\")",
        );
        measure(
            &mut wb,
            "A만",
            "CALCULATE([매출], products[category] IN {\"A\"})",
        );
        let p = wb
            .save_pivot(
                mpivot(
                    &["customers[region]"],
                    None,
                    &["=매출", "=비율", "=서울", "sales[amount]:sum"],
                ),
                false,
            )
            .unwrap();
        assert_eq!(
            p.values[0].field, "매출",
            "measure values are named by the measure"
        );
        assert_eq!(
            grid(&wb, &p),
            vec![
                vec!["region", "매출", "비율", "서울", "합계 : amount"],
                vec!["부산", "1", "0.05263157894736842", "12", "1"],
                vec!["서울", "12", "0.631578947368421", "12", "12"],
                vec!["(비어 있음)", "6", "0.3157894736842105", "12", "6"],
                vec!["총합계", "19", "1", "12", "19"],
            ]
        );
        // A condition on the row field's column replaces each row's item.
        // Columns: the condition on products replaces the column item; ALL on
        // the base table removes every condition it reaches.
        measure(&mut wb, "전체", "CALCULATE([매출], ALL(sales))");
        let p = wb
            .save_pivot(
                mpivot(
                    &["customers[region]"],
                    Some("products[category]"),
                    &["=A만", "=전체"],
                ),
                false,
            )
            .unwrap();
        let g = grid(&wb, &p);
        assert_eq!(
            g[1],
            vec![
                "region",
                "A - A만",
                "A - 전체",
                "B - A만",
                "B - 전체",
                "전체 A만",
                "전체 전체"
            ]
        );
        assert_eq!(g[2], vec!["부산", "1", "19", "1", "19", "1", "19"]);
        assert_eq!(g[3], vec!["서울", "5", "19", "5", "19", "5", "19"]);
        assert_eq!(g[4], vec!["(비어 있음)", "2", "19", "2", "19", "2", "19"]);
        assert_eq!(g[5], vec!["총합계", "8", "19", "8", "19", "8", "19"]);
    }

    #[test]
    fn calculate_conditions_replace_the_same_column_and_filters_stay() {
        let mut wb = model_book();
        measure(&mut wb, "매출", "SUM(sales[amount])");
        measure(
            &mut wb,
            "부산",
            "CALCULATE([매출], customers[region] = \"부산\")",
        );
        // Nested CALCULATE: the inner condition wins on the same column.
        measure(&mut wb, "안쪽", "CALCULATE(CALCULATE([매출], customers[region] = \"서울\"), customers[region] = \"부산\")");
        // Two conditions on one column in one CALCULATE both apply.
        measure(
            &mut wb,
            "없음",
            "CALCULATE([매출], customers[region] = \"부산\", customers[region] = \"서울\")",
        );
        // ALL(column) after an outer condition removes it.
        measure(
            &mut wb,
            "모두",
            "CALCULATE(CALCULATE([매출], ALL(customers[region])), customers[region] = \"부산\")",
        );
        let mut p = mpivot(
            &["products[category]"],
            None,
            &["=매출", "=부산", "=안쪽", "=없음", "=모두"],
        );
        p.filters = vec![PivotFilter {
            field: "customers[region]".into(),
            values: vec!["서울".into()],
        }];
        let p = wb.save_pivot(p, false).unwrap();
        assert_eq!(
            grid(&wb, &p),
            vec![
                vec!["category", "매출", "부산", "안쪽", "없음", "모두"],
                vec!["A", "5", "1", "5", "", "8"],
                vec!["B", "7", "", "7", "", "11"],
                vec!["총합계", "12", "1", "12", "", "19"],
            ]
        );
    }

    #[test]
    fn rows_come_from_the_fields_when_every_value_ignores_them() {
        let mut wb = model_book();
        measure(
            &mut wb,
            "전체",
            "CALCULATE(SUM(sales[amount]), ALL(customers))",
        );
        measure(&mut wb, "고객 수", "COUNTROWS(customers)");
        let p = wb
            .save_pivot(mpivot(&["customers[region]"], None, &["=전체"]), false)
            .unwrap();
        assert_eq!(
            grid(&wb, &p),
            vec![
                vec!["region", "전체"],
                vec!["부산", "19"],
                vec!["서울", "19"],
                vec!["(비어 있음)", "19"],
                vec!["총합계", "19"]
            ]
        );
        // A measure over the one side counts its own rows; rows whose values
        // are all blank are hidden.
        let p = wb
            .save_pivot(mpivot(&["customers[region]"], None, &["=고객 수"]), false)
            .unwrap();
        assert_eq!(
            grid(&wb, &p),
            vec![
                vec!["region", "고객 수"],
                vec!["부산", "1"],
                vec!["서울", "2"],
                vec!["총합계", "3"]
            ]
        );
        // A measure whose table cannot reach a row field is an error.
        let e = wb
            .save_pivot(mpivot(&["products[category]"], None, &["=고객 수"]), false)
            .unwrap_err();
        assert!(e.to_string().contains("닿지 않습니다"), "{e}");
        // Measures belong to data model pivots.
        let mut p = mpivot(&[], None, &["=고객 수"]);
        p.source = crate::extras::PivotSource::Table {
            name: "sales".into(),
        };
        assert!(wb
            .save_pivot(p, false)
            .unwrap_err()
            .to_string()
            .contains("데이터 모델 피벗"));
        assert!(wb
            .save_pivot(mpivot(&[], None, &["=없는것"]), false)
            .unwrap_err()
            .to_string()
            .contains("측정값이 없습니다"));
    }

    #[test]
    fn renaming_a_measure_updates_pivots_and_cards() {
        let mut wb = model_book();
        measure(&mut wb, "매출", "SUM(sales[amount])");
        let p = wb.save_pivot(mpivot(&[], None, &["=매출"]), false).unwrap();
        wb.save_measure(
            Some("매출"),
            Measure {
                name: "판매".into(),
                table: "sales".into(),
                expression: "SUM(sales[amount])".into(),
                decimals: None,
            },
        )
        .unwrap();
        let p = wb.pivots().into_iter().find(|x| x.id == p.id).unwrap();
        assert_eq!(p.values[0].measure.as_deref(), Some("판매"));
        wb.refresh_pivots().unwrap();
        assert_eq!(grid(&wb, &p), vec![vec!["판매"], vec!["19"]]);
    }

    #[test]
    fn measure_cards_take_conditions_on_related_tables() {
        use crate::dashboard::{
            CardAggregate, CardFilter, Dashboard, DashboardItem, ItemView, Widget,
        };
        let mut wb = model_book();
        measure(&mut wb, "매출", "SUM(sales[amount])");
        measure(
            &mut wb,
            "서울 비중",
            "DIVIDE(CALCULATE([매출], customers[region] = \"서울\"), [매출])",
        );
        let card = |measure: &str, filter: Option<CardFilter>| DashboardItem {
            widget: Widget::Card {
                title: measure.into(),
                table: "sales".into(),
                column: None,
                aggregate: CardAggregate::Count,
                filter,
                prefix: String::new(),
                suffix: String::new(),
                decimals: 2,
                measure: Some(measure.into()),
            },
            span: 1,
        };
        let a = |v: &str| {
            Some(CardFilter {
                column: "products[category]".into(),
                values: vec![v.into()],
            })
        };
        let d = wb
            .save_dashboard(Dashboard {
                id: 0,
                name: "d".into(),
                items: vec![
                    card("매출", None),
                    card("매출", a("A")),
                    card("서울 비중", a("B")),
                    card(
                        "매출",
                        Some(CardFilter {
                            column: "pid".into(),
                            values: vec!["p2".into()],
                        }),
                    ),
                    card(
                        "매출",
                        Some(CardFilter {
                            column: "products[nope]".into(),
                            values: vec!["x".into()],
                        }),
                    ),
                    card("없음", None),
                ],
            })
            .unwrap();
        let texts: Vec<String> = wb
            .dashboard_view(d.id)
            .unwrap()
            .into_iter()
            .map(|v| match v {
                ItemView::Card { text, .. } => text,
                ItemView::Missing { message } => format!("missing: {message}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(&texts[..4], &["19.00", "8.00", "0.64", "11.00"]);
        assert!(
            texts[4].starts_with("missing: 열이 없습니다"),
            "{}",
            texts[4]
        );
        assert!(texts[5].contains("측정값이 없습니다"), "{}", texts[5]);
        assert_eq!(
            crate::project::format_version_for(&wb),
            2,
            "an older CellX cannot read measure cards"
        );
    }
}
