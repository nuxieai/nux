//! Geometric clip paths and binary masks lower to existing Rive ClippingShape objects.
use super::*;
use std::collections::HashMap;

pub(crate) fn apply<'a, N: SvgElement<'a>>(
    layer: &mut SvgLayer<N>,
    style: &SvgStyle,
    normalize: Matrix,
    depth: usize,
    budget: &mut usize,
    refs: &HashMap<String, N>,
) -> Result<(), SvgRefusal<'a, N>> {
    for (id, mask) in [(&style.clip_path, false), (&style.mask, true)] {
        let Some(id) = id else {
            continue;
        };
        let name = if mask { "mask" } else { "clip-path" };
        let target = refs
            .get(id)
            .copied()
            .filter(|n| n.name() == if mask { "mask" } else { "clipPath" })
            .ok_or_else(|| refuse(layer.node, Some(name), SvgUnsupported::Effect(name)))?;
        editable::validate_attributes(target, false)?;
        let owner = normalize.multiply(style.transform);
        let inverse = owner
            .inverse()
            .map_err(|_| refuse(layer.node, Some(name), SvgUnsupported::Transform))?;
        let contours = layer_contours(layer);
        let bounds = gradient::bounds(&contours, inverse);
        let units = target
            .attr(if mask {
                "maskContentUnits"
            } else {
                "clipPathUnits"
            })
            .unwrap_or("userSpaceOnUse");
        let bbox = match units {
            "objectBoundingBox" => true,
            "userSpaceOnUse" => false,
            _ => {
                return Err(refuse(
                    target,
                    None,
                    SvgUnsupported::Paint(
                        "invalid clip or mask units; use userSpaceOnUse or objectBoundingBox",
                    ),
                ));
            }
        };
        let mut source = resource_style(target, style)?;
        if bbox {
            source.transform = style.transform.multiply(Matrix {
                a: bounds[2] - bounds[0],
                d: bounds[3] - bounds[1],
                e: bounds[0],
                f: bounds[1],
                ..Matrix::identity()
            });
            source.viewport_width = 1.0;
            source.viewport_height = 1.0;
        } else {
            source.transform = style.transform;
            source.viewport_width = style.viewport_width;
            source.viewport_height = style.viewport_height;
        }
        source.normalize = normalize;
        source = derive_style(target, &source, false, false, false)?;
        if !mask {
            source.opacity = 1.0;
        }
        validate_container_opacity(target, &source)?;
        let mut shapes = Vec::new();
        for child in target.elements() {
            if let Some(child) =
                editable::import_layer(child, &source, normalize, depth + 1, budget, refs, !mask)?
            {
                collect_shapes(child, &mut shapes);
            }
        }
        // Rive's clip fill rule applies to the entire source. Requiring one
        // compound path avoids turning SVG's union of independent fill rules
        // into an even-odd or oppositely-wound overlap hole.
        if shapes.len() != 1 {
            return Err(refuse(
                target,
                None,
                SvgUnsupported::Paint(
                    "clip or binary mask needs one compound shape; combine its source shapes into one path before export",
                ),
            ));
        }
        let shape = shapes.pop().unwrap();
        if !shape.clips.is_empty() {
            return Err(refuse(
                target,
                None,
                SvgUnsupported::Paint(
                    "nested clip sources need path intersections; combine the source into one path before export",
                ),
            ));
        }
        if mask {
            let inline = parse_inline_style(target.attr("style"));
            let kind = presentation_value(target, &inline, "mask-type").unwrap_or("luminance");
            if !matches!(kind, "alpha" | "luminance") {
                return Err(refuse(
                    target,
                    Some("mask-type"),
                    SvgUnsupported::Paint("invalid mask-type; use alpha or luminance"),
                ));
            }
            let solid = shape.fill.is_some_and(|paint| paint.color >> 24 == 255)
                && shape.stroke.is_none()
                && shape
                    .fill_gradient
                    .as_ref()
                    .is_none_or(|g| g.stops.iter().all(|s| s.color >> 24 == 255));
            let white = if let Some(gradient) = &shape.fill_gradient {
                gradient.stops.iter().all(|s| s.color == 0xffffffff)
            } else {
                shape.fill.is_some_and(|paint| paint.color == 0xffffffff)
            };
            if !solid || (kind == "luminance" && !white) {
                return Err(refuse(
                    target,
                    None,
                    SvgUnsupported::Paint(
                        "Rive has no soft-alpha or luminance mask compositor; use one opaque shape with mask-type alpha or solid white fill, or use an img outside the SVG",
                    ),
                ));
            }
        }
        attach(
            layer,
            VectorClip {
                fill_rule: shape.fill_rule,
                contours: shape.contours,
            },
            budget,
        )?;
        if mask {
            let units = target.attr("maskUnits").unwrap_or("objectBoundingBox");
            let region_bbox = match units {
                "objectBoundingBox" => true,
                "userSpaceOnUse" => false,
                _ => {
                    return Err(refuse(
                        target,
                        Some("maskUnits"),
                        SvgUnsupported::Paint(
                            "invalid maskUnits; use objectBoundingBox or userSpaceOnUse",
                        ),
                    ));
                }
            };
            let reference = |axis: usize| {
                if region_bbox {
                    1.0
                } else if axis == 0 {
                    style.viewport_width
                } else {
                    style.viewport_height
                }
            };
            let value = |key: &str, default: &str, axis: usize| {
                parse_svg_length(target.attr(key).unwrap_or(default), reference(axis)).ok_or_else(
                    || {
                        refuse(
                            target,
                            Some(if axis == 0 { "width" } else { "height" }),
                            SvgUnsupported::Length,
                        )
                    },
                )
            };
            let x = value("x", "-10%", 0)?;
            let y = value("y", "-10%", 1)?;
            let width = value("width", "120%", 0)?;
            let height = value("height", "120%", 1)?;
            if width <= 0.0 || height <= 0.0 {
                return Err(refuse(target, None, SvgUnsupported::ViewBox));
            }
            let matrix = if region_bbox {
                owner.multiply(Matrix {
                    a: bounds[2] - bounds[0],
                    d: bounds[3] - bounds[1],
                    e: bounds[0],
                    f: bounds[1],
                    ..Matrix::identity()
                })
            } else {
                owner
            };
            let contour = closed_polygon(
                &[
                    matrix.apply(Point { x, y }),
                    matrix.apply(Point { x: x + width, y }),
                    matrix.apply(Point {
                        x: x + width,
                        y: y + height,
                    }),
                    matrix.apply(Point { x, y: y + height }),
                ],
                Matrix::identity(),
            );
            attach(
                layer,
                VectorClip {
                    fill_rule: 0,
                    contours: vec![contour],
                },
                budget,
            )?;
        }
    }
    Ok(())
}

fn resource_style<'a, N: SvgElement<'a>>(
    target: N,
    parent: &SvgStyle,
) -> Result<SvgStyle, SvgRefusal<'a, N>> {
    let mut ancestors = Vec::new();
    let mut at = target.parent();
    while let Some(node) = at {
        if node.name() == "svg" {
            break;
        }
        if ancestors.len() > 64 {
            return Err(refuse(target, None, SvgUnsupported::Complexity));
        }
        ancestors.push(node);
        at = node.parent();
    }
    let mut style = parent.resources.as_deref().unwrap_or(parent).clone();
    style.transform = Matrix::identity();
    style.clip_path = None;
    style.mask = None;
    for ancestor in ancestors.into_iter().rev() {
        style = derive_style(ancestor, &style, false, false, false)?;
        style.transform = Matrix::identity();
        style.clip_path = None;
        style.mask = None;
    }
    style.resources = parent.resources.clone();
    Ok(style)
}
fn layer_contours<N>(layer: &SvgLayer<N>) -> Vec<VectorContour> {
    let mut contours = layer
        .shape
        .as_ref()
        .map_or(Vec::new(), |s| s.contours.clone());
    for child in &layer.children {
        contours.extend(layer_contours(child));
    }
    contours
}
fn collect_shapes<N>(layer: SvgLayer<N>, shapes: &mut Vec<VectorShape>) {
    if let Some(shape) = layer.shape {
        shapes.push(shape);
    }
    for child in layer.children {
        collect_shapes(child, shapes);
    }
}
fn attach<'a, N: SvgElement<'a>>(
    layer: &mut SvgLayer<N>,
    clip: VectorClip,
    budget: &mut usize,
) -> Result<(), SvgRefusal<'a, N>> {
    if let Some(shape) = &mut layer.shape {
        let count: usize = clip.contours.iter().map(|c| c.vertices.len()).sum();
        *budget += count + clip.contours.len() + 2;
        if *budget > 8192 {
            return Err(refuse(layer.node, None, SvgUnsupported::Complexity));
        }
        shape.clips.push(clip.clone());
    }
    for child in &mut layer.children {
        child.inherited_clip = true;
        attach(child, clip.clone(), budget)?;
    }
    Ok(())
}
