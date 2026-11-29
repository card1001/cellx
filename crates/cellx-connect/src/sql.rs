//! Checks on the query a user types for a database connection.
//!
//! The real guard is the database: queries run in a read-only transaction
//! (PostgreSQL, MySQL) with a statement timeout. This check only catches what
//! the user can be told about before connecting: an empty query, several
//! statements, or one that is not a query at all.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadQueryError {
    Empty,
    SeveralStatements,
    NotAQuery(String),
}

impl fmt::Display for ReadQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadQueryError::Empty => f.write_str("쿼리가 비어 있습니다"),
            ReadQueryError::SeveralStatements => f.write_str("쿼리는 한 문장만 쓸 수 있습니다 (세미콜론으로 나눈 여러 문장 불가)"),
            ReadQueryError::NotAQuery(word) => write!(f, "조회 쿼리(SELECT, WITH, VALUES, TABLE)만 실행합니다: {word}"),
        }
    }
}

impl std::error::Error for ReadQueryError {}

/// The query without trailing semicolons, if it is one read-only statement.
pub fn check_read_query(query: &str) -> Result<String, ReadQueryError> {
    let trimmed = query.trim().trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    if code_only(trimmed).trim().is_empty() {
        return Err(ReadQueryError::Empty);
    }
    let code = code_only(trimmed);
    if code.contains(';') {
        return Err(ReadQueryError::SeveralStatements);
    }
    let first = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .find(|w| !w.is_empty())
        .unwrap_or("")
        .to_ascii_uppercase();
    if !matches!(first.as_str(), "SELECT" | "WITH" | "VALUES" | "TABLE") {
        return Err(ReadQueryError::NotAQuery(first));
    }
    Ok(trimmed.to_string())
}

/// MySQL's `SELECT … INTO OUTFILE` / `INTO DUMPFILE`, which writes a file on the server.
pub(crate) fn mentions_server_file_output(query: &str) -> bool {
    let words: Vec<String> = code_only(query)
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_uppercase())
        .collect();
    words.windows(2).any(|w| w[0] == "INTO" && (w[1] == "OUTFILE" || w[1] == "DUMPFILE"))
}

/// The query with string literals, quoted names and comments blanked out, so
/// a `;` or keyword inside them is not mistaken for code.
fn code_only(query: &str) -> String {
    let chars: Vec<char> = query.chars().collect();
    let mut out = String::with_capacity(query.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '-' && next == Some('-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            out.push(' ');
        } else if c == '/' && next == Some('*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
            out.push(' ');
        } else if c == '\'' || c == '"' || c == '`' {
            i += 1;
            while i < chars.len() {
                if chars[i] == c {
                    // A doubled quote is the quote character itself.
                    if chars.get(i + 1) == Some(&c) {
                        i += 2;
                        continue;
                    }
                    break;
                }
                if chars[i] == '\\' && c == '\'' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            out.push_str(" '' ");
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_one_query_and_drops_trailing_semicolons() {
        assert_eq!(check_read_query("  select 1;; \n").unwrap(), "select 1");
        assert!(check_read_query("WITH t AS (SELECT 1) SELECT * FROM t").is_ok());
        assert!(check_read_query("-- 이번 달\nSELECT ';' AS x, \"a;b\" FROM t /* ; */").is_ok());
        assert!(check_read_query("select 'it''s; fine'").is_ok());
    }

    #[test]
    fn refuses_several_statements_and_non_queries() {
        assert_eq!(check_read_query("select 1; drop table t"), Err(ReadQueryError::SeveralStatements));
        assert_eq!(check_read_query("  ;  "), Err(ReadQueryError::Empty));
        assert_eq!(check_read_query("-- only a comment"), Err(ReadQueryError::Empty));
        assert!(matches!(check_read_query("DELETE FROM t"), Err(ReadQueryError::NotAQuery(w)) if w == "DELETE"));
        assert!(matches!(check_read_query("/* x */ update t set a = 1"), Err(ReadQueryError::NotAQuery(_))));
    }

    #[test]
    fn finds_server_file_output_outside_strings() {
        assert!(mentions_server_file_output("select 1 into  outfile '/tmp/x'"));
        assert!(mentions_server_file_output("SELECT a INTO\nDUMPFILE 'x' FROM t"));
        assert!(!mentions_server_file_output("select 'into outfile' as note"));
        assert!(!mentions_server_file_output("select a into @v from t"));
    }
}
