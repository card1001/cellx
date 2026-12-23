//! Column expressions in data-sheet functions: `SUMPRODUCT(orders[qty],
//! orders[price])`, `SUMPRODUCT((orders[region]="서울")*orders[amount])`,
//! `SUM(orders[qty]*orders[price])`.
//!
//! The columns of one data sheet are combined row by row with `+ - * /`,
//! comparisons and unary `-`/`+` (so `--`), and the result is summed in one
//! query. Excel's array rules are kept (the calculation engine's SUMPRODUCT,
//! `vendor/ironcalc_base/src/functions/math_and_trigonometry/sumproduct.rs`,
//! and POI `Sumproduct.java`):
//! - a range argument (`orders[qty]`) counts text, TRUE/FALSE and blanks as 0;
//! - in arithmetic a blank is 0, TRUE/FALSE are 1/0 and a text is converted to
//!   a number, or #VALUE! when it is not one; `x/0` is #DIV/0!;
//! - a comparison gives TRUE/FALSE, which SUMPRODUCT and SUM count as 0 until
//!   it is multiplied or negated (`--`);
//! - an error in any row is the result (the first one by argument, then row).
//!
//! `^`, `&`, `%` and the row-by-row functions in `functions.rs` (`YEAR`, `IF`,
//! `ROUND`, `LEFT`, …) can be used on columns as well.

use crate::criteria::numeric_expr;
use crate::data::{quote_ident, ColumnKind, DataStore};
use crate::error::{CellxError, Result};
use crate::value::Scalar;

mod functions;

use super::{
    matching_paren, parse_a1, parse_one_arg, resolve_arg, Arg, CallKind, CellRef, CellResolver,
    CompiledCall, Parser, Resolved, Term,
};

/// Error values in the order of their codes in the generated SQL.
const ERRORS: &[&str] = &[
    "#VALUE!", "#DIV/0!", "#NUM!", "#N/A", "#REF!", "#NAME?", "#NULL!", "#SPILL!", "#CALC!",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    fn sql(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Sub => "-",
            Op::Mul => "*",
            Op::Div => "/",
            Op::Pow => "^",
            Op::Concat => "||",
            Op::Eq => "=",
            Op::Ne => "<>",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
        }
    }

    fn is_comparison(self) -> bool {
        !matches!(self, Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow | Op::Concat)
    }

    /// The comparison's result for two values ordered `a` vs `b`.
    fn holds(self, ord: std::cmp::Ordering) -> bool {
        use std::cmp::Ordering::*;
        match self {
            Op::Eq => ord == Equal,
            Op::Ne => ord != Equal,
            Op::Lt => ord == Less,
            Op::Le => ord != Greater,
            Op::Gt => ord == Greater,
            Op::Ge => ord != Less,
            _ => false,
        }
    }
}

/// An expression over data-sheet columns.
#[derive(Debug, Clone, PartialEq)]
pub enum ColExpr {
    Column { table: String, column: String },
    /// A value that reads no data sheet: a literal, a cell, or an Excel
    /// expression the calculation engine evaluates (`DATE(2026,1,1)`).
    Scalar(Term),
    Error(String),
    Neg(Box<ColExpr>),
    Plus(Box<ColExpr>),
    Paren(Box<ColExpr>),
    Bin(Op, Box<ColExpr>, Box<ColExpr>),
    /// A row-by-row function (`YEAR(orders[date])`), its name in upper case.
    Func(String, Vec<ColExpr>),
}

impl ColExpr {
    /// `orders[qty]` or `(orders[qty])`: a range, not a computed array.
    pub(super) fn as_column(&self) -> Option<(&str, &str)> {
        match self {
            ColExpr::Column { table, column } => Some((table, column)),
            ColExpr::Paren(e) => e.as_column(),
            _ => None,
        }
    }

    fn columns<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            ColExpr::Column { table, .. } => out.push(table),
            ColExpr::Neg(e) | ColExpr::Plus(e) | ColExpr::Paren(e) => e.columns(out),
            ColExpr::Bin(_, a, b) => {
                a.columns(out);
                b.columns(out);
            }
            ColExpr::Func(_, args) => args.iter().for_each(|a| a.columns(out)),
            ColExpr::Scalar(_) | ColExpr::Error(_) => {}
        }
    }
}

// ---------------------------------------------------------------- parsing

/// Parses one argument as a column expression. Fails when it is not one
/// (a function CellX cannot apply row by row, a range such as `A1:A10`).
pub fn parse(text: &str) -> Result<ColExpr> {
    let mut p = Parser { s: text, pos: 0 };
    let e = p.cmp_expr()?;
    p.skip_ws();
    match p.peek() {
        None => Ok(e),
        Some(c) => p.err(&format!("열 식에서 지원하지 않는 문자입니다: {c}")),
    }
}

impl<'a> Parser<'a> {
    fn cmp_expr(&mut self) -> Result<ColExpr> {
        let mut left = self.concat_expr()?;
        loop {
            self.skip_ws();
            let rest = &self.s[self.pos..];
            let (op, len) = if rest.starts_with("<>") {
                (Op::Ne, 2)
            } else if rest.starts_with("<=") {
                (Op::Le, 2)
            } else if rest.starts_with(">=") {
                (Op::Ge, 2)
            } else if rest.starts_with('<') {
                (Op::Lt, 1)
            } else if rest.starts_with('>') {
                (Op::Gt, 1)
            } else if rest.starts_with('=') {
                (Op::Eq, 1)
            } else {
                return Ok(left);
            };
            self.pos += len;
            let right = self.concat_expr()?;
            left = ColExpr::Bin(op, Box::new(left), Box::new(right));
        }
    }

    fn concat_expr(&mut self) -> Result<ColExpr> {
        let mut left = self.add_expr()?;
        loop {
            self.skip_ws();
            if self.peek() != Some('&') {
                return Ok(left);
            }
            self.bump();
            let right = self.add_expr()?;
            left = ColExpr::Bin(Op::Concat, Box::new(left), Box::new(right));
        }
    }

    fn add_expr(&mut self) -> Result<ColExpr> {
        let mut left = self.mul_expr()?;
        loop {
            self.skip_ws();
            let op = match self.peek() {
                Some('+') => Op::Add,
                Some('-') => Op::Sub,
                _ => return Ok(left),
            };
            self.bump();
            let right = self.mul_expr()?;
            left = ColExpr::Bin(op, Box::new(left), Box::new(right));
        }
    }

    fn mul_expr(&mut self) -> Result<ColExpr> {
        let mut left = self.pow_expr()?;
        loop {
            self.skip_ws();
            let op = match self.peek() {
                Some('*') => Op::Mul,
                Some('/') => Op::Div,
                _ => return Ok(left),
            };
            self.bump();
            let right = self.pow_expr()?;
            left = ColExpr::Bin(op, Box::new(left), Box::new(right));
        }
    }

    /// `^`, left to right, below unary minus: `-2^2` is 4 in Excel.
    fn pow_expr(&mut self) -> Result<ColExpr> {
        let mut left = self.unary_expr()?;
        loop {
            self.skip_ws();
            if self.peek() != Some('^') {
                return Ok(left);
            }
            self.bump();
            let right = self.unary_expr()?;
            left = ColExpr::Bin(Op::Pow, Box::new(left), Box::new(right));
        }
    }

    /// A value followed by any number of `%`.
    fn percent_expr(&mut self) -> Result<ColExpr> {
        let mut e = self.primary()?;
        loop {
            self.skip_ws();
            if self.peek() != Some('%') {
                return Ok(e);
            }
            self.bump();
            e = ColExpr::Bin(Op::Div, Box::new(e), Box::new(ColExpr::Scalar(Term::Num(100.0))));
        }
    }

    fn unary_expr(&mut self) -> Result<ColExpr> {
        self.skip_ws();
        match self.peek() {
            Some('-') => {
                self.bump();
                Ok(ColExpr::Neg(Box::new(self.unary_expr()?)))
            }
            Some('+') => {
                self.bump();
                Ok(ColExpr::Plus(Box::new(self.unary_expr()?)))
            }
            _ => self.percent_expr(),
        }
    }

    fn primary(&mut self) -> Result<ColExpr> {
        self.skip_ws();
        let start = self.pos;
        match self.peek() {
            Some('(') => {
                self.bump();
                let e = self.cmp_expr()?;
                self.skip_ws();
                if self.bump() != Some(')') {
                    return self.err(")가 필요합니다");
                }
                Ok(ColExpr::Paren(Box::new(e)))
            }
            Some('"') => Ok(ColExpr::Scalar(Term::Str(self.string()?))),
            Some(c) if c.is_ascii_digit() || c == '.' => {
                let n = self.number()?;
                if matches!(self.peek(), Some(':')) {
                    return self.err("열 식에서 범위는 쓸 수 없습니다");
                }
                Ok(ColExpr::Scalar(Term::Num(n)))
            }
            Some('#') => {
                let rest = self.s[self.pos..].to_ascii_uppercase();
                match ERRORS.iter().find(|e| rest.starts_with(**e)) {
                    Some(e) => {
                        self.pos += e.len();
                        Ok(ColExpr::Error((*e).to_string()))
                    }
                    None => self.err("알 수 없는 오류 값입니다"),
                }
            }
            Some('\'') => {
                let sheet = self.quoted_sheet()?;
                if self.bump() != Some('!') {
                    return self.err("시트 참조 뒤에 !가 필요합니다");
                }
                let r = self.word();
                self.cell(Some(sheet), &r)
            }
            Some(c) if c.is_alphabetic() || c == '_' || c == '$' => {
                let w = self.word();
                match self.peek() {
                    Some('[') => {
                        self.bump();
                        let col_start = self.pos;
                        while !matches!(self.peek(), Some(']') | None) {
                            self.bump();
                        }
                        let column = self.s[col_start..self.pos].trim().to_string();
                        if self.bump() != Some(']') {
                            return self.err("]가 필요합니다");
                        }
                        Ok(ColExpr::Column { table: w, column })
                    }
                    Some('!') => {
                        self.bump();
                        let r = self.word();
                        self.cell(Some(w), &r)
                    }
                    Some('(') => {
                        // A scalar function that reads no data sheet; the
                        // calculation engine evaluates it.
                        let close = matching_paren(self.s, self.pos)
                            .ok_or_else(|| CellxError::Bridge("함수 괄호가 닫히지 않았습니다".into()))?;
                        let text = &self.s[start..close];
                        if text.contains('[') {
                            return self.column_function(&w, close);
                        }
                        self.pos = close;
                        Ok(ColExpr::Scalar(Term::Expr {
                            text: text.to_string(),
                            parsed: parse_one_arg(text).ok().map(Box::new),
                        }))
                    }
                    _ => {
                        let upper = w.to_ascii_uppercase();
                        if upper == "TRUE" || upper == "FALSE" {
                            return Ok(ColExpr::Scalar(Term::Bool(upper == "TRUE")));
                        }
                        if parse_a1(&w).is_some() {
                            return self.cell(None, &w);
                        }
                        // A defined name: the calculation engine evaluates it.
                        Ok(ColExpr::Scalar(Term::Expr { text: w, parsed: None }))
                    }
                }
            }
            Some(c) => self.err(&format!("열 식에서 지원하지 않는 문자입니다: {c}")),
            None => self.err("식이 비어 있습니다"),
        }
    }

    /// A function that reads a column, at its `(`; `close` is after its `)`.
    fn column_function(&mut self, name: &str, close: usize) -> Result<ColExpr> {
        let name = functions::check_name(name)?;
        let inner = &self.s[self.pos + 1..close - 1];
        let args = super::split_top_level(inner)
            .into_iter()
            .map(|a| if a.trim().is_empty() { Ok(ColExpr::Scalar(Term::Num(0.0))) } else { parse(a) })
            .collect::<Result<Vec<_>>>()?;
        functions::check_count(&name, args.len())?;
        self.pos = close;
        Ok(ColExpr::Func(name, args))
    }

    fn cell(&mut self, sheet: Option<String>, r: &str) -> Result<ColExpr> {
        if self.peek() == Some(':') {
            return self.err("열 식에서 범위는 쓸 수 없습니다");
        }
        parse_a1(r)
            .map(|(row, column)| ColExpr::Scalar(Term::Cell(CellRef { sheet, row, column })))
            .ok_or_else(|| CellxError::Bridge(format!("셀 주소가 잘못되었습니다: {r}")))
    }
}

// ---------------------------------------------------------------- SQL

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Kind {
    #[default]
    Num,
    Text,
    Bool,
    /// An empty cell: takes the other operand's type in a comparison.
    Blank,
}

impl Kind {
    /// Excel orders numbers < text < logical values.
    fn rank(self) -> u8 {
        match self {
            Kind::Num | Kind::Blank => 0,
            Kind::Text => 1,
            Kind::Bool => 2,
        }
    }
}

/// One expression as SQL: its value (NULL is a blank), its type and the
/// error code of the row (NULL when the row has none).
#[derive(Default)]
struct Sql {
    val: String,
    kind: Kind,
    err: Option<String>,
    /// Rows of a numeric expression whose value is really a text or a logical
    /// value (`IF(orders[region]="서울",orders[amount])` is FALSE elsewhere).
    other: Option<Other>,
    /// The serials of a date column, which count from 1900 in any workbook.
    serial1900: bool,
}

/// See [`Sql::other`]. `val` holds what arithmetic makes of those rows.
struct Other {
    /// SQL condition: this row is not a number, so SUM and AVERAGE skip it.
    is: String,
    /// The error arithmetic gives for the row (a text that is not a number).
    arith: Option<String>,
}

impl Sql {
    /// The value for functions that count only numbers: NULL when it is not one.
    fn number_only(&self) -> String {
        match &self.other {
            Some(o) => format!("(CASE WHEN {} THEN NULL ELSE COALESCE({}, 0.0) END)", o.is, self.val),
            None => format!("COALESCE({}, 0.0)", self.val),
        }
    }
}

/// The longest SQL one formula may become; nested functions repeat their argument.
pub(super) const MAX_SQL: usize = 200_000;

fn error_code(e: &str) -> usize {
    ERRORS.iter().position(|x| x.eq_ignore_ascii_case(e)).unwrap_or(0)
}

fn coalesce(errs: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let errs: Vec<String> = errs.into_iter().flatten().collect();
    match errs.len() {
        0 => None,
        1 => errs.into_iter().next(),
        _ => Some(format!("COALESCE({})", errs.join(", "))),
    }
}

fn text_literal(s: &str) -> String {
    format!("CAST('{}' AS VARCHAR)", s.replace('\'', "''"))
}

fn number_literal(n: f64) -> String {
    format!("CAST({n:?} AS DOUBLE)")
}

struct Ctx<'a> {
    store: &'a mut DataStore,
    cells: &'a dyn CellResolver,
    table: String,
    /// The workbook's 1904 date system, for date text in arithmetic.
    date1904: bool,
}

impl Ctx<'_> {
    fn scalar(&mut self, v: Scalar) -> Sql {
        match v {
            Scalar::Number(n) => Sql { val: number_literal(n), kind: Kind::Num, err: None, ..Sql::default() },
            Scalar::Text(s) => Sql { val: text_literal(&s), kind: Kind::Text, err: None, ..Sql::default() },
            Scalar::Bool(b) => Sql { val: (if b { "TRUE" } else { "FALSE" }).into(), kind: Kind::Bool, err: None, ..Sql::default() },
            Scalar::Empty => Sql { val: "NULL".into(), kind: Kind::Blank, err: None, ..Sql::default() },
            Scalar::Error(e) => Sql {
                val: "CAST(NULL AS DOUBLE)".into(),
                kind: Kind::Num,
                err: Some(error_code(&e).to_string()),
                ..Sql::default()
            },
        }
    }

    fn sql(&mut self, e: &ColExpr) -> Result<Sql> {
        let x = self.sql_inner(e)?;
        if x.val.len() + x.err.as_ref().map_or(0, String::len) > MAX_SQL {
            return Err(CellxError::Bridge("열 식이 너무 깁니다".into()));
        }
        Ok(x)
    }

    fn sql_inner(&mut self, e: &ColExpr) -> Result<Sql> {
        Ok(match e {
            ColExpr::Func(name, args) => self.function(name, args)?,
            ColExpr::Column { table, column } => {
                let col = self.store.column(&self.table, column).map_err(|_| {
                    CellxError::Bridge(format!("{table}[{column}] 열이 없습니다"))
                })?;
                match col.kind {
                    ColumnKind::Number | ColumnKind::Date | ColumnKind::Timestamp => {
                        let serial1900 = col.kind != ColumnKind::Number;
                        Sql { val: numeric_expr(&col), serial1900, ..Sql::default() }
                    }
                    ColumnKind::Bool => Sql { val: quote_ident(&col.name), kind: Kind::Bool, err: None, ..Sql::default() },
                    ColumnKind::Text | ColumnKind::Other => Sql {
                        // An empty text is a blank cell, as in the criteria (`""`).
                        val: format!("NULLIF(CAST({} AS VARCHAR), '')", quote_ident(&col.name)),
                        kind: Kind::Text,
                        err: None,
                        ..Sql::default()
                    },
                }
            }
            ColExpr::Scalar(t) => match resolve_arg(&Arg(vec![t.clone()]), self.store, self.cells)? {
                Resolved::Value(v) => self.scalar(v),
                Resolved::Column(..) => return Err(CellxError::Bridge("열 식의 값이 잘못되었습니다".into())),
            },
            ColExpr::Error(e) => self.scalar(Scalar::Error(e.clone())),
            ColExpr::Paren(e) | ColExpr::Plus(e) => self.sql(e)?,
            ColExpr::Neg(e) => {
                let x = self.sql(e)?;
                let (v, err) = to_number(x, self.date1904);
                Sql { val: format!("(-{v})"), kind: Kind::Num, err, ..Sql::default() }
            }
            ColExpr::Bin(op, a, b) => {
                let a = self.sql(a)?;
                let b = self.sql(b)?;
                if op.is_comparison() {
                    if a.other.is_some() || b.other.is_some() {
                        return Err(CellxError::Bridge(
                            "열 식에서 숫자와 텍스트·논리값이 섞인 IF 결과는 비교할 수 없습니다".into(),
                        ));
                    }
                    compare(*op, a, b)
                } else if *op == Op::Concat {
                    let (a, ae) = functions::to_text(a)?;
                    let (b, be) = functions::to_text(b)?;
                    Sql { val: format!("({a} || {b})"), kind: Kind::Text, err: coalesce([ae, be]), ..Sql::default() }
                } else {
                    arithmetic(*op, a, b, self.date1904)
                }
            }
        })
    }
}

/// The value as a number for arithmetic, with the row's error. `date1904`: the
/// workbook's date system, so ISO date text becomes the serial a cell would hold.
fn to_number(x: Sql, date1904: bool) -> (String, Option<String>) {
    match x.kind {
        Kind::Num => (format!("COALESCE({}, 0.0)", x.val), coalesce([x.err, x.other.and_then(|o| o.arith)])),
        Kind::Bool => (format!("(CASE WHEN {} THEN 1.0 ELSE 0.0 END)", x.val), x.err),
        Kind::Blank => ("0.0".into(), x.err),
        Kind::Text => {
            // Keep bare SUMPRODUCT range arguments untouched. Only arithmetic
            // coerces text. Reject malformed grouping rather than removing every comma.
            // 1900: day 1 is 1900-01-01 and Excel's phantom 1900-02-29 shifts later days by one.
            // 1904: day 0 is 1904-01-01; earlier dates are not dates (#VALUE!).
            let date = if date1904 {
                "(CASE WHEN try_cast(trim({v}) AS DATE) >= DATE '1904-01-01' THEN
                    CAST(try_cast(trim({v}) AS DATE) - DATE '1904-01-01' AS DOUBLE) END)"
            } else {
                "(CAST(try_cast(trim({v}) AS DATE) - DATE '1899-12-31' AS DOUBLE)
                    + CASE WHEN try_cast(trim({v}) AS DATE) >= DATE '1900-03-01' THEN 1 ELSE 0 END)"
            }
            .replace("{v}", &x.val);
            let t = format!(r"(CASE
                WHEN regexp_full_match(trim({v}), '[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}') THEN {date}
                WHEN regexp_full_match(trim({v}), '[+-]?[$]?([0-9]{{1,3}}(,[0-9]{{3}})+|[0-9]+)([.][0-9]*)?%?') THEN
                    TRY_CAST(translate(trim({v}), ',$%', '') AS DOUBLE)
                    / CASE WHEN ends_with(trim({v}), '%') THEN 100.0 ELSE 1.0 END
                ELSE TRY_CAST(trim({v}) AS DOUBLE) END)", v = x.val);
            let bad = format!(
                "(CASE WHEN {v} IS NOT NULL AND NOT COALESCE(isfinite({t}), FALSE) THEN {code} END)",
                v = x.val,
                code = error_code("#VALUE!"),
            );
            (format!("COALESCE({t}, 0.0)"), coalesce([x.err, Some(bad)]))
        }
    }
}

fn arithmetic(op: Op, a: Sql, b: Sql, date1904: bool) -> Sql {
    let (av, ae) = to_number(a, date1904);
    let (bv, be) = to_number(b, date1904);
    if op == Op::Div {
        let div0 = format!("(CASE WHEN {bv} = 0 THEN {} END)", error_code("#DIV/0!"));
        return Sql {
            val: format!("(CASE WHEN {bv} = 0 THEN NULL ELSE {av} / {bv} END)"),
            kind: Kind::Num,
            err: coalesce([ae, be, Some(div0)]),
            ..Sql::default()
        };
    }
    if op == Op::Pow {
        // Excel: 0^0 is #NUM!, 0 to a negative power #DIV/0!.
        let err = format!(
            "(CASE WHEN {av} = 0 AND {bv} < 0 THEN {} WHEN ({av} = 0 AND {bv} = 0) OR ({av} < 0 AND {bv} <> floor({bv})) THEN {num}
                WHEN NOT isfinite(pow({av}, {bv})) THEN {num} END)",
            error_code("#DIV/0!"),
            num = error_code("#NUM!"),
        );
        return Sql {
            val: format!("(CASE WHEN {av} = 0 AND {bv} <= 0 THEN NULL ELSE pow({av}, {bv}) END)"),
            err: coalesce([ae, be, Some(err)]),
            ..Sql::default()
        };
    }
    Sql { val: format!("({av} {} {bv})", op.sql()), kind: Kind::Num, err: coalesce([ae, be]), ..Sql::default() }
}

/// `x` compared as a value of `kind`, a blank becoming that type's empty value.
fn comparable(x: &Sql, kind: Kind) -> String {
    let v = if x.kind == Kind::Blank { "NULL" } else { x.val.as_str() };
    match kind {
        Kind::Num | Kind::Blank => format!("COALESCE({v}, 0.0)"),
        Kind::Text => format!("lower(COALESCE({v}, ''))"),
        Kind::Bool => format!("COALESCE({v}, FALSE)"),
    }
}

fn compare(op: Op, a: Sql, b: Sql) -> Sql {
    let err = coalesce([a.err.clone(), b.err.clone()]);
    let o = op.sql();
    let val = match (a.kind, b.kind) {
        (Kind::Blank, Kind::Blank) => (if op.holds(std::cmp::Ordering::Equal) { "TRUE" } else { "FALSE" }).into(),
        (ka, kb) if ka == kb || ka == Kind::Blank || kb == Kind::Blank => {
            let k = if ka == Kind::Blank { kb } else { ka };
            format!("({} {o} {})", comparable(&a, k), comparable(&b, k))
        }
        (ka, kb) => {
            // Different types: a blank takes the other type, otherwise the
            // order is numbers < text < logical values.
            let by_type = op.holds(ka.rank().cmp(&kb.rank()));
            format!(
                "(CASE WHEN {av} IS NULL THEN {} {o} {} WHEN {bv} IS NULL THEN {} {o} {} ELSE {} END)",
                comparable(&Sql { val: "NULL".into(), kind: kb, err: None, ..Sql::default() }, kb),
                comparable(&b, kb),
                comparable(&a, ka),
                comparable(&Sql { val: "NULL".into(), kind: ka, err: None, ..Sql::default() }, ka),
                if by_type { "TRUE" } else { "FALSE" },
                av = a.val,
                bv = b.val,
            )
        }
    };
    Sql { val, kind: Kind::Bool, err, ..Sql::default() }
}

/// A group key of `GROUPBY`: what identifies it (text regardless of case, NULL
/// for a blank) and what it shows.
pub(super) struct RowKey {
    pub id: String,
    pub shown: String,
    pub err: Option<String>,
}

/// A value column of `GROUPBY`: the number (NULL is skipped) and whether the
/// row has any value (`COUNTA`).
pub(super) struct RowValue {
    pub number: String,
    pub filled: String,
    pub err: Option<String>,
}

/// Compiles the row-by-row expressions of a call that groups rows.
pub(super) struct RowCompiler<'a>(Ctx<'a>);

impl<'a> RowCompiler<'a> {
    pub fn new(store: &'a mut DataStore, cells: &'a dyn CellResolver, table: &str) -> Self {
        RowCompiler(Ctx { store, cells, table: table.to_string(), date1904: cells.date1904() })
    }

    pub fn key(&mut self, function: &str, e: &ColExpr) -> Result<RowKey> {
        let x = self.0.sql(e)?;
        if x.other.is_some() {
            return Err(CellxError::Bridge(format!(
                "{function}: 숫자와 텍스트·논리값이 섞인 IF 결과로는 묶을 수 없습니다"
            )));
        }
        // A computed value is never blank: arithmetic makes 0 of a blank cell.
        let val = match x.kind {
            Kind::Num if e.as_column().is_none() => format!("COALESCE({}, 0.0)", x.val),
            _ => x.val,
        };
        let id = match x.kind {
            Kind::Num => format!("({val} + 0.0)"),
            Kind::Text => format!("NULLIF(lower({val}), '')"),
            Kind::Bool | Kind::Blank => val.clone(),
        };
        Ok(RowKey { id, shown: val, err: x.err })
    }

    pub fn value(&mut self, e: &ColExpr) -> Result<RowValue> {
        let is_range = e.as_column().is_some();
        let x = self.0.sql(e)?;
        let number = match x.kind {
            Kind::Num if is_range => x.val.clone(),
            Kind::Num => x.number_only(),
            _ => "CAST(NULL AS DOUBLE)".into(),
        };
        let filled = if is_range { format!("({}) IS NOT NULL", x.val) } else { "TRUE".into() };
        Ok(RowValue { number, filled, err: x.err })
    }

    /// The condition of `filter_array` and the row's error.
    pub fn condition(&mut self, function: &str, e: &ColExpr) -> Result<(String, Option<String>)> {
        let x = self.0.sql(e)?;
        let condition = match x.kind {
            Kind::Bool => format!("COALESCE({}, FALSE)", x.val),
            Kind::Num if x.other.is_none() => format!("COALESCE({}, 0.0) <> 0", x.val),
            _ => {
                return Err(CellxError::Bridge(format!("{function}: filter_array는 TRUE/FALSE나 숫자여야 합니다")))
            }
        };
        Ok((condition, x.err))
    }
}

/// One argument of SUMPRODUCT or SUM.
pub enum Input {
    Expr(ColExpr),
    /// A value that is not an array (`SUMPRODUCT(orders[qty], 2)`).
    Scalar,
}

/// The one data sheet whose columns the expressions read.
pub(super) fn single_table(function: &str, exprs: &[ColExpr], store: &DataStore) -> Result<String> {
    let mut tables: Vec<String> = Vec::new();
    for e in exprs {
        let mut names = Vec::new();
        e.columns(&mut names);
        for n in names {
            let canonical = store
                .canonical_table(n)
                .ok_or_else(|| CellxError::UnknownTable(n.to_string()))?;
            if !tables.contains(&canonical) {
                tables.push(canonical);
            }
        }
    }
    match tables.len() {
        1 => Ok(tables.remove(0)),
        0 => {
            return Err(CellxError::Bridge(format!(
                "{function}의 인수에 데이터 시트 열이 없습니다"
            )))
        }
        _ => {
            return Err(CellxError::Bridge(format!(
                "{function}: 열 식의 열은 모두 같은 데이터 시트에 있어야 합니다 ({}). 다른 데이터 시트의 열은 행이 맞춰지지 않습니다",
                tables.join(", ")
            )))
        }
    }
}

/// The first error of the rows of an expression, in row order.
fn first_error(err: &str) -> String {
    format!("arg_min({err}, _rid) FILTER (WHERE ({err}) IS NOT NULL)")
}

/// Compiles a statistic (`AVERAGE`, `MEDIAN`, …) of a column expression. Like a
/// range, a computed array counts only its numbers; `COUNT` also skips errors,
/// the other functions result in the first one.
pub fn compile_statistic(
    function: &str,
    expr: &ColExpr,
    k: Option<f64>,
    store: &mut DataStore,
    cells: &dyn CellResolver,
) -> Result<CompiledCall> {
    let table = single_table(function, std::slice::from_ref(expr), store)?;
    let mut ctx = Ctx { store, cells, table: table.clone(), date1904: cells.date1904() };
    let x = ctx.sql(expr)?;
    // A range (`(orders[qty])`) skips blanks and errors are not computed from it.
    let is_range = expr.as_column().is_some();
    let mut value = match x.kind {
        Kind::Num if is_range => x.val,
        Kind::Num => x.number_only(),
        _ => "CAST(NULL AS DOUBLE)".into(),
    };
    let mut err = "CAST(NULL AS INTEGER)".to_string();
    if let Some(e) = x.err.filter(|_| !is_range) {
        value = format!("CASE WHEN ({e}) IS NULL THEN {value} END");
        if function != "COUNT" {
            err = first_error(&e);
        }
    }
    let (select, if_empty) = super::statistic_sql(function, &value, k);
    let sql = format!("SELECT {select}, {err} FROM {}", quote_ident(&table));
    if sql.len() > MAX_SQL {
        return Err(CellxError::Bridge(format!("{function}: 열 식이 너무 깁니다")));
    }
    Ok(CompiledCall { sql, params: vec![], tables: vec![table], kind: CallKind::Checked, if_empty })
}

/// Compiles `SUMPRODUCT(args)` or `SUM(expr)`: the sum over the rows of the
/// product of the arguments, plus the first error.
pub fn compile_sum(
    function: &str,
    args: Vec<Input>,
    store: &mut DataStore,
    cells: &dyn CellResolver,
) -> Result<CompiledCall> {
    if args.is_empty() || (function == "SUM" && args.len() != 1) {
        return Err(CellxError::Bridge(format!("{function}의 인수 개수가 맞지 않습니다")));
    }
    let mut exprs = Vec::with_capacity(args.len());
    for a in args {
        match a {
            Input::Expr(e) => exprs.push(e),
            // A single value against a column of rows: the shapes differ.
            Input::Scalar => return Ok(super::constant(Scalar::Error("#VALUE!".into()))),
        }
    }

    let table = single_table(function, &exprs, store)?;

    let mut ctx = Ctx { store, cells, table: table.clone(), date1904: cells.date1904() };
    let mut factors = Vec::new();
    let mut errors = Vec::new();
    for e in &exprs {
        let x = ctx.sql(e)?;
        // A range (`orders[qty]`) and a computed array alike count only
        // numbers; text, TRUE/FALSE and blanks are 0.
        let is_range = e.as_column().is_some();
        let factor = match x.kind {
            Kind::Num => format!("COALESCE({}, 0.0)", x.number_only()),
            _ => "0.0".into(),
        };
        factors.push(factor);
        if !is_range {
            if let Some(err) = x.err {
                errors.push(first_error(&err));
            }
        }
    }
    let err = match errors.len() {
        0 => "CAST(NULL AS INTEGER)".to_string(),
        1 => errors.remove(0),
        _ => format!("COALESCE({})", errors.join(", ")),
    };
    let sql = format!(
        "SELECT SUM({}), {err} FROM {}",
        factors.join(" * "),
        quote_ident(&table)
    );
    if sql.len() > MAX_SQL {
        return Err(CellxError::Bridge(format!("{function}: 열 식이 너무 깁니다")));
    }
    Ok(CompiledCall {
        sql,
        params: vec![],
        tables: vec![table],
        kind: CallKind::Checked,
        if_empty: Scalar::Number(0.0),
    })
}

/// Turns a `Checked` row (sum, error code) into the result.
pub fn checked_result(row: &[Scalar], if_empty: &Scalar) -> Scalar {
    if let Some(Scalar::Number(code)) = row.get(1) {
        let i = *code as usize;
        return Scalar::Error(ERRORS.get(i).unwrap_or(&"#VALUE!").to_string());
    }
    match row.first() {
        Some(Scalar::Number(n)) if n.is_finite() => Scalar::Number(*n),
        Some(Scalar::Number(_)) => Scalar::Error("#NUM!".into()),
        _ => if_empty.clone(),
    }
}
