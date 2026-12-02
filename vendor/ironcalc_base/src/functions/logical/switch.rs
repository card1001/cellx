use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::util::compare_values,
    model::Model,
};

impl<'a> Model<'a> {
    /// =SWITCH(expression, case1, value1, [case, value]*, [default])
    pub(crate) fn fn_switch(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let args_count = args.len();
        if args_count < 3 {
            return CalcResult::new_args_number_error(cell);
        }
        let expr = self.evaluate_node_in_context(&args[0], cell);
        if expr.is_error() {
            return expr;
        }
        // CellX: a range or array to compare gives one result for each of
        // its values, as in Excel 365 (`SWITCH(A1:A3,1,"a","b")` spills).
        // Formulas from before dynamic arrays get `@` on the range instead.
        let values = match expr {
            CalcResult::Range { left, right } => Some(self.evaluate_range(left, right)),
            CalcResult::Array(ref a) => Some(a.clone()),
            _ => None,
        };
        if let Some(values) = values {
            return self.switch_each(&values, args, cell);
        }

        // How many cases we have?
        // 3, 4 args -> 1 case
        let case_count = (args_count - 1) / 2;
        for case_index in 0..case_count {
            let case = self.evaluate_node_in_context(&args[2 * case_index + 1], cell);
            if case.is_error() {
                return case;
            }
            if compare_values(&expr, &case) == 0 {
                return self.evaluate_node_in_context(&args[2 * case_index + 2], cell);
            }
        }
        // None of the cases matched so we return the default
        // If there is an even number of args is the last one otherwise is #N/A
        if args_count.is_multiple_of(2) {
            return self.evaluate_node_in_context(&args[args_count - 1], cell);
        }
        CalcResult::Error {
            error: Error::NA,
            origin: cell,
            message: "Did not find a match".to_string(),
        }
    }

    /// SWITCH for each value of an array: the cases are evaluated once, a
    /// result that is itself a range or array gives its value at the same
    /// place (#N/A outside it).
    fn switch_each(
        &mut self,
        values: &[Vec<ArrayNode>],
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let args_count = args.len();
        let case_count = (args_count - 1) / 2;
        let mut cases = Vec::with_capacity(case_count);
        for case_index in 0..case_count {
            let case = self.evaluate_node_in_context(&args[2 * case_index + 1], cell);
            if case.is_error() {
                return case;
            }
            cases.push(case);
        }
        let default_index = if args_count.is_multiple_of(2) {
            Some(args_count - 1)
        } else {
            None
        };
        // Results are evaluated when first chosen, once.
        let mut results: Vec<Option<CalcResult>> = vec![None; args_count];
        let mut out = Vec::with_capacity(values.len());
        for (i, row) in values.iter().enumerate() {
            let mut out_row = Vec::with_capacity(row.len());
            for (j, value) in row.iter().enumerate() {
                let value = match value {
                    ArrayNode::Boolean(b) => CalcResult::Boolean(*b),
                    ArrayNode::Number(n) => CalcResult::Number(*n),
                    ArrayNode::String(s) => CalcResult::String(s.clone()),
                    ArrayNode::Empty => CalcResult::EmptyCell,
                    ArrayNode::Error(e) => {
                        out_row.push(ArrayNode::Error(e.clone()));
                        continue;
                    }
                };
                let chosen = cases
                    .iter()
                    .position(|case| compare_values(&value, case) == 0)
                    .map(|k| 2 * k + 2)
                    .or(default_index);
                let Some(index) = chosen else {
                    out_row.push(ArrayNode::Error(Error::NA));
                    continue;
                };
                if results[index].is_none() {
                    let result = match self.evaluate_node_in_context(&args[index], cell) {
                        CalcResult::Range { left, right } => {
                            CalcResult::Array(self.evaluate_range(left, right))
                        }
                        other => other,
                    };
                    results[index] = Some(result);
                }
                let node = match &results[index] {
                    Some(CalcResult::Array(a)) => a
                        .get(i)
                        .and_then(|r| r.get(j))
                        .cloned()
                        .unwrap_or(ArrayNode::Error(Error::NA)),
                    Some(CalcResult::Number(n)) => ArrayNode::Number(*n),
                    Some(CalcResult::Boolean(b)) => ArrayNode::Boolean(*b),
                    Some(CalcResult::String(s)) => ArrayNode::String(s.clone()),
                    Some(CalcResult::Error { error, .. }) => ArrayNode::Error(error.clone()),
                    Some(CalcResult::EmptyCell | CalcResult::EmptyArg) => ArrayNode::Number(0.0),
                    _ => ArrayNode::Error(Error::VALUE),
                };
                out_row.push(node);
            }
            out.push(out_row);
        }
        CalcResult::Array(out)
    }
}
