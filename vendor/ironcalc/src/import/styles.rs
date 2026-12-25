use std::{collections::HashMap, io::Read};

use ironcalc_base::types::{
    Alignment, Border, BorderItem, BorderStyle, CellStyleXfs, CellStyles, CellXfs, Color, Dxf,
    DxfFont, Fill, FillPattern, Font, FontScheme, GradientFill, HorizontalAlignment, NumFmt,
    Protection, Styles, Theme, VerticalAlignment,
};
use std::io::BufReader;

use super::xml::XmlNode;

use crate::error::XlsxError;

use super::font_props::font_props;
use super::util::{get_attribute, get_bool, get_bool_false, get_color_indexed, get_number};

/// Reads the workbook's `<colors><indexedColors>` palette override (OOXML §18.8.27) from the
/// styleSheet root as `#RRGGBB` strings positioned by index. Returns `None` when the file
/// supplies no override (the common case), so callers keep the legacy default indexed palette.
/// A malformed entry becomes an empty string, which the colour resolver treats as "fall back".
fn parse_indexed_colors(style_sheet: &XmlNode) -> Option<Vec<String>> {
    let colors = style_sheet.children().find(|n| n.has_tag_name("colors"))?;
    let indexed = colors
        .children()
        .find(|n| n.has_tag_name("indexedColors"))?;
    let palette: Vec<String> = indexed
        .children()
        .filter(|n| n.has_tag_name("rgbColor"))
        .map(|n| match n.attribute("rgb") {
            // ARGB (drop the alpha byte) or bare RGB; `is_ascii` guards the byte slice.
            Some(raw) if raw.len() == 8 && raw.is_ascii() => {
                format!("#{}", raw[2..].to_ascii_uppercase())
            }
            Some(raw) if raw.len() == 6 && raw.is_ascii() => {
                format!("#{}", raw.to_ascii_uppercase())
            }
            _ => String::new(),
        })
        .collect();
    if palette.is_empty() {
        None
    } else {
        Some(palette)
    }
}

fn get_border(
    node: &XmlNode,
    name: &str,
    theme: &Theme,
    indexed: Option<&[String]>,
) -> Result<Option<BorderItem>, XlsxError> {
    let style;
    let color;
    let border_nodes = node
        .children()
        .filter(|n| n.has_tag_name(name))
        .collect::<Vec<&XmlNode>>();
    if border_nodes.len() == 1 {
        let border = border_nodes[0];
        // CellX: every style of ST_BorderStyle by its real name (they were
        // looked up in lower case, and five of them and `none` became thin).
        style = match border.attribute("style") {
            None | Some("none") => return Ok(None),
            Some(name) => BorderStyle::parse(name).unwrap_or(BorderStyle::Thin),
        };

        let color_node = border
            .children()
            .filter(|n| n.has_tag_name("color"))
            .collect::<Vec<&XmlNode>>();
        if color_node.len() == 1 {
            color = get_color_indexed(color_node[0], theme, indexed)?;
        } else {
            color = Color::None;
        }
    } else {
        return Ok(None);
    }
    Ok(Some(BorderItem { style, color }))
}

/// CellX: a side of a border; Strict files may say start and end for left and
/// right.
fn get_side(
    node: &XmlNode,
    name: &str,
    strict_name: &str,
    theme: &Theme,
    indexed: Option<&[String]>,
) -> Result<Option<BorderItem>, XlsxError> {
    match get_border(node, name, theme, indexed)? {
        None => get_border(node, strict_name, theme, indexed),
        side => Ok(side),
    }
}

/// CellX: a `<fill>` with its pattern or gradient. `None` when it says nothing.
/// In a dxf, a pattern fill without a type or with `solid` shows its bgColor.
fn parse_fill(
    node: &XmlNode,
    dxf: bool,
    theme: &Theme,
    indexed: Option<&[String]>,
) -> Result<Option<Fill>, XlsxError> {
    if let Some(gradient) = node.children().find(|n| n.has_tag_name("gradientFill")) {
        let num = |key: &str| {
            gradient
                .attribute(key)
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
        };
        let mut stops = Vec::new();
        for stop in gradient.children().filter(|n| n.has_tag_name("stop")) {
            let Some(color) = stop.children().find(|n| n.has_tag_name("color")) else {
                continue;
            };
            let at = stop
                .attribute("position")
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            stops.push((at, get_color_indexed(color, theme, indexed)?));
        }
        return Ok(Some(Fill {
            gradient: Some(Box::new(GradientFill {
                path: gradient.attribute("type") == Some("path"),
                degree: num("degree"),
                left: num("left"),
                right: num("right"),
                top: num("top"),
                bottom: num("bottom"),
                stops,
            })),
            ..Default::default()
        }));
    }
    let Some(fill) = node.children().find(|n| n.has_tag_name("patternFill")) else {
        return Ok(None);
    };
    let color_of = |name: &str| match fill.children().find(|n| n.has_tag_name(name)) {
        // 64 and 65 are the automatic colors.
        Some(n) if matches!(n.attribute("indexed"), Some("64") | Some("65")) => Ok(Color::None),
        Some(n) => get_color_indexed(n, theme, indexed),
        None => Ok(Color::None),
    };
    let (fg_color, bg_color) = (color_of("fgColor")?, color_of("bgColor")?);
    let pattern_type = fill.attribute("patternType");
    if let Some(pattern) = pattern_type.and_then(FillPattern::parse) {
        return Ok(Some(Fill {
            color: fg_color,
            pattern,
            bg_color,
            gradient: None,
        }));
    }
    match pattern_type {
        Some("none") if dxf => {
            return Ok(Some(Fill {
                pattern: FillPattern::None,
                ..Default::default()
            }))
        }
        // A cell fill without a type has no color, whatever colors it lists.
        Some("none") | None if !dxf => return Ok(Some(Fill::default())),
        _ => {}
    }
    // Prefer fgColor (solid fill convention); fall back to bgColor
    Ok(Some(if fg_color.is_some() {
        Fill {
            color: fg_color,
            // Excel's filter by color writes both into its dxf.
            bg_color: if dxf { bg_color } else { Color::None },
            ..Default::default()
        }
    } else {
        Fill::solid(bg_color)
    }))
}

/// CellX: the `protection` element of an xf or a dxf.
fn parse_protection(node: &XmlNode) -> Option<Protection> {
    let p = node.children().find(|n| n.has_tag_name("protection"))?;
    Some(Protection {
        locked: get_bool(p, "locked"),
        hidden: get_bool_false(p, "hidden"),
    })
}

fn parse_alignment(alignment_node: &XmlNode) -> Alignment {
    let wrap_text = get_bool_false(alignment_node, "wrapText");

    let horizontal = match alignment_node.attribute("horizontal") {
        Some("center") => HorizontalAlignment::Center,
        Some("centerContinuous") => HorizontalAlignment::CenterContinuous,
        Some("distributed") => HorizontalAlignment::Distributed,
        Some("fill") => HorizontalAlignment::Fill,
        Some("general") => HorizontalAlignment::General,
        Some("justify") => HorizontalAlignment::Justify,
        Some("left") => HorizontalAlignment::Left,
        Some("right") => HorizontalAlignment::Right,
        // TODO: Should we fail in this case or set the alignment to default?
        Some(_) => HorizontalAlignment::default(),
        None => HorizontalAlignment::default(),
    };

    let vertical = match alignment_node.attribute("vertical") {
        Some("bottom") => VerticalAlignment::Bottom,
        Some("center") => VerticalAlignment::Center,
        Some("distributed") => VerticalAlignment::Distributed,
        Some("justify") => VerticalAlignment::Justify,
        Some("top") => VerticalAlignment::Top,
        // TODO: Should we fail in this case or set the alignment to default?
        Some(_) => VerticalAlignment::default(),
        None => VerticalAlignment::default(),
    };

    // CellX: the rest of CT_CellAlignment. Values outside the schema's range,
    // which Excel refuses, are left out.
    let number = |key: &str| {
        alignment_node
            .attribute(key)
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(0)
    };
    let text_rotation = number("textRotation");
    Alignment {
        horizontal,
        vertical,
        wrap_text,
        text_rotation: if (0..=180).contains(&text_rotation) || text_rotation == 255 {
            text_rotation
        } else {
            0
        },
        indent: number("indent").clamp(0, 250),
        relative_indent: number("relativeIndent"),
        shrink_to_fit: get_bool_false(alignment_node, "shrinkToFit"),
        reading_order: match number("readingOrder") {
            n @ 1..=2 => n,
            _ => 0,
        },
        justify_last_line: get_bool_false(alignment_node, "justifyLastLine"),
    }
}

/// CellX: for each `xfComplement` index of `styles.xml`, whether the feature
/// property bag it maps to is a checkbox. The chain is XFComplements (the
/// index) -> XFComplement -> XFControls -> a `Checkbox` bag; bags are numbered
/// in document order. Anything that does not follow it is not a checkbox.
fn load_checkbox_complements<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
) -> Result<Vec<bool>, XlsxError> {
    let file = match archive.by_name("xl/featurePropertyBag/featurePropertyBag.xml") {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    Ok(checkbox_complements(&XmlNode::parse(BufReader::new(file))?))
}

fn checkbox_complements(root: &XmlNode) -> Vec<bool> {
    let bags: Vec<&XmlNode> = root.children().filter(|n| n.has_tag_name("bag")).collect();
    let id = |n: &XmlNode| n.text().and_then(|t| t.trim().parse::<usize>().ok());
    // The bag a `<bagId k="key">` child of `bag` points at.
    let follow = |bag: &XmlNode, key: &str| {
        let child = bag
            .children()
            .find(|n| n.has_tag_name("bagId") && n.attribute("k") == Some(key))?;
        bags.get(id(child)?).copied()
    };
    let Some(map) = bags
        .iter()
        .find(|b| b.attribute("type") == Some("XFComplements"))
        .and_then(|b| {
            b.children()
                .find(|n| n.attribute("k") == Some("MappedFeaturePropertyBags"))
        })
    else {
        return Vec::new();
    };
    map.children()
        .filter(|n| n.has_tag_name("bagId"))
        .map(|n| {
            id(n)
                .and_then(|i| bags.get(i))
                .and_then(|complement| follow(complement, "XFControls"))
                .and_then(|controls| follow(controls, "CellControl"))
                .is_some_and(|control| control.attribute("type") == Some("Checkbox"))
        })
        .collect()
}

pub(super) fn load_styles<R: Read + std::io::Seek>(
    archive: &mut zip::read::ZipArchive<R>,
    theme: &Theme,
) -> Result<Styles, XlsxError> {
    // CellX: a package without a styles part (some generators leave it out)
    // gets the default styles, as Excel opens it.
    let file = match archive.by_name("xl/styles.xml") {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(Styles::default()),
        Err(e) => return Err(e.into()),
    };
    let doc = XmlNode::parse(BufReader::new(file))?;
    let style_sheet = &doc;

    // The workbook's `<colors><indexedColors>` override (if any), applied to every `indexed=`
    // fill/font/border colour below so the file's palette wins over the legacy default one.
    let indexed_colors = parse_indexed_colors(style_sheet);
    let indexed = indexed_colors.as_deref();

    let mut num_fmts = Vec::new();
    let num_fmts_nodes = style_sheet
        .children()
        .filter(|n| n.has_tag_name("numFmts"))
        .collect::<Vec<&XmlNode>>();
    if num_fmts_nodes.len() == 1 {
        for num_fmt in num_fmts_nodes[0].children() {
            let num_fmt_id = get_number(num_fmt, "numFmtId");
            let format_code = num_fmt.attribute("formatCode").unwrap_or("").to_string();
            num_fmts.push(NumFmt {
                num_fmt_id,
                format_code,
            });
        }
    }

    let mut fonts = Vec::new();
    // A file may leave this section out; the defaults below fill it in.
    let font_nodes = style_sheet
        .children()
        .find(|n| n.has_tag_name("fonts"));
    for font in font_nodes.iter().flat_map(|n| n.children()) {
        // No <color> child is semantically equivalent to <color auto="1"/> in OOXML —
        // both mean "use the automatic/default color", which we represent as None.
        // Collapsing this to Some("#000000") would make it indistinguishable from an
        // explicit <color rgb="FF000000"/>.
        let p = font_props(font, theme, indexed)?;
        fonts.push(Font {
            strike: p.strike.unwrap_or(false),
            u: matches!(p.u, Some(Some(_))),
            u_kind: p.u.flatten().unwrap_or_default(),
            b: p.b.unwrap_or(false),
            i: p.i.unwrap_or(false),
            sz: p.sz.unwrap_or(11.0),
            color: p.color,
            name: p.name.unwrap_or_else(|| "Inter".to_string()),
            // CellX: a file that gives no family or scheme keeps none; a
            // scheme would replace the font by the theme's.
            family: p.family.unwrap_or(0),
            scheme: p.scheme.unwrap_or(FontScheme::None),
            vert_align: p.vert_align.unwrap_or_default(),
            charset: p.charset,
            effects: p.effects,
        });
    }

    let mut fills = Vec::new();
    // A file may leave this section out; the defaults below fill it in.
    let fill_nodes = style_sheet
        .children()
        .find(|n| n.has_tag_name("fills"));
    for fill in fill_nodes.iter().flat_map(|n| n.children()) {
        fills.push(parse_fill(fill, false, theme, indexed)?.unwrap_or_default());
    }

    let mut borders = Vec::new();
    // A file may leave this section out; the defaults below fill it in.
    let border_nodes = style_sheet
        .children()
        .find(|n| n.has_tag_name("borders"));
    for border in border_nodes.iter().flat_map(|n| n.children()) {
        let diagonal_up = get_bool_false(border, "diagonalUp");
        let diagonal_down = get_bool_false(border, "diagonalDown");
        let left = get_side(border, "left", "start", theme, indexed)?;
        let right = get_side(border, "right", "end", theme, indexed)?;
        let top = get_border(border, "top", theme, indexed)?;
        let bottom = get_border(border, "bottom", theme, indexed)?;
        let diagonal = get_border(border, "diagonal", theme, indexed)?;
        borders.push(Border {
            diagonal_up,
            diagonal_down,
            left,
            right,
            top,
            bottom,
            diagonal,
        });
    }

    let mut cell_style_xfs = Vec::new();
    // A file may leave this section out; the defaults below fill it in.
    let cell_style_xfs_nodes = style_sheet
        .children()
        .find(|n| n.has_tag_name("cellStyleXfs"));
    for xfs in cell_style_xfs_nodes.iter().flat_map(|n| n.children()) {
        let num_fmt_id = get_number(xfs, "numFmtId");
        let font_id = get_number(xfs, "fontId");
        let fill_id = get_number(xfs, "fillId");
        let border_id = get_number(xfs, "borderId");
        let apply_number_format = get_bool(xfs, "applyNumberFormat");
        let apply_border = get_bool(xfs, "applyBorder");
        let apply_alignment = get_bool(xfs, "applyAlignment");
        let apply_protection = get_bool(xfs, "applyProtection");
        let apply_font = get_bool(xfs, "applyFont");
        let apply_fill = get_bool(xfs, "applyFill");

        cell_style_xfs.push(CellStyleXfs {
            num_fmt_id,
            font_id,
            fill_id,
            border_id,
            apply_number_format,
            apply_border,
            apply_alignment,
            apply_protection,
            apply_font,
            apply_fill,
        });
    }

    let mut cell_styles = Vec::new();
    let mut style_names = HashMap::new();
    // A file may leave this section out; the defaults below fill it in.
    let cell_style_nodes = style_sheet
        .children()
        .find(|n| n.has_tag_name("cellStyles"));
    for cell_style in cell_style_nodes.iter().flat_map(|n| n.children()) {
        // CellX: a cell style without a name (seen inside mc:AlternateContent)
        // is skipped rather than failing the whole file.
        let Ok(name) = get_attribute(cell_style, "name").map(str::to_string) else {
            continue;
        };
        let xf_id = get_number(cell_style, "xfId");
        // CellX: a user style has no builtinId; 0 would make it "Normal".
        let builtin_id = match cell_style.attribute("builtinId") {
            Some(_) => get_number(cell_style, "builtinId"),
            None => -1,
        };
        // NB: A builtin style could be hidden (this is removed in the UI)
        // <cellStyle name="Linked Cell" xfId="8" builtinId="24" hidden="1"/>
        // NB: A builtin style could be modified
        // <cellStyle name="Good" xfId="4" builtinId="26" customBuiltin="1"/>
        // let hidden = get_bool(cell_style, "hidden");
        // let custom_builtin = get_bool(cell_style, "customBuiltin");
        style_names.insert(xf_id, name.clone());
        cell_styles.push(CellStyles {
            name,
            xf_id,
            builtin_id,
        })
    }

    let mut cell_xfs = Vec::new();
    // A file may leave this section out; the defaults below fill it in.
    let checkbox_complements = load_checkbox_complements(archive)?;
    let cell_xfs_nodes = style_sheet
        .children()
        .find(|n| n.has_tag_name("cellXfs"));
    for xfs in cell_xfs_nodes.iter().flat_map(|n| n.children()) {
        // `xfId` is optional on a cellXfs <xf> (it references cellStyleXfs;
        // many Excel/LibreOffice files omit it). Default to 0 when absent.
        let xf_id = xfs
            .attribute("xfId")
            .map(|s| s.parse::<i32>())
            .transpose()?
            .unwrap_or(0);
        let num_fmt_id = get_number(xfs, "numFmtId");
        let font_id = get_number(xfs, "fontId");
        let fill_id = get_number(xfs, "fillId");
        let border_id = get_number(xfs, "borderId");
        let apply_number_format = get_bool_false(xfs, "applyNumberFormat");
        let apply_border = get_bool_false(xfs, "applyBorder");
        let apply_alignment = get_bool_false(xfs, "applyAlignment");
        let apply_protection = get_bool_false(xfs, "applyProtection");
        let apply_font = get_bool_false(xfs, "applyFont");
        let apply_fill = get_bool_false(xfs, "applyFill");
        let quote_prefix = get_bool_false(xfs, "quotePrefix");

        let alignment_nodes = xfs
            .children()
            .filter(|n| n.has_tag_name("alignment"))
            .collect::<Vec<&XmlNode>>();
        let alignment = if alignment_nodes.len() == 1 {
            Some(parse_alignment(alignment_nodes[0]))
        } else {
            None
        };

        cell_xfs.push(CellXfs {
            xf_id,
            num_fmt_id,
            font_id,
            fill_id,
            border_id,
            apply_number_format,
            apply_border,
            apply_alignment,
            apply_protection,
            apply_font,
            apply_fill,
            quote_prefix,
            alignment,
            checkbox: xfs
                .descendants()
                .find(|n| n.has_tag_name("xfComplement"))
                .and_then(|n| n.attribute("i"))
                .and_then(|i| i.parse::<usize>().ok())
                .is_some_and(|i| checkbox_complements.get(i) == Some(&true)),
            protection: parse_protection(xfs),
            pivot_button: get_bool_false(xfs, "pivotButton"),
        });
    }

    // CellX: the alignment and protection of a named style live on its plain cell xf; add one
    // for a style that no cell uses yet, so saving does not lose it.
    let style_nodes = cell_style_xfs_nodes.iter().flat_map(|n| n.children());
    for (xf_id, node) in style_nodes.enumerate().skip(1) {
        let alignment = node.children().find(|n| n.has_tag_name("alignment"));
        let protection = parse_protection(node);
        if alignment.is_none() && protection.is_none() {
            continue;
        }
        let has_plain = cell_xfs.iter().any(|x: &CellXfs| {
            x.xf_id == xf_id as i32
                && !(x.apply_number_format
                    || x.apply_font
                    || x.apply_fill
                    || x.apply_border
                    || x.apply_alignment
                    || x.apply_protection
                    || x.quote_prefix)
        });
        let (false, Some(record)) = (has_plain, cell_style_xfs.get(xf_id)) else {
            continue;
        };
        cell_xfs.push(CellXfs {
            xf_id: xf_id as i32,
            num_fmt_id: record.num_fmt_id,
            font_id: record.font_id,
            fill_id: record.fill_id,
            border_id: record.border_id,
            alignment: alignment.map(parse_alignment),
            protection,
            ..Default::default()
        });
    }

    let dxfs = load_dxfs(style_sheet, theme, indexed)?;

    // Sections the file leaves out (some generators write no <fonts> or
    // <cellStyleXfs>) get Excel's defaults, so style index 0 always exists.
    let defaults = Styles::default();
    if fonts.is_empty() {
        fonts = defaults.fonts;
    }
    if fills.is_empty() {
        fills = defaults.fills;
    }
    if borders.is_empty() {
        borders = defaults.borders;
    }
    if cell_style_xfs.is_empty() {
        cell_style_xfs = defaults.cell_style_xfs;
    }
    if cell_xfs.is_empty() {
        cell_xfs = defaults.cell_xfs;
    }
    if cell_styles.is_empty() {
        cell_styles = defaults.cell_styles;
    }
    Ok(Styles {
        num_fmts,
        fonts,
        fills,
        borders,
        cell_style_xfs,
        cell_xfs,
        cell_styles,
        dxfs,
    })
}

fn load_dxfs(
    style_sheet: &XmlNode,
    theme: &Theme,
    indexed: Option<&[String]>,
) -> Result<Vec<Dxf>, XlsxError> {
    let mut dxfs = Vec::new();
    let dxfs_nodes = style_sheet
        .children()
        .filter(|n| n.has_tag_name("dxfs"))
        .collect::<Vec<&XmlNode>>();
    if dxfs_nodes.is_empty() {
        return Ok(dxfs);
    }
    for dxf_node in dxfs_nodes[0].children() {
        dxfs.push(parse_dxf(dxf_node, theme, indexed)?);
    }
    Ok(dxfs)
}

/// Parses a single `<dxf>` (differential format) node into a [`Dxf`].
/// Matches children by local tag name, so it also works on namespaced
/// `<x14:dxf>` nodes found in conditional-formatting `extLst` extensions.
pub(super) fn parse_dxf(
    dxf_node: &XmlNode,
    theme: &Theme,
    indexed: Option<&[String]>,
) -> Result<Dxf, XlsxError> {
    let mut font = None;
    let mut fill = None;
    let mut border = None;
    let mut num_fmt = None;
    let mut alignment = None;

    for child in dxf_node.children() {
        match child.tag_name() {
            "font" => {
                let p = font_props(child, theme, indexed)?;
                font = Some(DxfFont {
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
                });
            }
            "fill" => fill = parse_fill(child, true, theme, indexed)?,
            "border" => {
                let left = get_side(child, "left", "start", theme, indexed)?;
                let right = get_side(child, "right", "end", theme, indexed)?;
                let top = get_border(child, "top", theme, indexed)?;
                let bottom = get_border(child, "bottom", theme, indexed)?;
                let diagonal = get_border(child, "diagonal", theme, indexed)?;
                border = Some(Border {
                    diagonal_up: get_bool_false(child, "diagonalUp"),
                    diagonal_down: get_bool_false(child, "diagonalDown"),
                    left,
                    right,
                    top,
                    bottom,
                    diagonal,
                });
            }
            "numFmt" => {
                let num_fmt_id = get_number(child, "numFmtId");
                let format_code = child.attribute("formatCode").unwrap_or("").to_string();
                num_fmt = Some(NumFmt {
                    num_fmt_id,
                    format_code,
                });
            }
            "alignment" => {
                alignment = Some(parse_alignment(child));
            }
            _ => {}
        }
    }

    Ok(Dxf {
        font,
        fill,
        border,
        num_fmt,
        alignment,
        protection: parse_protection(dxf_node),
    })
}

#[cfg(test)]
mod indexed_color_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::io::{Cursor, Write};

    // A structurally complete styles.xml (no namespace, matching the other import tests) whose
    // fill 2 uses `indexed="13"` and font 1 uses `indexed="14"`. `{colors}` is filled in per case.
    fn styles_xml(colors: &str) -> String {
        format!(
            concat!(
                "<styleSheet>",
                "<fonts count=\"2\"><font><sz val=\"11\"/></font>",
                "<font><color indexed=\"14\"/><sz val=\"11\"/></font></fonts>",
                "<fills count=\"3\"><fill><patternFill patternType=\"none\"/></fill>",
                "<fill><patternFill patternType=\"gray125\"/></fill>",
                "<fill><patternFill patternType=\"solid\"><fgColor indexed=\"13\"/></patternFill></fill></fills>",
                "<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>",
                "<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>",
                "<cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs>",
                "<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>",
                "{}",
                "</styleSheet>",
            ),
            colors
        )
    }

    // The workbook's `<colors><indexedColors>` override: index 13 -> #FFD931, 14 -> #FE634D
    // (mirrors a Numbers export). Standard entries fill 0..12.
    const OVERRIDE: &str = concat!(
        "<colors><indexedColors>",
        "<rgbColor rgb=\"FF000000\"/><rgbColor rgb=\"FFFFFFFF\"/><rgbColor rgb=\"FFFF0000\"/>",
        "<rgbColor rgb=\"FF00FF00\"/><rgbColor rgb=\"FF0000FF\"/><rgbColor rgb=\"FFFFFF00\"/>",
        "<rgbColor rgb=\"FFFF00FF\"/><rgbColor rgb=\"FF00FFFF\"/><rgbColor rgb=\"FF000000\"/>",
        "<rgbColor rgb=\"FFBDC0BF\"/><rgbColor rgb=\"FFA5A5A5\"/><rgbColor rgb=\"FF3F3F3F\"/>",
        "<rgbColor rgb=\"FFDBDBDB\"/><rgbColor rgb=\"FFFFD931\"/><rgbColor rgb=\"FFFE634D\"/>",
        "</indexedColors></colors>",
    );

    fn archive_of(styles: &str) -> zip::ZipArchive<Cursor<Vec<u8>>> {
        let mut buf = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
            zw.start_file("xl/styles.xml", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(styles.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        zip::ZipArchive::new(Cursor::new(buf)).unwrap()
    }

    // With an `<indexedColors>` override, `indexed=` fills/fonts resolve to the FILE's palette.
    #[test]
    fn indexed_override_wins_over_default_palette() {
        let mut archive = archive_of(&styles_xml(OVERRIDE));
        let styles = load_styles(&mut archive, &Theme::default()).unwrap();
        // fill 2: fgColor indexed=13 -> the file's #FFD931 (default 13 is #FFFF00).
        assert_eq!(styles.fills[2].color, Color::Rgb("#FFD931".to_string()));
        // font 1: color indexed=14 -> the file's #FE634D (default 14 is #FF00FF).
        assert_eq!(styles.fonts[1].color, Color::Rgb("#FE634D".to_string()));
    }

    // Without an override, `indexed=` resolves against the legacy default palette (unchanged).
    #[test]
    fn no_override_keeps_default_palette() {
        let mut archive = archive_of(&styles_xml(""));
        let styles = load_styles(&mut archive, &Theme::default()).unwrap();
        assert_eq!(styles.fills[2].color, Color::Rgb("#FFFF00".to_string()));
        assert_eq!(styles.fonts[1].color, Color::Rgb("#FF00FF".to_string()));
    }

    // `parse_indexed_colors` reads the palette positionally and returns None when absent.
    #[test]
    fn parse_indexed_colors_reads_override_or_none() {
        let with = styles_xml(OVERRIDE);
        let doc = XmlNode::parse_str(&with).unwrap();
        let palette = parse_indexed_colors(&doc).unwrap();
        assert_eq!(palette.len(), 15);
        assert_eq!(palette[13], "#FFD931");
        assert_eq!(palette[14], "#FE634D");

        let without = styles_xml("");
        let doc = XmlNode::parse_str(&without).unwrap();
        assert!(parse_indexed_colors(&doc).is_none());
    }

    // `get_color_indexed` precedence + guards, independent of the file path.
    #[test]
    fn get_color_indexed_precedence_and_guards() {
        let theme = Theme::default();
        let palette = vec!["#000000".to_string(), "#FFFFFF".to_string()];
        let resolve = |xml: &str| {
            let doc = XmlNode::parse_str(xml).unwrap();
            get_color_indexed(&doc, &theme, Some(&palette)).unwrap()
        };
        // In-range index -> the override slot.
        assert_eq!(
            resolve(r#"<c indexed="1"/>"#),
            Color::Rgb("#FFFFFF".to_string())
        );
        // rgb= takes precedence over any palette.
        assert_eq!(
            resolve(r#"<c rgb="FF112233"/>"#),
            Color::Rgb("#112233".to_string())
        );
        // System index 64 (transparent) -> None, never a palette lookup.
        assert_eq!(resolve(r#"<c indexed="64"/>"#), Color::None);
        // Out-of-range index -> default palette fallback (index 5 default = #FFFF00).
        assert_eq!(
            resolve(r#"<c indexed="5"/>"#),
            Color::Rgb("#FFFF00".to_string())
        );
        // Malformed negative index -> default fallback, not a panic (would underflow
        // `index as usize` in `get_indexed_color` without the guard).
        assert_eq!(
            resolve(r#"<c indexed="-1"/>"#),
            Color::Rgb("#000000".to_string())
        );
        // theme= is unaffected by the indexed override.
        assert_eq!(
            resolve(r#"<c theme="3" tint="0.0"/>"#),
            Color::Theme(3, 0.0)
        );
    }
}

/// CellX: the formats the original reader dropped or misread.
#[cfg(test)]
mod format_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::export::format_xml_for_tests as xml;
    use ironcalc_base::types::{Underline, VertAlign};

    fn dxf(s: &str) -> Dxf {
        parse_dxf(&XmlNode::parse_str(s).unwrap(), &Theme::default(), None).unwrap()
    }

    #[test]
    fn a_dxf_is_written_in_schema_order_with_everything_it_had() {
        let source = concat!(
            r#"<dxf><font><b val="0"/><i/><u val="double"/><vertAlign val="superscript"/>"#,
            r#"<sz val="10.5"/><color rgb="FF112233"/><name val="Arial"/><charset val="129"/></font>"#,
            r#"<numFmt numFmtId="170" formatCode="0.0"/>"#,
            r#"<fill><patternFill patternType="lightUp"><fgColor rgb="FFFF0000"/><bgColor theme="4"/></patternFill></fill>"#,
            r#"<alignment textRotation="90" indent="1"/>"#,
            r#"<border diagonalUp="1"><left style="dashDot"><color rgb="FF00FF00"/></left><right/><top/><bottom/>"#,
            r#"<diagonal style="hair"><color rgb="FF00FF00"/></diagonal></border>"#,
            r#"<protection locked="0"/></dxf>"#,
        );
        let read = dxf(source);
        let font = read.font.as_ref().unwrap();
        assert_eq!((font.b, font.i, font.u), (Some(false), Some(true), Some(true)));
        assert_eq!(font.u_kind, Underline::Double);
        assert_eq!(font.vert_align, Some(VertAlign::Superscript));
        assert_eq!(xml::dxf(&read), source);
    }

    #[test]
    fn border_styles_keep_their_names() {
        for style in [
            "hair", "dashDotDot", "dashDot", "dashed", "thin", "medium", "thick", "double",
            "dotted", "slantDashDot", "mediumDashed", "mediumDashDotDot", "mediumDashDot",
        ] {
            let node = XmlNode::parse_str(&format!(r#"<border><left style="{style}"/></border>"#));
            let item = get_border(&node.unwrap(), "left", &Theme::default(), None).unwrap();
            assert_eq!(item.unwrap().style.to_string(), style);
        }
        let none = XmlNode::parse_str(r#"<border><left style="none"/></border>"#).unwrap();
        assert_eq!(get_border(&none, "left", &Theme::default(), None).unwrap(), None);
    }

    #[test]
    fn a_cell_fill_without_a_type_has_no_color() {
        let fill = |s: &str, dxf| {
            parse_fill(&XmlNode::parse_str(s).unwrap(), dxf, &Theme::default(), None).unwrap().unwrap()
        };
        let untyped = r#"<fill><patternFill><fgColor rgb="FFFF0000"/></patternFill></fill>"#;
        assert_eq!(fill(untyped, false), Fill::default());
        assert_eq!(fill(untyped, true), Fill::solid(Color::Rgb("#FF0000".into())));
        let none = r#"<fill><patternFill patternType="none"/></fill>"#;
        assert_eq!(fill(none, false), Fill::default());
        assert_eq!(fill(none, true).pattern, FillPattern::None);
    }
}
