use crate::export::font_xml::dxf_font_xml;
use crate::export::styles_util::{
    get_alignment, get_border_xml, get_dxf_fill_xml, get_protection_xml,
};
use ironcalc_base::types::{Dxf, NumFmt, Styles};

use super::escape::escape_xml;

fn get_dxf_num_fmt_xml(num_fmt: &NumFmt) -> String {
    let code = escape_xml(&num_fmt.format_code);
    format!(
        "<numFmt numFmtId=\"{}\" formatCode=\"{code}\"/>",
        num_fmt.num_fmt_id
    )
}

pub(crate) fn get_dxf_xml(dxf: &Dxf) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(font) = &dxf.font {
        let inner = dxf_font_xml(font);
        if !inner.is_empty() {
            parts.push(format!("<font>{inner}</font>"));
        }
    }
    // CellX: the order of CT_Dxf (the number format came after the border).
    if let Some(num_fmt) = &dxf.num_fmt {
        parts.push(get_dxf_num_fmt_xml(num_fmt));
    }
    if let Some(fill) = &dxf.fill {
        parts.push(get_dxf_fill_xml(fill));
    }
    if let Some(alignment) = &dxf.alignment {
        parts.push(get_alignment(alignment));
    }
    if let Some(border) = &dxf.border {
        parts.push(get_border_xml(border));
    }
    if let Some(protection) = &dxf.protection {
        parts.push(get_protection_xml(protection));
    }
    format!("<dxf>{}</dxf>", parts.join(""))
}

pub(crate) fn get_dxfs_xml(styles: &Styles) -> String {
    let dxfs = &styles.dxfs;
    let count = dxfs.len();
    if count == 0 {
        return "<dxfs count=\"0\"/>".to_string();
    }
    let inner: String = dxfs.iter().map(get_dxf_xml).collect();
    format!("<dxfs count=\"{count}\">{inner}</dxfs>")
}
