//! Threaded comments (Excel's 메모 with replies; CellX calls them 댓글, as the
//! older notes already are 메모): the model, the editing actions, how they move
//! with their cells, and the `[MS-XLSX]` parts
//! (`xl/threadedComments/threadedComment*.xml`, `xl/persons/person.xml`).

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::{CellxError, Result};
use crate::ooxml::{self, esc};
use crate::refs::column_name;
use crate::sheetopts::Guard;
use crate::workbook::{CellRange, RecalcStats, Workbook};

const NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
pub(crate) const THREAD_REL: &str = "http://schemas.microsoft.com/office/2017/10/relationships/threadedComment";
pub(crate) const PERSON_REL: &str = "http://schemas.microsoft.com/office/2017/10/relationships/person";
pub(crate) const THREAD_TYPE: &str = "application/vnd.ms-excel.threadedcomments+xml";
pub(crate) const PERSON_TYPE: &str = "application/vnd.ms-excel.person+xml";
/// The longest text of one entry (Excel's limit for a cell and a comment).
const MAX_TEXT: usize = 32_767;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mention {
    person: String,
    id: String,
    start: u32,
    length: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    id: String,
    person: String,
    /// `dT`, UTC, as written in the file.
    date: Option<String>,
    text: String,
    mentions: Vec<Mention>,
    /// `<extLst>` as read.
    ext: String,
}

/// One thread on a cell: the first entry is the comment, the rest its replies.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Thread {
    pub(crate) sheet: u32,
    pub(crate) row: i32,
    pub(crate) col: i32,
    done: Option<bool>,
    entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Person {
    id: String,
    name: String,
    user_id: Option<String>,
    provider: Option<String>,
    ext: String,
}

/// The parts as read, written again as they were while they still say the same.
#[derive(Clone, Debug, Default)]
pub(crate) struct ThreadSources {
    threads: Vec<String>,
    persons: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CommentEntry {
    pub id: String,
    pub author: String,
    /// UTC, ISO 8601 ending in `Z` (empty when the file has none).
    pub date: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CommentThread {
    pub sheet: u32,
    pub row: i32,
    pub col: i32,
    pub resolved: bool,
    /// The comment first, then the replies.
    pub entries: Vec<CommentEntry>,
}

/// A new `{XXXXXXXX-XXXX-4XXX-8XXX-XXXXXXXXXXXX}`.
fn new_guid() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut h = Sha256::new();
    h.update(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0).to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    h.update(COUNT.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    // The address of a randomly keyed value differs between machines and runs.
    h.update(std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), 0u8).to_le_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&h.finalize()[..16]);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02X}")).collect();
    format!("{{{}-{}-{}-{}-{}}}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// `YYYY-MM-DDTHH:MM:SS.ss` of a time since 1970, UTC.
fn utc_stamp(secs: u64, millis: u32) -> String {
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let t = secs % 86_400;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:02}", t / 3600, t / 60 % 60, t % 60, millis / 10)
}

fn now() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    utc_stamp(d.as_secs(), d.subsec_millis())
}

/// `dT` for the screen: it is UTC, so say so when the file does not.
fn zoned(date: &str) -> String {
    let time = date.split_once('T').map_or("", |(_, t)| t);
    if time.is_empty() || time.contains(['Z', '+', '-']) {
        date.to_string()
    } else {
        format!("{date}Z")
    }
}

fn cell_name(row: i32, col: i32) -> String {
    format!("{}{row}", column_name(col))
}

fn parse_ref(r: &str) -> Option<(i32, i32)> {
    let r: String = r.split(':').next()?.chars().filter(|c| *c != '$').collect();
    let at = r.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = r.split_at(at);
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let col = letters.chars().try_fold(0i32, |n, c| c.is_ascii_alphabetic().then(|| n * 26 + (c.to_ascii_uppercase() as i32 - 'A' as i32 + 1)))?;
    Some((digits.parse().ok()?, col))
}

/// The text of an `<extLst>` child, kept only when it needs no prefix of its own.
fn ext_of(xml: &str, node: roxmltree::Node) -> String {
    node.children()
        .find(|c| c.tag_name().name() == "extLst")
        .map(|c| &xml[c.range()])
        .filter(|s| s.starts_with("<extLst"))
        .unwrap_or_default()
        .to_string()
}

fn parse_persons(xml: &str) -> Vec<Person> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    doc.root_element()
        .children()
        .filter(|n| n.tag_name().name() == "person")
        .filter_map(|n| {
            Some(Person {
                id: n.attribute("id")?.to_string(),
                name: n.attribute("displayName").unwrap_or_default().to_string(),
                user_id: n.attribute("userId").map(str::to_string),
                provider: n.attribute("providerId").map(str::to_string),
                ext: ext_of(xml, n),
            })
        })
        .collect()
}

/// The threads of one part, in the order of their first comments. Nothing is
/// dropped: a reply whose comment is missing starts a thread of its own.
fn parse_threads(xml: &str) -> Vec<Thread> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    let mut out: Vec<Thread> = Vec::new();
    // Comment id → thread, and cell → thread.
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut cells: HashMap<(i32, i32), usize> = HashMap::new();
    let mut replies = Vec::new();
    for n in doc.root_element().children().filter(|n| n.tag_name().name() == "threadedComment") {
        let Some(id) = n.attribute("id") else { continue };
        let entry = Entry {
            id: id.to_string(),
            person: n.attribute("personId").unwrap_or_default().to_string(),
            date: n.attribute("dT").map(str::to_string),
            text: n.children().find(|c| c.tag_name().name() == "text").and_then(|c| c.text()).unwrap_or_default().to_string(),
            mentions: n
                .children()
                .find(|c| c.tag_name().name() == "mentions")
                .into_iter()
                .flat_map(|m| m.children().filter(|c| c.tag_name().name() == "mention"))
                .map(|m| Mention {
                    person: m.attribute("mentionpersonId").unwrap_or_default().to_string(),
                    id: m.attribute("mentionId").unwrap_or_default().to_string(),
                    start: m.attribute("startIndex").and_then(|v| v.parse().ok()).unwrap_or(0),
                    length: m.attribute("length").and_then(|v| v.parse().ok()).unwrap_or(0),
                })
                .collect(),
            ext: ext_of(xml, n),
        };
        let at = n.attribute("ref").and_then(parse_ref);
        let done = n.attribute("done").map(|v| v == "1" || v == "true");
        match n.attribute("parentId") {
            Some(parent) => replies.push((parent.to_string(), at, done, entry)),
            None => {
                let Some((row, col)) = at else { continue };
                if let Some(&i) = cells.get(&(row, col)) {
                    ids.insert(entry.id.clone(), i);
                    out[i].entries.push(entry);
                } else {
                    ids.insert(entry.id.clone(), out.len());
                    cells.insert((row, col), out.len());
                    out.push(Thread { sheet: 0, row, col, done, entries: vec![entry] });
                }
            }
        }
    }
    for (parent, at, done, entry) in replies {
        if let Some(&i) = ids.get(&parent).or_else(|| at.and_then(|c| cells.get(&c))) {
            ids.insert(entry.id.clone(), i);
            out[i].entries.push(entry);
        } else if let Some((row, col)) = at {
            ids.insert(entry.id.clone(), out.len());
            cells.insert((row, col), out.len());
            out.push(Thread { sheet: 0, row, col, done, entries: vec![entry] });
        }
    }
    out
}

fn threads_xml(threads: &[&Thread]) -> String {
    let mut body = String::new();
    for t in threads {
        let root = t.entries.first().map(|e| e.id.clone()).unwrap_or_default();
        for (i, e) in t.entries.iter().enumerate() {
            body.push_str(&format!(r#"<threadedComment ref="{}""#, cell_name(t.row, t.col)));
            if let Some(d) = &e.date {
                body.push_str(&format!(r#" dT="{}""#, esc(d)));
            }
            body.push_str(&format!(r#" personId="{}" id="{}""#, esc(&e.person), esc(&e.id)));
            if i > 0 {
                body.push_str(&format!(r#" parentId="{}""#, esc(&root)));
            } else if let Some(done) = t.done {
                body.push_str(&format!(r#" done="{}""#, u8::from(done)));
            }
            body.push_str(&format!("><text>{}</text>", esc(&e.text)));
            if !e.mentions.is_empty() {
                body.push_str("<mentions>");
                for m in &e.mentions {
                    body.push_str(&format!(
                        r#"<mention mentionpersonId="{}" mentionId="{}" startIndex="{}" length="{}"/>"#,
                        esc(&m.person),
                        esc(&m.id),
                        m.start,
                        m.length
                    ));
                }
                body.push_str("</mentions>");
            }
            body.push_str(&e.ext);
            body.push_str("</threadedComment>");
        }
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ThreadedComments xmlns="{NS}" xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{body}</ThreadedComments>"#
    )
}

fn persons_xml(persons: &[Person]) -> String {
    let body: String = persons
        .iter()
        .map(|p| {
            let mut s = format!(r#"<person displayName="{}" id="{}""#, esc(&p.name), esc(&p.id));
            if let Some(u) = &p.user_id {
                s.push_str(&format!(r#" userId="{}""#, esc(u)));
            }
            if let Some(v) = &p.provider {
                s.push_str(&format!(r#" providerId="{}""#, esc(v)));
            }
            if p.ext.is_empty() {
                s + "/>"
            } else {
                format!("{s}>{}</person>", p.ext)
            }
        })
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><personList xmlns="{NS}" xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{body}</personList>"#
    )
}

fn author_of(author: &str) -> Result<&str> {
    let a = author.trim();
    if a.is_empty() {
        return Err(CellxError::Calc("댓글에 쓸 이름을 먼저 정하세요".into()));
    }
    Ok(a)
}

fn text_of(text: &str) -> Result<String> {
    let t = text.replace("\r\n", "\n");
    // Characters XML cannot hold would make a file nothing can open.
    let t: String = t.chars().filter(|&c| matches!(c, '\t' | '\n') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}')).collect();
    if t.trim().is_empty() {
        return Err(CellxError::Calc("댓글 내용을 입력하세요".into()));
    }
    if t.chars().count() > MAX_TEXT {
        return Err(CellxError::Calc("댓글은 32,767자까지 쓸 수 있습니다".into()));
    }
    Ok(t)
}

impl Workbook {
    fn person_name(&self, id: &str) -> &str {
        self.persons.iter().find(|p| p.id == id).map_or("", |p| p.name.as_str())
    }

    /// The people the file lists as comment authors.
    pub(crate) fn person_names(&self) -> Vec<String> {
        self.persons.iter().map(|p| p.name.clone()).collect()
    }

    /// The threads of one sheet, or of the whole workbook, in sheet, row and column order.
    pub fn comment_threads(&self, sheet: Option<u32>) -> Vec<CommentThread> {
        let mut out: Vec<CommentThread> = self
            .threads
            .iter()
            .filter(|t| sheet.is_none_or(|s| s == t.sheet))
            .map(|t| CommentThread {
                sheet: t.sheet,
                row: t.row,
                col: t.col,
                resolved: t.done == Some(true),
                entries: t
                    .entries
                    .iter()
                    .map(|e| CommentEntry {
                        id: e.id.clone(),
                        author: self.person_name(&e.person).to_string(),
                        date: e.date.as_deref().map(zoned).unwrap_or_default(),
                        text: e.text.clone(),
                    })
                    .collect(),
            })
            .collect();
        out.sort_by_key(|t| (t.sheet, t.row, t.col));
        out
    }

    pub(crate) fn thread_at(&self, sheet: u32, row: i32, col: i32) -> Option<usize> {
        self.threads.iter().position(|t| t.sheet == sheet && t.row == row && t.col == col)
    }

    /// Comments are objects of the sheet: locked with them on a protected sheet.
    fn comment_guard(&self, sheet: u32, row: i32, col: i32) -> Result<()> {
        self.guard(sheet, CellRange { r0: row, c0: col, r1: row, c1: col }, Guard::Objects)
    }

    fn new_entry(&mut self, author: &str, text: String) -> Entry {
        let person = match self.persons.iter().find(|p| p.name == author && p.provider.as_deref() == Some("None")) {
            Some(p) => p.id.clone(),
            None => {
                let id = new_guid();
                self.persons.push(Person {
                    id: id.clone(),
                    name: author.to_string(),
                    user_id: Some(author.to_string()),
                    provider: Some("None".into()),
                    ext: String::new(),
                });
                id
            }
        };
        Entry { id: new_guid(), person, date: Some(now()), text, mentions: Vec::new(), ext: String::new() }
    }

    /// A new comment on a cell, or a reply when the cell has one.
    pub fn add_comment(&mut self, sheet: u32, row: i32, col: i32, author: &str, text: &str) -> Result<RecalcStats> {
        let (author, text) = (author_of(author)?, text_of(text)?);
        self.model().workbook.worksheet(sheet)?;
        self.comment_guard(sheet, row, col)?;
        let at = self.thread_at(sheet, row, col);
        match at {
            Some(i) if self.threads[i].done == Some(true) => {
                return Err(CellxError::Calc("해결된 댓글입니다. 다시 연 다음 답글을 쓰세요".into()))
            }
            None if self.memos(sheet)?.iter().any(|m| m.row == row && m.col == col) => {
                return Err(CellxError::Calc("메모가 있는 셀에는 댓글을 달 수 없습니다. 메모를 먼저 삭제하세요".into()))
            }
            _ => {}
        }
        let start = self.begin();
        let entry = self.new_entry(author, text);
        match at {
            Some(i) => self.threads[i].entries.push(entry),
            None => self.threads.push(Thread { sheet, row, col, done: None, entries: vec![entry] }),
        }
        self.commit(start)
    }

    /// (thread, entry) of an id.
    fn find_entry(&self, id: &str) -> Result<(usize, usize)> {
        self.threads
            .iter()
            .enumerate()
            .find_map(|(i, t)| t.entries.iter().position(|e| e.id == id).map(|j| (i, j)))
            .ok_or_else(|| CellxError::Calc("댓글을 찾을 수 없습니다".into()))
    }

    fn own_entry(&self, id: &str, author: &str) -> Result<(usize, usize)> {
        let (i, j) = self.find_entry(id)?;
        if self.person_name(&self.threads[i].entries[j].person) != author_of(author)? {
            return Err(CellxError::Calc("내가 쓴 댓글만 고치거나 삭제할 수 있습니다".into()));
        }
        let t = &self.threads[i];
        self.comment_guard(t.sheet, t.row, t.col)?;
        Ok((i, j))
    }

    pub fn edit_comment(&mut self, id: &str, author: &str, text: &str) -> Result<RecalcStats> {
        let text = text_of(text)?;
        let (i, j) = self.own_entry(id, author)?;
        let start = self.begin();
        let e = &mut self.threads[i].entries[j];
        if e.text != text {
            // The mentions' positions were into the old text.
            e.mentions.clear();
            e.text = text;
        }
        self.commit(start)
    }

    /// Deletes a reply; deleting the comment itself deletes the thread.
    pub fn delete_comment(&mut self, id: &str, author: &str) -> Result<RecalcStats> {
        let (i, j) = self.own_entry(id, author)?;
        let start = self.begin();
        if j == 0 {
            self.threads.remove(i);
        } else {
            self.threads[i].entries.remove(j);
        }
        self.commit(start)
    }

    /// Resolves or reopens the thread that holds `id`.
    pub fn resolve_comment(&mut self, id: &str, resolved: bool) -> Result<RecalcStats> {
        let (i, _) = self.find_entry(id)?;
        let t = &self.threads[i];
        self.comment_guard(t.sheet, t.row, t.col)?;
        let start = self.begin();
        self.threads[i].done = Some(resolved);
        self.commit(start)
    }

    // ------------------------------------------------------------ moving with the cells

    /// Rows `r.r0 + i` now hold what `sources[i]` held: comments and notes go
    /// with them, and those of rows that are gone go too.
    pub(crate) fn comments_reordered(&mut self, sheet: u32, r: CellRange, sources: &[Option<i32>]) {
        let has_thread = self.threads.iter().any(|t| t.sheet == sheet && r.contains(t.row, t.col));
        let has_note = self
            .model()
            .workbook
            .worksheet(sheet)
            .is_ok_and(|ws| ws.comments.iter().any(|c| parse_ref(&c.cell_ref).is_some_and(|(row, col)| r.contains(row, col))));
        if !has_thread && !has_note {
            return;
        }
        let to: HashMap<i32, i32> = sources.iter().enumerate().filter_map(|(i, src)| Some(((*src)?, r.r0 + i as i32))).collect();
        self.threads.retain_mut(|t| {
            if t.sheet != sheet || !r.contains(t.row, t.col) {
                return true;
            }
            to.get(&t.row).map(|row| t.row = *row).is_some()
        });
        // Comments do not change values: no need to mark the model as changed untracked.
        if let Some(ws) = self.um.get_model_mut().workbook.worksheets.get_mut(sheet as usize) {
            ws.comments.retain_mut(|c| {
                let Some((row, col)) = parse_ref(&c.cell_ref).filter(|&(row, col)| r.contains(row, col)) else { return true };
                to.get(&row).map(|row| c.cell_ref = cell_name(*row, col)).is_some()
            });
        }
    }

    /// Cut cells were pasted at `(sheet, row, col)`: their comments and notes
    /// move there, over what the target cells had.
    pub(crate) fn comments_cut(&mut self, from: u32, src: CellRange, sheet: u32, row: i32, col: i32, transpose: bool) {
        let target_of = |r: i32, c: i32| {
            let (dr, dc) = (r - src.r0, c - src.c0);
            if transpose {
                (row + dc, col + dr)
            } else {
                (row + dr, col + dc)
            }
        };
        let (r1, c1) = target_of(src.r1, src.c1);
        let target = CellRange { r0: row, c0: col, r1, c1 };
        let moving = |s: u32, r: i32, c: i32| s == from && src.contains(r, c);
        self.threads.retain(|t| moving(t.sheet, t.row, t.col) || !(t.sheet == sheet && target.contains(t.row, t.col)));
        for t in &mut self.threads {
            if moving(t.sheet, t.row, t.col) {
                (t.row, t.col) = target_of(t.row, t.col);
                t.sheet = sheet;
            }
        }
        let sheets = &mut self.um.get_model_mut().workbook.worksheets;
        let mut moved = Vec::new();
        if let Some(ws) = sheets.get_mut(from as usize) {
            ws.comments.retain(|c| match parse_ref(&c.cell_ref).filter(|&(r, c)| src.contains(r, c)) {
                Some((r, col)) => {
                    let (r, col) = target_of(r, col);
                    moved.push(ironcalc_base::types::Comment { cell_ref: cell_name(r, col), ..c.clone() });
                    false
                }
                None => true,
            });
        }
        if let Some(ws) = sheets.get_mut(sheet as usize) {
            ws.comments.retain(|c| !parse_ref(&c.cell_ref).is_some_and(|(r, c)| target.contains(r, c)));
            ws.comments.extend(moved);
        }
    }

    /// 선택하여 붙여넣기 → 메모·댓글: the comments and notes of `src` are copied to
    /// the block at `(row, col)`; target cells whose source has none keep theirs.
    pub(crate) fn comments_copy(&mut self, from: u32, src: CellRange, sheet: u32, at: (i32, i32), transpose: bool) {
        let target_of = |r: i32, c: i32| {
            let (dr, dc) = (r - src.r0, c - src.c0);
            if transpose {
                (at.0 + dc, at.1 + dr)
            } else {
                (at.0 + dr, at.1 + dc)
            }
        };
        let mut threads: Vec<Thread> = self.threads.iter().filter(|t| t.sheet == from && src.contains(t.row, t.col)).cloned().collect();
        for t in &mut threads {
            (t.row, t.col) = target_of(t.row, t.col);
            t.sheet = sheet;
            for e in &mut t.entries {
                e.id = new_guid();
            }
        }
        let mut notes = Vec::new();
        if let Some(ws) = self.model().workbook.worksheets.get(from as usize) {
            for c in &ws.comments {
                if let Some((r, col)) = parse_ref(&c.cell_ref).filter(|&(r, c)| src.contains(r, c)) {
                    let (r, col) = target_of(r, col);
                    notes.push(((r, col), ironcalc_base::types::Comment { cell_ref: cell_name(r, col), ..c.clone() }));
                }
            }
        }
        // A cell holds a note or a thread, never both.
        let taken: std::collections::BTreeSet<(i32, i32)> =
            threads.iter().map(|t| (t.row, t.col)).chain(notes.iter().map(|(at, _)| *at)).collect();
        self.threads.retain(|t| t.sheet != sheet || !taken.contains(&(t.row, t.col)));
        self.threads.extend(threads);
        if let Some(ws) = self.um.get_model_mut().workbook.worksheets.get_mut(sheet as usize) {
            ws.comments.retain(|c| !parse_ref(&c.cell_ref).is_some_and(|at| taken.contains(&at)));
            ws.comments.extend(notes.into_iter().map(|(_, c)| c));
        }
    }

    /// The copy of a sheet gets comments of its own (ids are unique in a workbook).
    pub(crate) fn copy_sheet_comments(&mut self, from: u32, to: u32) {
        let mut copies: Vec<Thread> = self.threads.iter().filter(|t| t.sheet == from).cloned().collect();
        for t in &mut copies {
            t.sheet = to;
            for e in &mut t.entries {
                e.id = new_guid();
            }
        }
        self.threads.extend(copies);
    }

    /// Adds a reply without its own undo step or protection check (the marked
    /// copy of a comparison, where a cell with a comment cannot also have a note).
    pub(crate) fn push_reply(&mut self, thread: usize, author: &str, text: &str) {
        let entry = self.new_entry(author, text.to_string());
        self.threads[thread].entries.push(entry);
    }

    // ------------------------------------------------------------ xlsx

    /// Reads the thread and person parts. The legacy comment Excel writes beside
    /// each thread (author `tc={id}`), which was read as a note, is taken out.
    pub(crate) fn import_threads(&mut self, xlsx: &[u8]) {
        let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return };
        if !zip.file_names().any(|n| n.is_ok_and(|n| n.to_ascii_lowercase().contains("threadedcomment"))) {
            return;
        }
        for (_, kind, target, external) in ooxml::rels_raw(&mut zip, "xl/workbook.xml") {
            if !external && kind == PERSON_REL {
                if let Some(xml) = ooxml::read_part(&mut zip, &ooxml::resolve("xl", &target)) {
                    self.persons.extend(parse_persons(&xml));
                    self.thread_sources.persons = Some(xml);
                }
            }
        }
        for (sheet, part) in ooxml::sheet_part_names(&mut zip).into_iter().enumerate() {
            let sheet = sheet as u32;
            let dir = part.rsplit_once('/').map_or("", |(d, _)| d).to_string();
            let rels = ooxml::rels_raw(&mut zip, &part);
            let mut threads = Vec::new();
            for (_, kind, target, external) in &rels {
                if !*external && kind == THREAD_REL {
                    if let Some(xml) = ooxml::read_part(&mut zip, &ooxml::resolve(&dir, target)) {
                        threads.extend(parse_threads(&xml));
                        self.thread_sources.threads.push(xml);
                    }
                }
            }
            if threads.is_empty() {
                continue;
            }
            // Comment id → the cell of its legacy placeholder, which wins over the thread's own.
            let mut legacy: HashMap<String, (i32, i32)> = HashMap::new();
            for (_, kind, target, external) in &rels {
                if *external || !kind.ends_with("/comments") {
                    continue;
                }
                let Some(xml) = ooxml::read_part(&mut zip, &ooxml::resolve(&dir, target)) else { continue };
                let Ok(doc) = roxmltree::Document::parse(&xml) else { continue };
                let authors: Vec<&str> = doc.descendants().filter(|n| n.tag_name().name() == "author").map(|n| n.text().unwrap_or("")).collect();
                for c in doc.descendants().filter(|n| n.tag_name().name() == "comment") {
                    let author = c.attribute("authorId").and_then(|i| i.parse::<usize>().ok()).and_then(|i| authors.get(i));
                    if let (Some(id), Some(at)) = (author.and_then(|a| a.strip_prefix("tc=")), c.attribute("ref").and_then(parse_ref)) {
                        legacy.insert(id.to_string(), at);
                    }
                }
            }
            let mut placeholders: HashSet<(i32, i32)> = HashSet::new();
            for mut t in threads {
                placeholders.insert((t.row, t.col));
                if let Some(&at) = t.entries.first().and_then(|e| legacy.get(&e.id)) {
                    (t.row, t.col) = at;
                    placeholders.insert(at);
                }
                t.sheet = sheet;
                self.threads.push(t);
            }
            if let Some(ws) = self.um.get_model_mut().workbook.worksheets.get_mut(sheet as usize) {
                ws.comments.retain(|c| !parse_ref(&c.cell_ref).is_some_and(|at| placeholders.contains(&at)));
            }
        }
    }

    /// The thread part of a sheet, if it has comments.
    pub(crate) fn thread_part(&self, sheet: u32) -> Option<String> {
        let now: Vec<Thread> = self.threads.iter().filter(|t| t.sheet == sheet).map(|t| Thread { sheet: 0, ..t.clone() }).collect();
        if now.is_empty() {
            return None;
        }
        let same = self.thread_sources.threads.iter().find(|xml| parse_threads(xml) == now);
        Some(same.cloned().unwrap_or_else(|| threads_xml(&now.iter().collect::<Vec<_>>())))
    }

    pub(crate) fn person_part(&self) -> Option<String> {
        if self.persons.is_empty() {
            return None;
        }
        let same = self.thread_sources.persons.as_ref().filter(|xml| parse_persons(xml) == self.persons);
        Some(same.cloned().unwrap_or_else(|| persons_xml(&self.persons)))
    }

    /// The legacy comments older programs show: (row, col, `tc={id}`, id, text).
    pub(crate) fn thread_placeholders(&self, sheet: u32) -> Vec<(i32, i32, String, String)> {
        self.threads
            .iter()
            .filter(|t| t.sheet == sheet)
            .filter_map(|t| {
                let root = t.entries.first()?;
                let mut text = String::from(
                    "[Threaded comment]\n\nYour version of Excel allows you to read this threaded comment; however, any edits to it will get removed if the file is opened in a newer version of Excel. Learn more: https://go.microsoft.com/fwlink/?linkid=870924\n",
                );
                for (i, e) in t.entries.iter().enumerate() {
                    let head = if i == 0 { "Comment" } else { "Reply" };
                    text.push_str(&format!("\n{head}:\n    {}", e.text));
                }
                let text: String = text.chars().take(MAX_TEXT).collect();
                Some((t.row, t.col, root.id.clone(), text))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn parts(bytes: &[u8]) -> HashMap<String, String> {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut out = HashMap::new();
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            let mut s = String::new();
            if f.read_to_string(&mut s).is_ok() {
                out.insert(f.name().unwrap().to_string(), s);
            }
        }
        out
    }

    fn reopen(wb: &Workbook) -> Workbook {
        let dir = std::env::temp_dir().join(format!("cellx-threads-{}", new_guid()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.xlsx");
        std::fs::write(&path, wb.xlsx_bytes().unwrap()).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        back
    }

    fn texts(wb: &Workbook) -> Vec<(u32, i32, i32, Vec<String>)> {
        wb.comment_threads(None).into_iter().map(|t| (t.sheet, t.row, t.col, t.entries.into_iter().map(|e| e.text).collect())).collect()
    }

    fn first_id(wb: &Workbook) -> String {
        wb.comment_threads(None)[0].entries[0].id.clone()
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(utc_stamp(0, 0), "1970-01-01T00:00:00.00");
        assert_eq!(utc_stamp(1_709_251_199, 990), "2024-02-29T23:59:59.99");
        assert_eq!(zoned("2024-02-29T23:59:59.99"), "2024-02-29T23:59:59.99Z");
        assert_eq!(zoned("2024-02-29T23:59:59+09:00"), "2024-02-29T23:59:59+09:00");
    }

    #[test]
    fn add_reply_edit_resolve_delete_and_undo() {
        let mut wb = Workbook::new().unwrap();
        assert!(wb.add_comment(0, 1, 1, " ", "x").is_err());
        wb.add_comment(0, 2, 2, "나", "첫 댓글").unwrap();
        wb.add_comment(0, 2, 2, "동료", "답글 <&>").unwrap();
        let id = first_id(&wb);
        assert!(wb.edit_comment(&id, "동료", "남의 글").is_err());
        wb.edit_comment(&id, "나", "고친 댓글").unwrap();
        wb.resolve_comment(&id, true).unwrap();
        assert!(wb.add_comment(0, 2, 2, "나", "해결 뒤").is_err());
        assert!(wb.comment_threads(Some(0))[0].resolved);
        wb.undo().unwrap();
        assert!(!wb.comment_threads(None)[0].resolved);
        wb.redo().unwrap();
        wb.resolve_comment(&id, false).unwrap();
        wb.delete_comment(&id, "나").unwrap();
        assert!(wb.comment_threads(None).is_empty());
        wb.undo().unwrap();
        assert_eq!(texts(&wb), vec![(0, 2, 2, vec!["고친 댓글".to_string(), "답글 <&>".to_string()])]);
    }

    #[test]
    fn a_cell_has_a_note_or_a_comment_and_protection_locks_both() {
        let mut wb = Workbook::new().unwrap();
        wb.set_memo(0, 1, 1, Some("메모")).unwrap();
        assert!(wb.add_comment(0, 1, 1, "나", "x").is_err());
        wb.add_comment(0, 2, 1, "나", "x").unwrap();
        assert!(wb.set_memo(0, 2, 1, Some("y")).is_err());
        let id = first_id(&wb);
        wb.protect_sheet(0, None, Default::default()).unwrap();
        assert!(wb.add_comment(0, 3, 1, "나", "x").is_err());
        assert!(wb.edit_comment(&id, "나", "y").is_err());
        assert!(wb.resolve_comment(&id, true).is_err());
        assert!(wb.delete_comment(&id, "나").is_err());
        assert!(wb.set_memo(0, 1, 1, None).is_err());
    }

    #[test]
    fn xlsx_round_trip_keeps_ids_and_writes_the_legacy_comment() {
        let mut wb = Workbook::new().unwrap();
        wb.add_comment(0, 2, 3, "나", "질문").unwrap();
        wb.add_comment(0, 2, 3, "나", "답").unwrap();
        wb.set_memo(0, 5, 1, Some("그냥 메모")).unwrap();
        wb.resolve_comment(&first_id(&wb), true).unwrap();
        let p = parts(&wb.xlsx_bytes().unwrap());
        let threads = &p["xl/threadedComments/threadedComment1.xml"];
        assert!(threads.contains(r#"done="1""#) && threads.contains("parentId="), "{threads}");
        assert!(p["xl/persons/person.xml"].contains(r#"providerId="None""#));
        assert!(p["xl/_rels/workbook.xml.rels"].contains(PERSON_REL));
        assert!(p["xl/worksheets/_rels/sheet1.xml.rels"].contains(THREAD_REL));
        assert!(p["[Content_Types].xml"].contains(THREAD_TYPE) && p["[Content_Types].xml"].contains(PERSON_TYPE));
        let legacy = &p["xl/comments1.xml"];
        let id = first_id(&wb);
        assert!(legacy.contains(&format!("<author>tc={id}</author>")) && legacy.contains(&format!(r#"xr:uid="{id}""#)), "{legacy}");
        assert!(roxmltree::Document::parse(legacy).is_ok());

        let back = reopen(&wb);
        assert_eq!(back.comment_threads(None), wb.comment_threads(None));
        assert_eq!(back.memos(0).unwrap().len(), 1, "the placeholder is not a note");
        let again = parts(&back.xlsx_bytes().unwrap());
        assert_eq!(again["xl/threadedComments/threadedComment1.xml"], *threads);
        assert_eq!(again["xl/persons/person.xml"], p["xl/persons/person.xml"]);
    }

    /// An older CellX would turn a comment into a plain note, so the project says it is newer.
    #[test]
    fn a_project_keeps_comments_and_asks_for_the_newer_format() {
        let mut wb = Workbook::new().unwrap();
        assert_eq!(crate::project::format_version_for(&wb), 1);
        wb.add_comment(0, 1, 1, "나", "저장").unwrap();
        assert_eq!(crate::project::format_version_for(&wb), 4);
        let path = std::env::temp_dir().join(format!("cellx-threads-{}.cellx", new_guid()));
        crate::project::save_project(&mut wb, &path).unwrap();
        let back = crate::project::open_project(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(back.comment_threads(None), wb.comment_threads(None));
        assert!(back.memos(0).unwrap().is_empty());
    }

    /// A file as another program writes it: mentions, prefixes of its own, an
    /// attribute order unlike CellX's.
    #[test]
    fn mentions_and_unchanged_parts_are_kept() {
        let mut wb = Workbook::new().unwrap();
        wb.add_comment(0, 1, 1, "나", "자리").unwrap();
        let bytes = wb.xlsx_bytes().unwrap();
        let threads = format!(
            r#"<?xml version="1.0"?><ThreadedComments xmlns="{NS}"><threadedComment dT="2024-03-04T05:06:07.89" ref="A1" id="{{11111111-1111-1111-1111-111111111111}}" personId="{{22222222-2222-2222-2222-222222222222}}"><text>@김 확인 부탁</text><mentions><mention mentionpersonId="{{33333333-3333-3333-3333-333333333333}}" mentionId="{{44444444-4444-4444-4444-444444444444}}" startIndex="0" length="2"/></mentions></threadedComment></ThreadedComments>"#
        );
        let persons = format!(
            r#"<?xml version="1.0"?><personList xmlns="{NS}"><person id="{{22222222-2222-2222-2222-222222222222}}" displayName="박" userId="S::park@example.com::1" providerId="AD"/><person id="{{33333333-3333-3333-3333-333333333333}}" displayName="김" providerId="PeoplePicker"/></personList>"#
        );
        let mut zin = zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
        let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zin.len() {
            let f = zin.by_index_raw(i).unwrap();
            let name = f.name().unwrap().to_string();
            let new = match name.as_str() {
                "xl/threadedComments/threadedComment1.xml" => Some(&threads),
                "xl/persons/person.xml" => Some(&persons),
                // Without its placeholder the thread's own cell counts.
                _ => None,
            };
            match new {
                Some(data) => {
                    zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                    zw.write_all(data.as_bytes()).unwrap();
                }
                None => zw.raw_copy_file(f).unwrap(),
            }
        }
        let path = std::env::temp_dir().join(format!("cellx-threads-{}.xlsx", new_guid()));
        std::fs::write(&path, zw.finish().unwrap().into_inner()).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        std::fs::remove_file(path).unwrap();

        let t = &back.comment_threads(None)[0];
        assert_eq!((t.entries[0].author.as_str(), t.entries[0].text.as_str()), ("박", "@김 확인 부탁"));
        assert_eq!(t.entries[0].date, "2024-03-04T05:06:07.89Z");
        let p = parts(&back.xlsx_bytes().unwrap());
        assert_eq!(p["xl/threadedComments/threadedComment1.xml"], threads);
        assert_eq!(p["xl/persons/person.xml"], persons);
        let mut back = back;
        back.add_comment(0, 1, 1, "나", "네").unwrap();
        let p = parts(&back.xlsx_bytes().unwrap());
        let changed = &p["xl/threadedComments/threadedComment1.xml"];
        assert!(changed.contains("mentionId=\"{44444444") && changed.contains("id=\"{11111111"), "{changed}");
        assert!(p["xl/persons/person.xml"].contains("S::park@example.com::1"));
    }

    #[test]
    fn comments_and_notes_follow_their_cells() {
        let mut wb = Workbook::new().unwrap();
        for (r, v) in [(1, "3"), (2, "1"), (3, "2")] {
            wb.set_input(0, r, 1, v).unwrap();
        }
        wb.add_comment(0, 1, 1, "나", "셋").unwrap();
        wb.set_memo(0, 2, 1, Some("하나")).unwrap();
        let range = CellRange { r0: 1, c0: 1, r1: 3, c1: 1 };
        let keys = [crate::datatools::SortKey { col: 1, descending: false, color: None, list: None }];
        wb.sort_range(0, range, &keys, false).unwrap();
        assert_eq!(texts(&wb)[0].1, 3);
        assert_eq!(wb.memos(0).unwrap()[0].row, 1);
        wb.undo().unwrap();
        assert_eq!(texts(&wb)[0].1, 1);
        assert_eq!(wb.memos(0).unwrap()[0].row, 2);

        wb.insert_rows(0, 1, 2).unwrap();
        assert_eq!(texts(&wb)[0].1, 3);
        wb.delete_columns(0, 1, 1).unwrap();
        assert!(texts(&wb).is_empty());
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert_eq!(texts(&wb)[0].1, 1);

        // Cut and paste moves; one undo takes both back.
        let a1 = CellRange { r0: 1, c0: 1, r1: 1, c1: 1 };
        let text = wb.copy(0, a1, true).unwrap();
        wb.paste(0, 6, 3, &text).unwrap();
        assert_eq!((texts(&wb)[0].1, texts(&wb)[0].2), (6, 3));
        wb.undo().unwrap();
        assert_eq!((texts(&wb)[0].1, texts(&wb)[0].2), (1, 1));

        // The copy of a sheet has its own ids; deleting a sheet takes its comments.
        wb.copy_sheet(0, 1).unwrap();
        let all = wb.comment_threads(None);
        assert_eq!(all.len(), 2);
        assert_ne!(all[0].entries[0].id, all[1].entries[0].id);
        wb.delete_sheet(0).unwrap();
        assert_eq!(texts(&wb).len(), 1);
        assert_eq!(texts(&wb)[0].0, 0);
        wb.undo().unwrap();
        assert_eq!(texts(&wb).len(), 2);
    }
}
