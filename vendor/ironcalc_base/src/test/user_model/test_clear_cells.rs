#![allow(clippy::unwrap_used)]

use crate::{expressions::types::Area, test::user_model::util::new_empty_user_model};

#[test]
fn basic() {
    let mut model = new_empty_user_model();
    model.set_user_input(0, 1, 1, "100$").unwrap();
    model
        .range_clear_contents(&Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 1,
            height: 1,
        })
        .unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
    model.undo().unwrap();
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 1),
        Ok("100$".to_string())
    );
    model.redo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));

    model.set_user_input(0, 1, 1, "300").unwrap();
    // clear contents keeps the formatting
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 1),
        Ok("300$".to_string())
    );

    model
        .range_clear_all(&Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 1,
            height: 1,
        })
        .unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
    model.undo().unwrap();
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 1),
        Ok("300$".to_string())
    );
    model.redo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
    model.set_user_input(0, 1, 1, "400").unwrap();
    // clear contents keeps the formatting
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 1),
        Ok("400".to_string())
    );
}

#[test]
fn clear_empty_cell() {
    let mut model = new_empty_user_model();
    model
        .range_clear_contents(&Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 1,
            height: 1,
        })
        .unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
    model.undo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
}

#[test]
fn clear_all_empty_cell() {
    let mut model = new_empty_user_model();
    model
        .range_clear_all(&Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 1,
            height: 1,
        })
        .unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
    model.undo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
}

#[test]
fn issue_454() {
    let mut model = new_empty_user_model();
    model
        .set_user_input(
            0,
            1,
            1,
            "Le presbytère n'a rien perdu de son charme, ni le jardin de son éclat.",
        )
        .unwrap();
    model.set_user_input(0, 1, 2, "=ISTEXT(A1)").unwrap();
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 2),
        Ok("TRUE".to_string())
    );
    model
        .range_clear_contents(&Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 1,
            height: 1,
        })
        .unwrap();
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 2),
        Ok("FALSE".to_string())
    );
    model.undo().unwrap();
}

#[test]
fn issue_454b() {
    let mut model = new_empty_user_model();
    model
        .set_user_input(
            0,
            1,
            1,
            "Le presbytère n'a rien perdu de son charme, ni le jardin de son éclat.",
        )
        .unwrap();
    model.set_user_input(0, 1, 2, "=ISTEXT(A1)").unwrap();
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 2),
        Ok("TRUE".to_string())
    );
    model
        .range_clear_all(&Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 1,
            height: 1,
        })
        .unwrap();
    assert_eq!(
        model.get_formatted_cell_value(0, 1, 2),
        Ok("FALSE".to_string())
    );
    model.undo().unwrap();
}

// Whole columns, rows and the whole sheet visit only the cells that exist (a
// clear of the whole sheet would otherwise go through 17 billion cells).
fn whole(row: i32, column: i32, width: i32, height: i32) -> Area {
    Area {
        sheet: 0,
        row,
        column,
        width,
        height,
    }
}

#[test]
fn clear_contents_whole_column() {
    use crate::constants::LAST_ROW;
    let mut model = new_empty_user_model();
    model.set_user_input(0, 1, 1, "1").unwrap();
    model.set_user_input(0, 700000, 1, "x").unwrap();
    model.set_user_input(0, 3, 2, "5").unwrap();
    model.set_user_input(0, 1, 3, "=COUNTA(A:A)").unwrap();
    model.range_clear_contents(&whole(1, 1, 1, LAST_ROW)).unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 700000, 1), Ok("".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 3, 2), Ok("5".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 1, 3), Ok("0".to_string()));
    model.undo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("1".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 700000, 1), Ok("x".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 1, 3), Ok("2".to_string()));
    model.redo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 700000, 1), Ok("".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 1, 3), Ok("0".to_string()));
}

#[test]
fn clear_contents_whole_rows_and_sheet() {
    use crate::constants::{LAST_COLUMN, LAST_ROW};
    let mut model = new_empty_user_model();
    model.set_user_input(0, 3, 3, "a").unwrap();
    model.set_user_input(0, 3, 16000, "b").unwrap();
    model.set_user_input(0, 4, 1, "c").unwrap();
    model.range_clear_contents(&whole(3, 1, LAST_COLUMN, 1)).unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 3, 3), Ok("".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 3, 16000), Ok("".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 4, 1), Ok("c".to_string()));
    model.undo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 3, 16000), Ok("b".to_string()));

    model.range_clear_contents(&whole(1, 1, LAST_COLUMN, LAST_ROW)).unwrap();
    for (r, c) in [(3, 3), (3, 16000), (4, 1)] {
        assert_eq!(model.get_formatted_cell_value(0, r, c), Ok("".to_string()));
    }
    model.undo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 3, 3), Ok("a".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 4, 1), Ok("c".to_string()));
    // An empty sheet clears too
    model.new_sheet().unwrap();
    model.range_clear_contents(&Area { sheet: 1, ..whole(1, 1, LAST_COLUMN, LAST_ROW) }).unwrap();
    model.undo().unwrap();
}

#[test]
fn clear_whole_column_keeps_partial_spill_check() {
    use crate::constants::LAST_ROW;
    let mut model = new_empty_user_model();
    model.set_user_input(0, 1, 1, "=SEQUENCE(3)").unwrap();
    // Part of the spill of A1 (A2:A3) without its anchor: the whole rest of the
    // column behaves like the two cells
    let small = model.range_clear_contents(&whole(2, 1, 1, 2)).is_ok();
    if small {
        model.undo().unwrap();
    }
    let large = model.range_clear_contents(&whole(2, 1, 1, LAST_ROW - 1)).is_ok();
    assert_eq!(small, large);
    if large {
        model.undo().unwrap();
    }
    assert_eq!(model.get_formatted_cell_value(0, 3, 1), Ok("3".to_string()));
    // The whole column takes the anchor with it
    model.range_clear_contents(&whole(1, 1, 1, LAST_ROW)).unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 3, 1), Ok("".to_string()));
    model.undo().unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 3, 1), Ok("3".to_string()));
}

#[test]
fn clear_all_whole_column_removes_column_style() {
    use crate::constants::LAST_ROW;
    let mut model = new_empty_user_model();
    let column_a = whole(1, 1, 1, LAST_ROW);
    model.update_range_style(&column_a, "font.b", "true").unwrap();
    model.set_user_input(0, 5, 1, "x").unwrap();
    model.set_user_input(0, 5, 2, "y").unwrap();
    assert!(model.get_cell_style(0, 100, 1).unwrap().font.b);
    model.range_clear_all(&column_a).unwrap();
    assert!(!model.get_cell_style(0, 100, 1).unwrap().font.b);
    assert!(!model.get_cell_style(0, 5, 1).unwrap().font.b);
    assert_eq!(model.get_formatted_cell_value(0, 5, 1), Ok("".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 5, 2), Ok("y".to_string()));
    model.undo().unwrap();
    assert!(model.get_cell_style(0, 100, 1).unwrap().font.b);
    assert!(model.get_cell_style(0, 5, 1).unwrap().font.b);
    assert_eq!(model.get_formatted_cell_value(0, 5, 1), Ok("x".to_string()));
    model.redo().unwrap();
    assert!(!model.get_cell_style(0, 100, 1).unwrap().font.b);
    assert_eq!(model.get_formatted_cell_value(0, 5, 1), Ok("".to_string()));
}

#[test]
fn clear_all_whole_sheet_removes_row_style() {
    use crate::constants::{LAST_COLUMN, LAST_ROW};
    let mut model = new_empty_user_model();
    let row_4 = whole(4, 1, LAST_COLUMN, 1);
    model.update_range_style(&row_4, "font.i", "true").unwrap();
    model.set_user_input(0, 4, 2, "x").unwrap();
    model.set_user_input(0, 9, 9, "z").unwrap();
    assert!(model.get_cell_style(0, 4, 10).unwrap().font.i);
    model.range_clear_all(&whole(1, 1, LAST_COLUMN, LAST_ROW)).unwrap();
    assert!(!model.get_cell_style(0, 4, 10).unwrap().font.i);
    assert!(!model.get_cell_style(0, 4, 2).unwrap().font.i);
    assert_eq!(model.get_formatted_cell_value(0, 9, 9), Ok("".to_string()));
    model.undo().unwrap();
    assert!(model.get_cell_style(0, 4, 10).unwrap().font.i);
    assert!(model.get_cell_style(0, 4, 2).unwrap().font.i);
    assert_eq!(model.get_formatted_cell_value(0, 4, 2), Ok("x".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 9, 9), Ok("z".to_string()));
}
