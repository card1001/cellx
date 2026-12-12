//! CellX: AGGREGATE.
//!
//! Reference form `AGGREGATE(function_num, options, ref1, [ref2], ...)` for
//! functions 1-13 and array form `AGGREGATE(function_num, options, array, k)`
//! for 14-19. The options choose what to leave out:
//!
//! | option | nested SUBTOTAL/AGGREGATE | hidden rows | error values |
//! |--------|---------------------------|-------------|--------------|
//! | 0      | yes                       |             |              |
//! | 1      | yes                       | yes         |              |
//! | 2      | yes                       |             | yes          |
//! | 3      | yes                       | yes         | yes          |
//! | 4      |                           |             |              |
//! | 5      |                           | yes         |              |
//! | 6      |                           |             | yes          |
//! | 7      |                           | yes         | yes          |
//!
//! Hidden columns are never left out. After filtering, the values go to the
//! function they stand for (AVERAGE, LARGE, ...) so that the results and the
//! errors are those of that function.

use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::{subtotal::CellTableStatus, Function},
    model::Model,
};

struct Skip {
    nested: bool,
    hidden: bool,
    errors: bool,
    /// COUNT and COUNTA see an error as a value (COUNTA counts it).
    errors_are_values: bool,
    /// The reference form (functions 1-13) takes references only.
    arrays: bool,
}

/// The numbers kept, and how many values were not blank (for COUNTA).
#[derive(Default)]
struct Collected {
    numbers: Vec<f64>,
    non_blank: usize,
}

fn is_nested_total(node: &Node) -> bool {
    matches!(
        node,
        Node::FunctionKind {
            kind: Function::Subtotal | Function::Aggregate,
            ..
        }
    )
}

impl<'a> Model<'a> {
    fn cell_is_nested_total(&self, sheet: u32, row: i32, column: i32) -> bool {
        let Some(worksheet) = self.workbook.worksheets.get(sheet as usize) else {
            return false;
        };
        let Some(formula) = worksheet.cell(row, column).and_then(|c| c.get_formula()) else {
            return false;
        };
        self.parsed_formulas
            .get(sheet as usize)
            .and_then(|f| f.get(formula as usize))
            .is_some_and(|(node, _)| is_nested_total(node))
    }

    fn aggregate_value(
        &mut self,
        value: CalcResult,
        skip: &Skip,
        out: &mut Collected,
        in_range: bool,
        cell: CellReferenceIndex,
    ) -> Result<(), CalcResult> {
        match value {
            CalcResult::Number(n) => {
                out.numbers.push(n);
                out.non_blank += 1;
            }
            error @ CalcResult::Error { .. } => {
                if skip.errors {
                    return Ok(());
                }
                if !skip.errors_are_values {
                    return Err(error);
                }
                out.non_blank += 1;
            }
            CalcResult::Boolean(b) => {
                out.non_blank += 1;
                // Typed as an argument, a logical value is a number (as in SUM).
                if !in_range {
                    out.numbers.push(if b { 1.0 } else { 0.0 });
                }
            }
            CalcResult::String(s) => {
                out.non_blank += 1;
                if !in_range {
                    match self.cast_number(&s) {
                        Some(n) => out.numbers.push(n),
                        None => {
                            return Err(CalcResult::new_error(
                                Error::VALUE,
                                cell,
                                "Text is not a number".to_string(),
                            ))
                        }
                    }
                }
            }
            CalcResult::EmptyCell | CalcResult::EmptyArg => {}
            CalcResult::Range { .. } | CalcResult::Array(_) | CalcResult::Lambda(_) => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Unexpected value".to_string(),
                ))
            }
        }
        Ok(())
    }

    fn aggregate_collect(
        &mut self,
        args: &[Node],
        skip: &Skip,
        cell: CellReferenceIndex,
    ) -> Result<Collected, CalcResult> {
        let mut out = Collected::default();
        for arg in args {
            if skip.nested && is_nested_total(arg) {
                continue;
            }
            match self.evaluate_node_with_reference(arg, cell) {
                CalcResult::Range { left, right } => {
                    if left.sheet != right.sheet {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Ranges are in different sheets".to_string(),
                        ));
                    }
                    for row in left.row..=right.row {
                        if skip.hidden {
                            let status = self
                                .cell_hidden_status(left.sheet, row, left.column)
                                .map_err(|message| {
                                    CalcResult::new_error(Error::ERROR, cell, message)
                                })?;
                            if status != CellTableStatus::Normal {
                                continue;
                            }
                        }
                        for column in left.column..=right.column {
                            if skip.nested && self.cell_is_nested_total(left.sheet, row, column)
                            {
                                continue;
                            }
                            let value = self.evaluate_cell(CellReferenceIndex {
                                sheet: left.sheet,
                                row,
                                column,
                            });
                            self.aggregate_value(value, skip, &mut out, true, cell)?;
                        }
                    }
                }
                CalcResult::Array(_) if !skip.arrays => {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Functions 1-13 take references".to_string(),
                    ))
                }
                CalcResult::Array(array) => {
                    for item in array.into_iter().flatten() {
                        let value = match item {
                            ArrayNode::Number(n) => CalcResult::Number(n),
                            ArrayNode::Boolean(b) => CalcResult::Boolean(b),
                            ArrayNode::String(s) => CalcResult::String(s),
                            ArrayNode::Error(error) => {
                                CalcResult::new_error(error, cell, String::new())
                            }
                            ArrayNode::Empty => CalcResult::EmptyCell,
                        };
                        self.aggregate_value(value, skip, &mut out, true, cell)?;
                    }
                }
                CalcResult::Lambda(_) => {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Unexpected lambda".to_string(),
                    ))
                }
                other => self.aggregate_value(other, skip, &mut out, false, cell)?,
            }
        }
        Ok(out)
    }

    /// AGGREGATE(function_num, options, ref1, [ref2], ...) /
    /// AGGREGATE(function_num, options, array, k)
    pub(crate) fn fn_aggregate(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 3 {
            return CalcResult::new_args_number_error(cell);
        }
        let function = match self.get_number(&args[0], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };
        if !(1.0..=19.0).contains(&function) {
            return CalcResult::new_error(Error::VALUE, cell, "Invalid function_num".to_string());
        }
        let function = function as i32;
        let options = match self.evaluate_node_in_context(&args[1], cell) {
            CalcResult::EmptyArg | CalcResult::EmptyCell => 0.0,
            other => match self.cast_to_number(other, cell) {
                Ok(f) => f.trunc(),
                Err(e) => return e,
            },
        };
        if !(0.0..=7.0).contains(&options) {
            return CalcResult::new_error(Error::VALUE, cell, "Invalid options".to_string());
        }
        let options = options as i32;
        let skip = Skip {
            nested: options <= 3,
            hidden: matches!(options, 1 | 3 | 5 | 7),
            errors: matches!(options, 2 | 3 | 6 | 7),
            errors_are_values: matches!(function, 2 | 3),
            arrays: function >= 14,
        };
        let data = if function <= 13 {
            &args[2..]
        } else {
            if args.len() != 4 {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Functions 14-19 take an array and k".to_string(),
                );
            }
            &args[2..3]
        };
        let collected = match self.aggregate_collect(data, &skip, cell) {
            Ok(c) => c,
            Err(e) => return e,
        };
        let numbers = &collected.numbers;
        let empty = numbers.is_empty();
        match function {
            2 => return CalcResult::Number(numbers.len() as f64),
            3 => return CalcResult::Number(collected.non_blank as f64),
            4 | 5 | 6 | 9 if empty => return CalcResult::Number(0.0),
            4 => return CalcResult::Number(numbers.iter().copied().fold(f64::MIN, f64::max)),
            5 => return CalcResult::Number(numbers.iter().copied().fold(f64::MAX, f64::min)),
            6 => return CalcResult::Number(numbers.iter().product()),
            9 => return CalcResult::Number(numbers.iter().sum()),
            1 | 7 | 8 | 10 | 11 if empty => {
                return CalcResult::new_error(Error::DIV, cell, "No values".to_string())
            }
            12 | 14..=19 if empty => {
                return CalcResult::new_error(Error::NUM, cell, "No values".to_string())
            }
            13 if empty => return CalcResult::new_error(Error::NA, cell, "No values".to_string()),
            _ => {}
        }
        let values = Node::ArrayKind(
            collected
                .numbers
                .into_iter()
                .map(|n| vec![ArrayNode::Number(n)])
                .collect(),
        );
        let one = [values];
        match function {
            1 => self.fn_average(&one, cell),
            7 => self.fn_stdev_s(&one, cell),
            8 => self.fn_stdev_p(&one, cell),
            10 => self.fn_var_s(&one, cell),
            11 => self.fn_var_p(&one, cell),
            12 => self.fn_median(&one, cell),
            13 => self.fn_mode_sngl(&one, cell),
            _ => {
                // An error for k gives #VALUE! (Excel), unlike LARGE(array, #N/A).
                if let CalcResult::Error { .. } = self.evaluate_node_in_context(&args[3], cell) {
                    return CalcResult::new_error(Error::VALUE, cell, "Invalid k".to_string());
                }
                let [values] = one;
                let with_k = [values, args[3].clone()];
                match function {
                    14 => self.fn_large(&with_k, cell),
                    15 => self.fn_small(&with_k, cell),
                    16 => self.fn_percentile_inc(&with_k, cell),
                    17 => self.fn_quartile_inc(&with_k, cell),
                    18 => self.fn_percentile_exc(&with_k, cell),
                    _ => self.fn_quartile_exc(&with_k, cell),
                }
            }
        }
    }
}
