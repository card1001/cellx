//! `GROUPBY` and `PIVOTBY` over the columns of one data sheet.
//!
//! `GROUPBY(orders[region], orders[amount], SUM)` becomes one DuckDB query that
//! aggregates every level the result needs with `GROUPING SETS`; only the
//! groups come back. Their order, the totals and the headers are laid out by
//! `ironcalc_base::grouping`, the code the calculation engine uses for cells,
//! so both give the same result for the same rows.

use std::collections::HashMap;

use ironcalc_base::expressions::{parser::ArrayNode, token::Error};
use ironcalc_base::grouping::{
    self, arrange, group_id, relative_set, Asked, Axis, Element, Functions, HeaderNames, Key, Layout, Spec, Totals,
};

use super::{
    colexpr, expect_value, plain_name, resolve_arg, split_top_level, statistic_sql, Arg, BridgeCall, BridgeValue,
    CallKind, CellResolver, CompiledCall, Term, DQUERY_MAX_CELLS, DQUERY_MAX_ROWS,
};
use crate::data::{quote_ident, DataStore};
use crate::error::{CellxError, Result};
use crate::value::Scalar;

pub(super) const FUNCTIONS: &[&str] = &["GROUPBY", "PIVOTBY"];

/// The functions SQL can aggregate with, as they are named in the result.
const AGGREGATES: &[&str] = &[
    "SUM", "AVERAGE", "COUNT", "COUNTA", "MAX", "MIN", "MEDIAN", "PRODUCT", "STDEV.S", "STDEV.P", "STDEV", "STDEVP",
    "VAR.S", "VAR.P", "VAR", "VARP", "PERCENTOF",
];

/// More groups than this are not read back: no layout of them fits the limits
/// of a spilled result.
const MAX_GROUPS: usize = 200_000;

/// What is needed to lay out the rows of the query.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    function: String,
    spec: Spec,
    row_fields: usize,
    column_fields: usize,
    aggregates: Vec<String>,
    /// The (function, value column) of each aggregate of the query.
    pairs: Vec<(usize, usize)>,
    relative_to: u8,
}

/// The arguments: an omitted one is an empty [`Arg`].
pub(super) fn parse_args(inner: &str, is_table: &dyn Fn(&str) -> bool) -> Result<Vec<Arg>> {
    let mut out = Vec::new();
    for text in split_top_level(inner) {
        if text.trim().is_empty() {
            out.push(Arg(vec![]));
        } else {
            out.extend(super::parse_call_args(text, is_table)?);
        }
    }
    Ok(out)
}

/// The columns of an argument: one, or `HSTACK(표[열], 표[열])`.
fn columns(f: &str, arg: &Arg, what: &str) -> Result<Vec<colexpr::ColExpr>> {
    let invalid = || CellxError::Bridge(format!("{f}: {what}에는 데이터 시트 열이나 HSTACK(표[열], 표[열])을 쓰세요"));
    match arg.0.as_slice() {
        [Term::Column { table, column }] => {
            Ok(vec![colexpr::ColExpr::Column { table: table.clone(), column: column.clone() }])
        }
        [Term::Calc(e)] => Ok(vec![(**e).clone()]),
        [Term::Function { name, args }] if plain_name(name) == "HSTACK" => {
            let mut out = Vec::new();
            for a in args {
                out.extend(columns(f, a, what)?);
            }
            if out.is_empty() {
                return Err(invalid());
            }
            Ok(out)
        }
        _ => Err(invalid()),
    }
}

fn unsupported(f: &str, text: &str) -> CellxError {
    CellxError::Bridge(format!(
        "{f}: 데이터 시트에서는 {}만 쓸 수 있습니다 ({text}). LAMBDA나 다른 함수는 셀 범위에서 쓰세요",
        AGGREGATES.join(", ")
    ))
}

/// The function argument as a grid of functions and names.
fn functions(f: &str, text: &str) -> Result<Vec<Vec<Element<String>>>> {
    let text = text.trim();
    let upper = text.to_ascii_uppercase();
    let name = upper.trim_start_matches("_XLETA.");
    if AGGREGATES.contains(&name) {
        return Ok(vec![vec![Element::Function(name.to_string(), name.to_string())]]);
    }
    let name = |s: &str| {
        let s = s.trim();
        let inner = s.strip_prefix('"')?.strip_suffix('"')?;
        Some(Element::Value(ArrayNode::String(inner.replace("\"\"", "\""))))
    };
    if let Some(inner) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
        // Names: `{"합계","건수"}` or `{"합계";"건수"}`.
        let across = split_top_level(inner);
        let grid = if across.len() > 1 { vec![across] } else { split_rows(inner) };
        return grid
            .into_iter()
            .map(|row| row.into_iter().map(|s| name(s).ok_or_else(|| unsupported(f, text))).collect())
            .collect();
    }
    if let Some(label) = name(text) {
        return Ok(vec![vec![label]]);
    }
    if let Some((stack, rest)) = plain_name(&upper).split_once('(') {
        if matches!(stack.trim(), "HSTACK" | "VSTACK") && rest.ends_with(')') {
            let inner = &text[text.find('(').unwrap_or(0) + 1..text.len() - 1];
            let parts = split_top_level(inner).into_iter().map(|p| functions(f, p)).collect::<Result<Vec<_>>>()?;
            return grouping::stack(parts, stack.trim() == "VSTACK")
                .map_err(|_| CellxError::Bridge(format!("{f}: 함수와 이름의 개수가 다릅니다")));
        }
    }
    Err(unsupported(f, text))
}

/// The rows of a one-column array constant.
fn split_rows(inner: &str) -> Vec<Vec<&str>> {
    let (mut rows, mut start, mut quoted) = (Vec::new(), 0, false);
    for (i, c) in inner.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                rows.push(vec![&inner[start..i]]);
                start = i + 1;
            }
            _ => {}
        }
    }
    rows.push(vec![&inner[start..]]);
    rows
}

struct Options<'a> {
    call: &'a BridgeCall,
    store: &'a mut DataStore,
    cells: &'a dyn CellResolver,
}

impl Options<'_> {
    fn arg(&self, index: usize) -> Option<&Arg> {
        self.call.args.get(index).filter(|a| !a.0.is_empty())
    }

    fn number(&mut self, index: usize) -> Result<Option<f64>> {
        let Some(arg) = self.arg(index).cloned() else { return Ok(None) };
        let call = self.call;
        let f = &call.function;
        let value = expect_value(resolve_arg(&arg, self.store, self.cells)?, f, index)?;
        match value {
            Scalar::Number(n) => Ok(Some(n)),
            Scalar::Bool(b) => Ok(Some(f64::from(u8::from(b)))),
            Scalar::Empty => Ok(Some(0.0)),
            other => Err(CellxError::Bridge(format!(
                "{f}의 {}번째 인수는 숫자여야 합니다 ({})",
                index + 1,
                other.display()
            ))),
        }
    }

    /// `sort_order`: a number, or `{1,-2}`.
    fn sort(&mut self, index: usize) -> Result<Vec<i32>> {
        if let Some(Arg(terms)) = self.arg(index) {
            if let [Term::Expr { text, .. }] = terms.as_slice() {
                if let Some(inner) = text.trim().strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
                    return inner
                        .split([',', ';'])
                        .map(|n| {
                            n.trim().parse::<f64>().map(|n| n.trunc() as i32).map_err(|_| {
                                CellxError::Bridge(format!("{}: 정렬 순서는 숫자여야 합니다 ({text})", self.call.function))
                            })
                        })
                        .collect();
                }
            }
        }
        Ok(self.number(index)?.map(|n| vec![n.trunc() as i32]).unwrap_or_default())
    }
}

/// The aggregate of one function over the value column `i` of the subquery.
fn aggregate_sql(function: &str, i: usize) -> String {
    match function {
        "SUM" | "PERCENTOF" => format!("COALESCE(SUM(v{i}), 0.0)"),
        "COUNTA" => format!("COUNT(CASE WHEN f{i} THEN 1 END)"),
        "PRODUCT" => format!("COALESCE(product(v{i}), 0.0)"),
        other => statistic_sql(other, &format!("v{i}"), None).0,
    }
}

pub(super) fn compile(call: &BridgeCall, store: &mut DataStore, cells: &dyn CellResolver) -> Result<CompiledCall> {
    let f = call.function.as_str();
    let pivot = f == "PIVOTBY";
    let shift = usize::from(pivot);
    let count = call.args.len();
    if count < 3 + shift || count > if pivot { 11 } else { 8 } {
        return Err(CellxError::Bridge(format!("{f}의 인수 개수가 맞지 않습니다")));
    }
    let rows = columns(f, &call.args[0], "행 필드")?;
    let cols = match call.args.get(1).filter(|a| pivot && !a.0.is_empty()) {
        Some(a) => columns(f, a, "열 필드")?,
        None => vec![],
    };
    let values = columns(f, &call.args[1 + shift], "값")?;
    let filter_index = if pivot { 9 } else { 6 };
    let filter = match call.args.get(filter_index).map(|a| a.0.as_slice()) {
        None | Some([]) => None,
        Some([Term::Calc(e)]) => Some((**e).clone()),
        Some([Term::Column { table, column }]) => {
            Some(colexpr::ColExpr::Column { table: table.clone(), column: column.clone() })
        }
        Some(_) => {
            return Err(CellxError::Bridge(format!(
                "{f}: filter_array는 같은 데이터 시트의 열로 만든 조건이어야 합니다 (예: 표[지역]=\"서울\")"
            )))
        }
    };
    let grid = match call.args[2 + shift].0.as_slice() {
        [Term::Expr { text, .. }] => functions(f, text)?,
        _ => return Err(unsupported(f, "?")),
    };
    let (aggregates, function_spec) =
        arrange(grid).map_err(|_| CellxError::Bridge(format!("{f}: 함수를 HSTACK이나 VSTACK 한 줄로 쓰세요")))?;

    let mut options = Options { call, store, cells };
    let field_headers = options.number(3 + shift)?.unwrap_or(0.0).trunc();
    let row_depth = options.number(4 + shift)?;
    let row_sort = options.sort(5 + shift)?;
    let (column_depth, column_sort) = if pivot { (options.number(7)?, options.sort(8)?) } else { (None, vec![]) };
    let last = options.number(if pivot { 10 } else { 7 })?.unwrap_or(0.0).trunc();
    let table_mode = !pivot && last == 1.0;
    if !(0.0..=3.0).contains(&field_headers) || !(0.0..=if pivot { 4.0 } else { 1.0 }).contains(&last) {
        return Err(CellxError::Bridge(format!("{f}: 인수 값이 허용 범위를 벗어났습니다")));
    }
    let depth = |argument, fields, table| {
        Totals::from_argument(argument, fields, table).map_err(|_| {
            CellxError::Bridge(format!(
                "{f}: 합계 깊이는 필드 수({fields})를 넘을 수 없고, 부분합은 계층 정렬에서만 쓸 수 있습니다"
            ))
        })
    };
    // A data sheet has its headers in the column names, never in the first row.
    let headers = match field_headers as u8 {
        2 => Some(HeaderNames::generated(rows.len(), cols.len(), values.len())),
        3 => {
            let names = |list: &[colexpr::ColExpr], what: &str| {
                let name = |(i, e): (usize, &colexpr::ColExpr)| {
                    ArrayNode::String(e.as_column().map_or_else(|| format!("{what} {}", i + 1), |(_, c)| c.to_string()))
                };
                list.iter().enumerate().map(name).collect::<Vec<_>>()
            };
            Some(HeaderNames {
                rows: names(&rows, "Row Field"),
                columns: names(&cols, "Column Field"),
                values: names(&values, "Value"),
            })
        }
        _ => None,
    };
    let spec = Spec {
        rows: Axis {
            fields: rows.len(),
            totals: depth(row_depth, rows.len(), table_mode)?,
            sort: row_sort,
            table: table_mode,
        },
        columns: if cols.is_empty() {
            None
        } else {
            Some(Axis {
                fields: cols.len(),
                totals: depth(column_depth, cols.len(), false)?,
                sort: column_sort,
                table: false,
            })
        },
        values: values.len(),
        functions: function_spec,
        headers,
    };

    // ---- SQL: one subquery row per data row, then every level of the groups.
    let all: Vec<colexpr::ColExpr> = rows.iter().chain(&cols).chain(&values).chain(&filter).cloned().collect();
    let table = colexpr::single_table(f, &all, store)?;
    let mut compiler = colexpr::RowCompiler::new(store, cells, &table);
    let mut inner: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let keys = rows.len() + cols.len();
    for (i, e) in rows.iter().chain(&cols).enumerate() {
        let key = compiler.key(f, e)?;
        inner.push(format!("{} AS k{i}, {} AS d{i}", key.id, key.shown));
        errors.extend(key.err);
    }
    for (i, e) in values.iter().enumerate() {
        let value = compiler.value(e)?;
        inner.push(format!("{} AS v{i}, {} AS f{i}", value.number, value.filled));
        errors.extend(value.err);
    }
    let condition = match &filter {
        None => String::new(),
        Some(e) => {
            let (condition, err) = compiler.condition(f, e)?;
            // A row whose condition is an error is kept, to be reported.
            let keep = err.as_ref().map(|e| format!(" OR ({e}) IS NOT NULL")).unwrap_or_default();
            errors.extend(err);
            format!(" WHERE ({condition}){keep}")
        }
    };
    let error = if errors.is_empty() { "NULL".to_string() } else { format!("COALESCE({}, NULL)", errors.join(", ")) };
    inner.push(format!("CAST({error} AS INTEGER) AS e, _rid"));

    let mut sets = Vec::new();
    for i in 0..=rows.len() {
        for j in 0..=cols.len() {
            let names: Vec<String> =
                (0..i).chain(rows.len()..rows.len() + j).map(|k| format!("k{k}")).collect();
            sets.push(format!("({})", names.join(", ")));
        }
    }
    let pairs = used_pairs(&spec.functions, values.len());
    let mut select: Vec<String> = (0..keys).map(|k| format!("GROUPING(k{k})")).collect();
    select.extend((0..keys).map(|k| format!("CAST(k{k} AS VARCHAR)")));
    select.extend((0..keys).map(|k| format!("arg_min(d{k}, _rid)")));
    select.push("COUNT(e)".into());
    select.extend(pairs.iter().map(|(a, v)| aggregate_sql(&aggregates[*a], *v)));
    let sql = format!(
        "SELECT {} FROM (SELECT {} FROM {}{condition}) AS _g GROUP BY GROUPING SETS ({})",
        select.join(", "),
        inner.join(", "),
        quote_ident(&table),
        sets.join(", ")
    );
    if sql.len() > colexpr::MAX_SQL {
        return Err(CellxError::Bridge(format!("{f}: 열 식이 너무 깁니다")));
    }
    let plan = Plan {
        function: f.to_string(),
        row_fields: rows.len(),
        column_fields: cols.len(),
        spec,
        aggregates,
        pairs,
        relative_to: if pivot { last as u8 } else { 2 },
    };
    Ok(CompiledCall {
        sql,
        params: vec![],
        tables: vec![table],
        kind: CallKind::Grouped(Box::new(plan)),
        if_empty: Scalar::Error("#CALC!".into()),
    })
}

/// The (function, value column) pairs the layout asks for.
fn used_pairs(functions: &Functions, values: usize) -> Vec<(usize, usize)> {
    let paired = !functions.stacked && functions.count > 1 && values > 1;
    (0..functions.count)
        .flat_map(|f| (0..values).map(move |v| (f, v)))
        .filter(|(f, v)| !paired || f == v)
        .collect()
}

fn to_node(v: &Scalar) -> ArrayNode {
    match v {
        Scalar::Empty => ArrayNode::Empty,
        Scalar::Number(n) => ArrayNode::Number(*n),
        Scalar::Text(s) => ArrayNode::String(s.clone()),
        Scalar::Bool(b) => ArrayNode::Boolean(*b),
        Scalar::Error(_) => ArrayNode::Error(Error::VALUE),
    }
}

fn to_scalar(v: ArrayNode) -> Scalar {
    match v {
        ArrayNode::Empty => Scalar::Empty,
        ArrayNode::Number(n) if !n.is_finite() => Scalar::Error("#NUM!".into()),
        ArrayNode::Number(n) => Scalar::Number(n),
        ArrayNode::String(s) => Scalar::Text(s),
        ArrayNode::Boolean(b) => Scalar::Bool(b),
        ArrayNode::Error(e) => Scalar::Error(e.to_string()),
    }
}

/// What an aggregate that found nothing to aggregate results in.
fn empty_result(function: &str) -> ArrayNode {
    match function {
        "MEDIAN" => ArrayNode::Error(Error::NUM),
        "SUM" | "COUNT" | "COUNTA" | "MAX" | "MIN" | "PRODUCT" => ArrayNode::Number(0.0),
        _ => ArrayNode::Error(Error::DIV),
    }
}

/// Runs the query and lays out its groups.
pub(super) fn execute(plan: &Plan, compiled: &CompiledCall, store: &DataStore) -> Result<BridgeValue> {
    let f = &plan.function;
    let too_large = |what: String| {
        CellxError::Bridge(format!(
            "{f} 결과가 {what}라 시트에 펼칠 수 없습니다(한도 {DQUERY_MAX_ROWS}행, {DQUERY_MAX_CELLS}셀). \
             값의 종류가 적은 열로 묶거나, 날짜는 YEAR·MONTH로 묶거나, filter_array로 줄이세요"
        ))
    };
    let (_, data, truncated) = store.rows_with_limits(&compiled.sql, &compiled.params, MAX_GROUPS, usize::MAX)?;
    if truncated {
        return Err(too_large(format!("그룹 {MAX_GROUPS}개 이상이")));
    }
    let (nr, keys) = (plan.row_fields, plan.row_fields + plan.column_fields);
    let mut results: HashMap<(String, String), Vec<Scalar>> = HashMap::with_capacity(data.len());
    let (mut row_groups, mut column_groups) = (Vec::new(), Vec::new());
    for mut row in data {
        let aggregates = row.split_off(3 * keys + 1);
        if matches!(row[3 * keys], Scalar::Number(n) if n > 0.0) {
            return Err(CellxError::Bridge(format!("{f}: 열 식이나 조건에 오류가 나는 행이 있습니다")));
        }
        let key = |k: usize| Key {
            id: match &row[keys + k] {
                Scalar::Text(id) => id.clone(),
                _ => String::new(),
            },
            value: to_node(&row[2 * keys + k]),
        };
        let grouped = |k: &usize| row[*k] == Scalar::Number(0.0);
        let row_keys: Vec<Key> = (0..nr).take_while(grouped).map(key).collect();
        let column_keys: Vec<Key> = (nr..keys).take_while(grouped).map(key).collect();
        results.insert((group_id(&row_keys), group_id(&column_keys)), aggregates);
        // The rows of a full row group and all columns name the groups once.
        if row_keys.len() == nr && column_keys.is_empty() {
            row_groups.push(row_keys);
        } else if row_keys.is_empty() && column_keys.len() == keys - nr {
            column_groups.push(column_keys);
        }
    }

    let index: HashMap<(usize, usize), usize> = plan.pairs.iter().enumerate().map(|(i, p)| (*p, i)).collect();
    let mut source = |asked: &Asked| -> Option<ArrayNode> {
        let i = index[&(asked.function, asked.value)];
        let part = results.get(&(group_id(asked.rows), group_id(asked.columns)))?.get(i)?;
        let function = plan.aggregates[asked.function].as_str();
        if function == "PERCENTOF" {
            let (r, c) = relative_set(plan.relative_to, asked.rows.len(), asked.columns.len());
            let all = results.get(&(group_id(&asked.rows[..r]), group_id(&asked.columns[..c])))?.get(i)?;
            return Some(match (part, all) {
                (Scalar::Number(p), Scalar::Number(a)) if *a != 0.0 => ArrayNode::Number(p / a),
                _ => ArrayNode::Error(Error::DIV),
            });
        }
        Some(match part {
            Scalar::Number(n) => ArrayNode::Number(*n),
            _ => empty_result(function),
        })
    };
    let layout = match Layout::new(&plan.spec, row_groups, column_groups, &mut source) {
        Ok(layout) => layout,
        // No rows left after the filter.
        Err(Error::CALC) => return Ok(BridgeValue::Scalar(compiled.if_empty.clone())),
        Err(_) => {
            return Err(CellxError::Bridge(format!(
                "{f}: 정렬 순서가 결과의 열 수를 넘거나, 함수의 개수가 값 열의 개수와 다릅니다"
            )))
        }
    };
    let (height, width) = layout.size();
    if height > DQUERY_MAX_ROWS || height.saturating_mul(width) > DQUERY_MAX_CELLS {
        return Err(too_large(format!("{height}행 × {width}열이")));
    }
    let rows = layout.render(&mut source);
    Ok(BridgeValue::Array(rows.into_iter().map(|r| r.into_iter().map(to_scalar).collect()).collect()))
}
