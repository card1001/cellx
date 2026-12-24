//! 트리맵: a tree of the labels of a range with the sums of its values. Excel's
//! treemap is a `cx:chart` part and no ordinary chart can show it, so CellX
//! keeps these charts in the `.cellx` project (`treemaps.json`) and leaves them
//! out of xlsx files. The rectangles are laid out by the screen, which knows
//! the size of the chart.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::extras::{parse_range, Chart, ChartData, ChartKind};
use crate::value::Scalar;
use crate::workbook::Workbook;
use crate::{CellxError, Result};

/// Levels of labels, outermost first.
pub const MAX_LEVELS: usize = 3;
/// Rectangles of one group; smaller ones are summed into one.
const MAX_CHILDREN: usize = 100;
/// Innermost rectangles of the whole chart.
const MAX_LEAVES: usize = 1000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TreeNode {
    pub label: String,
    pub value: f64,
    /// How many small items are summed here (0: one item or group).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub others: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeNode>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The treemap charts of a project.
#[derive(Serialize, Deserialize, Debug)]
pub struct SavedTreemaps {
    charts: Vec<Chart>,
    /// The ids of all charts in their order, and those of the other charts in
    /// the order the xlsx file holds them, so that dashboards find them again.
    order: Vec<u32>,
    others: Vec<u32>,
}

#[derive(Default)]
struct Builder {
    value: f64,
    /// An item of its own, not a group: rows of the same name stay apart.
    children: Vec<(String, Builder)>,
    groups: HashMap<String, usize>,
}

impl Builder {
    fn add(&mut self, path: &[String], value: f64) {
        self.value += value;
        let Some((first, rest)) = path.split_first() else { return };
        let at = match self.groups.get(first).filter(|_| !rest.is_empty()) {
            Some(i) => *i,
            None => {
                self.children.push((first.clone(), Builder::default()));
                let i = self.children.len() - 1;
                if !rest.is_empty() {
                    self.groups.insert(first.clone(), i);
                }
                i
            }
        };
        self.children[at].1.add(rest, value);
    }

    fn leaves(&self, out: &mut Vec<f64>) {
        for (_, c) in &self.children {
            if c.children.is_empty() {
                out.push(c.value);
            } else {
                c.leaves(out);
            }
        }
    }

    /// Largest first; past `MAX_CHILDREN`, and leaves below `floor`, are summed.
    fn nodes(self, floor: f64) -> Vec<TreeNode> {
        let mut all = self.children;
        // Stable: equal values keep the order of the rows.
        all.sort_by(|a, b| b.1.value.total_cmp(&a.1.value));
        let small = |i: usize, c: &Builder| i >= MAX_CHILDREN - 1 || (c.children.is_empty() && c.value < floor);
        let dropped = all.iter().enumerate().filter(|(i, c)| small(*i, &c.1)).count();
        let mut out = Vec::new();
        let (mut sum, mut count) = (0.0, 0);
        for (i, (label, c)) in all.into_iter().enumerate() {
            // One left over is shown as itself.
            if dropped > 1 && small(i, &c) {
                sum += c.value;
                count += 1;
            } else {
                out.push(TreeNode { label, value: c.value, others: 0, children: c.nodes(floor) });
            }
        }
        if count > 0 {
            out.push(TreeNode { label: String::new(), value: sum, others: count, children: Vec::new() });
        }
        out
    }
}

/// The tree of rows of (labels, value). Rows without a value above zero are
/// left out; the second result says whether a value was negative.
pub fn tree(rows: impl Iterator<Item = (Vec<String>, Option<f64>)>) -> (Vec<TreeNode>, bool) {
    let mut root = Builder::default();
    let mut above: Vec<String> = Vec::new();
    let mut negative = false;
    for (labels, value) in rows {
        // Blank cells before the first label repeat the groups above; blank
        // ones after the last label end the path there.
        let first = labels.iter().position(|l| !l.is_empty());
        let last = labels.iter().rposition(|l| !l.is_empty());
        let mut path: Vec<String> = match (first, last) {
            (Some(first), Some(last)) => (0..=last)
                .filter_map(|i| if i < first { above.get(i).cloned() } else { Some(labels[i].clone()).filter(|l| !l.is_empty()) })
                .collect(),
            _ => Vec::new(),
        };
        if first.is_some() {
            above = path.clone();
        }
        if path.is_empty() {
            path.push(String::new());
        }
        match value {
            Some(v) if v.is_finite() && v > 0.0 => root.add(&path, v),
            Some(v) if v < 0.0 => negative = true,
            _ => {}
        }
    }
    let mut leaves = Vec::new();
    root.leaves(&mut leaves);
    let floor = if leaves.len() > MAX_LEAVES {
        *leaves.select_nth_unstable_by(MAX_LEAVES - 1, |a, b| b.total_cmp(a)).1
    } else {
        0.0
    };
    (root.nodes(floor), negative)
}

impl Workbook {
    /// The range of a treemap: the last column (row) holds the values, up to
    /// three before it the labels; a first row (column) whose value is text is
    /// a header.
    pub(crate) fn treemap_data(&self, c: &Chart) -> Result<ChartData> {
        let (sheet_name, r0, c0, r1, c1) =
            parse_range(&c.range).ok_or_else(|| CellxError::Calc(format!("데이터 범위가 올바르지 않습니다: {}", c.range)))?;
        let sheet = self.sheet_index(sheet_name.as_deref(), c.sheet)?;
        let (last_row, last_col) = self.dimensions(sheet)?;
        let (r1, c1) = (r1.min(last_row.max(r0)), c1.min(last_col.max(c0)));
        let rows_wise = c.series_in_rows;
        let (line0, line1, pos0, pos1) = if rows_wise { (r0, r1, c0, c1) } else { (c0, c1, r0, r1) };
        if (line1 - line0) as usize > MAX_LEVELS {
            return Err(CellxError::Calc("트리맵은 이름표 열(행) 3개까지와 그 뒤의 값 열(행) 하나를 읽습니다".into()));
        }
        let at = |line: i32, pos: i32| if rows_wise { (line, pos) } else { (pos, line) };
        let value = |pos: i32| {
            let (r, col) = at(line1, pos);
            self.value(sheet, r, col).unwrap_or(Scalar::Empty)
        };
        let text = |line: i32, pos: i32| {
            let (r, col) = at(line, pos);
            self.model().get_formatted_cell_value(sheet, r, col).unwrap_or_default()
        };
        let header = pos1 > pos0 && matches!(value(pos0), Scalar::Text(_));
        let first = pos0 + i32::from(header);
        let model = self.model();
        let hidden = |pos: i32| {
            !c.show_hidden
                && if rows_wise { model.is_column_hidden(sheet, pos) } else { model.is_row_hidden(sheet, pos) }.unwrap_or(false)
        };
        let shown_values = c.show_hidden
            || !if rows_wise { model.is_row_hidden(sheet, line1) } else { model.is_column_hidden(sheet, line1) }.unwrap_or(false);
        // Hidden rows count for nothing but still name the group of those below.
        let (tree, negative) = tree((first..=pos1).map(|p| {
            let labels: Vec<String> = if line1 == line0 {
                vec![(p - first + 1).to_string()]
            } else {
                (line0..line1).map(|l| text(l, p).trim().to_string()).collect()
            };
            let number = match value(p) {
                Scalar::Number(n) if shown_values && !hidden(p) => Some(n),
                _ => None,
            };
            (labels, number)
        }));
        let title = if !c.title.is_empty() {
            c.title.clone()
        } else if header {
            text(line1, pos0)
        } else {
            String::new()
        };
        Ok(ChartData {
            title,
            categories: Vec::new(),
            x_values: None,
            categories_ref: None,
            series: Vec::new(),
            sheet,
            hidden_series: Vec::new(),
            hidden_points: Vec::new(),
            first_point: usize::from(header),
            waterfall: None,
            boxes: None,
            error_bars: Vec::new(),
            tree: Some(tree),
            note: negative.then(|| "negative".into()),
            look: None,
            pivot: None,
            theme: Vec::new(),
        })
    }

    pub fn has_treemaps(&self) -> bool {
        self.charts.iter().any(|c| c.kind == ChartKind::Treemap)
    }

    /// `None` without treemap charts.
    pub(crate) fn saved_treemaps(&self) -> Option<SavedTreemaps> {
        if !self.has_treemaps() {
            return None;
        }
        let mut others: Vec<&Chart> = self.charts.iter().filter(|c| c.kind != ChartKind::Treemap).collect();
        others.sort_by_key(|c| c.sheet);
        Some(SavedTreemaps {
            charts: self.charts.iter().filter(|c| c.kind == ChartKind::Treemap).cloned().collect(),
            order: self.charts.iter().map(|c| c.id).collect(),
            others: others.iter().map(|c| c.id).collect(),
        })
    }

    /// Puts the treemaps back among the charts read from the workbook, and
    /// gives those their ids again.
    pub(crate) fn restore_treemaps(&mut self, saved: SavedTreemaps) {
        if saved.others.len() == self.charts.len() {
            for (c, id) in self.charts.iter_mut().zip(&saved.others) {
                c.id = *id;
            }
        }
        for mut c in saved.charts {
            if self.charts.iter().any(|o| o.id == c.id) {
                c.id = self.next_object_id;
            }
            self.next_object_id = self.next_object_id.max(c.id + 1);
            self.charts.push(c);
        }
        let at: HashMap<u32, usize> = saved.order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        self.charts.sort_by_key(|c| at.get(&c.id).copied().unwrap_or(usize::MAX));
        self.next_object_id = self.next_object_id.max(self.charts.iter().map(|c| c.id + 1).max().unwrap_or(1));
    }
}

#[cfg(test)]
#[path = "treemap_tests.rs"]
mod tests;
