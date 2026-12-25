//! CellX: 수식 분석 — which cells a formula reads (참조되는 셀), which formulas
//! read a cell (참조하는 셀), and a formula worked out one step at a time
//! (수식 계산), as Excel's Formula Auditing shows them.

use crate::calc_result::CalcResult;
use crate::dependencies::{collect, DepIndex};
use crate::evaluation::FormulaCell;
use crate::expressions::parser::stringify::to_localized_string;
use crate::expressions::parser::{ArrayNode, Node};
use crate::expressions::token::{Error, OpUnary};
use crate::expressions::types::{CellReferenceIndex, CellReferenceRC};
use crate::functions::logical::assign_variable_ids;
use crate::functions::util::compare_values;
use crate::functions::{eta::function_argument, Function};
use crate::model::Model;
use crate::number_format::to_excel_precision_str;

/// A rectangle of cells, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditArea {
    pub sheet: u32,
    pub row1: i32,
    pub column1: i32,
    pub row2: i32,
    pub column2: i32,
}

/// One step of 수식 계산: the formula as it stands, with the part evaluated
/// next between `\u{2}` and `\u{3}`, and what that part comes to.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaStep {
    pub text: String,
    pub value: String,
    /// The cell the marked part refers to, when it is a reference to one cell
    /// (들어가기): (sheet, row, column).
    pub target: Option<(u32, i32, i32)>,
}

/// Arrays and ranges show this many values; the rest is `…`.
const MAX_SHOWN: usize = 50;
/// Steps of one formula; the last one is always the whole formula.
const MAX_STEPS: usize = 500;

/// Around the part evaluated next.
const OPEN: char = '\u{2}';
const CLOSE: char = '\u{3}';

/// Stands for the `i`th value worked out, until the formula is written out.
fn placeholder_of(i: usize) -> String {
    format!("\u{1}{i}\u{1}")
}

/// Names bound by LET and LAMBDA around a part: (name, variable id).
type Scope = Vec<(String, usize)>;

struct Planned {
    path: Vec<usize>,
    scope: Scope,
}

fn children(node: &Node) -> Vec<&Node> {
    use Node::*;
    match node {
        OpRangeKind { left, right }
        | OpConcatenateKind { left, right }
        | OpSumKind { left, right, .. }
        | OpProductKind { left, right, .. }
        | OpPowerKind { left, right }
        | CompareKind { left, right, .. } => vec![left, right],
        UnaryKind { right, .. } => vec![right],
        FunctionKind { args, .. } | NamedFunctionKind { args, .. } => args.iter().collect(),
        ImplicitIntersection { child, .. } | SpillRangeOperator { child } => vec![child],
        LambdaCallKind { lambda, args } => std::iter::once(&**lambda).chain(args.iter()).collect(),
        LambdaDefKind { body, .. } => vec![body],
        _ => Vec::new(),
    }
}

fn child_mut(node: &mut Node, i: usize) -> Option<&mut Node> {
    use Node::*;
    match node {
        OpRangeKind { left, right }
        | OpConcatenateKind { left, right }
        | OpSumKind { left, right, .. }
        | OpProductKind { left, right, .. }
        | OpPowerKind { left, right }
        | CompareKind { left, right, .. } => Some(if i == 0 { left } else { right }),
        UnaryKind { right, .. } => Some(right),
        FunctionKind { args, .. } | NamedFunctionKind { args, .. } => args.get_mut(i),
        ImplicitIntersection { child, .. } | SpillRangeOperator { child } => Some(child),
        LambdaDefKind { body, .. } => Some(body),
        LambdaCallKind { lambda, args } => {
            if i == 0 {
                Some(lambda)
            } else {
                args.get_mut(i - 1)
            }
        }
        _ => None,
    }
}

fn at_mut<'n>(node: &'n mut Node, path: &[usize]) -> Option<&'n mut Node> {
    let mut n = node;
    for &i in path {
        n = child_mut(n, i)?;
    }
    Some(n)
}

fn at<'n>(node: &'n Node, path: &[usize]) -> Option<&'n Node> {
    let mut n = node;
    for &i in path {
        n = *children(n).get(i)?;
    }
    Some(n)
}

/// Whether a node is worth a step of its own: anything but a literal.
fn evaluable(node: &Node) -> bool {
    match node {
        Node::BooleanKind(_)
        | Node::NumberKind(_)
        | Node::StringKind(_)
        | Node::ErrorKind(_)
        | Node::EmptyArgKind
        | Node::ArrayKind(_)
        | Node::ImplicitIntersection { automatic: true, .. }
        | Node::LambdaDefKind { .. }
        | Node::OpUnionKind { .. }
        | Node::ParseErrorKind { .. } => false,
        // A negative constant is a constant.
        Node::UnaryKind { kind: OpUnary::Minus, right } => !matches!(**right, Node::NumberKind(_)),
        _ => true,
    }
}

fn is_reference(node: &Node) -> bool {
    matches!(
        node,
        Node::ReferenceKind { .. }
            | Node::RangeKind { .. }
            | Node::DefinedNameKind(_)
            | Node::WrongReferenceKind { .. }
            | Node::WrongRangeKind { .. }
    )
}

/// Whether argument `i` of `node` is taken as a reference, so that showing the
/// value in its place would be wrong (`ROW(A5)`, `A1:INDEX(…)`).
fn reference_argument(node: &Node, i: usize) -> bool {
    match node {
        Node::OpRangeKind { .. } | Node::OpIntersectKind { .. } | Node::SpillRangeOperator { .. } => true,
        Node::FunctionKind { kind, .. } => match kind {
            Function::Row
            | Function::Column
            | Function::Isformula
            | Function::Formulatext
            | Function::Isref
            | Function::Sheet
            | Function::Sheets
            | Function::Areas => true,
            Function::Offset => i == 0,
            Function::Cell => i == 1,
            _ => false,
        },
        _ => false,
    }
}

impl Model<'_> {
    /// The cells formula (`sheet`, `row`, `column`) reads, as written in it.
    pub fn cell_precedents(&self, sheet: u32, row: i32, column: i32) -> Vec<AuditArea> {
        let Some(node) = self.formula_node(sheet, row, column) else { return Vec::new() };
        let mut refs = Vec::new();
        collect(&node, &mut refs);
        let mut out: Vec<AuditArea> = refs
            .iter()
            .map(|r| {
                let (r1, r2) = (r.row1.at_pub(row), r.row2.at_pub(row));
                let (c1, c2) = (r.column1.at_pub(column), r.column2.at_pub(column));
                AuditArea { sheet: r.sheet, row1: r1.min(r2), column1: c1.min(c2), row2: r1.max(r2), column2: c1.max(c2) }
            })
            .collect();
        out.dedup();
        out
    }

    /// The formulas that read cell (`sheet`, `row`, `column`).
    pub fn cell_dependents(&self, sheet: u32, row: i32, column: i32) -> Vec<(u32, i32, i32)> {
        let mut out = Vec::new();
        let mut push = |k: (u32, i32, i32)| {
            if !out.contains(&k) {
                out.push(k);
            }
        };
        match &self.evaluation.deps {
            Some(d) if d.still_valid(self) => d.dependents((sheet, row, column), &mut push),
            _ => DepIndex::build(self).dependents((sheet, row, column), &mut push),
        }
        out.sort_unstable();
        out
    }

    fn formula_node(&self, sheet: u32, row: i32, column: i32) -> Option<Node> {
        let cell = self.workbook.worksheet(sheet).ok()?.sheet_data.cell(row, column)?;
        let f = FormulaCell::of(&cell)?;
        self.parsed_formulas.get(sheet as usize)?.get(f.f as usize).map(|(n, _)| (**n).clone())
    }

    fn literal(value: &ArrayNode) -> String {
        match value {
            ArrayNode::Number(n) => to_excel_precision_str(*n),
            ArrayNode::String(s) => format!("\"{}\"", s.replace('"', "\"\"")),
            ArrayNode::Boolean(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            ArrayNode::Error(e) => e.to_string(),
            ArrayNode::Empty => "0".to_string(),
        }
    }

    fn element(value: CalcResult) -> ArrayNode {
        match value {
            CalcResult::Number(n) => ArrayNode::Number(n),
            CalcResult::String(s) => ArrayNode::String(s),
            CalcResult::Boolean(b) => ArrayNode::Boolean(b),
            CalcResult::Error { error, .. } => ArrayNode::Error(error),
            _ => ArrayNode::Empty,
        }
    }

    /// `{1,2;3,4}` from the values of a `height` × `width` block, cut after
    /// `MAX_SHOWN` of them.
    fn shown_block(height: i32, width: i32, mut value: impl FnMut(i32, i32) -> ArrayNode) -> String {
        let mut out = String::from("{");
        let mut count = 0;
        'rows: for r in 0..height {
            for c in 0..width {
                if r > 0 || c > 0 {
                    out.push(if c == 0 { ';' } else { ',' });
                }
                if count == MAX_SHOWN {
                    out.push('…');
                    break 'rows;
                }
                out.push_str(&Self::literal(&value(r, c)));
                count += 1;
            }
        }
        out.push('}');
        out
    }

    /// The text a value is shown as; `None` for a LAMBDA, which has none.
    fn shown(&mut self, result: &CalcResult) -> Option<String> {
        Some(match result {
            CalcResult::Number(n) => to_excel_precision_str(*n),
            CalcResult::String(s) => Self::literal(&ArrayNode::String(s.clone())),
            CalcResult::Boolean(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            CalcResult::Error { error, .. } => error.to_string(),
            CalcResult::EmptyCell | CalcResult::EmptyArg => "0".into(),
            CalcResult::Array(rows) => {
                let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                Self::shown_block(rows.len() as i32, width as i32, |r, c| {
                    rows[r as usize].get(c as usize).cloned().unwrap_or(ArrayNode::Empty)
                })
            }
            CalcResult::Range { left, right } => {
                if left == right {
                    let v = self.evaluate_cell(*left);
                    return self.shown(&v);
                }
                let (height, width) = (right.row - left.row + 1, right.column - left.column + 1);
                Self::shown_block(height, width, |r, c| {
                    let at = CellReferenceIndex { sheet: left.sheet, row: left.row + r, column: left.column + c };
                    Self::element(self.evaluate_cell(at))
                })
            }
            CalcResult::Lambda(_) => return None,
        })
    }

    /// `node` with the names of `scope` bound, the innermost first.
    fn scoped(node: &Node, scope: &Scope) -> Node {
        let mut node = node.clone();
        for (name, id) in scope.iter().rev() {
            assign_variable_ids(&mut node, name, *id as u32);
        }
        node
    }

    fn value_in(&mut self, node: &Node, scope: &Scope, cell: CellReferenceIndex) -> CalcResult {
        let node = Self::scoped(node, scope);
        self.evaluate_node_in_context(&node, cell)
    }

    fn bind(&mut self, name: &str, node: &Node, outer: &Scope, cell: CellReferenceIndex) -> (String, usize) {
        let node = Self::scoped(node, outer);
        let value = self.evaluate_node_with_reference(&node, cell);
        let id = self.get_next_variable_id();
        self.variable_stack.insert(id, value);
        (name.to_string(), id)
    }

    /// The parts to evaluate, innermost first, in the order Excel's 수식 계산
    /// goes: arguments left to right, then the function. Only the branch taken
    /// of IF, IFERROR, IFS, CHOOSE and SWITCH is evaluated.
    fn plan(&mut self, node: &Node, path: &mut Vec<usize>, scope: &Scope, cell: CellReferenceIndex, out: &mut Vec<Planned>) {
        // Enough to fill the steps shown; the whole formula is added anyway.
        if out.len() >= MAX_STEPS {
            return;
        }
        if matches!(node, Node::LambdaDefKind { .. }) {
            return;
        }
        if !self.plan_special(node, path, scope, cell, out) {
            let function = match node {
                Node::FunctionKind { kind, args } => function_argument(kind, args.len()),
                _ => None,
            };
            for (i, child) in children(node).into_iter().enumerate() {
                // The function BYROW or GROUPBY calls has no value of its own.
                if Some(i) == function || (reference_argument(node, i) && is_reference(child)) {
                    continue;
                }
                self.plan_child(child, i, path, scope, cell, out);
            }
        }
        if evaluable(node) {
            out.push(Planned { path: path.clone(), scope: scope.clone() });
        }
    }

    fn plan_child(&mut self, child: &Node, i: usize, path: &mut Vec<usize>, scope: &Scope, cell: CellReferenceIndex, out: &mut Vec<Planned>) {
        path.push(i);
        self.plan(child, path, scope, cell, out);
        path.pop();
    }

    /// Plans the arguments of the functions that do not evaluate all of them.
    /// `false`: go through the arguments as usual.
    fn plan_special(&mut self, node: &Node, path: &mut Vec<usize>, scope: &Scope, cell: CellReferenceIndex, out: &mut Vec<Planned>) -> bool {
        let single = |v: &CalcResult| !matches!(v, CalcResult::Array(_) | CalcResult::Range { .. });
        match node {
            Node::FunctionKind { kind: Function::If, args } if args.len() >= 2 => {
                self.plan_child(&args[0], 0, path, scope, cell, out);
                let condition = self.value_in(&args[0], scope, cell);
                if !single(&condition) {
                    return false;
                }
                if !condition.is_error() {
                    if let Ok(b) = self.cast_to_bool(condition, cell) {
                        let i = if b { 1 } else { 2 };
                        if let Some(branch) = args.get(i) {
                            self.plan_child(branch, i, path, scope, cell, out);
                        }
                    }
                }
                true
            }
            Node::FunctionKind { kind: kind @ (Function::Iferror | Function::Ifna), args } if args.len() == 2 => {
                self.plan_child(&args[0], 0, path, scope, cell, out);
                let value = self.value_in(&args[0], scope, cell);
                if !single(&value) {
                    return false;
                }
                let replaced = match &value {
                    CalcResult::Error { error, .. } => *kind == Function::Iferror || *error == Error::NA,
                    _ => false,
                };
                if replaced {
                    self.plan_child(&args[1], 1, path, scope, cell, out);
                }
                true
            }
            Node::FunctionKind { kind: Function::Ifs, args } if args.len() >= 2 && args.len() % 2 == 0 => {
                for i in (0..args.len()).step_by(2) {
                    self.plan_child(&args[i], i, path, scope, cell, out);
                    let condition = Self::scoped(&args[i], scope);
                    match self.get_boolean(&condition, cell) {
                        Ok(true) => {
                            self.plan_child(&args[i + 1], i + 1, path, scope, cell, out);
                            break;
                        }
                        Ok(false) => {}
                        Err(_) => break,
                    }
                }
                true
            }
            Node::FunctionKind { kind: Function::Choose, args } if args.len() >= 2 => {
                self.plan_child(&args[0], 0, path, scope, cell, out);
                match self.value_in(&args[0], scope, cell) {
                    CalcResult::Array(_) => false,
                    CalcResult::Range { left, right } if left != right => false,
                    value => {
                        if let Ok(n) = self.cast_to_number(value, cell) {
                            let i = n.trunc();
                            if i >= 1.0 && i < args.len() as f64 {
                                let i = i as usize;
                                self.plan_child(&args[i], i, path, scope, cell, out);
                            }
                        }
                        true
                    }
                }
            }
            Node::FunctionKind { kind: Function::Switch, args } if args.len() >= 3 => {
                self.plan_child(&args[0], 0, path, scope, cell, out);
                let value = self.value_in(&args[0], scope, cell);
                if !single(&value) {
                    return false;
                }
                if value.is_error() {
                    return true;
                }
                let mut i = 1;
                while i + 1 < args.len() {
                    self.plan_child(&args[i], i, path, scope, cell, out);
                    let case = self.value_in(&args[i], scope, cell);
                    if case.is_error() {
                        return true;
                    }
                    if compare_values(&value, &case) == 0 {
                        self.plan_child(&args[i + 1], i + 1, path, scope, cell, out);
                        return true;
                    }
                    i += 2;
                }
                if args.len() % 2 == 0 {
                    let last = args.len() - 1;
                    self.plan_child(&args[last], last, path, scope, cell, out);
                }
                true
            }
            Node::FunctionKind { kind: Function::Let, args } if args.len() >= 3 && args.len() % 2 == 1 => {
                let mut inner = scope.clone();
                for i in (0..args.len() - 1).step_by(2) {
                    let Node::NamedVariableKind { name, .. } = &args[i] else { return true };
                    self.plan_child(&args[i + 1], i + 1, path, &inner, cell, out);
                    let bound = self.bind(name, &args[i + 1], &inner, cell);
                    inner.push(bound);
                }
                let last = args.len() - 1;
                self.plan_child(&args[last], last, path, &inner, cell, out);
                true
            }
            // LAMBDA(x, …)(1): the arguments, then the body with them bound.
            Node::LambdaCallKind { lambda, args } => {
                let Node::LambdaDefKind { parameters, body } = &**lambda else { return false };
                for (i, arg) in args.iter().enumerate() {
                    self.plan_child(arg, i + 1, path, scope, cell, out);
                }
                if args.len() == parameters.len() {
                    let mut inner = scope.clone();
                    for (parameter, arg) in parameters.iter().zip(args) {
                        let bound = self.bind(&parameter.name, arg, scope, cell);
                        inner.push(bound);
                    }
                    path.extend([0, 0]);
                    self.plan(body, path, &inner, cell, out);
                    path.truncate(path.len() - 2);
                }
                true
            }
            _ => false,
        }
    }

    /// The one cell a part refers to, if it is a reference to one.
    fn step_target(&mut self, node: &Node, cell: CellReferenceIndex) -> Option<(u32, i32, i32)> {
        if !matches!(node, Node::ReferenceKind { .. } | Node::DefinedNameKind(_)) {
            return None;
        }
        match self.evaluate_node_with_reference(node, cell) {
            CalcResult::Range { left, right } if left == right && left.row >= 1 && left.column >= 1 => {
                Some((left.sheet, left.row, left.column))
            }
            _ => None,
        }
    }

    /// 수식 계산: the formula of a cell, one step at a time. Each step shows the
    /// formula with what was worked out so far filled in and the part done next
    /// marked; the last entry is the result. Nothing is written: other formulas
    /// are read at their stored values.
    pub fn formula_steps(&mut self, sheet: u32, row: i32, column: i32) -> Result<Vec<FormulaStep>, String> {
        let root = self.formula_node(sheet, row, column).ok_or_else(|| "수식이 없는 셀입니다".to_string())?;
        crate::formatter::dates::set_date1904(self.workbook.settings.date1904);
        let stored_only = std::mem::replace(&mut self.evaluation.stored_only, true);
        let steps = self.steps_of(root, CellReferenceIndex { sheet, row, column });
        self.evaluation.stored_only = stored_only;
        self.evaluation.lookup_cache.clear();
        self.clear_variable_stack();
        self.clear_lambdas();
        steps
    }

    fn steps_of(&mut self, root: Node, cell: CellReferenceIndex) -> Result<Vec<FormulaStep>, String> {
        let CellReferenceIndex { sheet, row, column } = cell;
        let context = CellReferenceRC { sheet: self.workbook.worksheet(sheet)?.get_name(), row, column };
        self.evaluation.lookup_cache.clear();
        let mut plan = Vec::new();
        self.plan(&root, &mut Vec::new(), &Vec::new(), cell, &mut plan);
        if plan.last().is_none_or(|p| !p.path.is_empty()) {
            plan.push(Planned { path: Vec::new(), scope: Vec::new() });
        }
        if plan.len() > MAX_STEPS {
            plan.drain(MAX_STEPS - 1..plan.len() - 1);
        }
        let (locale, language) = (self.locale, self.language);
        const MARK: &str = "\u{1}next\u{1}";
        // What has been worked out stands in `shown` as a numbered placeholder.
        let mut values: Vec<String> = Vec::new();
        let fill = |mut text: String, values: &[String]| {
            for (i, value) in values.iter().enumerate().rev() {
                text = text.replace(&format!("\"{}\"", placeholder_of(i)), value);
            }
            text
        };
        let mut tree = root.clone();
        let mut steps = Vec::new();
        for Planned { path, scope } in plan {
            let (Some(original), Some(current)) = (at(&root, &path), at(&tree, &path).cloned()) else { continue };
            let is_root = path.is_empty();
            let result = if is_root {
                // A blocked spill and a circular reference are the cell's to
                // report; the formula alone does not come to them.
                match self.evaluate_cell(cell) {
                    stored @ CalcResult::Error { error: Error::SPILL | Error::CIRC, .. } => stored,
                    _ => self.compute_formula_node(original, cell),
                }
            } else {
                self.value_in(original, &scope, cell)
            };
            let value = match self.shown(&result) {
                Some(value) => value,
                None => continue,
            };
            let part = to_localized_string(&current, &context, locale, language);
            let whole = to_localized_string(&tree, &context, locale, language);
            let mut marked = tree.clone();
            if let Some(slot) = at_mut(&mut marked, &path) {
                *slot = Node::StringKind(MARK.into());
            }
            let marked = to_localized_string(&marked, &context, locale, language);
            let placeholder = format!("\"{MARK}\"");
            // The parentheses around a part go with its kind, which the
            // placeholder does not have: put them back.
            let replacement = if marked.replacen(&placeholder, &part, 1) == whole {
                format!("{OPEN}{part}{CLOSE}")
            } else {
                format!("({OPEN}{part}{CLOSE})")
            };
            let text = fill(format!("={}", marked.replacen(&placeholder, &replacement, 1)), &values);
            let target = self.step_target(original, cell);
            steps.push(FormulaStep { text, value: value.clone(), target });
            if is_root {
                steps.push(FormulaStep { text: format!("={value}"), value, target: None });
                break;
            }
            if let Some(slot) = at_mut(&mut tree, &path) {
                *slot = Node::StringKind(placeholder_of(values.len()));
                values.push(value);
            }
        }
        Ok(steps)
    }
}

impl crate::dependencies::Coord {
    pub(crate) fn at_pub(self, base: i32) -> i32 {
        if self.absolute {
            self.value
        } else {
            self.value + base
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::test::util::new_empty_model;

    #[test]
    fn steps_precedents_dependents() {
        let mut model = new_empty_model();
        model.set_user_input(0, 1, 1, "3".into()).unwrap();
        model.set_user_input(0, 2, 1, "4".into()).unwrap();
        model.set_user_input(0, 1, 2, "=IF(A1>2,SUM(A1:A2)*2,1/0)".into()).unwrap();
        model.evaluate();
        let steps = model.formula_steps(0, 1, 2).unwrap();
        let shown: Vec<(String, String)> = steps.iter().map(|s| (s.text.clone(), s.value.clone())).collect();
        assert_eq!(shown[0], ("=IF(\u{2}A1\u{3}>2,SUM(A1:A2)*2,1/0)".into(), "3".into()));
        assert_eq!(shown[1], ("=IF(\u{2}3>2\u{3},SUM(A1:A2)*2,1/0)".into(), "TRUE".into()));
        assert_eq!(shown[2], ("=IF(TRUE,SUM(\u{2}A1:A2\u{3})*2,1/0)".into(), "{3;4}".into()));
        assert_eq!(shown[3].1, "7");
        assert_eq!(shown[4].1, "14");
        assert_eq!(shown.last().unwrap(), &("=14".to_string(), "14".to_string()));
        // The branch not taken (1/0) is never evaluated.
        assert!(shown.iter().all(|(t, _)| !t.contains("\u{2}1/0")));
        assert_eq!(
            model.cell_precedents(0, 1, 2),
            vec![
                super::AuditArea { sheet: 0, row1: 1, column1: 1, row2: 1, column2: 1 },
                super::AuditArea { sheet: 0, row1: 1, column1: 1, row2: 2, column2: 1 },
            ]
        );
        assert_eq!(model.cell_dependents(0, 2, 1), vec![(0, 1, 2)]);
    }
}
