//! 페이지 나누기 미리 보기: how a sheet is being looked at, kept in the file as
//! Excel does (`sheetView view="pageBreakPreview"`). It is a view, not an edit:
//! undo leaves it alone, so it is keyed by the sheet's own id, which moving or
//! renaming the sheet does not change.

use serde::{Deserialize, Serialize};

use crate::workbook::Workbook;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SheetPageView {
    pub preview: bool,
    /// The preview's own zoom in percent (`zoomScaleSheetLayoutView`); `None`
    /// until one is chosen.
    #[serde(default)]
    pub zoom: Option<u32>,
}

impl Workbook {
    pub(crate) fn sheet_id(&self, sheet: u32) -> Option<u32> {
        self.model().workbook.worksheets.get(sheet as usize).map(|w| w.sheet_id)
    }

    pub fn page_view(&self, sheet: u32) -> SheetPageView {
        self.sheet_id(sheet).and_then(|id| self.page_views.get(&id)).copied().unwrap_or_default()
    }

    /// Whether anything changed (and so the file did).
    pub fn set_page_view(&mut self, sheet: u32, mut view: SheetPageView) -> bool {
        let Some(id) = self.sheet_id(sheet) else { return false };
        view.zoom = view.zoom.map(|z| z.clamp(10, 400));
        let old = self.page_views.get(&id).copied().unwrap_or_default();
        if view == SheetPageView::default() {
            self.page_views.remove(&id);
        } else {
            self.page_views.insert(id, view);
        }
        old != view
    }

    pub(crate) fn has_page_views(&self) -> bool {
        !self.page_views.is_empty()
    }
}

/// The attributes `view` adds to a `<sheetView>`.
pub(crate) fn view_attributes(view: SheetPageView) -> String {
    match (view.preview, view.zoom) {
        (true, zoom) => {
            let z = zoom.unwrap_or(60);
            format!(r#" view="pageBreakPreview" zoomScale="{z}" zoomScaleNormal="100" zoomScaleSheetLayoutView="{z}""#)
        }
        (false, Some(z)) => format!(r#" zoomScaleSheetLayoutView="{z}""#),
        (false, None) => String::new(),
    }
}

/// The view a worksheet's first `<sheetView>` asks for.
pub(crate) fn parse_view(worksheet: roxmltree::Node) -> Option<SheetPageView> {
    let view = worksheet.children().find(|n| n.has_tag_name("sheetViews"))?.children().find(|n| n.has_tag_name("sheetView"))?;
    let percent = |a: &str| view.attribute(a).and_then(|v| v.parse::<u32>().ok()).filter(|z| (10..=400).contains(z));
    let preview = view.attribute("view") == Some("pageBreakPreview");
    let zoom = percent("zoomScaleSheetLayoutView");
    let zoom = if preview { zoom.or_else(|| percent("zoomScale")).or(Some(100)) } else { zoom };
    let out = SheetPageView { preview, zoom };
    (out != SheetPageView::default()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_is_kept_in_xlsx_follows_its_sheet_and_is_not_undone() {
        let mut wb = Workbook::new().unwrap();
        wb.add_sheet().unwrap();
        wb.set_input(0, 1, 1, "x").unwrap();
        let view = SheetPageView { preview: true, zoom: Some(60) };
        assert!(wb.set_page_view(0, view));
        assert!(!wb.set_page_view(0, view));
        wb.undo().unwrap();
        assert_eq!(wb.page_view(0), view);
        wb.move_sheet(0, 1).unwrap();
        assert_eq!((wb.page_view(0), wb.page_view(1)), (SheetPageView::default(), view));
        let copy = wb.copy_sheet(1, 2).unwrap();
        assert_eq!(wb.page_view(copy), view);
        assert_eq!(crate::project::format_version_for(&wb), 4);

        let bytes = wb.xlsx_bytes().unwrap();
        let sheets = crate::ooxml::read_sheets(&bytes);
        let sheet: Vec<_> = crate::ooxml::sheet_xmls(&sheets, "pageBreakPreview").collect();
        assert_eq!(sheet.len(), 2);
        assert!(sheet[0].1.contains(r#"view="pageBreakPreview" zoomScale="60" zoomScaleNormal="100" zoomScaleSheetLayoutView="60""#), "{}", sheet[0].1);
        let options = crate::ooxml::read_sheet_options(&bytes, &sheets);
        let read: Vec<_> = options.iter().map(|o| o.view).collect();
        assert_eq!(read, [None, Some(view), Some(view)]);
    }

    #[test]
    fn excel_views_are_read() {
        let parse = |attrs: &str| {
            let xml = format!(r#"<worksheet><sheetViews><sheetView {attrs} workbookViewId="0"/></sheetViews></worksheet>"#);
            parse_view(roxmltree::Document::parse(&xml).unwrap().root_element())
        };
        assert_eq!(parse(r#"view="pageBreakPreview" zoomScale="70""#), Some(SheetPageView { preview: true, zoom: Some(70) }));
        assert_eq!(parse(r#"zoomScale="70" zoomScaleSheetLayoutView="55""#), Some(SheetPageView { preview: false, zoom: Some(55) }));
        assert_eq!(parse(r#"zoomScale="70""#), None);
    }
}
