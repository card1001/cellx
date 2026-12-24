use ironcalc_base::types::{Cell, Workbook};

use super::{escape::escape_xml, xml_constants::XML_DECLARATION};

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

pub(crate) fn get_shared_strings_xml(model: &Workbook, used: &[Option<usize>]) -> String {
    let mut shared_strings: Vec<String> = vec![];
    for (shared_string, _) in model
        .shared_strings
        .iter()
        .zip(used)
        .filter(|(_, u)| u.is_some())
    {
        shared_strings.push(format!("<si><t>{}</t></si>", escape_xml(shared_string)));
    }
    let count = shared_strings.len();
    let unique_count = shared_strings.len();
    format!("{}\n\
      <sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"{count}\" uniqueCount=\"{unique_count}\">\
        {}\
      </sst>", XML_DECLARATION, shared_strings.join(""))
}
