use ironcalc_base::types::{
    Alignment, Border, BorderItem, Color, Fill, FillPattern, HorizontalAlignment, Protection,
    VerticalAlignment,
};

pub(crate) fn get_color_xml(color: &Color, name: &str) -> String {
    match color {
        Color::Rgb(s) => {
            let hex = s.trim_start_matches('#');
            format!("<{name} rgb=\"FF{hex}\"/>")
        }
        Color::Theme(idx, tint) => {
            if *tint == 0.0 {
                format!("<{name} theme=\"{idx}\"/>")
            } else {
                format!("<{name} theme=\"{idx}\" tint=\"{}\"/>", tint)
            }
        }
        Color::None => "".to_string(),
    }
}

pub(crate) fn get_alignment(alignment: &Alignment) -> String {
    let wrap_text = if alignment.wrap_text {
        " wrapText=\"1\""
    } else {
        ""
    };
    let horizontal = if alignment.horizontal != HorizontalAlignment::default() {
        format!(" horizontal=\"{}\"", alignment.horizontal)
    } else {
        "".to_string()
    };
    let vertical = if alignment.vertical != VerticalAlignment::default() {
        format!(" vertical=\"{}\"", alignment.vertical)
    } else {
        "".to_string()
    };
    // CellX: the rest of CT_CellAlignment.
    let number = |key: &str, n: i32| match n {
        0 => String::new(),
        n => format!(" {key}=\"{n}\""),
    };
    let flag = |key: &str, on: bool| if on { format!(" {key}=\"1\"") } else { String::new() };
    let rest = [
        number("textRotation", alignment.text_rotation),
        number("indent", alignment.indent),
        number("relativeIndent", alignment.relative_indent),
        flag("justifyLastLine", alignment.justify_last_line),
        flag("shrinkToFit", alignment.shrink_to_fit),
        number("readingOrder", alignment.reading_order),
    ]
    .concat();
    format!("<alignment{wrap_text}{horizontal}{vertical}{rest}/>")
}

/// CellX: CT_CellProtection; only what differs from locked and shown.
pub(crate) fn get_protection_xml(p: &Protection) -> String {
    let locked = if p.locked { "" } else { " locked=\"0\"" };
    let hidden = if p.hidden { " hidden=\"1\"" } else { "" };
    format!("<protection{locked}{hidden}/>")
}

fn get_border_xml_inner(border: &Option<BorderItem>, name: &str) -> String {
    if let Some(border_item) = border {
        let color = get_color_xml(&border_item.color, "color");
        return format!("<{name} style=\"{}\">{color}</{name}>", border_item.style);
    }
    format!("<{name}/>")
}

pub(crate) fn get_border_xml(border: &Border) -> String {
    let left = get_border_xml_inner(&border.left, "left");
    let right = get_border_xml_inner(&border.right, "right");
    let top = get_border_xml_inner(&border.top, "top");
    let bottom = get_border_xml_inner(&border.bottom, "bottom");
    let diagonal = get_border_xml_inner(&border.diagonal, "diagonal");
    let up = if border.diagonal_up { " diagonalUp=\"1\"" } else { "" };
    let down = if border.diagonal_down { " diagonalDown=\"1\"" } else { "" };
    format!("<border{up}{down}>{left}{right}{top}{bottom}{diagonal}</border>")
}

/// CellX: a gradient, or a pattern of dots or lines.
fn special_fill_xml(fill: &Fill) -> Option<String> {
    if let Some(g) = &fill.gradient {
        let number = |key: &str, n: f64| match n {
            n if n == 0.0 => String::new(),
            n => format!(" {key}=\"{n}\""),
        };
        let attributes = if g.path {
            [
                " type=\"path\"".to_string(),
                number("left", g.left),
                number("right", g.right),
                number("top", g.top),
                number("bottom", g.bottom),
            ]
            .concat()
        } else {
            number("degree", g.degree)
        };
        let stops: String = g
            .stops
            .iter()
            .map(|(at, color)| {
                // An automatic color of a stop: Excel needs the element.
                let color = match color {
                    Color::None => "<color auto=\"1\"/>".to_string(),
                    color => get_color_xml(color, "color"),
                };
                format!("<stop position=\"{at}\">{color}</stop>")
            })
            .collect();
        return Some(format!(
            "<fill><gradientFill{attributes}>{stops}</gradientFill></fill>"
        ));
    }
    let name = fill.pattern.name()?;
    let fg_color = get_color_xml(&fill.color, "fgColor");
    let bg_color = get_color_xml(&fill.bg_color, "bgColor");
    Some(format!(
        "<fill><patternFill patternType=\"{name}\">{fg_color}{bg_color}</patternFill></fill>"
    ))
}

pub(crate) fn get_fill_xml(fill: &Fill) -> String {
    if let Some(xml) = special_fill_xml(fill) {
        return xml;
    }
    if fill.color.is_some() {
        let fg_color = get_color_xml(&fill.color, "fgColor");
        let bg_color = "<bgColor indexed=\"64\"/>".to_string();
        format!(
            "<fill><patternFill patternType=\"solid\">{fg_color}{bg_color}</patternFill></fill>"
        )
    } else {
        "<fill><patternFill patternType=\"none\"/></fill>".to_string()
    }
}

pub(crate) fn get_dxf_fill_xml(fill: &Fill) -> String {
    if let Some(xml) = special_fill_xml(fill) {
        return xml;
    }
    if fill.pattern == FillPattern::None {
        return "<fill><patternFill patternType=\"none\"/></fill>".to_string();
    }
    if fill.bg_color.is_some() {
        let fg_color = get_color_xml(&fill.color, "fgColor");
        let bg_color = get_color_xml(&fill.bg_color, "bgColor");
        return format!(
            "<fill><patternFill patternType=\"solid\">{fg_color}{bg_color}</patternFill></fill>"
        );
    }
    let bg_color = get_color_xml(&fill.color, "bgColor");
    format!("<fill><patternFill>{bg_color}</patternFill></fill>")
}
