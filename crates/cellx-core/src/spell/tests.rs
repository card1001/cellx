use std::collections::HashSet;

use super::*;
use crate::workbook::{CellRange, Workbook};

fn english() -> Speller {
    let aff = include_bytes!("../../../../apps/desktop/src-tauri/dictionaries/en_US/en_US.aff");
    let dic = include_bytes!("../../../../apps/desktop/src-tauri/dictionaries/en_US/en_US.dic");
    let mut s = Speller::default();
    assert_eq!(s.add_dictionary(Dictionary::parse(aff, dic).unwrap()), Script::Latin);
    s
}

/// A small dictionary shaped like the Korean one: jamo with conversion both
/// ways, numbered flags with aliases, two suffixes and a compound rule.
fn korean() -> Dictionary {
    let aff = "SET UTF-8\nFLAG num\nFORBIDDENWORD 15\nAF 4\nAF 530\nAF 68\nAF 12\nAF 13\n\
        ICONV 3\nICONV 책 \u{110e}\u{1162}\u{11a8}\nICONV 이 \u{110b}\u{1175}\nICONV 도 \u{1103}\u{1169}\n\
        OCONV 3\nOCONV \u{110e}\u{1162}\u{11a8} 책\nOCONV \u{110b}\u{1175} 이\nOCONV \u{1103}\u{1169} 도\n\
        SFX 530 Y 1\nSFX 530 0 \u{110b}\u{1175}/2 [\u{11a8}\u{11ab}]\n\
        SFX 68 Y 1\nSFX 68 0 \u{1103}\u{1169} .\n\
        COMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE (12)*(13)\nTRY \u{110b}\n";
    let dic = "4\n\u{110e}\u{1162}\u{11a8}/1\n1/3\n2/3\n원/4\n";
    Dictionary::parse(aff.as_bytes(), dic.as_bytes()).unwrap()
}

#[test]
fn english_words_affixes_and_case() {
    let s = english();
    let ok = |w: &str| s.check(w, Script::Latin).unwrap();
    for w in ["hello", "Hello", "HELLO", "walked", "unhappiness", "reworked", "cities", "Paris", "PARIS", "don't", "don’t", "1st", "22nd"] {
        assert!(ok(w), "{w}");
    }
    for w in ["helo", "paris", "citys", "2st", "hELLO", "wrold"] {
        assert!(!ok(w), "{w}");
    }
}

#[test]
fn english_suggestions_keep_the_case() {
    let s = english();
    assert!(s.suggest("recieve", Script::Latin).contains(&"receive".to_string()));
    assert!(s.suggest("Teh", Script::Latin).contains(&"The".to_string()));
    assert!(s.suggest("WROLD", Script::Latin).contains(&"WORLD".to_string()));
    assert_eq!(s.suggest("paris", Script::Latin).first().map(String::as_str), Some("Paris"));
    assert!(s.suggest("alot", Script::Latin).contains(&"a lot".to_string()));
}

#[test]
fn korean_style_dictionary() {
    let mut s = Speller::default();
    assert_eq!(s.add_dictionary(korean()), Script::Hangul);
    let ok = |w: &str| s.check(w, Script::Hangul).unwrap();
    assert!(ok("책"));
    assert!(ok("책이"));
    assert!(ok("책이도"), "two suffixes");
    assert!(!ok("책도"));
    assert!(!ok("이"));
    assert!(ok("12원"), "compound rule");
    assert!(s.suggest("책\u{1175}", Script::Hangul).contains(&"책이".to_string()));
}

#[test]
fn words_by_script_without_addresses_numbers_and_capitals() {
    let got = |text: &str, o: SpellOptions| words(text, &o).iter().map(|t| t.word.to_string()).collect::<Vec<_>>();
    let o = SpellOptions::default();
    assert_eq!(got("Excel에서 3개의 사과, 'quoted' A4 NASA 123", o), ["Excel", "사과", "quoted"]);
    assert_eq!(got("see https://example.com/a?b=teh or a.b@mail.co.kr, www.x.org C:\\temp\\x.xlsx U.S.A. e.g.", o), ["see", "or"]);
    let all = SpellOptions { skip_uppercase: false, skip_with_digits: false };
    assert_eq!(got("A4 NASA 123 2nd", all), ["A4", "NASA", "2nd"]);
    let t = words("한글ABCd 'ab", &o);
    assert_eq!((t[0].word, t[1].word, t[2].start), ("한글", "ABCd", "한글ABCd '".len()));
}

#[test]
fn user_words_are_accepted_in_capitals() {
    let mut s = english();
    s.user_words.insert("cellx".into());
    assert_eq!(s.check("Cellx", Script::Latin), Some(true));
    assert_eq!(s.check("celx", Script::Latin), Some(false));
    assert_eq!(s.check("사과", Script::Hangul), None);
}

fn book(cells: &[(i32, i32, &str)]) -> Workbook {
    let mut wb = Workbook::new().unwrap();
    for (r, c, v) in cells {
        wb.set_input(0, *r, *c, v).unwrap();
    }
    wb
}

fn next(s: &mut SpellSession, wb: &Workbook, sp: &Speller) -> SpellStep {
    s.next(wb, sp, &HashSet::new(), 1000).unwrap()
}

fn found(step: SpellStep) -> (i32, i32, String) {
    match step {
        SpellStep::Word { row, col, word, .. } => (row, col, word),
        other => panic!("{other:?}"),
    }
}

#[test]
fn from_the_active_cell_then_wraps_and_skips_formulas() {
    let wb = book(&[(1, 1, "wrold"), (2, 1, "=\"helo\""), (3, 1, "한글 good"), (3, 2, "helo")]);
    let sp = english();
    let mut s = SpellSession::new(&wb, 0, SpellScope::Sheet { row: 2, col: 1 }, SpellOptions::default()).unwrap();
    assert_eq!(found(next(&mut s, &wb, &sp)), (3, 2, "helo".into()));
    s.ignore();
    assert_eq!(next(&mut s, &wb, &sp), SpellStep::Wrap);
    s.wrap();
    assert_eq!(found(next(&mut s, &wb, &sp)), (1, 1, "wrold".into()));
    s.ignore();
    assert_eq!(next(&mut s, &wb, &sp), SpellStep::Done { protected: 0, unchecked: vec![Script::Hangul] });
}

#[test]
fn chunks_report_progress() {
    let wb = book(&[(1, 1, "good"), (2, 1, "good"), (3, 1, "helo")]);
    let sp = english();
    let mut s = SpellSession::new(&wb, 0, SpellScope::Sheet { row: 1, col: 1 }, SpellOptions::default()).unwrap();
    assert_eq!(s.next(&wb, &sp, &HashSet::new(), 2).unwrap(), SpellStep::Working { done: 2, total: 3 });
    assert_eq!(found(s.next(&wb, &sp, &HashSet::new(), 2).unwrap()), (3, 1, "helo".into()));
}

#[test]
fn change_and_change_all_are_single_undo_steps() {
    let mut wb = book(&[(1, 1, "helo helo"), (2, 1, "say helo"), (3, 1, "helo")]);
    let sp = english();
    let range = CellRange { r0: 1, c0: 1, r1: 2, c1: 1 };
    let mut s = SpellSession::new(&wb, 0, SpellScope::Ranges(vec![range]), SpellOptions::default()).unwrap();
    found(next(&mut s, &wb, &sp));
    s.change(&mut wb, "hello").unwrap();
    assert_eq!(wb.input(0, 1, 1).unwrap(), "hello helo");
    wb.undo().unwrap();
    assert_eq!(wb.input(0, 1, 1).unwrap(), "helo helo");

    let mut s = SpellSession::new(&wb, 0, SpellScope::Ranges(vec![range]), SpellOptions::default()).unwrap();
    found(next(&mut s, &wb, &sp));
    assert_eq!(s.change_all(&mut wb, "hello").unwrap().0, 2);
    assert_eq!(wb.input(0, 2, 1).unwrap(), "say hello");
    assert_eq!(wb.input(0, 3, 1).unwrap(), "helo", "outside the selection");
    assert!(matches!(next(&mut s, &wb, &sp), SpellStep::Done { .. }));
    wb.undo().unwrap();
    assert_eq!(wb.input(0, 2, 1).unwrap(), "say helo");
}

#[test]
fn a_changed_entry_stays_text() {
    let mut wb = book(&[(1, 1, "ture")]);
    let sp = english();
    let mut s = SpellSession::new(&wb, 0, SpellScope::Sheet { row: 1, col: 1 }, SpellOptions::default()).unwrap();
    found(next(&mut s, &wb, &sp));
    s.change(&mut wb, "true").unwrap();
    assert_eq!(wb.value(0, 1, 1).unwrap(), crate::value::Scalar::Text("true".into()));
}

#[test]
fn protected_cells_are_skipped_and_counted() {
    let mut wb = book(&[(1, 1, "helo"), (2, 1, "wrold")]);
    wb.protect_sheet(0, None, Default::default()).unwrap();
    let sp = english();
    let mut s = SpellSession::new(&wb, 0, SpellScope::Sheet { row: 1, col: 1 }, SpellOptions::default()).unwrap();
    assert_eq!(next(&mut s, &wb, &sp), SpellStep::Done { protected: 2, unchecked: vec![] });
}

#[test]
fn corrections_keep_the_fonts_of_the_other_letters() {
    use crate::rich_text::TextRun;
    use ironcalc_base::types::DxfFont;
    let bold = Some(DxfFont { b: Some(true), ..Default::default() });
    let run = |text: &str, font: &Option<DxfFont>| TextRun { text: text.into(), font: font.clone() };
    let mut wb = book(&[(1, 1, "say helo helo")]);
    wb.set_rich_text(0, 1, 1, vec![run("say ", &None), run("he", &bold), run("lo helo", &None)]).unwrap();
    let sp = english();
    let mut s = SpellSession::new(&wb, 0, SpellScope::Sheet { row: 1, col: 1 }, SpellOptions::default()).unwrap();
    next(&mut s, &wb, &sp);
    s.change_all(&mut wb, "hello").unwrap();
    let got = wb.model().rich_text(0, 1, 1).unwrap();
    assert_eq!(got, [run("say ", &None), run("hello", &bold), run(" hello", &None)]);
}
