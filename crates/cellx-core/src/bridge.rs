//! The formula → SQL bridge.
//!
//! A formula such as `=ROUND(SUMIFS(sales[amount], sales[region], B1), 0)` refers to a
//! data sheet (`sales`) that may hold tens of millions of rows. The calculation engine
//! never sees those rows. Instead, every *bridge call* inside the formula
//! (`SUMIFS(sales[...], ...)`) is executed in DuckDB, and the call is replaced by
//! its result before the formula reaches the calculation engine:
//! `=ROUND(1234.5, 0)`.
//!
//! Supported bridge calls (when their ranges are data-sheet columns):
//! SUM, COUNT, COUNTA, AVERAGE, MIN, MAX, SUMIF, COUNTIF, AVERAGEIF,
//! SUMIFS, COUNTIFS, AVERAGEIFS, MINIFS, MAXIFS, XLOOKUP, SUMPRODUCT, and
//! `DQUERY(sql)`, which spills a whole query result as a dynamic array.
//! `SUMPRODUCT` and `SUM` also take expressions over the columns of one data
//! sheet (`SUM(orders[qty]*orders[price])`, see [`colexpr`]). `GROUPBY` and
//! `PIVOTBY` spill the groups of one data sheet (see [`groupby`]).

mod colexpr;
mod groupby;

use duckdb::types::Value;
use serde::{Deserialize, Serialize};

use crate::criteria::{criterion_sql, numeric_expr};
use crate::data::{quote_ident, ColumnInfo, DataStore};
use crate::error::{CellxError, Result};
use crate::model::JoinPlan;
use crate::value::Scalar;

/// Maximum number of result rows `DQUERY` spills into the sheet.
pub const DQUERY_MAX_ROWS: usize = 10_000;
/// Maximum number of data cells materialized by one DQUERY result.
pub const DQUERY_MAX_CELLS: usize = 100_000;

const AGGREGATES: &[&str] = &[
    "SUM", "COUNT", "COUNTA", "AVERAGE", "MIN", "MAX", "SUMIF", "COUNTIF", "AVERAGEIF", "SUMIFS",
    "COUNTIFS", "AVERAGEIFS", "MINIFS", "MAXIFS", "XLOOKUP", "SUMPRODUCT", "MEDIAN", "STDEV",
    "STDEV.S", "STDEVP", "STDEV.P", "VAR", "VAR.S", "VARP", "VAR.P", "PERCENTILE",
    "PERCENTILE.INC", "QUARTILE", "QUARTILE.INC",
];

/// Functions of one range that skip text, TRUE/FALSE and blanks, and also take
/// a column expression (`AVERAGE(orders[amount]*2)`). `PERCENTILE` and
/// `QUARTILE` take a second value.
const STATISTICS: &[&str] = &[
    "COUNT", "AVERAGE", "MIN", "MAX", "MEDIAN", "STDEV", "STDEV.S", "STDEVP", "STDEV.P", "VAR",
    "VAR.S", "VARP", "VAR.P", "PERCENTILE", "PERCENTILE.INC", "QUARTILE", "QUARTILE.INC",
];

/// A function over the columns of data sheets.
fn is_data_function(name: &str) -> bool {
    AGGREGATES.contains(&name) || groupby::FUNCTIONS.contains(&name)
}

fn takes_k(f: &str) -> bool {
    f.starts_with("PERCENTILE") || f.starts_with("QUARTILE")
}

/// The SQL aggregate of a [`STATISTICS`] function over the row values `v` (NULL
/// is skipped) and the result when there are not enough numbers.
fn statistic_sql(f: &str, v: &str, k: Option<f64>) -> (String, Scalar) {
    let error = |e: &str| Scalar::Error(e.into());
    match f {
        "COUNT" => (format!("COUNT({v})"), Scalar::Number(0.0)),
        "AVERAGE" => (format!("AVG({v})"), error("#DIV/0!")),
        "MIN" => (format!("MIN({v})"), Scalar::Number(0.0)),
        "MAX" => (format!("MAX({v})"), Scalar::Number(0.0)),
        "STDEV" | "STDEV.S" => (format!("stddev_samp({v})"), error("#DIV/0!")),
        "STDEVP" | "STDEV.P" => (format!("stddev_pop({v})"), error("#DIV/0!")),
        "VAR" | "VAR.S" => (format!("var_samp({v})"), error("#DIV/0!")),
        "VARP" | "VAR.P" => (format!("var_pop({v})"), error("#DIV/0!")),
        // MEDIAN, PERCENTILE(.INC) and QUARTILE(.INC): linear interpolation at k·(n−1).
        _ => (format!("quantile_cont({v}, {:?})", k.unwrap_or(0.5)), error("#NUM!")),
    }
}

/// The fraction `PERCENTILE`'s k or `QUARTILE`'s quart stands for, or the
/// error the call results in.
fn quantile_k(f: &str, v: Scalar) -> std::result::Result<f64, Scalar> {
    let n = match v {
        Scalar::Number(n) => n,
        Scalar::Bool(b) => f64::from(u8::from(b)),
        Scalar::Empty => 0.0,
        Scalar::Text(s) => s.trim().parse().map_err(|_| Scalar::Error("#VALUE!".into()))?,
        Scalar::Error(e) => return Err(Scalar::Error(e)),
    };
    let k = if f.starts_with("QUARTILE") { n.trunc() / 4.0 } else { n };
    if (0.0..=1.0).contains(&k) {
        Ok(k)
    } else {
        Err(Scalar::Error("#NUM!".into()))
    }
}

/// A function name without the prefixes xlsx files put before newer functions.
fn plain_name(name: &str) -> &str {
    let name = name.strip_prefix("_XLFN.").unwrap_or(name);
    name.strip_prefix("_XLWS.").unwrap_or(name)
}

/// Whether `inner` is `UNIQUE(table[column])` of a data sheet, the form
/// `ROWS` and `COUNTA` count as distinct values.
fn is_unique_column(inner: &str, is_table: &dyn Fn(&str) -> bool) -> bool {
    let Ok(Arg(terms)) = parse_one_arg(inner.trim()) else {
        return false;
    };
    match terms.as_slice() {
        [Term::Function { name, args }] if plain_name(name) == "UNIQUE" => {
            matches!(args.as_slice(), [Arg(a)] if matches!(a.as_slice(), [Term::Column { table, .. }] if is_table(table)))
        }
        _ => false,
    }
}

/// A reference to a single cell of the calculation engine, e.g. `Sheet2!$B$4`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellRef {
    pub sheet: Option<String>,
    pub row: i32,
    pub column: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    Str(String),
    Num(f64),
    Bool(bool),
    Cell(CellRef),
    /// `table[column]`
    Column { table: String, column: String },
    /// A scalar Excel function evaluated before its enclosing data-sheet function.
    Function { name: String, args: Vec<Arg> },
    /// A whole argument that reads no data sheet but is more than strings,
    /// numbers, cells and `&` (`">="&DATE(2025,1,1)`, `B1-30`): the
    /// calculation engine evaluates it ([`CellResolver::evaluate`]). `parsed`
    /// is the same argument in the bridge's own syntax when it has one, used
    /// when no engine is at hand.
    Expr { text: String, parsed: Option<Box<Arg>> },
    /// An expression over data-sheet columns (`orders[qty]*orders[price]`),
    /// accepted by `SUMPRODUCT` and `SUM`.
    Calc(Box<colexpr::ColExpr>),
}

/// One argument: terms joined with `&`.
#[derive(Debug, Clone, PartialEq)]
pub struct Arg(pub Vec<Term>);

#[derive(Debug, Clone, PartialEq)]
pub struct BridgeCall {
    pub function: String,
    pub args: Vec<Arg>,
    /// Byte span of the call inside the formula text.
    pub span: (usize, usize),
}

/// Result of a bridge call, ready to be put back into the formula.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeValue {
    Scalar(Scalar),
    /// A 2-D array (header row first for DQUERY).
    Array(Vec<Vec<Scalar>>),
}

impl BridgeValue {
    pub fn to_formula_literal(&self) -> String {
        match self {
            BridgeValue::Scalar(s) => s.to_formula_literal(),
            BridgeValue::Array(rows) => {
                if rows.is_empty() {
                    return "#CALC!".into();
                }
                let body: Vec<String> = rows
                    .iter()
                    .map(|r| {
                        r.iter()
                            .map(|v| match v {
                                // Array constants accept only constants, not parenthesised negatives.
                                Scalar::Number(n) if *n < 0.0 => crate::value::number_text(*n),
                                Scalar::Empty => "\"\"".to_string(),
                                other => other.to_formula_literal(),
                            })
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .collect();
                format!("{{{}}}", body.join(";"))
            }
        }
    }
}

// ---------------------------------------------------------------- lexing helpers

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.'
}

/// Finds the end (exclusive) of the parenthesised group starting at `open`.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let bytes: Vec<(usize, char)> = text[open..].char_indices().collect();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut in_bracket = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        let (off, c) = bytes[i];
        if in_string {
            if c == '"' {
                if i + 1 < bytes.len() && bytes[i + 1].1 == '"' {
                    i += 1;
                } else {
                    in_string = false;
                }
            }
        } else if c == '"' {
            in_string = true;
        } else if c == '[' {
            in_bracket += 1;
        } else if c == ']' {
            in_bracket -= 1;
        } else if in_bracket == 0 && c == '(' {
            depth += 1;
        } else if in_bracket == 0 && c == ')' {
            depth -= 1;
            if depth == 0 {
                return Some(open + off + 1);
            }
        }
        i += 1;
    }
    None
}

/// Finds bridge calls in a formula. `is_table` says whether a name is a data sheet.
pub fn find_calls(formula: &str, is_table: &dyn Fn(&str) -> bool) -> Vec<Result<BridgeCall>> {
    let mut calls = Vec::new();
    let chars: Vec<(usize, char)> = formula.char_indices().collect();
    let mut i = 0;
    let mut in_string = false;
    while i < chars.len() {
        let (off, c) = chars[i];
        if in_string {
            if c == '"' {
                if i + 1 < chars.len() && chars[i + 1].1 == '"' {
                    i += 1;
                } else {
                    in_string = false;
                }
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_string = true;
            i += 1;
            continue;
        }
        let starts_ident = (c.is_alphabetic() || c == '_')
            && (i == 0 || !is_ident_char(chars[i - 1].1));
        if !starts_ident {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && is_ident_char(chars[j].1) {
            j += 1;
        }
        let name_end = if j < chars.len() { chars[j].0 } else { formula.len() };
        let name = formula[off..name_end].to_ascii_uppercase();
        let name = name.strip_prefix("_XLFN.").unwrap_or(&name).to_string();
        let is_call = j < chars.len() && chars[j].1 == '(';
        if !is_call {
            i = j.max(i + 1);
            continue;
        }
        let cube = matches!(name.as_str(), "CUBEVALUE" | "CUBEMEMBER");
        let is_bridge_name =
            cube || name == "DQUERY" || name == "ROWS" || is_data_function(&name);
        if !is_bridge_name {
            i = j + 1;
            continue;
        }
        let open = chars[j].0;
        let Some(close) = matching_paren(formula, open) else {
            i = j + 1;
            continue;
        };
        let inner = &formula[open + 1..close - 1];
        // `ROWS` is a data-sheet function only as `ROWS(UNIQUE(table[column]))`.
        let refers_to_table = if cube {
            inner.trim_start().get(..23).is_some_and(|s| s.eq_ignore_ascii_case(r#""ThisWorkbookDataModel""#))
        } else if name == "ROWS" {
            is_unique_column(inner, is_table)
        } else {
            name == "DQUERY" || mentions_table(inner, is_table)
        };
        if refers_to_table && has_nested_bridge_call(inner, is_table) {
            // Resolve the innermost data-sheet call first; the workbook re-scans
            // the rewritten formula so the enclosing call is parsed on the next pass.
            i = j + 1;
        } else if refers_to_table {
            let args = if groupby::FUNCTIONS.contains(&name.as_str()) {
                groupby::parse_args(inner, is_table)
            } else {
                parse_call_args(inner, is_table)
            };
            let parsed = args.map(|args| BridgeCall {
                function: name.clone(),
                args,
                span: (off, close),
            });
            calls.push(parsed.map_err(|e| match e {
                CellxError::Bridge(m) => CellxError::Bridge(format!("{name}: {m}")),
                other => other,
            }));
            while i < chars.len() && chars[i].0 < close {
                i += 1;
            }
        } else {
            i = j + 1;
        }
    }
    calls
}

/// Returns true when the expression contains a nested bridge call that actually
/// references a data table. Ordinary Excel functions remain calculation-engine
/// expressions and do not force the enclosing bridge call to be split.
fn has_nested_bridge_call(inner: &str, is_table: &dyn Fn(&str) -> bool) -> bool {
    let chars: Vec<(usize, char)> = inner.char_indices().collect();
    let mut i = 0;
    let mut in_string = false;
    while i < chars.len() {
        let (off, c) = chars[i];
        if in_string {
            if c == '"' {
                if i + 1 < chars.len() && chars[i + 1].1 == '"' {
                    i += 2;
                    continue;
                }
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_string = true;
            i += 1;
            continue;
        }
        let starts_ident = (c.is_alphabetic() || c == '_')
            && (i == 0 || !is_ident_char(chars[i - 1].1));
        if !starts_ident {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && is_ident_char(chars[j].1) {
            j += 1;
        }
        let end = if j < chars.len() { chars[j].0 } else { inner.len() };
        let raw = inner[off..end].to_ascii_uppercase();
        let name = raw.strip_prefix("_XLFN.").unwrap_or(&raw);
        if j < chars.len() && chars[j].1 == '('
            && (name == "DQUERY" || name == "ROWS" || is_data_function(name))
        {
            let open = chars[j].0;
            if let Some(close) = matching_paren(inner, open) {
                let args = &inner[open + 1..close - 1];
                let data_call = if name == "ROWS" {
                    is_unique_column(args, is_table)
                } else {
                    name == "DQUERY" || mentions_table(args, is_table)
                };
                if data_call {
                    return true;
                }
            }
        }
        i = j.max(i + 1);
    }
    false
}

fn mentions_table(inner: &str, is_table: &dyn Fn(&str) -> bool) -> bool {
    let chars: Vec<(usize, char)> = inner.char_indices().collect();
    let mut in_string = false;
    let mut start: Option<usize> = None;
    let mut i = 0;

    while i < chars.len() {
        let (off, c) = chars[i];
        if c == '"' {
            // Excel escapes a quote inside a string by doubling it (""), so
            // an escaped quote must not end the string literal.
            if in_string && i + 1 < chars.len() && chars[i + 1].1 == '"' {
                i += 2;
                continue;
            }
            in_string = !in_string;
            start = None;
            i += 1;
            continue;
        }
        if in_string {
            i += 1;
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            if start.is_none() {
                start = Some(off);
            }
        } else {
            if c == '[' {
                if let Some(s) = start {
                    if is_table(&inner[s..off]) {
                        return true;
                    }
                }
            }
            start = None;
        }
        i += 1;
    }
    false
}

// ---------------------------------------------------------------- argument parser

struct Parser<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.s[self.pos..].chars().next()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.bump();
        }
    }
    fn err<T>(&self, msg: &str) -> Result<T> {
        Err(CellxError::Bridge(format!("{msg} (위치 {})", self.pos)))
    }

    fn string(&mut self) -> Result<String> {
        self.bump(); // opening quote
        let mut out = String::new();
        loop {
            match self.bump() {
                Some('"') => {
                    if self.peek() == Some('"') {
                        self.bump();
                        out.push('"');
                    } else {
                        return Ok(out);
                    }
                }
                Some(c) => out.push(c),
                None => return self.err("문자열이 닫히지 않았습니다"),
            }
        }
    }

    fn number(&mut self) -> Result<f64> {
        let start = self.pos;
        if matches!(self.peek(), Some('-') | Some('+')) {
            self.bump();
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.' || c == 'E' || c == 'e')
        {
            let c = self.bump();
            if matches!(c, Some('E') | Some('e')) && matches!(self.peek(), Some('-') | Some('+')) {
                self.bump();
            }
        }
        let text = &self.s[start..self.pos];
        if self.peek() == Some('%') {
            self.bump();
            return text
                .parse::<f64>()
                .map(|v| v / 100.0)
                .or_else(|_| self.err("숫자 형식이 잘못되었습니다"));
        }
        text.parse::<f64>().or_else(|_| self.err("숫자 형식이 잘못되었습니다"))
    }

    fn word(&mut self) -> String {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_' || c == '$' || c == '.') {
            self.bump();
        }
        self.s[start..self.pos].to_string()
    }

    fn quoted_sheet(&mut self) -> Result<String> {
        self.bump();
        let mut out = String::new();
        loop {
            match self.bump() {
                Some('\'') => {
                    if self.peek() == Some('\'') {
                        self.bump();
                        out.push('\'');
                    } else {
                        return Ok(out);
                    }
                }
                Some(c) => out.push(c),
                None => return self.err("시트 이름이 닫히지 않았습니다"),
            }
        }
    }

    fn term(&mut self) -> Result<Term> {
        self.skip_ws();
        match self.peek() {
            Some('"') => Ok(Term::Str(self.string()?)),
            Some(c) if c.is_ascii_digit() || c == '-' || c == '+' || c == '.' => {
                Ok(Term::Num(self.number()?))
            }
            Some('\'') => {
                let sheet = self.quoted_sheet()?;
                if self.bump() != Some('!') {
                    return self.err("시트 참조 뒤에 !가 필요합니다");
                }
                let r = self.word();
                parse_a1(&r)
                    .map(|(row, column)| Term::Cell(CellRef { sheet: Some(sheet), row, column }))
                    .ok_or_else(|| CellxError::Bridge(format!("셀 주소가 잘못되었습니다: {r}")))
            }
            Some(c) if c.is_alphabetic() || c == '_' || c == '$' => {
                let w = self.word();
                match self.peek() {
                    Some('[') => {
                        self.bump();
                        let start = self.pos;
                        while !matches!(self.peek(), Some(']') | None) {
                            self.bump();
                        }
                        let column = self.s[start..self.pos].trim().to_string();
                        if self.bump() != Some(']') {
                            return self.err("]가 필요합니다");
                        }
                        Ok(Term::Column { table: w, column })
                    }
                    Some('!') => {
                        self.bump();
                        let r = self.word();
                        parse_a1(&r)
                            .map(|(row, column)| Term::Cell(CellRef { sheet: Some(w.clone()), row, column }))
                            .ok_or_else(|| CellxError::Bridge(format!("셀 주소가 잘못되었습니다: {r}")))
                    }
                    Some('(') => {
                        let open = self.pos;
                        let close = matching_paren(self.s, open)
                            .ok_or_else(|| CellxError::Bridge("함수 괄호가 닫히지 않았습니다".into()))?;
                        let args = parse_args(&self.s[open + 1..close - 1])?;
                        self.pos = close;
                        Ok(Term::Function { name: w.to_ascii_uppercase(), args })
                    }
                    _ => {
                        let upper = w.to_ascii_uppercase();
                        if upper == "TRUE" || upper == "FALSE" {
                            return Ok(Term::Bool(upper == "TRUE"));
                        }
                        parse_a1(&w)
                            .map(|(row, column)| Term::Cell(CellRef { sheet: None, row, column }))
                            .ok_or_else(|| {
                                CellxError::Bridge(format!(
                                    "지원하지 않는 인수입니다: {w} (문자열, 숫자, 셀 주소, 표[열], 스칼라 함수만 가능)"
                                ))
                            })
                    }
                }
            }
            Some(c) => self.err(&format!("지원하지 않는 문자입니다: {c}")),
            None => self.err("인수가 비어 있습니다"),
        }
    }

    fn arg(&mut self) -> Result<Arg> {
        let mut terms = vec![self.term()?];
        loop {
            self.skip_ws();
            if self.peek() == Some('&') {
                self.bump();
                terms.push(self.term()?);
            } else {
                return Ok(Arg(terms));
            }
        }
    }
}

/// Splits a call's argument text at its top-level commas (outside strings,
/// parentheses, braces and brackets).
fn split_top_level(inner: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut in_sheet_name = false;
    let mut start = 0;
    let mut chars = inner.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if in_sheet_name {
            // 'Q1, Q2'!A1: a doubled quote stays inside the name.
            if c == '\'' {
                if matches!(chars.peek(), Some((_, '\''))) {
                    chars.next();
                } else {
                    in_sheet_name = false;
                }
            }
            continue;
        }
        if in_string {
            if c == '"' {
                if matches!(chars.peek(), Some((_, '"'))) {
                    chars.next();
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '\'' => in_sheet_name = true,
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[start..]);
    parts
}

fn has_function(arg: &Arg) -> bool {
    arg.0.iter().any(|t| matches!(t, Term::Function { .. } | Term::Expr { .. }))
}

/// Parses the arguments of a data-sheet call. An argument in the bridge's
/// own syntax (strings, numbers, cells, `표[열]`, `&`) is kept as parsed; any
/// other argument that reads no data sheet (a function such as `DATE`,
/// arithmetic, a name) becomes [`Term::Expr`] for the calculation engine.
fn parse_call_args(inner: &str, is_table: &dyn Fn(&str) -> bool) -> Result<Vec<Arg>> {
    if inner.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut args = Vec::new();
    for raw in split_top_level(inner) {
        let text = raw.trim();
        let strict = parse_one_arg(text);
        match strict {
            Ok(arg) if !has_function(&arg) => args.push(arg),
            strict if !text.is_empty() && !mentions_table(text, is_table) => {
                args.push(Arg(vec![Term::Expr {
                    text: text.to_string(),
                    parsed: strict.ok().map(Box::new),
                }]));
            }
            strict => match colexpr::parse(text) {
                // Columns combined with operators: SUMPRODUCT and SUM compile it.
                Ok(e) if !matches!(e, colexpr::ColExpr::Column { .. }) => {
                    args.push(Arg(vec![Term::Calc(Box::new(e))]))
                }
                // Both failed: the column expression says what it does not take.
                Err(e) if strict.is_err() => return Err(e),
                _ => args.push(strict?),
            },
        }
    }
    Ok(args)
}

fn parse_one_arg(text: &str) -> Result<Arg> {
    let mut p = Parser { s: text, pos: 0 };
    let arg = p.arg()?;
    p.skip_ws();
    match p.bump() {
        None => Ok(arg),
        Some(c) => p.err(&format!("예상하지 못한 문자입니다: {c}")),
    }
}

fn parse_args(inner: &str) -> Result<Vec<Arg>> {
    let mut p = Parser { s: inner, pos: 0 };
    let mut args = Vec::new();
    p.skip_ws();
    if p.peek().is_none() {
        return Ok(args);
    }
    loop {
        args.push(p.arg()?);
        p.skip_ws();
        match p.bump() {
            Some(',') => continue,
            None => return Ok(args),
            Some(c) => return p.err(&format!("예상하지 못한 문자입니다: {c}")),
        }
    }
}

/// Parses `B4`, `$B$4` into (row, column), both 1-based.
pub fn parse_a1(s: &str) -> Option<(i32, i32)> {
    // Excel permits an optional absolute marker before the column and/or row:
    // A1, $A1, A$1 and $A$1. Reject misplaced or repeated markers.
    let s = s.strip_prefix('$').unwrap_or(s);
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    let letters = letters.strip_suffix('$').unwrap_or(letters);
    if letters.is_empty()
        || letters.len() > 3
        || !letters.chars().all(|c| c.is_ascii_alphabetic())
        || digits.is_empty()
        || !digits.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let row: i32 = digits.parse().ok()?;
    let mut column = 0i32;
    for c in letters.to_ascii_uppercase().chars() {
        column = column * 26 + (c as i32 - 'A' as i32 + 1);
    }
    (row >= 1 && row <= 1_048_576 && column >= 1 && column <= 16_384)
        .then_some((row, column))
}

// ---------------------------------------------------------------- evaluation

/// Resolves cell references to their current values in the calculation engine.
pub trait CellResolver {
    fn cell_value(&self, cell: &CellRef) -> Scalar;
    /// Evaluates an Excel expression that reads no data sheet in the context
    /// of the formula's cell. `None` when there is no engine or it does not parse.
    fn evaluate(&self, _expression: &str) -> Option<Scalar> {
        None
    }
    /// The workbook's 1904 date system (파일 → 옵션 → 1904 날짜 체계).
    fn date1904(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Resolved {
    Value(Scalar),
    Column(ColumnInfo, String), // column + canonical table
}

fn resolve_arg(arg: &Arg, store: &mut DataStore, cells: &dyn CellResolver) -> Result<Resolved> {
    if arg.0.len() == 1 {
        if let Term::Column { table, column } = &arg.0[0] {
            let canonical = store
                .canonical_table(table)
                .ok_or_else(|| CellxError::UnknownTable(table.clone()))?;
            let col = store.column(&canonical, column)?;
            return Ok(Resolved::Column(col, canonical));
        }
    }
    let mut values = Vec::new();
    for t in &arg.0 {
        values.push(match t {
            Term::Str(s) => Scalar::Text(s.clone()),
            Term::Num(n) => Scalar::Number(*n),
            Term::Bool(b) => Scalar::Bool(*b),
            Term::Cell(c) => cells.cell_value(c),
            Term::Column { table, column } => {
                return Err(CellxError::Bridge(format!(
                    "{table}[{column}]는 & 연결에 쓸 수 없습니다"
                )))
            }
            Term::Function { name, args } => evaluate_scalar_function(name, args, store, cells)?,
            Term::Calc(_) => {
                return Err(CellxError::Bridge(
                    "표 열에 연산을 씌운 식은 SUMPRODUCT와 SUM에서만 쓸 수 있습니다".into(),
                ))
            }
            Term::Expr { text, parsed } => match cells.evaluate(text) {
                Some(v) => v,
                None => match parsed {
                    Some(arg) => match resolve_arg(arg, store, cells)? {
                        Resolved::Value(v) => v,
                        Resolved::Column(..) => {
                            return Err(CellxError::Bridge(format!("{text}는 값이어야 합니다")))
                        }
                    },
                    None => {
                        return Err(CellxError::Bridge(format!(
                            "인수를 계산하지 못했습니다: {text}"
                        )))
                    }
                },
            },
        });
    }
    if values.len() == 1 {
        return Ok(Resolved::Value(values.remove(0)));
    }
    if let Some(e) = values.iter().find(|v| matches!(v, Scalar::Error(_))) {
        return Ok(Resolved::Value(e.clone()));
    }
    Ok(Resolved::Value(Scalar::Text(
        values.iter().map(|v| v.as_criterion_text()).collect::<String>(),
    )))
}

/// Evaluates scalar text functions used as criteria in data-sheet formulas.
/// Range-valued functions remain the responsibility of the spreadsheet calculation engine.
fn evaluate_scalar_function(
    name: &str,
    args: &[Arg],
    store: &mut DataStore,
    cells: &dyn CellResolver,
) -> Result<Scalar> {
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        match resolve_arg(arg, store, cells)? {
            Resolved::Value(value) => values.push(value),
            Resolved::Column(..) => return Err(CellxError::Bridge(format!("{name} 인수에 표 열을 직접 사용할 수 없습니다"))),
        }
    }
    let text = |index: usize| -> Result<String> {
        values.get(index).map(Scalar::as_criterion_text)
            .ok_or_else(|| CellxError::Bridge(format!("{name} 인수 개수가 맞지 않습니다")))
    };
    let exact = |count: usize| -> Result<()> {
        if values.len() == count { Ok(()) }
        else { Err(CellxError::Bridge(format!("{name} 인수 개수가 맞지 않습니다"))) }
    };
    match name {
        "UPPER" => { exact(1)?; Ok(Scalar::Text(text(0)?.to_uppercase())) }
        "LOWER" => { exact(1)?; Ok(Scalar::Text(text(0)?.to_lowercase())) }
        "TRIM" => { exact(1)?; Ok(Scalar::Text(text(0)?.split_whitespace().collect::<Vec<_>>().join(" "))) }
        "LEN" => { exact(1)?; Ok(Scalar::Number(text(0)?.encode_utf16().count() as f64)) }
        "LEFT" | "RIGHT" => {
            if !(1..=2).contains(&values.len()) { return Err(CellxError::Bridge(format!("{name} 인수 개수가 맞지 않습니다"))); }
            let value = text(0)?;
            let count = if values.len() == 2 {
                match &values[1] {
                    Scalar::Number(n) if *n >= 0.0 && n.fract() == 0.0 => *n as usize,
                    _ => return Err(CellxError::Bridge(format!("{name}의 두 번째 인수는 0 이상의 정수여야 합니다"))),
                }
            } else { 1 };
            let chars: Vec<char> = value.chars().collect();
            let count = count.min(chars.len());
            let result = if name == "LEFT" { chars[..count].iter().collect() } else { chars[chars.len()-count..].iter().collect() };
            Ok(Scalar::Text(result))
        }
        "CONCAT" | "CONCATENATE" => Ok(Scalar::Text(values.iter().map(Scalar::as_criterion_text).collect())),
        _ => Err(CellxError::Bridge(format!("{name}는 데이터 시트 함수의 스칼라 인수에서 아직 지원하지 않습니다"))),
    }
}

/// The SQL a bridge call will run, plus its parameters. Also used as the cache key.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledCall {
    pub sql: String,
    pub params: Vec<Value>,
    pub tables: Vec<String>,
    pub kind: CallKind,
    /// Value returned when the query yields NULL / no row.
    pub if_empty: Scalar,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallKind {
    Scalar,
    Table,
    /// One row of (value, error code): column expressions (`SUMPRODUCT`).
    Checked,
    /// The groups of `GROUPBY` and `PIVOTBY`.
    Grouped(Box<groupby::Plan>),
}

impl CompiledCall {
    pub fn cache_key(&self) -> String {
        let key = format!("{}\u{1f}{:?}", self.sql, self.params);
        match &self.kind {
            // The same query can be laid out in different ways.
            CallKind::Grouped(plan) => format!("{key}\u{1f}{plan:?}"),
            _ => key,
        }
    }
}

fn expect_column(r: Resolved, function: &str, index: usize) -> Result<(ColumnInfo, String)> {
    match r {
        Resolved::Column(c, t) => Ok((c, t)),
        Resolved::Value(_) => Err(CellxError::Bridge(format!(
            "{function}의 {}번째 인수는 표[열] 형식이어야 합니다",
            index + 1
        ))),
    }
}

fn expect_value(r: Resolved, function: &str, index: usize) -> Result<Scalar> {
    match r {
        Resolved::Value(v) => Ok(v),
        Resolved::Column(..) => Err(CellxError::Bridge(format!(
            "{function}의 {}번째 인수는 값이어야 합니다",
            index + 1
        ))),
    }
}

/// Joins related data sheets for a call whose ranges lie in several of them
/// (the data model's relationships, `docs/design/data-model.md` 6.4).
pub trait JoinPlanner {
    /// Whether `table` can be reached from `base` along relationships (many →
    /// one), whether or not the relationships on the way can be used now.
    fn reaches(&self, base: &str, table: &str) -> bool;
    /// The joins from `base` to each of `tables`; fails with the reason when a
    /// table cannot be reached or a relationship on the way cannot be used.
    fn plan(&mut self, store: &mut DataStore, base: &str, tables: &[&str]) -> Result<JoinPlan>;
}

/// No relationships: every range of a call must be in the same data sheet.
pub struct NoJoins;

impl JoinPlanner for NoJoins {
    fn reaches(&self, _base: &str, _table: &str) -> bool {
        false
    }

    fn plan(&mut self, _store: &mut DataStore, base: &str, tables: &[&str]) -> Result<JoinPlan> {
        Err(CellxError::Bridge(format!(
            "범위는 모두 같은 데이터 시트에 있어야 합니다 ({base}, {})",
            tables.join(", ")
        )))
    }
}

/// Compiles a bridge call to SQL, resolving cell references through `cells`.
/// All ranges must be in one data sheet ([`compile_with_model`] joins related ones).
pub fn compile(call: &BridgeCall, store: &mut DataStore, cells: &dyn CellResolver) -> Result<CompiledCall> {
    compile_with_model(call, store, cells, &mut NoJoins)
}

/// Compiles a bridge call to SQL. When the ranges lie in several data sheets,
/// the table of the value range (`SUMIFS`' first argument) is the base and the
/// other tables are `LEFT JOIN`ed to it along the relationships; without a
/// value range (`COUNTIFS`) the base is the first table that reaches all others.
pub fn compile_with_model(
    call: &BridgeCall,
    store: &mut DataStore,
    cells: &dyn CellResolver,
    joins: &mut dyn JoinPlanner,
) -> Result<CompiledCall> {
    let f = call.function.as_str();
    if f == "DQUERY" {
        if call.args.len() != 1 {
            return Err(CellxError::Bridge("DQUERY는 SQL 문자열 하나를 받습니다".into()));
        }
        let sql = match resolve_arg(&call.args[0], store, cells)? {
            Resolved::Value(Scalar::Text(s)) => s,
            _ => return Err(CellxError::Bridge("DQUERY의 인수는 SQL 문자열이어야 합니다".into())),
        };
        store.validate_user_select(&sql)?;
        let tables = store.table_names()?;
        return Ok(CompiledCall {
            sql: format!("SELECT * FROM (\n{}\n) AS _q", crate::sql_guard::trim_statement(&sql)?),
            params: vec![],
            tables,
            kind: CallKind::Table,
            if_empty: Scalar::Error("#CALC!".into()),
        });
    }

    if groupby::FUNCTIONS.contains(&f) {
        return groupby::compile(call, store, cells);
    }

    let has_calc = call.args.iter().any(|a| a.0.iter().any(|t| matches!(t, Term::Calc(_))));
    if f == "SUMPRODUCT" || (f == "SUM" && has_calc) {
        let mut inputs = Vec::with_capacity(call.args.len());
        for a in &call.args {
            inputs.push(match a.0.as_slice() {
                [Term::Calc(e)] => colexpr::Input::Expr((**e).clone()),
                [Term::Column { table, column }] => {
                    colexpr::Input::Expr(colexpr::ColExpr::Column { table: table.clone(), column: column.clone() })
                }
                _ => match resolve_arg(a, store, cells)? {
                    Resolved::Value(_) => colexpr::Input::Scalar,
                    Resolved::Column(..) => unreachable!("a lone column is handled above"),
                },
            });
        }
        return colexpr::compile_sum(f, inputs, store, cells);
    }

    // `COUNTA(UNIQUE(table[column]))` / `ROWS(UNIQUE(…))`: the distinct values.
    if let [Arg(terms)] = call.args.as_slice() {
        if let [Term::Function { name, args }] = terms.as_slice() {
            if (f == "COUNTA" || f == "ROWS") && plain_name(name) == "UNIQUE" {
                let [column] = args.as_slice() else {
                    return Err(CellxError::Bridge("UNIQUE는 표[열] 하나만 받습니다".into()));
                };
                let (col, t) = expect_column(resolve_arg(column, store, cells)?, "UNIQUE", 0)?;
                return Ok(distinct_count(&col, t));
            }
        }
    }

    if has_calc && STATISTICS.contains(&f) {
        if call.args.len() != 1 + usize::from(takes_k(f)) {
            return Err(CellxError::Bridge(format!("{f}의 인수 개수가 맞지 않습니다")));
        }
        let [Term::Calc(e)] = call.args[0].0.as_slice() else {
            return Err(CellxError::Bridge(format!("{f}의 첫 번째 인수는 표 열이어야 합니다")));
        };
        let mut k = None;
        if let Some(a) = call.args.get(1) {
            match quantile_k(f, expect_value(resolve_arg(a, store, cells)?, f, 1)?) {
                Ok(v) => k = Some(v),
                Err(error) => return Ok(constant(error)),
            }
        }
        return colexpr::compile_statistic(f, e, k, store, cells);
    }

    let mut resolved = Vec::with_capacity(call.args.len());
    for a in &call.args {
        resolved.push(resolve_arg(a, store, cells)?);
    }
    let arity = |min: usize, max: usize| -> Result<()> {
        if resolved.len() < min || resolved.len() > max {
            Err(CellxError::Bridge(format!("{f}의 인수 개수가 맞지 않습니다")))
        } else {
            Ok(())
        }
    };

    if f == "XLOOKUP" {
        // XLOOKUP finds a row of one data sheet; relationships do not apply.
        arity(3, 4)?;
        let key = expect_value(resolved.remove(0), f, 0)?;
        let (key_col, t) = expect_column(resolved.remove(0), f, 1)?;
        let (ret_col, t2) = expect_column(resolved.remove(0), f, 2)?;
        if t != t2 {
            return Err(CellxError::Bridge(format!(
                "{f}의 범위는 모두 같은 데이터 시트에 있어야 합니다 ({t}, {t2})"
            )));
        }
        let not_found = if resolved.is_empty() {
            Scalar::Error("#N/A".into())
        } else {
            expect_value(resolved.remove(0), f, 3)?
        };
        // XLOOKUP matches exactly: no wildcards, no operators.
        let exact = match &key {
            Scalar::Text(s) => Scalar::Text(format!("={}", s.replace('~', "~~").replace('*', "~*").replace('?', "~?"))),
            other => other.clone(),
        };
        let (w, params) = criterion_sql(&key_col, &exact);
        let sql = format!(
            "SELECT {c} FROM {tbl} WHERE {w} ORDER BY _rid LIMIT 1",
            c = quote_ident(&ret_col.name),
            tbl = quote_ident(&t),
        );
        return Ok(CompiledCall { sql, params, tables: vec![t], kind: CallKind::Scalar, if_empty: not_found });
    }

    // The columns the call uses (with their tables), its criteria and the
    // column it aggregates, as indexes into `used`.
    let mut used: Vec<(ColumnInfo, String)> = Vec::new();
    let mut criteria: Vec<(usize, Scalar)> = Vec::new();
    let mut target: Option<usize> = None;
    let mut k = None;
    match f {
        _ if f == "SUM" || f == "COUNTA" || STATISTICS.contains(&f) => {
            let count = 1 + usize::from(takes_k(f));
            arity(count, count)?;
            used.push(expect_column(resolved.remove(0), f, 0)?);
            target = Some(0);
            if !resolved.is_empty() {
                match quantile_k(f, expect_value(resolved.remove(0), f, 1)?) {
                    Ok(v) => k = Some(v),
                    Err(error) => return Ok(constant(error)),
                }
            }
        }
        "COUNTIF" | "SUMIF" | "AVERAGEIF" => {
            arity(2, if f == "COUNTIF" { 2 } else { 3 })?;
            used.push(expect_column(resolved.remove(0), f, 0)?);
            criteria.push((0, expect_value(resolved.remove(0), f, 1)?));
            if !resolved.is_empty() {
                used.push(expect_column(resolved.remove(0), f, 2)?);
                target = Some(1);
            } else if f != "COUNTIF" {
                target = Some(0);
            }
        }
        "COUNTIFS" | "SUMIFS" | "AVERAGEIFS" | "MINIFS" | "MAXIFS" => {
            let has_target = f != "COUNTIFS";
            let min = if has_target { 3 } else { 2 };
            if resolved.len() < min || (resolved.len() - usize::from(has_target)) % 2 != 0 {
                return Err(CellxError::Bridge(format!("{f}의 인수 개수가 맞지 않습니다")));
            }
            if has_target {
                used.push(expect_column(resolved.remove(0), f, 0)?);
                target = Some(0);
            }
            let offset = usize::from(has_target);
            let mut i = 0;
            while !resolved.is_empty() {
                used.push(expect_column(resolved.remove(0), f, offset + i)?);
                let crit = expect_value(resolved.remove(0), f, offset + i + 1)?;
                if let Scalar::Error(e) = &crit {
                    return Ok(constant(Scalar::Error(e.clone())));
                }
                criteria.push((used.len() - 1, crit));
                i += 2;
            }
        }
        other => return Err(CellxError::Bridge(format!("{other}는 데이터 시트에서 지원하지 않습니다"))),
    }

    // The tables in order of first use.
    let mut tables: Vec<String> = Vec::new();
    for (_, t) in &used {
        if !tables.contains(t) {
            tables.push(t.clone());
        }
    }
    let (from, tables, used) = if tables.len() == 1 {
        (quote_ident(&tables[0]), tables, used.into_iter().map(|(c, _)| c).collect::<Vec<_>>())
    } else {
        let base = match target {
            Some(i) => used[i].1.clone(),
            None => tables
                .iter()
                .find(|b| tables.iter().all(|t| t == *b || joins.reaches(b, t)))
                .unwrap_or(&tables[0])
                .clone(),
        };
        let others: Vec<&str> = tables.iter().filter(|t| **t != base).map(String::as_str).collect();
        let plan = joins.plan(store, &base, &others).map_err(|e| match e {
            CellxError::Bridge(m) => CellxError::Bridge(format!("{f}: {m}")),
            other => other,
        })?;
        // Each column used becomes `_c{n}` of a joined subquery, so the
        // criteria SQL (which names bare columns) works unchanged.
        let mut select: Vec<String> = Vec::new();
        let mut names: Vec<(String, String)> = Vec::new();
        let mut renamed = Vec::with_capacity(used.len());
        for (col, table) in used {
            let n = match names.iter().position(|(t, c)| *t == table && *c == col.name) {
                Some(n) => n,
                None => {
                    let sql = plan
                        .column_sql(&table, &col.name)
                        .ok_or_else(|| CellxError::Bridge(format!("{f}: '{table}' 표를 조인하지 못했습니다")))?;
                    select.push(format!("{sql} AS {}", quote_ident(&format!("_c{}", names.len()))));
                    names.push((table, col.name.clone()));
                    names.len() - 1
                }
            };
            renamed.push(ColumnInfo { name: format!("_c{n}"), ..col });
        }
        (format!("(SELECT {} FROM {}) AS _m", select.join(", "), plan.from_sql()), plan.tables, renamed)
    };

    let mut where_parts: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    for (i, crit) in &criteria {
        let (sql, mut p) = criterion_sql(&used[*i], crit);
        where_parts.push(sql);
        params.append(&mut p);
    }
    let num = target.map(|i| numeric_expr(&used[i])).unwrap_or_default();
    let (select, if_empty) = match f {
        "SUM" | "SUMIF" | "SUMIFS" => (format!("SUM({num})"), Scalar::Number(0.0)),
        "COUNTA" => {
            let c = quote_ident(&used[0].name);
            (
                format!("COUNT(CASE WHEN {c} IS NOT NULL AND CAST({c} AS VARCHAR) <> '' THEN 1 END)"),
                Scalar::Number(0.0),
            )
        }
        "AVERAGEIF" | "AVERAGEIFS" => statistic_sql("AVERAGE", &num, None),
        "MINIFS" => statistic_sql("MIN", &num, None),
        "MAXIFS" => statistic_sql("MAX", &num, None),
        _ if STATISTICS.contains(&f) => statistic_sql(f, &num, k),
        _ => ("COUNT(*)".to_string(), Scalar::Number(0.0)),
    };
    let where_clause = if where_parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", where_parts.join(" AND "))
    };
    Ok(CompiledCall {
        sql: format!("SELECT {select} FROM {from}{where_clause}"),
        params,
        tables,
        kind: CallKind::Scalar,
        if_empty,
    })
}

/// The number of different values of a column, as `UNIQUE` returns them: text
/// regardless of case, and all blanks as one value.
fn distinct_count(col: &ColumnInfo, table: String) -> CompiledCall {
    let c = quote_ident(&col.name);
    let blank = format!("({c} IS NULL OR CAST({c} AS VARCHAR) = '')");
    let sql = format!(
        "SELECT COUNT(DISTINCT CASE WHEN NOT {blank} THEN lower(CAST({c} AS VARCHAR)) END) \
         + COALESCE(MAX(CASE WHEN {blank} THEN 1 ELSE 0 END), 0) FROM {}",
        quote_ident(&table)
    );
    CompiledCall {
        sql,
        params: vec![],
        tables: vec![table],
        kind: CallKind::Scalar,
        if_empty: Scalar::Number(0.0),
    }
}

fn constant(v: Scalar) -> CompiledCall {
    CompiledCall {
        sql: String::new(),
        params: vec![],
        tables: vec![],
        kind: CallKind::Scalar,
        if_empty: v,
    }
}

/// Runs a compiled call.
pub fn execute(compiled: &CompiledCall, store: &DataStore) -> Result<BridgeValue> {
    if compiled.sql.is_empty() {
        return Ok(BridgeValue::Scalar(compiled.if_empty.clone()));
    }
    match &compiled.kind {
        CallKind::Grouped(plan) => groupby::execute(plan, compiled, store),
        CallKind::Scalar => {
            let v = store.scalar(&compiled.sql, &compiled.params)?;
            Ok(BridgeValue::Scalar(if v == Scalar::Empty {
                compiled.if_empty.clone()
            } else {
                v
            }))
        }
        CallKind::Checked => {
            let (_, rows, _) = store.rows_with_limits(&compiled.sql, &compiled.params, 1, 2)?;
            let row = rows.into_iter().next().unwrap_or_default();
            Ok(BridgeValue::Scalar(colexpr::checked_result(&row, &compiled.if_empty)))
        }
        CallKind::Table => {
            let (names, rows, truncated) = store.rows_with_limits(
                &compiled.sql,
                &compiled.params,
                DQUERY_MAX_ROWS,
                DQUERY_MAX_CELLS,
            )?;
            if truncated {
                return Err(CellxError::Bridge(format!(
                    "DQUERY 결과가 행 제한({DQUERY_MAX_ROWS}) 또는 셀 제한({DQUERY_MAX_CELLS})을 넘습니다. 집계하거나 LIMIT를 지정하세요"
                )));
            }
            let mut out = vec![names.into_iter().map(Scalar::Text).collect::<Vec<_>>()];
            out.extend(rows);
            Ok(BridgeValue::Array(out))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoCells;
    impl CellResolver for NoCells {
        fn cell_value(&self, c: &CellRef) -> Scalar {
            if c.row == 1 && c.column == 2 {
                Scalar::Text("서울".into())
            } else if c.row == 2 && c.column == 2 {
                Scalar::Number(46023.0) // 2026-01-01
            } else {
                Scalar::Empty
            }
        }
    }

    fn store() -> DataStore {
        let mut s = DataStore::open_in_memory().unwrap();
        s.create_table_from_sql(
            "sales",
            "SELECT * FROM (VALUES
                (1, '서울', 100.0::DOUBLE, DATE '2025-12-31', '정상'),
                (2, '부산', 250.0, DATE '2026-02-01', '취소'),
                (3, '서울', 300.0, DATE '2026-03-10', '정상'),
                (4, '대구', NULL,  DATE '2026-03-11', '정상'),
                (5, '서울특별시', 50.0, DATE '2026-04-01', NULL)
             ) AS t(order_id, region, amount, order_date, status)",
        )
        .unwrap();
        s
    }

    fn run(formula: &str) -> BridgeValue {
        let mut s = store();
        let calls = find_calls(formula, &|n| n.eq_ignore_ascii_case("sales"));
        assert_eq!(calls.len(), 1, "{formula}");
        let call = calls.into_iter().next().unwrap().unwrap();
        let compiled = compile(&call, &mut s, &NoCells).unwrap();
        execute(&compiled, &s).unwrap()
    }

    fn num(v: BridgeValue) -> f64 {
        match v {
            BridgeValue::Scalar(Scalar::Number(n)) => n,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn finds_calls_inside_regular_formulas() {
        let f = "=ROUND(SUMIFS(sales[amount], sales[region], \"서울\"), 0) + SUM(A1:A3)";
        let calls = find_calls(f, &|n| n == "sales");
        assert_eq!(calls.len(), 1);
        let c = calls[0].as_ref().unwrap();
        assert_eq!(&f[c.span.0..c.span.1], "SUMIFS(sales[amount], sales[region], \"서울\")");
        // SUM(A1:A3) is a normal range and stays with the calculation engine.
        assert!(find_calls("=SUM(A1:A3)", &|n| n == "sales").is_empty());
    }

    #[test]
    fn nested_bridge_calls_are_returned_innermost_first() {
        let formula = "=SUMIFS(sales[amount], sales[region], XLOOKUP(3, sales[order_id], sales[region]))";
        let calls = find_calls(formula, &|name| name.eq_ignore_ascii_case("sales"));
        assert_eq!(calls.len(), 1);
        let call = calls[0].as_ref().unwrap();
        assert_eq!(call.function, "XLOOKUP");
        assert!(formula[call.span.0..call.span.1].starts_with("XLOOKUP("));
    }

    #[test]
    fn ordinary_nested_excel_function_does_not_hide_outer_bridge() {
        let formula = "=SUMIFS(sales[amount], sales[region], UPPER(\"서울\"))";
        let calls = find_calls(formula, &|name| name.eq_ignore_ascii_case("sales"));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].as_ref().unwrap().function, "SUMIFS");
    }

    #[test]
    fn escaped_quotes_do_not_create_false_table_references() {
        let formula = r#"=SUM("say ""sales[amount]""")"#;
        assert!(
            find_calls(formula, &|name| name.eq_ignore_ascii_case("sales")).is_empty(),
            "table-like text inside an escaped string must remain a string"
        );
    }

    #[test]
    fn escaped_quotes_do_not_hide_real_table_references() {
        let formula = r#"=SUMIFS("say ""sales[x]""", sales[amount], sales[region])"#;
        let calls = find_calls(formula, &|name| name.eq_ignore_ascii_case("sales"));
        assert_eq!(calls.len(), 1);
        assert_eq!(
            &formula[calls[0].as_ref().unwrap().span.0..calls[0].as_ref().unwrap().span.1],
            r#"SUMIFS("say ""sales[x]""", sales[amount], sales[region])"#
        );
    }

    #[test]
    fn aggregates() {
        assert_eq!(num(run("=SUM(sales[amount])")), 700.0);
        assert_eq!(num(run("=COUNT(sales[amount])")), 4.0);
        assert_eq!(num(run("=COUNTA(sales[status])")), 4.0);
        assert_eq!(num(run("=AVERAGE(sales[amount])")), 175.0);
        assert_eq!(num(run("=MAX(sales[amount])")), 300.0);
    }

    #[test]
    fn criteria_functions() {
        assert_eq!(num(run("=SUMIFS(sales[amount], sales[region], B1)")), 400.0);
        assert_eq!(num(run("=SUMIFS(sales[amount], sales[region], UPPER(\"서울\"))")), 400.0);
        assert_eq!(num(run("=SUMIFS(sales[amount], sales[region], LOWER(\"서울\"))")), 400.0);
        assert_eq!(num(run("=SUMIFS(sales[amount], sales[region], \"서울*\")")), 450.0);
        assert_eq!(num(run("=COUNTIFS(sales[status], \"<>취소\")")), 4.0);
        assert_eq!(num(run("=SUMIFS(sales[amount], sales[order_date], \">=\"&B2)")), 600.0);
        assert_eq!(num(run("=COUNTIF(sales[amount], \">=250\")")), 2.0);
        assert_eq!(num(run("=SUMIF(sales[region], \"부산\", sales[amount])")), 250.0);
        assert_eq!(num(run("=MINIFS(sales[amount], sales[region], \"서울\")")), 100.0);
        assert_eq!(
            run("=AVERAGEIFS(sales[amount], sales[region], \"제주\")"),
            BridgeValue::Scalar(Scalar::Error("#DIV/0!".into()))
        );
    }

    #[test]
    fn arguments_beyond_the_bridge_syntax_become_engine_expressions() {
        let is_sales = |n: &str| n.eq_ignore_ascii_case("sales");
        let formula = "=SUMIFS(sales[amount], sales[order_date], \">=\"&DATE(2026,1,1), sales[amount], B1-30, sales[region], 'Q1, Q2'!A1)";
        let call = find_calls(formula, &is_sales).remove(0).unwrap();
        assert_eq!(call.args.len(), 7);
        assert_eq!(call.args[0].0, vec![Term::Column { table: "sales".into(), column: "amount".into() }]);
        let expr = |a: &Arg| match &a.0[..] {
            [Term::Expr { text, .. }] => text.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(expr(&call.args[2]), "\">=\"&DATE(2026,1,1)");
        assert_eq!(expr(&call.args[4]), "B1-30");
        // The bridge's own syntax stays as it was; a quoted sheet name keeps its comma.
        assert!(matches!(&call.args[6].0[..], [Term::Cell(CellRef { sheet: Some(s), .. })] if s == "Q1, Q2"));
        // An expression over a data-sheet column is a column expression
        // (SUMPRODUCT and SUM); functions it does not know are refused.
        let call = find_calls("=SUM(sales[amount]*2)", &is_sales).remove(0).unwrap();
        assert!(matches!(&call.args[0].0[..], [Term::Calc(_)]));
        assert_eq!(num(run("=SUM(sales[amount]*2)")), 1400.0);
        assert!(run_orders("=SUM(BESSELJ(orders[qty],1))").is_err());
    }

    #[test]
    fn expressions_use_the_engine_and_fall_back_to_the_bridge_functions() {
        struct Engine;
        impl CellResolver for Engine {
            fn cell_value(&self, _c: &CellRef) -> Scalar {
                Scalar::Empty
            }
            fn evaluate(&self, expression: &str) -> Option<Scalar> {
                (expression == "\">=\"&DATE(2026,3,1)").then(|| Scalar::Text(">=46082".into()))
            }
        }
        let mut s = store();
        let is_sales = |n: &str| n.eq_ignore_ascii_case("sales");
        let call = find_calls("=SUMIFS(sales[amount], sales[order_date], \">=\"&DATE(2026,3,1))", &is_sales)
            .remove(0)
            .unwrap();
        let compiled = compile(&call, &mut s, &Engine).unwrap();
        assert_eq!(num(execute(&compiled, &s).unwrap()), 350.0);
        // Without an engine an expression the bridge cannot read is an error with the reason.
        let err = compile(&call, &mut s, &NoCells).unwrap_err().to_string();
        assert!(err.contains("DATE"), "{err}");
    }

    fn orders() -> DataStore {
        let mut s = store();
        s.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES
                (1, '서울', 2, 10.0::DOUBLE, TRUE, '3'),
                (2, '부산', 3, 20.0, FALSE, 'x'),
                (3, '서울', NULL, 30.0, NULL, NULL),
                (4, 'daegu', 4, 5.0, TRUE, '')
             ) AS t(id, region, qty, price, flag, note)",
        )
        .unwrap();
        s
    }

    fn run_orders(formula: &str) -> Result<BridgeValue> {
        let mut s = orders();
        let mut calls = find_calls(formula, &|n| ["orders", "sales"].iter().any(|t| n.eq_ignore_ascii_case(t)));
        assert_eq!(calls.len(), 1, "{formula}");
        let call = calls.remove(0)?;
        let compiled = compile(&call, &mut s, &NoCells)?;
        execute(&compiled, &s)
    }

    #[test]
    fn arithmetic_text_and_bare_sumproduct_ranges_are_distinct() {
        let mut db = store();
        db.create_table_from_sql("orders", "SELECT * FROM (VALUES ('1,000'), ('50%'), ('$5'), ('2026-01-05')) t(txt)").unwrap();
        for (formula, expected) in [("=SUMPRODUCT(orders[txt]*1)", 47032.5), ("=SUMPRODUCT(orders[txt])", 0.0)] {
            let call = find_calls(formula, &|n| n.eq_ignore_ascii_case("orders")).remove(0).unwrap();
            let compiled = compile(&call, &mut db, &NoCells).unwrap();
            assert_eq!(execute(&compiled, &db).unwrap(), BridgeValue::Scalar(Scalar::Number(expected)));
        }
    }

    #[test]
    fn sumproduct_and_column_expressions() {
        let cases: &[(&str, Scalar)] = &[
            // The backlog's three formulas.
            ("=SUMPRODUCT(orders[qty],orders[price])", Scalar::Number(100.0)),
            ("=SUMPRODUCT((orders[region]=\"서울\")*orders[price])", Scalar::Number(40.0)),
            ("=SUM(orders[qty]*orders[price])", Scalar::Number(100.0)),
            ("=SUMPRODUCT(orders[qty])", Scalar::Number(9.0)),
            // TRUE/FALSE count as 0 until multiplied or negated.
            ("=SUMPRODUCT(orders[region]=\"서울\")", Scalar::Number(0.0)),
            ("=SUM(orders[region]=\"서울\")", Scalar::Number(0.0)),
            ("=SUMPRODUCT(--(orders[region]=\"서울\"))", Scalar::Number(2.0)),
            ("=SUMPRODUCT((orders[region]=B1)*(orders[qty]>=2))", Scalar::Number(1.0)),
            // Text, logical values and blanks in a range are 0.
            ("=SUMPRODUCT(orders[region])", Scalar::Number(0.0)),
            ("=SUMPRODUCT(orders[note],orders[qty])", Scalar::Number(0.0)),
            ("=SUMPRODUCT(orders[flag],orders[price])", Scalar::Number(0.0)),
            // In arithmetic TRUE is 1, a blank 0 and a numeric text a number.
            ("=SUMPRODUCT(orders[flag]*orders[price])", Scalar::Number(15.0)),
            ("=SUMPRODUCT((orders[id]=1)*orders[note])", Scalar::Number(f64::NAN)),
            ("=SUMPRODUCT(-orders[qty], orders[price]+1)", Scalar::Number(-(2.0 * 11.0 + 3.0 * 21.0 + 4.0 * 6.0))),
            ("=SUMPRODUCT(orders[price]/2-orders[qty])", Scalar::Number(32.5 - 9.0)),
            // Comparisons: blanks take the other side's type, text is
            // case-insensitive, and text is greater than any number.
            ("=SUMPRODUCT(--(orders[qty]=0))", Scalar::Number(1.0)),
            ("=SUMPRODUCT(--(orders[note]=\"\"))", Scalar::Number(2.0)),
            ("=SUMPRODUCT(--(orders[region]=\"DAEGU\"))", Scalar::Number(1.0)),
            ("=SUMPRODUCT(--(orders[region]>100))", Scalar::Number(4.0)),
            ("=SUMPRODUCT(--(orders[flag]>orders[region]))", Scalar::Number(3.0)),
            // Errors in any row are the result.
            ("=SUMPRODUCT(orders[note]*1)", Scalar::Error("#VALUE!".into())),
            ("=SUMPRODUCT(orders[price]/(orders[qty]-2))", Scalar::Error("#DIV/0!".into())),
            ("=SUMPRODUCT(orders[price]/(orders[qty]-2), orders[note]*1)", Scalar::Error("#DIV/0!".into())),
            ("=SUMPRODUCT(orders[note]*1, orders[price]/(orders[qty]-2))", Scalar::Error("#VALUE!".into())),
            ("=SUMPRODUCT(orders[qty]+#N/A)", Scalar::Error("#N/A".into())),
            // A single value against the rows: the shapes differ.
            ("=SUMPRODUCT(orders[qty], 2)", Scalar::Error("#VALUE!".into())),
        ];
        for (formula, want) in cases {
            let got = run_orders(formula).unwrap_or_else(|e| panic!("{formula}: {e}"));
            let want = match want {
                // (id=1)*note: only row 1's "3" is read, but "x" in row 2 is
                // still #VALUE! (0 * #VALUE!).
                Scalar::Number(n) if n.is_nan() => Scalar::Error("#VALUE!".into()),
                w => w.clone(),
            };
            assert_eq!(got, BridgeValue::Scalar(want), "{formula}");
        }
    }

    #[test]
    fn column_expressions_need_one_data_sheet() {
        let e = run_orders("=SUMPRODUCT(orders[qty], sales[amount])").unwrap_err().to_string();
        assert!(e.contains("같은 데이터 시트"), "{e}");
        let e = run_orders("=SUMPRODUCT(orders[qty]*sales[amount])").unwrap_err().to_string();
        assert!(e.contains("같은 데이터 시트"), "{e}");
        // Criteria and lookup ranges take plain columns only.
        let e = run_orders("=SUMIF(orders[qty]*2, 1)").unwrap_err().to_string();
        assert!(e.contains("SUMPRODUCT"), "{e}");
        // Functions that do not work row by row, and AND/OR with the way to write them.
        assert!(run_orders("=SUMPRODUCT(RANK(orders[qty],orders[qty]))").is_err());
        let e = run_orders("=SUMPRODUCT(AND(orders[qty]>1,orders[price]>1)*1)").unwrap_err().to_string();
        assert!(e.contains("(조건1)*(조건2)"), "{e}");
        assert!(run_orders("=SUMPRODUCT(LEFT(orders[region],1,2)*1)").is_err());
        let e = run_orders("=SUMPRODUCT((TEXT(orders[id],\"mmm\")=\"Jan\")*1)").unwrap_err().to_string();
        assert!(e.contains("yyyy-mm"), "{e}");
        // Ranges of a regular sheet cannot be lined up with the rows.
        assert!(run_orders("=SUMPRODUCT(orders[qty]*A1:A4)").is_err());
    }

    #[test]
    fn column_expressions_compile_to_one_query() {
        let mut s = orders();
        let call = find_calls("=SUMPRODUCT((orders[region]=\"서울\")*orders[qty])", &|n| n == "orders")
            .remove(0)
            .unwrap();
        let c = compile(&call, &mut s, &NoCells).unwrap();
        assert_eq!(c.kind, CallKind::Checked);
        assert_eq!(c.tables, vec!["orders".to_string()]);
        assert!(c.sql.starts_with("SELECT SUM("), "{}", c.sql);
        assert_eq!(c.sql.matches("FROM").count(), 1, "{}", c.sql);
    }

    #[test]
    fn xlookup_exact_match() {
        assert_eq!(
            run("=XLOOKUP(3, sales[order_id], sales[region])"),
            BridgeValue::Scalar(Scalar::Text("서울".into()))
        );
        assert_eq!(
            run("=XLOOKUP(99, sales[order_id], sales[region])"),
            BridgeValue::Scalar(Scalar::Error("#N/A".into()))
        );
        assert_eq!(
            run("=XLOOKUP(\"서울*\", sales[region], sales[order_id], \"없음\")"),
            BridgeValue::Scalar(Scalar::Text("없음".into()))
        );
    }

    #[test]
    fn dquery_rejects_results_that_exceed_the_cell_budget() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "wide",
                "SELECT i AS c1, i AS c2, i AS c3, i AS c4, i AS c5, i AS c6, i AS c7, i AS c8, i AS c9, i AS c10 FROM range(10001) r(i)",
            )
            .unwrap();
        let call = find_calls("=DQUERY(\"SELECT * FROM wide\")", &|name| name == "wide")
            .remove(0)
            .unwrap();
        let compiled = compile(&call, &mut store, &NoCells).unwrap();
        let error = execute(&compiled, &store).unwrap_err();
        assert!(error.to_string().contains("셀 제한"));
    }

    #[test]
    fn dquery_spills_with_header() {
        let v = run("=DQUERY(\"SELECT region, SUM(amount) AS total FROM sales GROUP BY 1 ORDER BY 1\")");
        match &v {
            BridgeValue::Array(rows) => {
                assert_eq!(rows[0], vec![Scalar::Text("region".into()), Scalar::Text("total".into())]);
                assert_eq!(rows.len(), 5);
            }
            other => panic!("{other:?}"),
        }
        assert!(v.to_formula_literal().starts_with("{\"region\",\"total\";"));
    }

    #[test]
    fn mixed_tables_are_rejected() {
        let mut s = store();
        s.create_table_from_sql("other", "SELECT 1 AS x").unwrap();
        let call = find_calls("=SUMIFS(sales[amount], other[x], 1)", &|_| true)
            .remove(0)
            .unwrap();
        assert!(compile(&call, &mut s, &NoCells).is_err());
    }

    /// sales.region → regions.region (one side), for the joined SQL shape.
    struct SalesToRegions;
    impl JoinPlanner for SalesToRegions {
        fn reaches(&self, base: &str, table: &str) -> bool {
            base == "sales" && table == "regions"
        }
        fn plan(&mut self, _store: &mut DataStore, base: &str, tables: &[&str]) -> Result<JoinPlan> {
            if base != "sales" || tables != ["regions"] {
                return Err(CellxError::Bridge(format!("{base} → {tables:?}")));
            }
            Ok(JoinPlan {
                tables: vec!["sales".into(), "regions".into()],
                joins: vec![crate::model::JoinStep {
                    relationship: 1,
                    from: 0,
                    from_column: "region".into(),
                    to: 1,
                    to_column: "region".into(),
                }],
            })
        }
    }

    #[test]
    fn related_tables_are_joined_through_the_planner() {
        let mut s = store();
        s.create_table_from_sql(
            "regions",
            "SELECT * FROM (VALUES ('서울', '수도권'), ('부산', '영남')) AS t(region, area)",
        )
        .unwrap();
        let is_table = |n: &str| n == "sales" || n == "regions";
        let compile_run = |s: &mut DataStore, formula: &str| -> (CompiledCall, BridgeValue) {
            let call = find_calls(formula, &is_table).remove(0).unwrap();
            let compiled = compile_with_model(&call, s, &NoCells, &mut SalesToRegions).unwrap();
            let v = execute(&compiled, s).unwrap();
            (compiled, v)
        };
        let (c, v) = compile_run(&mut s, "=SUMIFS(sales[amount], regions[area], \"수도권\", sales[amount], \">100\")");
        assert_eq!(num(v), 300.0);
        assert_eq!(c.tables, vec!["sales", "regions"]);
        assert!(
            c.sql.contains(
                "FROM (SELECT t0.\"amount\" AS \"_c0\", t1.\"area\" AS \"_c1\" FROM \"sales\" AS t0 LEFT JOIN \"regions\" AS t1 ON t0.\"region\" = t1.\"region\") AS _m WHERE "
            ),
            "{}",
            c.sql
        );
        // The same column twice is selected once.
        assert_eq!(c.sql.matches("t0.\"amount\"").count(), 1, "{}", c.sql);
        // Unmatched rows (대구, 서울특별시) have an empty area.
        let (_, v) = compile_run(&mut s, "=COUNTIFS(regions[area], \"\", sales[order_id], \">0\")");
        assert_eq!(num(v), 2.0);
        // One table: the SQL is the same as without a model.
        let (c, _) = compile_run(&mut s, "=SUMIFS(sales[amount], sales[region], \"서울\")");
        assert!(c.sql.starts_with("SELECT SUM(") && c.sql.contains("FROM \"sales\" WHERE"), "{}", c.sql);
        // The planner's reason is reported with the function name.
        let call = find_calls("=SUMIFS(regions[area], sales[amount], 1)", &is_table).remove(0).unwrap();
        let e = compile_with_model(&call, &mut s, &NoCells, &mut SalesToRegions).unwrap_err().to_string();
        assert!(e.contains("SUMIFS: regions"), "{e}");
    }

    #[test]
    fn parses_only_valid_a1_absolute_reference_forms() {
        for address in ["A1", "$A1", "A$1", "$A$1", "XFD1048576"] {
            assert!(parse_a1(address).is_some(), "{address}");
        }
        for address in ["", "A0", "XFE1", "A1048577", "A$$1", "$$A1", "A$-1", "A1x", "1A"] {
            assert_eq!(parse_a1(address), None, "{address}");
        }
    }
}
