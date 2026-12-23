//! Rewrites SVG geometry in its authored coordinate space. Parsing and arc
//! conversion use the same SVG grammar as import; paint and transforms stay put.
use super::*;
use nuxie_scene_compiler::portable_math::PortableMath;
use std::ops::Range;

/// The matrix from the `viewBox` into the drawing's box. `size` is the box
/// the compile gave the drawing (CSS can size it, as `walk_editable_svg_sized`
/// does); `None` takes the box from the `width` and `height` attributes.
pub fn viewport_transform<'a, N: SvgElement<'a>>(
    root: N,
    size: Option<(f64, f64)>,
) -> Result<SvgTransform, SvgToRiveError> {
    let vb = parse_svg_view_box(root)?;
    let (width, height) = size.unwrap_or_else(|| {
        (
            parse_length_attr(root, "width").unwrap_or(vb.width),
            parse_length_attr(root, "height").unwrap_or(vb.height),
        )
    });
    let scale = (width / vb.width).min(height / vb.height);
    Ok(SvgTransform {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: scale,
        e: (width - vb.width * scale) / 2.0 - vb.x * scale,
        f: (height - vb.height * scale) / 2.0 - vb.y * scale,
    })
}

pub struct SvgGeometryEdit {
    pub element: &'static str,
    pub attributes: Vec<(&'static str, Option<String>)>,
}

/// File-format decision 65: at most three decimal places, without negative zero.
pub fn svg_number(value: f64) -> String {
    let value = if value.abs() < 0.0005 { 0.0 } else { value };
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn axis_aligned(t: Matrix) -> bool {
    t.b.abs() < 1e-10 && t.c.abs() < 1e-10 && t.a > 0.0 && t.d > 0.0
}

pub fn edit_geometry<'a, N: SvgElement<'a>>(
    node: N,
    t: SvgTransform,
) -> Result<SvgGeometryEdit, SvgToRiveError> {
    if ![t.a, t.b, t.c, t.d, t.e, t.f]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err(SvgToRiveError::InvalidTransform);
    }
    let mut result = SvgGeometryEdit {
        element: "path",
        attributes: Vec::new(),
    };
    let n = |name| parse_length_attr(node, name).unwrap_or(0.0);
    let mut set = |name: &'static str, value: f64| {
        // Leave untouched numbers and omitted zero coordinates in their own form.
        if (n(name) - value).abs() > 1e-10 {
            result.attributes.push((name, Some(svg_number(value))));
        }
    };
    match node.name() {
        "rect" if axis_aligned(t) => {
            result.element = "rect";
            let (x, y) = t.point(n("x"), n("y"));
            set("x", x);
            set("y", y);
            set("width", n("width") * t.a);
            set("height", n("height") * t.d);
            if ((t.a - 1.0).abs() > 1e-10 || (t.d - 1.0).abs() > 1e-10)
                && (node.attr("rx").is_some() || node.attr("ry").is_some())
            {
                // SVG's missing radius takes the other, before stretching.
                let rx = parse_length_attr(node, "rx")
                    .or_else(|| parse_length_attr(node, "ry"))
                    .unwrap_or(0.0)
                    .min(n("width") / 2.0);
                let ry = parse_length_attr(node, "ry")
                    .or_else(|| parse_length_attr(node, "rx"))
                    .unwrap_or(0.0)
                    .min(n("height") / 2.0);
                set("rx", rx * t.a);
                set("ry", ry * t.d);
            }
        }
        "circle" | "ellipse" if axis_aligned(t) => {
            let (x, y) = t.point(n("cx"), n("cy"));
            set("cx", x);
            set("cy", y);
            if node.name() == "circle" && (t.a - t.d).abs() < 1e-10 {
                result.element = "circle";
                set("r", n("r") * t.a);
            } else {
                result.element = "ellipse";
                let (rx, ry) = if node.name() == "circle" {
                    (n("r"), n("r"))
                } else {
                    (n("rx"), n("ry"))
                };
                set("rx", rx * t.a);
                set("ry", ry * t.d);
                if node.name() == "circle" {
                    result.attributes.push(("r", None));
                }
            }
        }
        "line" => {
            result.element = "line";
            for (x, y) in [("x1", "y1"), ("x2", "y2")] {
                let (a, b) = t.point(n(x), n(y));
                set(x, a);
                set(y, b);
            }
        }
        "polygon" | "polyline" => {
            result.element = if node.name() == "polygon" {
                "polygon"
            } else {
                "polyline"
            };
            let values: Vec<f64> = PointsParser::from(node.attr("points").unwrap_or(""))
                .flat_map(|(x, y)| {
                    let (x, y) = t.point(x, y);
                    [x, y]
                })
                .collect();
            result.attributes.push((
                "points",
                Some(replace_numbers(node.attr("points").unwrap_or(""), &values)?),
            ));
        }
        "path" => {
            result
                .attributes
                .push(("d", Some(edit_path(node.attr("d").unwrap_or(""), t)?)));
        }
        "rect" | "circle" | "ellipse" => {
            let contours = match node.name() {
                "rect" => rect_contours(node, t, &SvgStyle::root(DEFAULT_CURRENT_COLOR)),
                "circle" => ellipse_contours(node, true, t, &SvgStyle::root(DEFAULT_CURRENT_COLOR)),
                _ => ellipse_contours(node, false, t, &SvgStyle::root(DEFAULT_CURRENT_COLOR)),
            };
            result
                .attributes
                .push(("d", Some(contours_path(&contours))));
            for name in ["x", "y", "width", "height", "cx", "cy", "r", "rx", "ry"] {
                if node.attr(name).is_some() {
                    result.attributes.push((name, None));
                }
            }
        }
        _ => return Err(SvgToRiveError::UnsupportedElement),
    }
    Ok(result)
}

fn contours_path(contours: &[VectorContour]) -> String {
    let mut commands = Vec::new();
    for contour in contours {
        let Some(first) = contour.vertices.first() else {
            continue;
        };
        commands.push(format!("M{} {}", svg_number(first.x), svg_number(first.y)));
        for pair in contour.vertices.windows(2).chain(
            (contour.closed
                && (contour.vertices.last().unwrap().out_distance != 0.0
                    || first.in_distance != 0.0))
                .then(|| [*contour.vertices.last().unwrap(), *first])
                .as_ref()
                .map(|p| p.as_slice())
                .into_iter(),
        ) {
            let (a, b) = (pair[0], pair[1]);
            if a.out_distance == 0.0 && b.in_distance == 0.0 {
                commands.push(format!("L{} {}", svg_number(b.x), svg_number(b.y)));
            } else {
                let values = [
                    a.x + a.out_rotation.portable_cos() * a.out_distance,
                    a.y + a.out_rotation.portable_sin() * a.out_distance,
                    b.x + b.in_rotation.portable_cos() * b.in_distance,
                    b.y + b.in_rotation.portable_sin() * b.in_distance,
                    b.x,
                    b.y,
                ];
                commands.push(format!("C{}", values.map(svg_number).join(" ")));
            }
        }
        if contour.closed {
            commands.push("Z".into());
        }
    }
    commands.join(" ")
}

fn number_spans(text: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let mut spans = Vec::new();
    let mut at = 0;
    while at < b.len() {
        if !matches!(b[at], b'0'..=b'9' | b'.' | b'+' | b'-') {
            at += 1;
            continue;
        }
        let start = at;
        if matches!(b[at], b'+' | b'-') {
            at += 1;
        }
        while at < b.len() && b[at].is_ascii_digit() {
            at += 1;
        }
        if at < b.len() && b[at] == b'.' {
            at += 1;
            while at < b.len() && b[at].is_ascii_digit() {
                at += 1;
            }
        }
        if at < b.len() && matches!(b[at], b'e' | b'E') {
            at += 1;
            if at < b.len() && matches!(b[at], b'+' | b'-') {
                at += 1;
            }
            while at < b.len() && b[at].is_ascii_digit() {
                at += 1;
            }
        }
        spans.push(start..at);
    }
    spans
}

fn replace_numbers(source: &str, values: &[f64]) -> Result<String, SvgToRiveError> {
    let spans = number_spans(source);
    if spans.len() != values.len() {
        return Err(SvgToRiveError::InvalidPath);
    }
    let mut result = source.to_owned();
    for (span, value) in spans.into_iter().zip(values).rev() {
        if !value.is_finite() {
            return Err(SvgToRiveError::InvalidPath);
        }
        if source[span.clone()]
            .parse::<f64>()
            .is_ok_and(|old| (old - value).abs() < 1e-10)
        {
            continue;
        }
        let mut written = svg_number(*value);
        // A minus or a leading dot can itself separate adjacent SVG numbers.
        // When the replacement loses that separator, supply whitespace.
        if span.start > 0
            && matches!(source.as_bytes()[span.start - 1], b'0'..=b'9' | b'.')
            && !written.starts_with(['-', '+', '.'])
        {
            written.insert(0, ' ');
        }
        result.replace_range(span, &written);
    }
    Ok(result)
}

fn edit_path(source: &str, t: Matrix) -> Result<String, SvgToRiveError> {
    let mut values = Vec::new();
    let mut commands = Vec::new();
    let mut same_commands = true;
    let mut current = Point { x: 0.0, y: 0.0 };
    let mut start = current;
    let mut converted_arc = false;
    for (index, segment) in PathParser::from(source).enumerate() {
        let segment = segment.map_err(|_| SvgToRiveError::InvalidPath)?;
        let abs = match segment {
            PathSegment::MoveTo { abs, .. }
            | PathSegment::LineTo { abs, .. }
            | PathSegment::HorizontalLineTo { abs, .. }
            | PathSegment::VerticalLineTo { abs, .. }
            | PathSegment::CurveTo { abs, .. }
            | PathSegment::SmoothCurveTo { abs, .. }
            | PathSegment::Quadratic { abs, .. }
            | PathSegment::SmoothQuadratic { abs, .. }
            | PathSegment::EllipticalArc { abs, .. }
            | PathSegment::ClosePath { abs } => abs,
        };
        let point = |x, y| {
            let mut mapped = t.apply(Point { x, y });
            if !abs && index != 0 {
                mapped.x -= t.e;
                mapped.y -= t.f;
            }
            [mapped.x, mapped.y]
        };
        let mut cmd = match segment {
            PathSegment::MoveTo { .. } => 'M',
            PathSegment::LineTo { .. } => 'L',
            PathSegment::HorizontalLineTo { .. } => 'H',
            PathSegment::VerticalLineTo { .. } => 'V',
            PathSegment::CurveTo { .. } => 'C',
            PathSegment::SmoothCurveTo { .. } => 'S',
            PathSegment::Quadratic { .. } => 'Q',
            PathSegment::SmoothQuadratic { .. } => 'T',
            PathSegment::EllipticalArc { .. } => 'A',
            PathSegment::ClosePath { .. } => 'Z',
        };
        let follows_converted_arc = converted_arc;
        converted_arc = false;
        let mut next = current;
        let mut args = match segment {
            PathSegment::MoveTo { x, y, .. } | PathSegment::LineTo { x, y, .. } => {
                next = resolve_point(abs, current, x, y);
                point(x, y).to_vec()
            }
            PathSegment::SmoothQuadratic { x, y, .. } => {
                next = resolve_point(abs, current, x, y);
                if follows_converted_arc {
                    // A zero-length arc emits no C, but still resets Q/T's
                    // reflected control. Preserve that reset explicitly.
                    cmd = 'Q';
                    same_commands = false;
                    let first = if abs {
                        point(current.x, current.y)
                    } else {
                        [0.0, 0.0]
                    };
                    [first, point(x, y)].concat()
                } else {
                    point(x, y).to_vec()
                }
            }
            PathSegment::HorizontalLineTo { x, .. } => {
                next.x = if abs { x } else { current.x + x };
                let p = point(x, if abs { current.y } else { 0.0 });
                if t.b.abs() < 1e-10 {
                    vec![p[0]]
                } else {
                    cmd = 'L';
                    same_commands = false;
                    p.to_vec()
                }
            }
            PathSegment::VerticalLineTo { y, .. } => {
                next.y = if abs { y } else { current.y + y };
                let p = point(if abs { current.x } else { 0.0 }, y);
                if t.c.abs() < 1e-10 {
                    vec![p[1]]
                } else {
                    cmd = 'L';
                    same_commands = false;
                    p.to_vec()
                }
            }
            PathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
                ..
            } => {
                next = resolve_point(abs, current, x, y);
                [point(x1, y1), point(x2, y2), point(x, y)].concat()
            }
            PathSegment::SmoothCurveTo { x2, y2, x, y, .. } => {
                next = resolve_point(abs, current, x, y);
                if follows_converted_arc {
                    // S after A has its first control at the current point.
                    // The newly written C must not make S reflect its control.
                    cmd = 'C';
                    same_commands = false;
                    let first = if abs {
                        point(current.x, current.y)
                    } else {
                        [0.0, 0.0]
                    };
                    [first, point(x2, y2), point(x, y)].concat()
                } else {
                    [point(x2, y2), point(x, y)].concat()
                }
            }
            PathSegment::Quadratic { x1, y1, x, y, .. } => {
                next = resolve_point(abs, current, x, y);
                [point(x1, y1), point(x, y)].concat()
            }
            PathSegment::EllipticalArc {
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
                ..
            } => {
                next = resolve_point(abs, current, x, y);
                if axis_aligned(t)
                    && ((t.a - t.d).abs() < 1e-10
                        || x_axis_rotation.rem_euclid(180.0).abs() < 1e-10)
                {
                    let p = point(x, y);
                    vec![
                        rx * t.a,
                        ry * t.d,
                        x_axis_rotation,
                        f64::from(u8::from(large_arc)),
                        f64::from(u8::from(sweep)),
                        p[0],
                        p[1],
                    ]
                } else {
                    same_commands = false;
                    for cubic in arc_to_cubic_segments(
                        current,
                        next,
                        rx,
                        ry,
                        x_axis_rotation,
                        large_arc,
                        sweep,
                    ) {
                        let base = t.apply(cubic.from);
                        let mapped =
                            [cubic.control_a, cubic.control_b, cubic.to].map(|p| t.apply(p));
                        let args: Vec<_> = mapped
                            .into_iter()
                            .flat_map(|p| {
                                if abs {
                                    [p.x, p.y]
                                } else {
                                    [p.x - base.x, p.y - base.y]
                                }
                            })
                            .map(svg_number)
                            .collect();
                        commands.push(format!("{}{}", if abs { 'C' } else { 'c' }, args.join(" ")));
                    }
                    current = next;
                    converted_arc = true;
                    continue;
                }
            }
            PathSegment::ClosePath { .. } => {
                next = start;
                Vec::new()
            }
        };
        if matches!(segment, PathSegment::MoveTo { .. }) {
            start = next;
        }
        current = next;
        let letter = if abs { cmd } else { cmd.to_ascii_lowercase() };
        commands.push(format!(
            "{letter}{}",
            args.iter()
                .copied()
                .map(svg_number)
                .collect::<Vec<_>>()
                .join(" ")
        ));
        values.append(&mut args);
    }
    if same_commands && number_spans(source).len() == values.len() {
        replace_numbers(source, &values)
    } else {
        Ok(commands.join(" "))
    }
}
