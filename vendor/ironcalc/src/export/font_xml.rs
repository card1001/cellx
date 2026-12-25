//! CellX: the children of a `<font>` (or of a rich text run's `<rPr>`), in the
//! order Excel writes them. Excel refuses a file whose order is wrong in some
//! of these places.

use ironcalc_base::types::{Color, DxfFont, Font, FontEffects, FontScheme, Underline, VertAlign};

use super::escape::escape_xml;
use super::styles_util::get_color_xml;

fn flag(name: &str, on: Option<bool>) -> String {
    match on {
        Some(true) => format!("<{name}/>"),
        Some(false) => format!("<{name} val=\"0\"/>"),
        None => String::new(),
    }
}

fn effects(e: &FontEffects) -> String {
    [
        ("condense", e.condense),
        ("extend", e.extend),
        ("outline", e.outline),
        ("shadow", e.shadow),
    ]
    .iter()
    .filter(|(_, on)| *on)
    .map(|(name, _)| format!("<{name}/>"))
    .collect()
}

fn underline(on: Option<bool>, kind: Underline) -> String {
    match on {
        Some(true) if kind == Underline::Single => "<u/>".to_string(),
        Some(true) => format!("<u val=\"{}\"/>", kind.as_str()),
        Some(false) => "<u val=\"none\"/>".to_string(),
        None => String::new(),
    }
}

fn val<T: std::fmt::Display>(name: &str, value: Option<T>) -> String {
    value
        .map(|v| format!("<{name} val=\"{v}\"/>"))
        .unwrap_or_default()
}

pub(crate) fn dxf_font_xml(f: &DxfFont) -> String {
    let color = match f.color {
        Color::None => String::new(),
        _ => get_color_xml(&f.color, "color"),
    };
    [
        flag("b", f.b),
        flag("i", f.i),
        flag("strike", f.strike),
        effects(&f.effects),
        underline(f.u, f.u_kind),
        val("vertAlign", f.vert_align.map(VertAlign::as_str)),
        val("sz", f.sz),
        color,
        val("name", f.name.as_deref().map(escape_xml)),
        val("family", f.family),
        val("charset", f.charset),
        val("scheme", f.scheme.as_ref()),
    ]
    .concat()
}

/// The `<rPr>` of a rich text run: the font's name is `rFont` there, and its
/// order (CT_RPrElt) differs.
pub(crate) fn run_font_xml(f: &DxfFont) -> String {
    let color = match f.color {
        Color::None => String::new(),
        _ => get_color_xml(&f.color, "color"),
    };
    let e = &f.effects;
    let effect = |name: &str, on: bool| flag(name, on.then_some(true));
    let children = [
        val("rFont", f.name.as_deref().map(escape_xml)),
        val("charset", f.charset),
        val("family", f.family),
        flag("b", f.b),
        flag("i", f.i),
        flag("strike", f.strike),
        effect("outline", e.outline),
        effect("shadow", e.shadow),
        effect("condense", e.condense),
        effect("extend", e.extend),
        color,
        val("sz", f.sz),
        underline(f.u, f.u_kind),
        val("vertAlign", f.vert_align.map(VertAlign::as_str)),
        val("scheme", f.scheme.as_ref()),
    ]
    .concat();
    if children.is_empty() {
        String::new()
    } else {
        format!("<rPr>{children}</rPr>")
    }
}

/// A font of the `<fonts>` list: only what is on, and the size and name always.
pub(crate) fn font_xml(f: &Font) -> String {
    dxf_font_xml(&DxfFont {
        strike: f.strike.then_some(true),
        u: f.u.then_some(true),
        u_kind: f.u_kind,
        b: f.b.then_some(true),
        i: f.i.then_some(true),
        sz: Some(f.sz),
        color: f.color.clone(),
        vert_align: (f.vert_align != VertAlign::Baseline).then_some(f.vert_align),
        name: Some(f.name.clone()),
        family: (f.family != 0).then_some(f.family),
        charset: f.charset,
        scheme: (f.scheme != FontScheme::None).then(|| f.scheme.clone()),
        effects: f.effects,
    })
}
