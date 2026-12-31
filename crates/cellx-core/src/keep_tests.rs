//! What is kept of a file follows what the user does before saving it.

use std::io::Read;

use crate::sheetopts::ProtectOptions;
use crate::workbook::Workbook;

const SHEET: &[u8] = include_bytes!("../tests/fixtures/roundtrip/hand_sheet.xlsx");
const PARTS: &[u8] = include_bytes!("../tests/fixtures/roundtrip/hand_parts.xlsx");
const CHARTS: &[u8] = include_bytes!("../tests/fixtures/roundtrip/xw_chartsheet_first.xlsx");
const OBJECTS: &[u8] = include_bytes!("../tests/fixtures/roundtrip/xw_objects.xlsx");

fn open(bytes: &[u8]) -> Workbook {
    Workbook::from_xlsx_package(bytes, "Book1").unwrap()
}

fn part(xlsx: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(xlsx)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

fn sheet(wb: &Workbook, n: usize) -> String {
    part(&wb.xlsx_bytes().unwrap(), &format!("xl/worksheets/sheet{n}.xml"))
}

#[test]
fn kept_cells_follow_inserted_and_deleted_rows_and_undo() {
    let mut wb = open(SHEET);
    wb.unprotect_sheet(0, None).unwrap_err();
    wb.protections.clear();
    let before = sheet(&wb, 1);
    assert!(before.contains(r#"<cellWatch r="F13"/>"#) && before.contains(">C1:C2</xm:sqref>"), "{before}");
    wb.insert_rows(0, 1, 2).unwrap();
    let moved = sheet(&wb, 1);
    assert!(moved.contains(r#"<cellWatch r="F15"/>"#) && moved.contains(">C3:C4</xm:sqref>"), "{moved}");
    assert!(moved.contains(r#"sqref="B4:C5" name="범위1""#) || moved.contains(r#"sqref="B4:C5""#));
    assert!(moved.contains(r#"<row r="8" collapsed="1""#));
    // A list with nothing left in it goes.
    wb.delete_rows(0, 15, 1).unwrap();
    assert!(!sheet(&wb, 1).contains("cellWatch"));
    wb.undo().unwrap();
    wb.undo().unwrap();
    // Everything but the cells: one of them is a random number.
    let around = |xml: &str| format!("{}{}", &xml[..xml.find("<sheetData>").unwrap()], &xml[xml.find("</sheetData>").unwrap()..]);
    let again = sheet(&wb, 1);
    assert_eq!(around(&again), around(&before));
    assert!(again.contains(r#"<row r="6" collapsed="1""#));
}

#[test]
fn kept_pieces_go_with_their_sheet() {
    let mut wb = open(SHEET);
    wb.move_sheet(0, 1).unwrap();
    assert!(!sheet(&wb, 1).contains("sheetNote") && sheet(&wb, 2).contains("sheetNote"));
    // The file opened on `Two`, which is the first sheet now.
    let book = part(&wb.xlsx_bytes().unwrap(), "xl/workbook.xml");
    assert!(book.contains(r#"activeTab="0""#) && book.contains(r#"fullPrecision="0""#), "{book}");
    wb.delete_sheet(1).unwrap();
    assert!(!sheet(&wb, 1).contains("sheetNote"));
    wb.undo().unwrap();
    assert!(sheet(&wb, 2).contains("sheetNote"));
}

#[test]
fn chart_sheets_stay_and_their_charts_follow_the_data() {
    let mut wb = open(CHARTS);
    wb.rename_sheet(0, "새 자료").unwrap();
    wb.insert_rows(0, 1, 1).unwrap();
    let saved = wb.xlsx_bytes().unwrap();
    let book = part(&saved, "xl/workbook.xml");
    let at = |name: &str| book.find(&format!("name=\"{name}\"")).unwrap_or_else(|| panic!("{name}: {book}"));
    assert!(at("차트 1") < at("새 자료") && at("새 자료") < at("차트 2") && at("차트 2") < at("Next"));
    // `Next!Local` counts all four sheets.
    assert!(book.contains(r#"<definedName name="Local" localSheetId="3""#), "{book}");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().to_string()).filter(|n| n.starts_with("xl/charts/chart")).collect();
    let pies = names.iter().map(|n| { let mut t = String::new(); zip.by_name(n).unwrap().read_to_string(&mut t).unwrap(); t }).filter(|t| t.contains("pieChart")).collect::<Vec<_>>();
    assert_eq!(pies.len(), 2);
    assert!(pies.iter().all(|p| p.contains("'새 자료'!$B$3:$B$4") || p.contains("새 자료!$B$3:$B$4")), "{}", pies[0]);
}

#[test]
fn a_changed_view_is_not_undone_by_the_kept_one() {
    let mut wb = open(SHEET);
    let topmost = sheet(&wb, 1);
    assert!(topmost.contains(r#"topLeftCell="D8""#) && topmost.contains(r#"zoomScale="130""#));
    wb.protections.clear();
    wb.set_frozen(0, 1, 0).unwrap();
    let now = sheet(&wb, 1);
    assert!(!now.contains(r#"topLeftCell="D8""#) && now.contains(r#"ySplit="1""#) && now.contains(r#"zoomScale="130""#), "{now}");
}

#[test]
fn a_new_password_hash_guards_the_sheet_and_goes_back() {
    let mut wb = open(SHEET);
    assert!(wb.protection(0).has_password);
    assert!(wb.unprotect_sheet(0, None).is_err() && wb.unprotect_sheet(0, Some("틀림")).is_err());
    assert!(sheet(&wb, 1).contains(r#"algorithmName="SHA-512""#));
    // With a password that is known.
    let salt = [7u8; 16];
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let other = [("algorithmName", "SHA-512".to_string()), ("hashValue", crate::book::agile_hash("비밀", &salt, 1000)), ("saltValue", b64.encode(salt)), ("spinCount", "1000".into())];
    wb.protections[0].other = other.map(|(n, v)| (n.to_string(), v)).to_vec();
    assert!(wb.unprotect_sheet(0, Some("비밀번호")).is_err());
    wb.unprotect_sheet(0, Some("비밀")).unwrap();
    // Protecting it anew does not bring the old hash back.
    wb.protect_sheet(0, None, ProtectOptions::default()).unwrap();
    assert!(!sheet(&wb, 1).contains("hashValue=") || sheet(&wb, 1).matches("hashValue=").count() == 1);
    assert!(!wb.protection(0).has_password);
}

#[test]
fn what_saving_loses_is_named() {
    assert_eq!(open(PARTS).lost_on_save(), ["controls", "object_details", "ole", "shapes"]);
    assert_eq!(open(include_bytes!("../tests/fixtures/roundtrip/hand_macro.xlsm")).lost_on_save(), ["macros"]);
    assert_eq!(open(SHEET).lost_on_save(), ["filters"]);
    assert_eq!(open(OBJECTS).lost_on_save(), ["controls", "object_details"]);
    let wb = open(PARTS);
    let mut again = open(&wb.xlsx_bytes().unwrap());
    assert!(again.lost_on_save().is_empty(), "{:?}", again.lost_on_save());
    again.saved_without_the_rest();
}

#[test]
fn the_document_inspector_finds_and_removes_kept_properties() {
    let mut wb = open(include_bytes!("../tests/fixtures/roundtrip/xw_sheets.xlsx"));
    let found = |wb: &mut Workbook| serde_json::to_string(&wb.inspect(&Default::default()).unwrap()).unwrap();
    assert!(found(&mut wb).contains("회사") && found(&mut wb).contains("홍길동"));
    wb.remove_inspected("properties", &mut Default::default()).unwrap();
    assert!(!found(&mut wb).contains("홍길동"));
    let saved = wb.xlsx_bytes().unwrap();
    assert!(!part(&saved, "docProps/app.xml").contains("회사") && !part(&saved, "docProps/core.xml").contains("주제"));
    assert!(!part(&saved, "_rels/.rels").contains("custom-properties"));
}
