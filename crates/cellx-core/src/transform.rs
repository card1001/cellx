//! Typed, validated data-transformation pipelines.
//!
//! This module deliberately produces parameterized SQL instead of accepting raw
//! SQL fragments. The resulting plan can be reviewed before execution and reused
//! by the desktop UI, workflow runtime, and local AI tools.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::data::{is_valid_table_name, quote_ident};
use crate::error::{CellxError, Result};

/// A serializable transformation recipe stored in a CellX project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransformPipeline {
    pub source_table: String,
    pub steps: Vec<TransformStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransformStep {
    SelectColumns {
        columns: Vec<String>,
    },
    Filter {
        predicate: FilterExpr,
    },
    RenameColumn {
        from: String,
        to: String,
    },
    /// Change one column's type. A value that cannot be converted fails the
    /// run unless `invalid_to_null` is set, which turns it into NULL instead
    /// (`TRY_CAST`), so one `N/A` among millions of numbers does not stop it.
    CastColumn {
        column: String,
        target: CastType,
        #[serde(default)]
        invalid_to_null: bool,
    },
    Sort {
        keys: Vec<SortKey>,
    },
    Limit {
        rows: u64,
    },
    /// Drop the first `rows` rows (Power Query `Table.Skip`).
    Skip {
        rows: u64,
    },
    /// Add a running number column in source row order (Power Query "Add index
    /// column"): the first row gets `start`, each next row adds `increment`.
    AddIndex {
        as_name: String,
        start: i64,
        increment: i64,
    },
    /// Copy one column under a new name (Power Query "Duplicate column").
    DuplicateColumn {
        column: String,
        as_name: String,
    },
    Join {
        table: String,
        left_column: String,
        right_column: String,
        kind: JoinKind,
        suffix: String,
    },
    /// Append rows from another table with the same visible schema.
    Union {
        table: String,
        all: bool,
    },
    /// Add a deterministic window expression as a new output column.
    Window {
        function: WindowFunction,
        column: Option<String>,
        partition_by: Vec<String>,
        order_by: Vec<SortKey>,
        offset: u32,
        as_name: String,
    },
    GroupBy {
        columns: Vec<String>,
        aggregates: Vec<AggregateSpec>,
    },
    /// Keep the first row (lowest stable row ID) for each selected key.
    RemoveDuplicates {
        columns: Vec<String>,
    },
    /// Replace NULL values in one column with a typed, parameterized value.
    FillNulls {
        column: String,
        value: TransformValue,
    },
    /// Remove leading and trailing whitespace from text values in one column.
    TrimColumn {
        column: String,
    },
    /// Change the letter case of text values in one column, like Excel's
    /// UPPER, LOWER and PROPER (Power Query "Format").
    ChangeCase {
        column: String,
        case: LetterCase,
    },
    /// Keep part of each text value: the first or last characters, or the text
    /// before or after a delimiter (Excel LEFT, RIGHT, TEXTBEFORE, TEXTAFTER;
    /// Power Query "Extract"). With `as_name` the part goes into a new column
    /// and the source column stays; without it the column is replaced.
    ExtractText {
        column: String,
        extract: TextExtract,
        #[serde(default)]
        as_name: Option<String>,
    },
    /// Fill empty (NULL) values with the nearest value above in row order,
    /// or below with `up` (Power Query "Fill down/up"). For reports where a
    /// group label is only on the group's first row.
    FillDown {
        columns: Vec<String>,
        #[serde(default)]
        up: bool,
    },
    /// Drop rows whose checked columns are all empty: NULL, or text that is
    /// empty or only whitespace (Power Query "Remove blank rows"). No columns
    /// means every column. For separator lines in imported reports and CSVs.
    RemoveBlankRows {
        #[serde(default)]
        columns: Vec<String>,
    },
    /// Replace literal text occurrences in one column using bound parameters.
    ReplaceText {
        column: String,
        find: String,
        replace: String,
    },
    /// Replace one text column with multiple delimiter-separated output columns.
    SplitColumn {
        column: String,
        delimiter: String,
        output_columns: Vec<String>,
        trim: bool,
    },
    /// Concatenate two or more columns into a new text column.
    MergeColumns {
        columns: Vec<String>,
        as_name: String,
        separator: String,
        skip_nulls: bool,
    },
    /// Turn columns into rows ("unpivot"): each source row becomes one row per
    /// listed column holding that column's name and value. The other columns
    /// repeat on every output row. Rows whose value is NULL are dropped unless
    /// `keep_nulls` is set, as Power Query's "Unpivot columns" does.
    UnpivotColumns {
        columns: Vec<String>,
        name_column: String,
        value_column: String,
        #[serde(default)]
        keep_nulls: bool,
    },
    /// Turn the values of one column into columns ("pivot", the reverse of
    /// unpivot; Power Query's "Pivot column", an Excel pivot's column labels).
    /// Rows are grouped by every other column (except `value_column`); each
    /// listed value becomes a column holding `function` over `value_column`
    /// for the group's rows with that value (row count when `value_column`
    /// is absent). Values are compared as text. Rows whose pivot value is not
    /// listed are left out. Output rows keep the order of each group's first
    /// source row.
    PivotColumn {
        column: String,
        values: Vec<String>,
        value_column: Option<String>,
        function: AggregateFunction,
    },
    /// Add a column with one part of a date or date-time column (year, month,
    /// …), typically as a grouping key before an aggregate. Text in a date
    /// format is read as a date; values that are not dates give NULL.
    DatePart {
        column: String,
        part: DatePartKind,
        as_name: String,
    },
    /// Add a column whose value depends on conditions, like Excel's IF/IFS or
    /// Power Query's "Conditional column": the first rule whose condition
    /// holds gives the value; a row no rule matches gets `default` (NULL when
    /// absent). Conditions are the same as the filter step's.
    ConditionalColumn {
        as_name: String,
        rules: Vec<ConditionalRule>,
        #[serde(default)]
        default: Option<TransformValue>,
    },
    /// Add a column computed from two operands, each a column or a number,
    /// like an Excel formula `=B2*C2` (Power Query "Custom column" or
    /// "Standard"). Values are read as numbers (DOUBLE, as in Excel); text
    /// that is not a number, NULL, division by zero and overflow give NULL. With
    /// `round` the result is rounded half away from zero to that many decimal
    /// places (negative rounds to tens, hundreds, …), like Excel's ROUND.
    ComputedColumn {
        as_name: String,
        left: Operand,
        operator: ArithmeticOperator,
        right: Operand,
        #[serde(default)]
        round: Option<i32>,
    },
    /// The user's own SELECT (`docs/design/sql-editor.md` 4.3): the previous
    /// steps' result is the CTE `input` (it hides a data sheet of that name
    /// inside the step). `tables` are the other data sheets the statement
    /// reads, as the read-only check found them when the step was saved; they
    /// order automatic reports and keep the result off its inputs. Planning
    /// checks the statement again and uses what it finds. The step's rows get
    /// a new row number in the statement's output order (its `ORDER BY`, or
    /// DuckDB's insertion order), and it cannot run incrementally.
    Sql {
        sql: String,
        #[serde(default)]
        tables: Vec<String>,
    },
}

/// One side of a computed column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Operand {
    Column { name: String },
    Number { value: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArithmeticOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl Operand {
    /// A DOUBLE expression for the operand. Numbers are written as literals
    /// (a finite f64 prints as plain digits and exponent), so the step binds
    /// no parameters.
    fn sql(&self, columns: &[String]) -> Result<String> {
        match self {
            Self::Column { name } => {
                let index = find_column(columns, name)?;
                // Text such as " 12.5 " reads as a number; anything else is NULL.
                Ok(format!(
                    "TRY_CAST(trim(CAST({} AS VARCHAR)) AS DOUBLE)",
                    quote_ident(&columns[index])
                ))
            }
            Self::Number { value } if value.is_finite() => Ok(format!("CAST({value:?} AS DOUBLE)")),
            Self::Number { .. } => Err(CellxError::Bridge(
                "계산 열의 숫자가 올바르지 않습니다".into(),
            )),
        }
    }
}

impl ArithmeticOperator {
    fn sql(self, left: &str, right: &str) -> String {
        match self {
            Self::Add => format!("({left} + {right})"),
            Self::Subtract => format!("({left} - {right})"),
            Self::Multiply => format!("({left} * {right})"),
            Self::Divide => format!("({left} / NULLIF({right}, 0))"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConditionalRule {
    pub condition: FilterExpr,
    pub value: TransformValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatePartKind {
    Year,
    Quarter,
    Month,
    Day,
    /// Day of the week as Excel's WEEKDAY returns it by default: Sunday = 1 … Saturday = 7.
    Weekday,
    /// ISO 8601 week number (weeks start on Monday; week 1 holds the first Thursday).
    IsoWeek,
    /// Year and month as text, `2025-03`, which sorts in date order.
    YearMonth,
    Hour,
}

impl DatePartKind {
    fn sql(self, timestamp: &str) -> String {
        match self {
            Self::Year => format!("year({timestamp})"),
            Self::Quarter => format!("quarter({timestamp})"),
            Self::Month => format!("month({timestamp})"),
            Self::Day => format!("day({timestamp})"),
            Self::Weekday => format!("(dayofweek({timestamp}) + 1)"),
            Self::IsoWeek => format!("week({timestamp})"),
            Self::YearMonth => format!("strftime({timestamp}, '%Y-%m')"),
            Self::Hour => format!("hour({timestamp})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FilterExpr {
    Compare {
        column: String,
        operator: CompareOperator,
        value: TransformValue,
    },
    IsNull {
        column: String,
        negated: bool,
    },
    /// Part of a text: the column's value (as text) contains, starts with or
    /// ends with `text`. Case is ignored unless `case_sensitive`. NULL never
    /// matches, except that it counts as "does not contain".
    TextMatch {
        column: String,
        mode: TextMatchMode,
        text: String,
        #[serde(default)]
        case_sensitive: bool,
    },
    And {
        conditions: Vec<FilterExpr>,
    },
    Or {
        conditions: Vec<FilterExpr>,
    },
    Not {
        expression: Box<FilterExpr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOperator {
    Equal,
    NotEqual,
    GreaterThan,
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
}

impl CompareOperator {
    fn sql(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::NotEqual => "<>",
            Self::GreaterThan => ">",
            Self::GreaterThanOrEqual => ">=",
            Self::LessThan => "<",
            Self::LessThanOrEqual => "<=",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LetterCase {
    Upper,
    Lower,
    /// First letter of each word upper case, the rest lower case. As in
    /// Excel's PROPER, a word is a run of letters: any other character
    /// (space, digit, `-`, `'`) starts a new word, so `o'neil 2nd-floor`
    /// becomes `O'Neil 2Nd-Floor`.
    Proper,
}

impl LetterCase {
    fn sql(self, value: &str) -> String {
        match self {
            LetterCase::Upper => format!("upper({value})"),
            LetterCase::Lower => format!("lower({value})"),
            // Split into runs of letters and runs of other characters, then
            // upper-case each run's first character (a no-op for non-letters).
            // One regex pass per value keeps it fast on millions of rows.
            LetterCase::Proper => format!(
                "array_to_string(list_transform(regexp_extract_all(lower({value}), '\\p{{L}}+|\\P{{L}}+'), lambda w: upper(w[1]) || w[2:]), '')"
            ),
        }
    }
}

/// Which part of a text the extract step keeps. Counts are in characters, so
/// `서울시` is three. Delimiters are matched exactly (case-sensitive), as in
/// Excel's TEXTBEFORE and TEXTAFTER.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TextExtract {
    /// The first `count` characters (LEFT).
    First { count: u32 },
    /// The last `count` characters (RIGHT).
    Last { count: u32 },
    /// The text before the first delimiter, or the last one with `from_end`
    /// (TEXTBEFORE with instance 1 or -1). NULL when the delimiter is absent,
    /// where Excel gives #N/A.
    Before {
        delimiter: String,
        #[serde(default)]
        from_end: bool,
    },
    /// The text after the first (or last) delimiter (TEXTAFTER).
    After {
        delimiter: String,
        #[serde(default)]
        from_end: bool,
    },
}

impl TextExtract {
    /// SQL for the part of `value` (a VARCHAR expression without
    /// placeholders) and the parameters its placeholders take, in order.
    fn sql(&self, value: &str) -> Result<(String, Vec<TransformValue>)> {
        let delimiter = |delimiter: &str| {
            if delimiter.is_empty() {
                Err(CellxError::Bridge("추출 구분자를 입력하세요".into()))
            } else {
                Ok(TransformValue::Text(delimiter.to_string()))
            }
        };
        Ok(match self {
            Self::First { count } | Self::Last { count } if *count == 0 => {
                return Err(CellxError::Bridge("추출할 글자 수는 1 이상이어야 합니다".into()));
            }
            Self::First { count } => (format!("left({value}, {count})"), vec![]),
            Self::Last { count } => (format!("right({value}, {count})"), vec![]),
            Self::Before { delimiter: d, from_end: false } => (
                format!("CASE WHEN instr({value}, ?) > 0 THEN substr({value}, 1, instr({value}, ?) - 1) END"),
                vec![delimiter(d)?; 2],
            ),
            Self::After { delimiter: d, from_end: false } => (
                format!("CASE WHEN instr({value}, ?) > 0 THEN substr({value}, instr({value}, ?) + length(?)) END"),
                vec![delimiter(d)?; 3],
            ),
            // The last occurrence starts at length(v) - instr(reverse(v), reverse(d)) - length(d) + 2.
            Self::Before { delimiter: d, from_end: true } => (
                format!(
                    "CASE WHEN instr({value}, ?) > 0 THEN substr({value}, 1, length({value}) - instr(reverse({value}), reverse(?)) - length(?) + 1) END"
                ),
                vec![delimiter(d)?; 3],
            ),
            Self::After { delimiter: d, from_end: true } => (
                format!(
                    "CASE WHEN instr({value}, ?) > 0 THEN substr({value}, length({value}) - instr(reverse({value}), reverse(?)) + 2) END"
                ),
                vec![delimiter(d)?; 2],
            ),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextMatchMode {
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
}

/// Values are always bound as parameters; they are never interpolated into SQL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum TransformValue {
    Text(String),
    Number(f64),
    Boolean(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastType {
    Text,
    Integer,
    BigInt,
    Double,
    Boolean,
    Date,
    Timestamp,
}

impl CastType {
    fn sql(self) -> &'static str {
        match self {
            Self::Text => "VARCHAR",
            Self::Integer => "INTEGER",
            Self::BigInt => "BIGINT",
            Self::Double => "DOUBLE",
            Self::Boolean => "BOOLEAN",
            Self::Date => "DATE",
            Self::Timestamp => "TIMESTAMP",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortKey {
    pub column: String,
    pub descending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinKind {
    Inner,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowFunction {
    RowNumber,
    Rank,
    DenseRank,
    Lag,
    Lead,
    RunningSum,
    MovingAverage,
    /// The value divided by the total of its partition, or of every row without one
    /// (Excel pivot "% of Grand Total" / "% of Parent Total"). A fraction: 0.25 is 25 %.
    /// Needs no ordering; an empty value or a zero total gives NULL.
    PercentOfTotal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggregateFunction {
    Count,
    /// Distinct non-empty values (Excel pivot "Distinct Count"); NULLs are not counted.
    CountDistinct,
    Sum,
    Average,
    /// Middle value, the mean of the two middle values for an even count (Excel MEDIAN); NULLs are skipped.
    Median,
    Min,
    Max,
}

impl AggregateFunction {
    /// The SQL aggregate over an already quoted column.
    fn sql(self, column: &str) -> String {
        match self {
            Self::Count => format!("COUNT({column})"),
            Self::CountDistinct => format!("COUNT(DISTINCT {column})"),
            Self::Sum => format!("SUM({column})"),
            Self::Average => format!("AVG({column})"),
            Self::Median => format!("MEDIAN({column})"),
            Self::Min => format!("MIN({column})"),
            Self::Max => format!("MAX({column})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregateSpec {
    pub function: AggregateFunction,
    /// None is allowed only for COUNT(*).
    pub column: Option<String>,
    pub as_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TransformPlan {
    /// SQL uses positional parameters and contains no user-supplied value literals.
    pub sql: String,
    pub parameters: Vec<TransformValue>,
    /// Visible output columns; the internal row identity is intentionally omitted.
    pub output_columns: Vec<String>,
}

const MAX_PIPELINE_LIMIT: u64 = 100_000_000;

impl TransformPipeline {
    /// Tables read besides the source: Join and Union inputs and the data
    /// sheets SQL steps read (as saved in the step); callers resolve these
    /// against the live data catalog.
    pub fn required_join_tables(&self) -> Vec<String> {
        let mut tables = self.join_union_tables();
        for step in &self.steps {
            if let TransformStep::Sql { tables: read, .. } = step {
                tables.extend(read.iter().cloned());
            }
        }
        tables
    }

    /// Tables referenced by Join and Union steps, whose schemas compiling needs.
    pub fn join_union_tables(&self) -> Vec<String> {
        self.steps
            .iter()
            .filter_map(|step| match step {
                TransformStep::Join { table, .. } | TransformStep::Union { table, .. } => {
                    Some(table.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// Validate the recipe against the source schema and compile a safe plan.
    pub fn compile(&self, source_columns: &[String]) -> Result<TransformPlan> {
        self.compile_with_schemas(source_columns, &HashMap::new())
    }

    /// Compile with schemas for every table referenced by a Join step.
    pub fn compile_with_schemas(
        &self,
        source_columns: &[String],
        joined_schemas: &HashMap<String, Vec<String>>,
    ) -> Result<TransformPlan> {
        self.compile_with_options(
            source_columns,
            joined_schemas,
            &HashSet::new(),
            &HashMap::new(),
        )
    }

    /// Like `compile_with_schemas`; `text_unpivots` holds the indexes of unpivot
    /// steps whose columns have types DuckDB cannot put in one list (number and
    /// text, say). Their values are turned into text. `sql_columns` holds the
    /// result columns of each SQL step by index. The caller finds both from
    /// DuckDB (`DataStore::plan_transform`), as the recipe alone does not know
    /// them; it must also have checked each SQL step's statement (4.1).
    pub fn compile_with_options(
        &self,
        source_columns: &[String],
        joined_schemas: &HashMap<String, Vec<String>>,
        text_unpivots: &HashSet<usize>,
        sql_columns: &HashMap<usize, Vec<String>>,
    ) -> Result<TransformPlan> {
        if !is_valid_table_name(&self.source_table) {
            return Err(CellxError::InvalidName(self.source_table.clone()));
        }
        if source_columns.is_empty() {
            return Err(CellxError::Bridge("원본 데이터에 열이 없습니다".into()));
        }

        let mut columns = source_columns.to_vec();
        ensure_unique_columns(&columns)?;
        let mut sql = format!("SELECT * FROM {}", quote_ident(&self.source_table));
        let mut parameters = Vec::new();

        for (step_index, step) in self.steps.iter().enumerate() {
            match step {
                TransformStep::SelectColumns { columns: selected } => {
                    validate_column_list(selected, &columns)?;
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(selected.iter().map(|name| quote_ident(name)));
                    sql = wrap_select(&sql, &projection);
                    columns = selected.clone();
                }
                TransformStep::Filter { predicate } => {
                    let condition = compile_predicate(predicate, &columns, &mut parameters)?;
                    sql = format!(
                        "SELECT * FROM ({sql}) AS {} WHERE {condition}",
                        quote_ident("_cellx_step")
                    );
                }
                TransformStep::RenameColumn { from, to } => {
                    let index = find_column(&columns, from)?;
                    if to.trim().is_empty() {
                        return Err(CellxError::InvalidName(to.clone()));
                    }
                    if columns
                        .iter()
                        .enumerate()
                        .any(|(i, name)| i != index && name.eq_ignore_ascii_case(to))
                    {
                        return Err(CellxError::Bridge(format!(
                            "이름을 바꾸면 열 이름이 중복됩니다: {to}"
                        )));
                    }
                    let mut renamed = columns.clone();
                    renamed[index] = to.clone();
                    let projection = identity_projection(&columns, Some((index, to)));
                    sql = wrap_select(&sql, &projection);
                    columns = renamed;
                }
                TransformStep::CastColumn {
                    column,
                    target,
                    invalid_to_null,
                } => {
                    let index = find_column(&columns, column)?;
                    let projection = cast_projection(&columns, index, *target, *invalid_to_null);
                    sql = wrap_select(&sql, &projection);
                }
                TransformStep::Sort { keys } => {
                    if keys.is_empty() {
                        return Err(CellxError::Bridge("정렬 기준이 비어 있습니다".into()));
                    }
                    let mut order = Vec::with_capacity(keys.len() + 1);
                    for key in keys {
                        let actual = &columns[find_column(&columns, &key.column)?];
                        order.push(format!(
                            "{} {} NULLS LAST",
                            quote_ident(actual),
                            if key.descending { "DESC" } else { "ASC" }
                        ));
                    }
                    // _rid is a stable final tie-breaker for rows with equal sort keys.
                    order.push(format!("{} ASC", quote_ident("_rid")));
                    sql = format!(
                        "SELECT * FROM ({sql}) AS {} ORDER BY {}",
                        quote_ident("_cellx_step"),
                        order.join(", ")
                    );
                }
                TransformStep::Limit { rows } => {
                    if *rows > MAX_PIPELINE_LIMIT {
                        return Err(CellxError::Bridge(format!(
                            "행 제한은 {MAX_PIPELINE_LIMIT} 이하여야 합니다"
                        )));
                    }
                    sql = format!(
                        "SELECT * FROM ({sql}) AS {} LIMIT {rows}",
                        quote_ident("_cellx_step")
                    );
                }
                TransformStep::Skip { rows } => {
                    if *rows > MAX_PIPELINE_LIMIT {
                        return Err(CellxError::Bridge(format!(
                            "건너뛸 행은 {MAX_PIPELINE_LIMIT} 이하여야 합니다"
                        )));
                    }
                    sql = format!(
                        "SELECT * FROM ({sql}) AS {} LIMIT ALL OFFSET {rows}",
                        quote_ident("_cellx_step")
                    );
                }
                TransformStep::AddIndex {
                    as_name,
                    start,
                    increment,
                } => {
                    check_new_column(&columns, as_name)?;
                    let expression = format!(
                        "CAST({start} AS BIGINT) + (row_number() OVER (ORDER BY {}) - 1) * CAST({increment} AS BIGINT)",
                        quote_ident("_rid")
                    );
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(columns.iter().map(|name| quote_ident(name)));
                    projection.push(format!("{expression} AS {}", quote_ident(as_name)));
                    sql = wrap_select(&sql, &projection);
                    columns.push(as_name.clone());
                }
                TransformStep::DuplicateColumn { column, as_name } => {
                    let index = find_column(&columns, column)?;
                    check_new_column(&columns, as_name)?;
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(columns.iter().map(|name| quote_ident(name)));
                    projection.push(format!(
                        "{} AS {}",
                        quote_ident(&columns[index]),
                        quote_ident(as_name)
                    ));
                    sql = wrap_select(&sql, &projection);
                    columns.push(as_name.clone());
                }
                TransformStep::Join {
                    table,
                    left_column,
                    right_column,
                    kind,
                    suffix,
                } => {
                    if !is_valid_table_name(table) {
                        return Err(CellxError::InvalidName(table.clone()));
                    }
                    let right_columns = joined_schemas
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(table))
                        .map(|(_, columns)| columns)
                        .ok_or_else(|| CellxError::UnknownTable(table.clone()))?;
                    let left_index = find_column(&columns, left_column)?;
                    let right_index = find_column(right_columns, right_column)?;
                    let left_name = columns[left_index].clone();
                    let right_name = right_columns[right_index].clone();
                    let suffix = if suffix.trim().is_empty() {
                        table.as_str()
                    } else {
                        suffix.as_str()
                    };
                    if suffix.len() > 32 {
                        return Err(CellxError::InvalidName(suffix.to_string()));
                    }
                    let mut joined = columns.clone();
                    let mut projection = vec![format!(
                        "row_number() OVER (ORDER BY {}.{}, {}.{}) AS {}",
                        quote_ident("_cellx_left"),
                        quote_ident("_rid"),
                        quote_ident("_cellx_right"),
                        quote_ident("_rid"),
                        quote_ident("_rid")
                    )];
                    for column in &columns {
                        projection.push(format!(
                            "{}.{} AS {}",
                            quote_ident("_cellx_left"),
                            quote_ident(column),
                            quote_ident(column)
                        ));
                    }
                    for column in right_columns.iter().filter(|name| name.as_str() != "_rid") {
                        let mut output_name = column.clone();
                        if joined
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(&output_name))
                        {
                            output_name = format!("{column}_{suffix}");
                        }
                        if joined
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(&output_name))
                        {
                            return Err(CellxError::Bridge(format!(
                                "조인 결과 열 이름이 중복됩니다: {output_name}"
                            )));
                        }
                        projection.push(format!(
                            "{}.{} AS {}",
                            quote_ident("_cellx_right"),
                            quote_ident(column),
                            quote_ident(&output_name)
                        ));
                        joined.push(output_name);
                    }
                    let join_sql = match kind {
                        JoinKind::Inner => "INNER JOIN",
                        JoinKind::Left => "LEFT JOIN",
                    };
                    sql = format!(
                        "SELECT {} FROM ({sql}) AS {} {join_sql} {} AS {} ON {}.{} = {}.{}",
                        projection.join(", "),
                        quote_ident("_cellx_left"),
                        quote_ident(table),
                        quote_ident("_cellx_right"),
                        quote_ident("_cellx_left"),
                        quote_ident(&left_name),
                        quote_ident("_cellx_right"),
                        quote_ident(&right_name)
                    );
                    columns = joined;
                }
                TransformStep::Union { table, all } => {
                    if !is_valid_table_name(table) {
                        return Err(CellxError::InvalidName(table.clone()));
                    }
                    let right_columns = joined_schemas
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(table))
                        .map(|(_, columns)| columns)
                        .ok_or_else(|| CellxError::UnknownTable(table.clone()))?;
                    if right_columns.len() != columns.len()
                        || columns.iter().any(|name| {
                            !right_columns
                                .iter()
                                .any(|other| other.eq_ignore_ascii_case(name))
                        })
                    {
                        return Err(CellxError::Bridge(format!(
                            "UNION 입력 테이블의 열 구조가 일치하지 않습니다: {table}"
                        )));
                    }
                    let left_projection = columns
                        .iter()
                        .map(|name| quote_ident(name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let right_projection = columns
                        .iter()
                        .map(|name| {
                            let actual = right_columns
                                .iter()
                                .find(|other| other.eq_ignore_ascii_case(name))
                                .expect("schema validated");
                            quote_ident(actual)
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    // Number the combined rows source first, then the other table, each in
                    // its own row order. row_number() OVER () alone follows whatever order
                    // DuckDB's threads produce, and later steps (keep-first de-duplication,
                    // window tie-breaks) rely on _rid being the stable row order.
                    let side = quote_ident("_cellx_side");
                    let order = quote_ident("_cellx_order");
                    let rid = quote_ident("_rid");
                    let combined = format!(
                        "SELECT 0 AS {side}, {rid} AS {order}, {left_projection} FROM ({sql}) AS {} UNION ALL SELECT 1, {rid}, {right_projection} FROM {} AS {}",
                        quote_ident("_cellx_union_left"),
                        quote_ident(table),
                        quote_ident("_cellx_union_right"),
                    );
                    // UNION without ALL keeps the first of equal rows, as UNION ALL followed
                    // by remove-duplicates over every column would.
                    // The filter runs in an inner query so the numbering below has no gaps.
                    let rows = if *all {
                        combined
                    } else {
                        format!(
                            "SELECT * FROM ({combined}) AS {} QUALIFY row_number() OVER (PARTITION BY {left_projection} ORDER BY {side}, {order}) = 1",
                            quote_ident("_cellx_union_all")
                        )
                    };
                    sql = format!(
                        "SELECT row_number() OVER (ORDER BY {side}, {order}) AS {rid}, {left_projection} FROM ({rows}) AS {}",
                        quote_ident("_cellx_union")
                    );
                }
                TransformStep::Window {
                    function,
                    column,
                    partition_by,
                    order_by,
                    offset,
                    as_name,
                } => {
                    if as_name.trim().is_empty()
                        || as_name.eq_ignore_ascii_case("_rid")
                        || columns
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(as_name))
                    {
                        return Err(CellxError::InvalidName(as_name.clone()));
                    }
                    if order_by.is_empty() && *function != WindowFunction::PercentOfTotal {
                        return Err(CellxError::Bridge(
                            "윈도 함수에는 정렬 기준이 하나 이상 필요합니다".into(),
                        ));
                    }
                    if !partition_by.is_empty() {
                        validate_column_list(partition_by, &columns)?;
                    }
                    let partition = if partition_by.is_empty() {
                        String::new()
                    } else {
                        let names = partition_by
                            .iter()
                            .map(|name| {
                                find_column(&columns, name).map(|i| quote_ident(&columns[i]))
                            })
                            .collect::<Result<Vec<_>>>()?;
                        format!("PARTITION BY {} ", names.join(", "))
                    };
                    let mut order_parts = order_by
                        .iter()
                        .map(|key| {
                            let actual = &columns[find_column(&columns, &key.column)?];
                            Ok(format!(
                                "{} {}",
                                quote_ident(actual),
                                if key.descending { "DESC" } else { "ASC" }
                            ))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    // Tie-break order-sensitive functions with the stable row ID.
                    // RANK and DENSE_RANK intentionally retain equal-key ties.
                    if !matches!(*function, WindowFunction::Rank | WindowFunction::DenseRank) {
                        order_parts.push(format!("{} ASC", quote_ident("_rid")));
                    }
                    let order = order_parts.join(", ");
                    let mut percent_value = String::new();
                    let target = match function {
                        WindowFunction::RowNumber => "ROW_NUMBER()".to_string(),
                        WindowFunction::Rank => "RANK()".to_string(),
                        WindowFunction::DenseRank => "DENSE_RANK()".to_string(),
                        WindowFunction::Lag
                        | WindowFunction::Lead
                        | WindowFunction::RunningSum
                        | WindowFunction::MovingAverage
                        | WindowFunction::PercentOfTotal => {
                            let name = column.as_deref().ok_or_else(|| {
                                CellxError::Bridge("이 윈도 함수에는 대상 열이 필요합니다".into())
                            })?;
                            let actual = &columns[find_column(&columns, name)?];
                            let quoted = quote_ident(actual);
                            match function {
                                WindowFunction::Lag | WindowFunction::Lead => {
                                    if *offset == 0 || *offset > 1_000_000 {
                                        return Err(CellxError::Bridge(
                                            "LAG/LEAD 오프셋은 1~1,000,000이어야 합니다".into(),
                                        ));
                                    }
                                    format!(
                                        "{}({quoted}, {offset})",
                                        if *function == WindowFunction::Lag {
                                            "LAG"
                                        } else {
                                            "LEAD"
                                        }
                                    )
                                }
                                WindowFunction::RunningSum => format!("SUM({quoted})"),
                                WindowFunction::PercentOfTotal => {
                                    percent_value = format!("CAST({quoted} AS DOUBLE)");
                                    format!("SUM({percent_value})")
                                }
                                WindowFunction::MovingAverage => {
                                    if *offset == 0 || *offset > 100_000 {
                                        return Err(CellxError::Bridge(
                                            "이동 평균 구간은 1~100,000이어야 합니다".into(),
                                        ));
                                    }
                                    format!("AVG({quoted})")
                                }
                                _ => unreachable!(),
                            }
                        }
                    };
                    let frame = match function {
                        WindowFunction::RunningSum => {
                            " ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW".to_string()
                        }
                        WindowFunction::MovingAverage => {
                            format!(" ROWS BETWEEN {offset} PRECEDING AND CURRENT ROW")
                        }
                        _ => String::new(),
                    };
                    let expression = if *function == WindowFunction::PercentOfTotal {
                        // The whole partition: an ordering would turn the total into a running one.
                        format!(
                            "{percent_value} / NULLIF({target} OVER ({}), 0)",
                            partition.trim_end()
                        )
                    } else {
                        format!("{target} OVER ({partition}ORDER BY {order}{frame})")
                    };
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(columns.iter().map(|name| quote_ident(name)));
                    projection.push(format!("{expression} AS {}", quote_ident(as_name)));
                    sql = wrap_select(&sql, &projection);
                    columns.push(as_name.clone());
                }
                TransformStep::RemoveDuplicates { columns: keys } => {
                    if keys.is_empty() {
                        return Err(CellxError::Bridge(
                            "중복 제거 기준 열이 비어 있습니다".into(),
                        ));
                    }
                    validate_column_list(keys, &columns)?;
                    let partition = keys
                        .iter()
                        .map(|name| find_column(&columns, name).map(|i| quote_ident(&columns[i])))
                        .collect::<Result<Vec<_>>>()?
                        .join(", ");
                    let projection = std::iter::once(quote_ident("_rid"))
                        .chain(columns.iter().map(|name| quote_ident(name)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    sql = format!(
                        "SELECT {projection} FROM (SELECT {projection}, row_number() OVER (PARTITION BY {partition} ORDER BY {} ASC) AS {} FROM ({sql}) AS {}) AS {} WHERE {} = 1",
                        quote_ident("_rid"),
                        quote_ident("_cellx_dedup_rank"),
                        quote_ident("_cellx_dedup_source"),
                        quote_ident("_cellx_dedup"),
                        quote_ident("_cellx_dedup_rank")
                    );
                }
                TransformStep::FillNulls { column, value } => {
                    let index = find_column(&columns, column)?;
                    let projection = std::iter::once(quote_ident("_rid"))
                        .chain(columns.iter().enumerate().map(|(i, name)| {
                            if i == index {
                                format!(
                                    "COALESCE({}, ?) AS {}",
                                    quote_ident(name),
                                    quote_ident(name)
                                )
                            } else {
                                quote_ident(name)
                            }
                        }))
                        .collect::<Vec<_>>();
                    // This step wraps the previous query, so its placeholder
                    // appears before all placeholders already in the inner query.
                    parameters.insert(0, value.clone());
                    sql = wrap_select(&sql, &projection);
                }
                TransformStep::TrimColumn { column } => {
                    let index = find_column(&columns, column)?;
                    let projection = std::iter::once(quote_ident("_rid"))
                        .chain(columns.iter().enumerate().map(|(i, name)| {
                            if i == index {
                                format!(
                                    "TRIM(CAST({} AS VARCHAR)) AS {}",
                                    quote_ident(name),
                                    quote_ident(name)
                                )
                            } else {
                                quote_ident(name)
                            }
                        }))
                        .collect::<Vec<_>>();
                    sql = wrap_select(&sql, &projection);
                }
                TransformStep::ChangeCase { column, case } => {
                    let index = find_column(&columns, column)?;
                    let projection = std::iter::once(quote_ident("_rid"))
                        .chain(columns.iter().enumerate().map(|(i, name)| {
                            if i == index {
                                let value = format!("CAST({} AS VARCHAR)", quote_ident(name));
                                format!("{} AS {}", case.sql(&value), quote_ident(name))
                            } else {
                                quote_ident(name)
                            }
                        }))
                        .collect::<Vec<_>>();
                    sql = wrap_select(&sql, &projection);
                }
                TransformStep::FillDown {
                    columns: filled,
                    up,
                } => {
                    if filled.is_empty() {
                        return Err(CellxError::Bridge("채울 열을 하나 이상 고르세요".into()));
                    }
                    validate_column_list(filled, &columns)?;
                    let indexes = filled
                        .iter()
                        .map(|name| find_column(&columns, name))
                        .collect::<Result<HashSet<_>>>()?;
                    let window = if *up {
                        "first_value({} IGNORE NULLS) OVER (ORDER BY \"_rid\" ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING)"
                    } else {
                        "last_value({} IGNORE NULLS) OVER (ORDER BY \"_rid\" ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)"
                    };
                    let projection = std::iter::once(quote_ident("_rid"))
                        .chain(columns.iter().enumerate().map(|(i, name)| {
                            if indexes.contains(&i) {
                                format!(
                                    "{} AS {}",
                                    window.replace("{}", &quote_ident(name)),
                                    quote_ident(name)
                                )
                            } else {
                                quote_ident(name)
                            }
                        }))
                        .collect::<Vec<_>>();
                    sql = wrap_select(&sql, &projection);
                }
                TransformStep::RemoveBlankRows { columns: checked } => {
                    if !checked.is_empty() {
                        validate_column_list(checked, &columns)?;
                    }
                    let names = if checked.is_empty() {
                        columns.clone()
                    } else {
                        checked
                            .iter()
                            .map(|name| find_column(&columns, name).map(|i| columns[i].clone()))
                            .collect::<Result<Vec<_>>>()?
                    };
                    if names.is_empty() {
                        return Err(CellxError::Bridge("빈 행을 판단할 열이 없습니다".into()));
                    }
                    // A value counts as blank when it is NULL or its text is only
                    // whitespace; numbers, dates and booleans are never blank.
                    let blank = names
                        .iter()
                        .map(|name| {
                            format!(
                                "COALESCE(TRIM(CAST({} AS VARCHAR)), '') = ''",
                                quote_ident(name)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    sql = format!(
                        "SELECT * FROM ({sql}) AS {} WHERE NOT ({blank})",
                        quote_ident("_cellx_step")
                    );
                }
                TransformStep::ExtractText {
                    column,
                    extract,
                    as_name,
                } => {
                    let index = find_column(&columns, column)?;
                    let value = format!("CAST({} AS VARCHAR)", quote_ident(&columns[index]));
                    let (part, part_parameters) = extract.sql(&value)?;
                    let mut projection = vec![quote_ident("_rid")];
                    match as_name {
                        Some(as_name) => {
                            if as_name.trim().is_empty()
                                || as_name.eq_ignore_ascii_case("_rid")
                                || columns
                                    .iter()
                                    .any(|name| name.eq_ignore_ascii_case(as_name))
                            {
                                return Err(CellxError::Bridge(format!(
                                    "추출 결과 열 이름을 사용할 수 없습니다: {as_name}"
                                )));
                            }
                            projection.extend(columns.iter().map(|name| quote_ident(name)));
                            projection.push(format!("{part} AS {}", quote_ident(as_name)));
                            columns.push(as_name.clone());
                        }
                        None => projection.extend(columns.iter().enumerate().map(|(i, name)| {
                            if i == index {
                                format!("{part} AS {}", quote_ident(name))
                            } else {
                                quote_ident(name)
                            }
                        })),
                    }
                    // This step wraps the previous query, so its placeholders
                    // come before all placeholders already in the inner query.
                    parameters.splice(0..0, part_parameters);
                    sql = wrap_select(&sql, &projection);
                }
                TransformStep::ReplaceText {
                    column,
                    find,
                    replace,
                } => {
                    let index = find_column(&columns, column)?;
                    let projection = std::iter::once(quote_ident("_rid"))
                        .chain(columns.iter().enumerate().map(|(i, name)| {
                            if i == index {
                                format!(
                                    "REPLACE(CAST({} AS VARCHAR), ?, ?) AS {}",
                                    quote_ident(name),
                                    quote_ident(name)
                                )
                            } else {
                                quote_ident(name)
                            }
                        }))
                        .collect::<Vec<_>>();
                    // The new wrapper's placeholders precede placeholders in the inner query.
                    parameters.insert(0, TransformValue::Text(replace.clone()));
                    parameters.insert(0, TransformValue::Text(find.clone()));
                    sql = wrap_select(&sql, &projection);
                }
                TransformStep::SplitColumn {
                    column,
                    delimiter,
                    output_columns,
                    trim,
                } => {
                    if delimiter.is_empty() || delimiter.len() > 256 {
                        return Err(CellxError::Bridge(
                            "분할 구분자는 1~256바이트여야 합니다".into(),
                        ));
                    }
                    if output_columns.len() < 2 || output_columns.len() > 32 {
                        return Err(CellxError::Bridge(
                            "분할 결과 열은 2~32개여야 합니다".into(),
                        ));
                    }
                    let source_index = find_column(&columns, column)?;
                    let mut next_columns = columns.clone();
                    next_columns.splice(source_index..=source_index, output_columns.clone());
                    ensure_unique_columns(&next_columns)?;
                    if next_columns
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case("_rid"))
                    {
                        return Err(CellxError::Bridge(
                            "_rid는 결과 열 이름으로 사용할 수 없습니다".into(),
                        ));
                    }
                    let source_name = &columns[source_index];
                    let mut projection = vec![quote_ident("_rid")];
                    for (index, name) in columns.iter().enumerate() {
                        if index == source_index {
                            for (output_index, output_name) in output_columns.iter().enumerate() {
                                let extracted = format!(
                                    "list_extract(string_split(CAST({} AS VARCHAR), ?), {})",
                                    quote_ident(source_name),
                                    output_index + 1
                                );
                                let expression = if *trim {
                                    format!("TRIM({extracted})")
                                } else {
                                    extracted
                                };
                                projection
                                    .push(format!("{expression} AS {}", quote_ident(output_name)));
                            }
                        } else {
                            projection.push(quote_ident(name));
                        }
                    }
                    parameters.splice(
                        0..0,
                        std::iter::repeat(TransformValue::Text(delimiter.clone()))
                            .take(output_columns.len()),
                    );
                    sql = wrap_select(&sql, &projection);
                    columns = next_columns;
                }
                TransformStep::MergeColumns {
                    columns: selected,
                    as_name,
                    separator,
                    skip_nulls,
                } => {
                    validate_column_list(selected, &columns)?;
                    if selected.len() < 2 {
                        return Err(CellxError::Bridge(
                            "결합할 열은 2개 이상 선택해야 합니다".into(),
                        ));
                    }
                    if as_name.trim().is_empty()
                        || as_name.eq_ignore_ascii_case("_rid")
                        || columns
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(as_name))
                    {
                        return Err(CellxError::Bridge(format!(
                            "결합 결과 열 이름을 사용할 수 없습니다: {as_name}"
                        )));
                    }
                    let expressions = selected
                        .iter()
                        .map(|name| {
                            let actual =
                                &columns[find_column(&columns, name).expect("validated column")];
                            format!("CAST({} AS VARCHAR)", quote_ident(actual))
                        })
                        .collect::<Vec<_>>();
                    let concatenated = format!("concat_ws(?, {})", expressions.join(", "));
                    let expression = if *skip_nulls {
                        concatenated
                    } else {
                        let null_checks = selected
                            .iter()
                            .map(|name| {
                                format!(
                                    "{} IS NULL",
                                    quote_ident(
                                        &columns[find_column(&columns, name)
                                            .expect("validated column")]
                                    )
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(" OR ");
                        format!("CASE WHEN {null_checks} THEN NULL ELSE {concatenated} END")
                    };
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(columns.iter().map(|name| quote_ident(name)));
                    projection.push(format!("{expression} AS {}", quote_ident(as_name)));
                    parameters.insert(0, TransformValue::Text(separator.clone()));
                    sql = wrap_select(&sql, &projection);
                    columns.push(as_name.clone());
                }
                TransformStep::UnpivotColumns {
                    columns: selected,
                    name_column,
                    value_column,
                    keep_nulls,
                } => {
                    validate_column_list(selected, &columns)?;
                    if selected.len() > 1024 {
                        return Err(CellxError::Bridge(
                            "열 피벗 해제는 1,024개 열까지 할 수 있습니다".into(),
                        ));
                    }
                    let unpivoted = selected
                        .iter()
                        .map(|name| find_column(&columns, name).expect("validated column"))
                        .collect::<Vec<_>>();
                    let kept = columns
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| !unpivoted.contains(index))
                        .map(|(_, name)| name.clone())
                        .collect::<Vec<_>>();
                    let mut next_columns = kept.clone();
                    next_columns.push(name_column.clone());
                    next_columns.push(value_column.clone());
                    ensure_unique_columns(&next_columns)?;
                    if [name_column, value_column]
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case("_rid"))
                    {
                        return Err(CellxError::Bridge(
                            "_rid는 결과 열 이름으로 사용할 수 없습니다".into(),
                        ));
                    }
                    let source = quote_ident("_cellx_source_rid");
                    let order = quote_ident("_cellx_column_order");
                    let name = quote_ident(name_column);
                    let value = quote_ident(value_column);
                    let kept_projection = kept
                        .iter()
                        .map(|name| quote_ident(name))
                        .collect::<Vec<_>>();
                    let mut inner = vec![format!("{} AS {source}", quote_ident("_rid"))];
                    inner.extend(kept_projection.iter().cloned());
                    // Lists unnested in one SELECT advance together, so each output row
                    // pairs a column's name with that column's value.
                    inner.push(format!(
                        "unnest([{}]) AS {name}",
                        vec!["CAST(? AS VARCHAR)"; unpivoted.len()].join(", ")
                    ));
                    inner.push(format!(
                        "unnest([{}]) AS {value}",
                        unpivoted
                            .iter()
                            .map(|&index| {
                                let column = quote_ident(&columns[index]);
                                if text_unpivots.contains(&step_index) {
                                    format!("CAST({column} AS VARCHAR)")
                                } else {
                                    column
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    inner.push(format!(
                        "unnest([{}]) AS {order}",
                        (1..=unpivoted.len())
                            .map(|k| k.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    let mut outer = vec![format!(
                        "row_number() OVER (ORDER BY {source}, {order}) AS {}",
                        quote_ident("_rid")
                    )];
                    outer.extend(kept_projection);
                    outer.push(name.clone());
                    outer.push(value.clone());
                    let filter = if *keep_nulls {
                        String::new()
                    } else {
                        format!(" WHERE {value} IS NOT NULL")
                    };
                    sql = format!(
                        "SELECT {} FROM (SELECT {} FROM ({sql}) AS {}) AS {}{filter}",
                        outer.join(", "),
                        inner.join(", "),
                        quote_ident("_cellx_unpivot_source"),
                        quote_ident("_cellx_unpivot"),
                    );
                    parameters.splice(
                        0..0,
                        unpivoted
                            .iter()
                            .map(|&index| TransformValue::Text(columns[index].clone())),
                    );
                    columns = next_columns;
                }
                TransformStep::DatePart {
                    column,
                    part,
                    as_name,
                } => {
                    let index = find_column(&columns, column)?;
                    if as_name.trim().is_empty()
                        || as_name.eq_ignore_ascii_case("_rid")
                        || columns
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(as_name))
                    {
                        return Err(CellxError::Bridge(format!(
                            "날짜 부분 결과 열 이름을 사용할 수 없습니다: {as_name}"
                        )));
                    }
                    let timestamp =
                        format!("TRY_CAST({} AS TIMESTAMP)", quote_ident(&columns[index]));
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(columns.iter().map(|name| quote_ident(name)));
                    projection.push(format!(
                        "{} AS {}",
                        part.sql(&timestamp),
                        quote_ident(as_name)
                    ));
                    sql = wrap_select(&sql, &projection);
                    columns.push(as_name.clone());
                }
                TransformStep::ConditionalColumn {
                    as_name,
                    rules,
                    default,
                } => {
                    if as_name.trim().is_empty()
                        || as_name.eq_ignore_ascii_case("_rid")
                        || columns
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(as_name))
                    {
                        return Err(CellxError::Bridge(format!(
                            "조건 열 이름을 사용할 수 없습니다: {as_name}"
                        )));
                    }
                    if rules.is_empty() {
                        return Err(CellxError::Bridge(
                            "조건 열에 조건이 하나 이상 필요합니다".into(),
                        ));
                    }
                    let values = rules.iter().map(|rule| &rule.value).chain(default.iter());
                    let (result_type, values) = conditional_values(values)?;
                    let mut values = values.into_iter();
                    let mut inner_parameters = Vec::new();
                    let mut case = String::from("CASE");
                    for rule in rules {
                        let condition =
                            compile_predicate(&rule.condition, &columns, &mut inner_parameters)?;
                        inner_parameters.push(values.next().expect("one value per rule"));
                        case.push_str(&format!(" WHEN {condition} THEN CAST(? AS {result_type})"));
                    }
                    match values.next() {
                        Some(value) => {
                            inner_parameters.push(value);
                            case.push_str(&format!(" ELSE CAST(? AS {result_type}) END"));
                        }
                        None => case.push_str(&format!(" ELSE CAST(NULL AS {result_type}) END")),
                    }
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(columns.iter().map(|name| quote_ident(name)));
                    projection.push(format!("{case} AS {}", quote_ident(as_name)));
                    // This step wraps the previous query, so its placeholders
                    // come before all placeholders already in the inner query.
                    parameters.splice(0..0, inner_parameters);
                    sql = wrap_select(&sql, &projection);
                    columns.push(as_name.clone());
                }
                TransformStep::ComputedColumn {
                    as_name,
                    left,
                    operator,
                    right,
                    round,
                } => {
                    if as_name.trim().is_empty()
                        || as_name.eq_ignore_ascii_case("_rid")
                        || columns
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(as_name))
                    {
                        return Err(CellxError::Bridge(format!(
                            "계산 열 이름을 사용할 수 없습니다: {as_name}"
                        )));
                    }
                    if round.is_some_and(|digits| !(-15..=15).contains(&digits)) {
                        return Err(CellxError::Bridge(
                            "반올림 자릿수는 -15부터 15까지입니다".into(),
                        ));
                    }
                    let value = operator.sql(&left.sql(&columns)?, &right.sql(&columns)?);
                    // A result too large for a DOUBLE is infinite in DuckDB;
                    // Excel gives #NUM!, so the cell is NULL.
                    let value = format!("CASE WHEN isfinite({value}) THEN {value} END");
                    let value = match round {
                        Some(digits) => format!("round({value}, {digits})"),
                        None => value,
                    };
                    let mut projection = vec![quote_ident("_rid")];
                    projection.extend(columns.iter().map(|name| quote_ident(name)));
                    projection.push(format!("{value} AS {}", quote_ident(as_name)));
                    sql = wrap_select(&sql, &projection);
                    columns.push(as_name.clone());
                }
                TransformStep::PivotColumn {
                    column,
                    values,
                    value_column,
                    function,
                } => {
                    let pivot = find_column(&columns, column)?;
                    let value_index = value_column
                        .as_deref()
                        .map(|name| find_column(&columns, name))
                        .transpose()?;
                    if value_index == Some(pivot) {
                        return Err(CellxError::Bridge(
                            "피벗할 열과 값 열은 달라야 합니다".into(),
                        ));
                    }
                    if value_index.is_none() && *function != AggregateFunction::Count {
                        return Err(CellxError::Bridge(
                            "개수 외 집계에는 값 열이 필요합니다".into(),
                        ));
                    }
                    if values.is_empty() || values.len() > 1024 {
                        return Err(CellxError::Bridge(
                            "새 열로 만들 값은 1개부터 1,024개까지입니다".into(),
                        ));
                    }
                    let kept = columns
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| *index != pivot && Some(*index) != value_index)
                        .map(|(_, name)| name.clone())
                        .collect::<Vec<_>>();
                    let mut next_columns = kept.clone();
                    for value in values {
                        if value.trim().is_empty() || value.eq_ignore_ascii_case("_rid") {
                            return Err(CellxError::Bridge(format!(
                                "피벗 값을 열 이름으로 사용할 수 없습니다: {value:?}"
                            )));
                        }
                        next_columns.push(value.clone());
                    }
                    ensure_unique_columns(&next_columns)?;
                    let key = format!("CAST({} AS VARCHAR)", quote_ident(&columns[pivot]));
                    let target = value_index.map(|index| quote_ident(&columns[index]));
                    let mut projection = vec![format!(
                        "row_number() OVER (ORDER BY MIN({})) AS {}",
                        quote_ident("_rid"),
                        quote_ident("_rid")
                    )];
                    projection.extend(kept.iter().map(|name| quote_ident(name)));
                    for value in values {
                        let aggregate = match &target {
                            Some(target) => function.sql(target),
                            None => "COUNT(*)".to_string(),
                        };
                        projection.push(format!(
                            "{aggregate} FILTER (WHERE {key} = ?) AS {}",
                            quote_ident(value)
                        ));
                    }
                    let group_sql = if kept.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " GROUP BY {}",
                            kept.iter()
                                .map(|name| quote_ident(name))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    sql = format!(
                        "SELECT {} FROM (SELECT * FROM ({sql}) AS {} WHERE {key} IN ({})) AS {}{group_sql}",
                        projection.join(", "),
                        quote_ident("_cellx_step"),
                        vec!["?"; values.len()].join(", "),
                        quote_ident("_cellx_pivot")
                    );
                    // Placeholders in text order: the FILTER values, then the
                    // inner query's (already collected), then the IN list.
                    let mut ordered = values
                        .iter()
                        .map(|value| TransformValue::Text(value.clone()))
                        .collect::<Vec<_>>();
                    ordered.append(&mut parameters);
                    ordered.extend(
                        values
                            .iter()
                            .map(|value| TransformValue::Text(value.clone())),
                    );
                    parameters = ordered;
                    columns = next_columns;
                }
                TransformStep::GroupBy {
                    columns: groups,
                    aggregates,
                } => {
                    if groups.is_empty() && aggregates.is_empty() {
                        return Err(CellxError::Bridge(
                            "그룹 기준 또는 집계 항목이 필요합니다".into(),
                        ));
                    }
                    if !groups.is_empty() {
                        validate_column_list(groups, &columns)?;
                    }
                    let mut output = groups.clone();
                    let mut projection = Vec::with_capacity(groups.len() + aggregates.len() + 1);
                    projection.push(format!("row_number() OVER () AS {}", quote_ident("_rid")));
                    for group in groups {
                        projection.push(quote_ident(&columns[find_column(&columns, group)?]));
                    }
                    for aggregate in aggregates {
                        if aggregate.as_name.trim().is_empty() {
                            return Err(CellxError::InvalidName(aggregate.as_name.clone()));
                        }
                        if output
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(&aggregate.as_name))
                        {
                            return Err(CellxError::Bridge(format!(
                                "집계 결과 열 이름이 중복됩니다: {}",
                                aggregate.as_name
                            )));
                        }
                        let expression = match (&aggregate.function, &aggregate.column) {
                            (AggregateFunction::Count, None) => "COUNT(*)".to_string(),
                            (_, Some(column)) => {
                                let actual = &columns[find_column(&columns, column)?];
                                aggregate.function.sql(&quote_ident(actual))
                            }
                            _ => {
                                return Err(CellxError::Bridge(
                                    "COUNT(*) 외 집계에는 대상 열이 필요합니다".into(),
                                ))
                            }
                        };
                        projection.push(format!(
                            "{expression} AS {}",
                            quote_ident(&aggregate.as_name)
                        ));
                        output.push(aggregate.as_name.clone());
                    }
                    let group_columns = groups
                        .iter()
                        .map(|name| {
                            find_column(&columns, name).map(|index| quote_ident(&columns[index]))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let group_sql = if group_columns.is_empty() {
                        String::new()
                    } else {
                        format!(" GROUP BY {}", group_columns.join(", "))
                    };
                    sql = format!(
                        "SELECT {} FROM ({sql}) AS {}{group_sql}",
                        projection.join(", "),
                        quote_ident("_cellx_group")
                    );
                    columns = output;
                }
                TransformStep::Sql { sql: statement, .. } => {
                    let output = sql_columns.get(&step_index).ok_or_else(|| {
                        CellxError::Bridge("SQL 단계의 열을 알 수 없습니다".into())
                    })?;
                    check_sql_step_columns(output)?;
                    let body = sql_step_query(&sql, &columns, statement)?;
                    sql = format!(
                        "SELECT row_number() OVER () AS {}, * FROM ({body}) AS {}",
                        quote_ident("_rid"),
                        quote_ident("_cellx_step")
                    );
                    columns = output.clone();
                }
            }
        }

        Ok(TransformPlan {
            sql,
            parameters,
            output_columns: columns,
        })
    }
}

/// The query a SQL step runs, without row numbers: the previous steps' result
/// (`previous`, whose visible columns are `columns`) as the CTE `input`, then
/// the user's statement wrapped unchanged. The statement goes on its own lines
/// so a trailing `--` comment cannot swallow the closing parenthesis.
pub(crate) fn sql_step_query(
    previous: &str,
    columns: &[String],
    statement: &str,
) -> Result<String> {
    let statement = crate::sql_guard::trim_statement(statement)?;
    let visible = columns
        .iter()
        .map(|name| quote_ident(name))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "WITH input AS (SELECT {visible} FROM ({previous}) AS {}) SELECT * FROM (\n{statement}\n) AS {}",
        quote_ident("_cellx_input"),
        quote_ident("_cellx_sql")
    ))
}

/// A SQL step's result columns must be distinct and leave out `_rid`, the
/// row number CellX adds.
pub(crate) fn check_sql_step_columns(columns: &[String]) -> Result<()> {
    if columns.is_empty() {
        return Err(CellxError::Bridge("SQL 단계의 결과에 열이 없습니다".into()));
    }
    if columns.iter().any(|name| name.eq_ignore_ascii_case("_rid")) {
        return Err(CellxError::Bridge(
            "SQL 단계는 _rid 열을 내보낼 수 없습니다 (CellX 내부 행 번호입니다)".into(),
        ));
    }
    ensure_unique_columns(columns)
}

fn check_new_column(columns: &[String], name: &str) -> Result<()> {
    if name.trim().is_empty()
        || name.eq_ignore_ascii_case("_rid")
        || columns
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
    {
        return Err(CellxError::InvalidName(name.to_string()));
    }
    Ok(())
}

fn wrap_select(sql: &str, projection: &[String]) -> String {
    format!(
        "SELECT {} FROM ({sql}) AS {}",
        projection.join(", "),
        quote_ident("_cellx_step")
    )
}

fn identity_projection(columns: &[String], rename: Option<(usize, &String)>) -> Vec<String> {
    let mut projection = Vec::with_capacity(columns.len() + 1);
    projection.push(quote_ident("_rid"));
    for (index, column) in columns.iter().enumerate() {
        match rename {
            Some((target, name)) if target == index => {
                projection.push(format!("{} AS {}", quote_ident(column), quote_ident(name)));
            }
            _ => projection.push(quote_ident(column)),
        }
    }
    projection
}

fn cast_projection(
    columns: &[String],
    target_index: usize,
    target: CastType,
    invalid_to_null: bool,
) -> Vec<String> {
    let mut projection = Vec::with_capacity(columns.len() + 1);
    projection.push(quote_ident("_rid"));
    for (index, column) in columns.iter().enumerate() {
        if index == target_index {
            projection.push(format!(
                "{}({} AS {}) AS {}",
                if invalid_to_null { "TRY_CAST" } else { "CAST" },
                quote_ident(column),
                target.sql(),
                quote_ident(column)
            ));
        } else {
            projection.push(quote_ident(column));
        }
    }
    projection
}

/// The SQL type of a conditional column and its values bound for that type.
/// All numbers give DOUBLE and all true/false give BOOLEAN; a mix gives text,
/// with numbers written as Excel shows them (`1`, `2.5`, not `1.0`).
fn conditional_values<'a>(
    values: impl Iterator<Item = &'a TransformValue>,
) -> Result<(&'static str, Vec<TransformValue>)> {
    let values = values.cloned().collect::<Vec<_>>();
    if values
        .iter()
        .any(|value| matches!(value, TransformValue::Number(number) if !number.is_finite()))
    {
        return Err(CellxError::Bridge(
            "조건 열 숫자는 유한한 값이어야 합니다".into(),
        ));
    }
    if values
        .iter()
        .all(|value| matches!(value, TransformValue::Number(_)))
    {
        return Ok(("DOUBLE", values));
    }
    if values
        .iter()
        .all(|value| matches!(value, TransformValue::Boolean(_)))
    {
        return Ok(("BOOLEAN", values));
    }
    let text = values
        .into_iter()
        .map(|value| match value {
            TransformValue::Text(text) => TransformValue::Text(text),
            TransformValue::Number(number) => TransformValue::Text(number.to_string()),
            TransformValue::Boolean(flag) => {
                TransformValue::Text(if flag { "TRUE" } else { "FALSE" }.into())
            }
        })
        .collect();
    Ok(("VARCHAR", text))
}

fn validate_column_list(selected: &[String], available: &[String]) -> Result<()> {
    if selected.is_empty() {
        return Err(CellxError::Bridge("선택할 열이 비어 있습니다".into()));
    }
    ensure_unique_columns(selected)?;
    for column in selected {
        find_column(available, column)?;
    }
    Ok(())
}

fn ensure_unique_columns(columns: &[String]) -> Result<()> {
    for (index, column) in columns.iter().enumerate() {
        if column.trim().is_empty() {
            return Err(CellxError::InvalidName(column.clone()));
        }
        if columns[..index]
            .iter()
            .any(|previous| previous.eq_ignore_ascii_case(column))
        {
            return Err(CellxError::Bridge(format!(
                "열 이름이 중복됩니다: {column}"
            )));
        }
    }
    Ok(())
}

fn find_column(columns: &[String], requested: &str) -> Result<usize> {
    columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case(requested))
        .ok_or_else(|| CellxError::UnknownColumn(requested.to_string()))
}

fn compile_predicate(
    predicate: &FilterExpr,
    columns: &[String],
    parameters: &mut Vec<TransformValue>,
) -> Result<String> {
    match predicate {
        FilterExpr::Compare {
            column,
            operator,
            value,
        } => {
            find_column(columns, column)?;
            if let TransformValue::Number(number) = value {
                if !number.is_finite() {
                    return Err(CellxError::Bridge(
                        "필터 숫자는 유한한 값이어야 합니다".into(),
                    ));
                }
            }
            parameters.push(value.clone());
            Ok(format!(
                "{} {} ?",
                quote_ident(&columns[find_column(columns, column)?]),
                operator.sql()
            ))
        }
        FilterExpr::IsNull { column, negated } => {
            find_column(columns, column)?;
            Ok(format!(
                "{} IS {}NULL",
                quote_ident(&columns[find_column(columns, column)?]),
                if *negated { "NOT " } else { "" }
            ))
        }
        FilterExpr::TextMatch {
            column,
            mode,
            text,
            case_sensitive,
        } => {
            if text.is_empty() {
                return Err(CellxError::Bridge("찾을 텍스트가 비어 있습니다".into()));
            }
            let mut value = format!(
                "CAST({} AS VARCHAR)",
                quote_ident(&columns[find_column(columns, column)?])
            );
            let mut pattern = "?".to_string();
            if !case_sensitive {
                value = format!("lower({value})");
                pattern = "lower(?)".into();
            }
            parameters.push(TransformValue::Text(text.clone()));
            Ok(match mode {
                TextMatchMode::Contains => format!("contains({value}, {pattern})"),
                TextMatchMode::NotContains => {
                    format!("coalesce(NOT contains({value}, {pattern}), TRUE)")
                }
                TextMatchMode::StartsWith => format!("starts_with({value}, {pattern})"),
                TextMatchMode::EndsWith => format!("suffix({value}, {pattern})"),
            })
        }
        FilterExpr::And { conditions } | FilterExpr::Or { conditions } => {
            if conditions.is_empty() {
                return Err(CellxError::Bridge(
                    "AND/OR 조건은 하나 이상의 항목이 필요합니다".into(),
                ));
            }
            let mut parts = Vec::with_capacity(conditions.len());
            for condition in conditions {
                parts.push(format!(
                    "({})",
                    compile_predicate(condition, columns, parameters)?
                ));
            }
            let operator = if matches!(predicate, FilterExpr::And { .. }) {
                " AND "
            } else {
                " OR "
            };
            Ok(parts.join(operator))
        }
        FilterExpr::Not { expression } => Ok(format!(
            "NOT ({})",
            compile_predicate(expression, columns, parameters)?
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Vec<String> {
        vec!["region".into(), "amount".into(), "order date".into()]
    }

    #[test]
    fn compiles_a_parameterized_pipeline_and_tracks_schema() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Filter {
                    predicate: FilterExpr::Compare {
                        column: "region".into(),
                        operator: CompareOperator::Equal,
                        value: TransformValue::Text("Seoul' OR 1=1 --".into()),
                    },
                },
                TransformStep::SelectColumns {
                    columns: vec!["region".into(), "amount".into()],
                },
                TransformStep::CastColumn {
                    column: "amount".into(),
                    target: CastType::Double,
                    invalid_to_null: false,
                },
                TransformStep::Sort {
                    keys: vec![SortKey {
                        column: "amount".into(),
                        descending: true,
                    }],
                },
                TransformStep::Limit { rows: 100 },
            ],
        };

        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan.sql.contains("WHERE \"region\" = ?"));
        assert!(!plan.sql.contains("Seoul"));
        assert!(plan.sql.contains("CAST(\"amount\" AS DOUBLE)"));
        assert!(plan.sql.contains("\"_rid\" ASC"));
        assert_eq!(
            plan.parameters,
            vec![TransformValue::Text("Seoul' OR 1=1 --".into())]
        );
        assert_eq!(plan.output_columns, vec!["region", "amount"]);
    }

    #[test]
    fn skip_index_and_duplicate_steps_extend_the_schema() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Skip { rows: 2 },
                TransformStep::AddIndex {
                    as_name: "Index".into(),
                    start: 1,
                    increment: 1,
                },
                TransformStep::DuplicateColumn {
                    column: "Region".into(),
                    as_name: "region copy".into(),
                },
            ],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan.sql.contains("OFFSET 2"));
        assert!(plan.sql.contains("row_number() OVER (ORDER BY \"_rid\")"));
        assert_eq!(
            plan.output_columns,
            ["region", "amount", "order date", "Index", "region copy"]
        );
        for bad in [
            TransformStep::AddIndex {
                as_name: "AMOUNT".into(),
                start: 0,
                increment: 1,
            },
            TransformStep::DuplicateColumn {
                column: "missing".into(),
                as_name: "x".into(),
            },
            TransformStep::DuplicateColumn {
                column: "region".into(),
                as_name: "_rid".into(),
            },
        ] {
            let pipeline = TransformPipeline {
                source_table: "orders".into(),
                steps: vec![bad],
            };
            assert!(pipeline.compile(&schema()).is_err());
        }
    }

    #[test]
    fn quotes_unusual_column_names() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::SelectColumns {
                columns: vec!["order date".into()],
            }],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan.sql.contains("\"order date\""));
    }

    #[test]
    fn remove_duplicates_keeps_the_first_stable_row_for_each_key() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::RemoveDuplicates {
                columns: vec!["region".into()],
            }],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan
            .sql
            .contains("PARTITION BY \"region\" ORDER BY \"_rid\" ASC"));
        assert!(plan.sql.contains("WHERE \"_cellx_dedup_rank\" = 1"));
        assert_eq!(plan.output_columns, schema());
    }

    #[test]
    fn fill_nulls_uses_a_bound_parameter_and_preserves_schema() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::FillNulls {
                column: "amount".into(),
                value: TransformValue::Number(0.0),
            }],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan.sql.contains("COALESCE(\"amount\", ?)"));
        assert_eq!(plan.parameters, vec![TransformValue::Number(0.0)]);
        assert_eq!(plan.output_columns, schema());
    }

    #[test]
    fn fill_nulls_keeps_parameter_order_when_steps_wrap_each_other() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::FillNulls {
                    column: "amount".into(),
                    value: TransformValue::Number(0.0),
                },
                TransformStep::FillNulls {
                    column: "region".into(),
                    value: TransformValue::Text("unknown".into()),
                },
            ],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(
            plan.sql.find("COALESCE(\"region\", ?)").unwrap()
                < plan.sql.find("COALESCE(\"amount\", ?)").unwrap()
        );
        assert_eq!(
            plan.parameters,
            vec![
                TransformValue::Text("unknown".into()),
                TransformValue::Number(0.0),
            ]
        );
    }

    #[test]
    fn rejects_empty_duplicate_keys_and_unknown_fill_columns() {
        let empty = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::RemoveDuplicates { columns: vec![] }],
        };
        assert!(empty.compile(&schema()).is_err());

        let unknown = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::FillNulls {
                column: "missing".into(),
                value: TransformValue::Text("x".into()),
            }],
        };
        assert!(unknown.compile(&schema()).is_err());
    }

    #[test]
    fn rejects_unknown_columns() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::SelectColumns {
                columns: vec!["missing".into()],
            }],
        };
        assert!(matches!(
            pipeline.compile(&schema()),
            Err(CellxError::UnknownColumn(_))
        ));
    }

    #[test]
    fn rejects_duplicate_renamed_columns() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::RenameColumn {
                from: "region".into(),
                to: "amount".into(),
            }],
        };
        assert!(pipeline.compile(&schema()).is_err());
    }

    #[test]
    fn rejects_invalid_source_names_and_unbounded_limits() {
        let invalid_source = TransformPipeline {
            source_table: "orders; DROP TABLE orders".into(),
            steps: vec![],
        };
        assert!(invalid_source.compile(&schema()).is_err());

        let oversized = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Limit {
                rows: MAX_PIPELINE_LIMIT + 1,
            }],
        };
        assert!(oversized.compile(&schema()).is_err());
    }

    #[test]
    fn rejects_empty_boolean_groups_and_non_finite_numbers() {
        let empty = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Filter {
                predicate: FilterExpr::And { conditions: vec![] },
            }],
        };
        assert!(empty.compile(&schema()).is_err());

        let invalid_number = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Filter {
                predicate: FilterExpr::Compare {
                    column: "amount".into(),
                    operator: CompareOperator::GreaterThan,
                    value: TransformValue::Number(f64::NAN),
                },
            }],
        };
        assert!(invalid_number.compile(&schema()).is_err());
    }
    #[test]
    fn trim_column_wraps_only_the_selected_column_and_preserves_row_identity() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::TrimColumn {
                column: "region".into(),
            }],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan
            .sql
            .contains("TRIM(CAST(\"region\" AS VARCHAR)) AS \"region\""));
        assert!(plan.sql.contains("\"_rid\""));
        assert_eq!(plan.parameters, Vec::<TransformValue>::new());
        assert_eq!(plan.output_columns, schema());
    }

    #[test]
    fn replace_text_uses_bound_parameters_and_keeps_parameter_order() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Filter {
                    predicate: FilterExpr::Compare {
                        column: "region".into(),
                        operator: CompareOperator::Equal,
                        value: TransformValue::Text("Seoul".into()),
                    },
                },
                TransformStep::ReplaceText {
                    column: "region".into(),
                    find: "Seoul'".into(),
                    replace: "Busan".into(),
                },
            ],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan
            .sql
            .contains("REPLACE(CAST(\"region\" AS VARCHAR), ?, ?)"));
        assert!(!plan.sql.contains("Seoul"));
        assert_eq!(
            plan.parameters,
            vec![
                TransformValue::Text("Seoul'".into()),
                TransformValue::Text("Busan".into()),
                TransformValue::Text("Seoul".into()),
            ]
        );
        assert_eq!(plan.output_columns, schema());
    }

    #[test]
    fn split_column_replaces_source_with_parameterized_output_columns() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Filter {
                    predicate: FilterExpr::Compare {
                        column: "region".into(),
                        operator: CompareOperator::Equal,
                        value: TransformValue::Text("Seoul".into()),
                    },
                },
                TransformStep::SplitColumn {
                    column: "region".into(),
                    delimiter: "|".into(),
                    output_columns: vec!["city".into(), "district".into()],
                    trim: true,
                },
            ],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan
            .sql
            .contains("string_split(CAST(\"region\" AS VARCHAR), ?)"));
        assert!(plan.sql.contains("TRIM(list_extract"));
        assert_eq!(
            plan.parameters,
            vec![
                TransformValue::Text("|".into()),
                TransformValue::Text("|".into()),
                TransformValue::Text("Seoul".into()),
            ]
        );
        assert_eq!(
            plan.output_columns,
            vec!["city", "district", "amount", "order date"]
        );
    }

    #[test]
    fn merge_columns_appends_a_new_column_and_controls_null_behavior() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::MergeColumns {
                columns: vec!["region".into(), "order date".into()],
                as_name: "label".into(),
                separator: " / ".into(),
                skip_nulls: false,
            }],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan
            .sql
            .contains("CASE WHEN \"region\" IS NULL OR \"order date\" IS NULL THEN NULL"));
        assert!(plan.sql.contains(
            "concat_ws(?, CAST(\"region\" AS VARCHAR), CAST(\"order date\" AS VARCHAR))"
        ));
        assert_eq!(plan.parameters, vec![TransformValue::Text(" / ".into())]);
        assert_eq!(
            plan.output_columns,
            vec!["region", "amount", "order date", "label"]
        );
    }

    #[test]
    fn unpivot_binds_column_names_and_renumbers_rows_in_source_order() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::UnpivotColumns {
                columns: vec!["AMOUNT".into(), "order date".into()],
                name_column: "attribute".into(),
                value_column: "value".into(),
                keep_nulls: false,
            }],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan
            .sql
            .contains("unnest([CAST(? AS VARCHAR), CAST(? AS VARCHAR)]) AS \"attribute\""));
        assert!(plan
            .sql
            .contains("unnest([\"amount\", \"order date\"]) AS \"value\""));
        assert!(plan
            .sql
            .contains("ORDER BY \"_cellx_source_rid\", \"_cellx_column_order\""));
        assert!(plan.sql.ends_with("WHERE \"value\" IS NOT NULL"));
        // Names come from the schema's spelling, not the request's.
        assert_eq!(
            plan.parameters,
            vec![
                TransformValue::Text("amount".into()),
                TransformValue::Text("order date".into())
            ]
        );
        assert_eq!(plan.output_columns, vec!["region", "attribute", "value"]);

        let keep = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::UnpivotColumns {
                columns: vec!["amount".into()],
                name_column: "k".into(),
                value_column: "v".into(),
                keep_nulls: true,
            }],
        };
        assert!(!keep.compile(&schema()).unwrap().sql.contains("IS NOT NULL"));
    }

    #[test]
    fn unpivot_rejects_clashing_or_missing_columns() {
        let make = |columns: Vec<&str>, name: &str, value: &str| TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::UnpivotColumns {
                columns: columns.into_iter().map(String::from).collect(),
                name_column: name.into(),
                value_column: value.into(),
                keep_nulls: false,
            }],
        };
        assert!(make(vec![], "k", "v").compile(&schema()).is_err());
        assert!(make(vec!["missing"], "k", "v").compile(&schema()).is_err());
        assert!(
            make(vec!["amount"], "region", "v")
                .compile(&schema())
                .is_err(),
            "clashes with a kept column"
        );
        assert!(
            make(vec!["amount"], "k", "K").compile(&schema()).is_err(),
            "name and value columns clash"
        );
        assert!(make(vec!["amount"], "_rid", "v")
            .compile(&schema())
            .is_err());
        assert!(make(vec!["amount"], " ", "v").compile(&schema()).is_err());
        // The unpivoted column's own name may be reused for the output.
        assert!(make(vec!["amount"], "k", "amount")
            .compile(&schema())
            .is_ok());
    }

    #[test]
    fn date_part_appends_a_column_and_reads_text_dates() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::DatePart {
                    column: "order date".into(),
                    part: DatePartKind::YearMonth,
                    as_name: "month".into(),
                },
                TransformStep::DatePart {
                    column: "order date".into(),
                    part: DatePartKind::Weekday,
                    as_name: "weekday".into(),
                },
            ],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan
            .sql
            .contains("strftime(TRY_CAST(\"order date\" AS TIMESTAMP), '%Y-%m') AS \"month\""));
        assert!(plan
            .sql
            .contains("(dayofweek(TRY_CAST(\"order date\" AS TIMESTAMP)) + 1) AS \"weekday\""));
        assert!(plan.parameters.is_empty());
        assert_eq!(
            plan.output_columns,
            vec!["region", "amount", "order date", "month", "weekday"]
        );
        let clash = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::DatePart {
                column: "order date".into(),
                part: DatePartKind::Year,
                as_name: "Amount".into(),
            }],
        };
        assert!(clash.compile(&schema()).is_err());
        let json = serde_json::to_string(&pipeline.steps[0]).unwrap();
        assert_eq!(
            json,
            r#"{"type":"date_part","column":"order date","part":"year_month","as_name":"month"}"#
        );
        let old: TransformStep = serde_json::from_str(
            r#"{"type":"unpivot_columns","columns":["a"],"name_column":"k","value_column":"v"}"#,
        )
        .unwrap();
        assert!(matches!(
            old,
            TransformStep::UnpivotColumns {
                keep_nulls: false,
                ..
            }
        ));
    }

    #[test]
    fn rejects_invalid_split_and_merge_definitions() {
        let invalid_split = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::SplitColumn {
                column: "region".into(),
                delimiter: "".into(),
                output_columns: vec!["city".into(), "district".into()],
                trim: false,
            }],
        };
        let duplicate_split = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::SplitColumn {
                column: "region".into(),
                delimiter: "|".into(),
                output_columns: vec!["amount".into(), "district".into()],
                trim: false,
            }],
        };
        let invalid_merge = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::MergeColumns {
                columns: vec!["region".into()],
                as_name: "label".into(),
                separator: " ".into(),
                skip_nulls: true,
            }],
        };
        assert!(invalid_split.compile(&schema()).is_err());
        assert!(duplicate_split.compile(&schema()).is_err());
        assert!(invalid_merge.compile(&schema()).is_err());
    }

    #[test]
    fn rejects_trim_and_replace_steps_for_unknown_columns() {
        let trim = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::TrimColumn {
                column: "missing".into(),
            }],
        };
        let replace = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::ReplaceText {
                column: "missing".into(),
                find: "a".into(),
                replace: "b".into(),
            }],
        };
        assert!(trim.compile(&schema()).is_err());
        assert!(replace.compile(&schema()).is_err());
    }

    #[test]
    fn union_compiles_schema_aligned_all_and_distinct_queries() {
        let schemas = HashMap::from([(
            "archive".to_string(),
            vec!["AMOUNT".into(), "region".into(), "order date".into()],
        )]);
        let all = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Union {
                table: "archive".into(),
                all: true,
            }],
        };
        let plan = all.compile_with_schemas(&schema(), &schemas).unwrap();
        assert!(plan.sql.contains("UNION ALL"));
        assert!(plan.sql.contains(
            "row_number() OVER (ORDER BY \"_cellx_side\", \"_cellx_order\") AS \"_rid\""
        ));
        assert_eq!(plan.output_columns, schema());
        assert_eq!(all.required_join_tables(), vec!["archive"]);

        let distinct = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Union {
                table: "archive".into(),
                all: false,
            }],
        };
        let plan = distinct.compile_with_schemas(&schema(), &schemas).unwrap();
        assert!(plan.sql.contains("QUALIFY row_number() OVER (PARTITION BY"));
    }

    #[test]
    fn window_functions_compile_partition_order_and_frames() {
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Window {
                    function: WindowFunction::RunningSum,
                    column: Some("amount".into()),
                    partition_by: vec!["region".into()],
                    order_by: vec![SortKey {
                        column: "order date".into(),
                        descending: false,
                    }],
                    offset: 0,
                    as_name: "running_amount".into(),
                },
                TransformStep::Window {
                    function: WindowFunction::Lag,
                    column: Some("amount".into()),
                    partition_by: vec!["region".into()],
                    order_by: vec![SortKey {
                        column: "order date".into(),
                        descending: false,
                    }],
                    offset: 2,
                    as_name: "previous_amount".into(),
                },
                TransformStep::Window {
                    function: WindowFunction::MovingAverage,
                    column: Some("amount".into()),
                    partition_by: vec![],
                    order_by: vec![SortKey {
                        column: "order date".into(),
                        descending: true,
                    }],
                    offset: 3,
                    as_name: "moving_average".into(),
                },
                TransformStep::Window {
                    function: WindowFunction::DenseRank,
                    column: None,
                    partition_by: vec!["region".into()],
                    order_by: vec![SortKey {
                        column: "amount".into(),
                        descending: true,
                    }],
                    offset: 0,
                    as_name: "region_rank".into(),
                },
            ],
        };
        let plan = pipeline.compile(&schema()).unwrap();
        assert!(plan.sql.contains("SUM(\"amount\") OVER (PARTITION BY \"region\" ORDER BY \"order date\" ASC, \"_rid\" ASC ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)"));
        assert!(plan.sql.contains("LAG(\"amount\", 2) OVER"));
        assert!(plan.sql.contains("AVG(\"amount\") OVER (ORDER BY \"order date\" DESC, \"_rid\" ASC ROWS BETWEEN 3 PRECEDING AND CURRENT ROW)"));
        assert!(plan.sql.contains("DENSE_RANK() OVER"));
        assert_eq!(
            plan.output_columns,
            vec![
                "region",
                "amount",
                "order date",
                "running_amount",
                "previous_amount",
                "moving_average",
                "region_rank"
            ]
        );
    }

    #[test]
    fn union_and_window_reject_invalid_schemas_and_definitions() {
        let mismatched = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Union {
                table: "archive".into(),
                all: true,
            }],
        };
        let bad_schema =
            HashMap::from([("archive".to_string(), vec!["region".into(), "other".into()])]);
        assert!(mismatched
            .compile_with_schemas(&schema(), &bad_schema)
            .is_err());

        let no_order = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Window {
                function: WindowFunction::RowNumber,
                column: None,
                partition_by: vec![],
                order_by: vec![],
                offset: 0,
                as_name: "rn".into(),
            }],
        };
        let zero_lag = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Window {
                function: WindowFunction::Lag,
                column: Some("amount".into()),
                partition_by: vec![],
                order_by: vec![SortKey {
                    column: "order date".into(),
                    descending: false,
                }],
                offset: 0,
                as_name: "previous".into(),
            }],
        };
        let duplicate_name = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Window {
                function: WindowFunction::Rank,
                column: None,
                partition_by: vec![],
                order_by: vec![SortKey {
                    column: "amount".into(),
                    descending: false,
                }],
                offset: 0,
                as_name: "amount".into(),
            }],
        };
        assert!(no_order.compile(&schema()).is_err());
        assert!(zero_lag.compile(&schema()).is_err());
        assert!(duplicate_name.compile(&schema()).is_err());
    }

    #[test]
    fn sql_step_compiles_only_with_probed_columns() {
        let step: TransformStep =
            serde_json::from_str(r#"{"type":"sql","sql":"SELECT region FROM input"}"#).unwrap();
        assert_eq!(
            step,
            TransformStep::Sql {
                sql: "SELECT region FROM input".into(),
                tables: Vec::new()
            }
        );
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Join {
                    table: "regions".into(),
                    left_column: "region".into(),
                    right_column: "region".into(),
                    kind: JoinKind::Left,
                    suffix: "_r".into(),
                },
                TransformStep::Sql {
                    sql: "SELECT * FROM input JOIN managers USING (region)".into(),
                    tables: vec!["managers".into()],
                },
            ],
        };
        assert_eq!(pipeline.required_join_tables(), vec!["regions", "managers"]);
        assert_eq!(pipeline.join_union_tables(), vec!["regions"]);

        let only_sql = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::Sql {
                sql: "SELECT region AS r FROM input -- note".into(),
                tables: Vec::new(),
            }],
        };
        let error = only_sql.compile(&schema()).unwrap_err();
        assert!(error.to_string().contains("SQL 단계의 열을 알 수 없습니다"));
        let probed = HashMap::from([(0, vec!["r".to_string()])]);
        let plan = only_sql
            .compile_with_options(&schema(), &HashMap::new(), &HashSet::new(), &probed)
            .unwrap();
        assert_eq!(plan.output_columns, vec!["r"]);
        assert!(plan.sql.contains("WITH input AS (SELECT"), "{}", plan.sql);
        assert!(
            plan.sql.contains("-- note\n)"),
            "the statement ends on its own line: {}",
            plan.sql
        );
        for bad in [
            vec!["_RID".to_string()],
            vec!["a".into(), "A".into()],
            vec![],
        ] {
            let probed = HashMap::from([(0, bad)]);
            assert!(only_sql
                .compile_with_options(&schema(), &HashMap::new(), &HashSet::new(), &probed)
                .is_err());
        }
    }
}
