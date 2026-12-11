//! A parser for the part of the Power Query formula language (M) that the
//! query editor writes: a `section` document of `shared` queries, each usually
//! a `let … in …` expression whose steps call `Table.*` functions.
//!
//! It is not a full M implementation. It parses expressions into a small tree
//! that the converter (`convert.rs`) pattern-matches; constructs it does not
//! know make the whole query fail to parse, and the converter then reports the
//! query as not convertible with its M code.

use std::fmt;

/// One `shared` member of a section document.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedQuery {
    pub name: String,
    /// The member's M source text as written (without `shared Name =` and `;`).
    pub code: String,
    /// The parsed expression, or the parse error.
    pub expr: std::result::Result<Expr, ParseError>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Ident(String),
    Text(String),
    Number(f64),
    Logical(bool),
    Null,
    List(Vec<Expr>),
    Record(Vec<(String, Expr)>),
    /// `f(a, b)`.
    Call(Box<Expr>, Vec<Expr>),
    /// `base[Field]`, or `[Field]` (base `None`, the `_` of an `each`).
    Field(Option<Box<Expr>>, String),
    /// `base{index}`, as in `Source{[Name="Table1"]}`.
    Item(Box<Expr>, Box<Expr>),
    /// `each body`.
    Each(Box<Expr>),
    /// `(params) => body`.
    Function(Vec<String>, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Negate(Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Let(Vec<LetBinding>, Box<Expr>),
    /// `type text`, `type nullable number`: the type's name (`text`, `number`, …).
    Type(String),
    Try(Box<Expr>, Option<Box<Expr>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LetBinding {
    pub name: String,
    pub expr: Expr,
    /// The binding's source text, for showing a step that cannot be converted.
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Concat,
    Coalesce,
    Meta,
    Is,
    As,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    /// Byte offset in the parsed text.
    pub offset: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (위치 {})", self.message, self.offset)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Text(String),
    Number(f64),
    /// `[Name]` with no `=` inside: a field access (or implicit `_[Name]`).
    FieldName(String),
    Punct(&'static str),
    Eof,
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
}

const PUNCTS: [&str; 22] = [
    "=>", "<=", ">=", "<>", "??", "...", "..", "=", "<", ">", "+", "-", "*", "/", "&", ",", ";",
    "(", ")", "{", "}", "?",
];

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError {
            message: message.into(),
            offset: self.pos,
        }
    }

    fn skip_trivia(&mut self) -> std::result::Result<(), ParseError> {
        loop {
            let rest = self.rest();
            let trimmed = rest.trim_start();
            self.pos += rest.len() - trimmed.len();
            if trimmed.starts_with("//") {
                self.pos += trimmed.find('\n').unwrap_or(trimmed.len());
            } else if trimmed.starts_with("/*") {
                let end = trimmed[2..]
                    .find("*/")
                    .ok_or_else(|| self.error("주석이 닫히지 않았습니다"))?;
                self.pos += end + 4;
            } else {
                return Ok(());
            }
        }
    }

    /// Reads a text literal starting at the opening quote of `self.rest()`.
    fn text_literal(&mut self) -> std::result::Result<String, ParseError> {
        let bytes = self.src.as_bytes();
        let start = self.pos;
        let mut i = self.pos + 1;
        let mut out = String::new();
        loop {
            let Some(rel) = self.src[i..].find(['"', '#']) else {
                self.pos = start;
                return Err(self.error("텍스트가 닫히지 않았습니다"));
            };
            out.push_str(&self.src[i..i + rel]);
            i += rel;
            if bytes[i] == b'"' {
                if bytes.get(i + 1) == Some(&b'"') {
                    out.push('"');
                    i += 2;
                } else {
                    self.pos = i + 1;
                    return Ok(out);
                }
            } else if self.src[i..].starts_with("#(") {
                // Escapes: #(cr), #(lf), #(tab), #(#), #(000D) and lists like #(cr,lf).
                let close = self.src[i..]
                    .find(')')
                    .ok_or_else(|| self.error("이스케이프가 닫히지 않았습니다"))?;
                for part in self.src[i + 2..i + close].split(',') {
                    match part.trim() {
                        "cr" => out.push('\r'),
                        "lf" => out.push('\n'),
                        "tab" => out.push('\t'),
                        "#" => out.push('#'),
                        hex => {
                            let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
                            out.push(ch.ok_or_else(|| {
                                self.error(format!("알 수 없는 이스케이프: {hex}"))
                            })?);
                        }
                    }
                }
                i += close + 1;
            } else {
                out.push('#');
                i += 1;
            }
        }
    }

    fn next(&mut self) -> std::result::Result<Tok, ParseError> {
        self.skip_trivia()?;
        let rest = self.rest();
        let Some(c) = rest.chars().next() else {
            return Ok(Tok::Eof);
        };
        if c == '"' {
            return self.text_literal().map(Tok::Text);
        }
        if rest.starts_with("#\"") {
            self.pos += 1;
            return self.text_literal().map(Tok::Ident);
        }
        if c == '[' {
            if let Some(name) = self.field_name() {
                return Ok(Tok::FieldName(name));
            }
            self.pos += 1;
            return Ok(Tok::Punct("["));
        }
        if c == ']' {
            self.pos += 1;
            return Ok(Tok::Punct("]"));
        }
        if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|d: char| d.is_ascii_digit())) {
            return self.number();
        }
        if c.is_alphabetic() || c == '_' || c == '#' {
            // `#date`, `#table`, … are identifiers too. Dotted names such as
            // `Table.SelectRows` and `Int64.Type` stay one identifier.
            let mut end = c.len_utf8();
            let chars: Vec<(usize, char)> = rest.char_indices().collect();
            let mut k = 1;
            while k < chars.len() {
                let (at, ch) = chars[k];
                if ch.is_alphanumeric() || ch == '_' {
                    end = at + ch.len_utf8();
                    k += 1;
                } else if ch == '.'
                    && chars
                        .get(k + 1)
                        .is_some_and(|&(_, n)| n.is_alphabetic() || n == '_')
                {
                    k += 1;
                } else {
                    break;
                }
            }
            self.pos += end;
            return Ok(Tok::Ident(rest[..end].to_string()));
        }
        for punct in PUNCTS {
            if rest.starts_with(punct) {
                self.pos += punct.len();
                return Ok(Tok::Punct(punct));
            }
        }
        Err(self.error(format!("알 수 없는 문자: {c}")))
    }

    fn number(&mut self) -> std::result::Result<Tok, ParseError> {
        let rest = self.rest();
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            let len = hex
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(hex.len());
            let value = i64::from_str_radix(&hex[..len], 16)
                .map_err(|_| self.error("숫자가 올바르지 않습니다"))?;
            self.pos += 2 + len;
            return Ok(Tok::Number(value as f64));
        }
        let bytes = rest.as_bytes();
        let mut i = 0;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            let mut j = i + 1;
            if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
                j += 1;
            }
            if j < bytes.len() && bytes[j].is_ascii_digit() {
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
            }
        }
        let value = rest[..i]
            .parse::<f64>()
            .map_err(|_| self.error("숫자가 올바르지 않습니다"))?;
        self.pos += i;
        Ok(Tok::Number(value))
    }

    /// `[Unit Price]` or `[#"Unit Price"]`: a bracket holding one generalized
    /// identifier. Anything else (`[Name="x"]`, `[]`) is a record and returns None.
    fn field_name(&mut self) -> Option<String> {
        let rest = self.rest();
        let inner = &rest[1..];
        let trimmed = inner.trim_start();
        let lead = inner.len() - trimmed.len();
        let (name, used) = if trimmed.starts_with("#\"") {
            let mut sub = Lexer {
                src: trimmed,
                pos: 1,
            };
            let name = sub.text_literal().ok()?;
            (name, sub.pos)
        } else {
            let end = trimmed
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ' ' || c == '.'))?;
            let name = trimmed[..end].trim_end();
            if name.is_empty() {
                return None;
            }
            (name.to_string(), end)
        };
        let after = &trimmed[used..];
        let after_trim = after.trim_start();
        if !after_trim.starts_with(']') {
            return None;
        }
        self.pos += 1 + lead + used + (after.len() - after_trim.len()) + 1;
        Some(name)
    }
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    tok: Tok,
    /// Byte offset where `tok` starts.
    tok_start: usize,
}

type PResult<T> = std::result::Result<T, ParseError>;

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> PResult<Self> {
        let mut lexer = Lexer { src, pos: 0 };
        lexer.skip_trivia()?;
        let tok_start = lexer.pos;
        let tok = lexer.next()?;
        Ok(Self {
            lexer,
            tok,
            tok_start,
        })
    }

    fn advance(&mut self) -> PResult<Tok> {
        self.lexer.skip_trivia()?;
        let start = self.lexer.pos;
        let next = self.lexer.next()?;
        self.tok_start = start;
        Ok(std::mem::replace(&mut self.tok, next))
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError {
            message: message.into(),
            offset: self.tok_start,
        }
    }

    fn is_punct(&self, p: &str) -> bool {
        matches!(&self.tok, Tok::Punct(q) if *q == p)
    }

    fn is_keyword(&self, word: &str) -> bool {
        matches!(&self.tok, Tok::Ident(name) if name == word)
    }

    fn expect_punct(&mut self, p: &str) -> PResult<()> {
        if self.is_punct(p) {
            self.advance()?;
            Ok(())
        } else {
            Err(self.error(format!("'{p}'가 와야 합니다")))
        }
    }

    fn expect_keyword(&mut self, word: &str) -> PResult<()> {
        if self.is_keyword(word) {
            self.advance()?;
            Ok(())
        } else {
            Err(self.error(format!("'{word}'가 와야 합니다")))
        }
    }

    fn name(&mut self) -> PResult<String> {
        match self.advance()? {
            Tok::Ident(name) => Ok(name),
            _ => Err(self.error("이름이 와야 합니다")),
        }
    }

    fn expr(&mut self) -> PResult<Expr> {
        if self.is_keyword("let") {
            return self.let_expr();
        }
        if self.is_keyword("if") {
            self.advance()?;
            let cond = self.expr()?;
            self.expect_keyword("then")?;
            let then = self.expr()?;
            self.expect_keyword("else")?;
            let other = self.expr()?;
            return Ok(Expr::If(Box::new(cond), Box::new(then), Box::new(other)));
        }
        if self.is_keyword("each") {
            self.advance()?;
            return Ok(Expr::Each(Box::new(self.expr()?)));
        }
        if self.is_keyword("try") {
            self.advance()?;
            let body = self.expr()?;
            let otherwise = if self.is_keyword("otherwise") {
                self.advance()?;
                Some(Box::new(self.expr()?))
            } else {
                None
            };
            return Ok(Expr::Try(Box::new(body), otherwise));
        }
        if self.is_keyword("error") {
            self.advance()?;
            let value = self.expr()?;
            return Ok(Expr::Call(
                Box::new(Expr::Ident("error".into())),
                vec![value],
            ));
        }
        if self.is_punct("(") {
            if let Some(function) = self.try_function()? {
                return Ok(function);
            }
        }
        self.binary(0)
    }

    /// `(a, b) => body` or `(a as text) as number => body`. Returns None (and
    /// leaves the parser untouched) when the parenthesis is not a function.
    fn try_function(&mut self) -> PResult<Option<Expr>> {
        let saved = (self.lexer.pos, self.tok.clone(), self.tok_start);
        let restore = |p: &mut Self, saved: (usize, Tok, usize)| {
            p.lexer.pos = saved.0;
            p.tok = saved.1;
            p.tok_start = saved.2;
        };
        self.advance()?;
        let mut params = Vec::new();
        while !self.is_punct(")") {
            if self.is_keyword("optional") {
                self.advance()?;
            }
            let Tok::Ident(name) = self.tok.clone() else {
                restore(self, saved);
                return Ok(None);
            };
            self.advance()?;
            params.push(name);
            if self.is_keyword("as") {
                self.advance()?;
                self.type_name()?;
            }
            if self.is_punct(",") {
                self.advance()?;
            } else if !self.is_punct(")") {
                restore(self, saved);
                return Ok(None);
            }
        }
        self.advance()?;
        if self.is_keyword("as") {
            self.advance()?;
            self.type_name()?;
        }
        if !self.is_punct("=>") {
            restore(self, saved);
            return Ok(None);
        }
        self.advance()?;
        let body = self.expr()?;
        Ok(Some(Expr::Function(params, Box::new(body))))
    }

    fn let_expr(&mut self) -> PResult<Expr> {
        self.expect_keyword("let")?;
        let mut bindings = Vec::new();
        loop {
            let start = self.tok_start;
            let name = self.name()?;
            self.expect_punct("=")?;
            let expr = self.expr()?;
            let code = self.lexer.src[start..self.tok_start].trim_end().to_string();
            bindings.push(LetBinding { name, expr, code });
            if self.is_punct(",") {
                self.advance()?;
            } else {
                break;
            }
        }
        self.expect_keyword("in")?;
        let body = self.expr()?;
        Ok(Expr::Let(bindings, Box::new(body)))
    }

    fn binary_op(&self) -> Option<(BinaryOp, u8)> {
        let op = match &self.tok {
            Tok::Ident(word) => match word.as_str() {
                "or" => (BinaryOp::Or, 1),
                "and" => (BinaryOp::And, 2),
                "is" => (BinaryOp::Is, 3),
                "as" => (BinaryOp::As, 4),
                "meta" => (BinaryOp::Meta, 9),
                _ => return None,
            },
            Tok::Punct(p) => match *p {
                "??" => (BinaryOp::Coalesce, 0),
                "=" => (BinaryOp::Equal, 5),
                "<>" => (BinaryOp::NotEqual, 5),
                "<" => (BinaryOp::Less, 6),
                "<=" => (BinaryOp::LessEqual, 6),
                ">" => (BinaryOp::Greater, 6),
                ">=" => (BinaryOp::GreaterEqual, 6),
                "+" => (BinaryOp::Add, 7),
                "-" => (BinaryOp::Subtract, 7),
                "&" => (BinaryOp::Concat, 7),
                "*" => (BinaryOp::Multiply, 8),
                "/" => (BinaryOp::Divide, 8),
                _ => return None,
            },
            _ => return None,
        };
        Some(op)
    }

    fn binary(&mut self, min: u8) -> PResult<Expr> {
        let mut left = self.unary()?;
        while let Some((op, prec)) = self.binary_op() {
            if prec < min {
                break;
            }
            self.advance()?;
            let right = if matches!(op, BinaryOp::Is | BinaryOp::As) {
                Expr::Type(self.type_name()?)
            } else {
                self.binary(prec + 1)?
            };
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> PResult<Expr> {
        if self.is_keyword("not") {
            self.advance()?;
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.is_punct("-") {
            self.advance()?;
            return Ok(match self.unary()? {
                Expr::Number(n) => Expr::Number(-n),
                other => Expr::Negate(Box::new(other)),
            });
        }
        if self.is_punct("+") {
            self.advance()?;
            return self.unary();
        }
        if self.is_keyword("type") {
            self.advance()?;
            return Ok(Expr::Type(self.type_name()?));
        }
        let primary = self.primary()?;
        self.postfix(primary)
    }

    /// A type after `type`, `as` or `is`: `text`, `nullable number`,
    /// `Int64.Type`, `table [A = text]`, `{text}`. Returns the base name; the
    /// structure of table and record types is skipped.
    fn type_name(&mut self) -> PResult<String> {
        if self.is_keyword("nullable") {
            self.advance()?;
        }
        match self.tok.clone() {
            Tok::Ident(name) => {
                self.advance()?;
                if name == "table" || name == "record" || name == "function" {
                    if self.is_punct("[")
                        || matches!(self.tok, Tok::FieldName(_))
                        || self.is_punct("(")
                    {
                        self.primary()?;
                    }
                }
                Ok(name)
            }
            Tok::Punct("[") | Tok::Punct("{") | Tok::FieldName(_) => {
                self.primary()?;
                Ok("record".into())
            }
            _ => Err(self.error("형식이 와야 합니다")),
        }
    }

    fn postfix(&mut self, mut expr: Expr) -> PResult<Expr> {
        loop {
            if self.is_punct("(") {
                self.advance()?;
                let args = self.list_items(")")?;
                expr = Expr::Call(Box::new(expr), args);
            } else if let Tok::FieldName(name) = self.tok.clone() {
                self.advance()?;
                expr = Expr::Field(Some(Box::new(expr)), name);
            } else if self.is_punct("{") {
                self.advance()?;
                let index = self.expr()?;
                self.expect_punct("}")?;
                expr = Expr::Item(Box::new(expr), Box::new(index));
            } else if self.is_punct("?") {
                // Optional access (`[A]?`, `x{0}?`) behaves the same here.
                self.advance()?;
            } else {
                return Ok(expr);
            }
        }
    }

    fn list_items(&mut self, close: &str) -> PResult<Vec<Expr>> {
        let mut items = Vec::new();
        while !self.is_punct(close) {
            let item = self.expr()?;
            if self.is_punct("..") {
                // A range `{1..10}`: kept as a call so the converter can reject it.
                self.advance()?;
                let end = self.expr()?;
                items.push(Expr::Call(
                    Box::new(Expr::Ident("..".into())),
                    vec![item, end],
                ));
            } else {
                items.push(item);
            }
            if self.is_punct(",") {
                self.advance()?;
            } else if !self.is_punct(close) {
                return Err(self.error(format!("',' 또는 '{close}'가 와야 합니다")));
            }
        }
        self.advance()?;
        Ok(items)
    }

    fn primary(&mut self) -> PResult<Expr> {
        match self.advance()? {
            Tok::Number(n) => Ok(Expr::Number(n)),
            Tok::Text(text) => Ok(Expr::Text(text)),
            Tok::FieldName(name) => Ok(Expr::Field(None, name)),
            Tok::Ident(name) => Ok(match name.as_str() {
                "null" => Expr::Null,
                "true" => Expr::Logical(true),
                "false" => Expr::Logical(false),
                _ => Expr::Ident(name),
            }),
            Tok::Punct("(") => {
                let inner = self.expr()?;
                self.expect_punct(")")?;
                Ok(inner)
            }
            Tok::Punct("{") => Ok(Expr::List(self.list_items("}")?)),
            Tok::Punct("[") => {
                let mut fields = Vec::new();
                while !self.is_punct("]") {
                    let name = match self.advance()? {
                        Tok::Ident(name) | Tok::Text(name) => name,
                        _ => return Err(self.error("레코드 필드 이름이 와야 합니다")),
                    };
                    // Generalized names such as `[Data Type = …]` take several words.
                    let mut name = name;
                    while let Tok::Ident(more) = self.tok.clone() {
                        self.advance()?;
                        name = format!("{name} {more}");
                    }
                    self.expect_punct("=")?;
                    let value = self.expr()?;
                    fields.push((name, value));
                    if self.is_punct(",") {
                        self.advance()?;
                    } else if !self.is_punct("]") {
                        return Err(self.error("',' 또는 ']'가 와야 합니다"));
                    }
                }
                self.advance()?;
                Ok(Expr::Record(fields))
            }
            Tok::Eof => Err(self.error("식이 끝나지 않았습니다")),
            Tok::Punct(p) => Err(self.error(format!("예상하지 못한 '{p}'"))),
        }
    }
}

/// Parses one M expression (a whole query body).
pub fn parse_expression(src: &str) -> PResult<Expr> {
    let mut parser = Parser::new(src)?;
    let expr = parser.expr()?;
    if parser.tok != Tok::Eof {
        return Err(parser.error("식 뒤에 남은 내용이 있습니다"));
    }
    Ok(expr)
}

/// Splits a section document (`section Section1; shared A = …; shared B = …;`)
/// into its shared members and parses each one. A member that fails to parse
/// keeps its code and the error; only a malformed section header or member
/// boundary fails the whole document.
pub fn parse_section(src: &str) -> PResult<Vec<SharedQuery>> {
    let src = src.trim_start_matches('\u{feff}');
    let mut parser = Parser::new(src)?;
    // Section attributes such as `[Version = "1.0"]` may precede `section`.
    if parser.is_punct("[") {
        parser.primary()?;
    }
    parser.expect_keyword("section")?;
    if let Tok::Ident(_) = parser.tok {
        parser.advance()?;
    }
    parser.expect_punct(";")?;
    let mut queries = Vec::new();
    while parser.tok != Tok::Eof {
        if parser.is_punct("[") {
            parser.primary()?; // member attributes
        }
        if parser.is_keyword("shared") {
            parser.advance()?;
        }
        let name = parser.name()?;
        if !parser.is_punct("=") {
            return Err(parser.error("'='가 와야 합니다"));
        }
        let code_start = parser.lexer.pos;
        let end = member_end(src, code_start)
            .ok_or_else(|| parser.error("';'로 끝나지 않는 멤버가 있습니다"))?;
        let code = src[code_start..end].trim().to_string();
        let expr = parse_expression(&code);
        queries.push(SharedQuery { name, code, expr });
        parser.lexer.pos = end + 1;
        parser.lexer.skip_trivia()?;
        parser.tok_start = parser.lexer.pos;
        parser.tok = parser.lexer.next()?;
    }
    Ok(queries)
}

/// The byte offset of the `;` that ends a member starting at `start`, skipping
/// semicolons inside text, quoted names and comments.
fn member_end(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        if bytes.get(i + 1) == Some(&b'"') {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i += 1;
            }
            b';' => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Vec<Expr>) -> Expr {
        Expr::Call(Box::new(Expr::Ident(name.into())), args)
    }

    #[test]
    fn parses_generated_let_query() {
        let src = r#"let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    #"Changed Type" = Table.TransformColumnTypes(Source,{{"Unit Price", type number}, {"Qty", Int64.Type}}),
    #"Filtered Rows" = Table.SelectRows(#"Changed Type", each [Unit Price] > 10 and [Region] <> null)
in
    #"Filtered Rows""#;
        let Expr::Let(bindings, body) = parse_expression(src).unwrap() else {
            panic!("not a let")
        };
        assert_eq!(bindings.len(), 3);
        assert_eq!(bindings[1].name, "Changed Type");
        assert!(bindings[1]
            .code
            .starts_with("#\"Changed Type\" = Table.TransformColumnTypes"));
        assert_eq!(*body, Expr::Ident("Filtered Rows".into()));
        assert_eq!(
            bindings[0].expr,
            Expr::Field(
                Some(Box::new(Expr::Item(
                    Box::new(call("Excel.CurrentWorkbook", vec![])),
                    Box::new(Expr::Record(vec![(
                        "Name".into(),
                        Expr::Text("Sales".into())
                    )]))
                ))),
                "Content".into()
            )
        );
        let Expr::Call(_, args) = &bindings[1].expr else {
            panic!()
        };
        assert_eq!(
            args[1],
            Expr::List(vec![
                Expr::List(vec![
                    Expr::Text("Unit Price".into()),
                    Expr::Type("number".into())
                ]),
                Expr::List(vec![
                    Expr::Text("Qty".into()),
                    Expr::Ident("Int64.Type".into())
                ]),
            ])
        );
        let Expr::Call(_, args) = &bindings[2].expr else {
            panic!()
        };
        let Expr::Each(body) = &args[1] else { panic!() };
        let Expr::Binary(BinaryOp::And, left, right) = body.as_ref() else {
            panic!("{body:?}")
        };
        assert_eq!(
            **left,
            Expr::Binary(
                BinaryOp::Greater,
                Box::new(Expr::Field(None, "Unit Price".into())),
                Box::new(Expr::Number(10.0))
            )
        );
        assert_eq!(
            **right,
            Expr::Binary(
                BinaryOp::NotEqual,
                Box::new(Expr::Field(None, "Region".into())),
                Box::new(Expr::Null)
            )
        );
    }

    #[test]
    fn parses_text_escapes_comments_and_functions() {
        assert_eq!(
            parse_expression(r#""a""b#(cr,lf)c#(0041)""#).unwrap(),
            Expr::Text("a\"b\r\ncA".into())
        );
        assert_eq!(
            parse_expression("/* x */ 1 // y\n").unwrap(),
            Expr::Number(1.0)
        );
        assert_eq!(
            parse_expression("(x as number) as number => x * 2").unwrap(),
            Expr::Function(
                vec!["x".into()],
                Box::new(Expr::Binary(
                    BinaryOp::Multiply,
                    Box::new(Expr::Ident("x".into())),
                    Box::new(Expr::Number(2.0))
                ))
            )
        );
        assert_eq!(
            parse_expression("(1 + 2) * 3").unwrap(),
            Expr::Binary(
                BinaryOp::Multiply,
                Box::new(Expr::Binary(
                    BinaryOp::Add,
                    Box::new(Expr::Number(1.0)),
                    Box::new(Expr::Number(2.0))
                )),
                Box::new(Expr::Number(3.0))
            )
        );
        assert_eq!(
            parse_expression("[#\"a]b\"]").unwrap(),
            Expr::Field(None, "a]b".into())
        );
        assert_eq!(
            parse_expression("type nullable text").unwrap(),
            Expr::Type("text".into())
        );
        assert!(matches!(
            parse_expression("if [a] = 1 then \"x\" else null").unwrap(),
            Expr::If(..)
        ));
        assert!(parse_expression("Table.SelectRows(").is_err());
    }

    #[test]
    fn splits_section_members() {
        let src = "\u{feff}section Section1;\r\n\r\nshared Sales = let\r\n    Source = \"a;b\" // ;\r\nin\r\n    Source;\r\n\r\nshared #\"My Query\" = Table.Broken(;\r\nshared Count = 3;";
        let queries = parse_section(src).unwrap();
        assert_eq!(queries.len(), 3);
        assert_eq!(queries[0].name, "Sales");
        assert!(matches!(queries[0].expr, Ok(Expr::Let(..))));
        assert_eq!(queries[1].name, "My Query");
        assert!(queries[1].expr.is_err());
        assert_eq!(queries[1].code, "Table.Broken(");
        assert_eq!(queries[2].expr, Ok(Expr::Number(3.0)));
    }
}
