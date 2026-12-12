//! A folder of data files read as one source (Power Query "From Folder"): the
//! files of one folder whose names match a pattern.

use std::path::{Path, PathBuf};

use crate::error::{CellxError, Result};

/// More matched files than this is taken to be the wrong folder or pattern.
pub const MAX_FOLDER_FILES: usize = 1000;

/// Whether `name` matches `pattern`: `*` is any run of characters, `?` one
/// character, ASCII and other letters compare without case.
pub fn matches_pattern(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let n: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let (mut i, mut j) = (0, 0);
    // The last `*` and the name position it was tried at, to back up to.
    let mut star: Option<(usize, usize)> = None;
    while j < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if let Some((s, at)) = star {
            i = s + 1;
            j = at + 1;
            star = Some((s, at + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// Files a folder source reads: data files directly in the folder (not in its
/// subfolders). Hidden files and the lock files Office keeps beside an open
/// document (`~$…`) are not data.
pub fn is_folder_file(pattern: &str, name: &str) -> bool {
    if name.starts_with('.') || name.starts_with("~$") || !matches_pattern(pattern, name) {
        return false;
    }
    let path = Path::new(name);
    crate::data::is_spreadsheet(path)
        || path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["csv", "tsv", "txt", "parquet"].iter().any(|x| e.eq_ignore_ascii_case(x))
        })
}

/// The matching files of `folder`, ordered by name (without case).
pub fn folder_files(folder: &Path, pattern: &str) -> Result<Vec<PathBuf>> {
    let fail = |e: std::io::Error| CellxError::Bridge(format!("폴더를 읽을 수 없습니다: {e}"));
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_folder_file(pattern, &name) && entry.path().is_file() {
            files.push((name, entry.path()));
        }
    }
    if files.is_empty() {
        return Err(CellxError::Bridge(format!("폴더에 패턴 '{pattern}'에 맞는 데이터 파일이 없습니다")));
    }
    if files.len() > MAX_FOLDER_FILES {
        return Err(CellxError::Bridge(format!("맞는 파일이 {MAX_FOLDER_FILES}개를 넘습니다. 패턴을 좁혀 주세요")));
    }
    files.sort_by_key(|(name, _)| (name.to_lowercase(), name.clone()));
    Ok(files.into_iter().map(|(_, path)| path).collect())
}

/// Whether two column layouts of a folder source are the same: the same
/// column names, each still of the same kind. A new file with a decimal in a
/// whole-number column is not a change; text in a number column is.
pub fn same_layout(saved: &[(String, String)], now: &[(String, String)]) -> bool {
    fn kind(sql_type: &str) -> &str {
        let t = sql_type.split('(').next().unwrap_or(sql_type);
        match t {
            "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" | "HUGEINT" | "UTINYINT" | "USMALLINT"
            | "UINTEGER" | "UBIGINT" | "FLOAT" | "DOUBLE" | "DECIMAL" => "number",
            "DATE" | "TIMESTAMP" | "TIMESTAMP_NS" | "TIMESTAMP_MS" | "TIMESTAMP_S" => "date",
            other => other,
        }
    }
    saved.len() == now.len()
        && saved.iter().all(|(name, t)| {
            now.iter().any(|(n, u)| n.eq_ignore_ascii_case(name) && kind(t) == kind(u))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_names() {
        assert!(matches_pattern("*.csv", "A.CSV"));
        assert!(matches_pattern("매출_*.xlsx", "매출_2026-01.xlsx"));
        assert!(matches_pattern("m?.csv", "m1.csv"));
        assert!(matches_pattern("*a*b", "xxaxxbab"));
        assert!(!matches_pattern("*.csv", "a.csv.bak"));
        assert!(!matches_pattern("m?.csv", "m10.csv"));
        assert!(!is_folder_file("*", "~$book.xlsx"));
        assert!(!is_folder_file("*", ".hidden.csv"));
        assert!(!is_folder_file("*", "notes.docx"));
        assert!(is_folder_file("*", "data.parquet"));
    }

    #[test]
    fn layout_compares_names_and_kinds() {
        let cols = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let saved = cols(&[("a", "BIGINT"), ("b", "VARCHAR")]);
        assert!(same_layout(&saved, &cols(&[("B", "VARCHAR"), ("a", "DOUBLE")])));
        assert!(!same_layout(&saved, &cols(&[("a", "VARCHAR"), ("b", "VARCHAR")])));
        assert!(!same_layout(&saved, &cols(&[("a", "BIGINT")])));
        assert!(!same_layout(&saved, &cols(&[("a", "BIGINT"), ("c", "VARCHAR")])));
    }
}
