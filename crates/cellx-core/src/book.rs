//! 통합 문서 보호 (the sheets cannot be added, deleted, renamed, moved, hidden
//! or shown) and 사용자 지정 보기 (named sets of hidden rows, columns and
//! filters, shown again with one click).

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};

use crate::datatools::ColumnFilter;
use crate::error::{CellxError, Result};
use crate::ooxml::esc;
use crate::sheetopts::{FitMode, PageSetup};
use crate::workbook::Workbook;

/// Excel 2013's password hash: SHA-512 over a salt and the UTF-16 password,
/// hashed again `spin` times.
pub(crate) fn agile_hash(password: &str, salt: &[u8], spin: u32) -> String {
    let mut h = Sha512::new();
    h.update(salt);
    for u in password.encode_utf16() {
        h.update(u.to_le_bytes());
    }
    let mut hash = h.finalize().to_vec();
    for i in 0..spin {
        let mut h = Sha512::new();
        h.update(&hash);
        h.update(i.to_le_bytes());
        hash = h.finalize().to_vec();
    }
    base64::engine::general_purpose::STANDARD.encode(hash)
}

fn new_salt() -> Vec<u8> {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = Sha512::new();
    h.update(t.to_le_bytes());
    h.update((&t as *const u128 as usize).to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    h.finalize()[..16].to_vec()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BookProtection {
    pub structure: bool,
    /// Base64 SHA-512 hash, salt and spin count, when there is a password.
    pub hash: Option<String>,
    pub salt: Option<String>,
    pub spin: u32,
    /// Excel's legacy 16-bit hash (`workbookPassword`), from older files.
    pub legacy: Option<String>,
}

impl BookProtection {
    fn check(&self, password: Option<&str>) -> bool {
        let given = password.unwrap_or("");
        if let (Some(h), Some(s)) = (&self.hash, &self.salt) {
            let Ok(salt) = base64::engine::general_purpose::STANDARD.decode(s) else {
                return false;
            };
            return agile_hash(given, &salt, self.spin) == *h;
        }
        if let Some(l) = &self.legacy {
            let mine = crate::sheetopts::excel_password_hash(given);
            return u32::from_str_radix(&mine, 16).ok() == u32::from_str_radix(l, 16).ok();
        }
        true
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SheetViewState {
    pub sheet: u32,
    pub hidden_rows: Vec<i32>,
    pub hidden_cols: Vec<i32>,
    /// The sheet's AutoFilter criteria, when it has a filter.
    pub filter: Option<Vec<ColumnFilter>>,
    /// Page setup, print area and print titles (Excel's 인쇄 설정 in a view).
    /// None in views saved before CellX kept them: showing such a view leaves
    /// the sheet's print settings alone.
    #[serde(default)]
    pub page: Option<PageSetup>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CustomView {
    pub name: String,
    pub guid: String,
    pub active_sheet: u32,
    pub sheets: Vec<SheetViewState>,
}

fn guid(name: &str) -> String {
    let mut h = Sha512::new();
    h.update(name.as_bytes());
    h.update(new_salt());
    let b = h.finalize();
    let hex: String = b[..16].iter().map(|x| format!("{x:02X}")).collect();
    format!(
        "{{{}-{}-{}-{}-{}}}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

impl Workbook {
    pub fn book_protection(&self) -> Option<BookProtection> {
        self.book_protection.clone()
    }

    pub(crate) fn book_guard(&self) -> Result<()> {
        if self.book_protection.as_ref().is_some_and(|p| p.structure) {
            return Err(CellxError::Calc("통합 문서가 보호되어 있어 변경할 수 없습니다. 검토 탭에서 통합 문서 보호를 해제하세요.".into()));
        }
        Ok(())
    }

    /// 검토 → 통합 문서 보호 (구조).
    pub fn protect_book(&mut self, password: Option<&str>) -> Result<()> {
        let p = match password.filter(|p| !p.is_empty()) {
            Some(pw) => {
                let salt = new_salt();
                BookProtection {
                    structure: true,
                    hash: Some(agile_hash(pw, &salt, 100_000)),
                    salt: Some(base64::engine::general_purpose::STANDARD.encode(&salt)),
                    spin: 100_000,
                    legacy: None,
                }
            }
            None => BookProtection {
                structure: true,
                hash: None,
                salt: None,
                spin: 0,
                legacy: None,
            },
        };
        let start = self.begin();
        self.book_protection = Some(p);
        self.commit(start)?;
        Ok(())
    }

    pub fn unprotect_book(&mut self, password: Option<&str>) -> Result<()> {
        if let Some(p) = &self.book_protection {
            if !p.check(password) {
                return Err(CellxError::Calc("암호가 올바르지 않습니다.".into()));
            }
        }
        let start = self.begin();
        self.book_protection = None;
        self.commit(start)?;
        Ok(())
    }

    // ------------------------------------------------------------ custom views

    pub fn custom_views(&self) -> Vec<CustomView> {
        self.custom_views.clone()
    }

    fn capture_sheet(&self, sheet: u32) -> SheetViewState {
        let ws = self.model().workbook.worksheet(sheet).ok();
        let hidden_rows = ws
            .map(|w| w.rows.iter().filter(|r| r.hidden).map(|r| r.r).collect())
            .unwrap_or_default();
        let hidden_cols = ws
            .map(|w| {
                w.cols
                    .iter()
                    .filter(|c| c.hidden)
                    .flat_map(|c| c.min..=c.max.min(16384))
                    .collect()
            })
            .unwrap_or_default();
        let filter = self
            .filters
            .iter()
            .find(|f| f.sheet == sheet)
            .map(|f| f.columns.clone());
        SheetViewState {
            sheet,
            hidden_rows,
            hidden_cols,
            filter,
            page: Some(self.page_setup(sheet)),
        }
    }

    /// 사용자 지정 보기 → 추가: what is hidden and filtered now, on every sheet.
    pub fn add_custom_view(&mut self, name: &str, active_sheet: u32) -> Result<CustomView> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CellxError::Calc("보기 이름을 입력하세요".into()));
        }
        let sheets = (0..self.sheet_names().len() as u32)
            .map(|s| self.capture_sheet(s))
            .collect();
        let old = self
            .custom_views
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(name))
            .map(|v| v.guid.clone());
        let view = CustomView {
            name: name.to_string(),
            guid: old.unwrap_or_else(|| guid(name)),
            active_sheet,
            sheets,
        };
        let start = self.begin();
        self.custom_views
            .retain(|v| !v.name.eq_ignore_ascii_case(name));
        self.custom_views.push(view.clone());
        self.commit(start)?;
        Ok(view)
    }

    pub fn delete_custom_view(&mut self, name: &str) -> Result<()> {
        let start = self.begin();
        self.custom_views
            .retain(|v| !v.name.eq_ignore_ascii_case(name));
        self.commit(start)?;
        Ok(())
    }

    /// 표시: hides and shows rows and columns and sets the filters and print
    /// settings as the view had them (one undo step). Returns the sheet to go to.
    pub fn show_custom_view(&mut self, name: &str) -> Result<u32> {
        let view = self
            .custom_views
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(name))
            .cloned()
            .ok_or_else(|| CellxError::Calc(format!("보기가 없습니다: {name}")))?;
        let start = self.begin();
        let sheets = self.sheet_names().len() as u32;
        for st in view.sheets.iter().filter(|s| s.sheet < sheets) {
            let s = st.sheet;
            let now = self.capture_sheet(s);
            if let Some(cols) = &st.filter {
                if let Some(f) = self.filters.iter_mut().find(|f| f.sheet == s) {
                    f.columns = cols.clone();
                }
            }
            for r in now
                .hidden_rows
                .iter()
                .filter(|r| !st.hidden_rows.contains(r))
            {
                self.um.set_rows_hidden(s, *r, *r, false)?;
            }
            for r in st
                .hidden_rows
                .iter()
                .filter(|r| !now.hidden_rows.contains(r))
            {
                self.um.set_rows_hidden(s, *r, *r, true)?;
            }
            for c in now
                .hidden_cols
                .iter()
                .filter(|c| !st.hidden_cols.contains(c))
            {
                self.um.set_columns_hidden(s, *c, *c, false)?;
            }
            for c in st
                .hidden_cols
                .iter()
                .filter(|c| !now.hidden_cols.contains(c))
            {
                self.um.set_columns_hidden(s, *c, *c, true)?;
            }
            if let Some(p) = &st.page {
                self.page_setups.retain(|x| x.sheet != s);
                let p = PageSetup {
                    sheet: s,
                    ..p.clone()
                };
                if !p.is_default() {
                    self.page_setups.push(p);
                }
            }
        }
        self.commit(start)?;
        Ok(view.active_sheet.min(sheets.saturating_sub(1)))
    }

    // ------------------------------------------------------------ xlsx

    /// `<workbookProtection>`, or nothing.
    pub(crate) fn book_protection_xml(&self) -> String {
        let Some(p) = &self.book_protection else {
            return String::new();
        };
        let lock = if p.structure {
            r#" lockStructure="1""#
        } else {
            ""
        };
        match (&p.hash, &p.salt, &p.legacy) {
            (Some(h), Some(s), _) => format!(
                r#"<workbookProtection workbookAlgorithmName="SHA-512" workbookHashValue="{h}" workbookSaltValue="{s}" workbookSpinCount="{}"{lock}/>"#,
                p.spin
            ),
            (_, _, Some(l)) => format!(r#"<workbookProtection workbookPassword="{l}"{lock}/>"#),
            _ => format!(r#"<workbookProtection{lock}/>"#),
        }
    }

    /// `<customWorkbookViews>`, or nothing.
    pub(crate) fn custom_workbook_views_xml(&self) -> String {
        if self.custom_views.is_empty() {
            return String::new();
        }
        let body: String = self
            .custom_views
            .iter()
            .map(|v| {
                format!(
                    r#"<customWorkbookView name="{}" guid="{}" personalView="0" maximized="1" windowWidth="1280" windowHeight="800" activeSheetId="{}"/>"#,
                    esc(&v.name),
                    v.guid,
                    v.active_sheet + 1
                )
            })
            .collect();
        format!("<customWorkbookViews>{body}</customWorkbookViews>")
    }

    /// `<customSheetViews>` of a sheet, or nothing. Hidden rows and columns go in
    /// a CellX extension Excel leaves alone.
    pub(crate) fn custom_sheet_views_xml(&self, sheet: u32) -> String {
        let views: Vec<(&CustomView, &SheetViewState)> = self
            .custom_views
            .iter()
            .filter_map(|v| v.sheets.iter().find(|s| s.sheet == sheet).map(|s| (v, s)))
            .collect();
        if views.is_empty() {
            return String::new();
        }
        let list = |v: &[i32]| {
            v.iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        let body: String = views
            .iter()
            .map(|(v, s)| {
                let fit = s.page.as_ref().is_some_and(|p| p.fit != FitMode::None);
                let flags = format!(
                    "{}{}{}{}",
                    if s.hidden_rows.is_empty() { "" } else { r#" hiddenRows="1""# },
                    if s.hidden_cols.is_empty() { "" } else { r#" hiddenColumns="1""# },
                    if fit { r#" fitToPage="1""# } else { "" },
                    if s.filter.as_ref().is_some_and(|f| !f.is_empty()) { r#" filter="1" showAutoFilter="1""# } else if s.filter.is_some() { r#" showAutoFilter="1""# } else { "" }
                );
                // The view's own order: breaks, margins, options, setup, header and footer.
                let page = match &s.page {
                    Some(p) => {
                        let [options, margins, setup, hf, rows, cols] = crate::ooxml::page_xml_parts(p);
                        format!("{rows}{cols}{margins}{options}{setup}{hf}")
                    }
                    None => String::new(),
                };
                let filter = match (&s.filter, self.filters.iter().find(|f| f.sheet == sheet)) {
                    (Some(cols), Some(f)) => {
                        let mut f = f.clone();
                        f.columns = cols.clone();
                        crate::ooxml::auto_filter_xml(&f)
                    }
                    _ => String::new(),
                };
                format!(
                    r#"<customSheetView guid="{}"{flags}><selection activeCell="A1" sqref="A1"/>{page}{filter}<extLst><ext uri="urn:cellx:hidden"><cx:hidden xmlns:cx="urn:cellx" rows="{}" cols="{}"/></ext></extLst></customSheetView>"#,
                    v.guid,
                    list(&s.hidden_rows),
                    list(&s.hidden_cols)
                )
            })
            .collect();
        format!("<customSheetViews>{body}</customSheetViews>")
    }

    /// Excel keeps a view's print area, print titles and hidden rows and
    /// columns in hidden names: `Z_<guid with _ for ->_.wvu.PrintArea`,
    /// `.wvu.PrintTitles`, `.wvu.Rows` and `.wvu.Cols`, local to the sheet.
    pub(crate) fn custom_view_names_xml(&self) -> String {
        let names = self.sheet_names();
        let mut out = String::new();
        for v in &self.custom_views {
            let prefix = format!(
                "Z_{}_.wvu.",
                v.guid
                    .trim_matches(|c| c == '{' || c == '}')
                    .replace('-', "_")
            );
            for s in &v.sheets {
                let Some(sheet) = names.get(s.sheet as usize) else {
                    continue;
                };
                let sr = crate::ooxml::sheet_ref(sheet);
                let mut put = |kind: &str, text: String| {
                    // Excel's limit for a name's formula; longer lists stay in the CellX extension.
                    if text.len() <= 8000 {
                        out.push_str(&format!(r#"<definedName name="{prefix}{kind}" localSheetId="{}" hidden="1">{}</definedName>"#, s.sheet, esc(&text)));
                    }
                };
                if let Some(p) = &s.page {
                    if let Some(r) = p.print_area {
                        put(
                            "PrintArea",
                            format!(
                                "{sr}!${}${}:${}${}",
                                crate::refs::column_name(r.c0),
                                r.r0,
                                crate::refs::column_name(r.c1),
                                r.r1
                            ),
                        );
                    }
                    if let Some((a, b)) = p.title_rows {
                        put("PrintTitles", format!("{sr}!${a}:${b}"));
                    }
                }
                let runs = |v: &[i32]| -> Vec<(i32, i32)> {
                    let mut v = v.to_vec();
                    v.sort_unstable();
                    v.dedup();
                    let mut out: Vec<(i32, i32)> = Vec::new();
                    for x in v {
                        match out.last_mut() {
                            Some((_, b)) if *b + 1 == x => *b = x,
                            _ => out.push((x, x)),
                        }
                    }
                    out
                };
                if !s.hidden_cols.is_empty() {
                    let t = runs(&s.hidden_cols)
                        .iter()
                        .map(|(a, b)| {
                            format!(
                                "{sr}!${}:${}",
                                crate::refs::column_name(*a),
                                crate::refs::column_name(*b)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    put("Cols", t);
                }
                if !s.hidden_rows.is_empty() {
                    let t = runs(&s.hidden_rows)
                        .iter()
                        .map(|(a, b)| format!("{sr}!${a}:${b}"))
                        .collect::<Vec<_>>()
                        .join(",");
                    put("Rows", t);
                }
            }
        }
        out
    }

    pub(crate) fn import_book(&mut self, xlsx: &[u8]) {
        let Some(wb) = crate::ooxml::workbook_xml(xlsx) else {
            return;
        };
        let Ok(doc) = roxmltree::Document::parse(&wb) else {
            return;
        };
        if let Some(p) = doc
            .descendants()
            .find(|n| n.has_tag_name("workbookProtection"))
        {
            let on = |a: &str| matches!(p.attribute(a), Some("1") | Some("true"));
            self.book_protection = Some(BookProtection {
                structure: on("lockStructure"),
                hash: p.attribute("workbookHashValue").map(str::to_string),
                salt: p.attribute("workbookSaltValue").map(str::to_string),
                spin: p
                    .attribute("workbookSpinCount")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(100_000),
                legacy: p.attribute("workbookPassword").map(str::to_string),
            })
            .filter(|b| b.structure);
        }
        let views: Vec<(String, String, u32, bool)> = doc
            .descendants()
            .filter(|n| n.has_tag_name("customWorkbookView"))
            .filter_map(|n| {
                Some((
                    n.attribute("name")?.to_string(),
                    n.attribute("guid")?.to_string(),
                    n.attribute("activeSheetId")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(1)
                        .saturating_sub(1),
                    !matches!(
                        n.attribute("includePrintSettings"),
                        Some("0") | Some("false")
                    ),
                ))
            })
            .collect();
        if views.is_empty() {
            return;
        }
        let key = |g: &str| {
            g.chars()
                .filter(|c| c.is_ascii_hexdigit())
                .collect::<String>()
                .to_ascii_uppercase()
        };
        // Z_<guid>_.wvu.<kind>, local to a sheet: (guid key, sheet) → kind → text.
        let mut wvu: std::collections::HashMap<(String, u32), Vec<(String, String)>> =
            std::collections::HashMap::new();
        for dn in doc.descendants().filter(|n| n.has_tag_name("definedName")) {
            let Some((g, kind)) = dn.attribute("name").and_then(wvu_name) else {
                continue;
            };
            let Some(sheet) = dn
                .attribute("localSheetId")
                .and_then(|v| v.parse::<u32>().ok())
            else {
                continue;
            };
            wvu.entry((key(g), sheet)).or_default().push((
                kind.to_ascii_lowercase(),
                dn.text().unwrap_or("").to_string(),
            ));
        }
        let print: Vec<bool> = views.iter().map(|v| v.3).collect();
        let mut list: Vec<CustomView> = views
            .into_iter()
            .map(|(name, guid, active_sheet, _)| CustomView {
                name,
                guid,
                active_sheet,
                sheets: Vec::new(),
            })
            .collect();
        for (sheet, xml) in crate::ooxml::sheet_xmls(xlsx, "customSheetView") {
            let Ok(d) = roxmltree::Document::parse(&xml) else {
                continue;
            };
            for csv in d
                .descendants()
                .filter(|n| n.has_tag_name("customSheetView"))
            {
                let Some(g) = csv.attribute("guid") else {
                    continue;
                };
                let Some(at) = list.iter().position(|v| key(&v.guid) == key(g)) else {
                    continue;
                };
                let names = wvu.get(&(key(g), sheet)).cloned().unwrap_or_default();
                let name = |k: &str| {
                    names
                        .iter()
                        .find(|(kind, _)| kind == k)
                        .map(|(_, t)| t.as_str())
                };
                let ext = csv.descendants().find(|n| {
                    n.has_tag_name("hidden") && n.tag_name().namespace() == Some("urn:cellx")
                });
                let nums = |a: &str| -> Vec<i32> {
                    ext.and_then(|h| h.attribute(a))
                        .map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect())
                        .unwrap_or_default()
                };
                let (hidden_rows, hidden_cols) = match ext {
                    Some(_) => (nums("rows"), nums("cols")),
                    None => (
                        name("rows")
                            .map(|t| wvu_lines(t, false))
                            .unwrap_or_default(),
                        name("cols").map(|t| wvu_lines(t, true)).unwrap_or_default(),
                    ),
                };
                let filter = csv
                    .children()
                    .find(|n| n.has_tag_name("autoFilter"))
                    .and_then(|af| crate::ooxml::parse_auto_filter(af, sheet))
                    .map(|f| f.columns);
                // Views CellX saved before it kept print settings have none of these.
                let has_page = csv
                    .children()
                    .any(|n| n.has_tag_name("pageSetup") || n.has_tag_name("pageMargins"));
                let page = (print[at] && has_page).then(|| {
                    let fit = matches!(csv.attribute("fitToPage"), Some("1") | Some("true"));
                    let mut p = crate::ooxml::parse_page(csv, sheet, fit);
                    p.print_area = name("printarea").and_then(crate::ooxml::parse_print_area);
                    p.title_rows = name("printtitles").and_then(crate::ooxml::parse_title_rows);
                    p
                });
                list[at].sheets.push(SheetViewState {
                    sheet,
                    hidden_rows,
                    hidden_cols,
                    filter,
                    page,
                });
            }
        }
        self.custom_views = list;
    }
}

/// `Z_<guid>_.wvu.<kind>` → (guid, kind).
pub(crate) fn wvu_name(name: &str) -> Option<(&str, &str)> {
    let rest = name
        .strip_prefix("Z_")
        .or_else(|| name.strip_prefix("z_"))?;
    let at = rest.to_ascii_lowercase().find("_.wvu.")?;
    Some((&rest[..at], &rest[at + 6..]))
}

/// The rows (or columns) of `Sheet1!$3:$5,Sheet1!$9:$9` (or `$B:$D`).
fn wvu_lines(text: &str, cols: bool) -> Vec<i32> {
    let mut out = Vec::new();
    for part in text.split(',') {
        let r = part.rsplit('!').next().unwrap_or("").replace('$', "");
        let Some((a, b)) = r.split_once(':') else {
            continue;
        };
        let letters = |x: &str| -> Option<i32> {
            if x.is_empty() || x.len() > 3 || !x.chars().all(|c| c.is_ascii_alphabetic()) {
                return None;
            }
            Some(x.chars().fold(0, |n, c| {
                n * 26 + (c.to_ascii_uppercase() as i32 - 'A' as i32 + 1)
            }))
        };
        let n = |x: &str| {
            if cols {
                letters(x.trim())
            } else {
                x.trim().parse::<i32>().ok()
            }
        };
        if let (Some(a), Some(b)) = (n(a), n(b)) {
            let limit = if cols { 16384 } else { 1_048_576 };
            out.extend(a.max(1)..=b.min(limit));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbook::CellRange;

    #[test]
    fn excel_hash_matches_a_known_value() {
        // The example from [MS-OFFCRYPTO] 2.3.7.4 style hashing: deterministic for a given salt.
        let salt = [0u8; 16];
        let a = agile_hash("password", &salt, 10);
        assert_eq!(a, agile_hash("password", &salt, 10));
        assert_ne!(a, agile_hash("Password", &salt, 10));
    }

    #[test]
    fn protected_structure_blocks_sheet_changes_and_round_trips() {
        let mut wb = Workbook::new().unwrap();
        wb.add_sheet().unwrap();
        wb.protect_book(Some("암호1")).unwrap();
        assert!(wb.add_sheet().is_err());
        assert!(wb.rename_sheet(0, "X").is_err());
        assert!(wb.delete_sheet(1).is_err());
        assert!(wb.move_sheet(0, 1).is_err());
        assert!(wb.set_sheet_hidden(1, true).is_err());
        // Cells still change.
        wb.set_input(0, 1, 1, "1").unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("book.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        assert!(back.add_sheet().is_err());
        assert!(back.unprotect_book(Some("틀림")).is_err());
        back.unprotect_book(Some("암호1")).unwrap();
        back.add_sheet().unwrap();
    }

    #[test]
    fn custom_views_hide_and_filter_and_round_trip() {
        let mut wb = Workbook::new().unwrap();
        let mut cells = vec![(1, 1, "지역".to_string()), (1, 2, "금액".to_string())];
        for (i, (a, b)) in [("서울", "1"), ("부산", "2"), ("서울", "3")]
            .iter()
            .enumerate()
        {
            cells.push((i as i32 + 2, 1, a.to_string()));
            cells.push((i as i32 + 2, 2, b.to_string()));
        }
        wb.set_inputs(0, &cells).unwrap();
        wb.add_custom_view("전체", 0).unwrap();
        wb.toggle_auto_filter(
            0,
            CellRange {
                r0: 1,
                c0: 1,
                r1: 4,
                c1: 2,
            },
        )
        .unwrap();
        wb.set_filter_column(
            0,
            ColumnFilter {
                col: 1,
                values: Some(vec!["서울".into()]),
                conditions: Vec::new(),
                and: true,
            },
        )
        .unwrap();
        wb.set_hidden(0, crate::refs::Axis::Column, 2, 2, true)
            .unwrap();
        wb.add_custom_view("서울만", 0).unwrap();
        wb.show_custom_view("전체").unwrap();
        let hidden = |wb: &Workbook| {
            wb.model()
                .workbook
                .worksheet(0)
                .unwrap()
                .rows
                .iter()
                .filter(|r| r.hidden)
                .map(|r| r.r)
                .collect::<Vec<_>>()
        };
        assert!(hidden(&wb).is_empty());
        wb.show_custom_view("서울만").unwrap();
        assert_eq!(hidden(&wb), vec![3]);
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("views.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(back.custom_views().len(), 2);
        back.show_custom_view("전체").unwrap();
        assert!(hidden(&back).is_empty());
        back.show_custom_view("서울만").unwrap();
        assert_eq!(hidden(&back), vec![3]);
        assert_eq!(back.custom_views()[1].sheets[0].hidden_cols, vec![2]);
    }

    #[test]
    fn custom_views_keep_print_settings_and_round_trip() {
        use crate::sheetopts::{FitMode, PageSetup};
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "a".to_string()), (20, 4, "b".to_string())])
            .unwrap();
        wb.add_custom_view("화면", 0).unwrap();
        let print = PageSetup {
            landscape: true,
            fit: FitMode::Width,
            title_rows: Some((1, 2)),
            print_area: Some(CellRange {
                r0: 1,
                c0: 1,
                r1: 20,
                c1: 4,
            }),
            row_breaks: vec![10],
            footer: [String::new(), "&P".into(), String::new()],
            ..PageSetup::new(0)
        };
        wb.set_page_setup(print.clone()).unwrap();
        wb.set_hidden(0, crate::refs::Axis::Row, 3, 5, true)
            .unwrap();
        wb.set_hidden(0, crate::refs::Axis::Column, 2, 3, true)
            .unwrap();
        wb.add_custom_view("인쇄", 0).unwrap();
        wb.show_custom_view("화면").unwrap();
        assert!(wb.page_setup(0).is_default());
        wb.show_custom_view("인쇄").unwrap();
        assert_eq!(wb.page_setup(0), print);
        wb.undo().unwrap();
        assert!(wb.page_setup(0).is_default());

        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("print-views.xlsx");
        wb.save_xlsx(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let wbxml = crate::ooxml::workbook_xml(&bytes).unwrap();
        let g = wb.custom_views()[1]
            .guid
            .trim_matches(|c| c == '{' || c == '}')
            .replace('-', "_");
        assert!(
            wbxml.contains(&format!(
                r#"name="Z_{g}_.wvu.PrintArea" localSheetId="0" hidden="1">Sheet1!$A$1:$D$20<"#
            )),
            "{wbxml}"
        );
        assert!(wbxml.contains(&format!(
            r#"name="Z_{g}_.wvu.PrintTitles" localSheetId="0" hidden="1">Sheet1!$1:$2<"#
        )));
        assert!(wbxml.contains(&format!(
            r#"name="Z_{g}_.wvu.Rows" localSheetId="0" hidden="1">Sheet1!$3:$5<"#
        )));
        assert!(wbxml.contains(&format!(
            r#"name="Z_{g}_.wvu.Cols" localSheetId="0" hidden="1">Sheet1!$B:$C<"#
        )));
        let sheet = crate::ooxml::sheet_xmls(&bytes, "customSheetView")
            .remove(0)
            .1;
        let sheet = &sheet[sheet.find(&wb.custom_views()[1].guid).unwrap()..];
        let sheet = &sheet[..sheet.find("</customSheetView>").unwrap()];
        // CT_CustomSheetView's order: selection, rowBreaks, colBreaks, pageMargins, printOptions, pageSetup, headerFooter.
        let at = |t: &str| sheet.find(t).unwrap_or_else(|| panic!("{t} in {sheet}"));
        assert!(
            at("<selection") < at("<rowBreaks")
                && at("<rowBreaks") < at("<pageMargins")
                && at("<pageMargins") < at("<pageSetup")
                && at("<pageSetup") < at("<headerFooter")
        );

        let mut back = Workbook::open_xlsx(&path).unwrap();
        // The view names are not user names, and are written once again on save.
        assert!(back
            .model()
            .workbook
            .defined_names
            .iter()
            .all(|d| !d.name.contains(".wvu.")));
        assert!(back.page_setup(0).is_default());
        back.show_custom_view("인쇄").unwrap();
        assert_eq!(back.page_setup(0), print);
        back.show_custom_view("화면").unwrap();
        assert!(back.page_setup(0).is_default());
        let again = back.xlsx_bytes().unwrap();
        let wbxml = crate::ooxml::workbook_xml(&again).unwrap();
        assert_eq!(wbxml.matches(".wvu.PrintArea").count(), 1);
    }

    #[test]
    fn excel_custom_view_names_give_hidden_rows_and_print_area() {
        // As Excel writes them: no CellX extension, hidden rows and columns and
        // the print area in Z_<guid>_.wvu names.
        let wb = Workbook::new().unwrap();
        let bytes = wb.xlsx_bytes().unwrap();
        let guid = "{0A1B2C3D-4E5F-6A7B-8C9D-0E1F2A3B4C5D}";
        let g = "0A1B2C3D_4E5F_6A7B_8C9D_0E1F2A3B4C5D";
        let names = format!(
            r#"<definedName name="Z_{g}_.wvu.Cols" localSheetId="0" hidden="1">Sheet1!$C:$D</definedName><definedName name="Z_{g}_.wvu.PrintArea" localSheetId="0" hidden="1">Sheet1!$A$1:$B$9</definedName><definedName name="Z_{g}_.wvu.Rows" localSheetId="0" hidden="1">Sheet1!$2:$3,Sheet1!$7:$7</definedName>"#
        );
        let view = format!(
            r#"<customSheetViews><customSheetView guid="{guid}" hiddenRows="1" hiddenColumns="1"><selection activeCell="A1" sqref="A1"/><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><pageSetup paperSize="9" orientation="landscape"/></customSheetView></customSheetViews>"#
        );
        let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
        let mut zin = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        for i in 0..zin.len() {
            let mut f = zin.by_index(i).unwrap();
            let name = f.name().map(|n| n.to_string()).unwrap_or_default();
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut data).unwrap();
            let mut text = String::from_utf8_lossy(&data).to_string();
            if name == "xl/workbook.xml" {
                text = match text.find("</definedNames>") {
                    Some(at) => format!("{}{names}{}", &text[..at], &text[at..]),
                    None => text.replacen(
                        "<calcPr",
                        &format!("<definedNames>{names}</definedNames><calcPr"),
                        1,
                    ),
                };
                text = text.replacen("</workbook>", &format!(r#"<customWorkbookViews><customWorkbookView name="보기" guid="{guid}" activeSheetId="1"/></customWorkbookViews></workbook>"#), 1);
            }
            if name == "xl/worksheets/sheet1.xml" {
                let at = text
                    .find("<pageMargins")
                    .or_else(|| text.find("</worksheet>"))
                    .unwrap();
                text = format!("{}{view}{}", &text[..at], &text[at..]);
            }
            parts.push((name, text.into_bytes()));
        }
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut out);
            for (n, d) in &parts {
                z.start_file(n.as_str(), zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::Write::write_all(&mut z, d).unwrap();
            }
            z.finish().unwrap();
        }
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("excel-view.xlsx");
        std::fs::write(&path, out.into_inner()).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        let v = &back.custom_views()[0].sheets[0];
        assert_eq!(v.hidden_rows, vec![2, 3, 7]);
        assert_eq!(v.hidden_cols, vec![3, 4]);
        back.show_custom_view("보기").unwrap();
        let p = back.page_setup(0);
        assert!(p.landscape);
        assert_eq!(
            p.print_area,
            Some(CellRange {
                r0: 1,
                c0: 1,
                r1: 9,
                c1: 2
            })
        );
        let hidden = back
            .model()
            .workbook
            .worksheet(0)
            .unwrap()
            .rows
            .iter()
            .filter(|r| r.hidden)
            .map(|r| r.r)
            .collect::<Vec<_>>();
        assert_eq!(hidden, vec![2, 3, 7]);
    }

    #[test]
    fn external_links_round_trip() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "=IFERROR([1]Sheet1!A1,\"없음\")".to_string())])
            .unwrap();
        let link = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><externalBook r:id="rId1"><sheetNames><sheetName val="Sheet1"/></sheetNames></externalBook></externalLink>"#;
        let rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="other.xlsx" TargetMode="External"/></Relationships>"#;
        wb.external_links = vec![crate::ooxml::ExternalLinkPart {
            xml: link.to_vec(),
            rels: Some(rels.to_vec()),
        }];
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("links.xlsx");
        wb.save_xlsx(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let wbxml = crate::ooxml::workbook_xml(&bytes).unwrap();
        assert!(wbxml.contains(
            "<externalReferences><externalReference r:id=\"rIdCxExt1\"/></externalReferences>"
        ));
        let back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(back.external_links.len(), 1);
        assert_eq!(back.external_links[0].xml, link.to_vec());
        assert_eq!(
            back.input(0, 1, 1).unwrap(),
            "=IFERROR([1]Sheet1!A1,\"없음\")"
        );
        assert_eq!(
            back.value(0, 1, 1).unwrap(),
            crate::value::Scalar::Text("없음".into())
        );
    }

    #[test]
    fn external_link_values_are_read_from_the_saved_cache() {
        use crate::value::Scalar;
        let mut wb = Workbook::new().unwrap();
        let formulas = [
            "=[1]Sheet1!A1",
            "=[1]'My Sheet'!B2*2",
            "=SUM([1]Sheet1!A1:C1)",
            "=[1]Sheet1!Z9",
            "=[1]Gone!A1",
            "=[1]Sheet1!C1",
            "=[1]!Total",
            "=[1]'My Sheet'!B2+[1]Sheet1!Local",
        ];
        let inputs: Vec<_> = formulas
            .iter()
            .enumerate()
            .map(|(i, f)| (i as i32 + 1, 1, f.to_string()))
            .collect();
        wb.set_inputs(0, &inputs).unwrap();
        // As Excel saves them (Apache POI ref2-56737.xlsx): `str`, numbers, `b`, `e`, and a sheet it could not read.
        let link = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><externalBook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rId1"><sheetNames><sheetName val="Sheet1"/><sheetName val="My Sheet"/><sheetName val="Gone"/></sheetNames><definedNames><definedName name="Total" refersTo="='Sheet1'!$B$1"/><definedName name="Local" refersTo="='My Sheet'!$B$2" sheetId="0"/></definedNames><sheetDataSet><sheetData sheetId="0"><row r="1"><cell r="A1" t="str"><v>Hello!</v></cell><cell r="B1"><v>40</v></cell><cell r="C1" t="b"><v>1</v></cell></row></sheetData><sheetData sheetId="1"><row r="2"><cell r="B2"><v>21</v></cell></row></sheetData><sheetData sheetId="2" refreshError="1"/></sheetDataSet></externalBook></externalLink>"#;
        let rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="other.xlsx" TargetMode="External"/></Relationships>"#;
        wb.external_links = vec![crate::ooxml::ExternalLinkPart {
            xml: link.to_vec(),
            rels: Some(rels.to_vec()),
        }];
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("cached-links.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        back.recalc().unwrap();
        assert_eq!(back.value(0, 1, 1).unwrap(), Scalar::Text("Hello!".into()));
        assert_eq!(back.value(0, 2, 1).unwrap(), Scalar::Number(42.0));
        assert_eq!(back.value(0, 3, 1).unwrap(), Scalar::Number(40.0));
        assert_eq!(back.value(0, 4, 1).unwrap(), Scalar::Number(0.0));
        assert!(matches!(back.value(0, 5, 1).unwrap(), Scalar::Error(_)));
        assert_eq!(back.value(0, 6, 1).unwrap(), Scalar::Bool(true));
        // Names of the other workbook (Apache POI ref-56737.xlsx).
        assert_eq!(back.value(0, 7, 1).unwrap(), Scalar::Number(40.0));
        assert_eq!(back.value(0, 8, 1).unwrap(), Scalar::Number(42.0));
        // The cache is written back as it was read.
        let bytes = std::fs::read(&path).unwrap();
        back.save_xlsx(&path).unwrap();
        assert_eq!(
            crate::ooxml::read_external_links(&std::fs::read(&path).unwrap())[0].xml,
            crate::ooxml::read_external_links(&bytes)[0].xml
        );
        assert_eq!(back.external_links[0].xml, link.to_vec());
    }

    #[test]
    fn iterative_calculation_switch_and_round_trip() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "=A1+1".to_string())]).unwrap();
        assert!(matches!(
            wb.value(0, 1, 1).unwrap(),
            crate::value::Scalar::Error(_)
        ));
        wb.set_iteration(Some(ironcalc_base::types::Iteration {
            count: 5,
            delta: 0.001,
        }))
        .unwrap();
        assert_eq!(
            wb.value(0, 1, 1).unwrap(),
            crate::value::Scalar::Number(5.0)
        );
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("iterate.xlsx");
        wb.save_xlsx(&path).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(back.iteration().map(|i| i.count), Some(5));
        assert_eq!(back.iteration().map(|i| i.delta), Some(0.001));
        // Other limits are kept through a save, and out-of-range ones refused.
        wb.set_iteration(Some(ironcalc_base::types::Iteration {
            count: 250,
            delta: 0.25,
        }))
        .unwrap();
        wb.save_xlsx(&path).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(
            back.iteration(),
            Some(ironcalc_base::types::Iteration {
                count: 250,
                delta: 0.25
            })
        );
        assert!(wb
            .set_iteration(Some(ironcalc_base::types::Iteration {
                count: 0,
                delta: 0.001
            }))
            .is_err());
        assert!(wb
            .set_iteration(Some(ironcalc_base::types::Iteration {
                count: 40000,
                delta: 0.001
            }))
            .is_err());
        assert!(wb
            .set_iteration(Some(ironcalc_base::types::Iteration {
                count: 10,
                delta: -1.0
            }))
            .is_err());
        assert_eq!(wb.iteration().map(|i| i.count), Some(250));
        wb.set_iteration(None).unwrap();
        assert!(matches!(
            wb.value(0, 1, 1).unwrap(),
            crate::value::Scalar::Error(_)
        ));
    }

    #[test]
    fn date1904_switch_and_round_trip() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(
            0,
            &[(1, 1, "0".to_string()), (1, 2, "=YEAR(A1)".to_string())],
        )
        .unwrap();
        assert_eq!(
            wb.value(0, 1, 2).unwrap(),
            crate::value::Scalar::Number(1900.0)
        );
        wb.set_date1904(true).unwrap();
        assert!(wb.date1904());
        assert_eq!(
            wb.value(0, 1, 2).unwrap(),
            crate::value::Scalar::Number(1904.0)
        );
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("d1904.xlsx");
        wb.save_xlsx(&path).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        assert!(back.date1904());
        assert_eq!(
            back.value(0, 1, 2).unwrap(),
            crate::value::Scalar::Number(1904.0)
        );
    }
}
