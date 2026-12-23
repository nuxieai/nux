//! Canvas source inverses cover a smaller subset than SVG rendering.
use super::*;

/// Drawing children with source-preserving canvas inverses.
pub const CANVAS_SVG_ELEMENTS: &[&str] = &[
    "g", "path", "rect", "circle", "ellipse", "line", "polyline", "polygon",
];

/// Presentation and geometry attributes supported by canvas inverses.
pub const CANVAS_SVG_ATTRIBUTES: &[&str] = &[
    "id",
    "label",
    "transform",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "opacity",
    "color",
    "d",
    "x",
    "y",
    "width",
    "height",
    "rx",
    "ry",
    "cx",
    "cy",
    "r",
    "x1",
    "y1",
    "x2",
    "y2",
    "points",
];

/// Additional canvas-supported attributes on the outer SVG.
pub const CANVAS_SVG_VIEWPORT_ATTRIBUTES: &[&str] = &[
    "viewBox",
    "preserveAspectRatio",
    "version",
    "xmlns",
    "xmlns:xlink",
];

/// HTML metadata and placement on the SVG viewport, outside its drawing walk.
pub const SVG_ROOT_WRAPPER_ATTRIBUTES: &[&str] =
    &["role", "aria-label", "aria-hidden", "class", "style"];

/// A whole viewport whose attributes have canvas inverses. Rendering remains
/// governed by the artwork walker and accepts additional SVG features.
pub fn validate_canvas_svg<'a, N: SvgElement<'a>>(root: N) -> Result<(), SvgRefusal<'a, N>> {
    validate(root, true, 1.0, 0, &mut 0)
}

/// A shape or group from a clipboard, before it enters another viewport.
pub fn validate_canvas_fragment<'a, N: SvgElement<'a>>(node: N) -> Result<(), SvgRefusal<'a, N>> {
    validate(node, false, 1.0, 0, &mut 0)
}

fn validate<'a, N: SvgElement<'a>>(
    node: N,
    root: bool,
    inherited_opacity: f64,
    depth: usize,
    budget: &mut usize,
) -> Result<(), SvgRefusal<'a, N>> {
    if depth > 65 || *budget >= 8192 {
        return Err(refuse(node, None, SvgUnsupported::Complexity));
    }
    *budget += 1;
    if matches!(node.name(), "title" | "desc" | "metadata") {
        return Ok(());
    }
    if !(root && node.name() == "svg" || !root && CANVAS_SVG_ELEMENTS.contains(&node.name())) {
        return Err(refuse(node, None, SvgUnsupported::Element));
    }
    if root && node.attr("transform").is_some() {
        return Err(refuse(node, Some("transform"), SvgUnsupported::Transform));
    }
    if root
        && node
            .attr("style")
            .is_some_and(|style| !placement_style(style, true))
    {
        return Err(refuse(node, Some("style"), SvgUnsupported::Attribute));
    }
    for (name, value) in node.attrs() {
        if name == "xmlns"
            || name.starts_with("xmlns:")
            || root && SVG_ROOT_WRAPPER_ATTRIBUTES.contains(&name)
        {
            continue;
        }
        if !(CANVAS_SVG_ATTRIBUTES.contains(&name)
            || root && CANVAS_SVG_VIEWPORT_ATTRIBUTES.contains(&name))
        {
            return Err(refuse(node, Some(name), SvgUnsupported::Attribute));
        }
        if value.contains('%')
            && matches!(
                name,
                "x" | "y"
                    | "width"
                    | "height"
                    | "rx"
                    | "ry"
                    | "cx"
                    | "cy"
                    | "r"
                    | "x1"
                    | "y1"
                    | "x2"
                    | "y2"
                    | "stroke-width"
                    | "opacity"
                    | "fill-opacity"
                    | "stroke-opacity"
            )
        {
            return Err(refuse(node, Some(name), SvgUnsupported::Length));
        }
        if matches!(name, "fill" | "stroke" | "color") && value.trim().starts_with("url(") {
            return Err(refuse(
                node,
                Some(name),
                SvgUnsupported::Paint("paint definition"),
            ));
        }
    }
    let opacity = match node.attr("opacity").map(str::trim) {
        None => 1.0,
        Some("inherit") => inherited_opacity,
        Some(value) => value
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .ok_or_else(|| refuse(node, Some("opacity"), SvgUnsupported::Opacity))?,
    };
    if matches!(node.name(), "svg" | "g") && opacity != 1.0 {
        return Err(refuse(node, Some("opacity"), SvgUnsupported::GroupOpacity));
    }
    for child in node.elements() {
        validate(child, false, opacity, depth + 1, budget)?;
    }
    Ok(())
}

/// Root layout is compiled by the HTML compiler, including CSS comments and
/// case-insensitive property names: placement, and with `sizes` the box's
/// size, which reaches the walk as [`crate::SvgCssSize`]. It does not
/// participate in SVG paint.
pub(crate) fn placement_style(source: &str, sizes: bool) -> bool {
    let mut style = source.to_owned();
    while let Some(start) = style.find("/*") {
        let Some(end) = style[start + 2..].find("*/") else {
            return false;
        };
        style.replace_range(start..start + end + 4, "");
    }
    style
        .split(';')
        .filter(|d| !d.trim().is_empty())
        .all(|declaration| {
            let property = declaration
                .split_once(':')
                .map(|(p, _)| p.trim().to_ascii_lowercase());
            matches!(
                property.as_deref(),
                Some(
                    "position"
                        | "left"
                        | "top"
                        | "right"
                        | "bottom"
                        | "margin"
                        | "margin-left"
                        | "margin-top"
                        | "margin-right"
                        | "margin-bottom"
                        | "align-self"
                        | "flex-shrink"
                        | "z-index"
                )
            ) || sizes
                && matches!(
                    property.as_deref(),
                    Some(
                        "width"
                            | "height"
                            | "min-width"
                            | "max-width"
                            | "min-height"
                            | "max-height"
                    )
                )
        })
}
