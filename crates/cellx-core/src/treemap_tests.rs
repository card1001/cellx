use super::*;
use crate::dashboard::{Dashboard, DashboardItem, Widget};
use crate::workbook::CellRange;

fn book(rows: &[&[&str]]) -> Workbook {
    let mut wb = Workbook::new().unwrap();
    let cells: Vec<_> = rows.iter().enumerate()
        .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
        .collect();
    wb.set_inputs(0, &cells).unwrap();
    wb
}

/// `label/label=value` of every innermost node.
fn flat(nodes: &[TreeNode], above: &str, out: &mut Vec<String>) {
    for n in nodes {
        let path = format!("{above}{}", n.label);
        if n.children.is_empty() {
            out.push(format!("{path}={}", n.value));
        } else {
            flat(&n.children, &format!("{path}/"), out);
        }
    }
}

fn paths(nodes: &[TreeNode]) -> Vec<String> {
    let mut out = Vec::new();
    flat(nodes, "", &mut out);
    out
}

#[test]
fn a_tree_of_up_to_three_levels_largest_first() {
    let mut wb = book(&[
        &["대륙", "나라", "도시", "매출"],
        &["아시아", "한국", "서울", "50"],
        &["", "", "부산", "20"],
        &["", "일본", "도쿄", "40"],
        &["유럽", "", "", "30"],
        &["", "프랑스", "파리", "-1"],
        &["", "", "리옹", "0"],
        &["", "", "니스", "글자"],
        &["", "", "메스", ""],
    ]);
    let c = wb.add_chart(0, ChartKind::Treemap, CellRange { r0: 1, c0: 1, r1: 9, c1: 4 }).unwrap();
    let data = wb.chart_data(c.id).unwrap();
    assert_eq!((data.title.as_str(), data.note.as_deref()), ("매출", Some("negative")));
    let tree = data.tree.unwrap();
    assert_eq!(paths(&tree), ["아시아/한국/서울=50", "아시아/한국/부산=20", "아시아/일본/도쿄=40", "유럽=30"]);
    assert_eq!((tree[0].value, tree[1].value), (110.0, 30.0));
    wb.set_hidden(0, crate::refs::Axis::Row, 2, 2, true).unwrap();
    assert_eq!(wb.chart_data(c.id).unwrap().tree.unwrap()[0].value, 60.0);
    // Too many columns of labels.
    assert!(wb.add_chart(0, ChartKind::Treemap, CellRange { r0: 1, c0: 1, r1: 9, c1: 5 }).is_ok());
    wb.set_input(0, 1, 6, "x").unwrap();
    assert!(wb.add_chart(0, ChartKind::Treemap, CellRange { r0: 1, c0: 1, r1: 9, c1: 6 }).is_err());
}

#[test]
fn small_items_are_summed() {
    let rows = (0..5000).map(|i| (vec![format!("g{}", i % 500), format!("n{i}")], Some(1.0 + (i % 7) as f64)));
    let (nodes, negative) = tree(rows);
    assert!(!negative);
    assert_eq!(nodes.len(), MAX_CHILDREN);
    assert_eq!(nodes.last().unwrap().others, 500 - (MAX_CHILDREN - 1));
    assert!(paths(&nodes).len() < 3000);
    let total: f64 = nodes.iter().map(|n| n.value).sum();
    assert_eq!(total, (0..5000).map(|i| 1.0 + (i % 7) as f64).sum::<f64>());
    assert_eq!(tree(std::iter::empty()).0, []);
}

#[test]
fn treemaps_stay_in_the_project_and_out_of_xlsx() {
    let mut wb = book(&[&["이름", "값"], &["a", "3"], &["b", "1"]]);
    let range = CellRange { r0: 1, c0: 1, r1: 3, c1: 2 };
    let t = wb.add_chart(0, ChartKind::Treemap, range).unwrap();
    let col = wb.add_chart(0, ChartKind::Column, range).unwrap();
    let dashboard = wb.save_dashboard(Dashboard {
        id: 0,
        name: "d".into(),
        items: [t.id, col.id].map(|chart_id| DashboardItem { widget: Widget::Chart { chart_id }, span: 2 }).to_vec(),
        filters: Vec::new(),
    }).unwrap();
    assert!(wb.has_project_metadata());
    assert_eq!(crate::project::format_version_for(&wb), 4);

    let dir = crate::project::new_work_dir().unwrap();
    let xlsx = dir.join("t.xlsx");
    wb.save_xlsx(&xlsx).unwrap();
    let back = Workbook::open_xlsx(&xlsx).unwrap();
    assert_eq!(back.charts(0).iter().map(|c| c.kind).collect::<Vec<_>>(), [ChartKind::Column]);

    let project = dir.join("t.cellx");
    crate::project::save_project(&mut wb, &project).unwrap();
    let back = crate::project::open_project(&project).unwrap();
    let charts = back.charts(0);
    assert_eq!(charts.iter().map(|c| (c.id, c.kind)).collect::<Vec<_>>(), [(t.id, ChartKind::Treemap), (col.id, ChartKind::Column)]);
    assert_eq!(charts[0], t);
    assert_eq!(back.chart_data(t.id).unwrap(), wb.chart_data(t.id).unwrap());
    assert_eq!(back.dashboards()[0].items, dashboard.items);
}
