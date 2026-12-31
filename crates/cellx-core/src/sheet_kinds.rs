//! Workbooks with sheets that are not worksheets: chart sheets, Excel 4 macro
//! sheets and dialog sheets.
//!
//! CellX numbers the worksheets only, while the file counts every sheet
//! (`localSheetId`, `activeTab`). The readers get a workbook part that lists
//! only the worksheets, with those numbers changed to match, so that what
//! belongs to a sheet is not given to the one before it.

use std::borrow::Cow;
use std::io::{Cursor, Read, Write};

use crate::xmltree::{self, El};

const WORKBOOK: &str = "xl/workbook.xml";

fn text<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<String> {
    let mut out = String::new();
    zip.by_name(name).ok()?.read_to_string(&mut out).ok()?;
    Some(out)
}

/// The package with only its worksheets listed in the workbook part.
pub(crate) fn only_worksheets(bytes: &[u8]) -> Cow<'_, [u8]> {
    match convert(bytes) {
        Some(converted) => Cow::Owned(converted),
        None => Cow::Borrowed(bytes),
    }
}

/// Which of the workbook's sheets, in order, are worksheets.
fn kinds(root: &El, rels: &[(String, String, String, bool)]) -> Vec<bool> {
    let is_worksheet = |sheet: &El| {
        let id = sheet.attrs.iter().find(|(n, _)| n.rsplit_once(':').is_some_and(|(_, l)| l == "id")).map(|(_, v)| v.as_str());
        id.and_then(|id| rels.iter().find(|r| r.0 == id)).is_some_and(|r| r.1.ends_with("/worksheet"))
    };
    root.child("sheets").map(|s| s.els().filter(|e| e.is("sheet")).map(is_worksheet).collect()).unwrap_or_default()
}

fn convert(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let xml = text(&mut zip, WORKBOOK)?;
    roxmltree::Document::parse(&xml).ok()?;
    let rels = crate::ooxml::rels_raw(&mut zip, WORKBOOK);
    let (head, mut root) = xmltree::parse(&xml)?;
    let kinds = kinds(&root, &rels);
    if kinds.iter().all(|k| *k) || !kinds.contains(&true) {
        return None;
    }
    keep_worksheets(&mut root, &kinds);
    let mut part = head;
    root.write(&mut part);

    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).ok()?;
        if entry.name().is_ok_and(|n| n == WORKBOOK) {
            drop(entry);
            out.start_file(WORKBOOK, zip::write::SimpleFileOptions::default()).ok()?;
            out.write_all(part.as_bytes()).ok()?;
        } else {
            out.raw_copy_file(entry).ok()?;
        }
    }
    Some(out.finish().ok()?.into_inner())
}

fn keep_worksheets(root: &mut El, kinds: &[bool]) {
    // The number of a sheet among the worksheets.
    let number = |i: usize| kinds.get(i).filter(|k| **k).map(|_| kinds[..i].iter().filter(|k| **k).count());
    if let Some(sheets) = root.child_mut("sheets") {
        let mut i = 0;
        sheets.kids.retain(|k| {
            let xmltree::Node::El(e) = k else { return true };
            if !e.is("sheet") {
                return true;
            }
            i += 1;
            kinds[i - 1]
        });
    }
    if let Some(names) = root.child_mut("definedNames") {
        let local = |e: &El| e.attr("localSheetId").and_then(|v| v.parse::<usize>().ok());
        // A name local to a chart sheet has no sheet here.
        names.retain_els(|e| local(e).is_none_or(|i| number(i).is_some()));
        for e in names.els_mut() {
            if let Some(i) = local(e).and_then(number) {
                e.set_attr("localSheetId", &i.to_string());
            }
        }
    }
    if let Some(views) = root.child_mut("bookViews") {
        for v in views.els_mut() {
            for name in ["activeTab", "firstSheet"] {
                if let Some(i) = v.attr(name).and_then(|x| x.parse::<usize>().ok()) {
                    // From a sheet that is left out to the worksheet after it, or the last one.
                    let to = (i..kinds.len()).find_map(number).unwrap_or_else(|| kinds.iter().filter(|k| **k).count() - 1);
                    v.set_attr(name, &to.to_string());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::workbook::Workbook;

    /// A chart sheet before and between worksheets: names, page setups,
    /// filters and validations stay with their own sheets.
    #[test]
    fn a_chart_sheet_does_not_shift_what_belongs_to_the_next_sheets() {
        let bytes = include_bytes!("../tests/fixtures/roundtrip/xw_chartsheet_first.xlsx");
        let wb = Workbook::from_xlsx_package(bytes, "Book1").unwrap();
        assert_eq!(wb.sheet_names(), ["Data", "Next"]);
        let check = |wb: &Workbook| {
            assert_eq!(wb.names().iter().find(|n| n.name == "Local").map(|n| n.scope), Some(Some(1)));
            assert_eq!(wb.validations(0).len(), 1);
            assert_eq!(wb.validations(1).len(), 0);
            assert!(wb.page_setup(0).landscape && !wb.page_setup(1).landscape);
            assert!(wb.page_setup(0).print_area.is_none() && wb.page_setup(1).print_area.is_some());
            assert_eq!(wb.filters.iter().map(|f| f.sheet).collect::<Vec<_>>(), [0]);
            assert_eq!(wb.charts.iter().map(|c| c.sheet).collect::<Vec<_>>(), [1]);
        };
        check(&wb);
        check(&Workbook::from_xlsx_package(&wb.xlsx_bytes().unwrap(), "Book1").unwrap());
    }
}
