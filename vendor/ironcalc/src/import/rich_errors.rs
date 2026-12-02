//! CellX: the error a cell really holds when Excel saved it as a rich value.
//!
//! Errors newer than the file format (#SPILL!, #CALC!, …) are written as
//! `<c t="e" vm="N"><v>#VALUE!</v></c>`: the cached text is #VALUE! for older
//! readers and `vm` points into `xl/metadata.xml`, whose value metadata leads
//! to a rich value in `xl/richData/rdrichvalue.xml` of the `_error` structure.
//! Its `errorType` is the error: ERROR.TYPE minus one (2 #VALUE!, 8 #SPILL!,
//! 13 #CALC!).
//!
//! The `vm` numbers are per file, so they are resolved here instead of being
//! read as fixed numbers: IronCalc's `HLOOKUP_VLOOKUP_issue_1762.xlsx` has
//! vm 1 and 2 both #VALUE!, and `CHAR_issue_1663.xlsx` has vm 1 #SPILL! and
//! vm 2 #CALC!.

use std::collections::HashMap;
use std::io::{BufReader, Read};

use super::xml::XmlNode;

fn read_part<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
    path: &str,
) -> Option<XmlNode> {
    let file = archive.by_name(path).ok()?;
    XmlNode::parse(BufReader::new(file)).ok()
}

/// The English name of a rich value `errorType`, for the errors IronCalc has.
fn error_name(error_type: i64) -> Option<&'static str> {
    Some(match error_type {
        0 => "#NULL!",
        1 => "#DIV/0!",
        2 => "#VALUE!",
        3 => "#REF!",
        4 => "#NAME?",
        5 => "#NUM!",
        6 => "#N/A",
        8 => "#SPILL!",
        13 => "#CALC!",
        _ => return None,
    })
}

/// From a cell's `vm` attribute to the English name of the error it holds.
/// Empty if the file has no rich value errors.
pub(super) fn load_value_errors<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
) -> HashMap<String, &'static str> {
    let mut errors = HashMap::new();
    let Some(metadata) = read_part(archive, "xl/metadata.xml") else {
        return errors;
    };
    let Some(values) = read_part(archive, "xl/richData/rdrichvalue.xml") else {
        return errors;
    };
    let Some(structures) = read_part(archive, "xl/richData/rdrichvaluestructure.xml") else {
        return errors;
    };
    // Position of `errorType` among the keys of each `_error` structure.
    let error_key: Vec<Option<usize>> = structures
        .children()
        .filter(|s| s.has_tag_name("s"))
        .map(|s| {
            if s.attribute("t") != Some("_error") {
                return None;
            }
            s.children()
                .filter(|k| k.has_tag_name("k"))
                .position(|k| k.attribute("n") == Some("errorType"))
        })
        .collect();
    // The error of each rich value, by index.
    let rich_errors: Vec<Option<&'static str>> = values
        .children()
        .filter(|rv| rv.has_tag_name("rv"))
        .map(|rv| {
            let s: usize = rv.attribute("s")?.parse().ok()?;
            let key = (*error_key.get(s)?)?;
            let v = rv.children().filter(|v| v.has_tag_name("v")).nth(key)?;
            error_name(v.text()?.trim().parse().ok()?)
        })
        .collect();
    // Metadata types are numbered from 1; only XLRICHVALUE leads to rich values.
    let types: Vec<&str> = metadata
        .child("metadataTypes")
        .map(|t| {
            t.children()
                .filter(|m| m.has_tag_name("metadataType"))
                .map(|m| m.attribute("name").unwrap_or(""))
                .collect()
        })
        .unwrap_or_default();
    let Some(future) = metadata
        .children()
        .find(|f| f.has_tag_name("futureMetadata") && f.attribute("name") == Some("XLRICHVALUE"))
    else {
        return errors;
    };
    // The rich value index of each XLRICHVALUE future metadata block.
    let blocks: Vec<Option<usize>> = future
        .children()
        .filter(|bk| bk.has_tag_name("bk"))
        .map(|bk| {
            bk.descendants()
                .find(|n| n.has_tag_name("rvb"))
                .and_then(|n| n.attribute("i"))
                .and_then(|i| i.parse().ok())
        })
        .collect();
    let Some(value_metadata) = metadata.child("valueMetadata") else {
        return errors;
    };
    for (index, bk) in value_metadata
        .children()
        .filter(|bk| bk.has_tag_name("bk"))
        .enumerate()
    {
        let Some(rc) = bk.child("rc") else { continue };
        let Some(t) = rc.attribute("t").and_then(|t| t.parse::<usize>().ok()) else {
            continue;
        };
        if t == 0 || types.get(t - 1) != Some(&"XLRICHVALUE") {
            continue;
        }
        let Some(v) = rc.attribute("v").and_then(|v| v.parse::<usize>().ok()) else {
            continue;
        };
        if let Some(name) = blocks
            .get(v)
            .copied()
            .flatten()
            .and_then(|i| rich_errors.get(i).copied().flatten())
        {
            errors.insert((index + 1).to_string(), name);
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn archive(parts: &[(&str, &str)]) -> zip::read::ZipArchive<Cursor<Vec<u8>>> {
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            for (name, content) in parts {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        zip::read::ZipArchive::new(Cursor::new(buffer.into_inner())).unwrap()
    }

    // As in IronCalc's CHAR_issue_1663.xlsx: the dynamic array type comes
    // first, the spill error's structure has offsets before `errorType`.
    #[test]
    fn value_metadata_leads_to_the_error_type() {
        let mut a = archive(&[
            (
                "xl/metadata.xml",
                r#"<metadata xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:xlrd="http://schemas.microsoft.com/office/spreadsheetml/2017/richdata"><metadataTypes count="2"><metadataType name="XLDAPR"/><metadataType name="XLRICHVALUE"/></metadataTypes><futureMetadata name="XLDAPR" count="1"><bk><extLst><ext><xda:dynamicArrayProperties xmlns:xda="x" fDynamic="1"/></ext></extLst></bk></futureMetadata><futureMetadata name="XLRICHVALUE" count="2"><bk><extLst><ext><xlrd:rvb i="0"/></ext></extLst></bk><bk><extLst><ext><xlrd:rvb i="1"/></ext></extLst></bk></futureMetadata><cellMetadata count="1"><bk><rc t="1" v="0"/></bk></cellMetadata><valueMetadata count="2"><bk><rc t="2" v="0"/></bk><bk><rc t="2" v="1"/></bk></valueMetadata></metadata>"#,
            ),
            (
                "xl/richData/rdrichvalue.xml",
                r#"<rvData count="2"><rv s="0"><v>0</v><v>8</v><v>2</v><v>1</v></rv><rv s="1"><v>13</v><v>3</v></rv></rvData>"#,
            ),
            (
                "xl/richData/rdrichvaluestructure.xml",
                r#"<rvStructures count="2"><s t="_error"><k n="colOffset" t="i"/><k n="errorType" t="i"/><k n="rwOffset" t="i"/><k n="subType" t="i"/></s><s t="_error"><k n="errorType" t="i"/><k n="subType" t="i"/></s></rvStructures>"#,
            ),
        ]);
        let errors = load_value_errors(&mut a);
        assert_eq!(errors.get("1"), Some(&"#SPILL!"));
        assert_eq!(errors.get("2"), Some(&"#CALC!"));
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn value_errors_stay_value_errors() {
        let mut a = archive(&[
            (
                "xl/metadata.xml",
                r#"<metadata><metadataTypes count="1"><metadataType name="XLRICHVALUE"/></metadataTypes><futureMetadata name="XLRICHVALUE" count="2"><bk><extLst><ext><rvb i="0"/></ext></extLst></bk><bk><extLst><ext><rvb i="1"/></ext></extLst></bk></futureMetadata><valueMetadata count="2"><bk><rc t="1" v="0"/></bk><bk><rc t="1" v="1"/></bk></valueMetadata></metadata>"#,
            ),
            (
                "xl/richData/rdrichvalue.xml",
                r#"<rvData count="2"><rv s="0"><v>2</v><v>3</v></rv><rv s="0"><v>2</v><v>1</v></rv></rvData>"#,
            ),
            (
                "xl/richData/rdrichvaluestructure.xml",
                r#"<rvStructures count="1"><s t="_error"><k n="errorType" t="i"/><k n="subType" t="i"/></s></rvStructures>"#,
            ),
        ]);
        let errors = load_value_errors(&mut a);
        assert_eq!(errors.get("1"), Some(&"#VALUE!"));
        assert_eq!(errors.get("2"), Some(&"#VALUE!"));
    }

    // The whole file: cells read through `vm` hold the error itself.
    #[test]
    fn cells_hold_the_rich_value_error() {
        use ironcalc_base::types::{Cell, FormulaValue};
        let parts = [
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetData><row r="1"><c r="A1" t="e" vm="1"><f>CHAR({65,66})</f><v>#VALUE!</v></c><c r="B1" t="e" vm="2"><f>1/0+FOO</f><v>#VALUE!</v></c><c r="C1" t="e"><f>"a"+1</f><v>#VALUE!</v></c></row></sheetData></worksheet>"#,
            ),
            (
                "xl/metadata.xml",
                r#"<metadata><metadataTypes count="1"><metadataType name="XLRICHVALUE"/></metadataTypes><futureMetadata name="XLRICHVALUE" count="2"><bk><extLst><ext><rvb i="0"/></ext></extLst></bk><bk><extLst><ext><rvb i="1"/></ext></extLst></bk></futureMetadata><valueMetadata count="2"><bk><rc t="1" v="0"/></bk><bk><rc t="1" v="1"/></bk></valueMetadata></metadata>"#,
            ),
            (
                "xl/richData/rdrichvalue.xml",
                r#"<rvData count="2"><rv s="0"><v>0</v><v>8</v><v>2</v><v>1</v></rv><rv s="1"><v>13</v><v>3</v></rv></rvData>"#,
            ),
            (
                "xl/richData/rdrichvaluestructure.xml",
                r#"<rvStructures count="2"><s t="_error"><k n="colOffset" t="i"/><k n="errorType" t="i"/><k n="rwOffset" t="i"/><k n="subType" t="i"/></s><s t="_error"><k n="errorType" t="i"/><k n="subType" t="i"/></s></rvStructures>"#,
            ),
        ];
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            for (name, content) in parts {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        let workbook =
            crate::import::load_from_xlsx_bytes(buffer.get_ref(), "t", "en", "UTC").unwrap();
        let data = &workbook.worksheets[0].sheet_data;
        let error = |column: i32| match data.cell(1, column).unwrap().as_ref() {
            Cell::CellFormula { v, .. } | Cell::ArrayFormula { v, .. } => match v {
                FormulaValue::Error { ei, .. } => ei.to_string(),
                other => format!("{other:?}"),
            },
            other => format!("{other:?}"),
        };
        assert_eq!(error(1), "#SPILL!");
        assert_eq!(error(2), "#CALC!");
        assert_eq!(error(3), "#VALUE!");
    }

    #[test]
    fn no_rich_data_means_no_errors() {
        let mut a = archive(&[("xl/workbook.xml", "<workbook/>")]);
        assert!(load_value_errors(&mut a).is_empty());
    }
}
