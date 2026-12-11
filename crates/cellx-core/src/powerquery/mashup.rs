//! Reading the Power Query package an xlsx keeps in `customXml/itemN.xml`.
//!
//! Layout per [MS-QDEFF] (Query Definition File Format) 2.1-2.5 as we know it:
//! the part holds `<DataMashup xmlns="http://schemas.microsoft.com/DataMashup">`
//! whose text is base64 of a binary stream:
//!
//! | field | size |
//! |---|---|
//! | Version (0) | u32 LE |
//! | Package parts length, package parts (an OPC/ZIP holding `Formulas/Section1.m`) | u32 LE + bytes |
//! | Permissions length, permissions XML | u32 LE + bytes |
//! | Metadata length, metadata (u32 version, u32 XML length, XML, u32 content length, content) | u32 LE + bytes |
//! | Permission bindings length, bindings | u32 LE + bytes |
//!
//! The layout comes from the specification as remembered; it has not been
//! checked against a file saved by Excel (none is in the compatibility corpus).

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};

use super::m::{parse_section, SharedQuery};

/// The Power Query content of one workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct Mashup {
    /// `customXml/itemN.xml` that held the package.
    pub part: String,
    /// The text of `Formulas/Section1.m`.
    pub section: String,
    pub queries: Vec<SharedQuery>,
    /// Load settings by query name, from the metadata XML.
    pub settings: HashMap<String, QuerySettings>,
}

/// Where Excel loads a query's result (metadata `Entry` elements).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuerySettings {
    /// `FillEnabled`: loaded to a worksheet table.
    pub load_to_sheet: bool,
    /// `FillTarget`: the worksheet table's name.
    pub target_table: Option<String>,
    /// `FillToDataModelEnabled`: loaded to the data model.
    pub load_to_data_model: bool,
}

/// What a `.cellx` project keeps of a mashup (`power_query.json`): the M
/// section text and load settings. The queries are parsed again on opening,
/// so the file holds only what Excel wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedMashup {
    #[serde(default)]
    pub part: String,
    pub section: String,
    #[serde(default)]
    pub settings: BTreeMap<String, QuerySettings>,
}

impl From<&Mashup> for SavedMashup {
    fn from(m: &Mashup) -> Self {
        SavedMashup {
            part: m.part.clone(),
            section: m.section.clone(),
            settings: m
                .settings
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }
}

impl SavedMashup {
    /// The mashup again, its queries parsed from the section text.
    pub fn into_mashup(self) -> Result<Mashup> {
        let queries = parse_section(&self.section)
            .map_err(|e| CellxError::Bridge(format!("Section1.m 구문 오류: {e}")))?;
        Ok(Mashup {
            part: self.part,
            section: self.section,
            queries,
            settings: self.settings.into_iter().collect(),
        })
    }
}

const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;

/// Finds and reads the Power Query package of an xlsx (or xlsm) archive.
/// Returns `Ok(None)` when the workbook has no queries.
pub fn read_mashup_from_xlsx(bytes: &[u8]) -> Result<Option<Mashup>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| CellxError::Bridge(format!("xlsx를 열 수 없습니다: {e}")))?;
    let mut names: Vec<String> = entry_names(&mut archive)
        .into_iter()
        .filter(|name| {
            let lower = name.to_ascii_lowercase();
            lower.starts_with("customxml/item")
                && lower.ends_with(".xml")
                && !lower.contains("props")
        })
        .collect();
    names.sort();
    for name in names {
        let mut raw = Vec::new();
        archive
            .by_name(&name)
            .and_then(|mut file| file.read_to_end(&mut raw).map_err(Into::into))
            .map_err(|e| CellxError::Bridge(format!("{name}을 읽을 수 없습니다: {e}")))?;
        let text = decode_xml_text(&raw);
        if !text.contains("DataMashup") {
            continue;
        }
        let Some(payload) = data_mashup_payload(&text)? else {
            continue;
        };
        let mut mashup = read_data_mashup(&payload)?;
        mashup.part = name;
        return Ok(Some(mashup));
    }
    Ok(None)
}

fn entry_names<R: std::io::Read + std::io::Seek>(archive: &mut zip::ZipArchive<R>) -> Vec<String> {
    (0..archive.len())
        .filter_map(|i| {
            archive
                .by_index(i)
                .ok()
                .and_then(|f| f.name().ok().map(|n| n.to_string()))
        })
        .collect()
}

/// XML parts are UTF-8 or (Excel's DataMashup part, as far as we know) UTF-16
/// with a byte-order mark.
pub(crate) fn decode_xml_text(raw: &[u8]) -> String {
    let (text, _, _) = match raw {
        [0xFF, 0xFE, ..] => encoding_rs::UTF_16LE.decode(raw),
        [0xFE, 0xFF, ..] => encoding_rs::UTF_16BE.decode(raw),
        _ => encoding_rs::UTF_8.decode(raw),
    };
    text.into_owned()
}

/// The base64-decoded content of the `DataMashup` element, if the XML has one.
fn data_mashup_payload(xml: &str) -> Result<Option<Vec<u8>>> {
    // roxmltree rejects a declaration naming utf-16 once the text is decoded; drop it.
    let body = match xml.trim_start_matches('\u{feff}').trim_start() {
        s if s.starts_with("<?xml") => s.find("?>").map_or(s, |end| &s[end + 2..]),
        s => s,
    };
    let doc = roxmltree::Document::parse(body)
        .map_err(|e| CellxError::Bridge(format!("DataMashup XML 오류: {e}")))?;
    let Some(node) = doc
        .descendants()
        .find(|n| n.tag_name().name() == "DataMashup")
    else {
        return Ok(None);
    };
    let text: String = node
        .text()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text.as_bytes())
        .map_err(|e| CellxError::Bridge(format!("DataMashup base64 오류: {e}")))?;
    Ok(Some(bytes))
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn u32(&mut self) -> Result<u32> {
        let bytes = self
            .data
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| truncated())?;
        self.pos += 4;
        Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
    }

    fn block(&mut self) -> Result<&'a [u8]> {
        let len = self.u32()? as usize;
        if len > MAX_PACKAGE_BYTES {
            return Err(CellxError::Bridge("DataMashup 블록이 너무 큽니다".into()));
        }
        let bytes = self
            .data
            .get(self.pos..self.pos + len)
            .ok_or_else(|| truncated())?;
        self.pos += len;
        Ok(bytes)
    }
}

fn truncated() -> CellxError {
    CellxError::Bridge("DataMashup 이진 데이터가 잘렸습니다".into())
}

/// Reads the binary stream inside `<DataMashup>`.
pub fn read_data_mashup(data: &[u8]) -> Result<Mashup> {
    let mut reader = Reader { data, pos: 0 };
    let version = reader.u32()?;
    if version != 0 {
        return Err(CellxError::Bridge(format!(
            "알 수 없는 DataMashup 버전: {version}"
        )));
    }
    let package = reader.block()?;
    // Permissions, then metadata. Metadata is optional for our purpose: a
    // stream cut after the package still yields the queries.
    let metadata = reader.block().and_then(|_| reader.block()).ok();

    let mut archive = zip::ZipArchive::new(Cursor::new(package))
        .map_err(|e| CellxError::Bridge(format!("Power Query 패키지를 열 수 없습니다: {e}")))?;
    let section_name = entry_names(&mut archive)
        .into_iter()
        .find(|name| {
            name.trim_start_matches('/')
                .eq_ignore_ascii_case("Formulas/Section1.m")
        })
        .ok_or_else(|| {
            CellxError::Bridge("Power Query 패키지에 Formulas/Section1.m이 없습니다".into())
        })?;
    let mut raw = Vec::new();
    archive
        .by_name(&section_name)
        .and_then(|mut file| file.read_to_end(&mut raw).map_err(Into::into))
        .map_err(|e| CellxError::Bridge(format!("Section1.m을 읽을 수 없습니다: {e}")))?;
    let section = decode_xml_text(&raw)
        .trim_start_matches('\u{feff}')
        .to_string();
    let queries = parse_section(&section)
        .map_err(|e| CellxError::Bridge(format!("Section1.m 구문 오류: {e}")))?;
    let settings = metadata
        .and_then(|m| read_metadata(m).ok())
        .unwrap_or_default();
    Ok(Mashup {
        part: String::new(),
        section,
        queries,
        settings,
    })
}

/// Load settings from the metadata block: u32 version, then the length and
/// bytes of `<LocalPackageMetadataFile>` XML, whose `Item`s with
/// `ItemType` `Formula` and `ItemPath` `Section1/Name` hold `Entry Type=… Value=…`
/// elements. Values carry a type prefix: `l1` (number 1), `sTable_1` (text).
fn read_metadata(block: &[u8]) -> Result<HashMap<String, QuerySettings>> {
    let mut reader = Reader {
        data: block,
        pos: 0,
    };
    let _version = reader.u32()?;
    let xml = decode_xml_text(reader.block()?);
    let body = match xml.trim_start_matches('\u{feff}').trim_start() {
        s if s.starts_with("<?xml") => s.find("?>").map_or(s, |end| &s[end + 2..]),
        s => s,
    };
    let doc = roxmltree::Document::parse(body)
        .map_err(|e| CellxError::Bridge(format!("메타데이터 XML 오류: {e}")))?;
    let mut settings = HashMap::new();
    for item in doc.descendants().filter(|n| n.tag_name().name() == "Item") {
        let child_text = |name: &str| {
            item.descendants()
                .find(|n| n.tag_name().name() == name)
                .and_then(|n| n.text())
                .map(str::trim)
        };
        if child_text("ItemType") != Some("Formula") {
            continue;
        }
        let Some(path) = child_text("ItemPath") else {
            continue;
        };
        let Some((_, encoded)) = path.split_once('/') else {
            continue;
        };
        let name = percent_decode(encoded);
        let mut entry = QuerySettings::default();
        for node in item
            .descendants()
            .filter(|n| n.tag_name().name() == "Entry")
        {
            let value = node.attribute("Value").unwrap_or("");
            match node.attribute("Type") {
                Some("FillEnabled") => entry.load_to_sheet = value == "l1",
                Some("FillToDataModelEnabled") => entry.load_to_data_model = value == "l1",
                Some("FillTarget") => {
                    entry.target_table = value.strip_prefix('s').map(str::to_string)
                }
                _ => {}
            }
        }
        settings.insert(name, entry);
    }
    Ok(settings)
}

/// Item paths escape spaces and other characters as `%20`.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let options = zip::write::SimpleFileOptions::default();
            for (name, data) in files {
                writer.start_file(*name, options).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        out.into_inner()
    }

    fn block(out: &mut Vec<u8>, data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }

    /// An xlsx-like archive whose `customXml/item1.xml` holds a DataMashup
    /// built the way MS-QDEFF describes, the XML in UTF-16 LE.
    pub(crate) fn xlsx_with_queries(section: &str, metadata_xml: Option<&str>) -> Vec<u8> {
        let package = zip_with(&[
            ("[Content_Types].xml", b"<Types/>"),
            ("Config/Package.xml", b"<Package/>"),
            ("Formulas/Section1.m", section.as_bytes()),
        ]);
        let mut stream = Vec::new();
        stream.extend_from_slice(&0u32.to_le_bytes());
        block(&mut stream, &package);
        block(&mut stream, b"<Permissions/>");
        let mut metadata = Vec::new();
        metadata.extend_from_slice(&0u32.to_le_bytes());
        block(
            &mut metadata,
            metadata_xml
                .unwrap_or("<LocalPackageMetadataFile/>")
                .as_bytes(),
        );
        block(&mut metadata, &zip_with(&[]));
        block(&mut stream, &metadata);
        block(&mut stream, &[]);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&stream);
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-16\"?><DataMashup xmlns=\"http://schemas.microsoft.com/DataMashup\">{encoded}</DataMashup>"
        );
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in xml.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        zip_with(&[
            ("[Content_Types].xml", b"<Types/>"),
            ("customXml/item1.xml", b"<b:Sources xmlns:b=\"x\"/>"),
            (
                "customXml/itemProps2.xml",
                b"<ds:datastoreItem xmlns:ds=\"y\"/>",
            ),
            ("customXml/item2.xml", &utf16),
        ])
    }

    #[test]
    fn reads_queries_and_load_settings() {
        let section = "section Section1;\r\nshared Sales = let Source = Excel.CurrentWorkbook(){[Name=\"Sales\"]}[Content] in Source;\r\nshared #\"Top Rows\" = 1;";
        let metadata = r#"<?xml version="1.0" encoding="utf-8"?><LocalPackageMetadataFile xmlns:xsd="x"><Items>
<Item><ItemLocation><ItemType>AllFormulas</ItemType><ItemPath /></ItemLocation></Item>
<Item><ItemLocation><ItemType>Formula</ItemType><ItemPath>Section1/Sales</ItemPath></ItemLocation><StableEntries><Entry Type="FillEnabled" Value="l1" /><Entry Type="FillTarget" Value="sSales_2" /><Entry Type="FillToDataModelEnabled" Value="l0" /></StableEntries></Item>
<Item><ItemLocation><ItemType>Formula</ItemType><ItemPath>Section1/Top%20Rows</ItemPath></ItemLocation><StableEntries><Entry Type="FillEnabled" Value="l0" /><Entry Type="FillToDataModelEnabled" Value="l1" /></StableEntries></Item>
</Items></LocalPackageMetadataFile>"#;
        let xlsx = xlsx_with_queries(section, Some(metadata));
        let mashup = read_mashup_from_xlsx(&xlsx).unwrap().expect("queries");
        assert_eq!(mashup.part, "customXml/item2.xml");
        assert_eq!(
            mashup
                .queries
                .iter()
                .map(|q| q.name.as_str())
                .collect::<Vec<_>>(),
            ["Sales", "Top Rows"]
        );
        assert_eq!(
            mashup.settings["Sales"],
            QuerySettings {
                load_to_sheet: true,
                target_table: Some("Sales_2".into()),
                load_to_data_model: false
            }
        );
        assert_eq!(
            mashup.settings["Top Rows"],
            QuerySettings {
                load_to_sheet: false,
                target_table: None,
                load_to_data_model: true
            }
        );
    }

    #[test]
    fn workbook_without_queries_and_broken_streams() {
        let plain = zip_with(&[("xl/workbook.xml", b"<workbook/>")]);
        assert_eq!(read_mashup_from_xlsx(&plain).unwrap(), None);
        assert!(read_data_mashup(&[0, 0, 0]).is_err());
        assert!(read_data_mashup(&[1, 0, 0, 0, 0, 0, 0, 0]).is_err());
        let mut stream = 0u32.to_le_bytes().to_vec();
        block(
            &mut stream,
            &zip_with(&[("Formulas/Section1.m", b"section Section1; shared A = 1;")]),
        );
        // No permissions or metadata: still reads the queries.
        let mashup = read_data_mashup(&stream).unwrap();
        assert_eq!(mashup.queries.len(), 1);
        assert!(mashup.settings.is_empty());
        assert_eq!(percent_decode("A%20B%EA%B0%80"), "A B가");
    }
}
