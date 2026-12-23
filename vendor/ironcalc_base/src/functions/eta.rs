//! CellX: a function's name where a LAMBDA is expected (`BYROW(A1:B9,SUM)`),
//! Excel's "eta-reduced lambda". The parser reads the bare name as a variable;
//! it becomes a lambda here, in the arguments that take one. xlsx files hold it
//! as `_xleta.SUM`.

use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{NamedVariable, Node},
        types::CellReferenceIndex,
    },
    functions::Function,
    language::{get_default_language, Language},
    model::Model,
};

pub(crate) const ETA_PREFIX: &str = "_xleta.";

/// The argument of `kind` that is a function, if it takes one.
pub(crate) fn function_argument(kind: &Function, arg_count: usize) -> Option<usize> {
    let index = match kind {
        Function::Bycol | Function::Byrow => 1,
        Function::Makearray | Function::Groupby => 2,
        Function::Pivotby => 3,
        Function::Map | Function::Reduce | Function::Scan => arg_count.checked_sub(1)?,
        _ => return None,
    };
    (index < arg_count).then_some(index)
}

/// The function a bare name stands for.
pub(crate) fn eta_function(node: &Node, language: &Language) -> Option<Function> {
    let Node::NamedVariableKind { name, id: None } = node else { return None };
    let name = name.strip_prefix(ETA_PREFIX).unwrap_or(name);
    language.functions.lookup(name).or_else(|| get_default_language().functions.lookup(name))
}

/// The function's name in English without the prefixes of xlsx files.
pub(crate) fn plain_function_name(kind: &Function) -> String {
    let name = kind.to_xlsx_string();
    name.trim_start_matches("_xlfn.").trim_start_matches("_xlws.").to_string()
}

/// Writes the bare function names in a function argument as xlsx files do.
/// `bound`: the names of LET variables and LAMBDA parameters in scope.
pub(crate) fn prefix_eta_names(node: &mut Node, bound: &[String]) {
    if let Node::FunctionKind { kind: Function::Hstack | Function::Vstack, args } = node {
        args.iter_mut().for_each(|a| prefix_eta_names(a, bound));
        return;
    }
    let Some(function) = eta_function(node, get_default_language()) else { return };
    if let Node::NamedVariableKind { name, .. } = node {
        if !bound.contains(name) {
            *name = format!("{ETA_PREFIX}{}", plain_function_name(&function));
        }
    }
}

/// The parameters and the body of an eta-reduced function called with `count`
/// arguments; any other lambda is returned as it is.
pub(crate) fn expand_eta(parameters: Vec<NamedVariable>, body: Node, count: usize) -> (Vec<NamedVariable>, Node) {
    let is_eta = matches!(parameters.as_slice(), [p] if p.name == ETA_PREFIX);
    let Node::FunctionKind { kind, .. } = &body else { return (parameters, body) };
    if !is_eta {
        return (parameters, body);
    }
    let names: Vec<String> = (1..=count).map(|i| format!("{ETA_PREFIX}{i}")).collect();
    let args = names.iter().map(|name| Node::NamedVariableKind { name: name.clone(), id: None }).collect();
    let parameters = names.into_iter().map(|name| NamedVariable { name, id: None, is_optional: false }).collect();
    (parameters, Node::FunctionKind { kind: kind.clone(), args })
}

impl Model<'_> {
    /// Evaluates an argument that must be a LAMBDA or the name of a function.
    pub(crate) fn evaluate_function_argument(&mut self, node: &Node, cell: CellReferenceIndex) -> CalcResult {
        let Some(kind) = eta_function(node, self.language) else {
            return self.evaluate_node_in_context(node, cell);
        };
        let parameter = NamedVariable { name: ETA_PREFIX.to_string(), id: None, is_optional: false };
        let id = self.get_next_lambda_id();
        self.lambdas.insert(id, (vec![parameter], Node::FunctionKind { kind, args: vec![] }));
        CalcResult::Lambda(id)
    }
}
