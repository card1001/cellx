//! CellX: the value of an expression for the function-argument dialog, read
//! from the values already calculated. No cell is evaluated or written.

use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        types::{CellReferenceIndex, CellReferenceRC},
    },
    model::Model,
};

/// One value of a preview.
#[derive(Debug, Clone, PartialEq)]
pub enum PreviewItem {
    Empty,
    Number(f64),
    Text(String),
    Boolean(bool),
    /// An error as Excel writes it (`#DIV/0!`).
    Error(String),
}

/// What an expression evaluates to: one value, or the first values of a range
/// or an array, row by row.
#[derive(Debug, Clone, PartialEq)]
pub enum Preview {
    Single(PreviewItem),
    Array { rows: Vec<Vec<PreviewItem>>, more: bool },
}

fn from_node(node: &ArrayNode) -> PreviewItem {
    match node {
        ArrayNode::Boolean(b) => PreviewItem::Boolean(*b),
        ArrayNode::Number(n) => PreviewItem::Number(*n),
        ArrayNode::String(s) => PreviewItem::Text(s.clone()),
        ArrayNode::Error(e) => PreviewItem::Error(e.to_string()),
        ArrayNode::Empty => PreviewItem::Empty,
    }
}

fn from_result(result: CalcResult) -> PreviewItem {
    match result {
        CalcResult::String(s) => PreviewItem::Text(s),
        CalcResult::Number(n) => PreviewItem::Number(n),
        CalcResult::Boolean(b) => PreviewItem::Boolean(b),
        CalcResult::EmptyCell | CalcResult::EmptyArg => PreviewItem::Empty,
        CalcResult::Error { error, .. } => PreviewItem::Error(error.to_string()),
        _ => PreviewItem::Error("#VALUE!".to_string()),
    }
}

impl Model<'_> {
    /// The value of `expression` (without `=`) as if written in the cell, with
    /// at most `limit` values of a range or array. Other formula cells give the
    /// values they hold; nothing in the workbook changes. `None` when the
    /// expression does not parse.
    pub fn preview_expression(
        &mut self,
        expression: &str,
        sheet: u32,
        row: i32,
        column: i32,
        limit: usize,
    ) -> Option<Preview> {
        let body = expression.trim();
        if body.is_empty() {
            return None;
        }
        let name = self.workbook.worksheets.get(sheet as usize)?.get_name();
        let context_rc = CellReferenceRC { sheet: name, row, column };
        let mut node = self.parser.parse(body, &context_rc);
        if let Node::ParseErrorKind { .. } = node {
            node = self.parse_internal_formula(body, &context_rc);
        }
        if let Node::ParseErrorKind { .. } = node {
            return None;
        }
        let context = CellReferenceIndex { sheet, row, column };
        let was = self.evaluation.stored_only;
        self.evaluation.stored_only = true;
        self.evaluation.lookup_cache.clear();
        let preview = match self.evaluate_node_in_context(&node, context) {
            CalcResult::Range { left, right } if left != right && left.sheet == right.sheet => {
                let width = (right.column - left.column + 1).max(1) as usize;
                let height = (right.row - left.row + 1).max(1) as usize;
                let mut rows = Vec::new();
                let mut count = 0;
                for r in left.row..=right.row {
                    let mut line = Vec::new();
                    for c in left.column..=right.column {
                        if count == limit {
                            break;
                        }
                        let cell = CellReferenceIndex { sheet: left.sheet, row: r, column: c };
                        line.push(from_result(self.evaluate_cell(cell)));
                        count += 1;
                    }
                    if !line.is_empty() {
                        rows.push(line);
                    }
                    if count == limit {
                        break;
                    }
                }
                Preview::Array { rows, more: width.saturating_mul(height) > count }
            }
            CalcResult::Range { left, .. } => Preview::Single(from_result(self.evaluate_cell(left))),
            CalcResult::Array(array) => {
                if array.len() == 1 && array[0].len() == 1 {
                    Preview::Single(from_node(&array[0][0]))
                } else {
                    let total: usize = array.iter().map(Vec::len).sum();
                    let mut left = limit;
                    let mut rows = Vec::new();
                    for line in &array {
                        if left == 0 {
                            break;
                        }
                        let line: Vec<_> = line.iter().take(left).map(from_node).collect();
                        left -= line.len();
                        rows.push(line);
                    }
                    Preview::Array { rows, more: total > limit }
                }
            }
            other => Preview::Single(from_result(other)),
        };
        self.evaluation.stored_only = was;
        self.evaluation.lookup_cache.clear();
        Some(preview)
    }
}
