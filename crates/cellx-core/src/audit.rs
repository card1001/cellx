//! 수식 분석: 참조되는 셀 추적, 참조하는 셀 추적, 수식 계산.

use serde::Serialize;

use crate::error::Result;
use crate::workbook::Workbook;

/// A range a trace arrow points at or comes from.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct TraceArea {
    pub sheet: u32,
    pub row1: i32,
    pub col1: i32,
    pub row2: i32,
    pub col2: i32,
}

/// One step of 수식 계산. `text` marks the part evaluated next with
/// `\u{2}` … `\u{3}`; `value` is what it comes to.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EvalStep {
    pub text: String,
    pub value: String,
    /// The cell the marked part refers to (들어가기).
    pub target: Option<StepTarget>,
}

/// The cell a step of 수식 계산 can step into.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct StepTarget {
    pub sheet: u32,
    pub row: i32,
    pub col: i32,
    /// What the cell holds, when that is not a formula.
    pub constant: Option<String>,
}

/// One formula cell in a bounded dependency-graph snapshot.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FormulaNode {
    pub id: String,
    pub sheet: u32,
    pub row: i32,
    pub col: i32,
    pub formula: String,
}

/// A directed edge from a formula precedent to the formula that consumes it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FormulaEdge {
    pub from: String,
    pub to: String,
}

/// A bounded snapshot backed by the calculation engine's dependency index.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FormulaDependencyGraph {
    pub nodes: Vec<FormulaNode>,
    pub edges: Vec<FormulaEdge>,
    pub truncated: bool,
}

impl Workbook {
    /// Returns a bounded formula dependency graph using IronCalc's parsed
    /// dependency index. Range precedents are expanded only up to the edge cap.
    pub fn formula_dependency_graph(&self) -> Result<FormulaDependencyGraph> {
        use std::collections::HashMap;

        const MAX_NODES: usize = 5_000;
        const MAX_EDGES: usize = 20_000;
        let mut nodes = Vec::new();
        let mut truncated = false;
        let cells = self.model().get_all_cells();

        // Inspect one formula beyond the output cap so an exactly-full graph
        // is not incorrectly reported as truncated.
        for cell in cells {
            if let Some(formula) = self.model().get_cell_formula(cell.index, cell.row, cell.column)? {
                if nodes.len() == MAX_NODES {
                    truncated = true;
                    break;
                }
                nodes.push(FormulaNode {
                    id: format!("{}!{}:{}", cell.index, cell.row, cell.column),
                    sheet: cell.index,
                    row: cell.row,
                    col: cell.column,
                    formula,
                });
            }
        }

        let node_ids = nodes.iter().map(|node| ((node.sheet, node.row, node.col), node.id.clone()))
            .collect::<HashMap<_, _>>();
        let mut edges = Vec::new();

        // A precedent range larger than the number of formulas (A:A is a
        // million cells) is matched against the formula list instead of
        // being walked cell by cell.
        let mut by_sheet: HashMap<u32, Vec<&FormulaNode>> = HashMap::new();
        for node in &nodes {
            by_sheet.entry(node.sheet).or_default().push(node);
        }
        'formula: for node in &nodes {
            for area in self.model().cell_precedents(node.sheet, node.row, node.col) {
                let cells = (i64::from(area.row2) - i64::from(area.row1) + 1)
                    .saturating_mul(i64::from(area.column2) - i64::from(area.column1) + 1);
                let mut sources: Vec<&String> = Vec::new();
                if cells > nodes.len() as i64 {
                    for other in by_sheet.get(&area.sheet).into_iter().flatten() {
                        if (area.row1..=area.row2).contains(&other.row)
                            && (area.column1..=area.column2).contains(&other.col)
                        {
                            sources.push(&other.id);
                        }
                    }
                } else {
                    for row in area.row1..=area.row2 {
                        for col in area.column1..=area.column2 {
                            if let Some(from) = node_ids.get(&(area.sheet, row, col)) {
                                sources.push(from);
                            }
                        }
                    }
                }
                for from in sources {
                    if edges.len() >= MAX_EDGES {
                        truncated = true;
                        break 'formula;
                    }
                    edges.push(FormulaEdge { from: from.clone(), to: node.id.clone() });
                }
            }
        }

        Ok(FormulaDependencyGraph { nodes, edges, truncated })
    }

    /// The viewport with formulas shown in place of their values (수식 표시,
    /// Ctrl+`): formula cells show their input, left-aligned as text.
    pub fn viewport_formulas(&self, sheet: u32, row0: i32, col0: i32, row1: i32, col1: i32) -> Result<crate::workbook::Viewport> {
        let mut view = self.viewport(sheet, row0, col0, row1, col1)?;
        for cell in &mut view.cells {
            if let Ok(Some(formula)) = self.model().get_cell_formula(sheet, cell.row, cell.col) {
                cell.text = self.input(sheet, cell.row, cell.col).unwrap_or(formula);
                cell.numeric = false;
                cell.error = false;
                cell.general = None;
                cell.checkbox = None;
            }
        }
        Ok(view)
    }

    /// The ranges the formula in a cell reads (참조되는 셀).
    pub fn trace_precedents(&self, sheet: u32, row: i32, col: i32) -> Vec<TraceArea> {
        self.model()
            .cell_precedents(sheet, row, col)
            .into_iter()
            .map(|a| TraceArea { sheet: a.sheet, row1: a.row1, col1: a.column1, row2: a.row2, col2: a.column2 })
            .collect()
    }

    /// The formula cells that read a cell (참조하는 셀).
    pub fn trace_dependents(&self, sheet: u32, row: i32, col: i32) -> Vec<TraceArea> {
        self.model()
            .cell_dependents(sheet, row, col)
            .into_iter()
            .map(|(s, r, c)| TraceArea { sheet: s, row1: r, col1: c, row2: r, col2: c })
            .collect()
    }

    /// 수식 계산: the formula of a cell worked out step by step. No cell and
    /// no undo entry changes. A data-sheet formula is one step: its value
    /// comes from a query, not from the calculation engine.
    pub fn formula_steps(&mut self, sheet: u32, row: i32, col: i32) -> Result<Vec<EvalStep>> {
        if let Some(bridge) = self.bridges().get(&(sheet, row, col)) {
            let body = bridge.formula.trim_start_matches('=').to_string();
            let value = self.value(sheet, row, col)?.to_formula_literal();
            return Ok(vec![
                EvalStep { text: format!("=\u{2}{body}\u{3}"), value: value.clone(), target: None },
                EvalStep { text: format!("={value}"), value, target: None },
            ]);
        }
        let steps = self.um.get_model_mut().formula_steps(sheet, row, col)?;
        steps
            .into_iter()
            .map(|s| {
                let target = match s.target {
                    Some((sheet, row, col)) => {
                        let formula = self.bridges().contains_key(&(sheet, row, col))
                            || self.model().get_cell_formula(sheet, row, col)?.is_some();
                        let constant = match formula {
                            true => None,
                            false => Some(self.value(sheet, row, col)?.to_formula_literal()),
                        };
                        Some(StepTarget { sheet, row, col, constant })
                    }
                    None => None,
                };
                Ok(EvalStep { text: s.text, value: s.value, target })
            })
            .collect()
    }
}

type CellKey = (u32, i32, i32);

/// Which formulas read a cell, for many lookups at once: the engine's
/// precedents of every formula (as written, ranges kept whole), inverted
/// once. Asking the engine cell by cell rebuilds its index each time on a
/// workbook that has not been calculated since it was opened.
pub(crate) struct DependentIndex {
    single: std::collections::HashMap<CellKey, Vec<CellKey>>,
    /// (sheet) → (row1, col1, row2, col2, formula) for multi-cell areas.
    ranges: std::collections::HashMap<u32, Vec<(i32, i32, i32, i32, CellKey)>>,
}

impl DependentIndex {
    pub(crate) fn build(wb: &Workbook) -> Self {
        let mut single: std::collections::HashMap<CellKey, Vec<CellKey>> = Default::default();
        let mut ranges: std::collections::HashMap<u32, Vec<_>> = Default::default();
        let model = wb.model();
        for (sheet, ws) in model.workbook.worksheets.iter().enumerate() {
            let sheet = sheet as u32;
            for (row, col, cell) in ws.sheet_data.cells() {
                if cell.get_formula().is_none() {
                    continue;
                }
                for a in model.cell_precedents(sheet, row, col) {
                    if a.row1 == a.row2 && a.column1 == a.column2 {
                        single.entry((a.sheet, a.row1, a.column1)).or_default().push((sheet, row, col));
                    } else {
                        ranges.entry(a.sheet).or_default().push((a.row1, a.column1, a.row2, a.column2, (sheet, row, col)));
                    }
                }
            }
        }
        DependentIndex { single, ranges }
    }

    /// The formulas that read `cell` directly.
    pub(crate) fn direct(&self, cell: CellKey) -> Vec<CellKey> {
        let mut out: Vec<CellKey> = self.single.get(&cell).cloned().unwrap_or_default();
        for &(r1, c1, r2, c2, f) in self.ranges.get(&cell.0).into_iter().flatten() {
            if (r1..=r2).contains(&cell.1) && (c1..=c2).contains(&cell.2) {
                out.push(f);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// How many formulas depend on `cell`, directly or through other
    /// formulas, counting up to `cap`.
    pub(crate) fn downstream(&self, cell: CellKey, cap: usize) -> usize {
        let mut seen = std::collections::HashSet::new();
        let mut queue = vec![cell];
        while let Some(c) = queue.pop() {
            for d in self.direct(c) {
                if d != cell && seen.insert(d) {
                    if seen.len() >= cap {
                        return cap;
                    }
                    queue.push(d);
                }
            }
        }
        seen.len()
    }
}

#[cfg(test)]
#[path = "evaluate_tests.rs"]
mod evaluate_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependency_graph_links_formula_precedents() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "10").unwrap();
        wb.set_input(0, 1, 2, "=A1*2").unwrap();
        wb.set_input(0, 1, 3, "=B1+1").unwrap();

        let graph = wb.formula_dependency_graph().unwrap();
        assert_eq!(graph.nodes.len(), 2);
        assert!(graph.edges.iter().any(|edge| edge.from == "0!1:2" && edge.to == "0!1:3"));
        assert!(!graph.truncated);
    }

    #[test]
    fn dependency_graph_handles_whole_column_references_quickly() {
        let mut wb = Workbook::new().unwrap();
        for r in 1..=200 {
            wb.set_input(0, r, 1, &format!("={r}*2")).unwrap();
            wb.set_input(0, r, 2, "=SUM(A:A)").unwrap();
        }
        let start = std::time::Instant::now();
        let graph = wb.formula_dependency_graph().unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
        assert_eq!(graph.nodes.len(), 400);
        assert_eq!(graph.edges.len(), 20_000); // the edge cap
        assert!(graph.truncated);
    }

    #[test]
    fn dependent_index_counts_downstream_formulas() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "10").unwrap();
        wb.set_input(0, 2, 1, "=A1*2").unwrap();
        wb.set_input(0, 3, 1, "=SUM(A1:A2)").unwrap();
        wb.set_input(0, 4, 1, "=A3+A3").unwrap();
        wb.set_input(0, 1, 2, "=B2").unwrap(); // reads a cell nothing else reads
        let index = DependentIndex::build(&wb);
        assert_eq!(index.direct((0, 1, 1)), vec![(0, 2, 1), (0, 3, 1)]);
        assert_eq!(index.downstream((0, 1, 1), 100), 3);
        assert_eq!(index.downstream((0, 1, 1), 2), 2);
        assert_eq!(index.downstream((0, 4, 1), 100), 0);
    }

    #[test]
    fn dependency_graph_expands_formula_ranges_into_edges() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "=1+1").unwrap();
        wb.set_input(0, 2, 1, "=2+2").unwrap();
        wb.set_input(0, 1, 2, "=SUM(A1:A2)").unwrap();

        let graph = wb.formula_dependency_graph().unwrap();
        assert_eq!(graph.nodes.len(), 3);
        assert!(graph.edges.iter().any(|edge| edge.from == "0!1:1" && edge.to == "0!1:2"));
        assert!(graph.edges.iter().any(|edge| edge.from == "0!2:1" && edge.to == "0!1:2"));
        assert!(!graph.truncated);
    }

    #[test]
    fn steps_and_traces() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "3").unwrap();
        wb.set_input(0, 2, 1, "4").unwrap();
        wb.set_input(0, 1, 2, "=IF(A1>2,SUM(A1:A2)*2,1/0)").unwrap();
        wb.set_input(0, 1, 3, "=IFERROR(B1/0,\"x\")&\"!\"").unwrap();
        let steps = wb.formula_steps(0, 1, 2).unwrap();
        let shown: Vec<(&str, &str)> = steps.iter().map(|s| (s.text.as_str(), s.value.as_str())).collect();
        assert_eq!(
            shown,
            vec![
                ("=IF(\u{2}A1\u{3}>2,SUM(A1:A2)*2,1/0)", "3"),
                ("=IF(\u{2}3>2\u{3},SUM(A1:A2)*2,1/0)", "TRUE"),
                ("=IF(TRUE,SUM(\u{2}A1:A2\u{3})*2,1/0)", "{3;4}"),
                ("=IF(TRUE,\u{2}SUM({3;4})\u{3}*2,1/0)", "7"),
                ("=IF(TRUE,\u{2}7*2\u{3},1/0)", "14"),
                ("=\u{2}IF(TRUE,14,1/0)\u{3}", "14"),
                ("=14", "14"),
            ]
        );
        let steps = wb.formula_steps(0, 1, 3).unwrap();
        assert_eq!(steps.last().unwrap().value, "\"x!\"");
        assert!(wb.formula_steps(0, 1, 1).is_err());
        super::evaluate_tests::check(&mut wb, 0, 1, 2);

        assert_eq!(
            wb.trace_precedents(0, 1, 2),
            vec![
                TraceArea { sheet: 0, row1: 1, col1: 1, row2: 1, col2: 1 },
                TraceArea { sheet: 0, row1: 1, col1: 1, row2: 2, col2: 1 },
            ]
        );
        assert_eq!(wb.trace_dependents(0, 2, 1), vec![TraceArea { sheet: 0, row1: 1, col1: 2, row2: 1, col2: 2 }]);
        let deps = wb.trace_dependents(0, 1, 2);
        assert_eq!(deps, vec![TraceArea { sheet: 0, row1: 1, col1: 3, row2: 1, col2: 3 }]);
        let view = wb.viewport_formulas(0, 1, 1, 2, 3).unwrap();
        let b1 = view.cells.iter().find(|c| c.row == 1 && c.col == 2).unwrap();
        assert_eq!(b1.text, "=IF(A1>2,SUM(A1:A2)*2,1/0)");
        assert!(!b1.numeric);
        assert_eq!(view.cells.iter().find(|c| c.row == 1 && c.col == 1).unwrap().text, "3");
        // Reading steps leaves the next recalculation incremental.
        let stats = wb.set_input(0, 2, 1, "5").unwrap();
        assert!(stats.evaluated.is_some());
    }
}
