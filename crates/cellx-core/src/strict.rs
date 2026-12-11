//! Strict Open XML (ISO/IEC 29500 Strict) workbooks: the same parts as a
//! transitional xlsx under other namespace names. They are read by renaming
//! the namespaces to their transitional names before the reader sees them.

use std::borrow::Cow;
use std::io::{Cursor, Read, Write};

/// Strict namespace names and their transitional names, longest first where
/// one is a prefix of another.
const NAMESPACES: &[(&str, &str)] = &[
    (
        "http://purl.oclc.org/ooxml/spreadsheetml/main",
        "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/relationships/extendedProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/relationships/customProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/relationships",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/extendedProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/customProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/docPropsVTypes",
        "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes",
    ),
    (
        "http://purl.oclc.org/ooxml/drawingml/spreadsheetDrawing",
        "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing",
    ),
    (
        "http://purl.oclc.org/ooxml/drawingml/chart",
        "http://schemas.openxmlformats.org/drawingml/2006/chart",
    ),
    (
        "http://purl.oclc.org/ooxml/drawingml/main",
        "http://schemas.openxmlformats.org/drawingml/2006/main",
    ),
];

const STRICT_MARK: &str = "http://purl.oclc.org/ooxml/";

/// The file as a transitional xlsx the reader takes: a Strict file with its
/// namespaces renamed, part names written with backslashes or in another case
/// (`xl\\sharedstrings.xml`, as some generators write them) under their
/// standard names; any other file as it is.
pub fn to_transitional(bytes: &[u8]) -> Cow<'_, [u8]> {
    match convert(bytes) {
        Some(converted) => Cow::Owned(converted),
        None => Cow::Borrowed(bytes),
    }
}

/// Part names the reader looks up by their exact standard spelling.
const STANDARD_PARTS: &[&str] = &[
    "[Content_Types].xml",
    "_rels/.rels",
    "xl/workbook.xml",
    "xl/_rels/workbook.xml.rels",
    "xl/styles.xml",
    "xl/sharedStrings.xml",
    "xl/theme/theme1.xml",
    "docProps/core.xml",
    "docProps/app.xml",
];

/// The standard name of a part, if `name` spells one differently.
fn standard_name(name: &str, targets: &[String]) -> Option<String> {
    let slashed = name.replace('\\', "/");
    let lower = slashed.to_lowercase();
    let known = STANDARD_PARTS
        .iter()
        .map(|s| s.to_string())
        .chain(targets.iter().cloned());
    for part in known {
        if part.to_lowercase() == lower {
            return (part != name).then_some(part);
        }
    }
    (slashed != name).then_some(slashed)
}

fn convert(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_string()))
        .collect();
    let find = |zip: &mut zip::ZipArchive<Cursor<&[u8]>>, wanted: &str| -> Option<String> {
        let name = names
            .iter()
            .find(|n| n.replace('\\', "/").eq_ignore_ascii_case(wanted))?
            .clone();
        let mut text = String::new();
        zip.by_name(&name).ok()?.read_to_string(&mut text).ok()?;
        Some(text)
    };
    // The package relationships name the workbook part with a Strict type.
    let strict = find(&mut zip, "_rels/.rels").is_some_and(|root| root.contains(STRICT_MARK));
    // The parts the workbook names, as the reader will look them up.
    let targets: Vec<String> = find(&mut zip, "xl/_rels/workbook.xml.rels")
        .map(|rels| {
            rels.split("Target=\"")
                .skip(1)
                .filter_map(|rest| rest.split('"').next())
                .map(|t| match t.strip_prefix('/') {
                    Some(absolute) => absolute.to_string(),
                    None => format!("xl/{t}"),
                })
                .collect()
        })
        .unwrap_or_default();
    let renamed = names.iter().any(|n| standard_name(n, &targets).is_some());
    if !strict && !renamed {
        return None;
    }
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).ok()?;
        let original = entry.name().ok()?.to_string();
        let name = standard_name(&original, &targets).unwrap_or(original);
        if entry.is_dir() {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).ok()?;
        let is_xml = name.ends_with(".xml") || name.ends_with(".rels") || name.ends_with(".vml");
        if is_xml && strict {
            if let Ok(text) = String::from_utf8(data.clone()) {
                let mut text = text;
                for (strict, transitional) in NAMESPACES {
                    text = text.replace(strict, transitional);
                }
                data = text.into_bytes();
            }
        }
        out.start_file(name, options).ok()?;
        out.write_all(&data).ok()?;
    }
    Some(out.finish().ok()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in parts {
            out.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(text.as_bytes()).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    #[test]
    fn transitional_files_are_left_alone() {
        let bytes = zip_of(&[(
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#,
        )]);
        assert!(matches!(to_transitional(&bytes), Cow::Borrowed(_)));
        assert!(matches!(to_transitional(b"not a zip"), Cow::Borrowed(_)));
    }

    #[test]
    fn strict_namespaces_are_renamed() {
        let bytes = zip_of(&[
            (
                "_rels/.rels",
                r#"<Relationships><Relationship Type="http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Type="http://purl.oclc.org/ooxml/officeDocument/relationships/extendedProperties" Target="docProps/app.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships"/>"#,
            ),
        ]);
        let converted = to_transitional(&bytes).into_owned();
        let mut zip = zip::ZipArchive::new(Cursor::new(converted)).unwrap();
        let mut read = |n: &str| {
            let mut s = String::new();
            zip.by_name(n).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let rels = read("_rels/.rels");
        assert!(rels.contains(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
        ));
        assert!(rels.contains("http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties"));
        assert_eq!(
            read("xl/workbook.xml"),
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"/>"#
        );
    }

    #[test]
    fn a_minimal_strict_workbook_with_iso_dates_opens() {
        let bytes = zip_of(&[
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships" conformance="strict"><sheets><sheet name="Dates" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/styles" Target="styles.xml"/></Relationships>"#,
            ),
            (
                "xl/styles.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><styleSheet xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs></styleSheet>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main"><sheetData><row r="1"><c r="A1" t="d"><v>2024-02-29T12:00:00Z</v></c><c r="B1" t="d"><v>1900-01-01</v></c><c r="C1"><f>A1+1</f><v>45352.5</v></c></row></sheetData></worksheet>"#,
            ),
        ]);
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("minimal-strict.xlsx");
        std::fs::write(&path, bytes).unwrap();
        let wb = crate::workbook::Workbook::open_xlsx(&path).unwrap();
        assert_eq!(
            wb.value(0, 1, 1).unwrap(),
            crate::value::Scalar::Number(45351.5)
        );
        assert_eq!(
            wb.value(0, 1, 2).unwrap(),
            crate::value::Scalar::Number(1.0)
        );
        assert_eq!(
            wb.value(0, 1, 3).unwrap(),
            crate::value::Scalar::Number(45352.5)
        );
    }

    #[test]
    fn part_names_with_backslashes_or_another_case_are_standardised() {
        let bytes = zip_of(&[
            ("[content_types].xml", "<Types/>"),
            ("_rels\\.rels", "<Relationships/>"),
            (
                "xl\\_rels\\workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/Sheet1.xml"/></Relationships>"#,
            ),
            ("xl\\sharedstrings.xml", "<sst/>"),
            ("xl\\worksheets\\sheet1.xml", "<worksheet/>"),
        ]);
        let converted = to_transitional(&bytes).into_owned();
        let zip = zip::ZipArchive::new(Cursor::new(converted)).unwrap();
        let mut names: Vec<String> = zip
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.to_string()))
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "[Content_Types].xml",
                "_rels/.rels",
                "xl/_rels/workbook.xml.rels",
                "xl/sharedStrings.xml",
                "xl/worksheets/Sheet1.xml"
            ]
        );
    }

    #[test]
    fn poi_strict_samples_open() {
        let dir = std::path::Path::new("/tmp/poi/test-data/spreadsheet");
        for name in [
            "SampleSS.strict.xlsx",
            "SimpleStrict.xlsx",
            "sample.strict.xlsx",
        ] {
            let path = dir.join(name);
            if !path.exists() {
                continue;
            }
            let wb = crate::workbook::Workbook::open_xlsx(&path);
            assert!(wb.is_ok(), "{name}: {:?}", wb.err());
        }
        // Other files the reader used to refuse.
        for name in [
            "49609.xlsx",
            "56278.xlsx",
            "59021.xlsx",
            "60825.xlsx",
            "invalid_cell_reference.xlsx",
            "poc-shared-strings.xlsx",
            "style-alternate-content.xlsx",
        ] {
            let path = dir.join(name);
            if path.exists() {
                let wb = crate::workbook::Workbook::open_xlsx(&path);
                assert!(wb.is_ok(), "{name}: {:?}", wb.err());
            }
        }
        // Strict writes dates as ISO 8601 (t="d"): 1990-01-01 is serial 32874.
        let path = dir.join("SimpleStrict.xlsx");
        if path.exists() {
            let wb = crate::workbook::Workbook::open_xlsx(&path).unwrap();
            assert_eq!(
                wb.value(1, 4, 1).unwrap(),
                crate::value::Scalar::Number(32874.0)
            );
        }
    }
}
