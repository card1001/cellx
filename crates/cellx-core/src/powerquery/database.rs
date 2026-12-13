//! A CellX database connection draft from a Power Query database source
//! (`Sql.Database("server", "db")` and similar). The user adds the account and
//! password in the import dialog; the connection then goes through the same
//! connectors (and their read-only check) as one set up by hand.

use serde::Serialize;

use super::convert::QuerySource;

/// What the M code says about the connection. No user name or password.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DatabaseDraft {
    /// CellX connector kind: `sqlserver`, `postgres` or `mysql`.
    pub engine: &'static str,
    /// `host`, `host:port` or `host\instance`, as a CellX address takes it.
    pub server: String,
    pub database: String,
    pub query: String,
}

/// The draft for a database source; `Err` says why CellX cannot make one.
/// `None` for other sources.
pub fn database_draft(source: &QuerySource) -> Option<Result<DatabaseDraft, String>> {
    let QuerySource::Database { function, arguments, navigation, query } = source else { return None };
    Some(draft(function, arguments, navigation, query.as_deref()))
}

fn draft(
    function: &str,
    arguments: &[String],
    navigation: &[(String, String)],
    query: Option<&str>,
) -> Result<DatabaseDraft, String> {
    let engine = match function {
        "Sql.Database" | "Sql.Databases" => "sqlserver",
        "PostgreSQL.Database" => "postgres",
        "MySQL.Database" => "mysql",
        _ => return Err(format!("{function} 원본은 CellX DB 연결이 지원하지 않습니다")),
    };
    let field = |name: &str| navigation.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty());
    let server = arguments.first().map(|s| server_address(engine, s)).unwrap_or_default();
    if server.is_empty() {
        return Err("서버 이름이 M 코드에 글자로 적혀 있지 않습니다".into());
    }
    let database = arguments.get(1).map(String::as_str).or_else(|| field("Name")).unwrap_or("").to_string();
    if database.is_empty() {
        return Err("데이터베이스 이름이 M 코드에 글자로 적혀 있지 않습니다".into());
    }
    let query = match query.filter(|q| !q.trim().is_empty()) {
        Some(q) => q.to_string(),
        None => {
            let item = field("Item").ok_or_else(|| "M 코드에서 고른 표를 찾지 못했습니다".to_string())?;
            let table = match field("Schema") {
                Some(schema) => format!("{}.{}", quote(engine, schema), quote(engine, item)),
                None => quote(engine, item),
            };
            format!("SELECT * FROM {table}")
        }
    };
    Ok(DatabaseDraft { engine, server, database, query })
}

/// Power Query's server text (`tcp:host,1433`, `.\SQLEXPRESS`) as the host
/// part of a CellX address.
fn server_address(engine: &str, server: &str) -> String {
    let mut server = server.trim().to_string();
    if engine == "sqlserver" {
        if server.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("tcp:")) {
            server.drain(..4);
        }
        server = server.replacen(',', ":", 1).replace(' ', "");
        let end = server.find(['\\', ':']).unwrap_or(server.len());
        if server[..end] == *"." || server[..end].eq_ignore_ascii_case("(local)") {
            server.replace_range(..end, "localhost");
        }
    }
    // A URL, path or account in the server text is not a host name.
    if server.contains(['/', '@', '?', '#', ' ']) {
        return String::new();
    }
    server
}

fn quote(engine: &str, name: &str) -> String {
    match engine {
        "mysql" => format!("`{}`", name.replace('`', "``")),
        "sqlserver" => format!("[{}]", name.replace(']', "]]")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::powerquery::{convert_query, m::parse_section, ConvertContext};

    fn draft_of(m: &str) -> Result<DatabaseDraft, String> {
        let queries = parse_section(&format!("section Section1; shared Q = {m};")).unwrap();
        database_draft(&convert_query(&queries[0], &ConvertContext::default()).source).expect("a database source")
    }

    fn made(engine: &'static str, server: &str, database: &str, query: &str) -> DatabaseDraft {
        DatabaseDraft { engine, server: server.into(), database: database.into(), query: query.into() }
    }

    #[test]
    fn navigation_becomes_a_select_of_the_table() {
        assert_eq!(
            draft_of(r#"let Source = Sql.Database("tcp:srv,1433", "sales"), t = Source{[Schema="dbo",Item="Or]ders"]}[Data] in t"#),
            Ok(made("sqlserver", "srv:1433", "sales", "SELECT * FROM [dbo].[Or]]ders]"))
        );
        assert_eq!(
            draft_of(r#"let Source = PostgreSQL.Database("db.local:5433", "shop"), t = Source{[Schema="public",Item="a\b"]}[Data] in t"#),
            Ok(made("postgres", "db.local:5433", "shop", r#"SELECT * FROM "public"."a\b""#))
        );
        assert_eq!(
            draft_of(r#"let Source = MySQL.Database("m", "shop"), t = Source{[Schema="shop",Item="items"]}[Data] in t"#),
            Ok(made("mysql", "m", "shop", "SELECT * FROM `shop`.`items`"))
        );
        // The database picked from a server's list.
        assert_eq!(
            draft_of(r#"let Source = Sql.Databases(".\SQLEXPRESS"), d = Source{[Name="hr"]}[Data], t = d{[Schema="dbo",Item="staff"]}[Data] in t"#),
            Ok(made("sqlserver", r"localhost\SQLEXPRESS", "hr", "SELECT * FROM [dbo].[staff]"))
        );
    }

    #[test]
    fn a_query_option_is_used_as_written() {
        assert_eq!(
            draft_of(r#"let Source = Sql.Database("srv", "db", [Query="select a#(lf)from t", CommandTimeout=#duration(0,0,5,0)]) in Source"#),
            Ok(made("sqlserver", "srv", "db", "select a\nfrom t"))
        );
    }

    #[test]
    fn what_cannot_be_a_connection_says_why() {
        assert!(draft_of(r#"let Source = Oracle.Database("srv") in Source"#).unwrap_err().contains("Oracle.Database"));
        assert!(draft_of(r#"let Source = Sql.Database("srv", "db") in Source"#).unwrap_err().contains("표"));
        // A parameter instead of the server's name: "db" must not become the server.
        assert!(draft_of(r#"let Source = Sql.Database(Server, "db", [Query="select 1"]) in Source"#).unwrap_err().contains("서버"));
    }
}
