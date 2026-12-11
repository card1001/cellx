//! Turning a parsed Power Query (M) query into a CellX data-cleaning recipe.
//!
//! A query is a chain of `let` steps. The first step(s) name the source (a
//! table of this workbook, a CSV or Excel file, a database, another query);
//! each later step must call a `Table.*` function on the step just before it.
//! Steps convert one by one into `TransformStep`s. The first step that cannot
//! be converted stops the conversion: later steps depend on its result, so
//! they are listed as not converted rather than applied to the wrong data.
//! See `docs/design/power-query.md` for the function list and the reasons.

use std::collections::HashMap;

use crate::transform::{
    AggregateFunction, AggregateSpec, ArithmeticOperator, CastType, CompareOperator,
    ConditionalRule, DatePartKind, FilterExpr, JoinKind, LetterCase, Operand, SortKey, TextExtract,
    TextMatchMode, TransformPipeline, TransformStep, TransformValue,
};

use super::m::{BinaryOp, Expr, LetBinding, SharedQuery};

/// Where a query's rows come from.
#[derive(Debug, Clone, PartialEq)]
pub enum QuerySource {
    /// `Excel.CurrentWorkbook(){[Name="Sales"]}[Content]`: a table or named
    /// range of the same workbook. A named range has no header row; a
    /// `Table.PromoteHeaders` step right after it sets `promote_headers`.
    WorkbookTable { name: String, promote_headers: bool },
    /// `Csv.Document(File.Contents("C:\…\a.csv"), [Delimiter=",", Encoding=65001])`.
    CsvFile {
        path: String,
        delimiter: Option<String>,
        encoding: Option<u32>,
        promote_headers: bool,
    },
    /// `Excel.Workbook(File.Contents("…"))` with `{[Item="Sheet1",Kind="Sheet"]}[Data]`.
    ExcelFile {
        path: String,
        item: Option<String>,
        kind: Option<String>,
        promote_headers: bool,
    },
    /// `Sql.Database("server", "db")` and similar, with the navigation record's
    /// fields (`Schema`, `Item`, …). Recorded for the import dialog; CellX
    /// connections are set up separately.
    Database {
        function: String,
        arguments: Vec<String>,
        navigation: Vec<(String, String)>,
    },
    /// Another query of the workbook.
    Query { name: String },
    /// A source CellX does not read; the M code is kept for display.
    Unsupported { code: String },
}

/// One or more M steps converted together (a merge and its expand are one).
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertedStep {
    pub names: Vec<String>,
    pub code: String,
    /// Empty for steps with no effect in CellX (`Table.Buffer`, `type any`).
    pub transforms: Vec<TransformStep>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UnconvertedStep {
    pub name: String,
    pub code: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConvertedQuery {
    pub name: String,
    pub source: QuerySource,
    /// Source steps (file, navigation, promoted headers) folded into `source`.
    pub source_steps: Vec<String>,
    pub steps: Vec<ConvertedStep>,
    /// The first step that could not be converted, if any.
    pub stopped: Option<UnconvertedStep>,
    /// Names of the steps after `stopped`, which were not converted.
    pub skipped: Vec<String>,
    /// Set when `stopped` is a pivot whose values come from the data
    /// (`List.Distinct(t[열])`, reason `NEEDS_DATA`): the caller computes them
    /// from the transforms converted so far and converts again with them in
    /// `ConvertContext::pivot_values`.
    pub pending_pivot: Option<PendingPivot>,
}

/// A pivot step waiting for its value list from the data.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingPivot {
    /// The M step name (the key for `ConvertContext::pivot_values`).
    pub step: String,
    /// The column whose distinct values (as text, in first-appearance order)
    /// become the new columns, as named after `ConvertedQuery::transforms`.
    pub column: String,
}

impl ConvertedQuery {
    /// All converted transforms in order: the recipe for the data-cleaning screen.
    pub fn transforms(&self) -> Vec<TransformStep> {
        self.steps
            .iter()
            .flat_map(|step| step.transforms.iter().cloned())
            .collect()
    }

    pub fn is_complete(&self) -> bool {
        self.stopped.is_none() && !matches!(self.source, QuerySource::Unsupported { .. })
    }
}

/// What the converter knows about the data. Without columns, steps that need
/// the column list (remove columns, unpivot other columns, merge and expand,
/// …) are reported as not converted.
#[derive(Debug, Clone, Default)]
pub struct ConvertContext {
    /// The source's columns, when known.
    pub source_columns: Option<Vec<String>>,
    /// Columns of the data sheets other queries become, by data-sheet name
    /// (`data_sheet_name`), for merges and appends.
    pub table_schemas: HashMap<String, Vec<String>>,
    /// Value lists of `Table.Pivot(t, List.Distinct(t[열]), …)` steps, by M
    /// step name, computed from the data when the query is applied.
    pub pivot_values: HashMap<String, Vec<String>>,
}

/// The data-sheet name a query becomes: characters other than letters, digits
/// and `_` turn into `_`, a leading digit gets a `q_` prefix, at most 64 bytes.
pub fn data_sheet_name(query: &str) -> String {
    let mut name: String = query
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        name = format!("q_{name}");
    }
    while name.len() > 64 {
        name.pop();
    }
    if name.is_empty() {
        "query".into()
    } else {
        name
    }
}

/// Converts one shared query.
pub fn convert_query(query: &SharedQuery, context: &ConvertContext) -> ConvertedQuery {
    let mut result = ConvertedQuery {
        name: query.name.clone(),
        source: QuerySource::Unsupported {
            code: query.code.clone(),
        },
        source_steps: Vec::new(),
        steps: Vec::new(),
        stopped: None,
        skipped: Vec::new(),
        pending_pivot: None,
    };
    let expr = match &query.expr {
        Ok(expr) => expr,
        Err(error) => {
            result.stopped = Some(UnconvertedStep {
                name: query.name.clone(),
                code: query.code.clone(),
                reason: format!("M 구문을 읽지 못했습니다: {error}"),
            });
            return result;
        }
    };
    let single;
    let (bindings, body): (&[LetBinding], &Expr) = match expr {
        Expr::Let(bindings, body) => (bindings, body),
        other => {
            single = [LetBinding {
                name: "Source".into(),
                expr: other.clone(),
                code: query.code.clone(),
            }];
            (&single, &Expr::Ident("Source".into()))
        }
    };
    let Expr::Ident(output) = body else {
        result.stopped = Some(UnconvertedStep {
            name: query.name.clone(),
            code: query.code.clone(),
            reason: "결과(in 뒤)가 단계 이름이 아닙니다".into(),
        });
        return result;
    };
    let Some(last) = bindings.iter().position(|b| &b.name == output) else {
        result.stopped = Some(UnconvertedStep {
            name: output.clone(),
            code: query.code.clone(),
            reason: "결과 단계를 찾지 못했습니다".into(),
        });
        return result;
    };
    let bindings = &bindings[..=last];

    // Source steps.
    let mut index = 0;
    let (source, used) = read_source(bindings);
    result.source = source;
    index += used;
    result.source_steps = bindings[..used].iter().map(|b| b.name.clone()).collect();

    let mut converter = Converter {
        columns: context.source_columns.clone(),
        context,
        transforms: Vec::new(),
        pending_pivot: None,
    };
    while index < bindings.len() {
        let binding = &bindings[index];
        let previous = &bindings[index - 1].name;
        let next = bindings.get(index + 1);
        match converter.step(binding, previous, next) {
            Ok((transforms, consumed)) => {
                let group = &bindings[index..index + consumed];
                result.steps.push(ConvertedStep {
                    names: group.iter().map(|b| b.name.clone()).collect(),
                    code: group
                        .iter()
                        .map(|b| b.code.as_str())
                        .collect::<Vec<_>>()
                        .join(",\n"),
                    transforms,
                });
                index += consumed;
            }
            Err(reason) => {
                result.stopped = Some(UnconvertedStep {
                    name: binding.name.clone(),
                    code: binding.code.clone(),
                    reason,
                });
                result.pending_pivot = converter.pending_pivot.take();
                result.skipped = bindings[index + 1..]
                    .iter()
                    .map(|b| b.name.clone())
                    .collect();
                break;
            }
        }
    }
    result
}

type StepResult<T> = std::result::Result<T, String>;

/// Reads the source: returns it and how many bindings it used.
fn read_source(bindings: &[LetBinding]) -> (QuerySource, usize) {
    let first = &bindings[0];
    let unsupported = || {
        (
            QuerySource::Unsupported {
                code: first.code.clone(),
            },
            1,
        )
    };
    let (mut source, mut used) = match source_expr(&first.expr, None) {
        Some(source) => (source, 1),
        None => return unsupported(),
    };
    // Navigation steps (`Source{[Item="Sheet1",Kind="Sheet"]}[Data]`) and a
    // header promotion right after a file or workbook source belong to the source.
    while let Some(binding) = bindings.get(used) {
        let previous = &bindings[used - 1].name;
        if let Some(navigated) = navigate(&binding.expr, previous, &source) {
            source = navigated;
            used += 1;
            continue;
        }
        if let Some(args) = table_call(&binding.expr, "Table.PromoteHeaders", previous) {
            if args.len() <= 1 {
                match &mut source {
                    QuerySource::CsvFile {
                        promote_headers, ..
                    }
                    | QuerySource::ExcelFile {
                        promote_headers, ..
                    }
                    | QuerySource::WorkbookTable {
                        promote_headers, ..
                    } if !*promote_headers => {
                        *promote_headers = true;
                        used += 1;
                        continue;
                    }
                    _ => {}
                }
            }
        }
        break;
    }
    (source, used)
}

fn source_expr(expr: &Expr, previous: Option<&str>) -> Option<QuerySource> {
    match expr {
        Expr::Ident(name) if Some(name.as_str()) != previous => {
            Some(QuerySource::Query { name: name.clone() })
        }
        Expr::Call(function, args) => {
            let Expr::Ident(function) = function.as_ref() else {
                return None;
            };
            match function.as_str() {
                "Csv.Document" => {
                    let path = file_contents(args.first()?)?;
                    let options = match args.get(1) {
                        Some(Expr::Record(fields)) => fields.clone(),
                        _ => Vec::new(),
                    };
                    let field =
                        |name: &str| options.iter().find(|(n, _)| n == name).map(|(_, v)| v);
                    // Column names given as a list or a table type name the
                    // columns instead of `Column1`, …; only a count is read here.
                    if matches!(args.get(1), Some(Expr::List(_)))
                        || matches!(field("Columns"), Some(e) if !matches!(e, Expr::Number(_) | Expr::Null))
                    {
                        return None;
                    }
                    let delimiter = match field("Delimiter").or(args.get(2)) {
                        Some(Expr::Text(d)) => Some(d.clone()),
                        None | Some(Expr::Null) => None,
                        // A list of field widths (fixed-width text) or a computed value.
                        Some(_) => return None,
                    };
                    let encoding = match field("Encoding").or(args.get(4)) {
                        Some(Expr::Number(n)) => Some(*n as u32),
                        _ => None,
                    };
                    Some(QuerySource::CsvFile {
                        path,
                        delimiter,
                        encoding,
                        promote_headers: false,
                    })
                }
                "Excel.Workbook" => Some(QuerySource::ExcelFile {
                    path: file_contents(args.first()?)?,
                    item: None,
                    kind: None,
                    promote_headers: false,
                }),
                f if f.ends_with(".Database")
                    || f.ends_with(".Databases")
                    || f.starts_with("Odbc.")
                    || f.starts_with("OleDb.") =>
                {
                    Some(QuerySource::Database {
                        function: f.to_string(),
                        arguments: args
                            .iter()
                            .filter_map(|a| {
                                if let Expr::Text(t) = a {
                                    Some(t.clone())
                                } else {
                                    None
                                }
                            })
                            .collect(),
                        navigation: Vec::new(),
                    })
                }
                _ => None,
            }
        }
        Expr::Field(Some(base), field) if field == "Content" => {
            // Excel.CurrentWorkbook(){[Name="T"]}[Content]
            let Expr::Item(target, key) = base.as_ref() else {
                return None;
            };
            let Expr::Call(function, args) = target.as_ref() else {
                return None;
            };
            if **function != Expr::Ident("Excel.CurrentWorkbook".into()) || !args.is_empty() {
                return None;
            }
            let fields = record_texts(key)?;
            let name = fields.iter().find(|(n, _)| n == "Name")?.1.clone();
            Some(QuerySource::WorkbookTable {
                name,
                promote_headers: false,
            })
        }
        Expr::Field(Some(base), _) | Expr::Item(base, _) => {
            // A source call navigated in the same expression.
            let inner = match base.as_ref() {
                Expr::Item(inner, _) => inner,
                other => other,
            };
            let source = source_expr(inner, previous)?;
            navigate_source(expr, &source)
        }
        _ => None,
    }
}

fn file_contents(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Call(function, args) if **function == Expr::Ident("File.Contents".into()) => {
            match args.first() {
                Some(Expr::Text(path)) => Some(path.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn record_texts(expr: &Expr) -> Option<Vec<(String, String)>> {
    let Expr::Record(fields) = expr else {
        return None;
    };
    fields
        .iter()
        .map(|(name, value)| match value {
            Expr::Text(text) => Some((name.clone(), text.clone())),
            _ => None,
        })
        .collect()
}

/// `previous{[Item="Sheet1",Kind="Sheet"]}[Data]` applied to the source so far.
fn navigate(expr: &Expr, previous: &str, source: &QuerySource) -> Option<QuerySource> {
    let (Expr::Field(Some(base), _) | Expr::Item(base, _)) = expr else {
        return None;
    };
    let root: &Expr = match base.as_ref() {
        Expr::Item(root, _) => root,
        other => other,
    };
    if *root != Expr::Ident(previous.to_string()) {
        return None;
    }
    navigate_source(expr, source)
}

fn navigate_source(expr: &Expr, source: &QuerySource) -> Option<QuerySource> {
    let (key, field) = match expr {
        Expr::Field(Some(base), field) => match base.as_ref() {
            Expr::Item(_, key) => (key.as_ref(), Some(field.as_str())),
            _ => return None,
        },
        Expr::Item(_, key) => (key.as_ref(), None),
        _ => return None,
    };
    if !matches!(field, None | Some("Data")) {
        return None;
    }
    let fields = record_texts(key)?;
    match source {
        QuerySource::ExcelFile {
            path,
            item: None,
            promote_headers,
            ..
        } => {
            let get = |n: &str| {
                fields
                    .iter()
                    .find(|(name, _)| name == n)
                    .map(|(_, v)| v.clone())
            };
            Some(QuerySource::ExcelFile {
                path: path.clone(),
                item: Some(get("Item").or_else(|| get("Name"))?),
                kind: get("Kind"),
                promote_headers: *promote_headers,
            })
        }
        QuerySource::Database {
            function,
            arguments,
            navigation,
        } => {
            let mut navigation = navigation.clone();
            navigation.extend(fields);
            Some(QuerySource::Database {
                function: function.clone(),
                arguments: arguments.clone(),
                navigation,
            })
        }
        _ => None,
    }
}

/// The arguments after the table when `expr` is `function(previous, …)`.
fn table_call<'e>(expr: &'e Expr, function: &str, previous: &str) -> Option<&'e [Expr]> {
    let Expr::Call(callee, args) = expr else {
        return None;
    };
    if **callee != Expr::Ident(function.into()) {
        return None;
    }
    match args.first() {
        Some(Expr::Ident(name)) if name == previous => Some(&args[1..]),
        _ => None,
    }
}

struct Converter<'c> {
    columns: Option<Vec<String>>,
    context: &'c ConvertContext,
    /// Transforms converted so far, to check each new step against the schema.
    transforms: Vec<TransformStep>,
    pending_pivot: Option<PendingPivot>,
}

/// The reason given for a step that needs the source's column list.
pub const NEEDS_COLUMNS: &str = "원본 열 목록을 알아야 바꿀 수 있습니다";

/// The reason given for a pivot whose value list comes from the data
/// (`List.Distinct`); applying the query computes it.
pub const NEEDS_DATA: &str = "피벗 값 목록(List.Distinct)은 적용할 때 데이터에서 계산합니다";

impl Converter<'_> {
    /// Converts the step; returns its transforms and how many bindings it used.
    fn step(
        &mut self,
        binding: &LetBinding,
        previous: &str,
        next: Option<&LetBinding>,
    ) -> StepResult<(Vec<TransformStep>, usize)> {
        let Expr::Call(callee, args) = &binding.expr else {
            return Err("Table 함수 호출이 아닙니다".into());
        };
        let Expr::Ident(function) = callee.as_ref() else {
            return Err("Table 함수 호출이 아닙니다".into());
        };
        // The editor's pivot on a non-text column first changes it to text in
        // place: `Table.Pivot(Table.TransformColumnTypes(prev, {{c, type text}}, "ko-KR"), …)`.
        let mut prefix = Vec::new();
        let rest = match args.first() {
            Some(Expr::Ident(name)) if name == previous => &args[1..],
            _ if function == "Table.Combine" => &args[..],
            Some(first)
                if function == "Table.Pivot"
                    && table_call(first, "Table.TransformColumnTypes", previous).is_some() =>
            {
                prefix = self.transform_types(
                    table_call(first, "Table.TransformColumnTypes", previous).unwrap_or_default(),
                )?;
                &args[1..]
            }
            _ => return Err(format!("바로 앞 단계({previous})가 아닌 값을 씁니다")),
        };
        let mut consumed = 1;
        let transforms = match function.as_str() {
            "Table.Buffer" => Vec::new(),
            "Table.SelectRows" => vec![self.select_rows(rest)?],
            "Table.TransformColumnTypes" => self.transform_types(rest)?,
            "Table.RenameColumns" => rename_columns(rest)?,
            "Table.SelectColumns" => vec![TransformStep::SelectColumns {
                columns: text_list(arg(rest, 0)?)?,
            }],
            "Table.RemoveColumns" => {
                let removed = text_list(arg(rest, 0)?)?;
                let columns = self.columns()?;
                for name in &removed {
                    if !columns.iter().any(|c| c.eq_ignore_ascii_case(name)) {
                        return Err(format!("열을 찾을 수 없습니다: {name}"));
                    }
                }
                let kept = columns
                    .iter()
                    .filter(|c| !removed.iter().any(|r| r.eq_ignore_ascii_case(c)))
                    .cloned()
                    .collect();
                vec![TransformStep::SelectColumns { columns: kept }]
            }
            "Table.ReorderColumns" => {
                let order = text_list(arg(rest, 0)?)?;
                if order.len() != self.columns()?.len() {
                    return Err("일부 열만 나열한 순서 바꾸기는 아직 바꿀 수 없습니다".into());
                }
                vec![TransformStep::SelectColumns { columns: order }]
            }
            "Table.Sort" => vec![TransformStep::Sort {
                keys: sort_keys(arg(rest, 0)?)?,
            }],
            "Table.FirstN" => match arg(rest, 0)? {
                Expr::Number(n) if *n >= 0.0 && n.fract() == 0.0 => {
                    vec![TransformStep::Limit { rows: *n as u64 }]
                }
                _ => return Err("행 수 대신 조건을 쓴 FirstN은 바꿀 수 없습니다".into()),
            },
            "Table.Skip" => match arg(rest, 0)? {
                Expr::Number(n) if *n >= 0.0 && n.fract() == 0.0 => {
                    vec![TransformStep::Skip { rows: *n as u64 }]
                }
                _ => return Err("행 수 대신 조건을 쓴 Skip은 바꿀 수 없습니다".into()),
            },
            "Table.AddIndexColumn" => {
                let number = |index: usize, default: f64| -> StepResult<i64> {
                    match rest.get(index) {
                        None => Ok(default as i64),
                        Some(Expr::Number(n)) if n.fract() == 0.0 && n.abs() < 9e15 => {
                            Ok(*n as i64)
                        }
                        Some(_) => Err("인덱스의 시작·증가 값은 정수여야 합니다".into()),
                    }
                };
                vec![TransformStep::AddIndex {
                    as_name: text(arg(rest, 0)?)?,
                    start: number(1, 0.0)?,
                    increment: number(2, 1.0)?,
                }]
            }
            "Table.DuplicateColumn" => {
                vec![TransformStep::DuplicateColumn {
                    column: text(arg(rest, 0)?)?,
                    as_name: text(arg(rest, 1)?)?,
                }]
            }
            "Table.TransformColumnNames" => {
                let convert: fn(&str) -> String = match arg(rest, 0)? {
                    Expr::Ident(f) if f == "Text.Upper" => |s| s.to_uppercase(),
                    Expr::Ident(f) if f == "Text.Lower" => |s| s.to_lowercase(),
                    Expr::Ident(f) if f == "Text.Trim" => |s| s.trim().to_string(),
                    _ => {
                        return Err(
                            "열 이름 변환은 Text.Upper·Text.Lower·Text.Trim만 바꿀 수 있습니다"
                                .into(),
                        )
                    }
                };
                self.columns()?
                    .iter()
                    .filter(|c| convert(c) != **c)
                    .map(|c| TransformStep::RenameColumn {
                        from: c.clone(),
                        to: convert(c),
                    })
                    .collect()
            }
            "Table.Distinct" => {
                let columns = match rest.first() {
                    Some(expr) => text_list(expr)?,
                    None => self.columns()?.to_vec(),
                };
                vec![TransformStep::RemoveDuplicates { columns }]
            }
            "Table.Group" => vec![group(rest)?],
            "Table.NestedJoin" => {
                consumed = 2;
                self.nested_join(rest, &binding.name, next)?
            }
            "Table.Unpivot" => vec![TransformStep::UnpivotColumns {
                columns: text_list(arg(rest, 0)?)?,
                name_column: text(arg(rest, 1)?)?,
                value_column: text(arg(rest, 2)?)?,
                keep_nulls: false,
            }],
            "Table.UnpivotOtherColumns" => {
                let kept = text_list(arg(rest, 0)?)?;
                let columns = self
                    .columns()?
                    .iter()
                    .filter(|c| !kept.iter().any(|k| k.eq_ignore_ascii_case(c)))
                    .cloned()
                    .collect();
                vec![TransformStep::UnpivotColumns {
                    columns,
                    name_column: text(arg(rest, 1)?)?,
                    value_column: text(arg(rest, 2)?)?,
                    keep_nulls: false,
                }]
            }
            "Table.Pivot" => {
                let mut steps = std::mem::take(&mut prefix);
                steps.push(self.pivot(rest, &binding.name, &args[0])?);
                steps
            }
            "Table.FillDown" | "Table.FillUp" => vec![TransformStep::FillDown {
                columns: text_list(arg(rest, 0)?)?,
                up: function == "Table.FillUp",
            }],
            "Table.ReplaceValue" => replace_value(rest)?,
            "Table.TransformColumns" => transform_columns(rest)?,
            "Table.AddColumn" => vec![add_column(rest)?],
            "Table.SplitColumn" => vec![split_column(rest)?],
            "Table.CombineColumns" => self.combine_columns(rest)?,
            "Table.Combine" => {
                let Expr::List(tables) = arg(rest, 0)? else {
                    return Err("표 목록이 와야 합니다".into());
                };
                match tables.first() {
                    Some(Expr::Ident(name)) if name == previous => {}
                    _ => return Err(format!("첫 표가 바로 앞 단계({previous})가 아닙니다")),
                }
                tables[1..]
                    .iter()
                    .map(|t| match t {
                        Expr::Ident(query) => Ok(TransformStep::Union {
                            table: data_sheet_name(query),
                            all: true,
                        }),
                        _ => Err("다른 쿼리 이름이 아닌 표는 덧붙일 수 없습니다".to_string()),
                    })
                    .collect::<StepResult<Vec<_>>>()?
            }
            other => return Err(format!("{other}는 아직 바꿀 수 없습니다")),
        };
        self.check(&transforms)?;
        Ok((transforms, consumed))
    }

    fn columns(&self) -> StepResult<&[String]> {
        self.columns
            .as_deref()
            .ok_or_else(|| NEEDS_COLUMNS.to_string())
    }

    /// Validates the new transforms against the schema (when known) and
    /// updates the column list.
    fn check(&mut self, transforms: &[TransformStep]) -> StepResult<()> {
        self.transforms.extend(transforms.iter().cloned());
        let Some(source) = &self.context.source_columns else {
            return Ok(());
        };
        let pipeline = TransformPipeline {
            source_table: "pq_source".into(),
            steps: self.transforms.clone(),
        };
        match pipeline.compile_with_schemas(source, &self.context.table_schemas) {
            Ok(plan) => {
                self.columns = Some(plan.output_columns);
                Ok(())
            }
            Err(error) => {
                self.transforms
                    .truncate(self.transforms.len() - transforms.len());
                Err(format!("CellX 단계로 확인하지 못했습니다: {error}"))
            }
        }
    }

    fn select_rows(&self, rest: &[Expr]) -> StepResult<TransformStep> {
        let Expr::Each(body) = arg(rest, 0)? else {
            return Err("each 조건이 아닙니다".into());
        };
        if is_remove_blank_rows(body) {
            return Ok(TransformStep::RemoveBlankRows {
                columns: Vec::new(),
            });
        }
        Ok(TransformStep::Filter {
            predicate: condition(body)?,
        })
    }

    /// `Table.Pivot(table, 값, 열, 값 열[, 집계])`; `table` is the pivot's
    /// first argument, which `List.Distinct(table[열])` must name.
    fn pivot(&mut self, rest: &[Expr], step: &str, table: &Expr) -> StepResult<TransformStep> {
        let column = text(arg(rest, 1)?)?;
        let values = match arg(rest, 0)? {
            Expr::List(_) => text_list(arg(rest, 0)?)?,
            Expr::Call(callee, inner) if **callee == Expr::Ident("List.Distinct".into()) => {
                let [Expr::Field(Some(base), distinct)] = inner.as_slice() else {
                    return Err("피벗 값의 List.Distinct는 표의 열 하나여야 합니다".into());
                };
                if **base != *table || !distinct.eq_ignore_ascii_case(&column) {
                    return Err(
                        "피벗 값의 List.Distinct는 피벗하는 표의 같은 열이어야 합니다".into(),
                    );
                }
                match self.context.pivot_values.get(step) {
                    Some(values) => values.clone(),
                    None => {
                        self.pending_pivot = Some(PendingPivot {
                            step: step.to_string(),
                            column,
                        });
                        return Err(NEEDS_DATA.into());
                    }
                }
            }
            _ => {
                return Err(
                    "피벗 값은 고정 목록이나 List.Distinct(표[열])만 바꿀 수 있습니다".into(),
                )
            }
        };
        Ok(TransformStep::PivotColumn {
            column,
            values,
            value_column: Some(text(arg(rest, 2)?)?),
            function: pivot_function(rest)?,
        })
    }

    fn transform_types(&self, rest: &[Expr]) -> StepResult<Vec<TransformStep>> {
        let Expr::List(pairs) = arg(rest, 0)? else {
            return Err("열과 형식 목록이 와야 합니다".into());
        };
        let pairs = if pairs.len() == 2 && matches!(pairs[0], Expr::Text(_)) {
            std::slice::from_ref(arg(rest, 0)?)
        } else {
            pairs
        };
        let mut steps = Vec::new();
        for pair in pairs {
            let Expr::List(items) = pair else {
                return Err("열과 형식 목록이 와야 합니다".into());
            };
            let [column, ty] = items.as_slice() else {
                return Err("열과 형식 목록이 와야 합니다".into());
            };
            let column = text(column)?;
            let Some(target) = cast_type(ty)? else {
                continue;
            };
            // A value that does not convert becomes an error cell in Power
            // Query, which loads as an empty cell; NULL is the closest.
            steps.push(TransformStep::CastColumn {
                column,
                target,
                invalid_to_null: true,
            });
        }
        Ok(steps)
    }

    fn nested_join(
        &self,
        rest: &[Expr],
        name: &str,
        next: Option<&LetBinding>,
    ) -> StepResult<Vec<TransformStep>> {
        let left = single_key(arg(rest, 0)?)?;
        let Expr::Ident(other) = arg(rest, 1)? else {
            return Err("다른 쿼리 이름이 아닌 표와는 병합할 수 없습니다".into());
        };
        let right = single_key(arg(rest, 2)?)?;
        let new_column = text(arg(rest, 3)?)?;
        let kind = match rest.get(4) {
            Some(Expr::Ident(kind)) if kind == "JoinKind.LeftOuter" => JoinKind::Left,
            Some(Expr::Ident(kind)) if kind == "JoinKind.Inner" => JoinKind::Inner,
            None => JoinKind::Left,
            Some(_) => return Err("왼쪽 외부·내부 병합만 바꿀 수 있습니다".into()),
        };
        let expand = next
            .and_then(|binding| table_call(&binding.expr, "Table.ExpandTableColumn", name))
            .filter(|args| matches!(args.first(), Some(Expr::Text(c)) if *c == new_column))
            .ok_or("병합 뒤에 표 열 확장이 없으면 바꿀 수 없습니다(중첩 표 열 없음)")?;
        let expanded = text_list(arg(expand, 1)?)?;
        let new_names = match expand.get(2) {
            Some(expr) => text_list(expr)?,
            None => expanded.clone(),
        };
        if new_names.len() != expanded.len() {
            return Err("확장할 열과 새 이름 수가 다릅니다".into());
        }
        let left_columns = self.columns()?.to_vec();
        let table = data_sheet_name(other);
        let right_columns = self
            .context
            .table_schemas
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(&table))
            .map(|(_, c)| c.clone())
            .ok_or_else(|| format!("병합할 쿼리({other})의 열 목록이 필요합니다"))?;
        let suffix = "pq";
        let mut steps = vec![TransformStep::Join {
            table,
            left_column: left,
            right_column: right,
            kind,
            suffix: suffix.into(),
        }];
        // CellX's join brings every column of the other table, renaming
        // clashes `열_pq`; keep the left columns and the expanded ones only.
        let mut selected = left_columns.clone();
        let mut renames = Vec::new();
        for (column, new_name) in expanded.iter().zip(&new_names) {
            let actual = right_columns
                .iter()
                .find(|c| c.eq_ignore_ascii_case(column))
                .ok_or_else(|| format!("병합할 쿼리에 열이 없습니다: {column}"))?;
            let output = if left_columns.iter().any(|c| c.eq_ignore_ascii_case(actual)) {
                format!("{actual}_{suffix}")
            } else {
                actual.clone()
            };
            if output != *new_name {
                renames.push(TransformStep::RenameColumn {
                    from: output.clone(),
                    to: new_name.clone(),
                });
            }
            selected.push(output);
        }
        steps.push(TransformStep::SelectColumns { columns: selected });
        steps.extend(renames);
        Ok(steps)
    }

    fn combine_columns(&self, rest: &[Expr]) -> StepResult<Vec<TransformStep>> {
        let sources = text_list(arg(rest, 0)?)?;
        let separator = match arg(rest, 1)? {
            Expr::Call(f, args) if **f == Expr::Ident("Combiner.CombineTextByDelimiter".into()) => {
                text(arg(args, 0)?)?
            }
            _ => {
                return Err(
                    "구분자로 합치기(Combiner.CombineTextByDelimiter)만 바꿀 수 있습니다".into(),
                )
            }
        };
        let as_name = text(arg(rest, 2)?)?;
        let columns = self.columns()?;
        // Power Query drops the source columns and puts the result where the first one was.
        let first = columns
            .iter()
            .position(|c| sources.iter().any(|s| s.eq_ignore_ascii_case(c)));
        let mut order = Vec::new();
        for (i, column) in columns.iter().enumerate() {
            if Some(i) == first {
                order.push(as_name.clone());
            }
            if !sources.iter().any(|s| s.eq_ignore_ascii_case(column)) {
                order.push(column.clone());
            }
        }
        Ok(vec![
            TransformStep::MergeColumns {
                columns: sources,
                as_name,
                separator,
                skip_nulls: true,
            },
            TransformStep::SelectColumns { columns: order },
        ])
    }
}

fn arg(args: &[Expr], index: usize) -> StepResult<&Expr> {
    args.get(index)
        .ok_or_else(|| "인수가 부족합니다".to_string())
}

fn text(expr: &Expr) -> StepResult<String> {
    match expr {
        Expr::Text(text) => Ok(text.clone()),
        _ => Err("텍스트 값이 와야 합니다".into()),
    }
}

/// `"A"` or `{"A", "B"}`.
fn text_list(expr: &Expr) -> StepResult<Vec<String>> {
    match expr {
        Expr::Text(text) => Ok(vec![text.clone()]),
        Expr::List(items) => items.iter().map(text).collect(),
        _ => Err("열 이름 목록이 와야 합니다".into()),
    }
}

fn single_key(expr: &Expr) -> StepResult<String> {
    let keys = text_list(expr)?;
    match keys.as_slice() {
        [key] => Ok(key.clone()),
        _ => Err("열 하나로 병합할 때만 바꿀 수 있습니다".into()),
    }
}

fn literal(expr: &Expr) -> Option<TransformValue> {
    match expr {
        Expr::Text(t) => Some(TransformValue::Text(t.clone())),
        Expr::Number(n) => Some(TransformValue::Number(*n)),
        Expr::Logical(b) => Some(TransformValue::Boolean(*b)),
        _ => None,
    }
}

/// `#date(2024, 1, 15)` → `2024-01-15`, `#datetime(2024, 1, 15, 9, 30, 0)` →
/// `2024-01-15 09:30:00`: ISO text the database reads as a date when it is
/// compared with a date column. `None` when `expr` is not one of them.
fn date_literal(expr: &Expr) -> StepResult<Option<String>> {
    let Expr::Call(callee, args) = expr else {
        return Ok(None);
    };
    let (Expr::Ident(name), Some(parts)) = (
        callee.as_ref(),
        args.iter()
            .map(|a| match a {
                Expr::Number(n) if n.fract() == 0.0 && *n >= 0.0 && *n < 10000.0 => Some(*n as u32),
                _ => None,
            })
            .collect::<Option<Vec<u32>>>(),
    ) else {
        return match callee.as_ref() {
            Expr::Ident(name) if name == "#date" || name == "#datetime" => {
                Err(format!("{name}의 인수는 정수여야 합니다"))
            }
            _ => Ok(None),
        };
    };
    let count = match name.as_str() {
        "#date" => 3,
        "#datetime" => 6,
        _ => return Ok(None),
    };
    if parts.len() != count {
        return Err(format!("{name}의 인수는 {count}개여야 합니다"));
    }
    let (year, month, day) = (parts[0], parts[1], parts[2]);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    if year == 0
        || day == 0
        || day > days
        || (count == 6 && (parts[3] > 23 || parts[4] > 59 || parts[5] > 59))
    {
        return Err(format!("{name}의 날짜가 올바르지 않습니다"));
    }
    let date = format!("{year:04}-{month:02}-{day:02}");
    Ok(Some(if count == 3 {
        date
    } else {
        format!("{date} {:02}:{:02}:{:02}", parts[3], parts[4], parts[5])
    }))
}

fn cast_type(expr: &Expr) -> StepResult<Option<CastType>> {
    let name = match expr {
        Expr::Type(name) | Expr::Ident(name) => name.as_str(),
        _ => return Err("형식이 와야 합니다".into()),
    };
    Ok(Some(match name {
        "text" | "Text.Type" => CastType::Text,
        "number" | "Number.Type" | "Decimal.Type" | "Double.Type" | "Single.Type"
        | "Currency.Type" | "Percentage.Type" => CastType::Double,
        "Int64.Type" => CastType::BigInt,
        "Int32.Type" | "Int16.Type" | "Int8.Type" | "Byte.Type" => CastType::Integer,
        "logical" | "Logical.Type" => CastType::Boolean,
        "date" | "Date.Type" => CastType::Date,
        "datetime" | "DateTime.Type" => CastType::Timestamp,
        "any" | "Any.Type" => return Ok(None),
        other => return Err(format!("{other} 형식은 CellX에 없습니다")),
    }))
}

fn rename_columns(rest: &[Expr]) -> StepResult<Vec<TransformStep>> {
    let Expr::List(pairs) = arg(rest, 0)? else {
        return Err("이름 목록이 와야 합니다".into());
    };
    let single = [arg(rest, 0)?.clone()];
    let pairs = if pairs.len() == 2 && matches!(pairs[0], Expr::Text(_)) {
        &single[..]
    } else {
        pairs
    };
    pairs
        .iter()
        .map(|pair| match pair {
            Expr::List(items) if items.len() == 2 => Ok(TransformStep::RenameColumn {
                from: text(&items[0])?,
                to: text(&items[1])?,
            }),
            _ => Err("이름 목록이 와야 합니다".into()),
        })
        .collect()
}

fn sort_keys(expr: &Expr) -> StepResult<Vec<SortKey>> {
    let Expr::List(items) = expr else {
        return Ok(vec![SortKey {
            column: text(expr)?,
            descending: false,
        }]);
    };
    let key = |item: &Expr| -> StepResult<SortKey> {
        match item {
            Expr::Text(column) => Ok(SortKey {
                column: column.clone(),
                descending: false,
            }),
            Expr::List(pair) if pair.len() == 2 => {
                let descending = match &pair[1] {
                    Expr::Ident(order) if order == "Order.Descending" => true,
                    Expr::Ident(order) if order == "Order.Ascending" => false,
                    Expr::Number(n) => *n == 1.0,
                    _ => return Err("정렬 방향을 알 수 없습니다".into()),
                };
                Ok(SortKey {
                    column: text(&pair[0])?,
                    descending,
                })
            }
            _ => Err("정렬 기준을 알 수 없습니다".into()),
        }
    };
    // `{"A", Order.Descending}` is one key, not two.
    if items.len() == 2
        && matches!(items[0], Expr::Text(_))
        && matches!(items[1], Expr::Ident(_) | Expr::Number(_))
    {
        return Ok(vec![key(expr)?]);
    }
    items.iter().map(key).collect()
}

/// `each [A] > 1 and Text.Contains([B], "x")` as a filter condition.
fn condition(expr: &Expr) -> StepResult<FilterExpr> {
    match expr {
        Expr::Binary(op @ (BinaryOp::And | BinaryOp::Or), _, _) => {
            let mut parts = Vec::new();
            flatten(expr, *op, &mut parts);
            let conditions = parts
                .into_iter()
                .map(condition)
                .collect::<StepResult<Vec<_>>>()?;
            Ok(if *op == BinaryOp::And {
                FilterExpr::And { conditions }
            } else {
                FilterExpr::Or { conditions }
            })
        }
        Expr::Not(inner) => Ok(FilterExpr::Not {
            expression: Box::new(condition(inner)?),
        }),
        Expr::Binary(op, left, right) => {
            let operator = match op {
                BinaryOp::Equal => CompareOperator::Equal,
                BinaryOp::NotEqual => CompareOperator::NotEqual,
                BinaryOp::Less => CompareOperator::LessThan,
                BinaryOp::LessEqual => CompareOperator::LessThanOrEqual,
                BinaryOp::Greater => CompareOperator::GreaterThan,
                BinaryOp::GreaterEqual => CompareOperator::GreaterThanOrEqual,
                _ => return Err("비교가 아닌 조건은 바꿀 수 없습니다".into()),
            };
            let (column, value, operator) = match (left.as_ref(), right.as_ref()) {
                (Expr::Field(None, c), value) => (c, value, operator),
                (value, Expr::Field(None, c)) => (c, value, flip(operator)),
                _ => return Err("열과 값을 비교하는 조건만 바꿀 수 있습니다".into()),
            };
            if *value == Expr::Null {
                return match operator {
                    CompareOperator::Equal => Ok(FilterExpr::IsNull {
                        column: column.clone(),
                        negated: false,
                    }),
                    CompareOperator::NotEqual => Ok(FilterExpr::IsNull {
                        column: column.clone(),
                        negated: true,
                    }),
                    _ => Err("null과 크기 비교는 바꿀 수 없습니다".into()),
                };
            }
            let value = match date_literal(value)? {
                Some(date) => TransformValue::Text(date),
                None => literal(value)
                    .ok_or("비교 값이 텍스트·숫자·논리값·날짜(#date·#datetime)가 아닙니다")?,
            };
            Ok(FilterExpr::Compare {
                column: column.clone(),
                operator,
                value,
            })
        }
        Expr::Call(function, args) => {
            let Expr::Ident(function) = function.as_ref() else {
                return Err("조건을 알 수 없습니다".into());
            };
            let mode = match function.as_str() {
                "Text.Contains" => TextMatchMode::Contains,
                "Text.StartsWith" => TextMatchMode::StartsWith,
                "Text.EndsWith" => TextMatchMode::EndsWith,
                other => return Err(format!("조건의 {other}는 아직 바꿀 수 없습니다")),
            };
            let Expr::Field(None, column) = arg(args, 0)? else {
                return Err("열의 텍스트 조건만 바꿀 수 있습니다".into());
            };
            // Power Query compares text exactly (ordinal) unless a comparer says otherwise.
            let case_sensitive = match args.get(2) {
                None => true,
                Some(Expr::Ident(c)) if c == "Comparer.OrdinalIgnoreCase" => false,
                Some(Expr::Ident(c)) if c == "Comparer.Ordinal" => true,
                Some(_) => return Err("이 비교자는 바꿀 수 없습니다".into()),
            };
            Ok(FilterExpr::TextMatch {
                column: column.clone(),
                mode,
                text: text(arg(args, 1)?)?,
                case_sensitive,
            })
        }
        Expr::Field(None, column) => Ok(FilterExpr::Compare {
            column: column.clone(),
            operator: CompareOperator::Equal,
            value: TransformValue::Boolean(true),
        }),
        _ => Err("조건을 알 수 없습니다".into()),
    }
}

fn flatten<'e>(expr: &'e Expr, op: BinaryOp, out: &mut Vec<&'e Expr>) {
    match expr {
        Expr::Binary(o, left, right) if *o == op => {
            flatten(left, op, out);
            flatten(right, op, out);
        }
        other => out.push(other),
    }
}

fn flip(operator: CompareOperator) -> CompareOperator {
    match operator {
        CompareOperator::LessThan => CompareOperator::GreaterThan,
        CompareOperator::LessThanOrEqual => CompareOperator::GreaterThanOrEqual,
        CompareOperator::GreaterThan => CompareOperator::LessThan,
        CompareOperator::GreaterThanOrEqual => CompareOperator::LessThanOrEqual,
        other => other,
    }
}

/// The editor's "Remove blank rows":
/// `not List.IsEmpty(List.RemoveMatchingItems(Record.FieldValues(_), {"", null}))`.
fn is_remove_blank_rows(expr: &Expr) -> bool {
    let call = |e: &Expr, name: &str| -> Option<Vec<Expr>> {
        match e {
            Expr::Call(f, args) if **f == Expr::Ident(name.into()) => Some(args.clone()),
            _ => None,
        }
    };
    let Expr::Not(inner) = expr else { return false };
    let Some(args) = call(inner, "List.IsEmpty") else {
        return false;
    };
    let Some(args) = args
        .first()
        .and_then(|a| call(a, "List.RemoveMatchingItems"))
    else {
        return false;
    };
    let values = args.first().and_then(|a| call(a, "Record.FieldValues"));
    values.is_some_and(|v| v == [Expr::Ident("_".into())])
        && matches!(args.get(1), Some(Expr::List(items)) if items.iter().all(|i| *i == Expr::Null || *i == Expr::Text(String::new())))
}

fn group(rest: &[Expr]) -> StepResult<TransformStep> {
    let columns = text_list(arg(rest, 0)?)?;
    if rest.len() > 2 {
        return Err("GroupKind 등 추가 인수가 있는 그룹은 바꿀 수 없습니다".into());
    }
    let Expr::List(items) = arg(rest, 1)? else {
        return Err("집계 목록이 와야 합니다".into());
    };
    let single = [arg(rest, 1)?.clone()];
    let items = if matches!(items.first(), Some(Expr::Text(_))) {
        &single[..]
    } else {
        items
    };
    let mut aggregates = Vec::new();
    for item in items {
        let Expr::List(parts) = item else {
            return Err("집계 목록이 와야 합니다".into());
        };
        let as_name = text(arg(parts, 0)?)?;
        let body = match arg(parts, 1)? {
            Expr::Each(body) => body.as_ref(),
            _ => return Err("each 집계식이 와야 합니다".into()),
        };
        let (function, column) = aggregate(body)?;
        aggregates.push(AggregateSpec {
            function,
            column,
            as_name,
        });
    }
    Ok(TransformStep::GroupBy {
        columns,
        aggregates,
    })
}

fn aggregate(body: &Expr) -> StepResult<(AggregateFunction, Option<String>)> {
    let Expr::Call(function, args) = body else {
        return Err("이 집계식은 바꿀 수 없습니다".into());
    };
    let Expr::Ident(function) = function.as_ref() else {
        return Err("이 집계식은 바꿀 수 없습니다".into());
    };
    let column = || match args.as_slice() {
        [Expr::Field(None, column)] => Ok(column.clone()),
        _ => Err(format!("{function}의 인수가 열이 아닙니다")),
    };
    Ok(match function.as_str() {
        "Table.RowCount" if args == &[Expr::Ident("_".into())] => (AggregateFunction::Count, None),
        "List.Count" => match args.as_slice() {
            [Expr::Call(inner, inner_args)] if **inner == Expr::Ident("List.Distinct".into()) => {
                match inner_args.as_slice() {
                    [Expr::Field(None, column)] => {
                        (AggregateFunction::CountDistinct, Some(column.clone()))
                    }
                    _ => return Err("List.Distinct의 인수가 열이 아닙니다".into()),
                }
            }
            _ => {
                column()?;
                (AggregateFunction::Count, None)
            }
        },
        "List.NonNullCount" => (AggregateFunction::Count, Some(column()?)),
        "List.Sum" => (AggregateFunction::Sum, Some(column()?)),
        "List.Average" => (AggregateFunction::Average, Some(column()?)),
        "List.Median" => (AggregateFunction::Median, Some(column()?)),
        "List.Min" => (AggregateFunction::Min, Some(column()?)),
        "List.Max" => (AggregateFunction::Max, Some(column()?)),
        other => return Err(format!("집계 {other}는 아직 바꿀 수 없습니다")),
    })
}

fn pivot_function(rest: &[Expr]) -> StepResult<AggregateFunction> {
    Ok(match rest.get(3) {
        None => AggregateFunction::Max,
        Some(Expr::Ident(f)) => match f.as_str() {
            "List.Sum" => AggregateFunction::Sum,
            "List.Count" => AggregateFunction::Count,
            "List.NonNullCount" => AggregateFunction::Count,
            "List.Average" => AggregateFunction::Average,
            "List.Median" => AggregateFunction::Median,
            "List.Min" => AggregateFunction::Min,
            "List.Max" => AggregateFunction::Max,
            other => return Err(format!("피벗 집계 {other}는 바꿀 수 없습니다")),
        },
        Some(_) => return Err("피벗 집계를 알 수 없습니다".into()),
    })
}

fn replace_value(rest: &[Expr]) -> StepResult<Vec<TransformStep>> {
    let old = arg(rest, 0)?;
    let new = arg(rest, 1)?;
    let columns = text_list(arg(rest, 3)?)?;
    match (arg(rest, 2)?, old, new) {
        (Expr::Ident(r), Expr::Text(find), Expr::Text(replace)) if r == "Replacer.ReplaceText" => {
            Ok(columns
                .into_iter()
                .map(|column| TransformStep::ReplaceText {
                    column,
                    find: find.clone(),
                    replace: replace.clone(),
                })
                .collect())
        }
        (Expr::Ident(r), Expr::Null, value) if r == "Replacer.ReplaceValue" => {
            let value = literal(value).ok_or("바꿀 값이 텍스트·숫자·논리값이 아닙니다")?;
            Ok(columns
                .into_iter()
                .map(|column| TransformStep::FillNulls {
                    column,
                    value: value.clone(),
                })
                .collect())
        }
        _ => Err("텍스트 일부 바꾸기와 null 채우기만 바꿀 수 있습니다".into()),
    }
}

/// A one-argument text function as written in `Table.TransformColumns`:
/// `Text.Trim` or `each Text.Start(_, 3)`.
fn column_function(expr: &Expr) -> StepResult<ColumnFunction> {
    let (name, args): (&str, &[Expr]) = match expr {
        Expr::Ident(name) => (name, &[]),
        Expr::Each(body) => match body.as_ref() {
            Expr::Call(f, args) if matches!(args.first(), Some(Expr::Ident(u)) if u == "_") => {
                match f.as_ref() {
                    Expr::Ident(name) => (name, &args[1..]),
                    _ => return Err("열 변환 함수를 알 수 없습니다".into()),
                }
            }
            _ => return Err("열 변환 함수를 알 수 없습니다".into()),
        },
        _ => return Err("열 변환 함수를 알 수 없습니다".into()),
    };
    text_function(name, args)
}

enum ColumnFunction {
    Trim,
    Case(LetterCase),
    Extract(TextExtract),
}

fn text_function(name: &str, args: &[Expr]) -> StepResult<ColumnFunction> {
    let count = |args: &[Expr]| match args.first() {
        Some(Expr::Number(n)) if *n >= 1.0 && n.fract() == 0.0 => Ok(*n as u32),
        _ => Err(format!("{name}의 글자 수가 올바르지 않습니다")),
    };
    let delimiter = |args: &[Expr]| -> StepResult<(String, bool)> {
        let delimiter = text(arg(args, 0)?)?;
        let from_end = match args.get(1) {
            None => false,
            Some(Expr::List(index)) if index.len() == 2 && index[0] == Expr::Number(0.0) => {
                match &index[1] {
                    Expr::Ident(p) if p == "RelativePosition.FromEnd" => true,
                    Expr::Ident(p) if p == "RelativePosition.FromStart" => false,
                    _ => return Err("구분자 위치를 알 수 없습니다".into()),
                }
            }
            Some(Expr::Number(n)) if *n == 0.0 => false,
            Some(_) => return Err("첫·마지막 구분자만 바꿀 수 있습니다".into()),
        };
        Ok((delimiter, from_end))
    };
    Ok(match name {
        "Text.Trim" if args.is_empty() => ColumnFunction::Trim,
        "Text.Upper" if args.is_empty() => ColumnFunction::Case(LetterCase::Upper),
        "Text.Lower" if args.is_empty() => ColumnFunction::Case(LetterCase::Lower),
        "Text.Proper" if args.is_empty() => ColumnFunction::Case(LetterCase::Proper),
        "Text.Start" => ColumnFunction::Extract(TextExtract::First {
            count: count(args)?,
        }),
        "Text.End" => ColumnFunction::Extract(TextExtract::Last {
            count: count(args)?,
        }),
        "Text.BeforeDelimiter" => {
            let (delimiter, from_end) = delimiter(args)?;
            ColumnFunction::Extract(TextExtract::Before {
                delimiter,
                from_end,
            })
        }
        "Text.AfterDelimiter" => {
            let (delimiter, from_end) = delimiter(args)?;
            ColumnFunction::Extract(TextExtract::After {
                delimiter,
                from_end,
            })
        }
        other => return Err(format!("열 변환 {other}는 아직 바꿀 수 없습니다")),
    })
}

fn transform_columns(rest: &[Expr]) -> StepResult<Vec<TransformStep>> {
    if rest.len() > 1 {
        return Err("나머지 열 변환(defaultTransformation)이 있으면 바꿀 수 없습니다".into());
    }
    let Expr::List(items) = arg(rest, 0)? else {
        return Err("열 변환 목록이 와야 합니다".into());
    };
    let single = [arg(rest, 0)?.clone()];
    let items = if matches!(items.first(), Some(Expr::Text(_))) {
        &single[..]
    } else {
        items
    };
    items
        .iter()
        .map(|item| {
            let Expr::List(parts) = item else {
                return Err("열 변환 목록이 와야 합니다".to_string());
            };
            let column = text(arg(parts, 0)?)?;
            Ok(match column_function(arg(parts, 1)?)? {
                ColumnFunction::Trim => TransformStep::TrimColumn { column },
                ColumnFunction::Case(case) => TransformStep::ChangeCase { column, case },
                ColumnFunction::Extract(extract) => TransformStep::ExtractText {
                    column,
                    extract,
                    as_name: None,
                },
            })
        })
        .collect()
}

fn operand(expr: &Expr) -> StepResult<Operand> {
    match expr {
        Expr::Field(None, name) => Ok(Operand::Column { name: name.clone() }),
        Expr::Number(value) => Ok(Operand::Number { value: *value }),
        _ => Err("계산 열은 열과 숫자의 사칙연산 하나만 바꿀 수 있습니다".into()),
    }
}

fn arithmetic(expr: &Expr) -> StepResult<(Operand, ArithmeticOperator, Operand)> {
    let Expr::Binary(op, left, right) = expr else {
        return Err("계산식을 알 수 없습니다".into());
    };
    let operator = match op {
        BinaryOp::Add => ArithmeticOperator::Add,
        BinaryOp::Subtract => ArithmeticOperator::Subtract,
        BinaryOp::Multiply => ArithmeticOperator::Multiply,
        BinaryOp::Divide => ArithmeticOperator::Divide,
        _ => return Err("계산식을 알 수 없습니다".into()),
    };
    Ok((operand(left)?, operator, operand(right)?))
}

fn add_column(rest: &[Expr]) -> StepResult<TransformStep> {
    let as_name = text(arg(rest, 0)?)?;
    let Expr::Each(body) = arg(rest, 1)? else {
        return Err("each 식이 와야 합니다".into());
    };
    match body.as_ref() {
        Expr::Binary(BinaryOp::Concat, ..) => {
            // `[a] & " " & [b]`: columns joined by one separator.
            let mut parts = Vec::new();
            flatten(body, BinaryOp::Concat, &mut parts);
            let mut columns = Vec::new();
            let mut separator: Option<&str> = None;
            let mut expect_column = true;
            for part in &parts {
                match part {
                    Expr::Field(None, column) => {
                        if !expect_column {
                            separator.get_or_insert("");
                            if separator != Some("") {
                                return Err("& 결합은 모든 열 사이에 같은 텍스트를 둘 때만 바꿀 수 있습니다".into());
                            }
                        }
                        columns.push(column.clone());
                        expect_column = false;
                    }
                    Expr::Text(text) if !expect_column && !columns.is_empty() => {
                        if *separator.get_or_insert(text.as_str()) != text.as_str() {
                            return Err("& 결합은 모든 열 사이에 같은 텍스트를 둘 때만 바꿀 수 있습니다".into());
                        }
                        expect_column = true;
                    }
                    _ => return Err("& 결합은 열과 열 사이의 텍스트만 바꿀 수 있습니다(앞뒤 텍스트·함수는 안 됨)".into()),
                }
            }
            if expect_column || columns.len() < 2 {
                return Err("& 결합은 열 두 개 이상을 이을 때만 바꿀 수 있습니다".into());
            }
            // `null & "x"` is null in Power Query: no skipping.
            Ok(TransformStep::MergeColumns {
                columns,
                as_name,
                separator: separator.unwrap_or("").to_string(),
                skip_nulls: false,
            })
        }
        Expr::Binary(..) => {
            let (left, operator, right) = arithmetic(body)?;
            Ok(TransformStep::ComputedColumn {
                as_name,
                left,
                operator,
                right,
                round: None,
            })
        }
        Expr::If(..) => {
            let mut rules = Vec::new();
            let mut current = body.as_ref();
            while let Expr::If(cond, then, other) = current {
                let value =
                    literal(then).ok_or("조건 열의 값은 텍스트·숫자·논리값만 바꿀 수 있습니다")?;
                rules.push(ConditionalRule {
                    condition: condition(cond)?,
                    value,
                });
                current = other;
            }
            let default = match current {
                Expr::Null => None,
                other => Some(
                    literal(other)
                        .ok_or("조건 열의 기본값은 텍스트·숫자·논리값만 바꿀 수 있습니다")?,
                ),
            };
            Ok(TransformStep::ConditionalColumn {
                as_name,
                rules,
                default,
            })
        }
        Expr::Call(function, args) => {
            let Expr::Ident(function) = function.as_ref() else {
                return Err("이 사용자 지정 열은 바꿀 수 없습니다".into());
            };
            if function == "Number.Round" {
                // Number.Round rounds half to even by default; CellX rounds half away from zero.
                let (Some(inner), Some(Expr::Number(digits)), Some(Expr::Ident(mode))) =
                    (args.first(), args.get(1), args.get(2))
                else {
                    return Err("Number.Round는 RoundingMode.AwayFromZero일 때만 바꿀 수 있습니다(기본은 짝수 반올림)".into());
                };
                if mode != "RoundingMode.AwayFromZero" || digits.fract() != 0.0 {
                    return Err("Number.Round는 RoundingMode.AwayFromZero일 때만 바꿀 수 있습니다(기본은 짝수 반올림)".into());
                }
                let (left, operator, right) = arithmetic(inner)?;
                return Ok(TransformStep::ComputedColumn {
                    as_name,
                    left,
                    operator,
                    right,
                    round: Some(*digits as i32),
                });
            }
            let part = match function.as_str() {
                "Date.Year" => Some(DatePartKind::Year),
                "Date.QuarterOfYear" => Some(DatePartKind::Quarter),
                "Date.Month" => Some(DatePartKind::Month),
                "Date.Day" => Some(DatePartKind::Day),
                "Time.Hour" => Some(DatePartKind::Hour),
                _ => None,
            };
            if let Some(part) = part {
                let [Expr::Field(None, column)] = args.as_slice() else {
                    return Err(format!("{function}의 인수가 열이 아닙니다"));
                };
                return Ok(TransformStep::DatePart {
                    column: column.clone(),
                    part,
                    as_name,
                });
            }
            let Some(Expr::Field(None, column)) = args.first() else {
                return Err(format!(
                    "사용자 지정 열의 {function}는 아직 바꿀 수 없습니다"
                ));
            };
            match text_function(function, &args[1..])? {
                ColumnFunction::Extract(extract) => Ok(TransformStep::ExtractText {
                    column: column.clone(),
                    extract,
                    as_name: Some(as_name),
                }),
                _ => Err(format!("새 열로 만드는 {function}는 아직 바꿀 수 없습니다")),
            }
        }
        _ => Err("이 사용자 지정 열은 바꿀 수 없습니다".into()),
    }
}

fn split_column(rest: &[Expr]) -> StepResult<TransformStep> {
    let column = text(arg(rest, 0)?)?;
    let delimiter = match arg(rest, 1)? {
        Expr::Call(f, args) if **f == Expr::Ident("Splitter.SplitTextByDelimiter".into()) => {
            if matches!(args.get(1), Some(Expr::Ident(q)) if q == "QuoteStyle.Csv") {
                return Err("따옴표를 구분하는 분할(QuoteStyle.Csv)은 바꿀 수 없습니다".into());
            }
            text(arg(args, 0)?)?
        }
        _ => {
            return Err("구분자로 나누기(Splitter.SplitTextByDelimiter)만 바꿀 수 있습니다".into())
        }
    };
    let output_columns = match arg(rest, 2)? {
        Expr::Number(n) if *n >= 1.0 && n.fract() == 0.0 => {
            (1..=*n as u32).map(|i| format!("{column}.{i}")).collect()
        }
        other => text_list(other)?,
    };
    Ok(TransformStep::SplitColumn {
        column,
        delimiter,
        output_columns,
        trim: false,
    })
}

#[cfg(test)]
mod tests {
    use super::super::m::parse_section;
    use super::*;

    fn convert(section: &str, columns: Option<&[&str]>) -> ConvertedQuery {
        let queries = parse_section(section).unwrap();
        let context = ConvertContext {
            source_columns: columns.map(|c| c.iter().map(|s| s.to_string()).collect()),
            table_schemas: HashMap::from([(
                "Products".to_string(),
                vec![
                    "ProductID".to_string(),
                    "Category".to_string(),
                    "Region".to_string(),
                ],
            )]),
            pivot_values: HashMap::from([(
                "Distinct".to_string(),
                vec!["East".to_string(), "West".to_string()],
            )]),
        };
        convert_query(&queries[0], &context)
    }

    #[test]
    fn converts_skip_index_duplicate_and_column_name_case() {
        let q = convert(
            r#"section Section1;
shared Q = let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    A = Table.Skip(Source, 3),
    B = Table.AddIndexColumn(A, "Index", 1, 2, Int64.Type),
    C = Table.DuplicateColumn(B, "Region", "Region - Copy"),
    D = Table.TransformColumnNames(C, Text.Upper)
in
    D;"#,
            Some(&["Region", "Amount"]),
        );
        assert!(q.is_complete(), "{:?}", q.stopped);
        let t = q.transforms();
        assert_eq!(t[0], TransformStep::Skip { rows: 3 });
        assert_eq!(
            t[1],
            TransformStep::AddIndex {
                as_name: "Index".into(),
                start: 1,
                increment: 2
            }
        );
        assert_eq!(
            t[2],
            TransformStep::DuplicateColumn {
                column: "Region".into(),
                as_name: "Region - Copy".into()
            }
        );
        assert_eq!(t.len(), 7, "{t:?}");
        assert_eq!(
            t[3],
            TransformStep::RenameColumn {
                from: "Region".into(),
                to: "REGION".into()
            }
        );
    }

    #[test]
    fn converts_date_comparisons_and_text_concatenation() {
        let q = convert(
            r#"section Section1;
shared Q = let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    A = Table.SelectRows(Source, each [Day] >= #date(2024, 1, 16) and #datetime(2024, 2, 29, 9, 5, 0) > [Day]),
    B = Table.AddColumn(A, "Label", each [Region] & " - " & [City] & " - " & [Day]),
    C = Table.AddColumn(B, "Key", each [Region] & [City])
in
    C;"#,
            Some(&["Region", "City", "Day"]),
        );
        assert!(q.is_complete(), "{:?}", q.stopped);
        let t = q.transforms();
        let TransformStep::Filter {
            predicate: FilterExpr::And { conditions },
        } = &t[0]
        else {
            panic!("{t:?}")
        };
        assert_eq!(
            conditions[0],
            FilterExpr::Compare {
                column: "Day".into(),
                operator: CompareOperator::GreaterThanOrEqual,
                value: TransformValue::Text("2024-01-16".into())
            }
        );
        assert_eq!(
            conditions[1],
            FilterExpr::Compare {
                column: "Day".into(),
                operator: CompareOperator::LessThan,
                value: TransformValue::Text("2024-02-29 09:05:00".into())
            }
        );
        assert_eq!(
            t[1],
            TransformStep::MergeColumns {
                columns: vec!["Region".into(), "City".into(), "Day".into()],
                as_name: "Label".into(),
                separator: " - ".into(),
                skip_nulls: false
            }
        );
        assert!(
            matches!(&t[2], TransformStep::MergeColumns { separator, .. } if separator.is_empty())
        );

        for (step, reason) in [
            (
                "Table.SelectRows(Source, each [Day] > #date(2023, 2, 29))",
                "날짜가 올바르지 않습니다",
            ),
            (
                "Table.SelectRows(Source, each [Day] > #date(2023, 2))",
                "인수는 3개",
            ),
            (
                "Table.SelectRows(Source, each [Day] > #duration(1, 0, 0, 0))",
                "날짜",
            ),
            (
                r#"Table.AddColumn(Source, "X", each "ID-" & [Region])"#,
                "앞뒤 텍스트",
            ),
            (
                r#"Table.AddColumn(Source, "X", each [Region] & " " & [City] & [Day])"#,
                "같은 텍스트",
            ),
            (
                r#"Table.AddColumn(Source, "X", each [Region] & Text.From([Day]))"#,
                "앞뒤 텍스트",
            ),
        ] {
            let q = convert(
                &format!("section Section1;\nshared Q = let\n    Source = Excel.CurrentWorkbook(){{[Name=\"Sales\"]}}[Content],\n    A = {step}\nin\n    A;"),
                Some(&["Region", "City", "Day"]),
            );
            let reason_text = &q
                .stopped
                .as_ref()
                .unwrap_or_else(|| panic!("{step}"))
                .reason;
            assert!(reason_text.contains(reason), "{step}: {reason_text}");
        }
    }

    #[test]
    fn pivot_values_from_list_distinct() {
        let section = r#"section Section1;
shared Q = let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    Kept = Table.SelectColumns(Source, {"Region", "Year", "Amount"}),
    Distinct = Table.Pivot(Kept, List.Distinct(Kept[Region]), "Region", "Amount", List.Sum),
    Typed = Table.Pivot(Table.TransformColumnTypes(Distinct, {{"Year", type text}}, "ko-KR"), List.Distinct(Table.TransformColumnTypes(Distinct, {{"Year", type text}}, "ko-KR")[Year]), "Year", "East")
in
    Typed;"#;
        // `Distinct` has values in the context; `Typed` waits for the data.
        let q = convert(section, Some(&["Region", "Year", "Amount"]));
        let t = q.transforms();
        assert_eq!(
            t[1],
            TransformStep::PivotColumn {
                column: "Region".into(),
                values: vec!["East".into(), "West".into()],
                value_column: Some("Amount".into()),
                function: AggregateFunction::Sum
            }
        );
        let stopped = q.stopped.as_ref().unwrap();
        assert_eq!(
            (stopped.name.as_str(), stopped.reason.as_str()),
            ("Typed", NEEDS_DATA)
        );
        assert_eq!(
            q.pending_pivot,
            Some(PendingPivot {
                step: "Typed".into(),
                column: "Year".into()
            })
        );

        let mut context = ConvertContext {
            source_columns: Some(vec!["Region".into(), "Year".into(), "Amount".into()]),
            ..Default::default()
        };
        let queries = parse_section(section).unwrap();
        let q = convert_query(&queries[0], &context);
        assert_eq!(
            q.stopped.as_ref().map(|s| s.name.as_str()),
            Some("Distinct")
        );
        assert_eq!(
            q.pending_pivot.as_ref().map(|p| p.column.as_str()),
            Some("Region")
        );
        context
            .pivot_values
            .insert("Distinct".into(), vec!["East".into(), "West".into()]);
        context
            .pivot_values
            .insert("Typed".into(), vec!["2024".into()]);
        let q = convert_query(&queries[0], &context);
        assert!(q.is_complete(), "{:?}", q.stopped);
        assert_eq!(q.pending_pivot, None);
        let t = q.transforms();
        assert_eq!(
            t[2],
            TransformStep::CastColumn {
                column: "Year".into(),
                target: CastType::Text,
                invalid_to_null: true
            }
        );
        assert!(
            matches!(&t[3], TransformStep::PivotColumn { column, values, function: AggregateFunction::Max, .. }
            if column == "Year" && values == &vec!["2024".to_string()])
        );

        // List.Distinct of another table or column is not the editor's pivot.
        for values in [
            "List.Distinct(Source[Region])",
            "List.Distinct(Kept[Year])",
            "List.Sort(Kept[Region])",
        ] {
            let q = convert(
                &format!("section Section1;\nshared Q = let\n    Source = Excel.CurrentWorkbook(){{[Name=\"Sales\"]}}[Content],\n    Kept = Table.SelectColumns(Source, {{\"Region\", \"Amount\"}}),\n    P = Table.Pivot(Kept, {values}, \"Region\", \"Amount\")\nin\n    P;"),
                None,
            );
            let stopped = q.stopped.as_ref().unwrap();
            assert!(
                stopped.reason != NEEDS_DATA && q.pending_pivot.is_none(),
                "{values}: {}",
                stopped.reason
            );
        }
    }

    #[test]
    fn converts_a_typical_query() {
        let q = convert(
            r#"section Section1;
shared Sales = let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    #"Changed Type" = Table.TransformColumnTypes(Source,{{"Region", type text}, {"Amount", type number}, {"Qty", Int64.Type}, {"Note", type any}}),
    #"Filtered Rows" = Table.SelectRows(#"Changed Type", each [Amount] > 100 and Text.StartsWith([Region], "Se", Comparer.OrdinalIgnoreCase)),
    #"Removed Blank Rows" = Table.SelectRows(#"Filtered Rows", each not List.IsEmpty(List.RemoveMatchingItems(Record.FieldValues(_), {"", null}))),
    #"Renamed Columns" = Table.RenameColumns(#"Removed Blank Rows",{{"Qty", "Quantity"}}),
    #"Added Custom" = Table.AddColumn(#"Renamed Columns", "Total", each [Amount] * [Quantity], type number),
    #"Added Conditional Column" = Table.AddColumn(#"Added Custom", "Size", each if [Total] >= 1000 then "Large" else if [Total] = null then "Unknown" else "Small"),
    #"Grouped Rows" = Table.Group(#"Added Conditional Column", {"Region"}, {{"Sum", each List.Sum([Total]), type number}, {"Count", each Table.RowCount(_), Int64.Type}}),
    #"Sorted Rows" = Table.Sort(#"Grouped Rows",{{"Sum", Order.Descending}})
in
    #"Sorted Rows";"#,
            Some(&["Region", "Amount", "Qty", "Note"]),
        );
        assert_eq!(
            q.source,
            QuerySource::WorkbookTable {
                name: "Sales".into(),
                promote_headers: false
            }
        );
        assert!(q.is_complete(), "{:?}", q.stopped);
        let t = q.transforms();
        assert_eq!(
            t[1],
            TransformStep::CastColumn {
                column: "Amount".into(),
                target: CastType::Double,
                invalid_to_null: true
            }
        );
        assert_eq!(
            t[2],
            TransformStep::CastColumn {
                column: "Qty".into(),
                target: CastType::BigInt,
                invalid_to_null: true
            }
        );
        assert_eq!(
            t[3],
            TransformStep::Filter {
                predicate: FilterExpr::And {
                    conditions: vec![
                        FilterExpr::Compare {
                            column: "Amount".into(),
                            operator: CompareOperator::GreaterThan,
                            value: TransformValue::Number(100.0)
                        },
                        FilterExpr::TextMatch {
                            column: "Region".into(),
                            mode: TextMatchMode::StartsWith,
                            text: "Se".into(),
                            case_sensitive: false
                        },
                    ]
                }
            }
        );
        assert_eq!(t[4], TransformStep::RemoveBlankRows { columns: vec![] });
        assert_eq!(
            t[5],
            TransformStep::RenameColumn {
                from: "Qty".into(),
                to: "Quantity".into()
            }
        );
        assert!(matches!(
            &t[6],
            TransformStep::ComputedColumn {
                operator: ArithmeticOperator::Multiply,
                ..
            }
        ));
        let TransformStep::ConditionalColumn { rules, default, .. } = &t[7] else {
            panic!("{:?}", t[7])
        };
        assert_eq!(rules.len(), 2);
        assert_eq!(*default, Some(TransformValue::Text("Small".into())));
        assert_eq!(
            t[8],
            TransformStep::GroupBy {
                columns: vec!["Region".into()],
                aggregates: vec![
                    AggregateSpec {
                        function: AggregateFunction::Sum,
                        column: Some("Total".into()),
                        as_name: "Sum".into()
                    },
                    AggregateSpec {
                        function: AggregateFunction::Count,
                        column: None,
                        as_name: "Count".into()
                    },
                ]
            }
        );
        assert_eq!(
            t[9],
            TransformStep::Sort {
                keys: vec![SortKey {
                    column: "Sum".into(),
                    descending: true
                }]
            }
        );
        assert_eq!(q.steps[0].names, ["Changed Type"]);
    }

    #[test]
    fn stops_at_the_first_unconvertible_step() {
        let q = convert(
            r#"section Section1;
shared Q = let
    Source = Csv.Document(File.Contents("C:\data\sales.csv"),[Delimiter=";", Columns=3, Encoding=65001, QuoteStyle=QuoteStyle.None]),
    #"Promoted Headers" = Table.PromoteHeaders(Source, [PromoteAllScalars=true]),
    #"Upper" = Table.TransformColumns(#"Promoted Headers",{{"Region", Text.Upper, type text}}),
    #"Added Index" = Table.RemoveRowsWithErrors(Upper, {"Region"}),
    #"Filtered" = Table.SelectRows(#"Added Index", each [Region] = "A")
in
    #"Filtered";"#,
            None,
        );
        assert_eq!(
            q.source,
            QuerySource::CsvFile {
                path: "C:\\data\\sales.csv".into(),
                delimiter: Some(";".into()),
                encoding: Some(65001),
                promote_headers: true
            }
        );
        assert_eq!(q.source_steps, ["Source", "Promoted Headers"]);
        assert_eq!(
            q.transforms(),
            [TransformStep::ChangeCase {
                column: "Region".into(),
                case: LetterCase::Upper
            }]
        );
        let stopped = q.stopped.as_ref().unwrap();
        assert_eq!(stopped.name, "Added Index");
        assert!(stopped.reason.contains("Table.RemoveRowsWithErrors"));
        assert!(stopped
            .code
            .starts_with("#\"Added Index\" = Table.RemoveRowsWithErrors"));
        assert_eq!(q.skipped, ["Filtered"]);
        assert!(!q.is_complete());
    }

    #[test]
    fn schema_dependent_steps_need_columns() {
        let section = r#"section Section1;
shared Q = let
    Source = Excel.Workbook(File.Contents("D:\book.xlsx"), null, true),
    Sheet1_Sheet = Source{[Item="Sheet1",Kind="Sheet"]}[Data],
    #"Promoted Headers" = Table.PromoteHeaders(Sheet1_Sheet, [PromoteAllScalars=true]),
    #"Removed Columns" = Table.RemoveColumns(#"Promoted Headers",{"Note"}),
    #"Unpivoted" = Table.UnpivotOtherColumns(#"Removed Columns", {"ProductID"}, "Month", "Value"),
    #"Merged" = Table.NestedJoin(Unpivoted, {"ProductID"}, Products, {"ProductID"}, "Products", JoinKind.LeftOuter),
    #"Expanded" = Table.ExpandTableColumn(Merged, "Products", {"Category", "ProductID"}, {"Products.Category", "PID"})
in
    #"Expanded";"#;
        let without = convert(section, None);
        assert_eq!(
            without.source,
            QuerySource::ExcelFile {
                path: "D:\\book.xlsx".into(),
                item: Some("Sheet1".into()),
                kind: Some("Sheet".into()),
                promote_headers: true
            }
        );
        assert_eq!(without.stopped.as_ref().unwrap().name, "Removed Columns");
        assert_eq!(without.stopped.as_ref().unwrap().reason, NEEDS_COLUMNS);

        let with = convert(section, Some(&["ProductID", "Jan", "Feb", "Note"]));
        assert!(with.is_complete(), "{:?}", with.stopped);
        let t = with.transforms();
        assert_eq!(
            t[0],
            TransformStep::SelectColumns {
                columns: vec!["ProductID".into(), "Jan".into(), "Feb".into()]
            }
        );
        assert_eq!(
            t[1],
            TransformStep::UnpivotColumns {
                columns: vec!["Jan".into(), "Feb".into()],
                name_column: "Month".into(),
                value_column: "Value".into(),
                keep_nulls: false
            }
        );
        assert!(
            matches!(&t[2], TransformStep::Join { table, kind: JoinKind::Left, .. } if table == "Products")
        );
        assert_eq!(
            t[3],
            TransformStep::SelectColumns {
                columns: ["ProductID", "Month", "Value", "Category", "ProductID_pq"]
                    .map(String::from)
                    .to_vec()
            }
        );
        assert_eq!(
            t[4],
            TransformStep::RenameColumn {
                from: "Category".into(),
                to: "Products.Category".into()
            }
        );
        assert_eq!(
            t[5],
            TransformStep::RenameColumn {
                from: "ProductID_pq".into(),
                to: "PID".into()
            }
        );
        assert_eq!(with.steps.last().unwrap().names, ["Merged", "Expanded"]);
    }

    #[test]
    fn reports_unknown_columns_and_branches() {
        let bad_column = convert(
            "section Section1; shared Q = let Source = Excel.CurrentWorkbook(){[Name=\"T\"]}[Content], F = Table.SelectRows(Source, each [Missing] = 1) in F;",
            Some(&["A"]),
        );
        assert!(bad_column
            .stopped
            .unwrap()
            .reason
            .starts_with("CellX 단계로 확인하지 못했습니다"));
        let branch = convert(
            "section Section1; shared Q = let Source = Excel.CurrentWorkbook(){[Name=\"T\"]}[Content], A = Table.FirstN(Source, 5), B = Table.FirstN(Source, 3) in B;",
            None,
        );
        assert_eq!(branch.stopped.unwrap().name, "B");
        let reference = convert("section Section1; shared Q = Other;", None);
        assert_eq!(
            reference.source,
            QuerySource::Query {
                name: "Other".into()
            }
        );
        assert!(reference.is_complete());
        let db = convert(
            "section Section1; shared Q = let Source = Sql.Database(\"srv\", \"db\"), dbo_Sales = Source{[Schema=\"dbo\",Item=\"Sales\"]}[Data] in dbo_Sales;",
            None,
        );
        assert_eq!(
            db.source,
            QuerySource::Database {
                function: "Sql.Database".into(),
                arguments: vec!["srv".into(), "db".into()],
                navigation: vec![
                    ("Schema".into(), "dbo".into()),
                    ("Item".into(), "Sales".into())
                ]
            }
        );
        let web = convert(
            "section Section1; shared Q = let Source = Web.Contents(\"https://x\") in Source;",
            None,
        );
        assert!(matches!(web.source, QuerySource::Unsupported { .. }));
        assert!(!web.is_complete());
    }

    #[test]
    fn converts_column_functions() {
        let q = convert(
            r#"section Section1;
shared Q = let
    Source = Excel.CurrentWorkbook(){[Name="T"]}[Content],
    A = Table.TransformColumns(Source, {{"Code", each Text.BeforeDelimiter(_, "-", {0, RelativePosition.FromEnd}), type text}, {"Name", Text.Trim, type text}}),
    B = Table.AddColumn(A, "Domain", each Text.AfterDelimiter([Email], "@"), type text),
    C = Table.AddColumn(B, "Year", each Date.Year([Date]), Int64.Type),
    D = Table.AddColumn(C, "Rounded", each Number.Round([Amount] / 3, 2, RoundingMode.AwayFromZero)),
    E = Table.ReplaceValue(D, "a", "b", Replacer.ReplaceText, {"Name"}),
    F = Table.ReplaceValue(E, null, 0, Replacer.ReplaceValue, {"Amount"}),
    G = Table.FillDown(F, {"Code"}),
    H = Table.SplitColumn(G, "Email", Splitter.SplitTextByDelimiter("@", QuoteStyle.None), {"User", "Host"}),
    I = Table.Pivot(H, {"2024", "2025"}, "Year", "Amount", List.Sum),
    J = Table.AddColumn(I, "Half", each Number.Round([Amount] / 2, 0))
in
    J;"#,
            None,
        );
        let t = q.transforms();
        assert_eq!(
            t[0],
            TransformStep::ExtractText {
                column: "Code".into(),
                extract: TextExtract::Before {
                    delimiter: "-".into(),
                    from_end: true
                },
                as_name: None
            }
        );
        assert_eq!(
            t[1],
            TransformStep::TrimColumn {
                column: "Name".into()
            }
        );
        assert_eq!(
            t[2],
            TransformStep::ExtractText {
                column: "Email".into(),
                extract: TextExtract::After {
                    delimiter: "@".into(),
                    from_end: false
                },
                as_name: Some("Domain".into())
            }
        );
        assert_eq!(
            t[3],
            TransformStep::DatePart {
                column: "Date".into(),
                part: DatePartKind::Year,
                as_name: "Year".into()
            }
        );
        assert!(matches!(
            t[4],
            TransformStep::ComputedColumn { round: Some(2), .. }
        ));
        assert_eq!(
            t[5],
            TransformStep::ReplaceText {
                column: "Name".into(),
                find: "a".into(),
                replace: "b".into()
            }
        );
        assert_eq!(
            t[6],
            TransformStep::FillNulls {
                column: "Amount".into(),
                value: TransformValue::Number(0.0)
            }
        );
        assert_eq!(
            t[7],
            TransformStep::FillDown {
                columns: vec!["Code".into()],
                up: false
            }
        );
        assert!(
            matches!(&t[8], TransformStep::SplitColumn { output_columns, .. } if output_columns == &["User", "Host"])
        );
        assert!(
            matches!(&t[9], TransformStep::PivotColumn { function: AggregateFunction::Sum, values, .. } if values.len() == 2)
        );
        let stopped = q.stopped.unwrap();
        assert_eq!(stopped.name, "J");
        assert!(stopped.reason.contains("AwayFromZero"));
    }

    #[test]
    fn sheet_names_for_queries() {
        assert_eq!(data_sheet_name("Sales"), "Sales");
        assert_eq!(data_sheet_name("Top Rows (2)"), "Top_Rows__2_");
        assert_eq!(data_sheet_name("2024 매출"), "q_2024_매출");
        assert!(crate::data::is_valid_table_name(&data_sheet_name(
            &"가".repeat(40)
        )));
    }
}
