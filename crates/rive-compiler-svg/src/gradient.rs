//! SVG paint servers resolved into native Rive gradient coordinates and stops.
use super::*;
use nuxie_scene_compiler::portable_math::PortableMath;
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorGradient {
    pub radial: bool,
    pub start_x: f64,
    pub start_y: f64,
    pub end_x: f64,
    pub end_y: f64,
    pub stops: Vec<VectorGradientStop>,
}

impl VectorGradient {
    /// Move viewport paint coordinates into an authored shape's local box.
    pub fn translated(&self, x: f64, y: f64) -> Self {
        Self {
            start_x: self.start_x + x,
            start_y: self.start_y + y,
            end_x: self.end_x + x,
            end_y: self.end_y + y,
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorGradientStop {
    pub color: u32,
    pub position: f64,
}

#[derive(Clone, Debug)]
struct Definition {
    radial: bool,
    attrs: HashMap<String, String>,
    stops: Vec<HashMap<String, String>>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Library(HashMap<String, Definition>);

/// Every gradient the drawing defines, held to the import's caps when
/// `capped` ([`super::editable::WalkOptions::capped`]).
pub(crate) fn collect<'a, N: SvgElement<'a>>(
    root: N,
    capped: bool,
) -> Result<Arc<Library>, SvgRefusal<'a, N>> {
    let mut library = Library::default();
    let mut stack = vec![(root, 0)];
    let mut count = 0;
    while let Some((node, depth)) = stack.pop() {
        count += 1;
        if capped && (count > 8192 || depth > 64) {
            return Err(refuse(node, None, SvgUnsupported::Complexity));
        }
        if matches!(node.name(), "metadata" | "title" | "desc") {
            continue;
        }
        if matches!(node.name(), "linearGradient" | "radialGradient") {
            let attrs: HashMap<_, _> = node
                .attrs()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            for (key, _) in node.attrs() {
                if !matches!(
                    key,
                    "id" | "href"
                        | "xlink:href"
                        | "gradientUnits"
                        | "gradientTransform"
                        | "spreadMethod"
                        | "x1"
                        | "y1"
                        | "x2"
                        | "y2"
                        | "cx"
                        | "cy"
                        | "r"
                        | "fx"
                        | "fy"
                        | "fr"
                        | "color"
                ) {
                    return Err(refuse(node, Some(key), SvgUnsupported::Attribute));
                }
            }
            let mut stops = Vec::new();
            for stop in node.elements() {
                if stop.name() != "stop" {
                    return Err(refuse(stop, None, SvgUnsupported::Element));
                }
                if stop.elements().next().is_some() {
                    return Err(refuse(stop, None, SvgUnsupported::Element));
                }
                let mut attrs: HashMap<String, String> = stop
                    .attrs()
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect();
                for (key, _) in stop.attrs() {
                    if !matches!(
                        key,
                        "id" | "offset" | "stop-color" | "stop-opacity" | "color" | "style"
                    ) {
                        return Err(refuse(stop, Some(key), SvgUnsupported::Attribute));
                    }
                }
                for (key, value) in parse_inline_style(stop.attr("style")) {
                    if !matches!(key, "stop-color" | "stop-opacity" | "color") {
                        return Err(refuse(stop, Some("style"), SvgUnsupported::Attribute));
                    }
                    attrs.insert(key.into(), value.into());
                }
                stops.push(attrs);
                if stops.len() > 4096 {
                    return Err(refuse(stop, None, SvgUnsupported::Complexity));
                }
            }
            if let Some(id) = node.attr("id") {
                if library
                    .0
                    .insert(
                        id.to_owned(),
                        Definition {
                            radial: node.name() == "radialGradient",
                            attrs,
                            stops,
                        },
                    )
                    .is_some()
                {
                    return Err(refuse(
                        node,
                        Some("id"),
                        SvgUnsupported::Paint(
                            "duplicate gradient id; give each paint server a unique id",
                        ),
                    ));
                }
            }
        }
        stack.extend(node.elements().map(|child| (child, depth + 1)));
    }
    Ok(Arc::new(library))
}

pub(crate) fn server(value: &str) -> Option<String> {
    match Paint::from_str(value).ok()? {
        Paint::FuncIRI(id, _) => Some(id.strip_prefix('#').unwrap_or(id).to_owned()),
        _ => None,
    }
}

pub(crate) fn local_reference(value: &str) -> Option<String> {
    match Paint::from_str(value).ok()? {
        Paint::FuncIRI(id, None) => Some(id.strip_prefix('#').unwrap_or(id).to_owned()),
        _ => None,
    }
}

impl Library {
    fn definition(&self, id: &str) -> Option<Definition> {
        let mut ids = Vec::new();
        let mut chain = Vec::new();
        let mut at = id;
        loop {
            if ids.contains(&at) || ids.len() >= 32 {
                return None;
            }
            ids.push(at);
            let def = self.0.get(at)?;
            chain.push(def);
            let Some(href) = def
                .attrs
                .get("href")
                .or_else(|| def.attrs.get("xlink:href"))
            else {
                break;
            };
            at = href.strip_prefix('#')?;
        }
        let mut merged = chain.last()?.clone().clone();
        for def in chain.iter().rev().skip(1) {
            merged.radial = def.radial;
            merged.attrs.extend(def.attrs.clone());
            if !def.stops.is_empty() {
                merged.stops = def.stops.clone();
            }
        }
        Some(merged)
    }

    pub(crate) fn resolve<'a, N: SvgElement<'a>>(
        &self,
        id: &str,
        node: N,
        property: &'static str,
        contours: &[VectorContour],
        style: &SvgStyle,
        opacity: f64,
    ) -> Result<VectorGradient, SvgRefusal<'a, N>> {
        let def = self.definition(id).ok_or_else(|| paint(node, property))?;
        let failure = |message| refuse(node, Some(property), SvgUnsupported::Paint(message));
        let total = style.normalize.multiply(style.transform);
        let inverse = total
            .inverse()
            .map_err(|_| failure("singular gradient transform; use an invertible transform"))?;
        let bounds = bounds(contours, inverse);
        let attr = |key: &str, default: &str| {
            def.attrs
                .get(key)
                .map(String::as_str)
                .unwrap_or(default)
                .to_owned()
        };
        let units = attr("gradientUnits", "objectBoundingBox");
        let bbox = match units.as_str() {
            "objectBoundingBox" => true,
            "userSpaceOnUse" => false,
            _ => {
                return Err(failure(
                    "invalid gradientUnits; use objectBoundingBox or userSpaceOnUse",
                ));
            }
        };
        let mut matrix = total;
        if bbox {
            if bounds[2] <= bounds[0] || bounds[3] <= bounds[1] {
                return Err(failure(
                    "gradient needs a nonempty object bounding box; use userSpaceOnUse",
                ));
            }
            matrix = matrix.multiply(Matrix {
                a: bounds[2] - bounds[0],
                d: bounds[3] - bounds[1],
                e: bounds[0],
                f: bounds[1],
                ..Matrix::identity()
            });
        }
        let transform = Transform::from_str(&attr("gradientTransform", "matrix(1 0 0 1 0 0)"))
            .map_err(|_| failure("invalid gradientTransform; use an SVG transform"))?;
        matrix = matrix.multiply(Matrix::from_svg(transform));
        let coordinate =
            |key: &str, default: &str, axis: usize| -> Result<f64, SvgRefusal<'a, N>> {
                let text = attr(key, default);
                let reference = if bbox {
                    1.0
                } else if axis == 2 {
                    (style.viewport_width.powi(2) + style.viewport_height.powi(2)).sqrt()
                        / 2.0_f64.sqrt()
                } else if axis == 0 {
                    style.viewport_width
                } else {
                    style.viewport_height
                };
                length(&text, reference).ok_or_else(|| {
                    failure("invalid gradient coordinate; use numbers, pixels or percentages")
                })
            };
        let (start, end) = if def.radial {
            let cx = coordinate("cx", "50%", 0)?;
            let cy = coordinate("cy", "50%", 1)?;
            let fx = coordinate("fx", &attr("cx", "50%"), 0)?;
            let fy = coordinate("fy", &attr("cy", "50%"), 1)?;
            if (fx - cx).abs() > 1e-10
                || (fy - cy).abs() > 1e-10
                || coordinate("fr", "0", 2)? != 0.0
            {
                return Err(failure(
                    "off-center radial focal point has no Rive paint equivalent; center fx and fy on cx and cy and set fr to zero, or use an image element outside the SVG",
                ));
            }
            if matrix.stroke_scale().is_none() {
                return Err(failure(
                    "elliptical radial gradient needs native shape transforms; use a circular userSpaceOnUse gradient or an image element outside the SVG",
                ));
            }
            let r = coordinate("r", "50%", 2)?;
            if r < 0.0 {
                return Err(failure("invalid radial radius; use a nonnegative radius"));
            }
            (
                matrix.apply(Point { x: cx, y: cy }),
                matrix.apply(Point { x: cx + r, y: cy }),
            )
        } else {
            let start = Point {
                x: coordinate("x1", "0%", 0)?,
                y: coordinate("y1", "0%", 1)?,
            };
            let end = Point {
                x: coordinate("x2", "100%", 0)?,
                y: coordinate("y2", "0%", 1)?,
            };
            // A linear gradient is a scalar field. Under shear or unequal scale
            // its direction follows the inverse transpose, not the path vector.
            let v = Point {
                x: end.x - start.x,
                y: end.y - start.y,
            };
            let inv = matrix
                .inverse()
                .map_err(|_| failure("singular gradientTransform; use an invertible transform"))?;
            let normal = Point {
                x: inv.a * v.x + inv.b * v.y,
                y: inv.c * v.x + inv.d * v.y,
            };
            let denom = normal.x.powi(2) + normal.y.powi(2);
            let factor = if denom == 0.0 {
                0.0
            } else {
                (v.x.powi(2) + v.y.powi(2)) / denom
            };
            let start = matrix.apply(start);
            (
                start,
                Point {
                    x: start.x + normal.x * factor,
                    y: start.y + normal.y * factor,
                },
            )
        };
        let mut stops = Vec::new();
        let mut previous: f64 = 0.0;
        let gradient_color = parse_color_value(&attr("color", "currentColor"), style.color)
            .map_err(|_| paint(node, property))?;
        for stop in def.stops {
            let position = length(stop.get("offset").map(String::as_str).unwrap_or("0"), 1.0)
                .ok_or_else(|| failure("invalid gradient stop offset; use a number or percentage"))?
                .clamp(0.0, 1.0)
                .max(previous);
            previous = position;
            let color = stop
                .get("color")
                .map(|s| parse_color_value(s, gradient_color))
                .transpose()
                .map_err(|_| paint(node, property))?
                .unwrap_or(gradient_color);
            let color = parse_color_value(
                stop.get("stop-color")
                    .map(String::as_str)
                    .unwrap_or("black"),
                color,
            )
            .map_err(|_| paint(node, property))?;
            let alpha = length(
                stop.get("stop-opacity").map(String::as_str).unwrap_or("1"),
                1.0,
            )
            .ok_or_else(|| failure("invalid stop-opacity; use a number or percentage"))?
            .clamp(0.0, 1.0);
            stops.push(VectorGradientStop {
                color: apply_argb_opacity(color, alpha * opacity),
                position,
            });
        }
        if stops.is_empty() {
            stops.push(VectorGradientStop {
                color: 0,
                position: 0.0,
            });
        }
        if stops.len() == 1 {
            let color = stops[0].color;
            stops = vec![
                VectorGradientStop {
                    color,
                    position: 0.0,
                },
                VectorGradientStop {
                    color,
                    position: 1.0,
                },
            ];
        }
        let mut gradient = VectorGradient {
            radial: def.radial,
            start_x: start.x,
            start_y: start.y,
            end_x: end.x,
            end_y: end.y,
            stops,
        };
        if (end.x - start.x).portable_hypot(end.y - start.y) <= 1e-12 {
            let color = gradient.stops.last().unwrap().color;
            gradient.end_x = start.x + 1.0;
            gradient.stops = vec![
                VectorGradientStop {
                    color,
                    position: 0.0,
                },
                VectorGradientStop {
                    color,
                    position: 1.0,
                },
            ];
        }
        let spread = attr("spreadMethod", "pad");
        if !matches!(spread.as_str(), "pad" | "repeat" | "reflect") {
            return Err(failure("invalid spreadMethod; use pad, repeat or reflect"));
        }
        if spread != "pad" {
            gradient.spread(contours,&spread).map_err(|_| failure("gradient spread exceeds the path complexity limit; reduce repeats or use an image element outside the SVG"))?;
        }
        // Each end held to what the scene stores (`held_f32`); only one
        // that is no number is refused.
        let mut whole = true;
        for v in [
            &mut gradient.start_x,
            &mut gradient.start_y,
            &mut gradient.end_x,
            &mut gradient.end_y,
        ] {
            match held_f32(*v) {
                Some(held) => *v = f64::from(held),
                None => whole = false,
            }
        }
        if !whole {
            return Err(refuse(
                node,
                Some(property),
                SvgUnsupported::NonfiniteCoordinates,
            ));
        }
        Ok(gradient)
    }
}

fn length(text: &str, reference: f64) -> Option<f64> {
    let text = text.trim();
    let value = if let Some(percent) = text.strip_suffix('%') {
        read_number(percent.trim())? * reference / 100.0
    } else {
        parse_length(text)?
    };
    held_f32(value).map(f64::from)
}

impl VectorGradient {
    fn spread(&mut self, contours: &[VectorContour], mode: &str) -> Result<(), ()> {
        let b = bounds(contours, Matrix::identity());
        let dx = self.end_x - self.start_x;
        let dy = self.end_y - self.start_y;
        let squared = dx * dx + dy * dy;
        let t = |x: f64, y: f64| {
            if self.radial {
                (x - self.start_x).portable_hypot(y - self.start_y) / squared.sqrt()
            } else {
                ((x - self.start_x) * dx + (y - self.start_y) * dy) / squared
            }
        };
        let values = [t(b[0], b[1]), t(b[2], b[1]), t(b[0], b[3]), t(b[2], b[3])];
        let first = if self.radial {
            0.0
        } else {
            values.into_iter().fold(0.0, f64::min).floor()
        };
        let last = values.into_iter().fold(1.0, f64::max).ceil();
        let cycles = last - first;
        if cycles * (self.stops.len() + 2) as f64 > 4096.0 {
            return Err(());
        }
        let mut stops = self.stops.clone();
        if stops[0].position > 0.0 {
            stops.insert(
                0,
                VectorGradientStop {
                    color: stops[0].color,
                    position: 0.0,
                },
            );
        }
        if stops.last().unwrap().position < 1.0 {
            stops.push(VectorGradientStop {
                color: stops.last().unwrap().color,
                position: 1.0,
            });
        }
        self.stops.clear();
        for cycle in first as i64..last as i64 {
            let reflected = mode == "reflect" && cycle.rem_euclid(2) == 1;
            let ordered: Vec<_> = if reflected {
                stops.iter().rev().collect()
            } else {
                stops.iter().collect()
            };
            for stop in ordered {
                self.stops.push(VectorGradientStop {
                    color: stop.color,
                    position: (cycle as f64
                        + if reflected {
                            1.0 - stop.position
                        } else {
                            stop.position
                        }
                        - first)
                        / cycles,
                });
            }
        }
        self.end_x = self.start_x + dx * last;
        self.end_y = self.start_y + dy * last;
        self.start_x += dx * first;
        self.start_y += dy * first;
        Ok(())
    }
}

/// Exact cubic bounds in the coordinate system of the requested paint.
pub(crate) fn bounds(contours: &[VectorContour], matrix: Matrix) -> [f64; 4] {
    let mut result = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut include = |p: Point| {
        result[0] = result[0].min(p.x);
        result[1] = result[1].min(p.y);
        result[2] = result[2].max(p.x);
        result[3] = result[3].max(p.y);
    };
    for contour in contours {
        for v in &contour.vertices {
            include(matrix.apply(Point { x: v.x, y: v.y }));
        }
        let pairs = contour
            .vertices
            .windows(2)
            .map(|p| (p[0], p[1]))
            .chain(if contour.closed {
                contour
                    .vertices
                    .last()
                    .zip(contour.vertices.first())
                    .map(|(a, b)| (*a, *b))
            } else {
                None
            });
        for (a, b) in pairs {
            let points = [
                matrix.apply(Point { x: a.x, y: a.y }),
                matrix.apply(Point {
                    x: a.x + a.out_rotation.portable_cos() * a.out_distance,
                    y: a.y + a.out_rotation.portable_sin() * a.out_distance,
                }),
                matrix.apply(Point {
                    x: b.x + b.in_rotation.portable_cos() * b.in_distance,
                    y: b.y + b.in_rotation.portable_sin() * b.in_distance,
                }),
                matrix.apply(Point { x: b.x, y: b.y }),
            ];
            for axis in 0..2 {
                let p = points.map(|p| if axis == 0 { p.x } else { p.y });
                let a = -p[0] + 3.0 * p[1] - 3.0 * p[2] + p[3];
                let b = 2.0 * (p[0] - 2.0 * p[1] + p[2]);
                let c = p[1] - p[0];
                let roots = if a.abs() < 1e-12 {
                    vec![-c / b]
                } else {
                    let d = b * b - 4.0 * a * c;
                    if d < 0.0 {
                        vec![]
                    } else {
                        vec![(-b + d.sqrt()) / (2.0 * a), (-b - d.sqrt()) / (2.0 * a)]
                    }
                };
                for t in roots.into_iter().filter(|t| *t > 0.0 && *t < 1.0) {
                    let u = 1.0 - t;
                    include(Point {
                        x: u * u * u * points[0].x
                            + 3.0 * u * u * t * points[1].x
                            + 3.0 * u * t * t * points[2].x
                            + t * t * t * points[3].x,
                        y: u * u * u * points[0].y
                            + 3.0 * u * u * t * points[1].y
                            + 3.0 * u * t * t * points[2].y
                            + t * t * t * points[3].y,
                    });
                }
            }
        }
    }
    result
}
