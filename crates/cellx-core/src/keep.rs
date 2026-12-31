//! What an opened xlsx says that CellX has no place for, put back on save.
//!
//! CellX writes a workbook anew from what it understands. Everything else in
//! the file used to be dropped without a word: the zoom and the selected cell
//! of a sheet, how the workbook calculates, document properties, table styles,
//! custom XML, parts of programs CellX does not know. [`Kept`] holds those
//! pieces as the file spells them, and saving puts them back beside what CellX
//! wrote:
//!
//! - an attribute CellX does not know goes back on the element CellX writes,
//!   unless the user changed what it belongs to;
//! - an element or a part CellX does not know goes back whole, with the parts
//!   its relationships lead to;
//! - cell references inside them follow inserted and deleted rows and columns
//!   and renamed sheets, and an element whose cells are all gone goes too.
//!
//! What cannot stay true is left out on purpose and said next to
//! [`BOOK_RELS_WRITTEN`] and [`DROPPED_EXTENSIONS`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Read, Seek, Write};
use std::sync::Arc;

use crate::error::{CellxError, Result};
use crate::ooxml::{esc, resolve};
use crate::refs;
use crate::xmltree::{self, El, Node};
use ironcalc_base::CellShift;

const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WORKBOOK: &str = "xl/workbook.xml";

/// The children of `<worksheet>` in the schema's order.
const WORKSHEET: &[&str] = &[
    "sheetPr", "dimension", "sheetViews", "sheetFormatPr", "cols", "sheetData", "sheetCalcPr", "sheetProtection", "protectedRanges", "scenarios", "autoFilter", "sortState",
    "dataConsolidate", "customSheetViews", "mergeCells", "phoneticPr", "conditionalFormatting", "dataValidations", "hyperlinks", "printOptions", "pageMargins", "pageSetup",
    "headerFooter", "rowBreaks", "colBreaks", "customProperties", "cellWatches", "ignoredErrors", "smartTags", "drawing", "legacyDrawing", "legacyDrawingHF", "drawingHF", "picture",
    "oleObjects", "controls", "AlternateContent", "webPublishItems", "tableParts", "extLst",
];
const SHEET_PR: &[&str] = &["tabColor", "outlinePr", "pageSetUpPr"];
/// The children of `<workbook>` in the schema's order.
const BOOK: &[&str] = &[
    "fileVersion", "fileSharing", "workbookPr", "workbookProtection", "bookViews", "sheets", "functionGroups", "externalReferences", "definedNames", "calcPr", "oleSize",
    "customWorkbookViews", "pivotCaches", "smartTagPr", "smartTagTypes", "webPublishing", "fileRecoveryPr", "webPublishObjects", "extLst",
];
const STYLES: &[&str] = &["numFmts", "fonts", "fills", "borders", "cellStyleXfs", "cellXfs", "cellStyles", "dxfs", "tableStyles", "colors", "extLst"];

/// Worksheet children CellX does not read, kept whole.
const SHEET_WHOLE: &[&str] = &["sheetCalcPr", "dataConsolidate", "phoneticPr", "customProperties", "cellWatches", "smartTags", "legacyDrawingHF", "picture"];
/// Worksheet children CellX writes, whose other attributes are kept.
const SHEET_ATTRS: &[&str] = &["dataValidations", "printOptions", "pageSetup", "headerFooter"];

/// Extensions CellX writes itself, or that say something that is no longer true.
const DROPPED_EXTENSIONS: &[&str] = &[
    // Conditional formats, data validations, sparklines and slicers.
    "{78C0D931-6437-407D-A8EE-F0AAD7539E65}",
    "{CCE6A557-97BC-4B89-ADB6-D9C93CAAB3DF}",
    "{05C60535-1F16-4FD2-B633-F4F36F0B64E0}",
    "{A8765BA9-456A-4DAB-B4F3-ACF838C121DE}",
    "{3A4CF648-6AED-40F4-86FF-DC5316D8AED3}",
    "{BBE1A952-AA13-448E-AADC-164F8A28A991}",
    "{46BE6895-7355-4A93-B00E-2C351335B9C9}",
    // Timelines and their caches: they point at pivot caches by a number that
    // changes when CellX writes the caches.
    "{7E03D99C-DC04-49D9-9315-930204A7B6E9}",
    "{D0CA8CA8-9F24-4464-BF8E-62219DCF47F9}",
    // The data model: its tables point at connections and pivot caches.
    "{FCE2AD5D-F65C-4FA6-A056-5C36A1767C68}",
    "{841E416B-1EF1-43B6-AB56-02D37102CBD5}",
    "{983426D0-5260-488C-9760-48F4B6AC55F4}",
];

/// Workbook relationships that are not kept: parts CellX writes itself, and
/// parts that would no longer be true or valid.
const BOOK_RELS_WRITTEN: &[&str] = &[
    "worksheet", "styles", "sharedStrings", "theme", "sheetMetadata", "externalLink", "pivotCacheDefinition", "slicerCache", "person", "FeaturePropertyBag", "connections",
    // The order Excel calculated the cells in; it makes a new one.
    "calcChain",
    // Real-time data by cell address.
    "volatileDependencies",
    // The change log of a shared workbook, about the file before it was saved.
    "revisionHeaders", "usernames",
    // Macros: an .xlsx must not hold them.
    "vbaProject", "vbaProjectSignature", "xlMacrosheet", "xlIntlMacrosheet", "attachedToolbars",
    // See `DROPPED_EXTENSIONS`.
    "timelineCache", "powerPivotData",
    // Pictures and data types in cells, tied to `vm` on the cells.
    "rdRichValue", "rdRichValueStructure", "rdRichValueTypes", "richValueRel", "rdarray", "rdsupportingpropertybag", "rdsupportingpropertybagstructure", "richStyles",
];

/// Worksheet relationships CellX writes itself or that go with something it does.
const SHEET_RELS_WRITTEN: &[&str] =
    &["hyperlink", "drawing", "comments", "vmlDrawing", "threadedComment", "table", "tableSingleCells", "pivotTable", "queryTable", "slicer", "timeline", "ctrlProp", "control", "oleObject", "package", "image", "printerSettings", "customProperty"];

/// Package relationships that are not kept.
const PACKAGE_RELS_DROPPED: &[&str] = &[
    "officeDocument", "core-properties", "extended-properties",
    // A picture of the workbook as it was before.
    "thumbnail",
    // A signature does not hold for a changed file.
    "origin",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    External(String),
    /// A part, by its name in the opened file.
    Part(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rel {
    id: String,
    /// The relationship type, in full.
    kind: String,
    target: Target,
}

impl Rel {
    fn is(&self, kinds: &[&str]) -> bool {
        kinds.contains(&self.kind.rsplit('/').next().unwrap_or(""))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    bytes: Arc<Vec<u8>>,
    content_type: Option<String>,
    rels: Vec<Rel>,
}

/// The attributes of rows and columns CellX does not know, as written.
pub(crate) type Flags = BTreeMap<i32, Vec<(String, String)>>;

/// What is kept of one worksheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeptSheet {
    pub sheet: u32,
    /// Elements to put back whole.
    whole: Vec<El>,
    /// Elements CellX writes, for their other attributes.
    attrs: Vec<El>,
    /// `<protectedRange>` elements: their names and passwords.
    ranges: Vec<El>,
    sheet_pr: Option<El>,
    view: Option<El>,
    format: Option<El>,
    /// `<ext>` elements of the worksheet's `<extLst>`.
    ext: Vec<El>,
    rows: Flags,
    cols: Flags,
    rels: Vec<Rel>,
}

/// What is kept of the workbook part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct KeptBook {
    whole: Vec<El>,
    workbook_pr: Option<El>,
    view: Option<El>,
    calc: Option<El>,
    ext: Vec<El>,
    rels: Vec<Rel>,
    /// (name in lower case, `sheetId` of a local one) and its other attributes.
    names: Vec<((String, Option<String>), Vec<(String, String)>)>,
}

/// The parts of `styles.xml` that no cell points to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct KeptStyles {
    table_styles: Option<El>,
    /// The formats the table styles use, by number.
    dxfs: BTreeMap<usize, El>,
    colors: Option<El>,
    ext: Vec<El>,
    /// Other attributes of the named cell styles.
    cell_styles: Vec<(String, Vec<(String, String)>)>,
}

/// A chart sheet (or another kind that is not a worksheet).
#[derive(Clone, Debug, PartialEq, Eq)]
struct OtherSheet {
    /// `<sheet>`, without its relationship.
    el: El,
    rel: Rel,
    /// How many worksheets come before it.
    after: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Kept {
    parts: Arc<BTreeMap<String, Part>>,
    /// Parts whose cell references followed an edit, instead of the ones in `parts`.
    edited: BTreeMap<String, Arc<Vec<u8>>>,
    book: Arc<KeptBook>,
    styles: Arc<KeptStyles>,
    pub sheets: Vec<KeptSheet>,
    others: Vec<OtherSheet>,
    package_rels: Vec<Rel>,
    /// `docProps/core.xml` and `docProps/app.xml`.
    core: Option<Arc<El>>,
    app: Option<Arc<El>>,
    /// The theme part, and the theme CellX read from it.
    theme: Option<(Arc<ironcalc_base::types::Theme>, String)>,
    /// The worksheet the file opens on, and the first one its tab bar shows.
    active: Option<u32>,
    first: Option<u32>,
}

// ---------------------------------------------------------------- reading

fn attr_flag(e: &El, name: &str) -> bool {
    matches!(e.attr(name).as_deref(), Some("1" | "true" | "on"))
}

/// Reads the pieces to keep, collecting the parts they lead to.
pub(crate) struct Reader<R: Read + Seek> {
    zip: zip::ZipArchive<R>,
    types: HashMap<String, String>,
    parts: BTreeMap<String, Part>,
    lost: BTreeSet<&'static str>,
}

/// Reads what is kept of an opened file, and names what saving will lose.
/// `sheets` are its worksheets, already read.
pub(crate) fn read(xlsx: &[u8], sheets: &[crate::ooxml::SheetXml], theme: &ironcalc_base::types::Theme) -> (Kept, Vec<&'static str>) {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Default::default() };
    let names = crate::ooxml::sheet_part_names(&mut zip);
    let mut reader = Reader::new(zip);
    let kept = sheets
        .iter()
        .filter_map(|s| Some(reader.sheet(s.sheet as u32, names.get(s.sheet)?, &s.rest, s.row_flags.clone())))
        .collect();
    reader.finish(kept, theme)
}

/// What the root of a part declares, for the pieces taken out of it.
struct Scope {
    /// `xmlns:x` declarations.
    prefixes: Vec<(String, String)>,
    /// Prefixes the part told older readers to ignore: dropped, because the
    /// part CellX writes does not say so and Excel would refuse them.
    ignorable: Vec<String>,
    relationships: Option<String>,
}

impl Scope {
    fn of(root: &El) -> Scope {
        let prefixes: Vec<(String, String)> = root.attrs.iter().filter_map(|(n, v)| Some((n.strip_prefix("xmlns:")?.to_string(), v.clone()))).collect();
        let ignorable = root.attrs.iter().find(|(n, _)| n.ends_with(":Ignorable")).map(|(_, v)| v.split_whitespace().map(str::to_string).collect()).unwrap_or_default();
        let relationships = prefixes.iter().find(|(_, v)| v == R_NS).map(|(p, _)| p.clone());
        Scope { prefixes, ignorable, relationships }
    }

    /// A piece that can stand in another part: it declares the prefixes it
    /// uses, and its relationship ids are numbered as in `rels`.
    fn take(&self, e: &El, rels: &mut Vec<Rel>, all: &[Rel]) -> El {
        let mut e = e.clone();
        self.clean(&mut e, false);
        if let Some(r) = &self.relationships {
            let r = format!("{r}:");
            let mut number = |x: &mut El| {
                for (_, v) in x.attrs.iter_mut().filter(|(n, _)| n.starts_with(&r)) {
                    // One the file does not have leads nowhere, and is dropped
                    // with its element like one to a missing part.
                    let rel = all.iter().find(|a| a.id == *v).cloned().unwrap_or_else(|| Rel { id: v.clone(), kind: String::new(), target: Target::Part(String::new()) });
                    let at = rels.iter().position(|k| *k == rel).unwrap_or_else(|| {
                        rels.push(rel);
                        rels.len() - 1
                    });
                    *v = rel_id(at);
                }
            };
            number(&mut e);
            e.walk_mut(&mut number);
        }
        let mut used: BTreeSet<String> = BTreeSet::new();
        let mut look = |x: &El| {
            used.extend(x.name.split_once(':').map(|(p, _)| p.to_string()));
            used.extend(x.attrs.iter().filter_map(|(n, _)| n.split_once(':')).map(|(p, _)| p.to_string()).filter(|p| p != "xmlns" && p != "xml"));
        };
        look(&e);
        e.walk(&mut look);
        for (p, uri) in &self.prefixes {
            let name = format!("xmlns:{p}");
            if used.contains(p) && !e.attrs.iter().any(|(n, _)| *n == name) {
                e.attrs.push((name, uri.clone()));
            }
        }
        e
    }

    fn clean(&self, e: &mut El, in_ext: bool) {
        let ignored = |name: &str| name.split_once(':').is_some_and(|(p, _)| self.ignorable.iter().any(|i| i == p));
        e.attrs.retain(|(n, _)| !ignored(n) && !n.ends_with(":Ignorable"));
        let in_ext = in_ext || e.is("ext");
        if !in_ext {
            e.retain_els(|c| !ignored(&c.name));
        }
        for c in e.els_mut() {
            self.clean(c, in_ext);
        }
    }
}

/// The relationship id of the `i`th kept relationship of a part.
fn rel_id(i: usize) -> String {
    format!("rIdKept{}", i + 1)
}

fn parsed(xml: &str) -> Option<El> {
    // `xmltree` takes well-formed input only.
    roxmltree::Document::parse(xml).ok()?;
    Some(xmltree::parse(xml.trim_start_matches('\u{feff}'))?.1)
}

fn points_at(e: &El, id: &str) -> bool {
    let mut found = e.attrs.iter().any(|(_, v)| v == id);
    e.walk(&mut |x: &El| found |= x.attrs.iter().any(|(_, v)| v == id));
    found
}

/// The attributes of an element without a prefix, apart from `known`.
fn other_attrs(e: &El, known: &[&str]) -> Vec<(String, String)> {
    e.attrs.iter().filter(|(n, _)| !n.contains(':') && n != "xmlns" && !known.contains(&n.as_str())).cloned().collect()
}

impl<R: Read + Seek> Reader<R> {
    pub(crate) fn new(mut zip: zip::ZipArchive<R>) -> Self {
        let types = crate::ooxml::content_types(&mut zip);
        Reader { zip, types, parts: BTreeMap::new(), lost: BTreeSet::new() }
    }

    fn rels(&mut self, part: &str) -> Vec<Rel> {
        let (dir, _) = part.rsplit_once('/').unwrap_or(("", part));
        let dir = dir.to_string();
        crate::ooxml::rels_raw(&mut self.zip, part)
            .into_iter()
            .map(|(id, kind, target, external)| Rel { id, kind, target: if external { Target::External(target) } else { Target::Part(resolve(&dir, &target)) } })
            .collect()
    }

    /// Reads the parts `rels` lead to, and theirs. A relationship to a part
    /// that is not there is left out.
    fn follow(&mut self, rels: &mut Vec<Rel>) {
        rels.retain(|r| match &r.target {
            Target::External(_) => true,
            Target::Part(name) => self.load(name),
        });
    }

    /// The ids of relationships to parts that are not there. Ids are places in
    /// `rels`, so what uses one goes instead of the relationship.
    fn missing(&mut self, rels: &[Rel]) -> Vec<String> {
        (0..rels.len()).filter(|i| matches!(&rels[*i].target, Target::Part(p) if !self.load(p))).map(rel_id).collect()
    }

    fn load(&mut self, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        if self.parts.contains_key(name) {
            return true;
        }
        let mut bytes = Vec::new();
        match self.zip.by_name(name) {
            Ok(mut f) => {
                if f.read_to_end(&mut bytes).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        let content_type = self.types.get(&format!("/{name}")).or_else(|| self.types.get(&ext)).cloned();
        // In the list before its own parts are read: parts can point at each other.
        self.parts.insert(name.to_string(), Part { bytes: Arc::new(bytes), content_type, rels: Vec::new() });
        let mut rels = self.rels(name);
        self.follow(&mut rels);
        if let Some(p) = self.parts.get_mut(name) {
            p.rels = rels;
        }
        true
    }

    /// What a worksheet says beside its cells. `rest` is the part without its
    /// `<sheetData>`, `rows` what [`row_flags`] found in it.
    pub(crate) fn sheet(&mut self, sheet: u32, part: &str, rest: &str, rows: Flags) -> KeptSheet {
        let mut out = KeptSheet { sheet, ..Default::default() };
        let Some(root) = parsed(rest) else { return out };
        let scope = Scope::of(&root);
        let all = self.rels(part);
        let mut rels = Vec::new();
        for e in root.els() {
            let name = e.local();
            if SHEET_WHOLE.contains(&name) {
                out.whole.push(scope.take(e, &mut rels, &all));
            } else if SHEET_ATTRS.contains(&name) {
                let mut bare = e.clone();
                // Headers are read as text without their formatting; the codes
                // go back when the text is still the same.
                if name != "headerFooter" {
                    bare.kids.clear();
                }
                out.attrs.push(scope.take(&bare, &mut rels, &all));
            } else if name == "protectedRanges" {
                out.ranges = e.els().map(|r| scope.take(r, &mut rels, &all)).collect();
            } else if name == "sheetPr" {
                out.sheet_pr = Some(scope.take(e, &mut rels, &all));
            } else if name == "sheetFormatPr" {
                out.format = Some(scope.take(e, &mut rels, &all));
            } else if name == "sheetViews" {
                // The view of the workbook's first window; CellX writes one window.
                out.view = e.els().find(|v| v.is("sheetView")).map(|v| {
                    let mut v = v.clone();
                    v.remove("pivotSelection");
                    scope.take(&v, &mut rels, &all)
                });
            } else if name == "extLst" {
                for x in e.els() {
                    if !x.attr("uri").is_some_and(|u| DROPPED_EXTENSIONS.contains(&u.to_uppercase().as_str())) {
                        out.ext.push(scope.take(x, &mut rels, &all));
                    }
                }
            } else if name == "cols" {
                for c in e.els() {
                    let n = |a: &str| c.attr(a).and_then(|v| v.parse::<i32>().ok());
                    let flags: Vec<(String, String)> = c.attrs.iter().filter(|(n, v)| matches!(n.as_str(), "bestFit" | "phonetic" | "collapsed") && !matches!(v.as_str(), "0" | "false")).cloned().collect();
                    if let (false, Some(a), Some(b)) = (flags.is_empty(), n("min"), n("max")) {
                        for i in a.max(1)..=b.min(refs::LAST_COL) {
                            out.cols.insert(i, flags.clone());
                        }
                    }
                }
            }
        }
        out.rows = rows;
        self.note_losses(&all, rest);
        let extra: Vec<Rel> = all.iter().filter(|r| !r.is(SHEET_RELS_WRITTEN) && !rels.contains(r)).cloned().collect();
        rels.extend(extra);
        for id in self.missing(&rels) {
            out.whole.retain(|e| !points_at(e, &id));
            out.ext.retain(|e| !points_at(e, &id));
            for e in &mut out.attrs {
                e.attrs.retain(|(_, v)| *v != id);
            }
        }
        out.rels = rels;
        out
    }

    /// Names what a worksheet has that CellX neither writes nor keeps.
    fn note_losses(&mut self, rels: &[Rel], rest: &str) {
        if rels.iter().any(|r| r.is(&["ctrlProp", "control"])) {
            self.lost.insert("controls");
        }
        // Older controls are only in the drawing that also holds the notes.
        for r in rels.iter().filter(|r| r.is(&["vmlDrawing"])) {
            let Target::Part(p) = &r.target else { continue };
            let xml = crate::ooxml::read_part(&mut self.zip, p).unwrap_or_default();
            if xml.split("ObjectType=\"").skip(1).any(|t| !t.starts_with("Note\"") && !t.starts_with("Pict\"")) {
                self.lost.insert("controls");
            }
        }
        if rels.iter().any(|r| r.is(&["oleObject", "package"])) {
            self.lost.insert("ole");
        }
        if ["<top10 ", "<dynamicFilter ", "<iconFilter "].iter().any(|t| rest.contains(t)) {
            self.lost.insert("filters");
        }
        for r in rels.iter().filter(|r| r.is(&["drawing"])) {
            let Target::Part(p) = &r.target else { continue };
            let Some(xml) = crate::ooxml::read_part(&mut self.zip, p) else { continue };
            if let Ok(doc) = roxmltree::Document::parse(&xml) {
                self.lost.extend(doc.root_element().children().filter(|n| n.is_element()).filter_map(lost_object));
            }
        }
    }

    /// Everything but the worksheets. `xlsx` lists all kinds of sheets.
    pub(crate) fn finish(mut self, sheets: Vec<KeptSheet>, theme: &ironcalc_base::types::Theme) -> (Kept, Vec<&'static str>) {
        let mut out = Kept { sheets, ..Default::default() };
        let text = |zip: &mut zip::ZipArchive<R>, name: &str| crate::ooxml::read_part(zip, name);
        let all = self.rels(WORKBOOK);
        if let Some(root) = text(&mut self.zip, WORKBOOK).as_deref().and_then(parsed) {
            self.workbook(&root, &all, &mut out);
        }
        if let Some(root) = text(&mut self.zip, "xl/styles.xml").as_deref().and_then(parsed) {
            out.styles = Arc::new(styles(&root));
        }
        if let Some(Target::Part(name)) = all.iter().find(|r| r.is(&["theme"])).map(|r| r.target.clone()) {
            if self.load(&name) {
                out.theme = Some((Arc::new(theme.clone()), name));
            }
        }
        let mut package = self.package_rels();
        for r in &package {
            let Target::Part(name) = &r.target else { continue };
            let slot = if r.is(&["core-properties"]) {
                &mut out.core
            } else if r.is(&["extended-properties"]) {
                &mut out.app
            } else {
                continue;
            };
            *slot = text(&mut self.zip, name).as_deref().and_then(parsed).map(Arc::new);
        }
        let macros = all.iter().any(|r| r.is(&["vbaProject"]));
        if package.iter().any(|r| r.is(&["origin"])) {
            self.lost.insert("signature");
        }
        // Buttons a workbook adds to the ribbon run its macros.
        package.retain(|r| !r.is(PACKAGE_RELS_DROPPED) && !(macros && r.is(&["extensibility"])));
        self.follow(&mut package);
        out.package_rels = package;
        out.parts = Arc::new(self.parts);
        (out, self.lost.into_iter().collect())
    }

    fn package_rels(&mut self) -> Vec<Rel> {
        let Some(root) = crate::ooxml::read_part(&mut self.zip, "_rels/.rels").as_deref().and_then(parsed) else { return Vec::new() };
        root.els()
            .filter_map(|e| {
                let target = e.attr("Target")?;
                let external = e.attr("TargetMode").as_deref() == Some("External");
                Some(Rel { id: e.attr("Id")?, kind: e.attr("Type")?, target: if external { Target::External(target) } else { Target::Part(resolve("", &target)) } })
            })
            .collect()
    }

    fn workbook(&mut self, root: &El, all: &[Rel], out: &mut Kept) {
        let scope = Scope::of(root);
        let mut book = KeptBook::default();
        let mut rels = Vec::new();
        // The sheets, to number the worksheets among them.
        let mut worksheets: Vec<Option<u32>> = Vec::new();
        let mut ids: Vec<Option<String>> = Vec::new();
        let mut n = 0;
        for e in root.child("sheets").into_iter().flat_map(|s| s.els()) {
            let id = e.attrs.iter().find(|(n, _)| n.ends_with(":id")).map(|(_, v)| v.clone()).unwrap_or_default();
            let rel = all.iter().find(|r| r.id == id);
            ids.push(e.attr("sheetId"));
            if rel.is_some_and(|r| r.is(&["worksheet"])) {
                worksheets.push(Some(n));
                n += 1;
                continue;
            }
            worksheets.push(None);
            // Excel 4 macro sheets go with the other macros; a chart sheet stays.
            if let Some(rel) = rel.filter(|r| r.is(&["chartsheet"])) {
                if matches!(&rel.target, Target::Part(p) if self.load(p)) {
                    let mut el = e.clone();
                    el.attrs.retain(|(n, _)| !n.contains(':'));
                    out.others.push(OtherSheet { el, rel: rel.clone(), after: n });
                }
            }
        }
        for e in root.els() {
            match e.local() {
                "fileSharing" | "functionGroups" | "oleSize" | "smartTagPr" | "smartTagTypes" | "webPublishing" => book.whole.push(scope.take(e, &mut rels, all)),
                "fileRecoveryPr" => {
                    // What went wrong with the opened file is not said of the new one.
                    let mut e = scope.take(e, &mut rels, all);
                    e.attrs.retain(|(n, _)| n == "autoRecover");
                    if !e.attrs.is_empty() {
                        book.whole.push(e);
                    }
                }
                "workbookPr" => book.workbook_pr = Some(scope.take(e, &mut rels, all)),
                "calcPr" => book.calc = Some(scope.take(e, &mut rels, all)),
                "bookViews" => {
                    book.view = e.els().next().map(|v| scope.take(v, &mut rels, all));
                    let tab = |name: &str| {
                        let i = book.view.as_ref().and_then(|v| v.attr(name)).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                        worksheets.get(i).copied().flatten()
                    };
                    out.active = tab("activeTab");
                    out.first = tab("firstSheet");
                }
                "definedNames" => {
                    for d in e.els() {
                        let others = other_attrs(d, &["name", "localSheetId", "hidden"]);
                        if let (false, Some(name)) = (others.is_empty(), d.attr("name")) {
                            let sheet = d.attr("localSheetId").and_then(|v| v.parse::<usize>().ok()).and_then(|i| ids.get(i).cloned().flatten());
                            book.names.push(((name.to_lowercase(), sheet), others));
                        }
                    }
                }
                "extLst" => {
                    for x in e.els() {
                        if !x.attr("uri").is_some_and(|u| DROPPED_EXTENSIONS.contains(&u.to_uppercase().as_str())) {
                            book.ext.push(scope.take(x, &mut rels, all));
                        }
                    }
                }
                _ => {}
            }
        }
        for (kinds, name) in [
            (&["vbaProject", "xlMacrosheet", "xlIntlMacrosheet", "dialogsheet"][..], "macros"),
            (&["powerPivotData"], "data_model"),
            (&["timelineCache"], "timelines"),
            (&["revisionHeaders"], "change_log"),
        ] {
            if all.iter().any(|r| r.is(kinds)) {
                self.lost.insert(name);
            }
        }
        // Rich values are also how Excel stores its newer errors, which CellX reads.
        let structures = all.iter().find(|r| r.is(&["rdRichValueStructure"])).map(|r| r.target.clone());
        if let Some(Target::Part(p)) = structures {
            if crate::ooxml::read_part(&mut self.zip, &p).is_some_and(|t| ["_localImage", "_webimage", "_linkedentity"].iter().any(|k| t.contains(k))) {
                self.lost.insert("cell_data");
            }
        }
        for id in self.missing(&rels) {
            book.whole.retain(|e| !points_at(e, &id));
            book.ext.retain(|e| !points_at(e, &id));
        }
        for r in all {
            if r.is(BOOK_RELS_WRITTEN) || r.is(&["chartsheet", "dialogsheet"]) || rels.contains(r) {
                continue;
            }
            // Power Query's custom XML is put back by `powerquery::preserve`.
            if let Target::Part(p) = &r.target {
                let loaded = self.parts.contains_key(p);
                if !self.load(p) {
                    continue;
                }
                if r.is(&["customXml"]) && self.parts.get(p).is_some_and(|x| is_mashup(&x.bytes)) {
                    if !loaded {
                        self.parts.remove(p);
                    }
                    continue;
                }
            }
            rels.push(r.clone());
        }
        book.rels = rels;
        out.book = Arc::new(book);
    }
}

/// What is lost of one object of a drawing, if anything.
fn lost_object(anchor: roxmltree::Node) -> Option<&'static str> {
    let object = anchor.children().find(|n| n.is_element() && !matches!(n.tag_name().name(), "from" | "to" | "pos" | "ext" | "clientData"))?;
    let has = |name: &str| object.descendants().any(|n| n.tag_name().name() == name);
    let full = |name: &str| object.descendants().any(|n| n.tag_name().name() == name && (n.children().any(|c| c.is_element()) || n.attributes().any(|a| a.value() != "0")));
    let turned = object.descendants().any(|n| n.has_tag_name("xfrm") && n.attribute("rot").is_some_and(|r| r != "0"));
    let details = full("srcRect") || full("effectLst") || has("hlinkClick") || turned;
    if anchor.has_tag_name("absoluteAnchor") {
        return Some("shapes");
    }
    match object.tag_name().name() {
        "pic" if !has("blip") => Some("shapes"),
        "pic" => details.then_some("object_details"),
        "sp" | "cxnSp" if crate::shapes::read_sp(object).is_none() => Some("shapes"),
        "sp" | "cxnSp" => {
            let linked = object.attribute("textlink").is_some_and(|t| !t.is_empty());
            (details || linked || has("gradFill") || has("pattFill") || has("blipFill") || has("prstDash")).then_some("object_details")
        }
        "graphicFrame" => (!has("chart") && !has("slicer")).then_some("shapes"),
        "AlternateContent" if has("timeslicer") => Some("timelines"),
        "AlternateContent" if object.descendants().any(|n| n.tag_name().name() == "chart") => Some("charts"),
        // A form control's stand-in, named by its relationship, or a slicer.
        "AlternateContent" if has("slicer") || object.descendants().any(|n| n.attribute("spid").is_some()) => None,
        _ => Some("shapes"),
    }
}

/// Whether a custom XML item holds Power Query's queries (UTF-8 or UTF-16).
fn is_mashup(item: &[u8]) -> bool {
    let ascii: Vec<u8> = item.iter().copied().filter(|b| *b != 0).take(4096).collect();
    String::from_utf8_lossy(&ascii).contains("DataMashup")
}

/// Row attributes CellX does not know, by row.
pub(crate) fn row_flags(data: &str) -> Flags {
    use quick_xml::events::Event;
    const NAMES: [&str; 4] = ["collapsed", "thickTop", "thickBot", "ph"];
    let mut out = Flags::new();
    // Most sheets have none: a fast search instead of a scan of every cell.
    if !NAMES.iter().any(|n| data.contains(&format!(" {n}=\""))) {
        return out;
    }
    let mut reader = quick_xml::Reader::from_str(data);
    reader.config_mut().check_end_names = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "row" => {
                let mut r = 0;
                let mut flags = Vec::new();
                for a in e.attributes().flatten() {
                    let name = a.key.as_ref().to_string();
                    if name == "r" {
                        r = a.value.parse().unwrap_or(0);
                    } else if NAMES.contains(&name.as_str()) && !matches!(a.value.as_ref(), "0" | "false") {
                        flags.push((name, a.value.to_string()));
                    }
                }
                if r > 0 && !flags.is_empty() {
                    out.insert(r, flags);
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

fn styles(root: &El) -> KeptStyles {
    let scope = Scope::of(root);
    let take = |e: &El| scope.take(e, &mut Vec::new(), &[]);
    let mut out = KeptStyles::default();
    let table_styles = root.child("tableStyles");
    if table_styles.is_some_and(|t| t.els().next().is_some() || !other_attrs(t, &["count"]).is_empty()) {
        out.table_styles = table_styles.map(take);
    }
    let dxfs: Vec<&El> = root.child("dxfs").map(|d| d.els().collect()).unwrap_or_default();
    if let Some(t) = &out.table_styles {
        t.walk(&mut |e: &El| {
            if let Some(i) = e.attr("dxfId").and_then(|v| v.parse::<usize>().ok()) {
                if let Some(d) = dxfs.get(i) {
                    out.dxfs.insert(i, take(d));
                }
            }
        });
    }
    out.colors = root.child("colors").map(take);
    out.ext = root.child("extLst").map(|x| x.els().map(take).collect()).unwrap_or_default();
    out.cell_styles = root
        .child("cellStyles")
        .into_iter()
        .flat_map(|s| s.els())
        .filter_map(|s| Some((s.attr("name")?, other_attrs(s, &["name", "xfId", "builtinId"]))))
        .filter(|(_, a)| !a.is_empty())
        .collect();
    out
}

// ---------------------------------------------------------------- following edits

/// Attributes that hold cells of the element's own sheet, by element.
fn cells_attr(e: &El) -> Option<&'static str> {
    Some(match e.local() {
        "protectedRange" => "sqref",
        "cellWatch" | "cellSmartTags" => "r",
        "sortState" | "sortCondition" | "oleSize" => "ref",
        _ => return None,
    })
}

/// Rewrites the references in `e` with `cells` (ranges of the own sheet, none
/// when they are gone) and `formula`. Says whether `e` still has any cells.
fn follow(e: &mut El, cells: &dyn Fn(&str) -> Option<String>, formula: &dyn Fn(&str) -> String) -> bool {
    if let Some(name) = cells_attr(e) {
        if let Some(old) = e.attr(name) {
            match cells(&old) {
                Some(new) if new != old => e.set_attr(name, &new),
                Some(_) => {}
                None => return false,
            }
        }
    }
    match e.name.as_str() {
        "xm:sqref" => {
            let old = e.text();
            match cells(&old) {
                Some(new) if new != old => e.set_text(&new),
                Some(_) => {}
                None => return false,
            }
        }
        "xm:f" => {
            let old = e.text();
            let new = formula(&old);
            if new != old {
                e.set_text(&new);
            }
        }
        _ => {}
    }
    let had = e.els().count();
    let mut gone = false;
    e.kids.retain_mut(|k| match k {
        Node::El(c) => {
            let keep = follow(c, cells, formula);
            gone |= !keep && c.name == "xm:sqref";
            keep
        }
        Node::Raw(_) => true,
    });
    // A list whose last entry went would be empty, which the schema forbids.
    !gone && (had == 0 || e.els().next().is_some())
}

fn follow_all(list: &mut Vec<El>, cells: &dyn Fn(&str) -> Option<String>, formula: &dyn Fn(&str) -> String) {
    list.retain_mut(|e| follow(e, cells, formula));
}

impl Kept {
    pub(crate) fn sheet(&self, sheet: u32) -> Option<&KeptSheet> {
        self.sheets.iter().find(|s| s.sheet == sheet)
    }

    /// Cells of `sheet` moved: rows or columns inserted or deleted, whole or in part.
    pub(crate) fn shift(&mut self, names: &[String], sheet: u32, shift: &CellShift) {
        let target = names.get(sheet as usize).cloned().unwrap_or_default();
        let moved = |text: &str, own: &str| refs::shift_refs(&format!("={text}"), own, &target, shift).trim_start_matches('=').to_string();
        for s in &mut self.sheets {
            let own = names.get(s.sheet as usize).cloned().unwrap_or_default();
            let here = s.sheet == sheet;
            let cells = |text: &str| {
                if !here {
                    return Some(text.to_string());
                }
                let parts: Vec<String> = text.split_whitespace().map(|p| moved(p, &own)).filter(|p| !p.is_empty() && !p.contains("#REF!")).collect();
                (!parts.is_empty()).then(|| parts.join(" "))
            };
            let formula = |text: &str| moved(text, &own);
            follow_all(&mut s.whole, &cells, &formula);
            follow_all(&mut s.ranges, &cells, &formula);
            follow_all(&mut s.ext, &cells, &formula);
            if here && shift.whole() {
                let flags = if shift.columns { &mut s.cols } else { &mut s.rows };
                *flags = std::mem::take(flags).into_iter().filter_map(|(i, f)| Some((shift.index(i)?, f))).collect();
            }
        }
        self.edit_chart_formulas(|text| moved(text, ""));
    }

    pub(crate) fn rename_sheet(&mut self, old: &str, new: &str) {
        let quoted = format!("{}!", crate::workbook::quote_sheet(new));
        let formula = |text: &str| crate::chartkeep::rename_sheet(text, old, &quoted);
        for s in &mut self.sheets {
            follow_all(&mut s.whole, &|c| Some(c.to_string()), &formula);
            follow_all(&mut s.ext, &|c| Some(c.to_string()), &formula);
            for r in s.whole.iter_mut().filter(|e| e.is("dataConsolidate")) {
                r.walk_mut(&mut |e: &mut El| {
                    if e.is("dataRef") && e.attr("sheet").is_some_and(|n| n.eq_ignore_ascii_case(old)) {
                        e.set_attr("sheet", new);
                    }
                });
            }
        }
        self.edit_chart_formulas(formula);
    }

    /// The charts of chart sheets show cells of the worksheets.
    fn edit_chart_formulas(&mut self, edit: impl Fn(&str) -> String) {
        let mut parts: BTreeSet<String> = BTreeSet::new();
        let mut open: Vec<String> = self.others.iter().filter_map(|o| if let Target::Part(p) = &o.rel.target { Some(p.clone()) } else { None }).collect();
        while let Some(p) = open.pop() {
            if let Some(part) = self.parts.get(&p).filter(|_| parts.insert(p)) {
                open.extend(part.rels.iter().filter_map(|r| if let Target::Part(p) = &r.target { Some(p.clone()) } else { None }));
            }
        }
        for name in parts {
            let part = &self.parts[&name];
            if !part.content_type.as_deref().is_some_and(|t| t.ends_with("drawingml.chart+xml")) {
                continue;
            }
            let bytes = self.edited.get(&name).unwrap_or(&part.bytes);
            let Some((head, mut root)) = std::str::from_utf8(bytes).ok().and_then(|t| parsed(t).and_then(|_| xmltree::parse(t.trim_start_matches('\u{feff}')))) else { continue };
            let mut changed = false;
            root.walk_mut(&mut |e: &mut El| {
                if e.is("f") {
                    let old = e.text();
                    let new = edit(&old);
                    if new != old {
                        e.set_text(&new);
                        changed = true;
                    }
                }
            });
            if changed {
                let mut out = head;
                root.write(&mut out);
                self.edited.insert(name, Arc::new(out.into_bytes()));
            }
        }
    }

    /// Sheet `i` is now number `map(i)`.
    pub(crate) fn remap_sheets(&mut self, map: impl Fn(u32) -> u32) {
        for s in &mut self.sheets {
            s.sheet = map(s.sheet);
        }
        self.active = self.active.map(&map);
        self.first = self.first.map(&map);
    }

    pub(crate) fn delete_sheet(&mut self, sheet: u32, name: &str) {
        self.sheets.retain(|s| s.sheet != sheet);
        let down = |i: u32| if i > sheet { i - 1 } else { i };
        self.active = self.active.filter(|i| *i != sheet);
        self.first = self.first.filter(|i| *i != sheet);
        self.remap_sheets(down);
        for o in self.others.iter_mut().filter(|o| o.after > sheet) {
            o.after -= 1;
        }
        let gone = format!("{}!", crate::workbook::quote_sheet(name));
        self.edit_chart_formulas(|f| if crate::chartkeep::rename_sheet(f, name, "\u{0}") != f || f.starts_with(&gone) { "#REF!".into() } else { f.to_string() });
    }

    pub(crate) fn copy_sheet(&mut self, from: u32, to: u32) {
        if let Some(s) = self.sheet(from).cloned() {
            self.sheets.push(KeptSheet { sheet: to, ..s });
        }
    }

    /// 문서 검사: what the file says about its author, company and so on.
    pub(crate) fn properties(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (root, known) in [(&self.core, &["creator", "created", "modified", "lastModifiedBy", "revision", "version", "language"][..]), (&self.app, &["Application", "AppVersion", "DocSecurity", "ScaleCrop", "LinksUpToDate", "SharedDoc", "HyperlinksChanged", "TotalTime", "TitlesOfParts", "HeadingPairs", "Template"][..])] {
            for e in root.iter().flat_map(|r| r.els()).filter(|e| !known.contains(&e.local())) {
                let text = e.text();
                if !text.trim().is_empty() {
                    out.push((e.local().to_string(), text));
                }
            }
        }
        for r in self.package_rels.iter().filter(|r| r.is(&["custom-properties"])) {
            let Target::Part(p) = &r.target else { continue };
            let Some(root) = self.parts.get(p).and_then(|p| std::str::from_utf8(&p.bytes).ok()).and_then(parsed) else { continue };
            for e in root.els() {
                out.push((e.attr("name").unwrap_or_default(), e.els().map(El::text).collect()));
            }
        }
        out
    }

    pub(crate) fn forget_properties(&mut self) {
        self.core = None;
        self.app = None;
        self.package_rels.retain(|r| !r.is(&["custom-properties"]));
        let mut book = (*self.book).clone();
        book.whole.retain(|e| !e.is("fileSharing"));
        self.book = Arc::new(book);
    }

    /// Whether an older CellX, which drops all of this, would lose more than
    /// how the workbook was last looked at.
    pub(crate) fn matters(&self) -> bool {
        !self.others.is_empty()
            || !self.book.rels.is_empty()
            || !self.book.whole.is_empty()
            || self.styles.table_styles.as_ref().is_some_and(|t| t.els().next().is_some())
            || self.book.calc.as_ref().is_some_and(|c| c.attr("fullPrecision").is_some() || c.attr("calcMode").is_some_and(|m| m != "auto"))
            || self.sheets.iter().any(|s| !s.whole.is_empty() || !s.ext.is_empty())
            || self.package_rels.iter().any(|r| r.is(&["custom-properties"]))
    }
}

// ---------------------------------------------------------------- writing

/// Copies the attributes of `from` that `to` does not have, apart from `known`.
fn fill(to: &mut El, from: &El, known: &[&str]) {
    for (n, v) in &from.attrs {
        if !known.contains(&n.as_str()) && !to.attrs.iter().any(|(m, _)| m == n) {
            to.attrs.push((n.clone(), v.clone()));
        }
    }
}

fn empty(name: &str) -> El {
    El { name: name.to_string(), ..Default::default() }
}

/// The child `name` of `root`, made when it is not there.
fn child_of<'a>(root: &'a mut El, name: &str, order: &[&str]) -> &'a mut El {
    if root.child(name).is_none() {
        root.insert(empty(name), order);
    }
    root.child_mut(name).unwrap_or_else(|| unreachable!("just inserted"))
}

fn add_extensions(root: &mut El, ext: &[El], order: &[&str]) {
    if !ext.is_empty() {
        child_of(root, "extLst", order).kids.extend(ext.iter().cloned().map(Node::El));
    }
}

/// Where the `<sheetData>` of a worksheet CellX wrote starts and ends.
fn sheet_data(xml: &str) -> Option<(usize, usize)> {
    let start = xml.find("<sheetData")?;
    if xml[start..].starts_with("<sheetData/>") {
        return Some((start, start + "<sheetData/>".len()));
    }
    Some((start, xml.rfind("</sheetData>")? + "</sheetData>".len()))
}

/// Rows and columns kept in place, as (rows, columns).
fn frozen(view: &El) -> (i32, i32) {
    let Some(pane) = view.child("pane").filter(|p| matches!(p.attr("state").as_deref(), Some("frozen" | "frozenSplit"))) else { return (0, 0) };
    let n = |a: &str| pane.attr(a).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as i32;
    (n("ySplit"), n("xSplit"))
}

impl KeptSheet {
    /// Puts the kept pieces into the worksheet part CellX wrote. `selected`:
    /// whether its tab is selected.
    pub(crate) fn patch(&self, xml: String, selected: bool) -> String {
        let Some((start, end)) = sheet_data(&xml) else { return xml };
        let small = format!("{}<sheetData/>{}", &xml[..start], &xml[end..]);
        let Some((head, mut root)) = xmltree::parse(&small) else { return xml };
        self.patch_view(&mut root, selected);
        if let Some(old) = &self.sheet_pr {
            let pr = child_of(&mut root, "sheetPr", WORKSHEET);
            fill(pr, old, &["filterMode"]);
            if let Some(outline) = old.child("outlinePr") {
                pr.put(outline.clone(), SHEET_PR);
            }
            if let Some(setup) = old.child("pageSetUpPr").filter(|e| e.attr("autoPageBreaks").is_some()) {
                fill(child_of(pr, "pageSetUpPr", SHEET_PR), setup, &["fitToPage"]);
            }
            if pr.attrs.is_empty() && pr.els().next().is_none() {
                root.remove("sheetPr");
            }
        }
        if let Some(old) = &self.format {
            let mut new = old.clone();
            // How deep rows and columns are grouped is what CellX says now.
            new.attrs.retain(|(n, _)| !n.starts_with("outlineLevel"));
            if let Some(now) = root.child("sheetFormatPr") {
                for name in ["outlineLevelRow", "outlineLevelCol"] {
                    if let Some(v) = now.attr(name).filter(|v| v != "0") {
                        new.set_attr(name, &v);
                    }
                }
            }
            root.put(new, WORKSHEET);
        }
        for old in &self.attrs {
            self.patch_attrs(&mut root, old);
        }
        for e in &self.whole {
            if root.child(e.local()).is_none() {
                root.insert(e.clone(), WORKSHEET);
            }
        }
        self.patch_ranges(&mut root);
        add_extensions(&mut root, &self.ext, WORKSHEET);
        if !self.cols.is_empty() {
            if let Some(cols) = root.child_mut("cols") {
                flag_cols(cols, &self.cols);
            }
        }
        let mut out = head;
        root.write(&mut out);
        let Some(at) = out.find("<sheetData/>") else { return xml };
        let rows = flag_rows(&xml[start..end], &self.rows);
        out.replace_range(at..at + "<sheetData/>".len(), &rows);
        out
    }

    fn patch_view(&self, root: &mut El, selected: bool) {
        let Some(view) = root.child_mut("sheetViews").and_then(|v| v.child_mut("sheetView")) else { return };
        view.attrs.retain(|(n, _)| n != "tabSelected");
        if selected {
            view.set_attr("tabSelected", "1");
        }
        let Some(old) = &self.view else { return };
        // 페이지 나누기 미리 보기 is CellX's to say (see `page_view`); with it on
        // or off, `zoomScaleNormal` is the zoom of the ordinary view.
        let preview = |v: &El| v.attr("view").as_deref() == Some("pageBreakPreview");
        let mut known = vec!["showGridLines", "tabSelected", "workbookViewId", "zoomScaleSheetLayoutView"];
        if preview(old) {
            known.extend(["view", "zoomScale"]);
        }
        if preview(view) || preview(old) {
            if let Some(z) = old.attr("zoomScaleNormal") {
                let ordinary = if preview(view) { "zoomScaleNormal" } else { "zoomScale" };
                view.set_attr(ordinary, &z);
            }
        }
        fill(view, old, &known);
        // The panes and the selected cells, unless other rows are frozen now.
        if frozen(view) == frozen(old) {
            view.kids = old.kids.clone();
        }
    }

    /// Editable ranges get back their names and passwords while CellX still
    /// has all their cells unlocked. A range it added keeps the name it gave.
    fn patch_ranges(&self, root: &mut El) {
        // One cell is `B2` in one program and `B2:B2` in another.
        let list = |e: &El| {
            let cells = e.attr("sqref").unwrap_or_default();
            cells.split_whitespace().map(|c| if c.contains(':') { c.to_string() } else { format!("{c}:{c}") }).collect::<Vec<_>>()
        };
        let protected = root.child("sheetProtection").is_some();
        let mut kept: Vec<&El> = self.ranges.iter().collect();
        if protected {
            let now: Vec<String> = root.child("protectedRanges").map(|r| r.els().flat_map(list).collect()).unwrap_or_default();
            kept.retain(|r| list(r).iter().all(|cells| now.contains(cells)));
        }
        if kept.is_empty() {
            return;
        }
        let ranges = child_of(root, "protectedRanges", WORKSHEET);
        let named: Vec<String> = kept.iter().flat_map(|r| list(r)).collect();
        ranges.retain_els(|r| !list(r).iter().all(|cells| named.contains(cells)));
        for (i, r) in kept.into_iter().enumerate() {
            ranges.kids.insert(i, Node::El(r.clone()));
        }
    }

    fn patch_attrs(&self, root: &mut El, old: &El) {
        let name = old.local();
        match name {
            "dataValidations" => {
                if let Some(now) = root.child_mut(name) {
                    fill(now, old, &["count"]);
                }
            }
            "printOptions" => {
                // Only meaningful with the options CellX writes.
                if let Some(now) = root.child_mut(name) {
                    fill(now, old, &["gridLines", "headings", "horizontalCentered", "verticalCentered"]);
                }
            }
            "pageSetup" => {
                const READ: [&str; 8] = ["paperSize", "scale", "orientation", "fitToWidth", "fitToHeight", "firstPageNumber", "useFirstPageNumber", "pageOrder"];
                let has = root.child(name).is_some();
                let now = child_of(root, name, WORKSHEET);
                let same_paper = now.attr("paperSize").unwrap_or_else(|| "9".into()) == old.attr("paperSize").unwrap_or_else(|| "9".into());
                fill(now, old, &READ);
                if !same_paper {
                    now.attrs.retain(|(n, _)| n != "paperWidth" && n != "paperHeight");
                } else if has && old.attr("paperSize").is_none() {
                    // The file left the paper to the printer.
                    now.attrs.retain(|(n, _)| n != "paperSize");
                }
                if !now.attrs.iter().any(|(n, _)| !n.starts_with("xmlns")) {
                    root.remove(name);
                }
            }
            "headerFooter" => {
                const ORDER: &[&str] = &["oddHeader", "oddFooter", "evenHeader", "evenFooter", "firstHeader", "firstFooter"];
                let had = root.child(name).is_some();
                let now = child_of(root, name, WORKSHEET);
                for code in old.els() {
                    let text = code.text();
                    let parts = crate::sheetopts::parse_header_footer(&text);
                    let same = match now.child(code.local()) {
                        Some(n) => crate::sheetopts::parse_header_footer(&n.text()) == parts,
                        // Nothing CellX reads, like a picture alone.
                        None => parts.iter().all(String::is_empty) && !text.is_empty(),
                    };
                    if same {
                        now.put(code.clone(), ORDER);
                    }
                }
                if had || now.els().next().is_some() {
                    fill(now, old, &["differentOddEven", "differentFirst"]);
                } else {
                    root.remove(name);
                }
            }
            _ => {}
        }
    }
}

/// Puts attributes on the columns of `<cols>`, dividing the entries they cover in part.
fn flag_cols(cols: &mut El, flags: &Flags) {
    let mut out = Vec::new();
    for k in std::mem::take(&mut cols.kids) {
        let Node::El(c) = k else { continue };
        let n = |a: &str| c.attr(a).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        let (mut at, max) = (n("min"), n("max"));
        while at <= max {
            let now = flags.get(&at);
            let mut end = at;
            while end < max && flags.get(&(end + 1)) == now {
                end += 1;
            }
            let mut piece = c.clone();
            piece.set_attr("min", &at.to_string());
            piece.set_attr("max", &end.to_string());
            for (name, value) in now.into_iter().flatten() {
                piece.set_attr(name, value);
            }
            out.push(Node::El(piece));
            at = end + 1;
        }
    }
    cols.kids = out;
}

/// Puts attributes on the rows of a `<sheetData>` CellX wrote. A row it did not
/// write has nothing to put them on.
fn flag_rows<'a>(data: &'a str, flags: &Flags) -> std::borrow::Cow<'a, str> {
    if flags.is_empty() {
        return data.into();
    }
    let mut out = String::with_capacity(data.len() + flags.len() * 16);
    let mut done = 0;
    for (r, attrs) in flags {
        let tag = format!("<row r=\"{r}\"");
        let Some(i) = data[done..].find(&tag) else { continue };
        let at = done + i + tag.len();
        out.push_str(&data[done..at]);
        for (n, v) in attrs {
            out.push_str(&format!(" {n}=\"{v}\""));
        }
        done = at;
    }
    out.push_str(&data[done..]);
    out.into()
}

/// What saving needs to know of the workbook beside its xlsx.
pub(crate) struct Saved<'a> {
    pub theme: &'a ironcalc_base::types::Theme,
    /// Whether each sheet is shown.
    pub visible: Vec<bool>,
    /// The formats (dxf) conditional formats use.
    pub used_dxfs: BTreeSet<u32>,
}

/// The package being put together.
struct Package<'a> {
    kept: &'a Kept,
    /// Parts that are new or changed.
    parts: BTreeMap<String, Vec<u8>>,
    names: BTreeSet<String>,
    overrides: String,
}

impl Package<'_> {
    /// Writes a kept part and those it leads to; `done` maps the parts already
    /// written for the same owner to their new names.
    fn emit(&mut self, name: &str, done: &mut HashMap<String, String>) -> Option<String> {
        if let Some(n) = done.get(name) {
            return Some(n.clone());
        }
        let part = self.kept.parts.get(name)?;
        let (stem, ext) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
        let new = std::iter::once(name.to_string()).chain((2..).map(|n| format!("{stem}_{n}{ext}"))).find(|n| !self.names.contains(n))?;
        self.names.insert(new.clone());
        done.insert(name.to_string(), new.clone());
        let bytes = self.kept.edited.get(name).unwrap_or(&part.bytes);
        self.parts.insert(new.clone(), bytes.as_ref().clone());
        if let Some(t) = &part.content_type {
            self.overrides.push_str(&format!(r#"<Override PartName="/{}" ContentType="{}"/>"#, esc(&new), esc(t)));
        }
        self.part_rels(&new, &part.rels, done);
        Some(new)
    }

    fn part_rels(&mut self, owner: &str, rels: &[Rel], done: &mut HashMap<String, String>) {
        if rels.is_empty() {
            return;
        }
        let items: String = rels.iter().filter_map(|r| self.relationship(&r.id, r, done)).collect();
        let (dir, file) = owner.rsplit_once('/').unwrap_or(("", owner));
        let name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        self.names.insert(name.clone());
        self.parts.insert(name, format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{items}</Relationships>"#).into_bytes());
    }

    fn relationship(&mut self, id: &str, r: &Rel, done: &mut HashMap<String, String>) -> Option<String> {
        Some(match &r.target {
            Target::External(t) => format!(r#"<Relationship Id="{}" Type="{}" Target="{}" TargetMode="External"/>"#, esc(id), esc(&r.kind), esc(t)),
            Target::Part(p) => {
                let to = self.emit(p, done)?;
                format!(r#"<Relationship Id="{}" Type="{}" Target="/{}"/>"#, esc(id), esc(&r.kind), esc(&to))
            }
        })
    }
}

fn insert_before(xml: &mut String, close: &str, text: &str) {
    if !text.is_empty() {
        let at = xml.rfind(close).unwrap_or(xml.len());
        xml.insert_str(at, text);
    }
}

impl Kept {
    /// Whether the tab of sheet `i` is selected when the file opens on `active`.
    pub(crate) fn selected(&self, i: u32, active: u32) -> bool {
        // Tabs selected together stay so while the file opens on the same sheet.
        i == active || (self.active == Some(active) && self.sheet(i).and_then(|s| s.view.as_ref()).is_some_and(|v| attr_flag(v, "tabSelected")))
    }

    /// The sheet the file opens on: the one it opened on, or the first visible one.
    pub(crate) fn active_sheet(&self, visible: &[bool]) -> u32 {
        let shown = |i: &u32| visible.get(*i as usize).copied().unwrap_or(false);
        self.active.filter(shown).or_else(|| (0..visible.len() as u32).find(shown)).unwrap_or(0)
    }

    /// Puts back everything but the worksheets' own pieces, which
    /// [`KeptSheet::patch`] already did.
    pub(crate) fn finish(&self, xlsx: Vec<u8>, saved: &Saved) -> Result<Vec<u8>> {
        let zerr = |e: zip::result::ZipError| CellxError::Xlsx(e.to_string());
        let mut zin = zip::ZipArchive::new(Cursor::new(&xlsx)).map_err(zerr)?;
        let order: Vec<String> = zin.file_names().filter_map(|n| n.ok().map(|n| n.to_string())).filter(|n| !n.ends_with('/')).collect();
        let mut text = |name: &str| crate::ooxml::read_part(&mut zin, name);
        let mut p = Package { kept: self, parts: BTreeMap::new(), names: order.iter().cloned().collect(), overrides: String::new() };

        for s in self.sheets.iter().filter(|s| !s.rels.is_empty()) {
            let name = format!("xl/worksheets/_rels/sheet{}.xml.rels", s.sheet + 1);
            let mut done = HashMap::new();
            let items: String = s.rels.iter().enumerate().filter_map(|(i, r)| p.relationship(&rel_id(i), r, &mut done)).collect();
            let mut rels = text(&name).unwrap_or_else(|| r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#.into());
            insert_before(&mut rels, "</Relationships>", &items);
            p.parts.insert(name, rels.into_bytes());
        }

        // The workbook, with its chart sheets.
        let mut done = HashMap::new();
        let mut book_rels: String = self.book.rels.iter().enumerate().filter_map(|(i, r)| p.relationship(&rel_id(i), r, &mut done)).collect();
        for (i, o) in self.others.iter().enumerate() {
            book_rels.extend(p.relationship(&format!("rIdKeptSheet{}", i + 1), &o.rel, &mut HashMap::new()));
        }
        if let Some((head, mut root)) = text(WORKBOOK).and_then(|t| xmltree::parse(&t)) {
            self.patch_workbook(&mut root, saved);
            let mut out = head;
            root.write(&mut out);
            p.parts.insert(WORKBOOK.into(), out.into_bytes());
        }
        if let Some(mut rels) = text("xl/_rels/workbook.xml.rels") {
            insert_before(&mut rels, "</Relationships>", &book_rels);
            p.parts.insert("xl/_rels/workbook.xml.rels".into(), rels.into_bytes());
        }

        if *self.styles != KeptStyles::default() {
            if let Some((head, mut root)) = text("xl/styles.xml").and_then(|t| xmltree::parse(&t)) {
                self.styles.patch(&mut root, &saved.used_dxfs);
                let mut out = head;
                root.write(&mut out);
                p.parts.insert("xl/styles.xml".into(), out.into_bytes());
            }
        }
        // The theme part, while its colors are the ones CellX read.
        if let Some((theme, name)) = &self.theme {
            if let Some(part) = self.parts.get(name).filter(|_| **theme == *saved.theme) {
                p.parts.insert("xl/theme/theme1.xml".into(), part.bytes.as_ref().clone());
                p.part_rels("xl/theme/theme1.xml", &part.rels, &mut HashMap::new());
            }
        }
        for (kept, name, now) in [
            (&self.core, "docProps/core.xml", &["creator", "created", "modified", "lastModifiedBy"][..]),
            // The list of sheet names, which is Excel's to write.
            (&self.app, "docProps/app.xml", &["Application", "AppVersion", "TitlesOfParts", "HeadingPairs", "DigSig"][..]),
        ] {
            let Some(kept) = kept else { continue };
            let Some((head, new)) = text(name).and_then(|t| xmltree::parse(&t)) else { continue };
            let scope = Scope::of(&new);
            let mut root = (**kept).clone();
            root.retain_els(|e| !now.contains(&e.local()));
            for e in new.els().filter(|e| now.contains(&e.local())) {
                let mut e = scope.take(e, &mut Vec::new(), &[]);
                if let Some((_, uri)) = new.attrs.iter().find(|(n, _)| n == "xmlns").filter(|_| !e.name.contains(':')) {
                    e.attrs.push(("xmlns".into(), uri.clone()));
                }
                root.kids.push(Node::El(e));
            }
            let mut out = head;
            root.write(&mut out);
            p.parts.insert(name.into(), out.into_bytes());
        }

        let mut done = HashMap::new();
        let package: String = self.package_rels.iter().enumerate().filter_map(|(i, r)| p.relationship(&rel_id(i), r, &mut done)).collect();
        if let Some(mut rels) = text("_rels/.rels").filter(|_| !package.is_empty()) {
            insert_before(&mut rels, "</Relationships>", &package);
            p.parts.insert("_rels/.rels".into(), rels.into_bytes());
        }
        if let Some(mut types) = text("[Content_Types].xml") {
            insert_before(&mut types, "</Types>", &p.overrides);
            p.parts.insert("[Content_Types].xml".into(), types.into_bytes());
        }

        let mut out = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(xlsx.len())));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for name in &order {
            match p.parts.remove(name) {
                Some(data) => {
                    out.start_file(name.as_str(), options).map_err(zerr)?;
                    out.write_all(&data)?;
                }
                None => out.raw_copy_file(zin.by_name(name).map_err(zerr)?).map_err(zerr)?,
            }
        }
        for (name, data) in &p.parts {
            out.start_file(name.as_str(), options).map_err(zerr)?;
            out.write_all(data)?;
        }
        Ok(out.finish().map_err(zerr)?.into_inner())
    }

    fn patch_workbook(&self, root: &mut El, saved: &Saved) {
        let book = &self.book;
        for e in &book.whole {
            if root.child(e.local()).is_none() {
                root.insert(e.clone(), BOOK);
            }
        }
        if let Some(old) = &book.workbook_pr {
            fill(child_of(root, "workbookPr", BOOK), old, &["date1904"]);
        }
        if let Some(old) = &book.calc {
            let now = child_of(root, "calcPr", BOOK);
            // Without `calcId` Excel calculates the workbook with its own engine
            // when it opens it, which is right for values CellX calculated.
            let mut known = vec!["iterate", "calcId", "calcCompleted"];
            if now.attr("iterate").is_some() || attr_flag(old, "iterate") {
                known.extend(["iterateCount", "iterateDelta"]);
            }
            fill(now, old, &known);
        }
        add_extensions(root, &book.ext, BOOK);
        // Names are matched by the sheet's id: its number may have changed.
        let ids: Vec<Option<String>> = root.child("sheets").map(|s| s.els().map(|e| e.attr("sheetId")).collect()).unwrap_or_default();
        if let Some(names) = root.child_mut("definedNames") {
            for d in names.els_mut() {
                let sheet = d.attr("localSheetId").and_then(|v| v.parse::<usize>().ok()).and_then(|i| ids.get(i).cloned().flatten());
                let key = (d.attr("name").unwrap_or_default().to_lowercase(), sheet);
                if let Some((_, attrs)) = book.names.iter().find(|(k, _)| *k == key) {
                    fill(d, &El { attrs: attrs.clone(), ..Default::default() }, &[]);
                }
            }
        }
        // Worksheets counted among all sheets.
        let place = |i: u32| i + self.others.iter().filter(|o| o.after <= i).count() as u32;
        if let Some(view) = root.child_mut("bookViews").and_then(|v| v.child_mut("workbookView")) {
            view.set_attr("activeTab", &place(self.active_sheet(&saved.visible)).to_string());
            if let Some(old) = &book.view {
                fill(view, old, &["activeTab", "firstSheet"]);
            }
            if let Some(first) = self.first.filter(|i| *i > 0 && (*i as usize) < saved.visible.len()) {
                view.set_attr("firstSheet", &place(first).to_string());
            }
        }
        if self.others.is_empty() {
            return;
        }
        if let Some(names) = root.child_mut("definedNames") {
            for d in names.els_mut() {
                if let Some(i) = d.attr("localSheetId").and_then(|v| v.parse::<u32>().ok()) {
                    d.set_attr("localSheetId", &place(i).to_string());
                }
            }
        }
        let Some(sheets) = root.child_mut("sheets") else { return };
        sheets.kids.retain(|k| matches!(k, Node::El(_)));
        let mut names: Vec<String> = sheets.els().filter_map(|e| e.attr("name")).map(|n| n.to_lowercase()).collect();
        let mut used: Vec<u32> = sheets.els().filter_map(|e| e.attr("sheetId")?.parse().ok()).collect();
        for (i, o) in self.others.iter().enumerate() {
            let mut el = o.el.clone();
            let name = el.attr("name").unwrap_or_default();
            if names.contains(&name.to_lowercase()) {
                let free = (2..).map(|n| format!("{} ({n})", name.chars().take(26).collect::<String>())).find(|n| !names.contains(&n.to_lowercase()));
                el.set_attr("name", &free.unwrap_or_default());
            }
            names.push(el.attr("name").unwrap_or_default().to_lowercase());
            let id = el.attr("sheetId").and_then(|v| v.parse().ok()).filter(|id| !used.contains(id)).unwrap_or_else(|| used.iter().max().map_or(1, |m| m + 1));
            used.push(id);
            el.set_attr("sheetId", &id.to_string());
            el.attrs.push(("xmlns:r".into(), R_NS.into()));
            el.attrs.push(("r:id".into(), format!("rIdKeptSheet{}", i + 1)));
            // Those before it are in place already.
            let at = (o.after as usize + i).min(sheets.kids.len());
            sheets.kids.insert(at, Node::El(el));
        }
    }
}

impl KeptStyles {
    fn patch(&self, root: &mut El, used: &BTreeSet<u32>) {
        if let Some(old) = &self.table_styles {
            let mut new = old.clone();
            let dxfs = child_of(root, "dxfs", STYLES);
            let mut numbers: HashMap<usize, usize> = HashMap::new();
            for (i, dxf) in &self.dxfs {
                let count = dxfs.els().count();
                // In the place it had, unless a conditional format uses that one
                // too: CellX may have changed it.
                let at = if *i < count && !used.contains(&(*i as u32)) { *i } else { count };
                if at == count {
                    dxfs.kids.push(Node::El(dxf.clone()));
                } else if let Some(d) = dxfs.els_mut().nth(at) {
                    *d = dxf.clone();
                }
                numbers.insert(*i, at);
            }
            let count = dxfs.els().count();
            dxfs.set_attr("count", &count.to_string());
            new.walk_mut(&mut |e: &mut El| {
                if let Some(n) = e.attr("dxfId").and_then(|v| v.parse::<usize>().ok()).and_then(|i| numbers.get(&i)) {
                    e.set_attr("dxfId", &n.to_string());
                }
            });
            root.put(new, STYLES);
        }
        if let Some(colors) = &self.colors {
            if root.child("colors").is_none() {
                root.insert(colors.clone(), STYLES);
            }
        }
        add_extensions(root, &self.ext, STYLES);
        if let Some(styles) = root.child_mut("cellStyles") {
            for s in styles.els_mut() {
                if let Some((_, attrs)) = self.cell_styles.iter().find(|(n, _)| Some(n) == s.attr("name").as_ref()) {
                    fill(s, &El { attrs: attrs.clone(), ..Default::default() }, &[]);
                }
            }
        }
    }
}
