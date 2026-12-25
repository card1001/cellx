#![allow(clippy::unwrap_used)]

use crate::expressions::types::Area;
use crate::test::util::new_empty_model;
use crate::UserModel;

#[test]
fn parts_are_those_of_the_whole_style() {
    let mut model = new_empty_model();
    let mut style = model.get_style_for_cell(0, 2, 2).unwrap();
    style.num_fmt = "0.000%".into();
    style.font.sz = 10.5;
    model.set_cell_style(0, 2, 2, &style).unwrap();
    for (row, column) in [(1, 1), (2, 2)] {
        let whole = model.get_style_for_cell(0, row, column).unwrap();
        assert_eq!(model.num_fmt_of_cell(0, row, column).unwrap(), whole.num_fmt);
        assert_eq!(model.font_of_cell(0, row, column).unwrap(), &whole.font);
        assert_eq!(model.border_of_cell(0, row, column).unwrap(), &whole.border);
    }
}

#[test]
fn a_style_is_found_again() {
    let mut model = new_empty_model();
    let mut style = model.get_style_for_cell(0, 1, 1).unwrap();
    style.font.b = true;
    style.quote_prefix = true;
    model.set_cell_style(0, 1, 1, &style).unwrap();
    let count = model.workbook.styles.cell_xfs.len();
    model.set_cell_style(0, 5, 5, &style).unwrap();
    assert_eq!(model.workbook.styles.cell_xfs.len(), count);
    style.quote_prefix = false;
    model.set_cell_style(0, 5, 5, &style).unwrap();
    assert_eq!(model.workbook.styles.cell_xfs.len(), count + 1);
}

#[test]
fn a_range_of_mixed_styles_changes_and_comes_back() {
    let mut model = UserModel::from_model(new_empty_model());
    let area = |row, column, width, height| Area { sheet: 0, row, column, width, height };
    model.set_user_input(0, 1, 1, "1").unwrap();
    model.update_range_style(&area(2, 1, 1, 2), "font.i", "true").unwrap();
    let all = area(1, 1, 2, 4);
    let read = |m: &UserModel| -> Vec<_> {
        (1..=4)
            .flat_map(|r| (1..=2).map(move |c| (r, c)))
            .map(|(r, c)| m.get_cell_style(0, r, c).unwrap())
            .collect()
    };
    let before = read(&model);
    model.update_range_style(&all, "font.b", "true").unwrap();
    let after = read(&model);
    for (b, a) in before.iter().zip(&after) {
        assert!(a.font.b);
        assert_eq!(a.font.i, b.font.i);
    }
    model.undo().unwrap();
    assert_eq!(read(&model), before);
    model.redo().unwrap();
    assert_eq!(read(&model), after);
}
