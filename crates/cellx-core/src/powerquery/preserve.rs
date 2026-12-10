//! Keeping an xlsx's Power Query parts when CellX saves it again as xlsx.
//!
//! IronCalc writes none of them, so they are read when the file is opened and
//! put back on save, byte for byte:
//! - the `customXml/itemN.xml` part that holds the `DataMashup` (with its
//!   `itemPropsN.xml`), which carries the M queries;
//! - `xl/connections.xml`, the connections the queries load through;
//! - each query table (`xl/queryTables/queryTableN.xml`) together with the
//!   table it fills, matched by the table's name.
//!
//! A query table is put back only when the table CellX writes still has the
//! same columns (ids and names) as when it was read, because the query table's
//! fields point at the table's columns by id. Otherwise the table is saved as
//! an ordinary table and the query (still in the DataMashup) loads nowhere.

use std::io::{Cursor, Read, Seek};

/// The Power Query parts read from an xlsx.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerQueryParts {
    /// `customXml` items whose content is a `DataMashup`.
    pub mashups: Vec<CustomXmlPart>,
    /// `xl/connections.xml`, as read.
    pub connections: Option<Vec<u8>>,
    /// Query tables, with what their table said about them.
    pub query_tables: Vec<QueryTablePart>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomXmlPart {
    pub item: Vec<u8>,
    /// The item's `customXmlProps` part (`itemPropsN.xml`).
    pub props: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryTablePart {
    /// The name of the table the query table fills.
    pub table: String,
    /// `xl/queryTables/queryTableN.xml`, as read.
    pub xml: Vec<u8>,
    /// The table's `connectionId`.
    pub connection_id: u32,
    /// The table's columns as read.
    pub columns: Vec<QueryTableColumn>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryTableColumn {
    pub id: u32,
    pub name: String,
    pub unique_name: Option<String>,
    pub field_id: Option<u32>,
}

impl PowerQueryParts {
    pub fn is_empty(&self) -> bool {
        self.mashups.is_empty() && self.connections.is_none() && self.query_tables.is_empty()
    }

    /// The query table of the table named `name` whose columns, as CellX
    /// writes them (`(id, name)`), are still the ones read. Also needs the
    /// connections part, which the table's `connectionId` points into.
    pub fn query_table_for(&self, name: &str, columns: &[(u32, &str)]) -> Option<&QueryTablePart> {
        self.connections.as_ref()?;
        let qt = self
            .query_tables
            .iter()
            .find(|q| q.table.eq_ignore_ascii_case(name))?;
        let same = qt.columns.len() == columns.len()
            && qt
                .columns
                .iter()
                .zip(columns)
                .all(|(a, (id, n))| a.id == *id && a.name == *n);
        same.then_some(qt)
    }
}

fn read_bytes<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// The relationships of `part`: (type, target resolved against the part's folder).
fn rels<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, part: &str) -> Vec<(String, String)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let Some(raw) = read_bytes(zip, &format!("{dir}/_rels/{file}.rels")) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw);
    let Ok(doc) = roxmltree::Document::parse(&text) else {
        return Vec::new();
    };
    doc.descendants()
        .filter(|n| n.has_tag_name("Relationship") && n.attribute("TargetMode") != Some("External"))
        .filter_map(|n| {
            let kind = n.attribute("Type")?.rsplit('/').next()?.to_string();
            Some((kind, resolve(dir, n.attribute("Target")?)))
        })
        .collect()
}

fn resolve(base_dir: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Reads the Power Query parts of an xlsx. Nothing is read from a file that
/// is not a zip.
pub fn read_power_query_parts(xlsx: &[u8]) -> PowerQueryParts {
    let mut out = PowerQueryParts::default();
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else {
        return out;
    };
    let names: Vec<String> = (0..zip.len())
        .filter_map(|i| {
            zip.by_index(i)
                .ok()
                .and_then(|f| f.name().ok().map(|n| n.to_string()))
        })
        .collect();

    // DataMashup items: any customXml/item*.xml (not itemProps) holding one.
    for name in &names {
        let Some(file) = name.strip_prefix("customXml/") else {
            continue;
        };
        if !file.starts_with("item")
            || file.starts_with("itemProps")
            || !file.ends_with(".xml")
            || file.contains('/')
        {
            continue;
        }
        let Some(item) = read_bytes(&mut zip, name) else {
            continue;
        };
        if !super::mashup::decode_xml_text(&item).contains("DataMashup") {
            continue;
        }
        let props = rels(&mut zip, name)
            .into_iter()
            .find(|(k, _)| k == "customXmlProps")
            .and_then(|(_, t)| read_bytes(&mut zip, &t));
        out.mashups.push(CustomXmlPart { item, props });
    }

    let wb_rels = rels(&mut zip, "xl/workbook.xml");
    let conn = wb_rels
        .iter()
        .find(|(k, _)| k == "connections")
        .map(|(_, t)| t.clone())
        .unwrap_or_else(|| "xl/connections.xml".into());
    out.connections = read_bytes(&mut zip, &conn);

    for name in names
        .iter()
        .filter(|n| n.starts_with("xl/tables/") && n.ends_with(".xml") && !n.contains("/_rels/"))
    {
        let Some((_, target)) = rels(&mut zip, name)
            .into_iter()
            .find(|(k, _)| k == "queryTable")
        else {
            continue;
        };
        let Some(xml) = read_bytes(&mut zip, &target) else {
            continue;
        };
        let Some(table) = read_bytes(&mut zip, name) else {
            continue;
        };
        let text = String::from_utf8_lossy(&table);
        let Ok(doc) = roxmltree::Document::parse(&text) else {
            continue;
        };
        let root = doc.root_element();
        let Some(table_name) = root
            .attribute("name")
            .or_else(|| root.attribute("displayName"))
        else {
            continue;
        };
        let columns = root
            .descendants()
            .filter(|n| n.has_tag_name("tableColumn"))
            .map(|c| QueryTableColumn {
                id: c.attribute("id").and_then(|v| v.parse().ok()).unwrap_or(0),
                name: c.attribute("name").unwrap_or("").to_string(),
                unique_name: c.attribute("uniqueName").map(str::to_string),
                field_id: c
                    .attribute("queryTableFieldId")
                    .and_then(|v| v.parse().ok()),
            })
            .collect();
        out.query_tables.push(QueryTablePart {
            table: table_name.to_string(),
            xml,
            connection_id: root
                .attribute("connectionId")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            columns,
        });
    }
    out
}

/// What the package writer has to add for the book-level parts: the parts,
/// the workbook relationships and the content-type overrides.
pub(crate) struct BookOutput {
    pub parts: Vec<(String, Vec<u8>)>,
    pub workbook_rels: String,
    pub overrides: String,
}

/// The book-level Power Query parts, named so they do not clash with `taken`
/// (the package's part names).
pub(crate) fn book_output(pq: &PowerQueryParts, taken: &[String]) -> BookOutput {
    let mut out = BookOutput {
        parts: Vec::new(),
        workbook_rels: String::new(),
        overrides: String::new(),
    };
    let used = |name: String| taken.iter().any(|t| *t == name);
    let mut n = 0;
    for (k, m) in pq.mashups.iter().enumerate() {
        n = (n + 1..)
            .find(|n| {
                !used(format!("customXml/item{n}.xml"))
                    && !used(format!("customXml/itemProps{n}.xml"))
            })
            .unwrap();
        let item = format!("customXml/item{n}.xml");
        out.parts.push((item.clone(), m.item.clone()));
        out.workbook_rels.push_str(&format!(
            r#"<Relationship Id="rIdCxPq{k}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../{item}"/>"#
        ));
        out.overrides.push_str(&format!(
            r#"<Override PartName="/{item}" ContentType="application/xml"/>"#
        ));
        if let Some(props) = &m.props {
            let p = format!("customXml/itemProps{n}.xml");
            out.parts.push((p.clone(), props.clone()));
            out.parts.push((
                format!("customXml/_rels/item{n}.xml.rels"),
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXmlProps" Target="itemProps{n}.xml"/></Relationships>"#
                )
                .into_bytes(),
            ));
            out.overrides.push_str(&format!(
                r#"<Override PartName="/{p}" ContentType="application/vnd.openxmlformats-officedocument.customXmlProperties+xml"/>"#
            ));
        }
    }
    if let Some(c) = &pq.connections {
        if !taken.iter().any(|t| t == "xl/connections.xml") {
            out.parts.push(("xl/connections.xml".into(), c.clone()));
            out.workbook_rels.push_str(
                r#"<Relationship Id="rIdCxConn" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/connections" Target="connections.xml"/>"#,
            );
            out.overrides.push_str(
                r#"<Override PartName="/xl/connections.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.connections+xml"/>"#,
            );
        }
    }
    out
}

/// The `<table>` attributes and the per-column attributes that tie a table to
/// its query table.
pub(crate) fn table_attrs(qt: &QueryTablePart) -> String {
    format!(
        r#" tableType="queryTable" connectionId="{}""#,
        qt.connection_id
    )
}

pub(crate) fn column_attrs(qt: &QueryTablePart, id: u32) -> String {
    let Some(c) = qt.columns.iter().find(|c| c.id == id) else {
        return String::new();
    };
    let mut s = String::new();
    if let Some(u) = &c.unique_name {
        s.push_str(&format!(r#" uniqueName="{}""#, crate::ooxml::esc(u)));
    }
    if let Some(f) = c.field_id {
        s.push_str(&format!(r#" queryTableFieldId="{f}""#));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbook::CellRange;
    use crate::workbook::Workbook;
    use std::io::Write;

    const CONNECTIONS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><connections xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><connection id="1" keepAlive="1" name="Query - Sales" description="Connection to the 'Sales' query in the workbook." type="5" refreshedVersion="8" background="1" saveData="1"><dbPr connection="Provider=Microsoft.Mashup.OleDb.1;Data Source=$Workbook$;Location=Sales;Extended Properties=&quot;&quot;" command="SELECT * FROM [Sales]"/></connection></connections>"#;
    const QUERY_TABLE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><queryTable xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="ExternalData_1" autoFormatId="16" applyNumberFormats="0" applyBorderFormats="0" applyFontFormats="0" applyPatternFormats="0" applyAlignmentFormats="0" applyWidthHeightFormats="0" connectionId="1"><queryTableRefresh nextId="3"><queryTableFields count="2"><queryTableField id="1" name="이름" tableColumnId="1"/><queryTableField id="2" name="금액" tableColumnId="2"/></queryTableFields></queryTableRefresh></queryTable>"#;
    const PROPS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?><ds:datastoreItem ds:itemID="{11111111-2222-3333-4444-555555555555}" xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml"><ds:schemaRefs/></ds:datastoreItem>"#;

    /// A DataMashup item with one query, `Sales`.
    fn mashup_item() -> Vec<u8> {
        let section = "section Section1;\r\nshared Sales = let Source = 1 in Source;";
        let xlsx = crate::powerquery::mashup::tests::xlsx_with_queries(section, None);
        read_bytes(
            &mut zip::ZipArchive::new(Cursor::new(xlsx)).unwrap(),
            "customXml/item2.xml",
        )
        .unwrap()
    }

    /// Rewrites a CellX-saved xlsx so that it looks like one Excel saved with
    /// a Power Query loaded to the table `Sales`: the DataMashup item, the
    /// connections and the query table, with their relationships.
    fn add_power_query(xlsx: &[u8]) -> Vec<u8> {
        let mut zin = zip::ZipArchive::new(Cursor::new(xlsx)).unwrap();
        let mut out = Cursor::new(Vec::new());
        let mut zw = zip::ZipWriter::new(&mut out);
        let opts = zip::write::SimpleFileOptions::default();
        for i in 0..zin.len() {
            let mut f = zin.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).unwrap();
            let mut s = String::from_utf8_lossy(&buf).to_string();
            match name.as_str() {
                "[Content_Types].xml" => {
                    s = s.replace("</Types>", r#"<Override PartName="/customXml/itemProps1.xml" ContentType="application/vnd.openxmlformats-officedocument.customXmlProperties+xml"/><Override PartName="/xl/connections.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.connections+xml"/><Override PartName="/xl/queryTables/queryTable1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.queryTable+xml"/></Types>"#);
                }
                "xl/_rels/workbook.xml.rels" => {
                    s = s.replace("</Relationships>", r#"<Relationship Id="rIdQ1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../customXml/item1.xml"/><Relationship Id="rIdQ2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/connections" Target="connections.xml"/></Relationships>"#);
                }
                "xl/tables/table1.xml" => {
                    s = s.replacen(
                        " ref=",
                        r#" tableType="queryTable" connectionId="1" ref="#,
                        1,
                    );
                    s = s.replace(
                        r#"<tableColumn id="1" "#,
                        r#"<tableColumn id="1" uniqueName="1" queryTableFieldId="1" "#,
                    );
                    s = s.replace(
                        r#"<tableColumn id="2" "#,
                        r#"<tableColumn id="2" uniqueName="2" queryTableFieldId="2" "#,
                    );
                }
                _ => {}
            }
            zw.start_file(name, opts).unwrap();
            zw.write_all(s.as_bytes()).unwrap();
        }
        let extra: Vec<(&str, Vec<u8>)> = vec![
            ("customXml/item1.xml", mashup_item()),
            ("customXml/itemProps1.xml", PROPS.as_bytes().to_vec()),
            ("customXml/_rels/item1.xml.rels", br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXmlProps" Target="itemProps1.xml"/></Relationships>"#.to_vec()),
            ("xl/connections.xml", CONNECTIONS.as_bytes().to_vec()),
            ("xl/queryTables/queryTable1.xml", QUERY_TABLE.as_bytes().to_vec()),
            ("xl/tables/_rels/table1.xml.rels", br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/queryTable" Target="../queryTables/queryTable1.xml"/></Relationships>"#.to_vec()),
        ];
        for (name, data) in extra {
            zw.start_file(name, opts).unwrap();
            zw.write_all(&data).unwrap();
        }
        zw.finish().unwrap();
        out.into_inner()
    }

    fn excel_like_file(dir: &std::path::Path) -> std::path::PathBuf {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(
            0,
            &[
                (1, 1, "이름".to_string()),
                (1, 2, "금액".to_string()),
                (2, 1, "가".to_string()),
                (2, 2, "10".to_string()),
                (3, 1, "나".to_string()),
                (3, 2, "20".to_string()),
            ],
        )
        .unwrap();
        wb.create_table(
            0,
            CellRange {
                r0: 1,
                c0: 1,
                r1: 3,
                c1: 2,
            },
            true,
            "TableStyleMedium2",
        )
        .unwrap();
        let bytes = add_power_query(&wb.xlsx_bytes().unwrap());
        let path = dir.join("pq.xlsx");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn part(xlsx: &[u8], name: &str) -> Option<Vec<u8>> {
        read_bytes(&mut zip::ZipArchive::new(Cursor::new(xlsx)).unwrap(), name)
    }

    fn table_name(xlsx: &[u8]) -> String {
        let t = String::from_utf8(part(xlsx, "xl/tables/table1.xml").unwrap()).unwrap();
        let at = t.find(" name=\"").unwrap() + 7;
        t[at..at + t[at..].find('"').unwrap()].to_string()
    }

    #[test]
    fn reads_the_power_query_parts() {
        let dir = crate::project::new_work_dir().unwrap();
        let path = excel_like_file(&dir);
        let bytes = std::fs::read(&path).unwrap();
        let pq = read_power_query_parts(&bytes);
        assert_eq!(pq.mashups.len(), 1);
        assert_eq!(pq.mashups[0].item, mashup_item());
        assert_eq!(pq.mashups[0].props.as_deref(), Some(PROPS.as_bytes()));
        assert_eq!(pq.connections.as_deref(), Some(CONNECTIONS.as_bytes()));
        assert_eq!(pq.query_tables.len(), 1);
        let qt = &pq.query_tables[0];
        assert_eq!(qt.table, table_name(&bytes));
        assert_eq!(qt.connection_id, 1);
        assert_eq!(
            qt.columns
                .iter()
                .map(|c| (c.id, c.field_id))
                .collect::<Vec<_>>(),
            vec![(1, Some(1)), (2, Some(2))]
        );
        assert!(read_power_query_parts(b"not a zip").is_empty());
    }

    #[test]
    fn saving_again_keeps_the_power_query_parts() {
        let dir = crate::project::new_work_dir().unwrap();
        let path = excel_like_file(&dir);
        let wb = Workbook::open_xlsx(&path).unwrap();
        let again = wb.xlsx_bytes().unwrap();
        // The same parts, byte for byte, under the names CellX gives them.
        assert_eq!(
            read_power_query_parts(&again),
            read_power_query_parts(&std::fs::read(&path).unwrap())
        );
        let ct = String::from_utf8(part(&again, "[Content_Types].xml").unwrap()).unwrap();
        assert!(ct.contains(r#"PartName="/xl/connections.xml""#));
        assert!(ct.contains("spreadsheetml.queryTable+xml"));
        assert!(ct.contains("customXmlProperties+xml"));
        let rels = String::from_utf8(part(&again, "xl/_rels/workbook.xml.rels").unwrap()).unwrap();
        assert!(rels.contains("relationships/customXml\""));
        assert!(rels.contains("relationships/connections\""));
        let table = String::from_utf8(part(&again, "xl/tables/table1.xml").unwrap()).unwrap();
        assert!(table.contains(r#"tableType="queryTable" connectionId="1""#));
        assert!(table.contains(r#"queryTableFieldId="2""#));
        // The queries are still read from the saved file, and a second round keeps them too.
        let mashup = crate::powerquery::read_mashup_from_xlsx(&again)
            .unwrap()
            .unwrap();
        assert_eq!(
            mashup
                .queries
                .iter()
                .map(|q| q.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Sales"]
        );
        let path2 = dir.join("again.xlsx");
        std::fs::write(&path2, &again).unwrap();
        let third = Workbook::open_xlsx(&path2).unwrap().xlsx_bytes().unwrap();
        assert_eq!(
            read_power_query_parts(&third),
            read_power_query_parts(&again)
        );
    }

    #[test]
    fn a_query_table_needs_the_same_columns_and_the_connections() {
        let qt = QueryTablePart {
            table: "Sales".into(),
            xml: QUERY_TABLE.as_bytes().to_vec(),
            connection_id: 1,
            columns: vec![
                QueryTableColumn {
                    id: 1,
                    name: "이름".into(),
                    unique_name: Some("1".into()),
                    field_id: Some(1),
                },
                QueryTableColumn {
                    id: 2,
                    name: "금액".into(),
                    unique_name: Some("2".into()),
                    field_id: Some(2),
                },
            ],
        };
        let mut pq = PowerQueryParts {
            mashups: Vec::new(),
            connections: Some(CONNECTIONS.as_bytes().to_vec()),
            query_tables: vec![qt],
        };
        assert!(pq
            .query_table_for("sales", &[(1, "이름"), (2, "금액")])
            .is_some());
        // A renamed or added column, or another table.
        assert!(pq
            .query_table_for("Sales", &[(1, "이름"), (2, "합계")])
            .is_none());
        assert!(pq
            .query_table_for("Sales", &[(1, "이름"), (2, "금액"), (3, "열1")])
            .is_none());
        assert!(pq
            .query_table_for("Other", &[(1, "이름"), (2, "금액")])
            .is_none());
        let qt = pq
            .query_table_for("Sales", &[(1, "이름"), (2, "금액")])
            .unwrap();
        assert_eq!(
            column_attrs(qt, 2),
            r#" uniqueName="2" queryTableFieldId="2""#
        );
        assert_eq!(column_attrs(qt, 3), "");
        pq.connections = None;
        assert!(pq
            .query_table_for("Sales", &[(1, "이름"), (2, "금액")])
            .is_none());
    }

    #[test]
    fn a_table_that_lost_its_query_table_is_saved_as_an_ordinary_table() {
        let dir = crate::project::new_work_dir().unwrap();
        let path = excel_like_file(&dir);
        let mut wb = Workbook::open_xlsx(&path).unwrap();
        // As if the table's columns had changed since the file was read.
        for q in &mut wb.power_query_parts.query_tables {
            q.columns[1].name = "예전 이름".into();
        }
        let again = wb.xlsx_bytes().unwrap();
        let pq = read_power_query_parts(&again);
        assert!(pq.query_tables.is_empty());
        assert_eq!(pq.mashups.len(), 1);
        assert!(pq.connections.is_some());
        let table = String::from_utf8(part(&again, "xl/tables/table1.xml").unwrap()).unwrap();
        assert!(!table.contains("queryTable"));
        assert!(part(&again, "xl/queryTables/queryTable1.xml").is_none());
    }
}
