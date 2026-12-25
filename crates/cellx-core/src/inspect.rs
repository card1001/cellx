//! 파일 → 문서 검사 (Document Inspector): what a saved file would carry to its
//! reader beyond what the cells show, and removing it by category.
//!
//! The two formats differ. `.cellx` holds the whole workbook (an xlsx inside)
//! plus the project parts: connections, queries, data sheets, watches, solver
//! models. An xlsx holds only what Excel has a place for. Every finding says
//! whether an xlsx would carry it; a `.cellx` carries all of them.
//!
//! Title, company and custom document properties are kept as the opened file
//! has them (`keep`), and listed and removed with the author.
//!
//! What counts as "far from the data": cells cut off from the block of rows or
//! columns that holds the most cells by a gap of more than [`ROW_GAP`] empty
//! rows or [`COL_GAP`] empty columns.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ironcalc_base::cell::CellValue;
use ironcalc_base::types::{Cell, Color, SheetState, Worksheet};
use serde::Serialize;

use crate::error::{CellxError, Result};
use crate::extras::PivotSource;
use crate::project::{ProjectAssets, SavedConnector};
use crate::refs::column_name;
use crate::sheetopts::Guard;
use crate::value::Scalar;
use crate::workbook::{CellRange, Workbook};

const ROW_GAP: i32 = 100;
const COL_GAP: i32 = 26;
/// Findings listed per category; the count is of all of them.
const LISTED: usize = 200;
const DETAIL_CHARS: usize = 300;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: &'static str,
    pub place: String,
    pub detail: String,
    /// An xlsx carries it too (a `.cellx` always does).
    pub xlsx: bool,
}

/// What removing a category does besides, for the screen to put into words.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Warning {
    pub code: &'static str,
    pub count: usize,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Category {
    pub id: &'static str,
    pub count: usize,
    /// How many of them an xlsx would carry.
    pub xlsx_count: usize,
    pub items: Vec<Finding>,
    /// Removing them is one undo step.
    pub undoable: bool,
    pub warnings: Vec<Warning>,
}

impl Category {
    fn new(id: &'static str) -> Self {
        let undoable = !matches!(id, "data_sheets" | "queries" | "connections");
        Category { id, count: 0, xlsx_count: 0, items: Vec::new(), undoable, warnings: Vec::new() }
    }

    fn add(&mut self, kind: &'static str, place: impl Into<String>, detail: impl AsRef<str>, xlsx: bool) {
        self.count += 1;
        self.xlsx_count += usize::from(xlsx);
        if self.items.len() < LISTED {
            let d = detail.as_ref();
            let detail = match d.char_indices().nth(DETAIL_CHARS) {
                Some((at, _)) => format!("{}…", &d[..at]),
                None => d.to_string(),
            };
            self.items.push(Finding { kind, place: place.into(), detail, xlsx });
        }
    }

    fn warn(&mut self, code: &'static str, count: usize) {
        if count > 0 {
            self.warnings.push(Warning { code, count });
        }
    }
}

/// The old values of what the inspector removes outside the undo history's own
/// snapshot, swapped by undo and redo.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stash {
    /// (author, creation date).
    properties: Option<(String, String)>,
    external_links: Option<Vec<crate::ooxml::ExternalLinkPart>>,
}

fn a1(r: i32, c: i32) -> String {
    format!("{}{r}", column_name(c))
}

/// `values` (sorted) as runs of consecutive numbers.
fn runs(values: impl IntoIterator<Item = i32>) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((_, end)) if *end + 1 >= v => *end = v.max(*end),
            _ => out.push((v, v)),
        }
    }
    out
}

/// Does `formula` refer to the sheet `name` (`Name!` or `'Name'!`)?
fn mentions_sheet(formula: &str, name: &str) -> bool {
    let text = formula.to_lowercase();
    let name = name.to_lowercase();
    if text.contains(&format!("'{}'!", name.replace('\'', "''"))) {
        return true;
    }
    let plain = format!("{name}!");
    text.match_indices(&plain).any(|(at, _)| !text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '\''))
}

/// Does `formula` use the defined name `name` as a word?
fn mentions_name(formula: &str, name: &str) -> bool {
    let text = formula.to_lowercase();
    let name = name.to_lowercase();
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    text.match_indices(&name).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(word) && !text[at + name.len()..].chars().next().is_some_and(|c| word(c) || c == '!' || c == '(')
    })
}

/// Does `formula` refer to another workbook (`[1]Sheet1!A1`)? `R[1]C[2]`
/// offsets do not count: a letter comes before their bracket.
fn refers_outside(formula: &str) -> bool {
    formula.match_indices('[').any(|(at, _)| {
        let digits = formula[at + 1..].chars().take_while(char::is_ascii_digit).count();
        digits > 0
            && formula[at + 1 + digits..].starts_with(']')
            && !formula[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ']')
    })
}

/// Cells of `ws` whose formula `wanted` accepts. Each distinct formula is
/// looked at once, however many cells share it.
fn formula_cells(ws: &Worksheet, wanted: impl Fn(&str) -> bool) -> Vec<(i32, i32)> {
    let matching: HashSet<i32> = ws.shared_formulas.iter().enumerate().filter(|(_, f)| wanted(f)).map(|(i, _)| i as i32).collect();
    if matching.is_empty() {
        return Vec::new();
    }
    ws.sheet_data.cells().filter(|(_, _, c)| c.get_formula().is_some_and(|f| matching.contains(&f))).map(|(r, c, _)| (r, c)).collect()
}

/// (user, host, database) of a database address, without password or options.
fn database_address(address: &str) -> (String, String, String) {
    let rest = address.split_once("://").map_or(address, |(_, r)| r);
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (user, rest) = rest.rsplit_once('@').map_or(("", rest), |(u, r)| (u.split(':').next().unwrap_or_default(), r));
    let (host, database) = rest.split_once('/').unwrap_or((rest, ""));
    (user.to_string(), host.to_string(), database.to_string())
}

/// A web address without the parts that can hold secrets.
fn bare_url(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
            format!("{scheme}://{}{path}", authority.rsplit('@').next().unwrap_or_default())
        }
        None => url.to_string(),
    }
}

fn connector_detail(c: &SavedConnector) -> (&'static str, String) {
    match c.source_type.as_str() {
        "postgres" | "mysql" | "sqlserver" => {
            let (user, host, database) = database_address(&c.path);
            let query = c.query.as_deref().unwrap_or_default();
            ("database", format!("{}: host={host}, database={database}, user={user}; {query}", c.source_type))
        }
        "rest_api" => ("web", bare_url(&c.path)),
        _ => ("file", c.path.clone()),
    }
}

/// The server, database and user of each connection in `xl/connections.xml`.
/// Only those keys of a connection string are shown, never a password.
fn workbook_connections(xml: &[u8]) -> Vec<(String, String)> {
    const SHOWN: [&str; 8] = ["provider", "data source", "server", "database", "initial catalog", "user id", "uid", "location"];
    let text = String::from_utf8_lossy(xml);
    let Ok(doc) = roxmltree::Document::parse(&text) else { return vec![(String::new(), String::new())] };
    doc.root_element()
        .children()
        .filter(|n| n.tag_name().name() == "connection")
        .map(|n| {
            let mut parts = Vec::new();
            for child in n.children() {
                if let Some(s) = child.attribute("connection") {
                    parts.extend(s.split(';').filter(|p| p.split_once('=').is_some_and(|(k, _)| SHOWN.contains(&k.trim().to_ascii_lowercase().as_str()))).map(str::to_string));
                }
                for url in ["url", "sourceFile"].iter().filter_map(|a| child.attribute(*a)) {
                    parts.push(bare_url(url));
                }
            }
            parts.extend(n.attribute("sourceFile").or(n.attribute("odcFile")).map(str::to_string));
            (n.attribute("name").unwrap_or_default().to_string(), parts.join("; "))
        })
        .collect()
}

fn link_target(link: &crate::ooxml::ExternalLinkPart) -> String {
    let Some(rels) = &link.rels else { return String::new() };
    let text = String::from_utf8_lossy(rels);
    let Ok(doc) = roxmltree::Document::parse(&text) else { return String::new() };
    let target = doc.root_element().children().find_map(|n| n.attribute("Target"));
    target.unwrap_or_default().to_string()
}

/// The sheet rows and columns a clean-up works on.
struct Occupied {
    /// Cells with a value, a formula, a note or a comment.
    cells: BTreeSet<(i32, i32)>,
}

impl Workbook {
    fn occupied(&self, sheet: u32) -> Occupied {
        let mut cells = BTreeSet::new();
        if let Ok(ws) = self.model().workbook.worksheet(sheet) {
            cells.extend(ws.sheet_data.cells().filter(|(_, _, c)| !matches!(**c, Cell::EmptyCell { .. })).map(|(r, c, _)| (r, c)));
        }
        if let Ok(memos) = self.memos(sheet) {
            cells.extend(memos.iter().map(|m| (m.row, m.col)));
        }
        cells.extend(self.comment_threads(Some(sheet)).iter().map(|t| (t.row, t.col)));
        Occupied { cells }
    }

    /// Hidden (or zero-sized) rows and columns that hold something: runs of each.
    fn hidden_runs(&self, sheet: u32) -> (Vec<(i32, i32, usize)>, Vec<(i32, i32, usize)>) {
        let Ok(ws) = self.model().workbook.worksheet(sheet) else { return Default::default() };
        let hidden_rows: HashSet<i32> = ws.rows.iter().filter(|r| r.hidden || (r.custom_height && r.height == 0.0)).map(|r| r.r).collect();
        let hidden_cols: Vec<(i32, i32)> = ws.cols.iter().filter(|c| c.hidden || (c.custom_width && c.width == 0.0)).map(|c| (c.min, c.max)).collect();
        if hidden_rows.is_empty() && hidden_cols.is_empty() {
            return Default::default();
        }
        let mut by_row: BTreeMap<i32, usize> = BTreeMap::new();
        let mut by_col: BTreeMap<i32, usize> = BTreeMap::new();
        for (r, c) in self.occupied(sheet).cells {
            if hidden_rows.contains(&r) {
                *by_row.entry(r).or_default() += 1;
            }
            if hidden_cols.iter().any(|&(a, b)| c >= a && c <= b) {
                *by_col.entry(c).or_default() += 1;
            }
        }
        let counted = |map: &BTreeMap<i32, usize>| {
            runs(map.keys().copied()).into_iter().map(|(a, b)| (a, b, map.range(a..=b).map(|(_, n)| n).sum())).collect()
        };
        (counted(&by_row), counted(&by_col))
    }

    /// Cells whose content does not show: (row, col, why).
    fn invisible_cells(&self, sheet: u32) -> Vec<(i32, i32, &'static str)> {
        let Ok(ws) = self.model().workbook.worksheet(sheet) else { return Vec::new() };
        let styles = &self.model().workbook.styles;
        let theme = &self.model().workbook.theme;
        let rgb = |c: &Color, default: &str| match c {
            Color::None => default.to_string(),
            c => c.to_rgb(theme).to_ascii_uppercase(),
        };
        let mut by_style: HashMap<i32, Option<&'static str>> = HashMap::new();
        let mut out = Vec::new();
        for (r, c, cell) in ws.sheet_data.cells() {
            if matches!(*cell, Cell::EmptyCell { .. }) {
                continue;
            }
            let why = *by_style.entry(cell.get_style()).or_insert_with(|| {
                let style = styles.get_style(cell.get_style()).ok()?;
                let sections: Vec<&str> = style.num_fmt.split(';').collect();
                if sections.len() >= 3 && sections.iter().all(|s| s.trim().is_empty()) {
                    Some("format")
                } else if rgb(&style.font.color, "#000000") == rgb(&style.fill.color, "#FFFFFF") {
                    Some("color")
                } else {
                    None
                }
            });
            if let Some(why) = why {
                out.push((r, c, why));
            }
        }
        out.sort_unstable();
        out
    }

    fn far_cells(&self, sheet: u32) -> Vec<(i32, i32)> {
        let Ok(ws) = self.model().workbook.worksheet(sheet) else { return Vec::new() };
        let cells: Vec<(i32, i32)> = ws.sheet_data.cells().filter(|(_, _, c)| !matches!(**c, Cell::EmptyCell { .. })).map(|(r, c, _)| (r, c)).collect();
        // The stretch of rows (or columns) with the most cells; gaps end a stretch.
        let main = |values: Vec<i32>, gap: i32| -> (i32, i32) {
            let mut sorted = values;
            sorted.sort_unstable();
            let mut best = (0, 0, 0);
            let mut start = 0;
            for i in 0..sorted.len() {
                if i + 1 == sorted.len() || sorted[i + 1] - sorted[i] > gap + 1 {
                    if i + 1 - start > best.2 {
                        best = (sorted[start], sorted[i], i + 1 - start);
                    }
                    start = i + 1;
                }
            }
            (best.0, best.1)
        };
        let rows = main(cells.iter().map(|c| c.0).collect(), ROW_GAP);
        let cols = main(cells.iter().map(|c| c.1).collect(), COL_GAP);
        let mut far: Vec<(i32, i32)> = cells.into_iter().filter(|&(r, c)| r < rows.0 || r > rows.1 || c < cols.0 || c > cols.1).collect();
        far.sort_unstable();
        far
    }

    /// The defined names the file had hidden, that still exist: (name, scope as
    /// a sheet index, formula).
    fn hidden_defined_names(&self) -> Vec<(String, Option<u32>, String)> {
        let book = &self.model().workbook;
        book.defined_names
            .iter()
            .filter(|d| self.hidden_names.iter().any(|(n, id)| *id == d.sheet_id && n.eq_ignore_ascii_case(&d.name)))
            .map(|d| {
                let scope = d.sheet_id.and_then(|id| book.worksheets.iter().position(|w| w.sheet_id == id)).map(|i| i as u32);
                (d.name.clone(), scope, d.formula.clone())
            })
            .collect()
    }

    pub(crate) fn import_hidden_names(&mut self, xlsx: &[u8]) {
        let Some(xml) = crate::ooxml::workbook_xml(xlsx) else { return };
        let Ok(doc) = roxmltree::Document::parse(&xml) else { return };
        let worksheets = &self.model().workbook.worksheets;
        self.hidden_names = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "definedName" && matches!(n.attribute("hidden"), Some("1" | "true")))
            .filter_map(|n| {
                let name = n.attribute("name")?;
                // Excel's own names are written by CellX from what they stand for.
                if name.starts_with("_xl") || crate::book::wvu_name(name).is_some() {
                    return None;
                }
                let sheet = n.attribute("localSheetId").and_then(|i| i.parse::<usize>().ok()).and_then(|i| worksheets.get(i)).map(|w| w.sheet_id);
                Some((name.to_lowercase(), sheet))
            })
            .collect();
    }

    /// (name as written, `localSheetId`) of the names to write as hidden.
    pub(crate) fn hidden_name_parts(&self) -> Vec<(String, Option<usize>)> {
        self.hidden_defined_names().into_iter().map(|(name, scope, _)| (name, scope.map(|s| s as usize))).collect()
    }

    fn sheets_with_state(&self) -> Vec<(u32, String, SheetState)> {
        self.model().workbook.worksheets.iter().enumerate().map(|(i, w)| (i as u32, w.get_name(), w.state.clone())).collect()
    }

    /// Everything the file would carry, by category (empty categories too).
    pub fn inspect(&mut self, assets: &ProjectAssets) -> Result<Vec<Category>> {
        let tables = self.tables()?;
        let sheets = self.sheets_with_state();
        let names: Vec<String> = sheets.iter().map(|s| s.1.clone()).collect();
        let name_of = |s: u32| names.get(s as usize).cloned().unwrap_or_default();
        let at = |s: u32, r: i32, c: i32| format!("{}!{}", name_of(s), a1(r, c));
        let mut out = Vec::new();

        let mut comments = Category::new("comments");
        for &(s, ..) in &sheets {
            for m in self.memos(s)? {
                comments.add("note", at(s, m.row, m.col), format!("{}: {}", m.author, m.text), true);
            }
        }
        let mut authors = BTreeSet::new();
        for t in self.comment_threads(None) {
            for e in t.entries {
                comments.add("comment", at(t.sheet, t.row, t.col), format!("{}: {}", e.author, e.text), true);
                authors.insert(e.author);
            }
        }
        // The list of people goes into the file whole, comments or not.
        for person in self.person_names() {
            if !authors.contains(&person) {
                comments.add("person", "", person, true);
            }
        }
        out.push(comments);

        let mut properties = Category::new("properties");
        let meta = &self.model().workbook.metadata;
        if !matches!(meta.creator.as_str(), "" | "Anonymous User" | "IronCalc User") {
            properties.add("author", "", &meta.creator, true);
        }
        if !meta.created.is_empty() {
            properties.add("created", "", &meta.created, true);
        }
        for (name, value) in self.kept.properties() {
            properties.add("other", "", format!("{name}: {value}"), true);
        }
        out.push(properties);

        let mut hidden = Category::new("hidden_sheets");
        let gone: Vec<(u32, String)> = sheets.iter().filter(|s| s.2 != SheetState::Visible).map(|s| (s.0, s.1.clone())).collect();
        for (s, name, state) in sheets.iter().filter(|s| s.2 != SheetState::Visible) {
            let kind = if *state == SheetState::VeryHidden { "very_hidden" } else { "hidden" };
            hidden.add(kind, name.clone(), self.occupied(*s).cells.len().to_string(), true);
        }
        if !gone.is_empty() {
            let refers = |f: &str| gone.iter().any(|(_, n)| mentions_sheet(f, n));
            let cells: usize = self
                .model()
                .workbook
                .worksheets
                .iter()
                .enumerate()
                .filter(|(i, _)| !gone.iter().any(|g| g.0 == *i as u32))
                .map(|(_, w)| formula_cells(w, refers).len())
                .sum();
            hidden.warn("formulas_break", cells);
            hidden.warn("names_removed", self.model().workbook.defined_names.iter().filter(|d| refers(&d.formula)).count());
            hidden.warn("charts_removed", self.charts.iter().filter(|c| refers(&c.range) && !gone.iter().any(|g| g.0 == c.sheet)).count());
            hidden.warn(
                "pivots_frozen",
                self.pivots.iter().filter(|p| matches!(&p.source, PivotSource::Range { range } if refers(range)) && !gone.iter().any(|g| g.0 == p.sheet)).count(),
            );
        }
        out.push(hidden);

        let mut lines = Category::new("hidden_rows_cols");
        let mut invisible = Category::new("invisible_cells");
        let mut far = Category::new("far_cells");
        let mut filtered = 0;
        for &(s, ..) in &sheets {
            let (rows, cols) = self.hidden_runs(s);
            filtered += usize::from(!rows.is_empty() && self.filters.iter().any(|f| f.sheet == s));
            for (a, b, n) in rows {
                lines.add("rows", format!("{}!{a}:{b}", name_of(s)), n.to_string(), true);
            }
            for (a, b, n) in cols {
                lines.add("cols", format!("{}!{}:{}", name_of(s), column_name(a), column_name(b)), n.to_string(), true);
            }
            for (r, c, why) in self.invisible_cells(s) {
                // Only what is listed needs its text.
                let text = if invisible.count < LISTED { self.input(s, r, c)? } else { String::new() };
                invisible.add(why, at(s, r, c), text, true);
            }
            for (r, c) in self.far_cells(s) {
                let text = if far.count < LISTED { self.input(s, r, c)? } else { String::new() };
                far.add("far", at(s, r, c), text, true);
            }
        }
        if lines.count > 0 {
            lines.warn("filtered_rows", filtered);
            lines.warn("refs_change", 1);
        }
        if invisible.count > 0 {
            invisible.warn("refs_change", 1);
        }
        if far.count > 0 {
            far.warn("refs_change", 1);
        }
        out.extend([lines, invisible, far]);

        let mut hidden_names = Category::new("hidden_names");
        let listed = self.hidden_defined_names();
        for (name, scope, formula) in &listed {
            hidden_names.add("name", scope.map_or_else(|| name.clone(), |s| format!("{}!{name}", name_of(s))), formula, true);
        }
        if !listed.is_empty() {
            let used = self.model().workbook.worksheets.iter().map(|w| formula_cells(w, |f| listed.iter().any(|n| mentions_name(f, &n.0))).len()).sum();
            hidden_names.warn("formulas_break", used);
        }
        out.push(hidden_names);

        let mut data = Category::new("data_sheets");
        for t in &tables {
            let columns: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
            data.add("table", t.name.clone(), format!("{}; {}", t.rows, columns.join(", ")), false);
        }
        for m in &self.data_model.measures {
            data.add("measure", "", serde_json::to_string(m).unwrap_or_default(), false);
        }
        for d in &self.dashboards {
            data.add("dashboard", d.name.clone(), "", false);
        }
        for (table, rules) in &self.quality_rules {
            if !rules.is_empty() {
                data.add("quality", table.clone(), rules.len().to_string(), false);
            }
        }
        if data.count > 0 {
            data.warn("bridges_to_values", self.bridges.len());
            data.warn("pivots_frozen", self.pivots.iter().filter(|p| !matches!(p.source, PivotSource::Range { .. })).count());
            data.warn("history_cleared", 1);
            data.warn("sources_remain", assets.connectors.len() + assets.pipelines.len());
        }
        out.push(data);

        let mut queries = Category::new("queries");
        let mashup_in_xlsx = !self.power_query_parts.mashups.is_empty();
        match &assets.power_query {
            Some(m) => {
                for q in &m.queries {
                    queries.add("query", q.name.clone(), &q.code, mashup_in_xlsx);
                }
            }
            None if mashup_in_xlsx => queries.add("query", "Power Query", "", true),
            None => {}
        }
        for p in &assets.pipelines {
            let code = p.power_query.as_ref().map_or_else(|| serde_json::to_string(&p.pipeline).unwrap_or_default(), |o| o.m_code.clone());
            queries.add("pipeline", p.name.clone(), code, false);
        }
        for r in &assets.transform_runs {
            queries.add("run", r.output_table.clone(), &r.status, false);
        }
        for r in &assets.reports {
            queries.add("report", r.name.clone(), serde_json::to_string(&r.outputs).unwrap_or_default(), false);
        }
        out.push(queries);

        let mut connections = Category::new("connections");
        for c in &assets.connectors {
            let (kind, detail) = connector_detail(c);
            connections.add(kind, c.name.clone(), detail, false);
        }
        if let Some(xml) = &self.power_query_parts.connections {
            for (name, detail) in workbook_connections(xml) {
                connections.add("workbook", name, detail, true);
            }
        }
        out.push(connections);

        let mut links = Category::new("external_links");
        for (i, link) in self.external_links.iter().enumerate() {
            links.add("link", format!("[{}]", i + 1), link_target(link), true);
        }
        if links.count > 0 {
            links.warn("formulas_to_values", self.model().workbook.worksheets.iter().map(|w| formula_cells(w, refers_outside).len()).sum());
        }
        out.push(links);

        let mut pivots = Category::new("pivot_caches");
        for p in &self.pivots {
            let (kind, source) = match &p.source {
                PivotSource::Range { range } => ("cache", range.clone()),
                PivotSource::Table { name } => ("data_pivot", name.clone()),
                PivotSource::Model => ("data_pivot", String::new()),
            };
            pivots.add(kind, at(p.sheet, p.row, p.col), source, kind == "cache");
        }
        pivots.warn("pivots_frozen", pivots.count);
        out.push(pivots);

        let mut watches = Category::new("watches_solver");
        for w in &self.watches {
            watches.add("watch", at(w.sheet, w.row, w.col), "", false);
        }
        for m in &self.solver_models {
            watches.add("solver", name_of(m.sheet), format!("{} / {}", m.objective, m.variables), false);
        }
        for s in &self.scenarios {
            let values: Vec<String> = s.cells.iter().map(|(r, c, v)| format!("{}={v}", a1(*r, *c))).collect();
            watches.add("scenario", name_of(s.sheet), format!("{}: {} {}", s.name, values.join(", "), s.comment), true);
        }
        out.push(watches);

        let mut views = Category::new("custom_views");
        for v in &self.custom_views {
            views.add("view", v.name.clone(), "", true);
        }
        out.push(views);

        let mut headers = Category::new("headers_footers");
        for p in &self.page_setups {
            for text in header_texts(p) {
                headers.add("header", name_of(p.sheet), text, true);
            }
        }
        for v in &self.custom_views {
            for p in v.sheets.iter().filter_map(|s| s.page.as_ref()) {
                for text in header_texts(p) {
                    headers.add("view_header", v.name.clone(), text, true);
                }
            }
        }
        out.push(headers);
        Ok(out)
    }

    /// Removes one category of [`Self::inspect`]. `assets` are the project
    /// parts the app holds beside the workbook; they are edited in place.
    pub fn remove_inspected(&mut self, category: &str, assets: &mut ProjectAssets) -> Result<()> {
        match category {
            "comments" => self.remove_comments(),
            "properties" => {
                let meta = &mut self.um_model_mut().workbook.metadata;
                let old = (std::mem::take(&mut meta.creator), std::mem::take(&mut meta.created));
                let start = self.begin();
                std::sync::Arc::make_mut(&mut self.kept).forget_properties();
                self.commit_with_stash(start, Stash { properties: Some(old), external_links: None }).map(|_| ())
            }
            "hidden_sheets" => self.remove_hidden_sheets(),
            "hidden_rows_cols" => self.as_one_step(|wb| {
                for (s, _, _) in wb.sheets_with_state() {
                    let (rows, cols) = wb.hidden_runs(s);
                    for (a, b, _) in rows.into_iter().rev() {
                        wb.delete_rows(s, a, b - a + 1)?;
                    }
                    for (a, b, _) in cols.into_iter().rev() {
                        wb.delete_columns(s, a, b - a + 1)?;
                    }
                }
                Ok(())
            })
            .map(|_| ()),
            "invisible_cells" => self.clear_found(|wb, s| wb.invisible_cells(s).into_iter().map(|(r, c, _)| (r, c)).collect()),
            "far_cells" => self.clear_found(Workbook::far_cells),
            "hidden_names" => self
                .as_one_step(|wb| {
                    for (name, scope, _) in wb.hidden_defined_names() {
                        wb.delete_name(&name, scope)?;
                    }
                    Ok(())
                })
                .map(|_| ()),
            "data_sheets" => self.remove_data_sheets(),
            "queries" => {
                // Their connections and query tables mean nothing without the queries.
                if !self.power_query_parts.mashups.is_empty() {
                    self.power_query_parts = Default::default();
                }
                assets.power_query = None;
                assets.pipelines.clear();
                assets.transform_runs.clear();
                assets.reports.clear();
                Ok(())
            }
            "connections" => {
                assets.connectors.clear();
                self.power_query_parts.connections = None;
                self.power_query_parts.query_tables.clear();
                Ok(())
            }
            "external_links" => self.remove_external_links(),
            "pivot_caches" => {
                let start = self.begin();
                self.drop_pivots(|_| true);
                self.commit(start).map(|_| ())
            }
            "watches_solver" => {
                let start = self.begin();
                self.watches.clear();
                self.solver_models.clear();
                self.scenarios.clear();
                self.commit(start).map(|_| ())
            }
            "custom_views" => {
                let start = self.begin();
                self.custom_views.clear();
                self.commit(start).map(|_| ())
            }
            "headers_footers" => {
                let start = self.begin();
                self.page_setups.iter_mut().for_each(clear_headers);
                self.custom_views.iter_mut().flat_map(|v| v.sheets.iter_mut()).filter_map(|s| s.page.as_mut()).for_each(clear_headers);
                self.commit(start).map(|_| ())
            }
            other => Err(CellxError::Calc(format!("알 수 없는 검사 항목입니다: {other}"))),
        }
    }

    pub(crate) fn swap_stash(&mut self, stash: &mut Stash) {
        if let Some((creator, created)) = stash.properties.as_mut() {
            let meta = &mut self.um_model_mut().workbook.metadata;
            std::mem::swap(&mut meta.creator, creator);
            std::mem::swap(&mut meta.created, created);
        }
        if let Some(links) = stash.external_links.as_mut() {
            std::mem::swap(&mut self.external_links, links);
            self.model_mut().external_books = std::sync::Arc::new(crate::ooxml::external_books(&self.external_links));
        }
    }

    fn remove_comments(&mut self) -> Result<()> {
        for (s, _, _) in self.sheets_with_state() {
            let mut at: Vec<(i32, i32)> = self.memos(s)?.iter().map(|m| (m.row, m.col)).collect();
            at.extend(self.comment_threads(Some(s)).iter().map(|t| (t.row, t.col)));
            for (row, col) in at {
                self.guard(s, CellRange { r0: row, c0: col, r1: row, c1: col }, Guard::Objects)?;
            }
        }
        let start = self.begin();
        for ws in &mut self.um_model_mut().workbook.worksheets {
            ws.comments.clear();
        }
        self.threads.clear();
        self.persons.clear();
        self.commit(start).map(|_| ())
    }

    /// Removes pivot table definitions; their cells stay as plain values.
    fn drop_pivots(&mut self, which: impl Fn(&crate::extras::PivotDef) -> bool) {
        let gone: Vec<u32> = self.pivots.iter().filter(|p| which(p)).map(|p| p.id).collect();
        self.pivots.retain(|p| !gone.contains(&p.id));
        // A pivot chart goes on as a chart over the cells.
        self.unlink_pivot_charts();
        for slicer in &mut self.slicers {
            slicer.linked_pivots.retain(|p| !gone.contains(p));
            if slicer.pivot.is_some_and(|p| gone.contains(&p)) && !slicer.linked_pivots.is_empty() {
                slicer.pivot = Some(slicer.linked_pivots.remove(0));
            }
        }
        self.slicers.retain(|s| !s.pivot.is_some_and(|p| gone.contains(&p)));
    }

    fn remove_hidden_sheets(&mut self) -> Result<()> {
        self.book_guard()?;
        let gone: Vec<(u32, String)> = self.sheets_with_state().into_iter().filter(|s| s.2 != SheetState::Visible).map(|s| (s.0, s.1)).collect();
        if gone.is_empty() {
            return Ok(());
        }
        self.as_one_step(|wb| {
            let refers = |f: &str| gone.iter().any(|(_, n)| mentions_sheet(f, n));
            let names: Vec<(String, Option<u32>)> = wb.names().into_iter().filter(|n| refers(&n.formula) || n.scope.is_some_and(|s| gone.iter().any(|g| g.0 == s))).map(|n| (n.name, n.scope)).collect();
            for (name, scope) in names {
                wb.delete_name(&name, scope)?;
            }
            wb.drop_pivots(|p| matches!(&p.source, PivotSource::Range { range } if refers(range)));
            wb.charts.retain(|c| !refers(&c.range));
            wb.sparklines.retain(|g| !refers(&serde_json::to_string(g).unwrap_or_default()));
            for &(sheet, _) in gone.iter().rev() {
                wb.delete_sheet(sheet)?;
                // Views name their sheets by position.
                for view in &mut wb.custom_views {
                    view.sheets.retain(|s| s.sheet != sheet);
                    for s in view.sheets.iter_mut().filter(|s| s.sheet > sheet) {
                        s.sheet -= 1;
                        if let Some(page) = s.page.as_mut() {
                            page.sheet = s.sheet;
                        }
                    }
                    if view.active_sheet >= sheet {
                        view.active_sheet = view.active_sheet.saturating_sub(1);
                    }
                }
            }
            Ok(())
        })
        .map(|_| ())
    }

    /// Clears the contents of the cells `found` names on each sheet.
    fn clear_found(&mut self, found: impl Fn(&Workbook, u32) -> Vec<(i32, i32)>) -> Result<()> {
        self.as_one_step(|wb| {
            for (s, _, _) in wb.sheets_with_state() {
                let mut run: Option<CellRange> = None;
                for (row, col) in found(wb, s) {
                    match run.as_mut() {
                        Some(r) if r.r0 == row && r.c1 + 1 == col => r.c1 = col,
                        _ => {
                            if let Some(r) = run.replace(CellRange { r0: row, c0: col, r1: row, c1: col }) {
                                wb.clear_contents(s, r)?;
                            }
                        }
                    }
                }
                if let Some(r) = run {
                    wb.clear_contents(s, r)?;
                }
            }
            Ok(())
        })
        .map(|_| ())
    }

    /// Replaces a cell's formula by the value it shows.
    fn formula_to_value(&mut self, sheet: u32, row: i32, col: i32) -> Result<()> {
        let input = match self.model().get_cell_value_by_index(sheet, row, col)? {
            CellValue::None => String::new(),
            CellValue::Number(n) => n.to_string(),
            CellValue::Boolean(b) => if b { "TRUE" } else { "FALSE" }.to_string(),
            CellValue::String(s) => match self.value(sheet, row, col)? {
                Scalar::Error(e) => e,
                _ => format!("'{s}"),
            },
        };
        self.um.set_user_input(sheet, row, col, &input)?;
        Ok(())
    }

    fn remove_external_links(&mut self) -> Result<()> {
        self.recalc()?;
        let start = self.begin();
        for (s, _, _) in self.sheets_with_state() {
            let cells = formula_cells(self.model().workbook.worksheet(s)?, refers_outside);
            for (r, c) in cells {
                self.formula_to_value(s, r, c)?;
            }
        }
        let names: Vec<(String, Option<u32>)> = self.names().into_iter().filter(|n| refers_outside(&n.formula)).map(|n| (n.name, n.scope)).collect();
        for (name, scope) in names {
            self.um.delete_defined_name(&name, scope)?;
        }
        let old = std::mem::take(&mut self.external_links);
        self.model_mut().external_books = Default::default();
        self.commit_with_stash(start, Stash { properties: None, external_links: Some(old) }).map(|_| ())
    }

    /// Drops the data sheets and what is built on them. Bridge formulas become
    /// their values, and the data file is written anew so that nothing of the
    /// rows is left in its free space. Cannot be undone.
    fn remove_data_sheets(&mut self) -> Result<()> {
        self.recalc()?;
        let bridged: Vec<(u32, i32, i32)> = self.bridges.keys().copied().collect();
        for (s, r, c) in bridged {
            self.formula_to_value(s, r, c)?;
        }
        self.bridges.clear();
        for t in self.tables()? {
            self.drop_table(&t.name)?;
        }
        self.data_model = Default::default();
        self.model_version += 1;
        self.dashboards.clear();
        self.quality_rules.clear();
        self.drop_pivots(|p| !matches!(p.source, PivotSource::Range { .. }));
        self.clear_history();
        if let Some(old) = self.data_path().map(|p| p.to_path_buf()) {
            self.persist_data_to_work_dir()?;
            let _ = std::fs::remove_file(old);
        }
        self.recalc()?;
        Ok(())
    }
}

fn header_texts(p: &crate::sheetopts::PageSetup) -> Vec<String> {
    [&p.header, &p.footer, &p.first_header, &p.first_footer, &p.even_header, &p.even_footer]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_empty())
        .cloned()
        .collect()
}

fn clear_headers(p: &mut crate::sheetopts::PageSetup) {
    for part in [&mut p.header, &mut p.footer, &mut p.first_header, &mut p.first_footer, &mut p.even_header, &mut p.even_footer] {
        *part = Default::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_told_apart() {
        assert!(mentions_sheet("=Secret!A1+1", "secret"));
        assert!(mentions_sheet("=SUM('My data'!A1:B2)", "My data"));
        assert!(!mentions_sheet("=NotSecret!A1", "Secret"));
        assert!(refers_outside("=[1]Sheet1!A1"));
        assert!(refers_outside("=SUM('[2]My sheet'!A1)"));
        assert!(!refers_outside("=R[1]C[2]+Table1[2020]"));
        assert!(mentions_name("=rate*2", "Rate"));
        assert!(!mentions_name("=rates*2", "rate"));
    }

    #[test]
    fn database_addresses_never_show_a_password() {
        assert_eq!(database_address("postgres://kim:pw@db.local:5432/sales?password=x"), ("kim".into(), "db.local:5432".into(), "sales".into()));
        assert_eq!(bare_url("https://u:pw@api.local/v1/x?token=abc"), "https://api.local/v1/x");
        let xml = br#"<connections><connection name="c"><dbPr connection="Provider=SQLOLEDB;Data Source=srv;Initial Catalog=hr;User ID=kim;Password=hunter2"/></connection></connections>"#;
        let shown = workbook_connections(xml);
        assert!(shown[0].1.contains("Data Source=srv") && shown[0].1.contains("User ID=kim"));
        assert!(!shown[0].1.contains("hunter2"));
    }
}
