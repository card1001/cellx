//! CellX: Excel refuses to enter a formula that calls a function with too
//! many or too few arguments ("You've entered too many arguments for this
//! function."). The engine itself only finds out when it evaluates the call
//! (`#ERROR!`, "Wrong number of arguments"), and not at all for a call in a
//! branch that is never taken. This module checks every call in a formula
//! up front.
//!
//! The rule for each function lives in its implementation (`args.len()`
//! checks), so instead of keeping a second table of argument counts that
//! could drift, each call is tried once in an empty scratch workbook with the
//! same number of plain number arguments. Only the "wrong number of
//! arguments" answer counts; any other result (a value, `#VALUE!`, …) means
//! the count is accepted.

use std::collections::HashMap;

use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::Node,
        types::{CellReferenceIndex, CellReferenceRC},
    },
    functions::Function,
    language::get_default_language,
    model::Model,
};

/// A function call in a formula with the wrong number of arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgCountProblem {
    /// The function's name as written in English (`FLOOR`).
    pub function: String,
    /// `true`: too many arguments, `false`: too few.
    pub too_many: bool,
}

/// How far past the given count to look for an accepted one before calling
/// the count "too many". Excel functions need at most a handful of
/// arguments more than any shorter wrong count.
const LOOK_AHEAD: usize = 8;

fn is_wrong_count(result: &CalcResult) -> bool {
    matches!(result, CalcResult::Error { message, .. } if message == "Wrong number of arguments")
}

struct Prober<'a> {
    model: Option<Model<'a>>,
    seen: HashMap<(String, usize), bool>,
}

impl<'a> Prober<'a> {
    fn new() -> Self {
        Prober { model: None, seen: HashMap::new() }
    }

    /// Does `kind` refuse to be called with `count` arguments?
    fn refuses(&mut self, kind: &Function, count: usize) -> bool {
        let key = (format!("{kind:?}"), count);
        if let Some(v) = self.seen.get(&key) {
            return *v;
        }
        if self.model.is_none() {
            self.model = Model::new_empty("probe", "en", "UTC", "en").ok();
        }
        let Some(model) = self.model.as_mut() else {
            return false;
        };
        let args = vec![Node::NumberKind(0.0); count];
        let cell = CellReferenceIndex { sheet: 0, row: 1, column: 1 };
        let refused = is_wrong_count(&model.evaluate_function(kind, &args, cell));
        self.seen.insert(key, refused);
        refused
    }

    fn check(&mut self, kind: &Function, count: usize) -> Option<ArgCountProblem> {
        // Their arguments are names and bodies, not values: a row of numbers
        // says nothing about them.
        if matches!(kind, Function::Let | Function::Lambda) {
            return None;
        }
        if !self.refuses(kind, count) {
            return None;
        }
        let too_few = count == 0 || (count + 1..=count + LOOK_AHEAD).any(|n| !self.refuses(kind, n));
        // A count refused from 0 upwards everywhere would be an engine quirk,
        // not something the user typed wrong.
        if !too_few && (0..count).all(|n| self.refuses(kind, n)) {
            return None;
        }
        Some(ArgCountProblem { function: kind.to_localized_name(get_default_language()), too_many: !too_few })
    }

    /// The first offending call, outermost first, left to right (Excel stops
    /// at the first one too).
    fn walk(&mut self, node: &Node) -> Option<ArgCountProblem> {
        match node {
            Node::FunctionKind { kind, args } => {
                self.check(kind, args.len()).or_else(|| args.iter().find_map(|a| self.walk(a)))
            }
            Node::NamedFunctionKind { args, .. } => args.iter().find_map(|a| self.walk(a)),
            Node::LambdaDefKind { body, .. } => self.walk(body),
            Node::LambdaCallKind { lambda, args } => {
                self.walk(lambda).or_else(|| args.iter().find_map(|a| self.walk(a)))
            }
            Node::OpRangeKind { left, right }
            | Node::OpIntersectKind { left, right }
            | Node::OpUnionKind { left, right }
            | Node::OpConcatenateKind { left, right }
            | Node::OpSumKind { left, right, .. }
            | Node::OpProductKind { left, right, .. }
            | Node::OpPowerKind { left, right }
            | Node::CompareKind { left, right, .. } => self.walk(left).or_else(|| self.walk(right)),
            Node::UnaryKind { right, .. } => self.walk(right),
            Node::ImplicitIntersection { child, .. } | Node::SpillRangeOperator { child } => self.walk(child),
            _ => None,
        }
    }
}

impl<'a> Model<'a> {
    /// The first function call in `input` (a formula as the user typed it,
    /// with its `=`) that has too many or too few arguments, if any. Text
    /// that is not a formula, or does not parse, has none: those are entered
    /// as they are.
    pub fn argument_count_problem(&self, sheet: u32, row: i32, column: i32, input: &str) -> Option<ArgCountProblem> {
        let formula = self.formula_without_prefix(input)?;
        let sheet_name = self.workbook.worksheet(sheet).ok()?.get_name();
        let context = CellReferenceRC { sheet: sheet_name, row, column };
        let mut parser = self.parser.clone();
        let mut node = parser.parse(formula, &context);
        // The same closing-parenthesis repair as entering the formula.
        if matches!(node, Node::ParseErrorKind { .. }) {
            node = parser.parse(&format!("{formula})"), &context);
            if matches!(node, Node::ParseErrorKind { .. }) {
                return None;
            }
        }
        Prober::new().walk(&node)
    }
}
