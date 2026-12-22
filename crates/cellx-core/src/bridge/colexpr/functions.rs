//! Functions applied to a column row by row inside `SUMPRODUCT`, `SUM` and the
//! statistics: `SUMPRODUCT((YEAR(orders[date])=2026)*orders[amount])`,
//! `AVERAGE(IF(orders[region]="서울",orders[amount]))`.
//!
//! Only functions that give one result per row are here. `AND` and `OR` are
//! not: Excel reduces their whole arrays to one value.

use super::{
    coalesce, error_code, text_literal, to_number, ColExpr, Ctx, Kind, Other, Sql,
};
use crate::bridge::{plain_name, resolve_arg, Arg, Resolved};
use crate::error::{CellxError, Result};
use crate::value::Scalar;

/// Name, fewest and most arguments.
const FUNCTIONS: &[(&str, usize, usize)] = &[
    ("ABS", 1, 1),
    ("INT", 1, 1),
    ("SIGN", 1, 1),
    ("SQRT", 1, 1),
    ("EXP", 1, 1),
    ("LN", 1, 1),
    ("LOG10", 1, 1),
    ("POWER", 2, 2),
    ("MOD", 2, 2),
    ("ROUND", 2, 2),
    ("ROUNDUP", 2, 2),
    ("ROUNDDOWN", 2, 2),
    ("TRUNC", 1, 2),
    ("YEAR", 1, 1),
    ("MONTH", 1, 1),
    ("DAY", 1, 1),
    ("WEEKDAY", 1, 2),
    ("HOUR", 1, 1),
    ("MINUTE", 1, 1),
    ("SECOND", 1, 1),
    ("LEFT", 1, 2),
    ("RIGHT", 1, 2),
    ("MID", 3, 3),
    ("LEN", 1, 1),
    ("UPPER", 1, 1),
    ("LOWER", 1, 1),
    ("TRIM", 1, 1),
    ("SUBSTITUTE", 3, 3),
    ("FIND", 2, 2),
    ("SEARCH", 2, 2),
    ("EXACT", 2, 2),
    ("VALUE", 1, 1),
    ("TEXT", 2, 2),
    ("IF", 2, 3),
    ("IFERROR", 2, 2),
    ("NOT", 1, 1),
    ("ISNUMBER", 1, 1),
    ("ISTEXT", 1, 1),
    ("ISBLANK", 1, 1),
    ("ISERROR", 1, 1),
];

/// Excel's last date, 9999-12-31.
const LAST_SERIAL: i64 = 2_958_465;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(CellxError::Bridge(message.into()))
}

/// The function's upper-case name, or why it cannot be applied to a column.
pub fn check_name(name: &str) -> Result<String> {
    let upper = name.to_ascii_uppercase();
    let name = plain_name(&upper);
    if FUNCTIONS.iter().any(|(f, ..)| *f == name) {
        return Ok(name.to_string());
    }
    if name == "AND" || name == "OR" {
        return fail(format!(
            "열 식에서 {name}는 행마다 계산되지 않습니다. 조건을 곱하거나(그리고) 더해서(또는) 쓰세요: (조건1)*(조건2)"
        ));
    }
    fail(format!("열 식 안에서 {name} 함수를 표 열에 씌울 수 없습니다"))
}

pub fn check_count(name: &str, count: usize) -> Result<()> {
    match FUNCTIONS.iter().find(|(f, ..)| *f == name) {
        Some((_, min, max)) if (*min..=*max).contains(&count) => Ok(()),
        _ => fail(format!("{name}의 인수 개수가 맞지 않습니다")),
    }
}

/// The value as text, as `&` and the text functions read it, and its error.
pub fn to_text(x: Sql) -> Result<(String, Option<String>)> {
    if x.other.is_some() {
        return fail("열 식에서 숫자와 텍스트·논리값이 섞인 IF 결과는 텍스트로 쓸 수 없습니다");
    }
    let v = &x.val;
    let text = match x.kind {
        // 15 significant digits, as Excel shows a number.
        Kind::Num => format!("COALESCE(upper(format('{{:.15g}}', {v})), '')"),
        Kind::Text => format!("COALESCE({v}, '')"),
        Kind::Bool => format!("(CASE WHEN {v} THEN 'TRUE' WHEN NOT {v} THEN 'FALSE' ELSE '' END)"),
        Kind::Blank => "''".into(),
    };
    Ok((text, x.err))
}

fn num(val: String, err: Option<String>) -> Sql {
    Sql { val, err, ..Sql::default() }
}

fn text(val: String, err: Option<String>) -> Sql {
    Sql { val, kind: Kind::Text, err, ..Sql::default() }
}

fn boolean(val: String, err: Option<String>) -> Sql {
    Sql { val, kind: Kind::Bool, err, ..Sql::default() }
}

/// `code` for the rows where `condition` holds.
fn error_when(condition: &str, code: &str) -> Option<String> {
    Some(format!("(CASE WHEN {condition} THEN {} END)", error_code(code)))
}

/// The value as a condition (IF, NOT), and its error.
fn condition(x: Sql, date1904: bool) -> (String, Option<String>) {
    match x.kind {
        Kind::Bool => (format!("COALESCE({}, FALSE)", x.val), x.err),
        Kind::Text => {
            let bad = error_when(&format!("{} IS NOT NULL", x.val), "#VALUE!");
            ("FALSE".into(), coalesce([x.err, bad]))
        }
        Kind::Num | Kind::Blank => {
            let (v, err) = to_number(x, date1904);
            (format!("({v} <> 0)"), err)
        }
    }
}

/// One branch of IF as a number: value, error, and the rows that are not numbers.
fn numeric_branch(x: Sql, date1904: bool) -> (String, Option<String>, String, Option<String>) {
    match x.kind {
        Kind::Blank => ("0.0".into(), x.err, "FALSE".into(), None),
        Kind::Num => {
            let (is, arith) = x.other.map_or(("FALSE".into(), None), |o| (o.is, o.arith));
            (format!("COALESCE({}, 0.0)", x.val), x.err, is, arith)
        }
        Kind::Text | Kind::Bool => {
            let err = x.err;
            let (v, arith) = to_number(Sql { val: x.val, kind: x.kind, ..Sql::default() }, date1904);
            (v, err, "TRUE".into(), arith)
        }
    }
}

fn pick(c: &str, a: Option<String>, b: Option<String>) -> Option<String> {
    if a.is_none() && b.is_none() {
        return None;
    }
    let or_null = |x: Option<String>| x.unwrap_or_else(|| "NULL".into());
    Some(format!("(CASE WHEN {c} THEN {} ELSE {} END)", or_null(a), or_null(b)))
}

/// `a` in the rows where `c` holds and `b` in the others.
fn choose(c: &str, c_err: Option<String>, a: Sql, b: Sql, date1904: bool) -> Result<Sql> {
    let case = |a: &str, b: &str| format!("(CASE WHEN {c} THEN {a} ELSE {b} END)");
    if a.kind == b.kind && matches!(a.kind, Kind::Text | Kind::Bool) {
        let empty = if a.kind == Kind::Text { "''" } else { "FALSE" };
        let part = |v: &str| format!("COALESCE({v}, {empty})");
        return Ok(Sql {
            val: case(&part(&a.val), &part(&b.val)),
            kind: a.kind,
            err: coalesce([c_err, pick(c, a.err, b.err)]),
            ..Sql::default()
        });
    }
    if matches!((a.kind, b.kind), (Kind::Text, Kind::Bool) | (Kind::Bool, Kind::Text)) {
        return fail("열 식의 IF에서 텍스트와 논리값을 함께 돌려줄 수 없습니다. 세 번째 인수에 \"\"를 넣으세요");
    }
    let serial1900 = a.serial1900 && b.serial1900;
    let (av, ae, ai, aa) = numeric_branch(a, date1904);
    let (bv, be, bi, ba) = numeric_branch(b, date1904);
    let other = (ai != "FALSE" || bi != "FALSE").then(|| Other { is: case(&ai, &bi), arith: pick(c, aa, ba) });
    Ok(Sql {
        val: case(&av, &bv),
        err: coalesce([c_err, pick(c, ae, be)]),
        other,
        serial1900,
        ..Sql::default()
    })
}

/// A SEARCH pattern: the plain text, or a regular expression when it has the
/// wildcards `?` and `*` (`~` makes the next one literal).
enum Pattern {
    Plain(String),
    Regex(String),
}

fn search_pattern(find: &str) -> Pattern {
    let mut plain = String::new();
    let mut regex = String::new();
    let mut wild = false;
    let mut chars = find.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '~' if matches!(chars.peek(), Some('*' | '?' | '~')) => chars.next().unwrap_or(c),
            '?' | '*' => {
                wild = true;
                regex.push_str(if c == '?' { "." } else { ".*" });
                continue;
            }
            c => c,
        };
        plain.push(c);
        if c.is_ascii() && !c.is_ascii_alphanumeric() && c != ' ' {
            regex.push('\\');
        }
        regex.push(c);
    }
    if wild { Pattern::Regex(regex) } else { Pattern::Plain(plain) }
}

/// A TEXT format made of year, month and day codes, as a `strftime` format.
fn date_format(format: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        match c.to_ascii_lowercase() {
            l @ ('y' | 'm' | 'd') => {
                let mut n = 1;
                while chars.peek().is_some_and(|x| x.to_ascii_lowercase() == l) {
                    chars.next();
                    n += 1;
                }
                any = true;
                out.push_str(match (l, n) {
                    ('y', 1 | 2) => "%y",
                    ('y', 3 | 4) => "%Y",
                    ('m', 1) => "%-m",
                    ('m', 2) => "%m",
                    ('d', 1) => "%-d",
                    ('d', 2) => "%d",
                    // Month and weekday names depend on the language.
                    _ => return None,
                });
            }
            '-' | '/' | '.' | ' ' => out.push(c),
            '"' => loop {
                match chars.next()? {
                    '"' => break,
                    '%' => out.push_str("%%"),
                    c => out.push(c),
                }
            },
            '년' | '월' | '일' => out.push(c),
            _ => return None,
        }
    }
    any.then_some(out)
}

/// `DATE` of the serial number `n` (SQL, a whole number from 1 to the last date).
fn date_of(n: &str, date1904: bool) -> String {
    if date1904 {
        format!("(DATE '1904-01-01' + CAST({n} AS INTEGER))")
    } else {
        // Before the phantom 1900-02-29 (serial 60) a serial is one day later.
        format!("(DATE '1899-12-30' + CAST({n} + (CASE WHEN {n} < 60 THEN 1 ELSE 0 END) AS INTEGER))")
    }
}

impl Ctx<'_> {
    /// The value of an argument that reads no column.
    fn constant(&mut self, e: &ColExpr) -> Result<Option<Scalar>> {
        Ok(match e {
            ColExpr::Paren(e) | ColExpr::Plus(e) => self.constant(e)?,
            ColExpr::Neg(e) => match self.constant(e)? {
                Some(Scalar::Number(n)) => Some(Scalar::Number(-n)),
                _ => None,
            },
            ColExpr::Scalar(t) => match resolve_arg(&Arg(vec![t.clone()]), self.store, self.cells)? {
                Resolved::Value(v) => Some(v),
                Resolved::Column(..) => None,
            },
            _ => None,
        })
    }

    fn constant_text(&mut self, function: &str, e: &ColExpr) -> Result<String> {
        match self.constant(e)? {
            Some(Scalar::Text(s)) => Ok(s),
            Some(Scalar::Number(n)) => Ok(Scalar::Number(n).as_criterion_text()),
            _ => fail(format!("열 식의 {function}에는 텍스트를 직접 넣어야 합니다(표 열은 쓸 수 없음)")),
        }
    }

    fn number(&mut self, e: &ColExpr) -> Result<(String, Option<String>)> {
        let x = self.sql(e)?;
        Ok(to_number(x, self.date1904))
    }

    fn text(&mut self, e: &ColExpr) -> Result<(String, Option<String>)> {
        let x = self.sql(e)?;
        to_text(x)
    }

    /// A date argument: its whole serial, whether it counts from 1904, its error.
    fn serial(&mut self, e: &ColExpr) -> Result<(String, String, bool, Option<String>)> {
        let x = self.sql(e)?;
        let date1904 = self.date1904 && !x.serial1900;
        let (v, err) = to_number(x, self.date1904);
        let bad = error_when(&format!("{v} < 0 OR {v} >= {}", LAST_SERIAL + 1), "#NUM!");
        // Out of range is an error; the date must still be one DuckDB has.
        let n = format!("floor(least(greatest({v}, 0), {LAST_SERIAL}))");
        Ok((v, n, date1904, coalesce([err, bad])))
    }

    pub(super) fn function(&mut self, name: &str, args: &[ColExpr]) -> Result<Sql> {
        let a = &args[0];
        Ok(match name {
            "ABS" | "SIGN" => {
                let (v, err) = self.number(a)?;
                num(format!("CAST({}({v}) AS DOUBLE)", name.to_ascii_lowercase()), err)
            }
            "INT" => {
                let (v, err) = self.number(a)?;
                // 4.1*100 is 409.99999999999994 and INT gives 410.
                num(format!("floor({v} + {})", slack(&format!("abs({v})"))), err)
            }
            "EXP" => {
                let (v, err) = self.number(a)?;
                let bad = error_when(&format!("{v} > 709.78"), "#NUM!");
                num(format!("exp(least({v}, 709.78))"), coalesce([err, bad]))
            }
            "SQRT" | "LN" | "LOG10" => {
                let (v, err) = self.number(a)?;
                let (ok, bad) = if name == "SQRT" { (">=", "<") } else { (">", "<=") };
                let bad = error_when(&format!("{v} {bad} 0"), "#NUM!");
                let f = name.to_ascii_lowercase();
                num(format!("{f}(CASE WHEN {v} {ok} 0 THEN {v} END)"), coalesce([err, bad]))
            }
            "POWER" => {
                let e = ColExpr::Bin(super::Op::Pow, Box::new(a.clone()), Box::new(args[1].clone()));
                self.sql(&e)?
            }
            "MOD" => {
                let (v, ve) = self.number(a)?;
                let (d, de) = self.number(&args[1])?;
                let bad = error_when(&format!("{d} = 0"), "#DIV/0!");
                num(
                    format!("(CASE WHEN {d} = 0 THEN NULL ELSE {v} - {d} * floor({v} / {d}) END)"),
                    coalesce([ve, de, bad]),
                )
            }
            "ROUND" | "ROUNDUP" | "ROUNDDOWN" | "TRUNC" => {
                let (v, ve) = self.number(a)?;
                let (scale, de) = match args.get(1) {
                    None => ("1.0".to_string(), None),
                    Some(d) => {
                        let (d, e) = self.number(d)?;
                        (format!("pow(10.0, least(greatest(trunc({d}), -300), 300))"), e)
                    }
                };
                let x = format!("(abs({v}) * {scale})");
                let slack = slack(&x);
                let r = match name {
                    "ROUND" => format!("floor({x} + 0.5 + {slack})"),
                    "ROUNDUP" => format!("ceil({x} - {slack})"),
                    _ => format!("floor({x} + {slack})"),
                };
                // A position past the last digit leaves the number as it is.
                num(
                    format!("(CASE WHEN isfinite({x}) AND {x} < 1e15 THEN sign({v}) * {r} / {scale} ELSE {v} END)"),
                    coalesce([ve, de]),
                )
            }
            "YEAR" | "MONTH" | "DAY" => {
                let (_, n, date1904, err) = self.serial(a)?;
                let part = format!("{}({})", name.to_ascii_lowercase(), date_of(&n, date1904));
                let val = if date1904 {
                    part
                } else {
                    // Serial 0 is "1900-01-00" and 60 the phantom 1900-02-29.
                    let (zero, sixty) = match name {
                        "YEAR" => (1900, 1900),
                        "MONTH" => (1, 2),
                        _ => (0, 29),
                    };
                    format!("(CASE WHEN {n} = 0 THEN {zero} WHEN {n} = 60 THEN {sixty} ELSE {part} END)")
                };
                num(format!("CAST({val} AS DOUBLE)"), err)
            }
            "WEEKDAY" => {
                let (_, n, date1904, err) = self.serial(a)?;
                let kind = match args.get(1) {
                    None => 1,
                    Some(k) => match self.constant(k)? {
                        Some(Scalar::Number(k)) => k.trunc() as i64,
                        _ => return fail("열 식에서 WEEKDAY의 두 번째 인수는 숫자여야 합니다"),
                    },
                };
                // Serial 1 (1900-01-01) counts as a Sunday: `first` is the
                // weekday that begins the week, 0 for Sunday.
                let (first, base) = match kind {
                    1 | 17 => (0, 1),
                    2 | 11 => (1, 1),
                    3 => (1, 0),
                    12..=16 => (kind - 10, 1),
                    _ => return Ok(num("CAST(NULL AS DOUBLE)".into(), Some(error_code("#NUM!").to_string()))),
                };
                let shift = if date1904 { 1462 } else { 0 } - 1 - first + 14;
                num(format!("CAST(CAST({n} + {shift} AS BIGINT) % 7 + {base} AS DOUBLE)"), err)
            }
            "HOUR" | "MINUTE" | "SECOND" => {
                let (v, n, _, err) = self.serial(a)?;
                let secs = format!("(CAST(round(({v} - {n}) * 86400) AS BIGINT) % 86400)");
                let part = match name {
                    "HOUR" => format!("{secs} // 3600"),
                    "MINUTE" => format!("{secs} // 60 % 60"),
                    _ => format!("{secs} % 60"),
                };
                num(format!("CAST({part} AS DOUBLE)"), err)
            }
            "LEFT" | "RIGHT" => {
                let (s, se) = self.text(a)?;
                let (n, ne) = match args.get(1) {
                    None => ("1".to_string(), None),
                    Some(n) => {
                        let (n, e) = self.number(n)?;
                        let bad = error_when(&format!("{n} < 0"), "#VALUE!");
                        (format!("CAST(least(greatest({n}, 0), 1000000) // 1 AS BIGINT)"), coalesce([e, bad]))
                    }
                };
                text(format!("{}({s}, {n})", name.to_ascii_lowercase()), coalesce([se, ne]))
            }
            "MID" => {
                let (s, se) = self.text(a)?;
                let (from, fe) = self.number(&args[1])?;
                let (n, ne) = self.number(&args[2])?;
                let bad = error_when(&format!("{from} < 1 OR {n} < 0"), "#VALUE!");
                let whole = |x: &str, low: i32| format!("CAST(least(greatest({x}, {low}), 1000000) // 1 AS BIGINT)");
                text(
                    format!("substring({s}, {}, {})", whole(&from, 1), whole(&n, 0)),
                    coalesce([se, fe, ne, bad]),
                )
            }
            "LEN" => {
                let (s, err) = self.text(a)?;
                num(format!("CAST(length({s}) AS DOUBLE)"), err)
            }
            "UPPER" | "LOWER" => {
                let (s, err) = self.text(a)?;
                text(format!("{}({s})", name.to_ascii_lowercase()), err)
            }
            "TRIM" => {
                let (s, err) = self.text(a)?;
                text(format!("trim(regexp_replace({s}, ' +', ' ', 'g'), ' ')"), err)
            }
            "SUBSTITUTE" => {
                let (s, se) = self.text(a)?;
                let (old, oe) = self.text(&args[1])?;
                let (new, ne) = self.text(&args[2])?;
                text(
                    format!("(CASE WHEN {old} = '' THEN {s} ELSE replace({s}, {old}, {new}) END)"),
                    coalesce([se, oe, ne]),
                )
            }
            "FIND" => {
                let (find, fe) = self.text(a)?;
                let (within, we) = self.text(&args[1])?;
                found(format!("(CASE WHEN {find} = '' THEN 1 ELSE strpos({within}, {find}) END)"), coalesce([fe, we]))
            }
            "SEARCH" => {
                let find = self.constant_text("SEARCH 첫 번째 인수", a)?.to_lowercase();
                let (within, err) = self.text(&args[1])?;
                let position = match search_pattern(&find) {
                    Pattern::Plain(p) if p.is_empty() => "1".into(),
                    Pattern::Plain(p) => format!("strpos(lower({within}), {})", text_literal(&p)),
                    Pattern::Regex(r) => format!(
                        "(CASE WHEN regexp_matches(lower({within}), {}) THEN length(regexp_extract(lower({within}), {}, 1)) + 1 ELSE 0 END)",
                        text_literal(&format!("(?s){r}")),
                        text_literal(&format!("(?s)^(.*?){r}")),
                    ),
                };
                found(position, err)
            }
            "EXACT" => {
                let (x, xe) = self.text(a)?;
                let (y, ye) = self.text(&args[1])?;
                boolean(format!("({x} = {y})"), coalesce([xe, ye]))
            }
            "VALUE" => {
                let (v, err) = self.number(a)?;
                num(v, err)
            }
            "TEXT" => {
                let format = self.constant_text("TEXT 두 번째 인수", &args[1])?;
                if !format.is_empty() && format.chars().all(|c| c == '0') {
                    let (v, err) = self.number(a)?;
                    let digits = format!("CAST(CAST(floor(abs({v}) + 0.5 + {}) AS HUGEINT) AS VARCHAR)", slack(&format!("abs({v})")));
                    let n = format.len();
                    let bad = error_when(&format!("abs({v}) >= 1e30"), "#VALUE!");
                    let digits = digits.replace(&v, &format!("(CASE WHEN abs({v}) < 1e30 THEN {v} ELSE 0 END)"));
                    return Ok(text(
                        format!("((CASE WHEN {v} <= -0.5 THEN '-' ELSE '' END) || lpad({digits}, greatest({n}, length({digits})), '0'))"),
                        coalesce([err, bad]),
                    ));
                }
                let Some(strftime) = date_format(&format) else {
                    return fail(format!(
                        "열 식의 TEXT는 연·월·일 서식(\"yyyy-mm\", \"yyyy년 m월\")과 자릿수 서식(\"000\")만 지원합니다: {format}"
                    ));
                };
                let (_, n, date1904, err) = self.serial(a)?;
                text(format!("strftime({}, {})", date_of(&n, date1904), text_literal(&strftime)), err)
            }
            "IF" => {
                let c = self.sql(a)?;
                let (c, c_err) = condition(c, self.date1904);
                let yes = self.sql(&args[1])?;
                let no = match args.get(2) {
                    Some(e) => self.sql(e)?,
                    None => boolean("FALSE".into(), None),
                };
                choose(&c, c_err, yes, no, self.date1904)?
            }
            "IFERROR" => {
                let mut x = self.sql(a)?;
                let Some(err) = x.err.take() else { return Ok(x) };
                let otherwise = self.sql(&args[1])?;
                choose(&format!("(({err}) IS NULL)"), None, x, otherwise, self.date1904)?
            }
            "NOT" => {
                let x = self.sql(a)?;
                let (c, err) = condition(x, self.date1904);
                boolean(format!("(NOT {c})"), err)
            }
            // The IS functions of an error are FALSE (TRUE for ISERROR).
            _ => {
                let x = self.sql(a)?;
                let ok = x.err.as_ref().map_or("TRUE".into(), |e| format!("({e}) IS NULL"));
                let test = match (name, x.kind) {
                    ("ISERROR", _) => return Ok(boolean(format!("(NOT ({ok}))"), None)),
                    ("ISNUMBER", Kind::Num) => match &x.other {
                        Some(o) => format!("NOT {}", o.is),
                        None => format!("{} IS NOT NULL", x.val),
                    },
                    ("ISTEXT", Kind::Text) => format!("{} IS NOT NULL", x.val),
                    ("ISTEXT", Kind::Num) if x.other.is_some() => {
                        return fail("열 식에서 숫자와 텍스트·논리값이 섞인 IF 결과에는 ISTEXT를 쓸 수 없습니다")
                    }
                    ("ISBLANK", _) if a.as_column().is_some() => format!("{} IS NULL", x.val),
                    _ => "FALSE".into(),
                };
                boolean(format!("({ok} AND {test})"), None)
            }
        })
    }
}

/// What a scaled number may be short of the digit it stands for: the last of
/// its 15 digits (`1.005*100` is 100.49999999999999 and rounds to 101).
fn slack(x: &str) -> String {
    format!("least({x} * 1e-15, 0.4)")
}

/// The position FIND or SEARCH gives: 0 is #VALUE!.
fn found(position: String, err: Option<String>) -> Sql {
    let bad = error_when(&format!("{position} = 0"), "#VALUE!");
    num(format!("CAST({position} AS DOUBLE)"), coalesce([err, bad]))
}
