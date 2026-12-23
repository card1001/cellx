//! CellX: `GROUPBY` and `PIVOTBY` over cells. The order of the groups, the
//! totals and the headers are in [`crate::grouping`]; here the arguments are
//! read and the groups are aggregated with the function.

use std::collections::HashMap;

use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::{
        eta::{eta_function, plain_function_name},
        math_and_trigonometry::array_size::check_array_size,
        Function,
    },
    grouping::{self, group_id, Asked, Axis, Element, FieldHeaders, Functions, HeaderNames, Key, Layout, Spec, Totals},
    model::Model,
};

/// A column argument: the cells read, and the height of the range as written
/// (a whole column is read only as far as the sheet is used).
struct Columns {
    rows: Vec<Vec<ArrayNode>>,
    height: usize,
}

impl Columns {
    fn width(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    fn at(&self, row: usize, column: usize) -> &ArrayNode {
        self.rows.get(row).and_then(|r| r.get(column)).unwrap_or(&ArrayNode::Empty)
    }

    fn keys(&self, row: usize) -> Vec<Key> {
        (0..self.width()).map(|c| Key::of(self.at(row, c))).collect()
    }
}

/// The functions of the call, evaluated.
struct Calls {
    lambdas: Vec<CalcResult>,
    functions: Functions,
}

fn value_error(cell: CellReferenceIndex, message: &str) -> CalcResult {
    CalcResult::new_error(Error::VALUE, cell, message.to_string())
}

fn is_missing(args: &[Node], index: usize) -> bool {
    matches!(args.get(index), None | Some(Node::EmptyArgKind))
}

impl Model<'_> {
    /// `=GROUPBY(row_fields, values, function, [field_headers], [total_depth],
    /// [sort_order], [filter_array], [field_relationship])`
    pub(crate) fn fn_groupby(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(3..=8).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.group(args, None, cell).unwrap_or_else(|e| e)
    }

    /// `=PIVOTBY(row_fields, col_fields, values, function, [field_headers],
    /// [row_total_depth], [row_sort_order], [col_total_depth], [col_sort_order],
    /// [filter_array], [relative_to])`
    pub(crate) fn fn_pivotby(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(4..=11).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.group(args, Some(1), cell).unwrap_or_else(|e| e)
    }

    fn group(
        &mut self,
        args: &[Node],
        column_argument: Option<usize>,
        cell: CellReferenceIndex,
    ) -> Result<CalcResult, CalcResult> {
        let pivot = column_argument.is_some();
        // The arguments from `values` on are one further in PIVOTBY.
        let shift = usize::from(pivot);
        let row_fields = self.group_columns(&args[0], cell)?;
        let column_fields = match column_argument.filter(|i| !is_missing(args, *i)) {
            Some(i) => Some(self.group_columns(&args[i], cell)?),
            None => None,
        };
        let values = self.group_columns(&args[1 + shift], cell)?;
        let calls = self.group_functions(&args[2 + shift], cell)?;
        let field_headers = self.group_option(args, 3 + shift, cell)?;
        let row_depth = self.group_option(args, 4 + shift, cell)?;
        let row_sort = self.group_sort(args, 5 + shift, cell)?;
        let (column_depth, column_sort) =
            if pivot { (self.group_option(args, 7, cell)?, self.group_sort(args, 8, cell)?) } else { (None, vec![]) };
        let filter_index = if pivot { 9 } else { 6 };
        let filter = self.group_filter(args, filter_index, cell)?;
        let last = self.group_option(args, if pivot { 10 } else { 7 }, cell)?.unwrap_or(0.0).trunc();
        if !(0.0..=if pivot { 4.0 } else { 1.0 }).contains(&last) {
            return Err(value_error(cell, "Argument out of range"));
        }
        let table = !pivot && last == 1.0;
        // GROUPBY's function is relative to the whole set.
        let relative_to = if pivot { last as u8 } else { 2 };

        let height = values.height;
        if row_fields.height != height
            || column_fields.as_ref().is_some_and(|c| c.height != height)
            || filter.as_ref().is_some_and(|f| f.len() != height)
        {
            return Err(value_error(cell, "The fields, the values and the filter must have the same number of rows"));
        }

        let raise = |e: Error| CalcResult::new_error(e, cell, "GROUPBY/PIVOTBY: argument out of range".to_string());
        let column_count = column_fields.as_ref().map_or(0, Columns::width);
        let detected =
            matches!((values.at(0, 0), values.at(1, 0)), (ArrayNode::String(_), ArrayNode::Number(_)));
        let headers =
            FieldHeaders::from_argument(field_headers, detected, row_fields.width() > 1 || column_count > 1)
                .map_err(raise)?;
        let names = headers.shown.then(|| {
            if !headers.in_data {
                return HeaderNames::generated(row_fields.width(), column_count, values.width());
            }
            let first = |c: &Columns| (0..c.width()).map(|i| c.at(0, i).clone()).collect::<Vec<_>>();
            HeaderNames {
                rows: first(&row_fields),
                columns: column_fields.as_ref().map(first).unwrap_or_default(),
                values: first(&values),
            }
        });
        let spec = Spec {
            rows: Axis {
                fields: row_fields.width(),
                totals: Totals::from_argument(row_depth, row_fields.width(), table).map_err(raise)?,
                sort: row_sort,
                table,
            },
            columns: match &column_fields {
                Some(c) => Some(Axis {
                    fields: c.width(),
                    totals: Totals::from_argument(column_depth, c.width(), false).map_err(raise)?,
                    sort: column_sort,
                    table: false,
                }),
                None => None,
            },
            values: values.width(),
            functions: calls.functions,
            headers: names,
        };

        // The rows below the sheet's used area are one blank row here.
        let read = [Some(&row_fields), column_fields.as_ref(), Some(&values)]
            .into_iter()
            .flatten()
            .map(|c| c.rows.len())
            .max()
            .unwrap_or(0);
        let end = if read < height { read + 1 } else { height };
        let mut sets: HashMap<(String, String), Vec<usize>> = HashMap::new();
        let (mut row_groups, mut column_groups) = (Vec::new(), Vec::new());
        let mut seen = (std::collections::HashSet::new(), std::collections::HashSet::new());
        for r in usize::from(headers.in_data)..end {
            if filter.as_ref().is_some_and(|f| !f[r]) {
                continue;
            }
            let rows = row_fields.keys(r);
            let columns = column_fields.as_ref().map(|c| c.keys(r)).unwrap_or_default();
            for i in 0..=rows.len() {
                for j in 0..=columns.len() {
                    sets.entry((group_id(&rows[..i]), group_id(&columns[..j]))).or_default().push(r);
                }
            }
            if seen.0.insert(group_id(&rows)) {
                row_groups.push(rows);
            }
            if seen.1.insert(group_id(&columns)) {
                column_groups.push(columns);
            }
        }

        let mut results: HashMap<(String, String, usize, usize), ArrayNode> = HashMap::new();
        let mut sums: HashMap<(String, String, usize), CalcResult> = HashMap::new();
        let mut source = |asked: &Asked| -> Option<ArrayNode> {
            let key = (group_id(asked.rows), group_id(asked.columns));
            let members = sets.get(&key)?;
            let cached = (key.0, key.1, asked.function, asked.value);
            if let Some(v) = results.get(&cached) {
                return Some(v.clone());
            }
            let column = |members: &[usize]| {
                Node::ArrayKind(members.iter().map(|r| vec![values.at(*r, asked.value).clone()]).collect())
            };
            let lambda = calls.lambdas[asked.function].clone();
            let relative = || {
                let (i, j) = grouping::relative_set(relative_to, asked.rows.len(), asked.columns.len());
                (group_id(&asked.rows[..i]), group_id(&asked.columns[..j]))
            };
            let result = if self.is_percentof(&lambda) {
                // The set is the same for many groups: it is added up once.
                let mut sum = |(rows, columns): (String, String)| {
                    let members = sets.get(&(rows.clone(), columns.clone())).map_or(&[][..], Vec::as_slice);
                    let entry = sums.entry((rows, columns, asked.value));
                    entry.or_insert_with(|| self.fn_sum(&[column(members)], cell)).clone()
                };
                match (sum((cached.0.clone(), cached.1.clone())), sum(relative())) {
                    (CalcResult::Number(_), CalcResult::Number(0.0)) => {
                        CalcResult::new_error(Error::DIV, cell, "Division by zero".to_string())
                    }
                    (CalcResult::Number(part), CalcResult::Number(all)) => CalcResult::Number(part / all),
                    (CalcResult::Number(_), other) | (other, _) => other,
                }
            } else {
                let mut call = vec![column(members)];
                if self.lambda_takes_set(&lambda) {
                    call.push(column(sets.get(&relative()).map_or(&[][..], Vec::as_slice)));
                }
                self.call_lambda(lambda, &call, cell)
            };
            let value = match result {
                CalcResult::Number(n) => ArrayNode::Number(n),
                CalcResult::Boolean(b) => ArrayNode::Boolean(b),
                CalcResult::String(s) => ArrayNode::String(s),
                CalcResult::Error { error, .. } => ArrayNode::Error(error),
                CalcResult::EmptyCell | CalcResult::EmptyArg => ArrayNode::Number(0.0),
                CalcResult::Array(mut a) if a.len() == 1 && a[0].len() == 1 => a.remove(0).remove(0),
                // An array in a cell of the result.
                _ => ArrayNode::Error(Error::CALC),
            };
            results.insert(cached, value.clone());
            Some(value)
        };
        let layout = Layout::new(&spec, row_groups, column_groups, &mut source).map_err(raise)?;
        let (rows, columns) = layout.size();
        if let Some((error, message)) = check_array_size(rows, columns) {
            return Err(CalcResult::new_error(error, cell, message));
        }
        Ok(CalcResult::Array(layout.render(&mut source)))
    }

    fn group_columns(&mut self, node: &Node, cell: CellReferenceIndex) -> Result<Columns, CalcResult> {
        let result = self.evaluate_node_with_reference(node, cell);
        let columns = match result {
            CalcResult::Range { left, right } => {
                let (mut rows, height, width) = self.evaluate_range_clipped(left, right);
                if rows.is_empty() {
                    rows.push(vec![]);
                }
                rows.iter_mut().for_each(|r| r.resize(width, ArrayNode::Empty));
                Columns { rows, height }
            }
            other => {
                let rows = self.result_to_array(other, cell)?;
                Columns { height: rows.len(), rows }
            }
        };
        if columns.width() == 0 {
            return Err(value_error(cell, "Empty array"));
        }
        Ok(columns)
    }

    fn group_option(
        &mut self,
        args: &[Node],
        index: usize,
        cell: CellReferenceIndex,
    ) -> Result<Option<f64>, CalcResult> {
        if is_missing(args, index) {
            return Ok(None);
        }
        self.get_number(&args[index], cell).map(Some)
    }

    fn group_sort(&mut self, args: &[Node], index: usize, cell: CellReferenceIndex) -> Result<Vec<i32>, CalcResult> {
        if is_missing(args, index) {
            return Ok(vec![]);
        }
        let mut out = Vec::new();
        for value in self.eval_to_array(&args[index], cell)?.into_iter().flatten() {
            match value {
                ArrayNode::Number(n) => out.push(n.trunc() as i32),
                ArrayNode::Error(e) => return Err(CalcResult::new_error(e, cell, "Error in sort_order".to_string())),
                _ => return Err(value_error(cell, "sort_order must be numbers")),
            }
        }
        Ok(out)
    }

    fn group_filter(
        &mut self,
        args: &[Node],
        index: usize,
        cell: CellReferenceIndex,
    ) -> Result<Option<Vec<bool>>, CalcResult> {
        if is_missing(args, index) {
            return Ok(None);
        }
        let rows = self.eval_to_array(&args[index], cell)?;
        if rows.iter().any(|r| r.len() != 1) {
            return Err(value_error(cell, "filter_array must be one column"));
        }
        let mut out = Vec::with_capacity(rows.len());
        for value in rows.into_iter().flatten() {
            out.push(match value {
                ArrayNode::Boolean(b) => b,
                ArrayNode::Number(n) => n != 0.0,
                ArrayNode::Empty => false,
                ArrayNode::Error(e) => {
                    return Err(CalcResult::new_error(e, cell, "Error in filter_array".to_string()))
                }
                ArrayNode::String(_) => return Err(value_error(cell, "filter_array must be TRUE or FALSE")),
            });
        }
        Ok(Some(out))
    }

    fn is_percentof(&self, lambda: &CalcResult) -> bool {
        let CalcResult::Lambda(id) = lambda else { return false };
        matches!(
            self.lambdas.get(id),
            Some((_, Node::FunctionKind { kind: Function::Percentof, args })) if args.is_empty()
        )
    }

    /// Whether the function takes a second argument: the set the group is
    /// relative to (`LAMBDA(part,all,SUM(part)/SUM(all))`).
    fn lambda_takes_set(&self, lambda: &CalcResult) -> bool {
        matches!(lambda, CalcResult::Lambda(id) if self.lambdas.get(id).is_some_and(|(p, _)| p.len() > 1))
    }

    fn group_functions(&mut self, node: &Node, cell: CellReferenceIndex) -> Result<Calls, CalcResult> {
        let grid = self.group_elements(node, cell)?;
        let (lambdas, functions) = grouping::arrange(grid).map_err(|_| {
            value_error(cell, "The function must be a LAMBDA, a function name, or a row or column of them")
        })?;
        Ok(Calls { lambdas, functions })
    }

    fn group_elements(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Vec<Element<CalcResult>>>, CalcResult> {
        if let Some(kind) = eta_function(node, self.language) {
            let lambda = self.evaluate_function_argument(node, cell);
            return Ok(vec![vec![Element::Function(lambda, plain_function_name(&kind))]]);
        }
        if let Node::FunctionKind { kind: kind @ (Function::Hstack | Function::Vstack), args } = node {
            let mut parts = Vec::with_capacity(args.len());
            for arg in args {
                parts.push(self.group_elements(arg, cell)?);
            }
            return grouping::stack(parts, *kind == Function::Vstack)
                .map_err(|_| value_error(cell, "The functions and their names must have the same size"));
        }
        match self.evaluate_node_in_context(node, cell) {
            // Excel: unconfirmed. The name of a LAMBDA in a vector of functions.
            lambda @ CalcResult::Lambda(_) => Ok(vec![vec![Element::Function(lambda, "CUSTOM".to_string())]]),
            other => Ok(self
                .result_to_array(other, cell)?
                .into_iter()
                .map(|row| row.into_iter().map(Element::Value).collect())
                .collect()),
        }
    }
}
