//! CellX: the layout of `GROUPBY` and `PIVOTBY` results.
//!
//! The groups, their order, the totals and the header rows are worked out here
//! from the distinct keys and a function that gives the value of one group. The
//! calculation engine aggregates cells (`functions/groupby.rs`); CellX's data
//! sheets aggregate in SQL and use the same layout, so both give the same
//! result for the same rows.
//!
//! The arguments follow Microsoft's documentation of the two functions. What it
//! does not say (see `docs/features.md`) is marked "Excel: unconfirmed" below.

use std::cmp::Ordering;
use std::collections::HashSet;

use crate::expressions::{parser::ArrayNode, token::Error};

/// One field of a group: what it shows, and what makes it the same as another
/// (`id`: text regardless of case, blank and empty text alike).
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub id: String,
    pub value: ArrayNode,
}

impl Key {
    pub fn of(value: &ArrayNode) -> Key {
        let id = match value {
            ArrayNode::Number(n) => format!("n{:x}", (if *n == 0.0 { 0.0 } else { *n }).to_bits()),
            ArrayNode::String(s) if s.is_empty() => String::new(),
            ArrayNode::String(s) => format!("s{}", s.to_lowercase()),
            ArrayNode::Boolean(b) => format!("b{b}"),
            ArrayNode::Error(e) => format!("e{e}"),
            ArrayNode::Empty => String::new(),
        };
        Key { id, value: value.clone() }
    }
}

/// The identity of a group: the ids of its fields.
pub fn group_id(keys: &[Key]) -> String {
    let mut out = String::new();
    for k in keys {
        out.push_str(&k.id.len().to_string());
        out.push(':');
        out.push_str(&k.id);
    }
    out
}

/// `total_depth`: 0 no totals, 1 the grand total, n > 1 also the subtotals of
/// the first n − 1 fields; negative puts them before their groups.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Totals {
    pub depth: usize,
    pub top: bool,
}

impl Totals {
    /// Microsoft's page calls the default "grand totals and, where possible,
    /// subtotals", but Excel's results published for two fields without the
    /// argument (exceljet, Ablebits) have the grand total only.
    const DEFAULT: Totals = Totals { depth: 1, top: false };

    pub fn from_argument(argument: Option<f64>, fields: usize, table: bool) -> Result<Totals, Error> {
        let Some(n) = argument else { return Ok(Totals::DEFAULT) };
        let n = n.trunc();
        // Subtotals need a field below the one they total, and a hierarchy.
        if n.abs() > fields as f64 || (table && n.abs() > 1.0) || n.is_nan() {
            return Err(Error::VALUE);
        }
        Ok(Totals { depth: n.abs() as usize, top: n < 0.0 })
    }
}

/// The row fields or the column fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    pub fields: usize,
    pub totals: Totals,
    /// `sort_order`: 1-based columns, the fields first and then the values; a
    /// negative one is descending. Empty: ascending by the fields.
    pub sort: Vec<i32>,
    /// `field_relationship` 1: every combination is sorted on its own instead
    /// of within the groups of the fields before it.
    pub table: bool,
}

impl Axis {
    fn check(&self, outputs: usize) -> Result<(), Error> {
        let limit = if self.sort.len() > 1 { self.fields } else { self.fields + outputs };
        if self.sort.iter().any(|s| *s == 0 || s.unsigned_abs() as usize > limit) {
            return Err(Error::VALUE);
        }
        Ok(())
    }

    /// The value column (from 0) the axis is sorted by, and whether descending.
    fn value_sort(&self) -> Option<(usize, bool)> {
        match self.sort.as_slice() {
            [s] if s.unsigned_abs() as usize > self.fields => {
                Some((s.unsigned_abs() as usize - self.fields - 1, *s < 0))
            }
            _ => None,
        }
    }

    fn descending(&self, field: usize) -> bool {
        self.sort.contains(&-(field as i32 + 1))
    }
}

/// `field_headers`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldHeaders {
    /// The first row of the data holds the headers.
    pub in_data: bool,
    pub shown: bool,
}

impl FieldHeaders {
    /// `detected`: the first value is text and the second a number.
    /// `levels`: some axis has more than one field.
    pub fn from_argument(argument: Option<f64>, detected: bool, levels: bool) -> Result<FieldHeaders, Error> {
        let of = |in_data, shown| Ok(FieldHeaders { in_data, shown });
        match argument.map(|n| n.trunc() as i64) {
            None => of(detected, detected && levels),
            Some(0) => of(false, false),
            Some(1) => of(true, false),
            Some(2) => of(false, true),
            Some(3) => of(true, true),
            Some(_) => Err(Error::VALUE),
        }
    }
}

/// The names shown above the fields and the values.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderNames {
    pub rows: Vec<ArrayNode>,
    pub columns: Vec<ArrayNode>,
    pub values: Vec<ArrayNode>,
}

impl HeaderNames {
    /// `field_headers` 2: names for data without headers.
    pub fn generated(rows: usize, columns: usize, values: usize) -> HeaderNames {
        let names = |what: &str, n: usize| (1..=n).map(|i| ArrayNode::String(format!("{what} {i}"))).collect();
        HeaderNames {
            rows: names("Row Field", rows),
            columns: names("Column Field", columns),
            values: names("Value", values),
        }
    }
}

/// The functions of the call: one, or a vector of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Functions {
    pub count: usize,
    /// Their names, shown when the call has a vector of functions.
    pub labels: Option<Vec<ArrayNode>>,
    /// A column vector (`VSTACK`): a row of the result for each function.
    pub stacked: bool,
}

/// An element of the function argument: a function with its name, or one of the
/// names given beside the functions.
#[derive(Debug, Clone, PartialEq)]
pub enum Element<F> {
    Function(F, String),
    Value(ArrayNode),
}

/// `HSTACK` (or `VSTACK`) of parts of the function argument.
pub fn stack<F>(parts: Vec<Vec<Vec<Element<F>>>>, vertical: bool) -> Result<Vec<Vec<Element<F>>>, Error> {
    let mut out: Vec<Vec<Element<F>>> = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        if vertical || i == 0 {
            out.extend(part);
        } else if part.len() == out.len() {
            out.iter_mut().zip(part).for_each(|(row, more)| row.extend(more));
        } else {
            return Err(Error::VALUE);
        }
    }
    Ok(out)
}

/// The function argument: one function, or a row or column of them
/// (`HSTACK(SUM,AVERAGE)`), optionally with a line of names beside them
/// (`VSTACK(HSTACK(SUM,COUNT),{"Total","Orders"})`).
pub fn arrange<F>(grid: Vec<Vec<Element<F>>>) -> Result<(Vec<F>, Functions), Error> {
    let (height, width) = (grid.len(), grid.first().map_or(0, Vec::len));
    if width == 0 || grid.iter().any(|r| r.len() != width) {
        return Err(Error::VALUE);
    }
    let stacked = match (height, width) {
        (1, 1) => false,
        (1, _) if matches!(grid[0][1], Element::Function(..)) => false,
        (2, _) if grid[1].iter().all(|e| matches!(e, Element::Value(_))) => false,
        (_, 1 | 2) => true,
        _ => return Err(Error::VALUE),
    };
    let (mut functions, mut names, mut given) = (Vec::new(), Vec::new(), Vec::new());
    for (r, row) in grid.into_iter().enumerate() {
        for (c, element) in row.into_iter().enumerate() {
            match (if stacked { c } else { r }, element) {
                (0, Element::Function(f, name)) => {
                    functions.push(f);
                    names.push(ArrayNode::String(name));
                }
                (1, Element::Value(v)) => given.push(v),
                _ => return Err(Error::VALUE),
            }
        }
    }
    let labels = if !given.is_empty() {
        Some(given)
    } else {
        ((height, width) != (1, 1)).then_some(names)
    };
    let count = functions.len();
    Ok((functions, Functions { count, labels, stacked }))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub rows: Axis,
    /// `None` for `GROUPBY`.
    pub columns: Option<Axis>,
    /// Number of value columns.
    pub values: usize,
    pub functions: Functions,
    pub headers: Option<HeaderNames>,
}

/// The value asked for: the group of rows and of columns (all their fields, or
/// the first ones for a total), the function and the value column.
pub struct Asked<'a> {
    pub rows: &'a [Key],
    pub columns: &'a [Key],
    pub function: usize,
    pub value: usize,
}

/// `relative_to`: how many of the row and the column fields the second
/// argument of the function (the set `PERCENTOF` divides by) keeps.
pub fn relative_set(relative_to: u8, rows: usize, columns: usize) -> (usize, usize) {
    match relative_to {
        0 => (0, columns),
        1 => (rows, 0),
        3 => (rows, columns.saturating_sub(1)),
        4 => (rows.saturating_sub(1), columns),
        _ => (0, 0),
    }
}

/// Gives the value of a group; `None` when no row of the data is in it.
pub type Source<'a> = dyn FnMut(&Asked) -> Option<ArrayNode> + 'a;

/// One row (or column) of the result: a group, or the total of the first `len` fields.
#[derive(Debug, Clone, Copy)]
struct Line {
    group: usize,
    len: usize,
}

pub struct Layout<'a> {
    spec: &'a Spec,
    /// The (function, value column) of each result column of a group.
    outputs: Vec<(usize, usize)>,
    row_groups: Vec<Vec<Key>>,
    column_groups: Vec<Vec<Key>>,
    row_lines: Vec<Line>,
    column_lines: Vec<Line>,
}

fn rank(v: &ArrayNode) -> u8 {
    match v {
        ArrayNode::Number(_) => 0,
        ArrayNode::String(s) if s.is_empty() => 4,
        ArrayNode::String(_) => 1,
        ArrayNode::Boolean(_) => 2,
        ArrayNode::Error(_) => 3,
        ArrayNode::Empty => 4,
    }
}

/// The order of SORT: numbers, text, FALSE, TRUE, errors, and blanks last in
/// either direction.
fn compare(a: &ArrayNode, b: &ArrayNode, descending: bool) -> Ordering {
    let (ra, rb) = (rank(a), rank(b));
    if ra == 4 || rb == 4 {
        return ra.cmp(&rb);
    }
    let order = ra.cmp(&rb).then_with(|| match (a, b) {
        (ArrayNode::Number(a), ArrayNode::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (ArrayNode::String(a), ArrayNode::String(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (ArrayNode::Boolean(a), ArrayNode::Boolean(b)) => a.cmp(b),
        _ => Ordering::Equal,
    });
    if descending {
        order.reverse()
    } else {
        order
    }
}

fn blank() -> ArrayNode {
    ArrayNode::String(String::new())
}

/// The sort order of the groups `members` (indexes into `groups`), field by field.
fn sort_groups(
    axis: &Axis,
    groups: &[Vec<Key>],
    members: Vec<usize>,
    value: &mut dyn FnMut(&[Key], usize) -> ArrayNode,
) -> Vec<usize> {
    if axis.table {
        let by_value = axis.value_sort();
        let mut order: Vec<usize> = axis.sort.iter().map(|s| s.unsigned_abs() as usize - 1).filter(|f| *f < axis.fields).collect();
        order.extend((0..axis.fields).filter(|f| !axis.sort.iter().any(|s| s.unsigned_abs() as usize == f + 1)));
        let mut items: Vec<(ArrayNode, usize)> = members
            .into_iter()
            .map(|g| (by_value.map_or(ArrayNode::Empty, |(column, _)| value(&groups[g], column)), g))
            .collect();
        items.sort_by(|(va, a), (vb, b)| {
            let first = by_value.map_or(Ordering::Equal, |(_, descending)| compare(va, vb, descending));
            order.iter().fold(first, |o, f| {
                o.then_with(|| compare(&groups[*a][*f].value, &groups[*b][*f].value, axis.descending(*f)))
            })
        });
        return items.into_iter().map(|(_, g)| g).collect();
    }
    let mut out = Vec::with_capacity(members.len());
    sort_level(axis, groups, members, 0, value, &mut out);
    out
}

/// Sorts by field `level` (or by the value of its groups), then each group by the next field.
fn sort_level(
    axis: &Axis,
    groups: &[Vec<Key>],
    members: Vec<usize>,
    level: usize,
    value: &mut dyn FnMut(&[Key], usize) -> ArrayNode,
    out: &mut Vec<usize>,
) {
    if level == axis.fields {
        out.extend(members);
        return;
    }
    let by_value = axis.value_sort();
    let mut index = std::collections::HashMap::new();
    let mut parts: Vec<(ArrayNode, Vec<usize>)> = Vec::new();
    for g in members {
        let part = *index.entry(groups[g][level].id.as_str()).or_insert_with(|| {
            // Excel: unconfirmed. An outer group is placed by its own total.
            let v = by_value.map_or(ArrayNode::Empty, |(column, _)| value(&groups[g][..=level], column));
            parts.push((v, Vec::new()));
            parts.len() - 1
        });
        parts[part].1.push(g);
    }
    parts.sort_by(|(va, a), (vb, b)| {
        by_value
            .map_or(Ordering::Equal, |(_, descending)| compare(va, vb, descending))
            .then_with(|| compare(&groups[a[0]][level].value, &groups[b[0]][level].value, axis.descending(level)))
    });
    for (_, part) in parts {
        sort_level(axis, groups, part, level + 1, value, out);
    }
}

/// The lines of an axis: its groups in order with the totals between them.
fn lines(axis: &Axis, groups: &[Vec<Key>], order: &[usize]) -> Vec<Line> {
    let mut out = Vec::new();
    let Totals { depth, top } = axis.totals;
    let same = |a: usize, b: usize, len: usize| {
        groups[a][..len].iter().zip(&groups[b][..len]).all(|(x, y)| x.id == y.id)
    };
    if depth > 0 && top {
        out.push(Line { group: order[0], len: 0 });
    }
    for (i, g) in order.iter().enumerate() {
        if top {
            for len in 1..depth {
                if i == 0 || !same(order[i - 1], *g, len) {
                    out.push(Line { group: *g, len });
                }
            }
        }
        out.push(Line { group: *g, len: axis.fields });
        if !top {
            for len in (1..depth).rev() {
                if order.get(i + 1).map_or(true, |next| !same(*next, *g, len)) {
                    out.push(Line { group: *g, len });
                }
            }
        }
    }
    if depth > 0 && !top {
        out.push(Line { group: order[0], len: 0 });
    }
    out
}

/// What a line shows for `field`.
fn label(axis: &Axis, groups: &[Vec<Key>], line: Line, field: usize) -> ArrayNode {
    if field < line.len {
        return match &groups[line.group][field].value {
            ArrayNode::Empty => blank(),
            v => v.clone(),
        };
    }
    if line.len == 0 && field == 0 {
        let name = if axis.totals.depth > 1 { "Grand Total" } else { "Total" };
        return ArrayNode::String(name.to_string());
    }
    blank()
}

fn distinct(groups: Vec<Vec<Key>>) -> Vec<Vec<Key>> {
    let mut seen = HashSet::new();
    groups.into_iter().filter(|g| seen.insert(group_id(g))).collect()
}

impl<'a> Layout<'a> {
    /// `row_groups` and `column_groups`: the groups with all their fields, in
    /// the order they first occur (repeats are ignored).
    pub fn new(
        spec: &'a Spec,
        row_groups: Vec<Vec<Key>>,
        column_groups: Vec<Vec<Key>>,
        source: &mut Source,
    ) -> Result<Layout<'a>, Error> {
        let (functions, values) = (spec.functions.count, spec.values);
        let outputs: Vec<(usize, usize)> = if spec.functions.stacked || functions == 1 {
            (0..values).map(|v| (0, v)).collect()
        } else if values == 1 {
            (0..functions).map(|f| (f, 0)).collect()
        } else if functions == values {
            // Excel: unconfirmed. Each function takes its own value column.
            (0..functions).map(|f| (f, f)).collect()
        } else {
            return Err(Error::VALUE);
        };
        spec.rows.check(outputs.len())?;
        if let Some(columns) = &spec.columns {
            columns.check(outputs.len())?;
        }
        let (row_groups, column_groups) = (distinct(row_groups), distinct(column_groups));
        if row_groups.is_empty() || (spec.columns.is_some() && column_groups.is_empty()) {
            return Err(Error::CALC);
        }
        let row_order = sort_groups(&spec.rows, &row_groups, (0..row_groups.len()).collect(), &mut |rows, column| {
            let (function, value) = outputs[column];
            source(&Asked { rows, columns: &[], function, value }).unwrap_or(ArrayNode::Empty)
        });
        let row_lines = lines(&spec.rows, &row_groups, &row_order);
        let column_lines = match &spec.columns {
            None => vec![Line { group: 0, len: 0 }],
            Some(axis) => {
                let order = sort_groups(axis, &column_groups, (0..column_groups.len()).collect(), &mut |columns, column| {
                    let (function, value) = outputs[column];
                    source(&Asked { rows: &[], columns, function, value }).unwrap_or(ArrayNode::Empty)
                });
                lines(axis, &column_groups, &order)
            }
        };
        Ok(Layout { spec, outputs, row_groups, column_groups, row_lines, column_lines })
    }

    fn row_labels(&self) -> usize {
        self.spec.rows.fields + usize::from(self.spec.functions.stacked)
    }

    fn header_rows(&self) -> usize {
        let columns = self.spec.columns.as_ref().map_or(0, |c| c.fields);
        let names = self.spec.headers.is_some();
        let functions = self.spec.functions.labels.is_some() && !self.spec.functions.stacked;
        columns + usize::from(names && columns > 0) + usize::from(functions) + usize::from(names)
    }

    /// Rows and columns of the result.
    pub fn size(&self) -> (usize, usize) {
        let per_line = if self.spec.functions.stacked { self.spec.functions.count } else { 1 };
        (
            self.header_rows() + self.row_lines.len() * per_line,
            self.row_labels() + self.column_lines.len() * self.outputs.len(),
        )
    }

    pub fn render(&self, source: &mut Source) -> Vec<Vec<ArrayNode>> {
        let spec = self.spec;
        let labels = self.row_labels();
        let mut out = Vec::with_capacity(self.size().0);
        let repeated = |names: Vec<ArrayNode>| {
            (0..self.column_lines.len()).flat_map(move |_| names.clone()).collect::<Vec<_>>()
        };
        if let Some(axis) = &spec.columns {
            let width = self.column_lines.len() * self.outputs.len();
            if let Some(names) = &spec.headers {
                // Excel: unconfirmed. The names of the column fields, above the columns.
                let mut row = vec![blank(); labels + width];
                for (i, name) in names.columns.iter().enumerate().take(width) {
                    row[labels + i] = name.clone();
                }
                out.push(row);
            }
            for field in 0..axis.fields {
                let mut row = vec![blank(); labels];
                for line in &self.column_lines {
                    let l = label(axis, &self.column_groups, *line, field);
                    row.extend(self.outputs.iter().map(|_| l.clone()));
                }
                out.push(row);
            }
        }
        if let (Some(names), false) = (&spec.functions.labels, spec.functions.stacked) {
            let mut row = vec![blank(); labels];
            row.extend(repeated(self.outputs.iter().map(|(f, _)| names[*f].clone()).collect()));
            out.push(row);
        }
        if let Some(names) = &spec.headers {
            let mut row = names.rows.clone();
            row.resize(labels, blank());
            row.extend(repeated(self.outputs.iter().map(|(_, v)| names.values[*v].clone()).collect()));
            out.push(row);
        }
        let stacked = if spec.functions.stacked { spec.functions.count } else { 1 };
        for line in &self.row_lines {
            for s in 0..stacked {
                let mut row: Vec<ArrayNode> =
                    (0..spec.rows.fields).map(|f| label(&spec.rows, &self.row_groups, *line, f)).collect();
                if spec.functions.stacked {
                    row.push(spec.functions.labels.as_ref().map_or_else(blank, |l| l[s].clone()));
                }
                for column in &self.column_lines {
                    let columns = match &spec.columns {
                        Some(_) => &self.column_groups[column.group][..column.len],
                        None => &[],
                    };
                    for (f, v) in &self.outputs {
                        let asked = Asked {
                            rows: &self.row_groups[line.group][..line.len],
                            columns,
                            function: if spec.functions.stacked { s } else { *f },
                            value: *v,
                        };
                        row.push(match source(&asked) {
                            None | Some(ArrayNode::Empty) => blank(),
                            Some(v) => v,
                        });
                    }
                }
                out.push(row);
            }
        }
        out
    }
}
