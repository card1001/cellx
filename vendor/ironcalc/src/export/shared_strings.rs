use ironcalc_base::types::{Cell, TextRun, Workbook};

use super::{escape::escape_xml, font_xml::run_font_xml, xml_constants::XML_DECLARATION};

/// CellX: the new index of each shared string, `None` for those no cell uses.
/// The model keeps every string it has ever held, so writing them all would put
/// the text of deleted cells and sheets into the file.
pub(crate) fn used_strings(model: &Workbook) -> Vec<Option<usize>> {
    let mut used = vec![false; model.shared_strings.len()];
    for worksheet in &model.worksheets {
        for (_, _, cell) in worksheet.sheet_data.cells() {
            if let Cell::SharedString { si, .. } = *cell {
                if let Some(u) = used.get_mut(si as usize) {
                    *u = true;
                }
            }
        }
    }
    let mut next = 0;
    used.into_iter()
        .map(|u| {
            u.then(|| {
                next += 1;
                next - 1
            })
        })
        .collect()
}

/// CellX: a `<t>`. Spaces at its ends are only kept with `xml:space`.
fn text_xml(text: &str) -> String {
    let space = if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) {
        " xml:space=\"preserve\""
    } else {
        ""
    };
    format!("<t{space}>{}</t>", escape_xml(text))
}

fn run_xml(run: &TextRun) -> String {
    let properties = run.font.as_ref().map(run_font_xml).unwrap_or_default();
    format!("<r>{properties}{}</r>", text_xml(&run.text))
}

pub(crate) fn get_shared_strings_xml(model: &Workbook, used: &[Option<usize>]) -> String {
    let mut shared_strings: Vec<String> = vec![];
    for (index, (shared_string, _)) in model
        .shared_strings
        .iter()
        .zip(used)
        .enumerate()
        .filter(|(_, (_, u))| u.is_some())
    {
        // CellX: a string whose parts have their own fonts.
        let runs = model.rich_strings.get(&(index as i32));
        shared_strings.push(match runs {
            Some(runs) => {
                let runs: String = runs.iter().map(run_xml).collect();
                format!("<si>{runs}</si>")
            }
            None => format!("<si>{}</si>", text_xml(shared_string)),
        });
    }
    let count = shared_strings.len();
    let unique_count = shared_strings.len();
    format!("{}\n\
      <sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"{count}\" uniqueCount=\"{unique_count}\">\
        {}\
      </sst>", XML_DECLARATION, shared_strings.join(""))
}
