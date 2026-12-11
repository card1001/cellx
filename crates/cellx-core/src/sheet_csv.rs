//! Writes one regular sheet as CSV text, the way the grid shows it
//! (Excel's "CSV UTF-8" save): formatted values, not formulas.

use std::path::Path;

use crate::data::{DataStore, TextEncoding};
use crate::error::{CellxError, Result};
use crate::workbook::Workbook;

/// CSV text of the used range: comma-separated, CRLF line ends, fields quoted
/// only when they hold a comma, quote or line break. Merged cells give the
/// top-left value and empty fields (the other cells hold nothing).
pub(crate) fn sheet_csv_text(wb: &Workbook, sheet: u32) -> Result<String> {
    let (last_row, last_col) = wb.dimensions(sheet)?;
    let model = wb.model();
    let mut out = String::new();
    for row in 1..=last_row {
        for col in 1..=last_col {
            if col > 1 {
                out.push(',');
            }
            let text = model.get_formatted_cell_value(sheet, row, col)?;
            if text.contains([',', '"', '\r', '\n']) {
                out.push('"');
                out.push_str(&text.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(&text);
            }
        }
        out.push_str("\r\n");
    }
    Ok(out)
}

impl Workbook {
    /// Saves a sheet as CSV. `encoding`: `None`/`utf-8` = UTF-8 with BOM (opens
    /// correctly in Excel), `utf-8-nobom`, or a legacy name (`cp949`, ...).
    /// The file is written next to the destination and then moved over it, so a
    /// failure leaves an existing file as it was.
    pub fn export_sheet_csv(&self, sheet: u32, path: &Path, encoding: Option<&str>) -> Result<()> {
        let name = encoding
            .map(|e| e.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let bytes = match name.as_str() {
            "" | "auto" | "utf-8" | "utf8" => {
                let mut b = vec![0xEF, 0xBB, 0xBF];
                b.extend_from_slice(sheet_csv_text(self, sheet)?.as_bytes());
                b
            }
            "utf-8-nobom" | "utf8-nobom" => sheet_csv_text(self, sheet)?.into_bytes(),
            other => match TextEncoding::from_name(other) {
                Some(TextEncoding::Legacy(enc)) => {
                    let text = sheet_csv_text(self, sheet)?;
                    let (bytes, _, bad) = enc.encode(&text);
                    if bad {
                        let c = text
                            .chars()
                            .find(|c| enc.encode(&c.to_string()).2)
                            .unwrap_or('?');
                        return Err(CellxError::TextEncoding(format!(
                            "'{c}' (U+{:04X}) 문자는 {}로 저장할 수 없습니다. UTF-8로 내보내세요",
                            c as u32,
                            TextEncoding::Legacy(enc).name()
                        )));
                    }
                    bytes.into_owned()
                }
                _ => return Err(CellxError::CsvEncoding(other.to_string())),
            },
        };
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sheet.csv");
        let temp = path.with_file_name(format!(".{file}.cellx-export-{}.tmp", std::process::id()));
        let result = std::fs::write(&temp, &bytes)
            .map_err(CellxError::from)
            .and_then(|_| DataStore::replace_export_file(&temp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wb() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "이름").unwrap();
        wb.set_input(0, 1, 2, "a,b").unwrap();
        wb.set_input(0, 2, 1, "=1+2").unwrap();
        wb.set_input(0, 2, 2, "say \"hi\"").unwrap();
        wb.set_input(0, 3, 2, "0.5").unwrap();
        wb
    }

    #[test]
    fn shows_values_and_quotes_fields() {
        let text = sheet_csv_text(&wb(), 0).unwrap();
        assert_eq!(text, "이름,\"a,b\"\r\n3,\"say \"\"hi\"\"\"\r\n,0.5\r\n");
    }

    #[test]
    fn utf8_has_bom_and_cp949_encodes() {
        let dir = std::env::temp_dir().join(format!("cellx-sheetcsv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = wb();
        let p = dir.join("a.csv");
        w.export_sheet_csv(0, &p, None).unwrap();
        assert_eq!(&std::fs::read(&p).unwrap()[..3], &[0xEF, 0xBB, 0xBF]);
        w.export_sheet_csv(0, &p, Some("utf-8-nobom")).unwrap();
        assert!(std::fs::read(&p).unwrap().starts_with("이름".as_bytes()));
        w.export_sheet_csv(0, &p, Some("cp949")).unwrap();
        assert_eq!(&std::fs::read(&p).unwrap()[..4], &[0xC0, 0xCC, 0xB8, 0xA7]);
        assert!(w.export_sheet_csv(0, &p, Some("nope")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unmappable_character_keeps_old_file() {
        let dir = std::env::temp_dir().join(format!("cellx-sheetcsv2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = wb();
        let p = dir.join("b.csv");
        std::fs::write(&p, "old").unwrap();
        w.set_input(0, 1, 1, "😀").unwrap();
        assert!(w.export_sheet_csv(0, &p, Some("cp949")).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "old");
        let _ = std::fs::remove_dir_all(dir);
    }
}
