//! An xlsx with only some of the sheets (a report's workbook output). The
//! workbook itself is not touched: a copy read back from its own xlsx bytes has
//! the other sheets deleted. Formulas that depended on a deleted sheet become
//! the values they had; charts, pivots, sparklines, names, validations and
//! conditional formats that refer to one are left out.

use std::collections::BTreeSet;

use ironcalc_base::expressions::types::Area;
use ironcalc_base::types::{Cell, CellType, SheetState};

use crate::data::DataStore;
use crate::error::{CellxError, Result};
use crate::extras::PivotSource;
use crate::workbook::{model_from_xlsx_bytes, Workbook};

#[derive(Clone, PartialEq)]
enum Value {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(String),
}

/// A formula (or the whole spill of an array formula) with its values.
struct Formula {
    sheet: String,
    row: i32,
    col: i32,
    width: i32,
    height: i32,
    text: String,
    values: Vec<Value>,
}

/// Whether `formula` has a reference to the sheet `name` of this workbook.
fn refers_to(formula: &str, name: &str) -> bool {
    let text = formula.to_lowercase();
    let name = name.to_lowercase();
    let quoted = format!("'{}'!", name.replace('\'', "''"));
    // `Sheet1:Sheet3!A1` also refers to its first sheet.
    [quoted, format!("{name}!"), format!("{name}:")]
        .iter()
        .any(|pattern| {
            text.match_indices(pattern.as_str()).any(|(at, _)| {
                let before = text[..at].chars().next_back();
                pattern.starts_with('\'')
                    || !before.is_some_and(|c| {
                        c.is_alphanumeric() || matches!(c, '_' | '.' | '\'' | ']' | '$')
                    })
            })
        })
}

fn value(wb: &Workbook, sheet: u32, row: i32, col: i32) -> Result<Value> {
    use ironcalc_base::cell::CellValue;
    let model = wb.model();
    let error = matches!(model.get_cell_type(sheet, row, col)?, CellType::ErrorValue);
    Ok(match model.get_cell_value_by_index(sheet, row, col)? {
        CellValue::None => Value::Empty,
        CellValue::Number(n) => Value::Number(n),
        CellValue::Boolean(b) => Value::Bool(b),
        CellValue::String(s) if error => Value::Error(s),
        CellValue::String(s) => Value::Text(s),
    })
}

fn current(wb: &Workbook, sheet: u32, f: &Formula) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for r in f.row..f.row + f.height {
        for c in f.col..f.col + f.width {
            out.push(value(wb, sheet, r, c)?);
        }
    }
    Ok(out)
}

fn formulas(wb: &Workbook, keep: &BTreeSet<String>) -> Result<Vec<Formula>> {
    let mut out = Vec::new();
    for (sheet, ws) in wb.model().workbook.worksheets.iter().enumerate() {
        let sheet = sheet as u32;
        if !keep.contains(&ws.name) {
            continue;
        }
        for (row, col, cell) in ws.sheet_data.cells() {
            let Some(text) = wb.model().get_cell_formula(sheet, row, col)? else {
                continue;
            };
            let (width, height) = match &*cell {
                Cell::ArrayFormula { r, .. } => (r.0.max(1), r.1.max(1)),
                _ => (1, 1),
            };
            let mut f = Formula {
                sheet: ws.name.clone(),
                row,
                col,
                width,
                height,
                text,
                values: Vec::new(),
            };
            f.values = current(wb, sheet, &f)?;
            out.push(f);
        }
    }
    Ok(out)
}

fn freeze(wb: &mut Workbook, f: &Formula) -> Result<()> {
    let Some(sheet) = wb.sheet_names().iter().position(|s| *s == f.sheet) else {
        return Ok(());
    };
    let sheet = sheet as u32;
    let model = wb.model_mut();
    model.range_clear_contents(&Area {
        sheet,
        row: f.row,
        column: f.col,
        width: f.width,
        height: f.height,
    })?;
    let mut values = f.values.iter();
    for r in f.row..f.row + f.height {
        for c in f.col..f.col + f.width {
            match values.next() {
                Some(Value::Number(n)) => model.update_cell_with_number(sheet, r, c, *n)?,
                Some(Value::Bool(b)) => model.update_cell_with_bool(sheet, r, c, *b)?,
                Some(Value::Text(s)) => model.update_cell_with_text(sheet, r, c, s)?,
                Some(Value::Error(e)) => model.set_user_input(sheet, r, c, e.clone())?,
                Some(Value::Empty) | None => {}
            }
        }
    }
    Ok(())
}

impl Workbook {
    /// The workbook as xlsx bytes with only the sheets in `names` (matched
    /// without regard to case), in the workbook's order.
    pub fn xlsx_bytes_of_sheets(&self, names: &[String]) -> Result<Vec<u8>> {
        let all = self.sheet_names();
        let mut keep = BTreeSet::new();
        for name in names {
            let found = all
                .iter()
                .find(|s| *s == name)
                .or_else(|| all.iter().find(|s| s.to_lowercase() == name.to_lowercase()));
            keep.insert(
                found
                    .ok_or_else(|| CellxError::Calc(format!("시트가 없습니다: {name}")))?
                    .clone(),
            );
        }
        if keep.is_empty() {
            return Err(CellxError::Calc(
                "내보낼 시트를 하나 이상 골라야 합니다".into(),
            ));
        }
        if keep.len() == all.len() {
            return self.xlsx_bytes();
        }
        let gone: Vec<String> = all.iter().filter(|s| !keep.contains(*s)).cloned().collect();
        let refers = |text: &str| gone.iter().any(|name| refers_to(text, name));

        let bytes = self.xlsx_bytes()?;
        let mut copy = Workbook::from_model(
            model_from_xlsx_bytes(&bytes, "report")?,
            DataStore::open_in_memory()?,
            None,
        )?;
        copy.import_extras(&bytes);
        copy.book_protection = None;
        let before = formulas(&copy, &keep)?;

        // What refers to a sheet that is going away.
        copy.charts.retain(|c| !refers(&c.range));
        copy.pivots
            .retain(|p| !matches!(&p.source, PivotSource::Range { range } if refers(range)));
        copy.validations
            .retain(|v| !refers(&v.formula1) && !refers(&v.formula2));
        for group in &mut copy.sparklines {
            group.items.retain(|s| !refers(&s.range));
        }
        copy.sparklines.retain(|g| !g.items.is_empty());
        {
            let book = &mut copy.model_mut().workbook;
            let gone_ids: Vec<u32> = book
                .worksheets
                .iter()
                .filter(|w| gone.contains(&w.name))
                .map(|w| w.sheet_id)
                .collect();
            book.defined_names.retain(|n| {
                !n.sheet_id.is_some_and(|id| gone_ids.contains(&id)) && !refers(&n.formula)
            });
            for ws in &mut book.worksheets {
                ws.conditional_formatting
                    .retain(|f| !refers(&format!("{f:?}")));
            }
        }
        for index in (0..all.len()).rev() {
            if !keep.contains(&all[index]) {
                copy.delete_sheet(index as u32)?;
            }
        }

        // First the formulas that name a deleted sheet, so that formulas built
        // on them stay formulas; then whatever else changed value (through a
        // name, a table or INDIRECT).
        for by_text in [true, false] {
            copy.recalc()?;
            let mut changed = Vec::new();
            for f in &before {
                let Some(sheet) = copy.sheet_names().iter().position(|s| *s == f.sheet) else {
                    continue;
                };
                let broken = if by_text {
                    refers(&f.text)
                } else {
                    current(&copy, sheet as u32, f)? != f.values
                };
                if broken {
                    changed.push(f);
                }
            }
            for f in changed {
                freeze(&mut copy, f)?;
            }
        }
        copy.recalc()?;

        // Excel needs one visible sheet, and opens on the selected one.
        let states: Vec<bool> = copy
            .model()
            .workbook
            .worksheets
            .iter()
            .map(|w| w.state == SheetState::Visible)
            .collect();
        let first = states.iter().position(|v| *v).unwrap_or(0);
        if !states.iter().any(|v| *v) {
            copy.um.unhide_sheet(0)?;
        }
        copy.um.set_selected_sheet(first as u32)?;
        copy.book_protection = self.book_protection.clone();
        copy.xlsx_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_references() {
        assert!(refers_to("=Data!A1", "data"));
        assert!(refers_to("=SUM('월 자료'!A1:A3)", "월 자료"));
        assert!(refers_to("=SUM(Data:Last!A1)", "Data"));
        assert!(!refers_to("=MyData!A1+Data2!A1", "Data"));
        assert!(!refers_to("=SUM(A1:A3)", "A"));
    }

    #[test]
    fn only_the_chosen_sheets_with_values_for_broken_references() {
        let mut wb = Workbook::new().unwrap();
        let first = wb.sheet_names()[0].clone();
        wb.add_sheet().unwrap();
        wb.rename_sheet(1, "자료").unwrap();
        wb.set_input(1, 1, 1, "10").unwrap();
        wb.set_input(1, 2, 1, "글").unwrap();
        wb.set_input(0, 1, 1, "=자료!A1").unwrap();
        wb.set_input(0, 2, 1, "=A1*2").unwrap();
        wb.set_input(0, 3, 1, "=자료!A2").unwrap();
        wb.set_input(0, 4, 1, "=INDIRECT(\"자료!A1\")+1").unwrap();
        wb.set_input(0, 5, 1, "=SEQUENCE(2)*자료!A1").unwrap();

        let bytes = wb
            .xlsx_bytes_of_sheets(std::slice::from_ref(&first))
            .unwrap();
        let model = model_from_xlsx_bytes(&bytes, "o").unwrap();
        let mut out =
            Workbook::from_model(model, DataStore::open_in_memory().unwrap(), None).unwrap();
        out.recalc().unwrap();

        assert_eq!(out.sheet_names(), vec![first]);
        assert_eq!(out.input(0, 1, 1).unwrap(), "10");
        assert_eq!(out.input(0, 2, 1).unwrap(), "=A1*2");
        assert!(value(&out, 0, 2, 1).unwrap() == Value::Number(20.0));
        assert_eq!(out.input(0, 3, 1).unwrap(), "글");
        assert_eq!(out.input(0, 4, 1).unwrap(), "11");
        assert_eq!(out.input(0, 5, 1).unwrap(), "10");
        assert_eq!(out.input(0, 6, 1).unwrap(), "20");
        // The workbook itself is as it was.
        assert_eq!(wb.sheet_names().len(), 2);
        assert_eq!(wb.input(0, 1, 1).unwrap(), "=자료!A1");
        assert!(wb.xlsx_bytes_of_sheets(&["없음".to_string()]).is_err());
    }
}
