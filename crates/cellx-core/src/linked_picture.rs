//! 연결된 그림 (Excel's Linked Picture, the Camera tool): a picture that shows
//! the live cells of a range. The screen draws the range; the picture's image
//! bytes are a snapshot of it, which other apps show.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::extras::Anchor;
use crate::pictures::{image_info, Blob, Picture};
use crate::sheetopts::Guard;
use crate::extras::parse_range;
use crate::refs::column_name;
use crate::workbook::{quote_sheet, CellRange, Workbook};

/// The link of a picture whose cells were deleted.
pub const BROKEN_LINK: &str = "#REF!";

/// The most cells one linked picture or picture of a range may show: each is
/// drawn as its own shapes, on screen and on paper.
pub const MAX_PICTURE_CELLS: i64 = 5000;

/// A picture whose link is broken, for `picture_links.json` of a .cellx file:
/// the xlsx inside it has no way to say so.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BrokenPictureLink {
    pub sheet: u32,
    /// Which of the sheet's pictures, in order.
    pub nth: usize,
}

/// `$A$1:$B$2`, as Excel writes the range of its camera.
fn absolute(r: CellRange) -> String {
    let r = r.normalized();
    let first = format!("${}${}", column_name(r.c0), r.r0);
    if r.r0 == r.r1 && r.c0 == r.c1 {
        first
    } else {
        format!("{first}:${}${}", column_name(r.c1), r.r1)
    }
}

/// `Sheet2!$A$1:$B$2` as kept in `Picture::link`.
fn qualified(sheet_name: &str, range: &str) -> String {
    format!("{}!{range}", quote_sheet(sheet_name))
}

fn decode(data: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    let b64 = data.split_once(";base64,").map_or(data, |(_, b)| b);
    base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|_| CellxError::Calc("그림 데이터를 읽을 수 없습니다.".into()))
}

impl Workbook {
    /// 그림으로 붙여넣기 (`source` `None`) or 연결된 그림: a picture of a range of
    /// cells at cell (`row`, `col`). `data` is its image now, `width` × `height`
    /// the size of the range on screen at 100%.
    #[allow(clippy::too_many_arguments)]
    pub fn add_range_picture(
        &mut self,
        sheet: u32,
        row: i32,
        col: i32,
        data: &str,
        width: f64,
        height: f64,
        source: Option<(u32, CellRange)>,
    ) -> Result<Picture> {
        self.guard(sheet, CellRange { r0: row, c0: col, r1: row, c1: col }, Guard::Objects)?;
        let link = match source {
            None => None,
            Some((from, r)) => {
                let cells = i64::from(r.r1 - r.r0 + 1) * i64::from(r.c1 - r.c0 + 1);
                if r.r0 < 1 || r.c0 < 1 || cells < 1 || cells > MAX_PICTURE_CELLS {
                    return Err(CellxError::Calc(format!("그림으로 보일 수 있는 범위는 {MAX_PICTURE_CELLS}칸까지입니다.")));
                }
                let names = self.sheet_names();
                let name = names.get(from as usize).ok_or_else(|| CellxError::Calc(format!("시트가 없습니다: {from}")))?;
                Some(qualified(name, &absolute(r)))
            }
        };
        let bytes = decode(data)?;
        let (mime, ..) = image_info(&bytes).ok_or_else(|| CellxError::Calc("그림 데이터를 읽을 수 없습니다.".into()))?;
        let number = self.pictures.iter().filter(|p| p.sheet == sheet).count() + 1;
        let id = self.next_object_id;
        self.next_object_id += 1;
        let (width, height) = (width.max(4.0), height.max(4.0));
        let picture = Picture {
            id,
            sheet,
            name: format!("그림 {number}"),
            mime: mime.to_string(),
            anchor: Anchor { row, col, dx: 0.0, dy: 0.0, width, height, no_print: false },
            ratio: width / height,
            data: Blob(Arc::new(bytes)),
            link,
        };
        let start = self.begin();
        self.pictures.push(picture.clone());
        self.commit(start)?;
        Ok(picture)
    }

    /// Renews the stored image of a linked picture before saving. Not an edit:
    /// it adds nothing to undo.
    pub fn set_picture_snapshot(&mut self, id: u32, data: &str) -> Result<()> {
        let bytes = decode(data)?;
        let (mime, ..) = image_info(&bytes).ok_or_else(|| CellxError::Calc("그림 데이터를 읽을 수 없습니다.".into()))?;
        let p = self
            .pictures
            .iter_mut()
            .find(|p| p.id == id && p.link.is_some())
            .ok_or_else(|| CellxError::Calc("그림이 없습니다".into()))?;
        if *p.data.0 != bytes {
            p.mime = mime.to_string();
            p.data = Blob(Arc::new(bytes));
        }
        Ok(())
    }

    /// Every linked picture of the workbook.
    pub fn linked_pictures(&self) -> Vec<Picture> {
        self.pictures.iter().filter(|p| p.link.is_some()).cloned().collect()
    }

    /// The deleted sheet `name` takes the cells of its linked pictures with it.
    pub(crate) fn break_picture_links(&mut self, name: &str) {
        let prefix = qualified(name, "");
        for p in &mut self.pictures {
            if p.link.as_ref().is_some_and(|l| l.starts_with(&prefix)) {
                p.link = Some(BROKEN_LINK.into());
            }
        }
    }

    pub(crate) fn broken_picture_links(&self) -> Vec<BrokenPictureLink> {
        let mut seen: std::collections::HashMap<u32, usize> = Default::default();
        let mut out = Vec::new();
        for p in &self.pictures {
            let nth = seen.entry(p.sheet).or_default();
            if p.link.as_deref() == Some(BROKEN_LINK) {
                out.push(BrokenPictureLink { sheet: p.sheet, nth: *nth });
            }
            *nth += 1;
        }
        out
    }

    pub(crate) fn restore_broken_picture_links(&mut self, links: &[BrokenPictureLink]) {
        for l in links {
            if let Some(p) = self.pictures.iter_mut().filter(|p| p.sheet == l.sheet).nth(l.nth) {
                p.link = Some(BROKEN_LINK.into());
            }
        }
    }

    /// `cellRange` of the camera tool for a picture on `sheet`: without the
    /// sheet name for its own cells; `None` when the link is broken.
    pub(crate) fn camera_range(&self, sheet: u32, link: &str) -> Option<String> {
        if link == BROKEN_LINK {
            return None;
        }
        let own = self.sheet_names().get(sheet as usize).map(|n| qualified(n, ""))?;
        Some(link.strip_prefix(&own).unwrap_or(link).to_string())
    }

    /// The link for a `cellRange` read from a file; `None` for what CellX does
    /// not follow (a name, another workbook).
    pub(crate) fn link_from_camera(&self, sheet: u32, cell_range: &str) -> Option<String> {
        let text = cell_range.trim().trim_start_matches('=');
        let (on, r0, c0, r1, c1) = parse_range(text)?;
        let names = self.sheet_names();
        let name = match on {
            Some(n) => names.iter().find(|x| x.eq_ignore_ascii_case(&n))?,
            None => names.get(sheet as usize)?,
        };
        Some(qualified(name, &absolute(CellRange { r0, c0, r1, c1 })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(crate::pictures::tests_png())
    }

    fn link(wb: &Workbook) -> String {
        wb.linked_pictures()[0].link.clone().unwrap()
    }

    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.add_sheet().unwrap();
        wb.rename_sheet(1, "내 자료").unwrap();
        wb.set_input(1, 2, 2, "7").unwrap();
        wb.add_range_picture(0, 1, 4, &png(), 160.0, 40.0, Some((1, CellRange { r0: 2, c0: 2, r1: 4, c1: 3 }))).unwrap();
        wb
    }

    #[test]
    fn follows_rows_columns_names_and_deleted_cells() {
        let mut wb = book();
        assert_eq!(link(&wb), "'내 자료'!$B$2:$C$4");
        wb.insert_rows(1, 1, 2).unwrap();
        assert_eq!(link(&wb), "'내 자료'!$B$4:$C$6");
        wb.insert_columns(1, 3, 1).unwrap();
        assert_eq!(link(&wb), "'내 자료'!$B$4:$D$6");
        wb.rename_sheet(1, "Data").unwrap();
        assert_eq!(link(&wb), "Data!$B$4:$D$6");
        wb.delete_rows(1, 4, 3).unwrap();
        assert_eq!(link(&wb), BROKEN_LINK);
        wb.undo().unwrap();
        assert_eq!(link(&wb), "Data!$B$4:$D$6");
        wb.delete_sheet(1).unwrap();
        assert_eq!(link(&wb), BROKEN_LINK);
        wb.undo().unwrap();
        assert_eq!(link(&wb), "Data!$B$4:$D$6");
    }

    #[test]
    fn a_copied_sheet_shows_its_own_cells() {
        let mut wb = Workbook::new().unwrap();
        wb.add_range_picture(0, 1, 4, &png(), 80.0, 20.0, Some((0, CellRange { r0: 1, c0: 1, r1: 1, c1: 1 }))).unwrap();
        wb.copy_sheet(0, 1).unwrap();
        let links: Vec<_> = wb.linked_pictures().into_iter().map(|p| p.link.unwrap()).collect();
        assert_eq!(links, ["Sheet1!$A$1", "'Sheet1 (2)'!$A$1"]);
    }

    #[test]
    fn limits_the_range_and_protects_the_sheet() {
        let mut wb = Workbook::new().unwrap();
        let huge = CellRange { r0: 1, c0: 1, r1: 5001, c1: 1 };
        assert!(wb.add_range_picture(0, 1, 1, &png(), 80.0, 20.0, Some((0, huge))).is_err());
        assert!(wb.pictures(0).is_empty());
    }

    #[test]
    fn round_trips_through_xlsx_and_cellx() {
        let mut wb = book();
        wb.add_range_picture(0, 9, 1, &png(), 80.0, 20.0, Some((0, CellRange { r0: 1, c0: 1, r1: 2, c1: 2 }))).unwrap();
        let dir = std::env::temp_dir().join(format!("cellx-camera-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.xlsx");
        std::fs::write(&path, wb.xlsx_bytes().unwrap()).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        let links: Vec<_> = back.pictures(0).into_iter().map(|p| p.link.unwrap()).collect();
        assert_eq!(links, ["'내 자료'!$B$2:$C$4", "Sheet1!$A$1:$B$2"]);

        assert_eq!(crate::project::format_version_for(&wb), 4);
        wb.delete_sheet(1).unwrap();
        let project = dir.join("c.cellx");
        crate::project::save_project(&mut wb, &project).unwrap();
        let back = crate::project::open_project(&project).unwrap();
        let links: Vec<_> = back.pictures(0).into_iter().map(|p| p.link.unwrap()).collect();
        assert_eq!(links, [BROKEN_LINK, "Sheet1!$A$1:$B$2"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
