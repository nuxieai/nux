//! Bake container alpha only when its paints have provably disjoint coverage.
use super::*;

pub(crate) fn apply<'a, N: SvgElement<'a>>(
    layer: &mut SvgLayer<N>,
    alpha: f64,
) -> Result<(), SvgRefusal<'a, N>> {
    if alpha >= 1.0 {
        return Ok(());
    }
    let mut boxes = Vec::new();
    let mut stack = vec![&*layer];
    while let Some(part) = stack.pop() {
        if let Some(shape) = &part.shape {
            let visible = |gradient: &Option<VectorGradient>, color: u32| {
                gradient.as_ref().map_or(color >> 24 != 0, |g| {
                    g.stops.iter().any(|s| s.color >> 24 != 0)
                })
            };
            let fill = shape
                .fill
                .is_some_and(|p| visible(&shape.fill_gradient, p.color));
            let stroke = shape
                .stroke
                .is_some_and(|p| visible(&shape.stroke_gradient, p.color));
            if fill && stroke {
                return Err(refuse(
                    layer.node,
                    Some("opacity"),
                    SvgUnsupported::GroupOpacity,
                ));
            }
            if fill || stroke {
                let mut bounds = gradient::bounds(&shape.contours, Matrix::identity());
                // Rive and SVG's default miter limit is four. This conservative
                // pad also covers caps and renderer AA beyond the path bounds.
                let pad = shape.stroke.map_or(0.0, |s| s.width * 2.0) + 0.5;
                bounds[0] -= pad;
                bounds[1] -= pad;
                bounds[2] += pad;
                bounds[3] += pad;
                if boxes.iter().any(|b: &[f64; 4]| {
                    bounds[0] < b[2] && bounds[2] > b[0] && bounds[1] < b[3] && bounds[3] > b[1]
                }) {
                    return Err(refuse(
                        layer.node,
                        Some("opacity"),
                        SvgUnsupported::GroupOpacity,
                    ));
                }
                boxes.push(bounds);
            }
        }
        stack.extend(part.children.iter());
    }
    fn bake<N>(layer: &mut SvgLayer<N>, alpha: f64) {
        layer.baked_container_opacity = true;
        layer.fill_color = layer
            .fill_color
            .map(|color| apply_argb_opacity(color, alpha));
        layer.stroke_color = layer
            .stroke_color
            .map(|color| apply_argb_opacity(color, alpha));
        if let Some(shape) = &mut layer.shape {
            if let Some(fill) = &mut shape.fill {
                fill.color = apply_argb_opacity(fill.color, alpha);
            }
            if let Some(stroke) = &mut shape.stroke {
                stroke.color = apply_argb_opacity(stroke.color, alpha);
            }
            for gradient in [&mut shape.fill_gradient, &mut shape.stroke_gradient]
                .into_iter()
                .flatten()
            {
                for stop in &mut gradient.stops {
                    stop.color = apply_argb_opacity(stop.color, alpha);
                }
            }
        }
        for child in &mut layer.children {
            bake(child, alpha);
        }
    }
    bake(layer, alpha);
    Ok(())
}
