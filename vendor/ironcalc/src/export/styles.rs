use ironcalc_base::types::{Protection, Styles, Workbook};

use crate::export::{
    dxfs_styles::get_dxfs_xml,
    font_xml::font_xml,
    styles_util::{get_alignment, get_border_xml, get_fill_xml, get_protection_xml},
};

use super::{escape::escape_xml, xml_constants::XML_DECLARATION};

fn get_fonts_xml(styles: &Styles) -> String {
    let fonts = &styles.fonts;
    let mut fonts_str: Vec<String> = vec![];
    for font in fonts {
        fonts_str.push(format!("<font>{}</font>", font_xml(font)));
    }
    let font_count = fonts.len();
    format!(
        "<fonts count=\"{font_count}\">{}</fonts>",
        fonts_str.join("")
    )
}

fn get_fills_xml(styles: &Styles) -> String {
    let fills = &styles.fills;
    // The first two fills must be the default fills
    let mut fills_str = vec![
        "<fill><patternFill patternType=\"none\"/></fill>".to_string(),
        "<fill><patternFill patternType=\"gray125\"/></fill>".to_string(),
    ];
    let mut fill_count = 0;
    for fill in fills {
        if fill_count < 2 {
            fill_count += 1;
            continue;
        } else {
            fills_str.push(get_fill_xml(fill));
        }
        fill_count += 1;
    }
    let fill_count = fills.len();
    format!(
        "<fills count=\"{fill_count}\">{}</fills>",
        fills_str.join("")
    )
}

fn get_borders_xml(styles: &Styles) -> String {
    let borders = &styles.borders;
    let mut borders_str: Vec<String> = vec![];
    let border_count = borders.len();
    for border in borders {
        borders_str.push(get_border_xml(border));
    }
    format!(
        "<borders count=\"{border_count}\">{}</borders>",
        borders_str.join("")
    )
}

// <numFmts count="1">
//   <numFmt numFmtId="164" formatCode="##,#00;[Blue]\-\-#,##0"/>
// </numFmts>
fn get_cell_number_formats_xml(styles: &Styles) -> String {
    let num_fmts = &styles.num_fmts;
    let mut num_fmts_str: Vec<String> = vec![];
    let num_fmt_count = num_fmts.len();
    for num_fmt in num_fmts {
        let num_fmt_id = num_fmt.num_fmt_id;
        let format_code = &num_fmt.format_code;
        let format_code = escape_xml(format_code);
        num_fmts_str.push(format!(
            "<numFmt numFmtId=\"{num_fmt_id}\" formatCode=\"{format_code}\"/>"
        ));
    }
    if num_fmt_count == 0 {
        return "".to_string();
    }
    format!(
        "<numFmts count=\"{num_fmt_count}\">{}</numFmts>",
        num_fmts_str.join("")
    )
}

// CellX: the `cellStyleXfs` records that a cell style still names (plus
// Normal). Deleted or undone styles leave orphans that are not written.
fn kept_style_xfs(styles: &Styles) -> Vec<usize> {
    (0..styles.cell_style_xfs.len())
        .filter(|&i| i == 0 || styles.cell_styles.iter().any(|s| s.xf_id == i as i32))
        .collect()
}

fn written_xf_id(kept: &[usize], xf_id: i32) -> usize {
    kept.binary_search(&(xf_id.max(0) as usize)).unwrap_or(0)
}

fn get_cell_style_xfs_xml(styles: &Styles) -> String {
    let kept = kept_style_xfs(styles);
    let mut cell_style_str: Vec<String> = vec![];
    for &index in &kept {
        let cell_style_xf = &styles.cell_style_xfs[index];
        let border_id = cell_style_xf.border_id;
        let fill_id = cell_style_xf.fill_id;
        let font_id = cell_style_xf.font_id;
        let num_fmt_id = cell_style_xf.num_fmt_id;
        let apply_alignment_str = if !cell_style_xf.apply_alignment {
            r#" applyAlignment="0""#
        } else {
            ""
        };
        let apply_font_str = if !cell_style_xf.apply_font {
            r#" applyFont="0""#
        } else {
            ""
        };
        let apply_fill_str = if !cell_style_xf.apply_fill {
            r#" applyFill="0""#
        } else {
            ""
        };
        let apply_number_format_str = if !cell_style_xf.apply_number_format {
            r#" applyNumberFormat="0""#
        } else {
            ""
        };
        let apply_border_str = if !cell_style_xf.apply_border {
            r#" applyBorder="0""#
        } else {
            ""
        };
        let apply_protection_str = if !cell_style_xf.apply_protection {
            r#" applyProtection="0""#
        } else {
            ""
        };
        let properties = format!(
            "borderId=\"{border_id}\" \
              fillId=\"{fill_id}\" \
              fontId=\"{font_id}\" \
              numFmtId=\"{num_fmt_id}\"\
              {apply_alignment_str}\
              {apply_font_str}\
              {apply_fill_str}\
              {apply_number_format_str}\
              {apply_border_str}\
              {apply_protection_str}"
        );
        let mut children = String::new();
        if index > 0 {
            if let Some(alignment) = styles.named_alignment(index as i32) {
                children.push_str(&get_alignment(&alignment));
            }
            if let Some(protection) = styles.named_protection(index as i32) {
                children.push_str(&get_protection_xml(&protection));
            }
        }
        if children.is_empty() {
            cell_style_str.push(format!("<xf {properties}/>"));
        } else {
            cell_style_str.push(format!("<xf {properties}>{children}</xf>"));
        }
    }
    let style_count = cell_style_str.len();
    format!(
        "<cellStyleXfs count=\"{style_count}\">{}</cellStyleXfs>",
        cell_style_str.join("")
    )
}

/// CellX: marks an `<xf>` as a checkbox through the feature property bag part.
const CHECKBOX_XF_EXT: &str = concat!(
    r#"<extLst><ext uri="{C7286773-470A-42A8-94C5-96B5CB345126}" "#,
    r#"xmlns:xfpb="http://schemas.microsoft.com/office/spreadsheetml/2022/featurepropertybag">"#,
    r#"<xfpb:xfComplement i="0"/></ext></extLst>"#,
);

/// CellX: the part that `xfComplement i="0"` points into: one checkbox control.
pub(crate) const CHECKBOX_PROPERTY_BAG: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<FeaturePropertyBags xmlns="http://schemas.microsoft.com/office/spreadsheetml/2022/featurepropertybag">"#,
    r#"<bag type="Checkbox"/>"#,
    r#"<bag type="XFControls"><bagId k="CellControl">0</bagId></bag>"#,
    r#"<bag type="XFComplement"><bagId k="XFControls">1</bagId></bag>"#,
    r#"<bag type="XFComplements" extRef="XFComplementsMapperExtRef">"#,
    r#"<a k="MappedFeaturePropertyBags"><bagId>2</bagId></a></bag>"#,
    r#"</FeaturePropertyBags>"#,
);

fn get_cell_xfs_xml(styles: &Styles) -> String {
    let cell_xfs = &styles.cell_xfs;
    let mut cell_xfs_str: Vec<String> = vec![];
    let kept = kept_style_xfs(styles);
    for cell_xf in cell_xfs {
        let xf_id = written_xf_id(&kept, cell_xf.xf_id);
        let border_id = cell_xf.border_id;
        let fill_id = cell_xf.fill_id;
        let font_id = cell_xf.font_id;
        let num_fmt_id = cell_xf.num_fmt_id;
        let quote_prefix_str = if cell_xf.quote_prefix {
            r#" quotePrefix="1""#
        } else {
            ""
        };
        let apply_alignment_str = if cell_xf.apply_alignment {
            r#" applyAlignment="1""#
        } else {
            ""
        };
        let apply_font_str = if cell_xf.apply_font {
            r#" applyFont="1""#
        } else {
            ""
        };
        let apply_fill_str = if cell_xf.apply_fill {
            r#" applyFill="1""#
        } else {
            ""
        };
        let apply_number_format_str = if cell_xf.apply_number_format {
            r#" applyNumberFormat="1""#
        } else {
            ""
        };
        let apply_border_str = if cell_xf.apply_border {
            r#" applyBorder="1""#
        } else {
            ""
        };
        // CellX: Excel ignores the element without the flag in some versions.
        let own_protection = cell_xf.protection.filter(|p| *p != Protection::default());
        let apply_protection_str = if cell_xf.apply_protection || own_protection.is_some() {
            r#" applyProtection="1""#
        } else {
            ""
        };
        let pivot_button_str = if cell_xf.pivot_button {
            r#" pivotButton="1""#
        } else {
            ""
        };
        let properties = format!(
            "xfId=\"{xf_id}\" \
                borderId=\"{border_id}\" \
                fillId=\"{fill_id}\" \
                fontId=\"{font_id}\" \
                numFmtId=\"{num_fmt_id}\"\
                {quote_prefix_str}\
                {pivot_button_str}\
                {apply_alignment_str}\
                {apply_font_str}\
                {apply_fill_str}\
                {apply_number_format_str}\
                {apply_border_str}\
                {apply_protection_str}"
        );
        let mut children = cell_xf.alignment.as_ref().map(get_alignment).unwrap_or_default();
        if let Some(protection) = &cell_xf.protection {
            children.push_str(&get_protection_xml(protection));
        }
        if cell_xf.checkbox {
            children.push_str(CHECKBOX_XF_EXT);
        }
        if children.is_empty() {
            cell_xfs_str.push(format!("<xf {properties}/>"));
        } else {
            cell_xfs_str.push(format!("<xf {properties}>{children}</xf>"));
        }
    }
    let style_count = cell_xfs.len();
    format!(
        "<cellXfs count=\"{style_count}\">{}</cellXfs>",
        cell_xfs_str.join("")
    )
}

// <cellStyle xfId="0" name="Normal" builtinId="0"/>
fn get_cell_styles_xml(styles: &Styles) -> String {
    let cell_styles = &styles.cell_styles;
    let mut cell_styles_str: Vec<String> = vec![];
    let kept = kept_style_xfs(styles);
    for cell_style in cell_styles {
        let xf_id = written_xf_id(&kept, cell_style.xf_id);
        let name = &cell_style.name;
        let name = escape_xml(name);
        let builtin_id = match cell_style.builtin_id {
            id if id < 0 => String::new(),
            id => format!(" builtinId=\"{id}\""),
        };
        cell_styles_str.push(format!(
            "<cellStyle xfId=\"{xf_id}\" name=\"{name}\"{builtin_id}/>"
        ));
    }
    let style_count = cell_styles.len();
    format!(
        "<cellStyles count=\"{style_count}\">{}</cellStyles>",
        cell_styles_str.join("")
    )
}

pub(crate) fn get_styles_xml(model: &Workbook) -> String {
    let styles = &model.styles;
    let fonts = get_fonts_xml(styles);
    let fills = get_fills_xml(styles);
    let borders = get_borders_xml(styles);
    let number_formats = get_cell_number_formats_xml(styles);
    let cell_style_xfs = get_cell_style_xfs_xml(styles);
    let cell_xfs = get_cell_xfs_xml(styles);
    let cell_styles = get_cell_styles_xml(styles);
    let dxfs = get_dxfs_xml(styles);

    format!(
        "{XML_DECLARATION}
<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
{number_formats}\
{fonts}\
{fills}\
{borders}\
{cell_style_xfs}\
{cell_xfs}\
{cell_styles}\
{dxfs}\
</styleSheet>"
    )
}
