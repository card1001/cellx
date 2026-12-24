//! 「개체 인쇄」: whether a chart, picture, shape, slicer or timeline is printed.
//! The flag is `Anchor::no_print`; xlsx keeps it as
//! `<xdr:clientData fPrintsWithSheet="0"/>` (timelines are only in the project).

use crate::workbook::Workbook;

impl Workbook {
    /// Some object is left off the printed sheet.
    pub(crate) fn has_unprinted_objects(&self) -> bool {
        self.charts.iter().map(|x| &x.anchor)
            .chain(self.pictures.iter().map(|x| &x.anchor))
            .chain(self.shapes.iter().map(|x| &x.anchor))
            .chain(self.slicers.iter().map(|x| &x.anchor))
            .any(|a| a.no_print)
    }
}

#[cfg(test)]
mod tests {
    use crate::extras::{Aggregate, ChartKind};
    use crate::project::{format_version_for, open_project, save_project};
    use crate::shapes::ShapeKind;
    use crate::workbook::{CellRange, Workbook};

    fn flags(wb: &mut Workbook) -> Vec<bool> {
        let slicers: Vec<bool> = wb.slicers(0).iter().map(|v| v.slicer.anchor.no_print).collect();
        wb.charts.iter().map(|x| x.anchor.no_print)
            .chain(wb.pictures.iter().map(|x| x.anchor.no_print))
            .chain(wb.shapes.iter().map(|x| x.anchor.no_print))
            .chain(slicers)
            .collect()
    }

    #[test]
    fn print_object_off_survives_xlsx_and_project_and_undo() {
        let mut wb = Workbook::new().unwrap();
        for (r, row) in [["지역", "금액"], ["서울", "100"], ["부산", "50"]].iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                wb.set_input(0, r as i32 + 1, c as i32 + 1, v).unwrap();
            }
        }
        let range = CellRange { r0: 1, c0: 1, r1: 3, c1: 2 };
        wb.create_table(0, range, true, "TableStyleMedium2").unwrap();
        let mut slicer = wb.add_slicer("표1", "지역", 0).unwrap();
        let mut chart = wb.add_chart(0, ChartKind::Column, range).unwrap();
        let picture = wb.add_picture(0, 8, 1, crate::pictures::tests_png()).unwrap();
        let mut shape = wb.add_shape(0, 12, 1, ShapeKind::TextBox).unwrap();
        assert_eq!(flags(&mut wb), vec![false; 4]);
        assert_eq!(format_version_for(&wb), 1);

        slicer.anchor.no_print = true;
        wb.update_slicer(slicer).unwrap();
        assert_eq!(format_version_for(&wb), 4);
        wb.undo().unwrap();
        assert_eq!(flags(&mut wb), vec![false; 4]);
        wb.redo().unwrap();
        chart.anchor.no_print = true;
        wb.update_chart(chart).unwrap();
        let mut anchor = picture.anchor.clone();
        anchor.no_print = true;
        wb.update_picture(picture.id, picture.name.clone(), anchor).unwrap();
        shape.anchor.no_print = true;
        wb.update_shape(shape).unwrap();
        assert_eq!(flags(&mut wb), vec![true; 4]);

        let dir = crate::project::new_work_dir().unwrap();
        let xlsx = dir.join("unprinted.xlsx");
        wb.save_xlsx(&xlsx).unwrap();
        assert_eq!(flags(&mut Workbook::open_xlsx(&xlsx).unwrap()), vec![true; 4]);
        let cellx = dir.join("unprinted.cellx");
        save_project(&mut wb, &cellx).unwrap();
        assert_eq!(flags(&mut open_project(&cellx).unwrap()), vec![true; 4]);
    }

    #[test]
    fn a_timeline_keeps_print_object_off_in_the_project() {
        let mut wb = Workbook::new().unwrap();
        for (r, row) in [["날짜", "금액"], ["2026-01-05", "10"], ["2026-02-07", "20"]].iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                wb.set_input(0, r as i32 + 1, c as i32 + 1, v).unwrap();
            }
        }
        let mut def = crate::objects::tests::model_pivot(&["날짜"], None, &[("금액", Aggregate::Sum)], 10);
        def.source = crate::extras::PivotSource::Range { range: "A1:B3".into() };
        let pivot = wb.save_pivot(def, false).unwrap();
        let mut timeline = wb.add_timeline(pivot.id, "날짜", 0).unwrap();
        timeline.anchor.no_print = true;
        wb.update_slicer(timeline).unwrap();
        let path = crate::project::new_work_dir().unwrap().join("timeline.cellx");
        save_project(&mut wb, &path).unwrap();
        assert_eq!(flags(&mut open_project(&path).unwrap()), vec![true]);
    }
}
