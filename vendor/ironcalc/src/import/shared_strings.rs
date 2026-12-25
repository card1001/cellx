use std::collections::HashMap;
use std::io::{BufReader, Read};

use ironcalc_base::types::{DxfFont, TextRun, Theme};

use super::font_props::font_props;
use super::xml::XmlNode;

use crate::error::XlsxError;

/// The workbook's shared strings while its sheets are read: the list, and an
/// index from each string to its first position in it. Inline-string and
/// formula-string (`t="str"`) cells look their text up here; a linear search
/// of the list per cell made such workbooks quadratic to load.
pub(crate) struct SharedStringTable {
    strings: Vec<String>,
    index: HashMap<String, i32>,
    /// CellX: the strings whose parts have their own fonts.
    rich: HashMap<i32, Vec<TextRun>>,
}

impl SharedStringTable {
    #[cfg(test)]
    pub(crate) fn new(strings: Vec<String>) -> SharedStringTable {
        SharedStringTable::with_rich(strings, HashMap::new())
    }

    pub(crate) fn with_rich(
        strings: Vec<String>,
        rich: HashMap<i32, Vec<TextRun>>,
    ) -> SharedStringTable {
        let mut index = HashMap::with_capacity(strings.len());
        for (i, s) in strings.iter().enumerate() {
            if rich.contains_key(&(i as i32)) {
                continue;
            }
            // The first occurrence wins, as a search of the list would find it.
            index.entry(s.clone()).or_insert(i as i32);
        }
        SharedStringTable {
            strings,
            index,
            rich,
        }
    }

    /// CellX: adds a string with its runs (a rich inline string).
    pub(crate) fn push_rich(&mut self, runs: Vec<TextRun>) -> i32 {
        let i = self.strings.len() as i32;
        self.strings.push(runs.iter().map(|r| r.text.as_str()).collect());
        self.rich.insert(i, runs);
        i
    }

    pub(crate) fn take_rich(&mut self) -> HashMap<i32, Vec<TextRun>> {
        std::mem::take(&mut self.rich)
    }

    /// The position of `s` in the list, appending it if it is not there yet.
    pub(crate) fn index_of(&mut self, s: &str) -> i32 {
        if let Some(i) = self.index.get(s) {
            return *i;
        }
        let i = self.strings.len() as i32;
        self.strings.push(s.to_string());
        self.index.insert(s.to_string(), i);
        i
    }

    pub(crate) fn into_strings(self) -> Vec<String> {
        self.strings
    }
}

type Strings = (Vec<String>, HashMap<i32, Vec<TextRun>>);

/// Reads the list of shared strings in an Excel workbook, and the runs of
/// those whose parts have their own fonts. See Section 18.4
pub(crate) fn read_shared_strings<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
) -> Result<Strings, XlsxError> {
    match archive.by_name("xl/sharedStrings.xml") {
        Ok(file) => read_shared_strings_from_xml(XmlNode::parse(BufReader::new(file))?),
        Err(_e) => Ok(Strings::default()),
    }
}

#[cfg(test)]
fn read_shared_strings_from_string(text: &str) -> Result<Strings, XlsxError> {
    read_shared_strings_from_xml(XmlNode::parse(text.as_bytes())?)
}

fn read_shared_strings_from_xml(doc: XmlNode) -> Result<Strings, XlsxError> {
    let mut shared_strings = Vec::new();
    let mut rich = HashMap::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("si")) {
        // CellX: the `<t>` of a phonetic run (`<rPh>`) is not part of the text.
        let mut runs = Vec::new();
        for child in node.children() {
            match child.tag_name() {
                "t" => runs.push(TextRun {
                    text: decode_xlsx_escapes(child.text().unwrap_or("")),
                    font: None,
                }),
                "r" => runs.push(read_run(child)?),
                _ => {}
            }
        }
        if is_rich(&runs) {
            rich.insert(shared_strings.len() as i32, runs.clone());
        }
        shared_strings.push(runs.into_iter().map(|r| r.text).collect());
    }
    Ok((shared_strings, rich))
}

/// CellX: an `<r>` element: its text and its font.
pub(crate) fn read_run(node: &XmlNode) -> Result<TextRun, XlsxError> {
    let text = node
        .children()
        .filter(|n| n.has_tag_name("t"))
        .map(|n| decode_xlsx_escapes(n.text().unwrap_or("")))
        .collect();
    let font = match node.children().find(|n| n.has_tag_name("rPr")) {
        None => None,
        Some(properties) => {
            let p = font_props(properties, &Theme::default(), None)?;
            Some(DxfFont {
                strike: p.strike,
                u: p.u.map(|u| u.is_some()),
                u_kind: p.u.flatten().unwrap_or_default(),
                b: p.b,
                i: p.i,
                sz: p.sz,
                color: p.color,
                vert_align: p.vert_align,
                name: p.name,
                family: p.family,
                charset: p.charset,
                scheme: p.scheme,
                effects: p.effects,
            })
        }
    };
    Ok(TextRun { text, font })
}

pub(crate) fn is_rich(runs: &[TextRun]) -> bool {
    runs.iter().any(|r| r.font.is_some() && !r.text.is_empty())
}

/// Decodes Excel's `_xXXXX_` escape sequences for characters that are invalid in XML 1.0.
/// For example, `_x0001_` → U+0001 (SOH).
pub(crate) fn decode_xlsx_escapes(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_string();
    }

    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut result = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        // Look for _xHHHH_ pattern (7 bytes: '_', 'x', 4 hex digits, '_')
        if i + 6 < len && bytes[i] == b'_' && bytes[i + 1] == b'x' && bytes[i + 6] == b'_' {
            let hex = &s[i + 2..i + 6];

            if hex.chars().all(|c| c.is_ascii_hexdigit()) {
                if let Ok(code) = u32::from_str_radix(hex, 16) {
                    if let Some(c) = char::from_u32(code) {
                        result.push(c);
                        i += 7;
                        continue;
                    }
                }
            }
        }

        if let Some(c) = s[i..].chars().next() {
            result.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }

    result
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn test_shared_strings() {
        let xml_string = r#"
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="3" uniqueCount="3">
    <si>
        <t>A string</t>
    </si>
    <si>
        <t>A second String</t>
    </si>
    <si>
        <r>
            <t>Hello</t>
        </r>
            <r>
            <rPr>
                <b/>
                <sz val="11"/>
                <color rgb="FFFF0000"/>
                <rFont val="Inter"/>
                <family val="2"/>
                <scheme val="minor"/>
            </rPr>
            <t xml:space="preserve"> World</t>
        </r>
    </si>
</sst>"#;
        let (shared_strings, rich) = read_shared_strings_from_string(xml_string.trim()).unwrap();
        // CellX: the last string has runs, and no other.
        assert_eq!(rich.len(), 1);
        assert_eq!(rich[&2][0], TextRun { text: "Hello".into(), font: None });
        assert_eq!(rich[&2][1].text, " World");
        assert_eq!(rich[&2][1].font.as_ref().unwrap().b, Some(true));
        assert_eq!(
            shared_strings,
            [
                "A string".to_string(),
                "A second String".to_string(),
                "Hello World".to_string()
            ]
        );
    }

    #[test]
    fn test_decode_xlsx_escapes_control_chars() {
        assert_eq!(decode_xlsx_escapes("_x0001_"), "\x01");
        assert_eq!(decode_xlsx_escapes("_x001F_"), "\x1F");
        assert_eq!(decode_xlsx_escapes("_x000B_"), "\x0B");
        assert_eq!(decode_xlsx_escapes("hello_x0001_world"), "hello\x01world");
    }

    #[test]
    fn test_decode_xlsx_escapes_literal_underscore() {
        // _x005F_ decodes to underscore; the rest is literal
        assert_eq!(decode_xlsx_escapes("_x005F_x0001_"), "_x0001_");
        assert_eq!(decode_xlsx_escapes("_x005F_x005F_"), "_x005F_");
    }

    #[test]
    fn test_decode_xlsx_escapes_non_patterns() {
        // Strings that look similar but are not valid _xHHHH_ patterns
        assert_eq!(decode_xlsx_escapes("_xGGGG_"), "_xGGGG_"); // non-hex digits
        assert_eq!(decode_xlsx_escapes("_x001"), "_x001"); // too short
        assert_eq!(decode_xlsx_escapes("_x00001_"), "_x00001_"); // 5 hex digits
        assert_eq!(decode_xlsx_escapes("plain text"), "plain text");
        assert_eq!(decode_xlsx_escapes("_hello"), "_hello");
    }

    #[test]
    fn test_decode_xlsx_escapes_nul() {
        assert_eq!(decode_xlsx_escapes("_x0000_"), "\x00");
    }
}

#[cfg(test)]
mod table_tests {
    use super::SharedStringTable;

    #[test]
    fn finds_the_first_occurrence_and_appends_new_strings() {
        let mut table =
            SharedStringTable::new(vec!["a".to_string(), "b".to_string(), "a".to_string()]);
        assert_eq!(table.index_of("a"), 0);
        assert_eq!(table.index_of("b"), 1);
        assert_eq!(table.index_of("c"), 3);
        assert_eq!(table.index_of("c"), 3);
        assert_eq!(table.into_strings(), ["a", "b", "a", "c"]);
    }
}

#[cfg(test)]
mod rich_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn plain_text_is_never_found_in_a_rich_string() {
        let xml = concat!(
            "<sst><si><r><rPr><b/></rPr><t>a</t></r></si><si><t>a</t></si>",
            // Phonetic guides are not text; a run without a font is plain.
            "<si><t>東京</t><rPh sb=\"0\" eb=\"2\"><t>トウキョウ</t></rPh></si>",
            "<si><r><t>x</t></r><r><t>y</t></r></si></sst>",
        );
        let (strings, rich) = read_shared_strings_from_string(xml).unwrap();
        assert_eq!(strings, ["a", "a", "東京", "xy"]);
        assert_eq!(rich.keys().copied().collect::<Vec<i32>>(), [0]);
        let mut table = SharedStringTable::with_rich(strings, rich);
        assert_eq!(table.index_of("a"), 1);
        let runs = table.take_rich().remove(&0).unwrap();
        assert_eq!(table.push_rich(runs), 4);
        assert_eq!(table.index_of("a"), 1);
    }
}
