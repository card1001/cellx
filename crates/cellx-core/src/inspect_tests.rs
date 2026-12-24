//! The document inspector against saved packages: what is removed must not be
//! anywhere in the file.

use std::io::{Cursor, Read};
use std::path::Path;

use crate::extras::{PivotDef, PivotSource, PivotValue};
use crate::inspect::Category;
use crate::project::{self, ProjectAssets, SavedConnector, SavedPipeline};
use crate::refs::Axis;
use crate::workbook::{CellRange, Workbook};

fn cell(r: i32, c: i32) -> CellRange {
    CellRange { r0: r, c0: c, r1: r, c1: c }
}

/// Every part of a package, those of the xlsx inside a `.cellx` too.
fn unzipped(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).unwrap();
        if name.ends_with(".xlsx") {
            out.extend(unzipped(&buf));
        }
        out.push((name, buf));
    }
    out
}

/// The parts of `file` that hold `token`, ignoring case.
fn holding(parts: &[(String, Vec<u8>)], token: &str) -> Vec<String> {
    let token = token.to_ascii_lowercase().into_bytes();
    parts
        .iter()
        .filter(|(_, data)| data.to_ascii_lowercase().windows(token.len()).any(|w| w == token))
        .map(|(name, _)| name.clone())
        .collect()
}

fn saved(wb: &mut Workbook, assets: &ProjectAssets, dir: &Path, name: &str) -> (Vec<(String, Vec<u8>)>, Vec<(String, Vec<u8>)>) {
    let project = dir.join(format!("{name}.cellx"));
    project::save_project_assets(wb, &project, assets).unwrap();
    let xlsx = dir.join(format!("{name}.xlsx"));
    wb.save_xlsx(&xlsx).unwrap();
    // Both open again.
    project::open_project_assets(&project).unwrap();
    Workbook::open_xlsx(&xlsx).unwrap();
    (unzipped(&std::fs::read(project).unwrap()), unzipped(&std::fs::read(xlsx).unwrap()))
}

fn count(categories: &[Category], id: &str) -> usize {
    categories.iter().find(|c| c.id == id).unwrap().count
}

/// Text that must be gone from both formats, and text only a `.cellx` has.
const BOTH: [&str; 13] = [
    "zznotetext", "zzauthor", "zzcommenttext", "zzcreator", "zzsecretsheet", "zzsecretvalue", "zzhiddenrow", "zzinvisible",
    "zzfarcell", "zzhiddenname", "zzheadertext", "zzviewname", "zzscenario",
];
const PROJECT_ONLY: [&str; 6] = ["zzdatarow", "zzdbhost", "zzdbuser", "zzdbquery", "zzpipeline", "zztarget"];

fn loaded(dir: &Path) -> (Workbook, ProjectAssets) {
    let mut wb = Workbook::new().unwrap();
    wb.model_mut().workbook.metadata.creator = "zzcreator & co".into();
    wb.set_input(0, 1, 1, "shown").unwrap();
    wb.set_memo(0, 2, 1, Some("zznotetext")).unwrap();
    wb.add_comment(0, 3, 1, "zzauthor", "zzcommenttext").unwrap();
    wb.set_input(0, 5, 1, "zzhiddenrow").unwrap();
    wb.set_hidden(0, Axis::Row, 5, 5, true).unwrap();
    wb.set_input(0, 6, 1, "zzinvisible").unwrap();
    wb.set_style(0, cell(6, 1), "num_fmt", ";;;").unwrap();
    wb.set_input(0, 900, 1, "zzfarcell").unwrap();
    wb.add_name("zzhiddenname", None, "Sheet1!$A$1").unwrap();
    wb.hidden_names.push(("zzhiddenname".into(), None));
    let mut page = crate::sheetopts::PageSetup::new(0);
    page.header[1] = "zzheadertext".into();
    wb.set_page_setup(page).unwrap();
    wb.add_custom_view("zzviewname", 0).unwrap();
    wb.scenarios.push(crate::whatif::Scenario { sheet: 0, name: "plan".into(), comment: "zzscenario".into(), cells: vec![(1, 2, "1".into())] });
    wb.add_watches(0, cell(1, 1)).unwrap();

    let secret = wb.add_sheet().unwrap();
    wb.rename_sheet(secret, "zzsecretsheet").unwrap();
    wb.set_input(secret, 1, 1, "zzsecretvalue").unwrap();
    wb.set_input(0, 7, 1, "=zzsecretsheet!A1").unwrap();
    wb.set_sheet_hidden(secret, true).unwrap();

    let csv = dir.join("t.csv");
    std::fs::write(&csv, "item,qty\nzzdatarow,1\nb,2\n").unwrap();
    wb.data().import_file(&csv, "sales").unwrap();

    let assets = ProjectAssets {
        connectors: vec![SavedConnector {
            id: "c1".into(),
            name: "db".into(),
            path: "postgres://zzdbuser@zzdbhost:5432/shop".into(),
            table_name: "sales".into(),
            locale: "ko-KR".into(),
            schema: Vec::new(),
            fingerprint: String::new(),
            sheet: None,
            header: true,
            source_type: "postgres".into(),
            query: Some("select zzdbquery".into()),
            credential_ref: None,
            refresh_minutes: None,
            incremental_key: None,
            pattern: None,
            encoding: None,
            recursive: false,
        }],
        pipelines: vec![SavedPipeline {
            id: "p1".into(),
            name: "zzpipeline".into(),
            pipeline: serde_json::from_value(serde_json::json!({"source_table": "sales", "steps": []})).unwrap(),
            last_incremental_source_rid: None,
            incremental_output_table: None,
            incremental_source_signature: None,
            power_query: None,
        }],
        ..Default::default()
    };
    wb.external_links.push(crate::ooxml::ExternalLinkPart {
        xml: br#"<?xml version="1.0"?><externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><externalBook r:id="rId1"><sheetNames><sheetName val="S"/></sheetNames></externalBook></externalLink>"#.to_vec(),
        rels: Some(br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="zztarget.xlsx" TargetMode="External"/></Relationships>"#.to_vec()),
    });
    // A formula over the data sheet and one that reads another workbook.
    wb.set_input(0, 8, 1, "=SUM(sales[qty])").unwrap();
    wb.model_mut().external_books = std::sync::Arc::new(crate::ooxml::external_books(&wb.external_links));
    wb.set_input(0, 9, 1, "=[1]S!A1").unwrap();
    wb.recalc().unwrap();
    (wb, assets)
}

#[test]
fn removed_content_is_nowhere_in_the_saved_packages() {
    let dir = project::new_work_dir().unwrap();
    let (mut wb, mut assets) = loaded(&dir);
    let before = wb.inspect(&assets).unwrap();
    for id in ["comments", "properties", "hidden_sheets", "hidden_rows_cols", "invisible_cells", "far_cells", "hidden_names", "data_sheets", "queries", "connections", "external_links", "watches_solver", "custom_views", "headers_footers"] {
        assert!(count(&before, id) > 0, "{id}");
    }
    assert_eq!(before.iter().find(|c| c.id == "hidden_sheets").unwrap().warnings[0].code, "formulas_break");

    let warned = |id: &str, code: &str| before.iter().find(|c| c.id == id).unwrap().warnings.iter().find(|w| w.code == code).map(|w| w.count);
    assert_eq!(warned("external_links", "formulas_to_values"), Some(1));
    assert_eq!(warned("data_sheets", "bridges_to_values"), Some(1));

    let (cellx, xlsx) = saved(&mut wb, &assets, &dir, "before");
    for token in BOTH {
        assert!(!holding(&cellx, token).is_empty(), "{token} in .cellx");
        assert!(!holding(&xlsx, token).is_empty(), "{token} in xlsx");
    }

    for category in &before {
        wb.remove_inspected(category.id, &mut assets).unwrap();
    }
    let after = wb.inspect(&assets).unwrap();
    for c in &after {
        assert_eq!(c.count, 0, "{}: {:?}", c.id, c.items);
    }
    let (cellx, xlsx) = saved(&mut wb, &assets, &dir, "after");
    for token in BOTH.iter().chain(PROJECT_ONLY.iter()) {
        assert_eq!(holding(&cellx, token), Vec::<String>::new(), "{token} in .cellx");
        assert_eq!(holding(&xlsx, token), Vec::<String>::new(), "{token} in xlsx");
    }
    assert_eq!(wb.input(0, 1, 1).unwrap(), "shown");
    // The rows of A5 are gone, so what was below moved up.
    assert_eq!(wb.input(0, 7, 1).unwrap(), "3");
    assert!(!wb.input(0, 8, 1).unwrap().starts_with('='), "{}", wb.input(0, 8, 1).unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn each_undoable_removal_is_one_undo_step() {
    let dir = project::new_work_dir().unwrap();
    let (mut wb, mut assets) = loaded(&dir);
    let before = wb.inspect(&assets).unwrap();
    for category in before.iter().filter(|c| c.undoable && c.count > 0) {
        wb.remove_inspected(category.id, &mut assets).unwrap();
        assert_eq!(count(&wb.inspect(&assets).unwrap(), category.id), 0, "{}", category.id);
        wb.undo().unwrap();
        assert_eq!(wb.inspect(&assets).unwrap(), before, "undo {}", category.id);
        wb.redo().unwrap();
        assert_eq!(count(&wb.inspect(&assets).unwrap(), category.id), 0, "redo {}", category.id);
        wb.undo().unwrap();
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pivot_caches_go_and_the_cells_stay() {
    let dir = project::new_work_dir().unwrap();
    let mut wb = Workbook::new().unwrap();
    for (r, (k, v)) in [("item", "qty"), ("apple", "1"), ("pear", "2")].iter().enumerate() {
        wb.set_input(0, r as i32 + 1, 1, k).unwrap();
        wb.set_input(0, r as i32 + 1, 2, v).unwrap();
    }
    let def: PivotDef = serde_json::from_value(serde_json::json!({
        "id": 0, "source": PivotSource::Range { range: "A1:B3".into() }, "rows": ["item"], "columns": null,
        "values": Vec::<PivotValue>::new(), "sheet": 0, "row": 1, "col": 4
    }))
    .unwrap();
    let pivot = wb.save_pivot(def, false).unwrap();
    wb.add_pivot_chart(pivot.id, crate::extras::ChartKind::Column).unwrap();
    let mut assets = ProjectAssets::default();
    let (_, xlsx) = saved(&mut wb, &assets, &dir, "pivot");
    assert!(xlsx.iter().any(|p| p.0.contains("pivotCache")));
    let shown = wb.input(0, 2, 4).unwrap();
    wb.remove_inspected("pivot_caches", &mut assets).unwrap();
    let (cellx, xlsx) = saved(&mut wb, &assets, &dir, "no-pivot");
    assert!(!xlsx.iter().chain(cellx.iter()).any(|p| p.0.contains("pivotCache")));
    assert_eq!(wb.input(0, 2, 4).unwrap(), shown);
    assert!(wb.charts(0).iter().all(|c| c.pivot.is_none()));
    wb.undo().unwrap();
    assert_eq!(wb.pivots().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_hidden_name_stays_hidden_through_a_save() {
    let dir = project::new_work_dir().unwrap();
    let mut wb = Workbook::new().unwrap();
    wb.add_name("secret_rate", None, "Sheet1!$A$1").unwrap();
    wb.hidden_names.push(("secret_rate".into(), None));
    let path = dir.join("names.xlsx");
    wb.save_xlsx(&path).unwrap();
    let mut again = Workbook::open_xlsx(&path).unwrap();
    assert_eq!(count(&again.inspect(&ProjectAssets::default()).unwrap(), "hidden_names"), 1);
    let _ = std::fs::remove_dir_all(dir);
}
