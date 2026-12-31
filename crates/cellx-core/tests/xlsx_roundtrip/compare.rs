//! xlsx 두 개를 뜻으로 비교합니다.
//!
//! 패키지를 통합 문서에서부터 관계를 따라 읽어 `경로 → 값`의 사실 목록으로 바꾸고, 원본에 있던 사실이
//! 저장한 파일에 없거나 다르면 손실로 봅니다. 뜻이 같은 표기 차이는 여기서 같게 만듭니다: 파트 이름과
//! 관계 ID, 스키마 기본값, 공유 문자열·스타일 번호(가리키는 내용으로 바꿈), 공유 수식(펼침), 수의 표기.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;

pub type Facts = BTreeMap<String, String>;
type Rels = HashMap<String, (String, String, bool)>;

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// `sml_schema.txt`: 형식별 속성(종류, 기본값)과 자식(형식, 순서, 최소, 최대).
pub struct Schema {
    pub roots: HashMap<String, String>,
    pub types: HashMap<String, TypeInfo>,
}

#[derive(Default)]
pub struct TypeInfo {
    pub attrs: HashMap<String, (char, Option<String>, bool)>,
    pub children: HashMap<String, (String, usize, bool, bool)>,
}

impl Schema {
    pub fn load() -> Self {
        let mut roots = HashMap::new();
        let mut types = HashMap::new();
        for line in include_str!("../fixtures/roundtrip/sml_schema.txt").lines() {
            let mut words = line.split(' ');
            let name = words.next().unwrap();
            if name == "roots" {
                roots = words.filter_map(|w| w.split_once(':')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
                continue;
            }
            let mut info = TypeInfo::default();
            for w in words {
                if let Some(a) = w.strip_prefix('@') {
                    // `r:id` holds a colon itself.
                    let (a, prefix) = a.strip_prefix("r:").filter(|x| x.matches(':').count() == 3).map_or((a, ""), |x| (x, "r:"));
                    let p: Vec<&str> = a.splitn(3, ':').collect();
                    let (default, required) = p[2].rsplit_once(':').unwrap();
                    let default = (default != "-").then(|| default.replace("%20", " "));
                    info.attrs.insert(format!("{prefix}{}", p[0]), (p[1].chars().next().unwrap(), default, required == "1"));
                } else {
                    let p: Vec<&str> = w.split(':').collect();
                    info.children.insert(p[0].into(), (p[1].into(), p[2].parse().unwrap(), p[3] != "0", p[4] == "1"));
                }
            }
            types.insert(name.to_string(), info);
        }
        Schema { roots, types }
    }

    /// 자식 순서, 필수 자식, 한 번만 와야 하는 자식, 필수 속성과 모르는 속성·자식을 검사합니다.
    pub fn check(&self, node: roxmltree::Node, ty: &str, path: &str, errors: &mut Vec<String>) {
        let Some(info) = self.types.get(ty) else { return };
        if matches!(node.tag_name().name(), "dataValidation" | "conditionalFormatting" | "protectedRange") && node.attribute("sqref").is_none_or(|s| s.trim().is_empty()) {
            errors.push(format!("{path}: 셀 범위가 비어 있음"));
        }
        for a in node.attributes() {
            if a.namespace().is_none() && !info.attrs.contains_key(a.name()) {
                errors.push(format!("{path}: 모르는 속성 {}", a.name()));
            }
        }
        for (name, (_, _, required)) in &info.attrs {
            let has = match name.strip_prefix("r:") {
                Some(n) => node.attribute((REL, n)).is_some(),
                None => node.attribute(name.as_str()).is_some(),
            };
            if *required && !has {
                errors.push(format!("{path}: 필수 속성 {name} 없음"));
            }
        }
        let mut last = 0;
        let mut seen: HashSet<&str> = HashSet::new();
        for c in node.children().filter(|c| c.is_element() && c.tag_name().namespace() == Some(MAIN)) {
            let name = c.tag_name().name();
            let Some((child, pos, _, once)) = info.children.get(name) else {
                errors.push(format!("{path}: 모르는 요소 {name}"));
                continue;
            };
            if *pos < last {
                errors.push(format!("{path}: {name}의 순서가 틀림"));
            }
            last = last.max(*pos);
            if !seen.insert(name) && *once {
                errors.push(format!("{path}: {name}가 둘 이상"));
            }
            self.check(c, child, &format!("{path}/{name}"), errors);
        }
        for (name, (_, _, required, _)) in &info.children {
            if *required && !seen.contains(name.as_str()) {
                errors.push(format!("{path}: 필수 요소 {name} 없음"));
            }
        }
    }
}

pub struct Package {
    parts: HashMap<String, Vec<u8>>,
    types: HashMap<String, String>,
    defaults: HashMap<String, String>,
}

impl Package {
    pub fn open(bytes: &[u8]) -> Self {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        let mut parts = HashMap::new();
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            if f.is_dir() {
                continue;
            }
            let mut data = Vec::new();
            f.read_to_end(&mut data).unwrap();
            let name = f.name().unwrap().trim_start_matches('/').to_string();
            assert!(parts.insert(name.clone(), data).is_none(), "{name}가 두 번 들어 있음");
        }
        let mut types = HashMap::new();
        let mut defaults = HashMap::new();
        let text = String::from_utf8(parts["[Content_Types].xml"].clone()).unwrap();
        for n in roxmltree::Document::parse(&text).unwrap().root_element().children().filter(|n| n.is_element()) {
            let t = n.attribute("ContentType").unwrap_or_default().to_string();
            match n.attribute("PartName") {
                Some(p) => types.insert(p.trim_start_matches('/').to_string(), t),
                None => defaults.insert(n.attribute("Extension").unwrap_or_default().to_lowercase(), t),
            };
        }
        Package { parts, types, defaults }
    }

    fn text(&self, name: &str) -> Option<String> {
        let b = self.parts.get(name)?;
        Some(String::from_utf8_lossy(b).trim_start_matches('\u{feff}').to_string())
    }

    fn content_type(&self, name: &str) -> &str {
        let ext = name.rsplit('.').next().unwrap_or_default().to_lowercase();
        self.types.get(name).or_else(|| self.defaults.get(&ext)).map_or("", |s| s.as_str())
    }

    fn rels(&self, part: &str) -> Rels {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let path = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        let mut out = HashMap::new();
        let Some(text) = self.text(&path) else { return out };
        for n in roxmltree::Document::parse(&text).unwrap().root_element().children().filter(|n| n.is_element()) {
            let external = n.attribute("TargetMode") == Some("External");
            let target = n.attribute("Target").unwrap_or_default();
            let target = if external { target.to_string() } else { resolve(dir, target) };
            out.insert(n.attribute("Id").unwrap_or_default().to_string(), (n.attribute("Type").unwrap_or_default().to_string(), target, external));
        }
        out
    }

    /// Excel이 파일을 거부할 만한 잘못: 깨진 XML, 없는 파트를 가리키는 관계, 형식이 없는 파트, 없는 관계 ID, 스키마 위반.
    pub fn problems(&self, schema: &Schema) -> Vec<String> {
        let mut errors = Vec::new();
        for name in self.types.keys().filter(|n| !self.parts.contains_key(*n)) {
            errors.push(format!("[Content_Types].xml: 없는 파트 {name}"));
        }
        for name in self.parts.keys().filter(|n| *n != "[Content_Types].xml") {
            if self.content_type(name).is_empty() {
                errors.push(format!("{name}: 콘텐츠 형식 없음"));
            }
            if !matches!(name.rsplit('.').next(), Some("xml" | "rels" | "vml")) {
                continue;
            }
            let text = self.text(name).unwrap();
            let doc = match roxmltree::Document::parse(&text) {
                Ok(d) => d,
                Err(e) => {
                    errors.push(format!("{name}: {e}"));
                    continue;
                }
            };
            if let Some(owner) = name.strip_suffix(".rels") {
                let owner = owner.replace("_rels/", "");
                if !owner.is_empty() && !self.parts.contains_key(&owner) {
                    errors.push(format!("{name}: 주인 파트 없음"));
                }
                for (id, (_, target, external)) in self.rels(&owner) {
                    if !external && !target.starts_with('#') && !self.parts.contains_key(&target) {
                        errors.push(format!("{name}: {id}가 없는 파트 {target}를 가리킴"));
                    }
                }
                let ids: Vec<&str> = doc.root_element().children().filter_map(|n| n.attribute("Id")).collect();
                if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
                    errors.push(format!("{name}: 관계 ID가 겹침"));
                }
                continue;
            }
            let rels = self.rels(name);
            for n in doc.descendants() {
                for a in n.attributes().filter(|a| a.namespace() == Some(REL) && !a.value().is_empty()) {
                    if !rels.contains_key(a.value()) {
                        errors.push(format!("{name}: {}의 관계 {} 없음", n.tag_name().name(), a.value()));
                    }
                }
            }
            let root = doc.root_element();
            if root.tag_name().namespace() == Some(MAIN) {
                if let Some(ty) = schema.roots.get(root.tag_name().name()) {
                    schema.check(root, ty, root.tag_name().name(), &mut errors);
                }
            }
        }
        errors.sort();
        errors
    }
}

fn resolve(dir: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    let mut out: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for s in target.split('/') {
        match s {
            ".." => {
                out.pop();
            }
            "." | "" => {}
            s => out.push(s),
        }
    }
    out.join("/")
}

/// 표준 색인 색(0~63).
const INDEXED: [&str; 64] = [
    "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF", "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF", "800000", "008000", "000080", "808000", "800080",
    "008080", "C0C0C0", "808080", "9999FF", "993366", "FFFFCC", "CCFFFF", "660066", "FF8080", "0066CC", "CCCCFF", "000080", "FF00FF", "FFFF00", "00FFFF", "800080", "800000", "008080", "0000FF", "00CCFF", "CCFFFF",
    "CCFFCC", "FFFF99", "99CCFF", "FF99CC", "CC99FF", "FFCC99", "3366FF", "33CCCC", "99CC00", "FFCC00", "FF9900", "FF6600", "666699", "969696", "003366", "339966", "003300", "333300", "993300", "993366", "333399", "333333",
];

struct Styles {
    text: String,
}

struct Walker<'a> {
    pkg: &'a Package,
    schema: &'a Schema,
    facts: Facts,
    strings: String,
    styles: Styles,
    /// 배열 수식 메타데이터: cm 번호(1부터)가 동적 배열인지.
    dynamic: Vec<bool>,
    sheet_names: Vec<String>,
    /// 지금 따라가고 있는 파트(순환 방지).
    stack: Vec<String>,
    reached: HashSet<String>,
}

/// xlsx의 사실 목록.
pub fn facts(bytes: &[u8], schema: &Schema) -> Facts {
    let pkg = Package::open(bytes);
    let mut w = Walker {
        pkg: &pkg,
        schema,
        facts: Facts::new(),
        strings: String::new(),
        styles: Styles { text: String::new() },
        dynamic: Vec::new(),
        sheet_names: Vec::new(),
        stack: Vec::new(),
        reached: HashSet::new(),
    };
    let mut roots: Vec<(String, (String, String, bool))> = pkg.rels("").into_iter().collect();
    // The workbook first: the others do not need it, but the order stays fixed.
    roots.sort_by(|a, b| a.1.cmp(&b.1));
    for (_, (ty, target, external)) in roots {
        let kind = ty.rsplit('/').next().unwrap_or_default().to_string();
        if kind == "officeDocument" {
            w.workbook(&target);
        } else if external {
            w.facts.insert(format!("package/{kind}"), target);
        } else {
            w.part(&target, &format!("package/{kind}"));
        }
    }
    for name in pkg.parts.keys() {
        let rels = name.ends_with(".rels") || name == "[Content_Types].xml";
        if !rels && !w.reached.contains(name) {
            w.facts.insert(format!("unreached/{name}"), String::new());
        }
    }
    w.facts
}

fn ns_prefix(ns: Option<&str>) -> &str {
    match ns {
        None | Some(MAIN) => "",
        Some(REL) => "r:",
        Some("http://schemas.microsoft.com/office/spreadsheetml/2009/9/main") => "x14:",
        Some("http://schemas.microsoft.com/office/spreadsheetml/2010/11/main") => "x15:",
        Some("http://schemas.microsoft.com/office/excel/2006/main") => "xm:",
        Some("http://schemas.openxmlformats.org/drawingml/2006/main") => "a:",
        Some("http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing") => "xdr:",
        Some("http://schemas.openxmlformats.org/drawingml/2006/chart") => "c:",
        Some("http://schemas.openxmlformats.org/markup-compatibility/2006") => "mc:",
        Some("urn:schemas-microsoft-com:vml") => "v:",
        Some("urn:schemas-microsoft-com:office:office") => "o:",
        Some("urn:schemas-microsoft-com:office:excel") => "x:",
        Some("http://www.w3.org/XML/1998/namespace") => "xml:",
        Some(_) => "ext:",
    }
}

fn number(v: &str) -> Option<String> {
    let v = v.trim();
    let x: f64 = v.parse().ok()?;
    x.is_finite().then(|| format!("{x:?}"))
}

/// 글자 안(따옴표)과 시트 이름을 빼고 빈칸을 없앱니다.
pub fn formula(text: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let trimmed = text.trim().trim_start_matches('=');
    let chars: Vec<char> = trimmed.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                out.push(c);
            }
            None if c.is_whitespace() => {
                // 두 참조 사이의 빈칸은 교집합 연산자입니다.
                let operand = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || matches!(c, ')' | '(' | '$'));
                if operand(out.chars().last().as_ref()) && operand(chars.get(i + 1)) {
                    out.push(' ');
                }
            }
            None => out.push(c),
        }
    }
    // 따옴표가 필요 없는 시트 이름과, 가리킬 곳이 없는 참조의 나머지.
    for name in quoted_plain_names(&out) {
        out = out.replace(&format!("'{name}'!"), &format!("{name}!"));
    }
    while let Some(i) = out.find("#REF!$") {
        let end = out[i + 5..].find(|c: char| !c.is_ascii_alphanumeric() && c != '$').map_or(out.len(), |k| i + 5 + k);
        out.replace_range(i + 5..end, "");
    }
    // 식 전체를 감싼 괄호.
    let mut depth = 0;
    let closes = out.char_indices().find_map(|(i, c)| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        (depth == 0).then_some(i)
    });
    if out.starts_with('(') && closes == Some(out.len() - 1) {
        out = out[1..out.len() - 1].to_string();
    }
    out
}

fn quoted_plain_names(formula: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in formula.split("'!") {
        if let Some((_, name)) = part.rsplit_once('\'') {
            if !name.is_empty() && name.chars().all(char::is_alphabetic) {
                out.push(name.to_string());
            }
        }
    }
    out
}

fn split_ref(token: &str) -> Option<(bool, i64, bool, i64)> {
    let b = token.as_bytes();
    let mut i = 0;
    let ca = b.first() == Some(&b'$');
    i += usize::from(ca);
    let s = i;
    let mut col = 0i64;
    while i < b.len() && b[i].is_ascii_uppercase() {
        col = col * 26 + i64::from(b[i] - b'A' + 1);
        i += 1;
    }
    if i == s || i - s > 3 {
        return None;
    }
    let ra = b.get(i) == Some(&b'$');
    i += usize::from(ra);
    let row: i64 = token.get(i..)?.parse().ok()?;
    (row > 0).then_some((ca, col, ra, row))
}

pub fn col_name(mut c: i64) -> String {
    let mut s = String::new();
    while c > 0 {
        s.insert(0, (b'A' + ((c - 1) % 26) as u8) as char);
        c = (c - 1) / 26;
    }
    s
}

/// 공유 수식을 다른 셀로 옮긴 것.
fn shift_formula(text: &str, dr: i64, dc: i64) -> String {
    let mut out = String::new();
    let mut token = String::new();
    let mut quote: Option<char> = None;
    let flush = |token: &mut String, out: &mut String, next: Option<char>| {
        match split_ref(token).filter(|_| !matches!(next, Some('(' | '!'))) {
            Some((ca, c, ra, r)) => {
                let (c, r) = (if ca { c } else { c + dc }, if ra { r } else { r + dr });
                out.push_str(&format!("{}{}{}{r}", if ca { "$" } else { "" }, col_name(c), if ra { "$" } else { "" }));
            }
            None => out.push_str(token),
        }
        token.clear();
    };
    for c in text.chars() {
        if let Some(q) = quote {
            out.push(c);
            if c == q {
                quote = None;
            }
        } else if c.is_alphanumeric() || matches!(c, '$' | '_' | '.') {
            token.push(c);
        } else {
            flush(&mut token, &mut out, Some(c));
            if c == '"' || c == '\'' {
                quote = Some(c);
            }
            out.push(c);
        }
    }
    flush(&mut token, &mut out, None);
    out
}

fn cell_pos(a1: &str) -> (i64, i64) {
    split_ref(a1).map_or((0, 0), |(_, c, _, r)| (r, c))
}

/// 같은 이름의 형제를 구별하는 열쇠.
fn key_of(n: roxmltree::Node) -> Option<String> {
    let a = |name: &str| n.attribute(name).map(str::to_string);
    match n.tag_name().name() {
        "row" | "cellSmartTags" | "cellWatch" | "inputCells" => a("r"),
        "mergeCell" | "hyperlink" | "comment" => a("ref"),
        "threadedComment" | "person" | "brk" => a("id"),
        "dataValidation" | "ignoredError" | "protectedRange" | "conditionalFormatting" => {
            a("sqref").or_else(|| n.children().find(|c| c.tag_name().name() == "sqref").and_then(|c| c.text()).map(str::to_string))
        }
        "ext" => a("uri"),
        "selection" => Some(a("pane").unwrap_or_else(|| "topLeft".into())),
        "customSheetView" | "customWorkbookView" => a("guid"),
        "tableStyleElement" => a("type"),
        "tableStyle" | "cellStyle" | "property" | "sheet" | "scenario" | "control" | "customPr" | "slicer" => a("name"),
        "filterColumn" => a("colId"),
        "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor" => n.descendants().find(|c| c.tag_name().name() == "cNvPr").and_then(|c| c.attribute("name")).map(str::to_string),
        // 메모의 상자는 그 셀로, 나머지는 ID로.
        "shape" => {
            let cd = |tag: &str| n.descendants().find(|c| c.tag_name().name() == tag).and_then(|c| c.text()).map(str::to_string);
            match (cd("Row"), cd("Column")) {
                (Some(r), Some(c)) => Some(format!("note {r},{c}")),
                _ => a("id"),
            }
        }
        "shapetype" => a("id"),
        _ => None,
    }
}

/// 스키마에는 기본값이 적혀 있지 않지만 없는 것과 뜻이 같은 값.
fn says_nothing(n: roxmltree::Node, name: &str, value: &str) -> bool {
    let kind = n.attribute("type").unwrap_or_default();
    let zero = number(value).as_deref() == Some("0.0");
    match (n.tag_name().name(), name) {
        ("alignment", "horizontal") => value == "general",
        ("alignment", "indent" | "textRotation" | "relativeIndent" | "readingOrder") => zero,
        // 최솟값·최댓값에는 값이 필요 없습니다.
        ("protection", "locked") => matches!(value, "1" | "true"),
        ("cfvo", "val") => matches!(kind, "min" | "max"),
        // 규칙의 종류가 이미 말하는 것과, 다른 종류의 규칙에 붙은 값(LibreOffice).
        ("cfRule", "operator") => kind != "cellIs",
        ("cfRule", "text") => value.is_empty(),
        ("cfRule", "aboveAverage") => kind != "aboveAverage",
        ("cfRule", "rank" | "bottom" | "percent") => kind != "top10",
        ("bgColor", "indexed") => value == "64",
        ("dimension", "ref") => true,
        _ => false,
    }
}

/// 셀의 단색 채우기는 무늬 색만, 채우기 없음은 아무 색도 쓰지 않습니다(dxf는 반대라 빼 둠).
fn unused_fill_color(n: roxmltree::Node) -> bool {
    let Some(p) = n.parent() else { return false };
    if n.ancestors().any(|a| a.has_tag_name((MAIN, "dxf"))) {
        return false;
    }
    match p.attribute("patternType").unwrap_or("none") {
        "none" => true,
        "solid" => n.tag_name().name() == "bgColor",
        _ => false,
    }
}

/// 자식까지 통째로 뜻이 없는 요소.
fn says_nothing_at_all(n: roxmltree::Node, path: &str) -> bool {
    let auto = matches!(n.attribute("auto"), Some("1" | "true"));
    match n.tag_name().name() {
        // 자동 색은 색을 적지 않은 것과 같습니다.
        "color" => auto,
        "bgColor" => auto || n.attribute("indexed") == Some("64") || unused_fill_color(n),
        "fgColor" => unused_fill_color(n),
        // 여백을 적지 않으면 Excel은 「보통」 여백을 씁니다.
        "pageMargins" => {
            [("left", 0.7), ("right", 0.7), ("top", 0.75), ("bottom", 0.75), ("header", 0.3), ("footer", 0.3)].iter().all(|(a, d)| n.attribute(*a).and_then(|v| v.parse::<f64>().ok()) == Some(*d))
        }
        // 아무것도 말하지 않는 빈 요소.
        "sheetPr" | "pageSetUpPr" => !n.children().any(|c| c.is_element() && !says_nothing_at_all(c, path)) && n.attributes().all(|a| matches!((a.name(), a.value()), (_, "0" | "false") | ("autoPageBreaks", "1" | "true"))),
        "headerFooter" => n.attributes().all(|a| matches!(a.value(), "0" | "false")) && n.children().filter(|c| c.is_element()).all(|c| c.text().is_none_or(str::is_empty)),
        "oddHeader" | "oddFooter" | "evenHeader" | "evenFooter" | "firstHeader" | "firstFooter" => n.text().is_none_or(str::is_empty),
        // 어느 프로그램이 저장했는지: CellX가 저장했으므로 달라집니다. 계산 엔진 번호가 없으면 Excel이 다시 계산합니다.
        "fileVersion" => true,
        // 아무것도 보호하지 않는 보호와, 기본값뿐인 요소.
        "workbookProtection" | "printOptions" => n.attributes().all(|a| matches!((a.name(), a.value()), (_, "0" | "false") | ("gridLinesSet", _))),
        // 저장할 때의 시트 이름 목록은 이제 맞지 않아 쓰지 않습니다.
        "TitlesOfParts" | "HeadingPairs" | "Application" | "AppVersion" | "lastModifiedBy" | "modified" => path.starts_with("package/"),
        // 「사이」가 아닌 유효성 검사의 두 번째 수식(LibreOffice가 0을 씀).
        "formula2" => n.parent().is_some_and(|p| !matches!(p.attribute("operator"), None | Some("between" | "notBetween")) || matches!(p.attribute("type"), Some("list" | "custom"))),
        // 텍스트·기간 같은 규칙의 수식은 규칙의 다른 속성이 말하는 것을 되풀이합니다.
        "formula" => n.text().is_none_or(|t| t.trim().is_empty()) || n.parent().and_then(|p| p.attribute("type")).is_some_and(|t| !matches!(t, "cellIs" | "expression")),
        // 데이터 막대의 두 규칙을 잇는 GUID. 짝은 범위로 비교합니다.
        "id" => n.tag_name().namespace() == Some("http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"),
        _ => false,
    }
}

/// 뜻이 없거나 저장할 때마다 달라지는 것이 당연한 속성.
fn ignored_attribute(element: &str, name: &str, ns: Option<&str>) -> bool {
    match ns {
        // 편집 이력의 ID(xr:uid)와 줄의 글자 높이 힌트(x14ac:dyDescent), mc:Ignorable 목록.
        Some("http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac" | "http://schemas.openxmlformats.org/markup-compatibility/2006") => return true,
        Some(u) if u.starts_with("http://schemas.microsoft.com/office/spreadsheetml/") && u.contains("/revision") => return true,
        Some("http://www.w3.org/2001/XMLSchema-instance") => return true,
        _ => {}
    }
    match (element, name) {
        // 개수는 자식으로 비교합니다. spans는 읽는 쪽의 최적화 힌트입니다.
        (_, "count" | "uniqueCount") => true,
        ("row", "spans") => true,
        // 번호는 파일 안에서만 뜻이 있습니다.
        ("cNvPr", "id") | ("table", "id") | ("sheet", "sheetId") => true,
        ("shape" | "shapetype", "id" | "type" | "gfxdata") => true,
        // 순위는 규칙의 차례로 비교합니다.
        ("cfRule", "priority" | "id") => true,
        ("calcPr", "calcId" | "calcCompleted") => true,
        _ => false,
    }
}

impl Walker<'_> {
    fn put(&mut self, path: &str, value: impl Into<String>) {
        self.facts.insert(path.to_string(), value.into());
    }

    fn workbook(&mut self, path: &str) {
        let rels = self.pkg.rels(path);
        let of = |kind: &str| rels.values().find(|r| r.0.ends_with(kind)).map(|r| r.1.clone());
        for kind in ["/styles", "/sharedStrings", "/sheetMetadata"] {
            if let Some(p) = of(kind) {
                self.reached.insert(p.clone());
                let text = self.pkg.text(&p).unwrap_or_default();
                match kind {
                    "/styles" => self.styles.text = text,
                    "/sharedStrings" => self.strings = text,
                    _ => self.dynamic = dynamic_flags(&text),
                }
            }
        }
        let text = self.pkg.text(path).unwrap();
        let doc = roxmltree::Document::parse(&text).unwrap();
        self.sheet_names = doc.descendants().filter(|n| n.has_tag_name((MAIN, "sheet"))).filter_map(|n| n.attribute("name")).map(str::to_string).collect();
        self.put("workbook/type", self.pkg.content_type(path).to_string());
        self.part(path, "workbook");
        if let Some(t) = of("/theme") {
            self.part(&t, "theme");
        }
        self.style_part();
    }

    /// 한 파트와 그것이 가리키는 파트들.
    fn part(&mut self, name: &str, label: &str) {
        self.reached.insert(name.to_string());
        if self.stack.iter().any(|p| p == name) {
            self.put(label, "순환");
            return;
        }
        let Some(bytes) = self.pkg.parts.get(name) else {
            self.put(label, "없는 파트");
            return;
        };
        self.stack.push(name.to_string());
        let rels = self.pkg.rels(name);
        let mut used: HashSet<String> = HashSet::new();
        let text = self.pkg.text(name).unwrap();
        match roxmltree::Document::parse(&text) {
            Ok(doc) if matches!(name.rsplit('.').next(), Some("xml" | "vml" | "rels")) => {
                let root = doc.root_element();
                let ty = (root.tag_name().namespace() == Some(MAIN)).then(|| self.schema.roots.get(root.tag_name().name()).cloned()).flatten();
                self.element(root, label, ty.as_deref(), &rels, &mut used);
            }
            _ => {
                let hash = bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3));
                self.put(label, format!("{} bytes, {hash:016x}", bytes.len()));
            }
        }
        // XML이 가리키지 않는 관계도 있습니다(표의 쿼리, 차트 스타일, 스레드 댓글, 모르는 것).
        let mut rest: Vec<_> = rels.iter().filter(|(id, _)| !used.contains(*id)).map(|(_, r)| r.clone()).collect();
        rest.sort();
        let mut count: HashMap<String, usize> = HashMap::new();
        for (ty, target, external) in rest {
            let kind = ty.rsplit('/').next().unwrap_or_default().to_string();
            // 따로 비교하거나, 다시 만들어지는 것(계산 순서)입니다.
            if label == "workbook" && matches!(kind.as_str(), "styles" | "sharedStrings" | "sheetMetadata" | "theme" | "calcChain") {
                self.reached.insert(target);
                continue;
            }
            let k = count.entry(kind.clone()).or_default();
            *k += 1;
            let sub = if *k == 1 { format!("{label}/rel:{kind}") } else { format!("{label}/rel:{kind}[{k}]") };
            if external {
                self.put(&sub, target);
            } else {
                self.part(&target, &sub);
            }
        }
        self.stack.pop();
    }

    fn follow(&mut self, id: &str, path: &str, rels: &Rels, used: &mut HashSet<String>) {
        used.insert(id.to_string());
        match rels.get(id) {
            Some((_, target, true)) => self.put(path, target.clone()),
            Some((_, target, false)) => self.part(&target.clone(), path),
            None if id.is_empty() => {}
            None => self.put(path, "없는 관계"),
        }
    }

    fn attributes(&mut self, n: roxmltree::Node, path: &str, ty: Option<&str>, rels: &Rels, used: &mut HashSet<String>) {
        let element = n.tag_name().name();
        let info = ty.and_then(|t| self.schema.types.get(t));
        let ns = n.tag_name().namespace();
        let color = info.is_some() && ["rgb", "indexed", "theme"].iter().any(|a| n.attribute(*a).is_some());
        for a in n.attributes() {
            if ignored_attribute(element, a.name(), a.namespace()) || says_nothing(n, a.name(), a.value()) {
                continue;
            }
            let at = format!("{path}@{}{}", ns_prefix(a.namespace()), a.name());
            let value = a.value();
            if a.namespace() == Some(REL) || (ns == Some("urn:schemas-microsoft-com:vml") && a.name() == "relid") {
                self.follow(value, &at, rels, used);
                continue;
            }
            if a.name() == "dxfId" || (a.name().ends_with("DxfId") && ty.is_some()) {
                self.dxf(value, &at);
                continue;
            }
            if element == "definedName" && a.name() == "localSheetId" {
                continue;
            }
            if color && a.name() == "indexed" {
                if let Some(rgb) = value.parse::<usize>().ok().and_then(|i| INDEXED.get(i)) {
                    self.put(&format!("{path}@rgb"), format!("FF{rgb}"));
                    continue;
                }
            }
            let mut value = value.to_string();
            if element == "srgbClr" {
                value = value.to_uppercase();
            }
            if let Some((kind, default, _)) = info.and_then(|i| i.attrs.get(a.name())) {
                let same = |v: &str| match kind {
                    'b' => matches!(v, "1" | "true" | "on").to_string(),
                    'n' => number(v).unwrap_or_else(|| v.to_string()),
                    _ => v.to_string(),
                };
                value = same(&value);
                let default = default.as_deref().map(same).or_else(|| (*kind == 'b').then(|| "false".to_string()));
                if default.as_ref() == Some(&value) {
                    continue;
                }
                if color && a.name() == "rgb" {
                    value = value.to_uppercase();
                }
            } else if ns == Some("urn:schemas-microsoft-com:vml") && a.name() == "style" {
                for prop in value.split(';').filter_map(|p| p.split_once(':')) {
                    let name = prop.0.trim();
                    if name != "z-index" {
                        self.put(&format!("{at}.{name}"), prop.1.trim());
                    }
                }
                continue;
            } else if ns.is_some_and(|u| u.contains("openxmlformats") || u.contains("microsoft")) {
                value = match value.as_str() {
                    "true" => "1".into(),
                    "false" => "0".into(),
                    _ => value,
                };
            }
            self.put(&at, value);
        }
    }

    fn element(&mut self, n: roxmltree::Node, path: &str, ty: Option<&str>, rels: &Rels, used: &mut HashSet<String>) {
        let name = n.tag_name().name();
        self.put(path, "");
        self.attributes(n, path, ty, rels, used);
        if ty == Some("CT_Rst") {
            self.rich(n, path);
            return;
        }
        let children: Vec<_> = n.children().filter(|c| c.is_element() && !says_nothing_at_all(*c, path)).collect();
        if !n.children().any(|c| c.is_element()) {
            let text = n.text().unwrap_or_default();
            if !text.trim().is_empty() || (name == "t" && !text.is_empty()) {
                let value = if matches!(name, "definedName" | "formula" | "formula1" | "formula2" | "f" | "calculatedColumnFormula" | "totalsRowFormula") { formula(text) } else { text.to_string() };
                self.put(&format!("{path}="), value);
            }
            return;
        }
        let info = ty.and_then(|t| self.schema.types.get(t));
        if name == "sheetData" {
            self.sheet_data(n, path);
            return;
        }
        if name == "cols" {
            self.cols(n, path);
            return;
        }
        // 조건부 서식 규칙은 시트 전체의 순위로 구별합니다. 한 범위의 규칙을 묶어 적든 따로 적든 같습니다.
        let mut rules: Vec<(i64, roxmltree::NodeId)> = n
            .parent_element()
            .filter(|_| children.iter().any(|c| c.tag_name().name() == "cfRule"))
            .into_iter()
            .flat_map(|sheet| sheet.children().filter(|c| c.tag_name() == n.tag_name()))
            .flat_map(|c| c.children().filter(|c| c.tag_name().name() == "cfRule"))
            .map(|c| (c.attribute("priority").and_then(|p| p.parse().ok()).unwrap_or(0), c.id()))
            .collect();
        rules.sort_by_key(|r| r.0);
        let mut total: HashMap<String, usize> = HashMap::new();
        for c in &children {
            *total.entry(format!("{}{}", ns_prefix(c.tag_name().namespace()), c.tag_name().name())).or_default() += 1;
        }
        let mut seen: HashMap<String, usize> = HashMap::new();
        for c in children {
            let seg = format!("{}{}", ns_prefix(c.tag_name().namespace()), c.tag_name().name());
            let ct = info.filter(|_| c.tag_name().namespace() == Some(MAIN)).and_then(|i| i.children.get(c.tag_name().name())).map(|x| x.0.clone());
            if c.tag_name().name() == "sheet" && path == "workbook/sheets" {
                let sheet = c.attribute("name").unwrap_or_default();
                let at = format!("{path}/sheet[{sheet}]");
                self.put(&at, "");
                self.put(&format!("{at}@position"), self.sheet_names.iter().position(|x| x == sheet).unwrap_or(0).to_string());
                if let Some(s) = c.attribute("state").filter(|s| *s != "visible") {
                    self.put(&format!("{at}@state"), s);
                }
                self.follow(c.attribute((REL, "id")).unwrap_or_default(), &format!("sheet[{sheet}]"), rels, used);
                continue;
            }
            let key = if c.tag_name().name() == "definedName" {
                let scope = c.attribute("localSheetId").and_then(|i| i.parse::<usize>().ok()).and_then(|i| self.sheet_names.get(i).cloned());
                Some(format!("{}{}", scope.map(|s| format!("{s}!")).unwrap_or_default(), c.attribute("name").unwrap_or_default()))
            } else if c.tag_name().name() == "cfRule" {
                rules.iter().position(|r| r.1 == c.id()).map(|i| (i + 1).to_string())
            } else {
                key_of(c)
            };
            // 다른 시트를 참조하는 목록은 확장(x14)에 적어도, 보통 유효성 검사에 적어도 같습니다.
            if c.tag_name().name() == "dataValidation" && c.tag_name().namespace() != Some(MAIN) {
                self.x14_validation(c, &format!("{}/dataValidations/dataValidation[{}]", path.split("/extLst").next().unwrap_or_default(), key.unwrap_or_default()));
                continue;
            }
            let base = match key {
                Some(k) => format!("{path}/{seg}[{k}]"),
                None => format!("{path}/{seg}"),
            };
            let nth = seen.entry(base.clone()).or_default();
            *nth += 1;
            let at = if *nth == 1 || c.tag_name().name() == "conditionalFormatting" { base } else { format!("{base}#[{nth}]") };
            self.element(c, &at, ct.as_deref(), rels, used);
        }
    }

    fn x14_validation(&mut self, n: roxmltree::Node, at: &str) {
        self.put(at.rsplit_once("/dataValidation[").map_or(at, |x| x.0), "");
        self.put(at, "");
        self.attributes(n, at, Some("CT_DataValidation"), &HashMap::new(), &mut HashSet::new());
        for f in n.children().filter(|c| matches!(c.tag_name().name(), "formula1" | "formula2")) {
            let text: String = f.descendants().filter(|c| c.is_text()).filter_map(|c| c.text()).collect();
            let to = format!("{at}/{}", f.tag_name().name());
            self.put(&to, "");
            self.put(&format!("{to}="), formula(&text));
        }
    }

    /// `<cols>`를 열마다 펼칩니다. 끝 열까지 이어지는 구간은 `나머지`로 셉니다.
    fn cols(&mut self, n: roxmltree::Node, path: &str) {
        for c in n.children().filter(|c| c.is_element()) {
            let get = |a: &str| c.attribute(a).and_then(|v| v.parse::<i64>().ok()).unwrap_or(1);
            let (min, max) = (get("min"), get("max"));
            let mut names: Vec<String> = (min..=max.min(100)).map(col_name).collect();
            if max > 100 {
                names.push("나머지".into());
            }
            for col in names {
                let at = format!("{path}/col[{col}]");
                let on = |a: &str| matches!(c.attribute(a), Some("1" | "true"));
                self.put(&at, "");
                if let Some(w) = c.attribute("width").filter(|_| on("customWidth") || !on("hidden")).and_then(number) {
                    self.put(&format!("{at}@width"), w);
                }
                for a in ["hidden", "bestFit", "phonetic", "collapsed"] {
                    if on(a) {
                        self.put(&format!("{at}@{a}"), "true");
                    }
                }
                if let Some(l) = c.attribute("outlineLevel").filter(|l| *l != "0") {
                    self.put(&format!("{at}@outlineLevel"), l);
                }
                if let Some(s) = c.attribute("style").filter(|s| *s != "0") {
                    self.xf(s, &format!("{at}/style"));
                }
            }
        }
    }

    fn sheet_data(&mut self, n: roxmltree::Node, path: &str) {
        let mut shared: HashMap<String, ((i64, i64), String)> = HashMap::new();
        for row in n.children().filter(|c| c.is_element()) {
            let at = format!("{path}/row[{}]", row.attribute("r").unwrap_or_default());
            let on = |a: &str| matches!(row.attribute(a), Some("1" | "true"));
            for a in ["hidden", "customHeight", "collapsed", "thickTop", "thickBot", "ph"] {
                if on(a) {
                    self.put(&format!("{at}@{a}"), "true");
                }
            }
            if let Some(l) = row.attribute("outlineLevel").filter(|l| *l != "0") {
                self.put(&format!("{at}@outlineLevel"), l);
            }
            if let Some(h) = row.attribute("ht").and_then(number) {
                self.put(&format!("{at}@ht"), h);
            }
            if on("customFormat") {
                self.xf(row.attribute("s").unwrap_or("0"), &format!("{at}/style"));
            }
            for c in row.children().filter(|c| c.is_element()) {
                self.cell(c, path, &mut shared);
            }
        }
    }

    fn cell(&mut self, c: roxmltree::Node, path: &str, shared: &mut HashMap<String, ((i64, i64), String)>) {
        let r = c.attribute("r").unwrap_or_default();
        let at = format!("{path}/c[{r}]");
        let child = |tag: &str| c.children().find(|x| x.has_tag_name((MAIN, tag)));
        self.xf(c.attribute("s").unwrap_or("0"), &format!("{at}/style"));
        if matches!(c.attribute("ph"), Some("1" | "true")) {
            self.put(&format!("{at}@ph"), "true");
        }
        if let Some(f) = child("f") {
            let text = f.text().unwrap_or_default();
            let t = f.attribute("t").unwrap_or("normal");
            let body = if t == "shared" {
                let si = f.attribute("si").unwrap_or_default().to_string();
                let here = cell_pos(r);
                if !text.is_empty() {
                    shared.insert(si, (here, text.to_string()));
                    text.to_string()
                } else {
                    shared.get(&si).map(|(m, t)| shift_formula(t, here.0 - m.0, here.1 - m.1)).unwrap_or_default()
                }
            } else {
                text.to_string()
            };
            self.put(&format!("{at}/f="), formula(&body));
            if t == "array" {
                let dynamic = c.attribute("cm").and_then(|v| v.parse::<usize>().ok()).and_then(|i| self.dynamic.get(i.wrapping_sub(1))).copied().unwrap_or(false);
                let range = f.attribute("ref").unwrap_or_default();
                let range = range.split_once(':').filter(|(a, b)| a == b).map_or(range, |x| x.0);
                self.put(&format!("{at}/f@array"), format!("{range}{}", if dynamic { " 동적" } else { "" }));
            } else if t == "dataTable" {
                for a in f.attributes() {
                    self.put(&format!("{at}/f@{}", a.name()), a.value());
                }
            }
            for a in ["ca", "aca", "bx"] {
                if matches!(f.attribute(a), Some("1" | "true")) {
                    self.put(&format!("{at}/f@{a}"), "true");
                }
            }
        }
        let v = child("v").and_then(|v| v.text()).unwrap_or_default();
        match c.attribute("t").unwrap_or("n") {
            "s" => {
                let strings = std::mem::take(&mut self.strings);
                {
                    let doc = roxmltree::Document::parse(&strings).expect("sharedStrings");
                    let si = doc.root_element().children().filter(|n| n.has_tag_name((MAIN, "si"))).nth(v.trim().parse().unwrap_or(usize::MAX));
                    match si {
                        Some(si) => self.rich(si, &at),
                        None => self.put(&format!("{at}="), "없는 문자열"),
                    }
                }
                self.strings = strings;
            }
            "inlineStr" => {
                if let Some(is) = child("is") {
                    self.rich(is, &at);
                }
            }
            "b" => self.put(&format!("{at}="), if matches!(v.trim(), "1" | "true") { "TRUE" } else { "FALSE" }),
            "e" => self.put(&format!("{at}="), format!("오류 {}", v.trim())),
            "str" => self.put(&format!("{at}="), format!("글자 {v}")),
            // CellX는 ISO 날짜를 일련 번호로 저장합니다. 값은 단위 테스트가 봅니다.
            "d" => self.put(&format!("{at}="), "날짜"),
            _ if v.trim().is_empty() => {}
            _ => self.put(&format!("{at}="), number(v).unwrap_or_else(|| v.to_string())),
        }
    }

    /// 문자열 항목: 글자, 글자별 서식, 후리가나.
    fn rich(&mut self, si: roxmltree::Node, at: &str) {
        let mut text = String::new();
        let mut pos = 0usize;
        for n in si.children().filter(|n| n.is_element()) {
            let t = || n.children().find(|c| c.has_tag_name((MAIN, "t"))).and_then(|c| c.text()).unwrap_or_default();
            match n.tag_name().name() {
                "t" => text.push_str(n.text().unwrap_or_default()),
                "r" => {
                    let run = t();
                    if let Some(pr) = n.children().find(|c| c.has_tag_name((MAIN, "rPr"))) {
                        self.element(pr, &format!("{at}/run[{pos}]"), Some("CT_RPrElt"), &HashMap::new(), &mut HashSet::new());
                    }
                    pos += run.chars().count();
                    text.push_str(run);
                }
                "rPh" => self.put(&format!("{at}/rPh[{}]", n.attribute("sb").unwrap_or_default()), t()),
                "phoneticPr" => self.element(n, &format!("{at}/phoneticPr"), Some("CT_PhoneticPr"), &HashMap::new(), &mut HashSet::new()),
                _ => {}
            }
        }
        self.put(&format!("{at}="), format!("글자 {text}"));
    }

    fn with_styles(&mut self, f: impl FnOnce(&mut Self, roxmltree::Node)) {
        let text = std::mem::take(&mut self.styles.text);
        if !text.is_empty() {
            let doc = roxmltree::Document::parse(&text).expect("styles.xml");
            f(self, doc.root_element());
        }
        self.styles.text = text;
    }

    /// `cellXfs`(또는 `cellStyleXfs`)의 항목 하나를 가리키는 내용까지 펼칩니다.
    fn xf(&mut self, index: &str, at: &str) {
        let i: usize = index.parse().unwrap_or(0);
        self.with_styles(|w, root| {
            if let Some(xf) = nth(root, "cellXfs", i) {
                w.format(root, xf, at);
                if let Some(id) = xf.attribute("xfId") {
                    let name = list(root, "cellStyles").into_iter().find(|s| s.attribute("xfId") == Some(id)).and_then(|s| s.attribute("name")).unwrap_or("Normal");
                    if name != "Normal" {
                        w.put(&format!("{at}@cellStyle"), name);
                    }
                }
            }
        });
    }

    fn format(&mut self, root: roxmltree::Node, xf: roxmltree::Node, at: &str) {
        let none = HashMap::new();
        for (list, attr, ty) in [("fonts", "fontId", "CT_Font"), ("fills", "fillId", "CT_Fill"), ("borders", "borderId", "CT_Border")] {
            let i = xf.attribute(attr).and_then(|v| v.parse().ok()).unwrap_or(0);
            if let Some(n) = nth(root, list, i) {
                self.element(n, &format!("{at}/{}", n.tag_name().name()), Some(ty), &none, &mut HashSet::new());
            }
        }
        let id = xf.attribute("numFmtId").unwrap_or("0");
        if id != "0" {
            let code = list(root, "numFmts").into_iter().find(|n| n.attribute("numFmtId") == Some(id)).and_then(|n| n.attribute("formatCode"));
            self.put(&format!("{at}@numFmt"), code.map_or_else(|| format!("기본 제공 {id}"), str::to_string));
        }
        for a in ["quotePrefix", "pivotButton"] {
            if matches!(xf.attribute(a), Some("1" | "true")) {
                self.put(&format!("{at}@{a}"), "true");
            }
        }
        for c in xf.children().filter(|c| c.is_element()) {
            let ty = match c.tag_name().name() {
                "alignment" => "CT_CellAlignment",
                "protection" => "CT_CellProtection",
                _ => "CT_ExtensionList",
            };
            self.element(c, &format!("{at}/{}", c.tag_name().name()), Some(ty), &none, &mut HashSet::new());
        }
    }

    fn dxf(&mut self, index: &str, at: &str) {
        let i: usize = index.parse().unwrap_or(0);
        self.with_styles(|w, root| match nth(root, "dxfs", i) {
            Some(d) => w.element(d, &format!("{at}/dxf"), Some("CT_Dxf"), &HashMap::new(), &mut HashSet::new()),
            None => w.put(at, "없는 dxf"),
        });
    }

    /// 셀이 가리키지 않는 스타일: 이름 있는 셀 스타일, 표 스타일, 색, 확장.
    fn style_part(&mut self) {
        self.with_styles(|w, root| {
            for s in list(root, "cellStyles") {
                let at = format!("styles/cellStyle[{}]", s.attribute("name").unwrap_or_default());
                w.put(&at, "");
                for a in s.attributes().filter(|a| !matches!(a.name(), "name" | "xfId")) {
                    if !matches!((a.name(), a.value()), ("hidden" | "customBuiltin", "0" | "false")) {
                        w.put(&format!("{at}@{}", a.name()), a.value());
                    }
                }
                let i = s.attribute("xfId").and_then(|v| v.parse().ok()).unwrap_or(0);
                if let Some(xf) = nth(root, "cellStyleXfs", i) {
                    w.format(root, xf, &format!("{at}/style"));
                }
            }
            for tag in ["tableStyles", "colors", "extLst"] {
                if let Some(n) = root.children().find(|c| c.has_tag_name((MAIN, tag))) {
                    let ty = w.schema.types["CT_Stylesheet"].children[tag].0.clone();
                    // 색인 색은 실제 색으로 바꿔 비교합니다.
                    w.element(n, &format!("styles/{tag}"), Some(&ty), &HashMap::new(), &mut HashSet::new());
                }
            }
        });
    }
}

fn list<'a, 'i>(root: roxmltree::Node<'a, 'i>, tag: &str) -> Vec<roxmltree::Node<'a, 'i>> {
    root.children().find(|c| c.has_tag_name((MAIN, tag))).map(|l| l.children().filter(|c| c.is_element()).collect()).unwrap_or_default()
}

fn nth<'a, 'i>(root: roxmltree::Node<'a, 'i>, tag: &str, i: usize) -> Option<roxmltree::Node<'a, 'i>> {
    list(root, tag).get(i).copied()
}

fn dynamic_flags(metadata: &str) -> Vec<bool> {
    let Ok(doc) = roxmltree::Document::parse(metadata) else { return Vec::new() };
    let root = doc.root_element();
    let types: Vec<&str> = list(root, "metadataTypes").iter().filter_map(|n| n.attribute("name")).collect();
    list(root, "cellMetadata")
        .iter()
        .map(|bk| {
            let t = bk.children().find(|c| c.is_element()).and_then(|rc| rc.attribute("t")).and_then(|t| t.parse::<usize>().ok()).unwrap_or(0);
            types.get(t.wrapping_sub(1)) == Some(&"XLDAPR")
        })
        .collect()
}

/// 손실 하나.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Difference {
    /// `[…]` 열쇠를 뺀 경로. 알려진 손실 목록은 이것으로 적습니다.
    pub pattern: String,
    pub path: String,
    pub before: String,
    /// `None`: 없어짐.
    pub after: Option<String>,
}

pub fn pattern_of(path: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in path.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            '#' if depth == 0 => {}
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn parent(path: &str) -> Option<&str> {
    let mut depth = 0i32;
    for (i, c) in path.char_indices().rev() {
        match c {
            ']' => depth += 1,
            '[' => depth -= 1,
            '/' | '@' if depth == 0 => return Some(&path[..i]),
            '=' if depth == 0 && i + 1 == path.len() => return Some(&path[..i]),
            _ => {}
        }
    }
    None
}

/// `before`에 있던 사실 가운데 `after`에 없거나 달라진 것. 요소가 통째로 없어지면 그 요소 하나만 냅니다.
pub fn losses(before: &Facts, after: &Facts) -> Vec<Difference> {
    let mut out = Vec::new();
    for (path, value) in before {
        let mut up = path.as_str();
        let mut covered = false;
        while let Some(p) = parent(up) {
            if before.contains_key(p) && !after.contains_key(p) {
                covered = true;
                break;
            }
            up = p;
        }
        if covered || after.get(path) == Some(value) {
            continue;
        }
        out.push(Difference { pattern: pattern_of(path), path: path.clone(), before: value.clone(), after: after.get(path).cloned() });
    }
    out
}
