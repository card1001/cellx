use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    model::Model,
};

impl<'a> Model<'a> {
    // ── SUMPRODUCT ────────────────────────────────────────────────────────────

    /// `=SUMPRODUCT(array1, [array2], ...)`
    ///
    /// Multiplies corresponding elements across all arrays and returns the sum.
    /// Non-numeric values (text, booleans, empty) are treated as 0.
    /// All arrays must have the same dimensions; a mismatch yields `#VALUE!`.
    pub(crate) fn fn_sumproduct(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        // CellX: when every argument is a single cell or a constant, Excel
        // multiplies them as values and a text is #VALUE! instead of 0
        // (POI FormulaEvalTestData_Copy.xlsx: Excel's saved
        // SUMPRODUCT(G1330:G1330,I1330:I1330) with G1330 = "4" is #VALUE!;
        // POI `Sumproduct.java` has the same rule).
        let maybe_scalar_product = args.iter().all(|arg| {
            matches!(
                arg,
                Node::ReferenceKind { .. }
                    | Node::RangeKind { .. }
                    | Node::StringKind(_)
                    | Node::NumberKind(_)
                    | Node::BooleanKind(_)
            )
        });

        // Evaluate all arrays up front.
        let mut arrays: Vec<Vec<Vec<f64>>> = Vec::with_capacity(args.len());
        let mut ref_rows: Option<usize> = None;
        let mut ref_cols: Option<usize> = None;
        let mut scalar_text = false;

        for arg in args {
            let arr = match self.eval_to_array(arg, cell) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let rows = arr.len();
            let cols = if rows == 0 { 0 } else { arr[0].len() };

            if let Some(r) = ref_rows {
                if rows != r || cols != ref_cols.unwrap_or(0) {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "SUMPRODUCT: arrays must have the same dimensions".to_string(),
                    );
                }
            } else {
                ref_rows = Some(rows);
                ref_cols = Some(cols);
            }

            if maybe_scalar_product
                && rows == 1
                && cols == 1
                && matches!(arr[0][0], ArrayNode::String(_))
            {
                scalar_text = true;
            }

            // Coerce to f64: non-numeric → 0.0, errors propagate.
            let mut num_arr: Vec<Vec<f64>> = Vec::with_capacity(rows);
            for row in &arr {
                let mut num_row: Vec<f64> = Vec::with_capacity(row.len());
                for node in row {
                    let v = match node {
                        ArrayNode::Number(v) => *v,
                        ArrayNode::Boolean(_) | ArrayNode::String(_) | ArrayNode::Empty => 0.0,
                        ArrayNode::Error(e) => {
                            return CalcResult::Error {
                                error: e.clone(),
                                origin: cell,
                                message: String::new(),
                            }
                        }
                    };
                    num_row.push(v);
                }
                num_arr.push(num_row);
            }
            arrays.push(num_arr);
        }

        let rows = ref_rows.unwrap_or(0);
        let cols = ref_cols.unwrap_or(0);
        if scalar_text && rows == 1 && cols == 1 {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "SUMPRODUCT: text in a single-cell product".to_string(),
            );
        }
        let mut total = 0.0f64;

        for i in 0..rows {
            for j in 0..cols {
                let product = arrays.iter().map(|a| a[i][j]).product::<f64>();
                total += product;
            }
        }

        CalcResult::Number(total)
    }
}
