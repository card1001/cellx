//! Calculated fields of pivot tables (피벗 계산 필드): `이익 = 매출 - 비용`.
//!
//! As in Excel, a formula works on the sum of each field it names, once for
//! every cell and total of the pivot, not row by row. The formulas are the
//! part of Excel's that pivots commonly use: numbers, `+ - * / ^ %`,
//! comparisons, parentheses, the functions in [`FUNCTIONS`], fields by name
//! (`'단위 가격'` when the name is not a plain word) and other calculated
//! fields. A formula from an xlsx file may use more; it is kept as it is, and
//! only computing the pivot again asks for it to be readable.

use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotCalcField {
    pub name: String,
    /// Without the leading `=`, as `cacheField formula` has it.
    pub formula: String,
}

const MAX_FORMULA_CHARS: usize = 8192;
/// Limits that keep reading and evaluating a formula within the stack.
const MAX_TOKENS: usize = 1000;
const MAX_DEPTH: usize = 64;

/// Function names with their least and most numbers of arguments.
const FUNCTIONS: [(&str, usize, usize); 21] = [
    ("ABS", 1, 1),
    ("AND", 1, 255),
    ("AVERAGE", 1, 255),
    ("EXP", 1, 1),
    ("IF", 2, 3),
    ("IFERROR", 2, 2),
    ("INT", 1, 1),
    ("LN", 1, 1),
    ("LOG10", 1, 1),
    ("MAX", 1, 255),
    ("MIN", 1, 255),
    ("MOD", 2, 2),
    ("NOT", 1, 1),
    ("OR", 1, 255),
    ("POWER", 2, 2),
    ("ROUND", 2, 2),
    ("ROUNDDOWN", 2, 2),
    ("ROUNDUP", 2, 2),
    ("SIGN", 1, 1),
    ("SQRT", 1, 1),
    ("SUM", 1, 255),
];

type Value = Result<f64, &'static str>;

const DIV0: &str = "#DIV/0!";
const NUM: &str = "#NUM!";

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    /// A field, written bare or in quotes.
    Name(String),
    Function(String),
    Bool(bool),
    /// Text, which CellX does not compute with.
    Text,
    Op(&'static str),
}

fn lex(formula: &str) -> Result<Vec<(Token, Range<usize>)>, String> {
    if formula.chars().count() > MAX_FORMULA_CHARS {
        return Err("수식이 너무 깁니다".into());
    }
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = formula[at..].chars().next() {
        let rest = &formula[at..];
        let (token, len) = if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        } else if c.is_ascii_digit() || c == '.' {
            let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
            let mut len = digits(rest);
            if rest[len..].starts_with('.') {
                len += 1 + digits(&rest[len + 1..]);
            }
            if rest[len..].starts_with(['e', 'E']) {
                let sign = rest[len + 1..].starts_with(['+', '-']) as usize;
                let exponent = digits(&rest[len + 1 + sign..]);
                if exponent > 0 {
                    len += 1 + sign + exponent;
                }
            }
            let n = rest[..len].parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("숫자를 읽을 수 없습니다: {}", &rest[..len]))?;
            (Token::Number(n), len)
        } else if c == '\'' || c == '"' {
            // A doubled quote stands for one.
            let mut text = String::new();
            let mut chars = rest.char_indices().skip(1).peekable();
            let mut end = None;
            while let Some((i, x)) = chars.next() {
                if x != c {
                    text.push(x);
                } else if chars.next_if(|(_, y)| *y == c).is_some() {
                    text.push(c);
                } else {
                    end = Some(i + 1);
                    break;
                }
            }
            let end = end.ok_or("따옴표가 닫히지 않았습니다")?;
            (if c == '"' { Token::Text } else { Token::Name(text) }, end)
        } else if c.is_alphabetic() || c == '_' {
            let len = rest.find(|x: char| !(x.is_alphanumeric() || x == '_' || x == '.')).unwrap_or(rest.len());
            let word = &rest[..len];
            let token = if rest[len..].trim_start().starts_with('(') {
                Token::Function(word.to_uppercase())
            } else if word.eq_ignore_ascii_case("TRUE") || word.eq_ignore_ascii_case("FALSE") {
                Token::Bool(word.eq_ignore_ascii_case("TRUE"))
            } else {
                Token::Name(word.to_string())
            };
            (token, len)
        } else {
            let op = ["<=", ">=", "<>", "<", ">", "=", "+", "-", "*", "/", "^", "%", "&", "(", ")", ","]
                .into_iter()
                .find(|op| rest.starts_with(op))
                .ok_or_else(|| format!("수식에 쓸 수 없는 문자입니다: {c}"))?;
            (Token::Op(op), op.len())
        };
        out.push((token, at..at + len));
        at += len;
        if out.len() > MAX_TOKENS {
            return Err("수식이 너무 깁니다".into());
        }
    }
    Ok(out)
}

fn position<S: AsRef<str>>(names: &[S], name: &str) -> Option<usize> {
    let lower = name.trim().to_lowercase();
    names.iter().position(|n| n.as_ref().to_lowercase() == lower)
}

/// Whether a field name stands in a formula without quotes. More names are
/// quoted than Excel needs to, which it reads as well: anything that could be
/// a cell (`A1`, `R1C1`), a number, a function or a constant.
fn is_plain(name: &str) -> bool {
    name.starts_with(char::is_alphabetic)
        && name.chars().all(|c| c.is_alphabetic() || c == '_')
        && !["R", "C", "RC", "TRUE", "FALSE"].iter().chain(FUNCTIONS.iter().map(|(f, ..)| f)).any(|w| name.eq_ignore_ascii_case(w))
}

/// The formula with every field spelled as `names` spells it and quoted where
/// Excel may need it. An error when it names something else.
fn canonical(formula: &str, names: &[&str]) -> Result<String, String> {
    let formula = formula.trim();
    let formula = formula.strip_prefix('=').unwrap_or(formula).trim();
    let mut out = String::new();
    let mut done = 0;
    for (token, span) in lex(formula)? {
        let Token::Name(name) = token else { continue };
        let name = names[position(names, &name).ok_or_else(|| unknown_field(&name))?];
        out.push_str(&formula[done..span.start]);
        if is_plain(name) {
            out.push_str(name);
        } else {
            out.push_str(&format!("'{}'", name.replace('\'', "''")));
        }
        done = span.end;
    }
    out.push_str(&formula[done..]);
    Ok(out)
}

fn unknown_field(name: &str) -> String {
    format!("필드가 없습니다: {name} (공백이나 기호가 있는 이름은 작은따옴표로 묶으세요)")
}

#[derive(Clone, Debug)]
enum Expr {
    Number(f64),
    /// The sum of a source field, by its place in `Program::sums`.
    Sum(usize),
    /// Another calculated field, by its place in `Program::steps`.
    Step(usize),
    Negative(Box<Expr>),
    Percent(Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Call(&'static str, Vec<Expr>),
}

/// Calculated fields ready to evaluate from the sums of the fields they name.
#[derive(Default)]
pub(crate) struct Program {
    /// The source fields whose sums the formulas read.
    pub sums: Vec<String>,
    /// Formulas, each after those it uses.
    steps: Vec<Expr>,
    /// The step of each calculated field compiled so far.
    step_of: Vec<Option<usize>>,
}

struct Compiler<'a> {
    calculated: &'a [PivotCalcField],
    fields: &'a [String],
    program: Program,
    /// Calculated fields being compiled, to find circles.
    open: Vec<usize>,
    /// How deep the parentheses are nested, over all the fields being compiled.
    depth: usize,
}

impl Compiler<'_> {
    /// Compiles a calculated field after those it uses; gives its step.
    fn field(&mut self, k: usize) -> Result<usize, String> {
        if let Some(step) = self.program.step_of[k] {
            return Ok(step);
        }
        let def = &self.calculated[k];
        if self.open.contains(&k) {
            return Err(format!("계산 필드가 자기 자신을 참조합니다: {}", def.name));
        }
        self.open.push(k);
        let tokens: Vec<Token> = lex(&def.formula)?.into_iter().map(|(t, _)| t).collect();
        if tokens.is_empty() {
            return Err("수식이 비어 있습니다".into());
        }
        let mut parser = Parser { tokens: &tokens, at: 0, names: self };
        let expr = parser.comparison()?;
        if let Some(t) = parser.tokens.get(parser.at) {
            return Err(unexpected(Some(t)));
        }
        self.open.pop();
        self.program.steps.push(expr);
        let step = self.program.steps.len() - 1;
        self.program.step_of[k] = Some(step);
        Ok(step)
    }

    fn name(&mut self, name: &str) -> Result<Expr, String> {
        if let Some(k) = self.calculated.iter().position(|c| position(&[&c.name], name).is_some()) {
            return Ok(Expr::Step(self.field(k)?));
        }
        let field = &self.fields[position(self.fields, name).ok_or_else(|| unknown_field(name))?];
        let sums = &mut self.program.sums;
        Ok(Expr::Sum(sums.iter().position(|s| s == field).unwrap_or_else(|| {
            sums.push(field.clone());
            sums.len() - 1
        })))
    }
}

struct Parser<'t, 'c, 'd> {
    tokens: &'t [Token],
    at: usize,
    names: &'c mut Compiler<'d>,
}

fn unexpected(t: Option<&Token>) -> String {
    match t {
        None => "수식이 끝나지 않았습니다".into(),
        Some(Token::Number(n)) => format!("수식에서 {n}의 위치가 올바르지 않습니다"),
        Some(Token::Name(n) | Token::Function(n)) => {
            format!("수식에서 {n}의 위치가 올바르지 않습니다 (공백이나 기호가 있는 이름은 작은따옴표로 묶으세요)")
        }
        Some(Token::Bool(b)) => format!("수식에서 {}의 위치가 올바르지 않습니다", if *b { "TRUE" } else { "FALSE" }),
        Some(Token::Text) => "계산 필드 수식에는 텍스트를 쓸 수 없습니다".into(),
        Some(Token::Op(op)) => format!("수식에서 {op}의 위치가 올바르지 않습니다"),
    }
}

impl Parser<'_, '_, '_> {
    fn op(&mut self, ops: &[&'static str]) -> Option<&'static str> {
        match self.tokens.get(self.at) {
            Some(Token::Op(op)) if ops.contains(op) => {
                self.at += 1;
                Some(op)
            }
            _ => None,
        }
    }

    fn expect(&mut self, op: &'static str) -> Result<(), String> {
        self.op(&[op]).map(|_| ()).ok_or_else(|| unexpected(self.tokens.get(self.at)))
    }

    fn left(&mut self, ops: &[&'static str], next: fn(&mut Self) -> Result<Expr, String>) -> Result<Expr, String> {
        let mut a = next(self)?;
        while let Some(op) = self.op(ops) {
            a = Expr::Binary(op, Box::new(a), Box::new(next(self)?));
        }
        Ok(a)
    }

    fn comparison(&mut self) -> Result<Expr, String> {
        self.names.depth += 1;
        if self.names.depth > MAX_DEPTH {
            return Err("수식의 괄호나 계산 필드의 참조가 너무 깊습니다".into());
        }
        let e = self.left(&["<=", ">=", "<>", "<", ">", "="], Self::addition)?;
        self.names.depth -= 1;
        Ok(e)
    }

    fn addition(&mut self) -> Result<Expr, String> {
        self.left(&["+", "-"], Self::product)
    }

    fn product(&mut self) -> Result<Expr, String> {
        self.left(&["*", "/"], Self::power)
    }

    fn power(&mut self) -> Result<Expr, String> {
        self.left(&["^"], Self::signed)
    }

    /// In Excel a sign binds more tightly than `^`: -2^2 is 4.
    fn signed(&mut self) -> Result<Expr, String> {
        let mut negative = false;
        while let Some(op) = self.op(&["+", "-"]) {
            negative ^= op == "-";
        }
        let mut e = self.operand()?;
        while self.op(&["%"]).is_some() {
            e = Expr::Percent(Box::new(e));
        }
        Ok(if negative { Expr::Negative(Box::new(e)) } else { e })
    }

    fn operand(&mut self) -> Result<Expr, String> {
        let token = self.tokens.get(self.at);
        self.at += 1;
        match token {
            Some(Token::Number(n)) => Ok(Expr::Number(*n)),
            Some(Token::Bool(b)) => Ok(Expr::Number(*b as u8 as f64)),
            Some(Token::Name(name)) => self.names.name(name),
            Some(Token::Op("(")) => {
                let e = self.comparison()?;
                self.expect(")")?;
                Ok(e)
            }
            Some(Token::Function(name)) => {
                let (function, least, most) = *FUNCTIONS
                    .iter()
                    .find(|(f, ..)| f == name)
                    .ok_or_else(|| format!("계산 필드에서 쓸 수 없는 함수입니다: {name} (필드 이름이면 작은따옴표로 묶으세요)"))?;
                self.expect("(")?;
                let mut args = Vec::new();
                if self.op(&[")"]).is_none() {
                    args.push(self.comparison()?);
                    while self.op(&[","]).is_some() {
                        args.push(self.comparison()?);
                    }
                    self.expect(")")?;
                }
                if args.len() < least || args.len() > most {
                    return Err(format!("{name} 함수의 인수 개수가 올바르지 않습니다"));
                }
                Ok(Expr::Call(function, args))
            }
            other => Err(unexpected(other)),
        }
    }
}

/// Compiles the calculated fields at `wanted` and those they use.
pub(crate) fn compile(calculated: &[PivotCalcField], fields: &[String], wanted: &[usize]) -> Result<Program, String> {
    let program = Program { step_of: vec![None; calculated.len()], ..Program::default() };
    let mut c = Compiler { calculated, fields, program, open: Vec::new(), depth: 0 };
    for &k in wanted {
        let name = &calculated[k].name;
        if position(fields, name).is_some() {
            return Err(format!("계산 필드의 이름이 원본 필드와 같습니다: {name}"));
        }
        c.field(k).map_err(|e| format!("계산 필드 '{name}': {e}"))?;
    }
    Ok(c.program)
}

/// Checks the calculated fields of a pivot being saved and gives them with
/// names and formulas tidied up. One that came from a file with a formula
/// CellX cannot read (it is the same in `before`) passes, so that the rest of
/// the pivot can still be changed.
pub(crate) fn check(calculated: &[PivotCalcField], fields: &[String], before: &[PivotCalcField]) -> Result<Vec<PivotCalcField>, String> {
    let mut out: Vec<PivotCalcField> = calculated.iter().map(|c| PivotCalcField { name: c.name.trim().to_string(), formula: c.formula.clone() }).collect();
    for (k, c) in out.iter().enumerate() {
        if c.name.is_empty() {
            return Err("계산 필드의 이름을 입력하세요".into());
        }
        if c.name.chars().count() > 255 || c.name.chars().any(char::is_control) {
            return Err(format!("계산 필드의 이름으로 쓸 수 없습니다: {}", c.name));
        }
        if position(fields, &c.name).is_some() {
            return Err(format!("계산 필드의 이름이 원본 필드와 같습니다: {}", c.name));
        }
        if out[..k].iter().any(|o| position(&[&o.name], &c.name).is_some()) {
            return Err(format!("같은 이름의 계산 필드가 있습니다: {}", c.name));
        }
    }
    let names: Vec<String> = fields.iter().cloned().chain(out.iter().map(|c| c.name.clone())).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    for k in 0..out.len() {
        let formula = canonical(&out[k].formula, &names);
        let read = match formula {
            Ok(f) => {
                let old = std::mem::replace(&mut out[k].formula, f);
                compile(&out, fields, &[k]).map(|_| ()).inspect_err(|_| out[k].formula = old)
            }
            Err(e) => Err(format!("계산 필드 '{}': {e}", out[k].name)),
        };
        if let Err(e) = read {
            let kept = before.iter().position(|b| *b == out[k]).is_some_and(|b| compile(before, fields, &[b]).is_err());
            if !kept {
                return Err(e);
            }
        }
    }
    Ok(out)
}

/// The calculated fields as `cacheField`s of an xlsx cache with these source
/// fields. `None` when Excel might not read them: a name that is taken, or a
/// formula that names no field of the cache.
pub(crate) fn for_xlsx(calculated: &[PivotCalcField], fields: &[String]) -> Option<Vec<PivotCalcField>> {
    let names: Vec<&str> = fields.iter().map(String::as_str).chain(calculated.iter().map(|c| c.name.as_str())).collect();
    calculated
        .iter()
        .enumerate()
        .map(|(k, c)| {
            let free = !c.name.is_empty() && position(&names, &c.name) == Some(fields.len() + k);
            let formula = canonical(&c.formula, &names).ok().filter(|f| free && !f.is_empty())?;
            Some(PivotCalcField { name: c.name.clone(), formula })
        })
        .collect()
}

impl Program {
    /// The step that gives a calculated field, by its place in the pivot's list.
    pub fn step(&self, calculated: usize) -> Option<usize> {
        self.step_of.get(calculated).copied().flatten()
    }

    /// The value of every step, from the sums in the order of `sums`.
    pub fn evaluate(&self, sums: &[f64]) -> Vec<Value> {
        let mut done: Vec<Value> = Vec::with_capacity(self.steps.len());
        for e in &self.steps {
            let v = eval(e, sums, &done);
            done.push(v);
        }
        done
    }
}

fn finite(n: f64) -> Value {
    if n.is_finite() {
        Ok(n + 0.0) // no -0
    } else {
        Err(NUM)
    }
}

fn divide(a: f64, b: f64) -> Value {
    if b == 0.0 { Err(DIV0) } else { finite(a / b) }
}

fn power(a: f64, b: f64) -> Value {
    match (a == 0.0, b) {
        (true, 0.0) => Err(NUM),
        (true, b) if b < 0.0 => Err(DIV0),
        _ => finite(a.powf(b)),
    }
}

/// Rounds at a decimal place on the 15 digits Excel works with, so that
/// 1.005 rounds to 1.01.
fn round_at(n: f64, places: f64, how: fn(f64) -> f64) -> Value {
    let places = places.trunc().clamp(-308.0, 308.0) as i32;
    let unit = 10f64.powi(places.abs());
    let scaled = if places < 0 { n / unit } else { n * unit };
    if !scaled.is_finite() {
        return Ok(n);
    }
    let scaled = how(format!("{:.14e}", scaled.abs()).parse().unwrap_or(scaled.abs())).copysign(n);
    finite(if places < 0 { scaled * unit } else { scaled / unit })
}

fn eval(e: &Expr, sums: &[f64], done: &[Value]) -> Value {
    let get = |e: &Expr| eval(e, sums, done);
    match e {
        Expr::Number(n) => Ok(*n),
        Expr::Sum(i) => finite(sums[*i]),
        Expr::Step(i) => done[*i],
        Expr::Negative(e) => finite(-get(e)?),
        Expr::Percent(e) => finite(get(e)? / 100.0),
        Expr::Binary(op, a, b) => {
            let (a, b) = (get(a)?, get(b)?);
            let test = |t: bool| Ok(t as u8 as f64);
            match *op {
                "+" => finite(a + b),
                "-" => finite(a - b),
                "*" => finite(a * b),
                "/" => divide(a, b),
                "^" => power(a, b),
                "=" => test(a == b),
                "<>" => test(a != b),
                "<" => test(a < b),
                ">" => test(a > b),
                "<=" => test(a <= b),
                _ => test(a >= b),
            }
        }
        Expr::Call("IF", args) => match (get(&args[0])? != 0.0, args.get(2)) {
            (true, _) => get(&args[1]),
            (false, Some(e)) => get(e),
            (false, None) => Ok(0.0),
        },
        Expr::Call("IFERROR", args) => get(&args[0]).or_else(|_| get(&args[1])),
        Expr::Call(name, args) => {
            let v = args.iter().map(get).collect::<Result<Vec<f64>, _>>()?;
            let total: f64 = v.iter().sum();
            match *name {
                "ABS" => Ok(v[0].abs()),
                "AND" => Ok(v.iter().all(|x| *x != 0.0) as u8 as f64),
                "OR" => Ok(v.iter().any(|x| *x != 0.0) as u8 as f64),
                "NOT" => Ok((v[0] == 0.0) as u8 as f64),
                "AVERAGE" => finite(total / v.len() as f64),
                "SUM" => finite(total),
                "MAX" => Ok(v.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
                "MIN" => Ok(v.iter().copied().fold(f64::INFINITY, f64::min)),
                "EXP" => finite(v[0].exp()),
                "INT" => Ok(v[0].floor()),
                "LN" | "LOG10" if v[0] <= 0.0 => Err(NUM),
                "LN" => finite(v[0].ln()),
                "LOG10" => finite(v[0].log10()),
                "MOD" if v[1] == 0.0 => Err(DIV0),
                "MOD" => finite(v[0] - v[1] * (v[0] / v[1]).floor()),
                "POWER" => power(v[0], v[1]),
                "ROUND" => round_at(v[0], v[1], f64::round),
                "ROUNDDOWN" => round_at(v[0], v[1], f64::floor),
                "ROUNDUP" => round_at(v[0], v[1], f64::ceil),
                "SIGN" => Ok(if v[0] == 0.0 { 0.0 } else { v[0].signum() }),
                "SQRT" if v[0] < 0.0 => Err(NUM),
                "SQRT" => finite(v[0].sqrt()),
                _ => Err("#NAME?"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, formula: &str) -> PivotCalcField {
        PivotCalcField { name: name.into(), formula: formula.into() }
    }

    fn fields() -> Vec<String> {
        ["매출", "비용", "단위 가격", "it's", "Q1"].map(String::from).to_vec()
    }

    /// With 매출 200, 비용 150, 단위 가격 4, it's 0 and Q1 7.
    fn value(formula: &str) -> Value {
        let p = compile(&[field("x", formula)], &fields(), &[0]).unwrap();
        let sums: Vec<f64> = p.sums.iter().map(|s| [200.0, 150.0, 4.0, 0.0, 7.0][position(&fields(), s).unwrap()]).collect();
        p.evaluate(&sums)[p.step(0).unwrap()]
    }

    #[test]
    fn formulas_compute_as_in_excel() {
        for (formula, want) in [
            ("매출 - 비용", 50.0),
            ("매출-비용-10", 40.0),
            ("(매출 + 비용) * 2 / 7", 100.0),
            ("매출 * 10%", 20.0),
            ("-2 ^ 2", 4.0),
            ("2^3^2", 64.0),
            ("1.5e2 + .5", 150.5),
            ("'단위 가격' * 'it''s' + Q1 + 'q1'", 14.0),
            ("IF(매출 >= 200, 매출 * 0.1, 0)", 20.0),
            ("IF(매출 <> 200, 1)", 0.0),
            ("IFERROR(매출 / 'it''s', -1)", -1.0),
            ("ROUND(1.005, 2) + round(-2.5, 0)", -1.99),
            ("ROUNDUP(121, -1) + ROUNDDOWN(-1.29, 1)", 128.8),
            ("MOD(-7, 3) + INT(-1.5) + ABS(-2) + SIGN(-9)", 1.0),
            ("MAX(매출, 비용) - MIN(매출, 비용) + SUM(1, 2) + AVERAGE(2, 4)", 56.0),
            ("AND(TRUE, 매출 > 0) + OR(FALSE, 0) + NOT(FALSE)", 2.0),
        ] {
            let got = value(formula).unwrap();
            assert!((got - want).abs() < 1e-9, "{formula}: {got}");
        }
        for (formula, want) in [("매출 / 'it''s'", DIV0), ("1 + MOD(1, 0)", DIV0), ("0 ^ -1", DIV0), ("SQRT(-1)", NUM), ("LN(0)", NUM), ("10 ^ 308 * 10", NUM)] {
            assert_eq!(value(formula), Err(want), "{formula}");
        }
    }

    #[test]
    fn wrong_formulas_are_refused_with_a_reason() {
        for (formula, part) in [
            ("", "비어 있습니다"),
            ("매출 -", "끝나지 않았습니다"),
            ("매출 비용", "위치가 올바르지 않습니다"),
            ("(매출", "끝나지 않았습니다"),
            ("매출)", "위치가 올바르지 않습니다"),
            ("이익 + 1", "필드가 없습니다: 이익"),
            ("단위 가격 * 2", "작은따옴표"),
            ("'매출", "따옴표가 닫히지"),
            ("VLOOKUP(매출, 1)", "쓸 수 없는 함수입니다: VLOOKUP"),
            ("ROUND(매출)", "인수 개수"),
            ("매출 & \"원\"", "&"),
            ("\"원\"", "텍스트"),
            ("매출[1]", "쓸 수 없는 문자"),
            ("x + 1", "자기 자신"),
        ] {
            let e = check(&[field("x", formula)], &fields(), &[]).unwrap_err();
            assert!(e.contains(part), "{formula}: {e}");
        }
        for deep in ["(".repeat(5000), "-".repeat(5000), "1+".repeat(4000), format!("{}1{}", "(".repeat(400), ")".repeat(400))] {
            assert!(check(&[field("x", &deep)], &fields(), &[]).is_err());
        }
        for (name, part) in [(" ", "이름을 입력"), ("매출 ", "원본 필드와 같습니다"), ("a\nb", "쓸 수 없습니다")] {
            assert!(check(&[field(name, "1")], &fields(), &[]).unwrap_err().contains(part));
        }
        assert!(check(&[field("a", "1"), field("A", "2")], &fields(), &[]).unwrap_err().contains("같은 이름"));
        assert!(check(&[field("a", "b"), field("b", "a")], &fields(), &[]).unwrap_err().contains("자기 자신"));
    }

    #[test]
    fn fields_are_spelled_and_quoted_for_excel() {
        let got = check(&[field(" 이익 률 ", "= 이익 / '매출'"), field("이익", "매출 - 비용*q1 + '단위 가격'+'IT''S'")], &fields(), &[]).unwrap();
        assert_eq!(got, [field("이익 률", "이익 / 매출"), field("이익", "매출 - 비용*'Q1' + '단위 가격'+'it''s'")]);
        assert_eq!(for_xlsx(&got, &fields()).unwrap(), got);
        // A calculated field can use one listed after it.
        let p = compile(&got, &fields(), &[0]).unwrap();
        assert_eq!(p.sums, ["매출", "비용", "Q1", "단위 가격", "it's"]);
        assert_eq!(p.evaluate(&[200.0, 10.0, 5.0, 0.0, 0.0])[p.step(0).unwrap()], Ok(0.75));
        // Names that are gone or taken are not written.
        assert!(for_xlsx(&got, &fields()[1..]).is_none());
        assert!(for_xlsx(&[field("비용", "1")], &fields()).is_none());
    }

    #[test]
    fn unreadable_formulas_of_a_file_stay_while_nothing_changes_them() {
        let old = [field("a", "TEXT(매출,\"0\")"), field("b", "매출*2"), field("c", "b+1")];
        // Kept beside a new field, but not when edited.
        let mut next = old.to_vec();
        next.push(field("d", "매출"));
        assert_eq!(check(&next, &fields(), &old).unwrap(), next);
        assert!(check(&[field("a", "TEXT(매출,\"1\")")], &fields(), &old).is_err());
        assert!(check(&next, &fields(), &[]).is_err());
        assert_eq!(for_xlsx(&old, &fields()).unwrap(), old);
        // Deleting a field that another one uses is an error.
        assert!(check(&[old[0].clone(), old[2].clone()], &fields(), &old).unwrap_err().contains("필드가 없습니다: b"));
    }
}
