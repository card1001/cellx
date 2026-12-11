//! The data model: relationships between data sheets and named measures
//! (Excel Power Pivot's model, `docs/design/data-model.md`).
//!
//! A relationship runs from a key column of the *many* table (Excel
//! `fromTable`·`fromColumn`) to a unique key column of the *one* table
//! (`toTable`·`toColumn`). Filters flow from the one side to the many side, so
//! a query starts at a base (many-side) table and `LEFT JOIN`s the one-side
//! tables it needs along the relationships. Since one-side keys are unique the
//! join never adds rows, and sums over the base table stay exact.
//!
//! Relationships are kept when a data sheet is dropped or replaced; their
//! [`RelationshipState`] then says why they cannot be used, and a join through
//! them fails with that reason.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::data::{quote_ident, ColumnInfo, ColumnKind, DataStore};
use crate::error::{CellxError, Result};
use crate::value::Scalar;
use crate::workbook::Workbook;

/// Relationships between data sheets and measures. A workbook has one; the
/// project saves it as `model.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DataModel {
    #[serde(default)]
    pub relationships: Vec<Relationship>,
    #[serde(default)]
    pub measures: Vec<Measure>,
}

impl DataModel {
    pub fn is_empty(&self) -> bool {
        self.relationships.is_empty() && self.measures.is_empty()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Relationship {
    pub id: u32,
    /// The many side (Excel fromTable·fromColumn).
    pub from_table: String,
    pub from_column: String,
    /// The one side, a unique key (Excel toTable·toColumn).
    pub to_table: String,
    pub to_column: String,
}

impl Relationship {
    /// `sales[cid] → customers[cid]`, for messages.
    pub fn label(&self) -> String {
        format!(
            "{}[{}] → {}[{}]",
            self.from_table, self.from_column, self.to_table, self.to_column
        )
    }
}

/// A named aggregate expression (a small DAX subset, [`crate::measure`]).
/// Kept as written and parsed again when used.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Measure {
    pub name: String,
    /// Home table (for display, like Excel).
    pub table: String,
    pub expression: String,
    #[serde(default)]
    pub decimals: Option<u8>,
}

/// Whether a relationship can be used now. Relationships are saved whatever
/// their state; one that is not `Ok` makes every join through it fail.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RelationshipState {
    Ok,
    /// The data sheet was dropped.
    MissingTable {
        table: String,
    },
    /// The data sheet was replaced without this column (`표[열]`).
    MissingColumn {
        column: String,
    },
    /// The one-side key is no longer unique; a few repeated keys.
    DuplicateKeys {
        examples: Vec<String>,
    },
    /// The key columns hold different kinds of values (their SQL types).
    TypeMismatch {
        from: String,
        to: String,
    },
    /// A second path between two tables (only from a hand-edited project:
    /// adding such a relationship is refused).
    Ambiguous {
        from: String,
        to: String,
    },
    /// Part of a loop of relationships (same).
    Cycle,
}

impl RelationshipState {
    pub fn is_ok(&self) -> bool {
        matches!(self, RelationshipState::Ok)
    }

    pub fn message(&self) -> String {
        match self {
            RelationshipState::Ok => "사용 가능".into(),
            RelationshipState::MissingTable { table } => {
                format!("데이터 시트 '{table}'이(가) 없습니다")
            }
            RelationshipState::MissingColumn { column } => format!("열 {column}이(가) 없습니다"),
            RelationshipState::DuplicateKeys { examples } => format!(
                "관련 표의 키가 고유하지 않습니다 (중복 예: {})",
                examples.join(", ")
            ),
            RelationshipState::TypeMismatch { from, to } => {
                format!("두 키 열의 형식이 다릅니다 ({from}, {to})")
            }
            RelationshipState::Ambiguous { from, to } => {
                format!("'{from}'에서 '{to}'(으)로 가는 관계 경로가 둘 이상입니다")
            }
            RelationshipState::Cycle => "관계가 순환합니다".into(),
        }
    }
}

/// A relationship with its current state, for the relationships dialog.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct RelationshipStatus {
    #[serde(flatten)]
    pub relationship: Relationship,
    pub status: RelationshipState,
    pub message: String,
}

/// A relationship the data would allow, offered in the relationships dialog.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct RelationshipSuggestion {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
}

/// The joins a query over several related tables needs: the base table
/// first, then each one-side table once, every one joined to a table before it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct JoinPlan {
    /// Canonical table names; the alias of `tables[i]` is `t{i}`.
    pub tables: Vec<String>,
    pub joins: Vec<JoinStep>,
}

/// `LEFT JOIN tables[to] ON tables[from].from_column = tables[to].to_column`.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct JoinStep {
    pub relationship: u32,
    pub from: usize,
    pub from_column: String,
    pub to: usize,
    pub to_column: String,
}

impl JoinPlan {
    pub fn base(&self) -> &str {
        &self.tables[0]
    }

    /// The alias of a table in the plan (`t0` is the base), case-insensitively.
    pub fn alias(&self, table: &str) -> Option<String> {
        self.tables
            .iter()
            .position(|t| t.eq_ignore_ascii_case(table))
            .map(|i| format!("t{i}"))
    }

    /// `t1."region"`: a column of a table in the plan, for SELECT, WHERE and GROUP BY.
    pub fn column_sql(&self, table: &str, column: &str) -> Option<String> {
        self.alias(table)
            .map(|a| format!("{a}.{}", quote_ident(column)))
    }

    /// `"sales" AS t0 LEFT JOIN "customers" AS t1 ON t0."cid" = t1."cid" …`,
    /// to follow `FROM`.
    pub fn from_sql(&self) -> String {
        let mut sql = format!("{} AS t0", quote_ident(&self.tables[0]));
        for j in &self.joins {
            sql.push_str(&format!(
                " LEFT JOIN {} AS t{to} ON t{from}.{} = t{to}.{}",
                quote_ident(&self.tables[j.to]),
                quote_ident(&j.from_column),
                quote_ident(&j.to_column),
                to = j.to,
                from = j.from,
            ));
        }
        sql
    }
}

fn bad(message: impl Into<String>) -> CellxError {
    CellxError::Bridge(message.into())
}

/// Key columns are compatible when they hold the same kind of value (integer
/// and decimal numbers mix). Text never matches numbers, as in Excel.
fn compatible(a: ColumnKind, b: ColumnKind) -> bool {
    a == b && a != ColumnKind::Other
}

/// The relationship graph: accepted relationships as many → one edges over
/// lower-cased table names. Accepted edges never form a cycle or a second
/// path between two tables, so the tables reachable from any table form a tree.
#[derive(Default)]
struct Graph {
    /// from (lower case) → [(to (lower case), relationship index)]
    out: HashMap<String, Vec<(String, usize)>>,
    /// to → [from]
    inc: HashMap<String, Vec<String>>,
}

impl Graph {
    fn reach(&self, start: &str) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut stack = vec![start.to_string()];
        while let Some(t) = stack.pop() {
            if seen.insert(t.clone()) {
                for (to, _) in self.out.get(&t).into_iter().flatten() {
                    stack.push(to.clone());
                }
            }
        }
        seen
    }

    fn ancestors(&self, start: &str) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut stack = vec![start.to_string()];
        while let Some(t) = stack.pop() {
            if seen.insert(t.clone()) {
                for from in self.inc.get(&t).into_iter().flatten() {
                    stack.push(from.clone());
                }
            }
        }
        seen
    }

    /// Why the edge `from → to` cannot be added, as (state, lower-case pair
    /// for an ambiguous path).
    fn refuse(&self, from: &str, to: &str) -> Option<(bool, (String, String))> {
        if from == to || self.reach(to).contains(from) {
            return Some((true, (String::new(), String::new())));
        }
        // A new path x → … → from → to → … → y is a second one exactly when x
        // already reached y.
        let below: HashSet<String> = self.reach(to);
        let mut above: Vec<String> = self.ancestors(from).into_iter().collect();
        above.sort();
        for x in above {
            let mut hits: Vec<String> = self.reach(&x).intersection(&below).cloned().collect();
            hits.sort();
            if let Some(y) = hits.into_iter().next() {
                return Some((false, (x, y)));
            }
        }
        None
    }

    fn add(&mut self, from: &str, to: &str, index: usize) {
        self.out
            .entry(from.to_string())
            .or_default()
            .push((to.to_string(), index));
        self.inc
            .entry(to.to_string())
            .or_default()
            .push(from.to_string());
    }

    /// The relationships from `base` to `target`, in order (empty when they
    /// are the same table, `None` when `target` cannot be reached).
    fn path(&self, base: &str, target: &str) -> Option<Vec<usize>> {
        if base == target {
            return Some(Vec::new());
        }
        for (to, index) in self.out.get(base).into_iter().flatten() {
            if let Some(mut rest) = self.path(to, target) {
                rest.insert(0, *index);
                return Some(rest);
            }
        }
        None
    }
}

/// Builds the graph of the relationships in order. Each one is accepted
/// unless it closes a cycle or adds a second path; the refused ones get their
/// structural state (in the same order as `rels`).
fn structure(rels: &[Relationship]) -> (Graph, Vec<Option<RelationshipState>>) {
    let mut graph = Graph::default();
    let mut spelling: HashMap<String, String> = HashMap::new();
    let mut states = Vec::with_capacity(rels.len());
    for (i, r) in rels.iter().enumerate() {
        let from = r.from_table.to_lowercase();
        let to = r.to_table.to_lowercase();
        spelling
            .entry(from.clone())
            .or_insert_with(|| r.from_table.clone());
        spelling
            .entry(to.clone())
            .or_insert_with(|| r.to_table.clone());
        match graph.refuse(&from, &to) {
            Some((true, _)) => states.push(Some(RelationshipState::Cycle)),
            Some((false, (x, y))) => states.push(Some(RelationshipState::Ambiguous {
                from: spelling.get(&x).cloned().unwrap_or(x),
                to: spelling.get(&y).cloned().unwrap_or(y),
            })),
            None => {
                graph.add(&from, &to, i);
                states.push(None);
            }
        }
    }
    (graph, states)
}

/// One-side key check results, by (table, column) and the table's version.
pub(crate) type KeyCache = HashMap<(String, String), (u64, Vec<String>)>;

/// Repeated non-empty keys of `table[column]` (at most five; empty: unique).
/// Empty keys never match in a join, so they may repeat.
fn duplicate_keys(
    data: &DataStore,
    cache: &mut KeyCache,
    table: &str,
    column: &str,
) -> Result<Vec<String>> {
    let version = data.version(table);
    let key = (table.to_lowercase(), column.to_lowercase());
    if let Some((v, examples)) = cache.get(&key) {
        if *v == version {
            return Ok(examples.clone());
        }
    }
    let (t, c) = (quote_ident(table), quote_ident(column));
    let repeated = match data.scalar(
        &format!("SELECT count({c}) - count(DISTINCT {c}) FROM {t}"),
        &[],
    )? {
        Scalar::Number(n) => n > 0.0,
        _ => false,
    };
    let examples = if repeated {
        let (_, rows, _) = data.rows(
            &format!(
                "SELECT CAST({c} AS VARCHAR) FROM {t} WHERE {c} IS NOT NULL
                 GROUP BY {c} HAVING count(*) > 1 ORDER BY {c} LIMIT 5"
            ),
            &[],
            5,
        )?;
        rows.into_iter()
            .map(|r| match r.into_iter().next() {
                Some(Scalar::Text(s)) => s,
                Some(Scalar::Number(n)) => n.to_string(),
                Some(Scalar::Bool(b)) => b.to_string(),
                _ => String::new(),
            })
            .collect()
    } else {
        Vec::new()
    };
    cache.insert(key, (version, examples.clone()));
    Ok(examples)
}

fn column_of(data: &mut DataStore, table: &str, column: &str) -> Result<Option<ColumnInfo>> {
    match data.column(table, column) {
        Ok(c) => Ok(Some(c)),
        Err(CellxError::UnknownColumn(_)) | Err(CellxError::UnknownTable(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// What the data says about a relationship now: the tables and columns exist,
/// the key kinds match and the one-side key is unique.
fn data_state(
    data: &mut DataStore,
    cache: &mut KeyCache,
    r: &Relationship,
) -> Result<RelationshipState> {
    let Some(from_table) = data.canonical_table(&r.from_table) else {
        return Ok(RelationshipState::MissingTable {
            table: r.from_table.clone(),
        });
    };
    let Some(to_table) = data.canonical_table(&r.to_table) else {
        return Ok(RelationshipState::MissingTable {
            table: r.to_table.clone(),
        });
    };
    let Some(from) = column_of(data, &from_table, &r.from_column)? else {
        return Ok(RelationshipState::MissingColumn {
            column: format!("{}[{}]", r.from_table, r.from_column),
        });
    };
    let Some(to) = column_of(data, &to_table, &r.to_column)? else {
        return Ok(RelationshipState::MissingColumn {
            column: format!("{}[{}]", r.to_table, r.to_column),
        });
    };
    if !compatible(from.kind, to.kind) {
        return Ok(RelationshipState::TypeMismatch {
            from: from.sql_type,
            to: to.sql_type,
        });
    }
    let examples = duplicate_keys(data, cache, &to_table, &to.name)?;
    if !examples.is_empty() {
        return Ok(RelationshipState::DuplicateKeys { examples });
    }
    Ok(RelationshipState::Ok)
}

impl Workbook {
    /// The relationships and measures.
    pub fn data_model(&self) -> &DataModel {
        &self.data_model
    }

    /// Bumped on every change to relationships or measures (for result caches).
    pub fn model_version(&self) -> u64 {
        self.model_version
    }

    /// Replaces the model as saved (opening a project); states are worked out
    /// when asked.
    pub(crate) fn set_data_model(&mut self, model: DataModel) {
        self.data_model = model;
        self.model_version = self.model_version.wrapping_add(1);
    }

    /// Adds a relationship from `from_table[from_column]` (many side) to
    /// `to_table[to_column]` (one side, unique key). Refused when a table or
    /// column is missing, the key kinds differ, the one-side key repeats, or
    /// it would close a cycle or make a second path between two tables.
    pub fn add_relationship(
        &mut self,
        from_table: &str,
        from_column: &str,
        to_table: &str,
        to_column: &str,
    ) -> Result<Relationship> {
        let data = self.data();
        let from_t = data
            .canonical_table(from_table)
            .ok_or_else(|| CellxError::UnknownTable(from_table.to_string()))?;
        let to_t = data
            .canonical_table(to_table)
            .ok_or_else(|| CellxError::UnknownTable(to_table.to_string()))?;
        let from_c = data.column(&from_t, from_column)?;
        let to_c = data.column(&to_t, to_column)?;
        let candidate = Relationship {
            id: self
                .data_model
                .relationships
                .iter()
                .map(|r| r.id)
                .max()
                .unwrap_or(0)
                + 1,
            from_table: from_t,
            from_column: from_c.name,
            to_table: to_t,
            to_column: to_c.name,
        };
        if self.data_model.relationships.iter().any(|r| {
            r.from_table.eq_ignore_ascii_case(&candidate.from_table)
                && r.from_column.eq_ignore_ascii_case(&candidate.from_column)
                && r.to_table.eq_ignore_ascii_case(&candidate.to_table)
                && r.to_column.eq_ignore_ascii_case(&candidate.to_column)
        }) {
            return Err(bad(format!("이미 있는 관계입니다: {}", candidate.label())));
        }
        let mut all = self.data_model.relationships.clone();
        all.push(candidate.clone());
        let (_, structural) = structure(&all);
        if let Some(Some(state)) = structural.last() {
            return Err(bad(format!("관계를 만들 수 없습니다: {}", state.message())));
        }
        let state = data_state(&mut self.data, &mut self.key_cache, &candidate)?;
        if !state.is_ok() {
            return Err(bad(format!("관계를 만들 수 없습니다: {}", state.message())));
        }
        self.data_model.relationships.push(candidate.clone());
        self.model_version = self.model_version.wrapping_add(1);
        // Data-sheet formulas over related tables follow the relationships.
        self.recalc()?;
        Ok(candidate)
    }

    /// Replaces the measures (after [`crate::measure`] checked them).
    pub(crate) fn set_measures(&mut self, measures: Vec<Measure>) {
        self.data_model.measures = measures;
        self.model_version = self.model_version.wrapping_add(1);
    }

    /// The tables `table` reaches along usable-shaped relationships (itself
    /// included), lower-cased: DAX's expanded table, which `ALL(table)` clears.
    pub(crate) fn model_reach(&self, table: &str) -> HashSet<String> {
        let (graph, _) = structure(&self.data_model.relationships);
        graph.reach(&table.to_lowercase())
    }

    pub fn delete_relationship(&mut self, id: u32) -> Result<()> {
        let before = self.data_model.relationships.len();
        self.data_model.relationships.retain(|r| r.id != id);
        if self.data_model.relationships.len() == before {
            return Err(bad("관계를 찾을 수 없습니다"));
        }
        self.model_version = self.model_version.wrapping_add(1);
        self.recalc()?;
        Ok(())
    }

    /// Every relationship with whether it can be used now (after data sheets
    /// were dropped, replaced or edited).
    pub fn relationship_states(&mut self) -> Result<Vec<RelationshipStatus>> {
        let rels = self.data_model.relationships.clone();
        let (_, structural) = structure(&rels);
        let mut out = Vec::with_capacity(rels.len());
        for (r, s) in rels.into_iter().zip(structural) {
            let state = match s {
                Some(state) => state,
                None => data_state(&mut self.data, &mut self.key_cache, &r)?,
            };
            out.push(RelationshipStatus {
                message: state.message(),
                relationship: r,
                status: state,
            });
        }
        Ok(out)
    }

    /// Relationships that could be added now between columns of the same name:
    /// compatible kinds, a unique one-side key, no cycle or second path. When
    /// both sides are unique only one direction is offered (from the table
    /// with more rows). Each suggestion is checked against the current model
    /// alone, so adding one can rule out another.
    pub fn suggest_relationships(&mut self) -> Result<Vec<RelationshipSuggestion>> {
        let mut tables = Vec::new();
        for name in self.data.table_names()? {
            tables.push(self.data.table_info(&name)?);
        }
        // Larger tables first: the first direction tried is the likelier one.
        tables.sort_by(|a, b| b.rows.cmp(&a.rows).then_with(|| a.name.cmp(&b.name)));
        let rels = self.data_model.relationships.clone();
        let mut out = Vec::new();
        for (i, a) in tables.iter().enumerate() {
            for b in &tables[i + 1..] {
                for ac in &a.columns {
                    let Some(bc) = b
                        .columns
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(&ac.name))
                    else {
                        continue;
                    };
                    for (from, fc, to, tc) in [(a, ac, b, bc), (b, bc, a, ac)] {
                        // An empty table's key is trivially unique: no evidence.
                        if to.rows == 0 {
                            continue;
                        }
                        let candidate = Relationship {
                            id: 0,
                            from_table: from.name.clone(),
                            from_column: fc.name.clone(),
                            to_table: to.name.clone(),
                            to_column: tc.name.clone(),
                        };
                        let mut all = rels.clone();
                        all.push(candidate.clone());
                        if structure(&all).1.last().is_some_and(Option::is_some) {
                            continue;
                        }
                        if data_state(&mut self.data, &mut self.key_cache, &candidate)?.is_ok() {
                            out.push(RelationshipSuggestion {
                                from_table: candidate.from_table,
                                from_column: candidate.from_column,
                                to_table: candidate.to_table,
                                to_column: candidate.to_column,
                            });
                            break;
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// The joins from `base` (a many-side table) to each of `tables` along the
    /// relationships. Fails when a table cannot be reached from `base`
    /// (relationships only lead from the many side to the one side) or a
    /// relationship on the way cannot be used.
    pub fn model_join(&mut self, base: &str, tables: &[&str]) -> Result<JoinPlan> {
        plan_join(
            &mut self.data,
            &mut self.key_cache,
            &self.data_model.relationships,
            base,
            tables,
        )
    }
}

/// The relationships and one-side key cache a formula needs to join related
/// data sheets ([`crate::bridge::JoinPlanner`]), borrowed from a workbook.
pub(crate) struct ModelJoins<'a> {
    pub rels: &'a [Relationship],
    pub key_cache: &'a mut KeyCache,
}

impl crate::bridge::JoinPlanner for ModelJoins<'_> {
    fn reaches(&self, base: &str, table: &str) -> bool {
        let (graph, _) = structure(self.rels);
        graph
            .path(&base.to_lowercase(), &table.to_lowercase())
            .is_some()
    }

    fn plan(&mut self, store: &mut DataStore, base: &str, tables: &[&str]) -> Result<JoinPlan> {
        plan_join(store, self.key_cache, self.rels, base, tables)
    }
}

/// [`Workbook::model_join`] over borrowed parts.
fn plan_join(
    data: &mut DataStore,
    key_cache: &mut KeyCache,
    rels: &[Relationship],
    base: &str,
    tables: &[&str],
) -> Result<JoinPlan> {
    let base_t = data
        .canonical_table(base)
        .ok_or_else(|| CellxError::UnknownTable(base.to_string()))?;
    let (graph, _) = structure(rels);
    let mut plan = JoinPlan {
        tables: vec![base_t.clone()],
        joins: Vec::new(),
    };
    let mut checked: HashSet<usize> = HashSet::new();
    for table in tables {
        // A dropped table is still found through its relationship, whose
        // state then says what is wrong.
        let target = data
            .canonical_table(table)
            .unwrap_or_else(|| table.to_string());
        let Some(path) = graph.path(&base_t.to_lowercase(), &target.to_lowercase()) else {
            if !data.has_table(&target) {
                return Err(CellxError::UnknownTable(target));
            }
            return Err(bad(format!(
                "'{target}' 표는 '{base_t}' 표에서 관계로 닿지 않습니다 (관계는 다 쪽 표에서 일 쪽 표로 이어집니다)"
            )));
        };
        for index in path {
            let r = &rels[index];
            if checked.insert(index) {
                let state = data_state(data, key_cache, r)?;
                if !state.is_ok() {
                    return Err(bad(format!(
                        "관계 {}을(를) 쓸 수 없습니다: {}",
                        r.label(),
                        state.message()
                    )));
                }
            }
            if plan.alias(&r.to_table).is_some() {
                continue;
            }
            let from = plan
                .tables
                .iter()
                .position(|t| t.eq_ignore_ascii_case(&r.from_table))
                .ok_or_else(|| bad("관계 경로를 만들 수 없습니다"))?;
            let to_name = data
                .canonical_table(&r.to_table)
                .unwrap_or_else(|| r.to_table.clone());
            plan.tables.push(to_name);
            plan.joins.push(JoinStep {
                relationship: r.id,
                from,
                from_column: r.from_column.clone(),
                to: plan.tables.len() - 1,
                to_column: r.to_column.clone(),
            });
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(id: u32, from: &str, to: &str) -> Relationship {
        Relationship {
            id,
            from_table: from.into(),
            from_column: "k".into(),
            to_table: to.into(),
            to_column: "k".into(),
        }
    }

    #[test]
    fn structure_accepts_star_and_snowflake() {
        let rels = vec![
            rel(1, "sales", "customers"),
            rel(2, "sales", "products"),
            rel(3, "customers", "regions"),
        ];
        let (graph, states) = structure(&rels);
        assert!(states.iter().all(Option::is_none));
        assert_eq!(graph.path("sales", "regions"), Some(vec![0, 2]));
        assert_eq!(graph.path("sales", "sales"), Some(vec![]));
        // Filters do not flow from the many side up.
        assert_eq!(graph.path("customers", "sales"), None);
    }

    #[test]
    fn structure_refuses_cycles_and_second_paths() {
        let rels = vec![
            rel(1, "a", "b"),
            rel(2, "b", "c"),
            rel(3, "c", "a"), // a → b → c → a
            rel(4, "a", "c"), // a → c and a → b → c
            rel(5, "d", "d"), // to itself
            rel(6, "x", "a"),
            rel(7, "x", "c"), // x → a → b → c and x → c
            rel(8, "A", "B"), // the same pair again, other case
        ];
        let (_, states) = structure(&rels);
        assert_eq!(states[0], None);
        assert_eq!(states[1], None);
        assert_eq!(states[2], Some(RelationshipState::Cycle));
        assert_eq!(
            states[3],
            Some(RelationshipState::Ambiguous {
                from: "a".into(),
                to: "c".into()
            })
        );
        assert_eq!(states[4], Some(RelationshipState::Cycle));
        assert_eq!(states[5], None);
        assert_eq!(
            states[6],
            Some(RelationshipState::Ambiguous {
                from: "x".into(),
                to: "c".into()
            })
        );
        assert_eq!(
            states[7],
            Some(RelationshipState::Ambiguous {
                from: "a".into(),
                to: "b".into()
            })
        );
    }

    /// sales(sid, cid, pid, amount) → customers(cid, region_id) → regions(region_id, name),
    /// sales → products(pid, category).
    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let d = wb.data();
        d.create_table_from_sql(
            "sales",
            "SELECT * FROM (VALUES (1, 10, 'p1', 5.0::DOUBLE), (2, 10, 'p2', 7.0), (3, 11, 'p1', 1.0), (4, 99, 'p1', 2.0), (5, NULL, 'p2', 4.0))
             AS t(sid, cid, pid, amount)",
        )
        .unwrap();
        d.create_table_from_sql(
            "customers",
            "SELECT * FROM (VALUES (10::BIGINT, 1), (11, 2), (NULL, 2), (NULL, 1)) AS t(cid, region_id)",
        )
        .unwrap();
        d.create_table_from_sql(
            "regions",
            "SELECT * FROM (VALUES (1, '서울'), (2, '부산')) AS t(region_id, name)",
        )
        .unwrap();
        d.create_table_from_sql(
            "products",
            "SELECT * FROM (VALUES ('p1', 'A'), ('p2', 'B')) AS t(pid, category)",
        )
        .unwrap();
        wb
    }

    #[test]
    fn add_relationship_validates() {
        let mut wb = book();
        // Canonical spellings are stored; an integer key matches a BIGINT key.
        let r = wb
            .add_relationship("SALES", "CID", "customers", "cid")
            .unwrap();
        assert_eq!(
            (r.id, r.from_table.as_str(), r.from_column.as_str()),
            (1, "sales", "cid")
        );
        let v = wb.model_version();
        // Missing table and column.
        assert!(matches!(
            wb.add_relationship("nope", "k", "customers", "cid"),
            Err(CellxError::UnknownTable(_))
        ));
        assert!(matches!(
            wb.add_relationship("sales", "nope", "customers", "cid"),
            Err(CellxError::UnknownColumn(_))
        ));
        // Text to number.
        let e = wb
            .add_relationship("products", "pid", "customers", "cid")
            .unwrap_err()
            .to_string();
        assert!(e.contains("형식"), "{e}");
        // The one side repeats (region_id 1 and 2 twice each): refused with examples.
        let e = wb
            .add_relationship("regions", "region_id", "customers", "region_id")
            .unwrap_err()
            .to_string();
        assert!(e.contains("고유하지") && e.contains("1, 2"), "{e}");
        // The same relationship again.
        let e = wb
            .add_relationship("sales", "cid", "customers", "cid")
            .unwrap_err()
            .to_string();
        assert!(e.contains("이미"), "{e}");
        assert_eq!(wb.model_version(), v);
        wb.add_relationship("customers", "region_id", "regions", "region_id")
            .unwrap();
        wb.add_relationship("sales", "pid", "products", "pid")
            .unwrap();
        // regions → sales would loop; sales → regions is a second path.
        let e = wb
            .add_relationship("regions", "region_id", "sales", "sid")
            .unwrap_err()
            .to_string();
        assert!(e.contains("순환"), "{e}");
        let e = wb
            .add_relationship("sales", "sid", "regions", "region_id")
            .unwrap_err()
            .to_string();
        assert!(e.contains("둘 이상"), "{e}");
        assert_eq!(wb.data_model().relationships.len(), 3);
        assert!(wb
            .relationship_states()
            .unwrap()
            .iter()
            .all(|s| s.status.is_ok()));
        wb.delete_relationship(3).unwrap();
        assert!(wb.delete_relationship(3).is_err());
        assert_eq!(wb.data_model().relationships.len(), 2);
    }

    #[test]
    fn suggests_same_named_columns_with_a_unique_side() {
        let mut wb = book();
        let list = |wb: &mut Workbook| -> Vec<String> {
            wb.suggest_relationships()
                .unwrap()
                .into_iter()
                .map(|s| {
                    format!(
                        "{}[{}]>{}[{}]",
                        s.from_table, s.from_column, s.to_table, s.to_column
                    )
                })
                .collect()
        };
        let mut found = list(&mut wb);
        found.sort();
        assert_eq!(
            found,
            [
                "customers[region_id]>regions[region_id]",
                "sales[cid]>customers[cid]",
                "sales[pid]>products[pid]"
            ]
        );
        wb.add_relationship("sales", "cid", "customers", "cid")
            .unwrap();
        assert_eq!(list(&mut wb).len(), 2);
    }

    #[test]
    fn join_plan_and_left_join_sql() {
        let mut wb = book();
        wb.add_relationship("sales", "cid", "customers", "cid")
            .unwrap();
        wb.add_relationship("customers", "region_id", "regions", "region_id")
            .unwrap();
        wb.add_relationship("sales", "pid", "products", "pid")
            .unwrap();
        let plan = wb
            .model_join("sales", &["regions", "Products", "customers", "sales"])
            .unwrap();
        assert_eq!(
            plan.tables,
            vec!["sales", "customers", "regions", "products"]
        );
        assert_eq!(
            plan.from_sql(),
            "\"sales\" AS t0 LEFT JOIN \"customers\" AS t1 ON t0.\"cid\" = t1.\"cid\" \
             LEFT JOIN \"regions\" AS t2 ON t1.\"region_id\" = t2.\"region_id\" \
             LEFT JOIN \"products\" AS t3 ON t0.\"pid\" = t3.\"pid\""
        );
        assert_eq!(plan.column_sql("REGIONS", "name").unwrap(), "t2.\"name\"");
        // Every sales row stays (unmatched and empty keys give empty values),
        // so the total over the base table is exact.
        let sql = format!(
            "SELECT {r}, sum(t0.amount), count(*) FROM {} GROUP BY ALL ORDER BY {r} NULLS LAST",
            plan.from_sql(),
            r = plan.column_sql("regions", "name").unwrap()
        );
        let (_, rows, _) = wb.data().rows(&sql, &[], 10).unwrap();
        assert_eq!(
            rows,
            vec![
                vec![
                    Scalar::Text("부산".into()),
                    Scalar::Number(1.0),
                    Scalar::Number(1.0)
                ],
                vec![
                    Scalar::Text("서울".into()),
                    Scalar::Number(12.0),
                    Scalar::Number(2.0)
                ],
                vec![Scalar::Empty, Scalar::Number(6.0), Scalar::Number(2.0)],
            ]
        );
        // The one side cannot reach the many side.
        let e = wb
            .model_join("customers", &["sales"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("닿지 않습니다"), "{e}");
        assert!(matches!(
            wb.model_join("sales", &["nope"]),
            Err(CellxError::UnknownTable(_))
        ));
        // Only the needed tables are joined.
        let plan = wb.model_join("customers", &["regions"]).unwrap();
        assert_eq!(plan.tables, vec!["customers", "regions"]);
    }

    #[test]
    fn states_after_dropping_and_replacing_data_sheets() {
        let mut wb = book();
        wb.add_relationship("sales", "cid", "customers", "cid")
            .unwrap();
        wb.add_relationship("customers", "region_id", "regions", "region_id")
            .unwrap();
        let states = |wb: &mut Workbook| -> Vec<RelationshipState> {
            wb.relationship_states()
                .unwrap()
                .into_iter()
                .map(|s| s.status)
                .collect()
        };
        assert_eq!(
            states(&mut wb),
            vec![RelationshipState::Ok, RelationshipState::Ok]
        );

        wb.drop_table("regions").unwrap();
        assert_eq!(
            states(&mut wb)[1],
            RelationshipState::MissingTable {
                table: "regions".into()
            }
        );
        let e = wb
            .model_join("sales", &["regions"])
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("customers[region_id] → regions[region_id]") && e.contains("없습니다"),
            "{e}"
        );
        // The rest of the model still works.
        assert!(wb.model_join("sales", &["customers"]).is_ok());

        // Replaced with repeated keys.
        wb.data()
            .create_table_from_sql(
                "regions",
                "SELECT * FROM (VALUES (1, 'a'), (1, 'b'), (2, 'c')) AS t(region_id, name)",
            )
            .unwrap();
        assert_eq!(
            states(&mut wb)[1],
            RelationshipState::DuplicateKeys {
                examples: vec!["1".into()]
            }
        );
        assert!(wb
            .model_join("sales", &["regions"])
            .unwrap_err()
            .to_string()
            .contains("고유하지"));
        // Replaced with text keys.
        wb.data()
            .create_table_from_sql(
                "regions",
                "SELECT * FROM (VALUES ('1', 'a')) AS t(region_id, name)",
            )
            .unwrap();
        assert!(matches!(
            states(&mut wb)[1],
            RelationshipState::TypeMismatch { .. }
        ));
        // Replaced without the key column.
        wb.data()
            .create_table_from_sql("regions", "SELECT 1 AS id")
            .unwrap();
        assert_eq!(
            states(&mut wb)[1],
            RelationshipState::MissingColumn {
                column: "regions[region_id]".into()
            }
        );
        // Replaced as before: usable again.
        wb.data()
            .create_table_from_sql(
                "regions",
                "SELECT * FROM (VALUES (1, 'a'), (2, 'b')) AS t(region_id, name)",
            )
            .unwrap();
        assert_eq!(
            states(&mut wb),
            vec![RelationshipState::Ok, RelationshipState::Ok]
        );
        // An edit that makes the key repeat is seen (the table's version changed).
        let rid = 2;
        wb.update_data_cell("regions", rid, "region_id", "1")
            .unwrap();
        assert!(matches!(
            states(&mut wb)[1],
            RelationshipState::DuplicateKeys { .. }
        ));
    }

    #[test]
    fn hand_edited_model_reports_structure() {
        let mut wb = book();
        wb.set_data_model(DataModel {
            relationships: vec![
                Relationship {
                    id: 1,
                    from_table: "sales".into(),
                    from_column: "cid".into(),
                    to_table: "customers".into(),
                    to_column: "cid".into(),
                },
                Relationship {
                    id: 2,
                    from_table: "customers".into(),
                    from_column: "cid".into(),
                    to_table: "sales".into(),
                    to_column: "sid".into(),
                },
            ],
            measures: vec![],
        });
        let s = wb.relationship_states().unwrap();
        assert_eq!(s[0].status, RelationshipState::Ok);
        assert_eq!(s[1].status, RelationshipState::Cycle);
        // The refused relationship is not used for joins.
        assert!(wb.model_join("customers", &["sales"]).is_err());
        assert!(wb.model_join("sales", &["customers"]).is_ok());
    }

    #[test]
    fn model_json_shape() {
        let m = DataModel {
            relationships: vec![rel(1, "sales", "customers")],
            measures: vec![Measure {
                name: "매출".into(),
                table: "sales".into(),
                expression: "SUM(sales[amount])".into(),
                decimals: Some(0),
            }],
        };
        let json = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<DataModel>(&json).unwrap(), m);
        // Missing parts read as empty (forward compatibility).
        assert_eq!(
            serde_json::from_str::<DataModel>("{}").unwrap(),
            DataModel::default()
        );
        let status = RelationshipStatus {
            relationship: rel(1, "a", "b"),
            status: RelationshipState::MissingTable { table: "b".into() },
            message: RelationshipState::MissingTable { table: "b".into() }.message(),
        };
        let v = serde_json::to_value(&status).unwrap();
        assert_eq!(v["from_table"], "a");
        assert_eq!(v["status"]["state"], "missing_table");
    }

    /// Data-sheet formulas whose ranges lie in related tables (backlog 7).
    #[test]
    fn formulas_join_related_data_sheets() {
        let mut wb = book();
        let f = |wb: &mut Workbook, formula: &str| -> (Scalar, Option<String>) {
            wb.set_input(0, 1, 1, formula).unwrap();
            (
                wb.value(0, 1, 1).unwrap(),
                wb.detail(0, 1, 1).unwrap().bridge_error,
            )
        };
        // Before any relationship: the tables cannot be joined.
        let (v, e) = f(&mut wb, "=SUMIFS(sales[amount], regions[name], \"서울\")");
        assert!(matches!(v, Scalar::Error(_)), "{v:?}");
        assert!(e.unwrap().contains("닿지 않습니다"));
        // Adding the relationships recalculates the formula already typed.
        wb.add_relationship("sales", "cid", "customers", "cid")
            .unwrap();
        wb.add_relationship("customers", "region_id", "regions", "region_id")
            .unwrap();
        wb.add_relationship("sales", "pid", "products", "pid")
            .unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(12.0));
        // Star and snowflake criteria together, and the same table twice.
        assert_eq!(
            f(
                &mut wb,
                "=SUMIFS(sales[amount], products[category], \"A\", regions[name], \"부산\")"
            )
            .0,
            Scalar::Number(1.0)
        );
        assert_eq!(
            f(&mut wb, "=SUMIFS(sales[amount], sales[amount], \">1\", regions[name], \"서울\", sales[amount], \"<7\")").0,
            Scalar::Number(5.0)
        );
        // Unmatched keys (99, empty) have empty one-side values.
        assert_eq!(
            f(&mut wb, "=SUMIFS(sales[amount], regions[name], \"<>서울\")").0,
            Scalar::Number(7.0)
        );
        assert_eq!(
            f(
                &mut wb,
                "=SUMIFS(sales[amount], customers[region_id], \"\")"
            )
            .0,
            Scalar::Number(6.0)
        );
        assert_eq!(
            f(
                &mut wb,
                "=AVERAGEIFS(sales[amount], products[category], \"B\")"
            )
            .0,
            Scalar::Number(5.5)
        );
        assert_eq!(
            f(&mut wb, "=MAXIFS(sales[amount], regions[name], \"서울\")").0,
            Scalar::Number(7.0)
        );
        assert_eq!(
            f(&mut wb, "=SUMIF(customers[region_id], 2, sales[amount])").0,
            Scalar::Number(1.0)
        );
        // Without a value range the base is the criteria table reaching the others.
        assert_eq!(
            f(
                &mut wb,
                "=COUNTIFS(regions[name], \"서울\", sales[amount], \">0\")"
            )
            .0,
            Scalar::Number(2.0)
        );
        // Inside an ordinary formula and with a cell criterion.
        wb.set_input(0, 2, 1, "A").unwrap();
        assert_eq!(
            f(
                &mut wb,
                "=ROUND(SUMIFS(sales[amount], products[category], A2) / 2, 0)"
            )
            .0,
            Scalar::Number(4.0)
        );
        // The value range is on the one side: the many side cannot be reached.
        let (v, e) = f(
            &mut wb,
            "=SUMIFS(customers[region_id], sales[amount], \">0\")",
        );
        assert!(matches!(v, Scalar::Error(_)));
        assert!(e
            .unwrap()
            .contains("'sales' 표는 'customers' 표에서 관계로 닿지 않습니다"));
        // Two one-side tables only: no criteria table reaches the other.
        let (_, e) = f(
            &mut wb,
            "=COUNTIFS(regions[name], \"서울\", products[category], \"A\")",
        );
        assert!(e.unwrap().contains("닿지 않습니다"));
        // XLOOKUP still needs one data sheet.
        let (_, e) = f(&mut wb, "=XLOOKUP(1, sales[sid], products[category])");
        assert!(e.unwrap().contains("같은 데이터 시트"));

        // Edits to a one-side table are seen (its version is in the cache key).
        f(&mut wb, "=SUMIFS(sales[amount], regions[name], \"서울\")");
        wb.update_data_cell("regions", 2, "name", "서울").unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(13.0));
        // A key that starts to repeat stops the join with the relationship's state.
        wb.update_data_cell("customers", 2, "cid", "10").unwrap();
        let e = wb.detail(0, 1, 1).unwrap().bridge_error.unwrap();
        assert!(
            e.contains("쓸 수 없습니다") && e.contains("고유하지"),
            "{e}"
        );
        wb.update_data_cell("customers", 2, "cid", "11").unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(13.0));
        // Deleting a relationship recalculates too.
        let id = wb.data_model().relationships[1].id;
        wb.delete_relationship(id).unwrap();
        assert!(matches!(wb.value(0, 1, 1).unwrap(), Scalar::Error(_)));
    }

    #[test]
    fn joined_formula_cache_key_has_model_version() {
        let mut wb = book();
        wb.add_relationship("sales", "pid", "products", "pid")
            .unwrap();
        wb.set_input(0, 1, 1, "=SUMIFS(sales[amount], products[category], \"A\")")
            .unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(8.0));
        let stats = wb.recalc().unwrap();
        assert!(stats.bridge_cache_hits >= 1, "{stats:?}");
        // A model change (here a measure list change) bumps the version: no stale hit.
        let v = wb.model_version();
        wb.set_measures(Vec::new());
        assert!(wb.model_version() > v);
        let stats = wb.recalc().unwrap();
        assert_eq!(stats.bridge_cache_hits, 0, "{stats:?}");
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(8.0));
    }
}
