//! CellX: the properties a `<font>` of `styles.xml`, the `<font>` of a `<dxf>`
//! and the `<rPr>` of a rich text run have in common (CT_Font, CT_RPrElt).

use ironcalc_base::types::{Color, FontEffects, FontScheme, Theme, Underline, VertAlign};

use super::util::{get_bool, get_color_indexed};
use super::xml::XmlNode;
use crate::error::XlsxError;

/// What the element says; `None` where it says nothing.
#[derive(Debug, Default, PartialEq, Clone)]
pub(crate) struct FontProps {
    pub b: Option<bool>,
    pub i: Option<bool>,
    pub strike: Option<bool>,
    /// `Some(None)` is `<u val="none"/>`.
    pub u: Option<Option<Underline>>,
    pub vert_align: Option<VertAlign>,
    pub sz: Option<f64>,
    pub color: Color,
    pub name: Option<String>,
    pub family: Option<i32>,
    pub charset: Option<i32>,
    pub scheme: Option<FontScheme>,
    pub effects: FontEffects,
}

pub(crate) fn font_props(
    node: &XmlNode,
    theme: &Theme,
    indexed: Option<&[String]>,
) -> Result<FontProps, XlsxError> {
    let mut p = FontProps::default();
    for feature in node.children() {
        let val = feature.attribute("val");
        // `<b/>` is on; `<b val="0"/>` is off.
        let on = get_bool(feature, "val");
        match feature.tag_name() {
            "b" => p.b = Some(on),
            "i" => p.i = Some(on),
            "strike" => p.strike = Some(on),
            "u" => {
                p.u = Some(match val {
                    None => Some(Underline::Single),
                    Some("none") => None,
                    Some(v) => Some(Underline::parse(v).unwrap_or_default()),
                })
            }
            "vertAlign" => p.vert_align = val.and_then(VertAlign::parse),
            "sz" => {
                p.sz = val
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
            }
            "color" => p.color = get_color_indexed(feature, theme, indexed)?,
            // ECMA-376 §18.8.29 (`name`), §18.4.5 (`rFont`): the typeface.
            "name" | "rFont" => p.name = val.map(str::to_string),
            "family" => p.family = val.and_then(|v| v.parse().ok()),
            "charset" => p.charset = val.and_then(|v| v.parse().ok()),
            "scheme" => {
                p.scheme = match val {
                    Some("minor") => Some(FontScheme::Minor),
                    Some("major") => Some(FontScheme::Major),
                    Some("none") => Some(FontScheme::None),
                    _ => None,
                }
            }
            "outline" => p.effects.outline = on,
            "shadow" => p.effects.shadow = on,
            "condense" => p.effects.condense = on,
            "extend" => p.effects.extend = on,
            _ => {}
        }
    }
    Ok(p)
}
