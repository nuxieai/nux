use std::borrow::Cow;
use std::cmp::Ordering;

use crate::ordinary_view_rule::{
    OrdinaryCornerRadii, OrdinaryFillColorInput, OrdinaryViewInput, ResolvedBorder,
    ResolvedBorderEdge, ResolvedBorderEdges, ResolvedBorderPattern,
};
use crate::{scene_view_base_color, SceneView, SceneViewBoxEdges, StackingSegment};

const DEFAULT_VIEW_WIDTH: f32 = 120.0;
const DEFAULT_VIEW_HEIGHT: f32 = 48.0;
const DEFAULT_DASH_LENGTH: f32 = 6.0;
const DEFAULT_DASH_GAP: f32 = 4.0;

fn normalize_dimension(value: Option<f32>, fallback: f32) -> f32 {
    value
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(fallback)
}

fn normalize_box_dimension(value: Option<f32>, fallback: f32) -> f32 {
    value
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(fallback)
}

fn uniform_border_width(border_width: &Option<SceneViewBoxEdges>) -> Option<f32> {
    let border_width = border_width.as_ref()?;
    let values = [
        border_width.top.unwrap_or(0.0).max(0.0),
        border_width.right.unwrap_or(0.0).max(0.0),
        border_width.bottom.unwrap_or(0.0).max(0.0),
        border_width.left.unwrap_or(0.0).max(0.0),
    ];
    let first = values[0];
    if first <= 0.0 || !first.is_finite() {
        return None;
    }
    values
        .iter()
        .all(|value| (*value - first).abs() < f32::EPSILON)
        .then_some(first)
}

fn resolved_scene_view_border(scene_view: &SceneView, base_color: u32) -> ResolvedBorder {
    let fallback_color = scene_view.border_color.unwrap_or(base_color);
    let widths = scene_view.border_width.as_ref();
    let colors = scene_view.border_colors.as_ref();
    let patterns = scene_view.border_patterns.as_ref();
    if colors.is_some()
        || patterns.is_some()
        || (widths.is_some() && uniform_border_width(&scene_view.border_width).is_none())
    {
        let legacy_pattern = (patterns.is_none() && scene_view.stroke_dashed.unwrap_or(false))
            .then(|| ResolvedBorderPattern::Dash {
                target_on: normalize_dimension(scene_view.stroke_dash_length, DEFAULT_DASH_LENGTH),
                target_off: normalize_dimension(scene_view.stroke_dash_gap, DEFAULT_DASH_GAP),
                round_cap: scene_view.stroke_dash_round_cap.unwrap_or(false),
            });
        let edge = |width: Option<f32>,
                    color: Option<u32>,
                    pattern: Option<crate::SceneViewDashPattern>| {
            width
                .filter(|width| width.is_finite() && *width > 0.0)
                .map(|width| ResolvedBorderEdge {
                    width,
                    color: color.unwrap_or(fallback_color),
                    pattern: pattern
                        .map(|pattern| ResolvedBorderPattern::Dash {
                            target_on: normalize_dimension(
                                Some(pattern.target_on),
                                DEFAULT_DASH_LENGTH,
                            ),
                            target_off: normalize_dimension(
                                Some(pattern.target_off),
                                DEFAULT_DASH_GAP,
                            ),
                            round_cap: pattern.round_cap,
                        })
                        .or(legacy_pattern)
                        .unwrap_or(ResolvedBorderPattern::Solid),
                })
        };
        let edges = ResolvedBorderEdges {
            top: edge(
                widths.and_then(|widths| widths.top),
                colors.and_then(|colors| colors.top),
                patterns.and_then(|patterns| patterns.top),
            ),
            right: edge(
                widths.and_then(|widths| widths.right),
                colors.and_then(|colors| colors.right),
                patterns.and_then(|patterns| patterns.right),
            ),
            bottom: edge(
                widths.and_then(|widths| widths.bottom),
                colors.and_then(|colors| colors.bottom),
                patterns.and_then(|patterns| patterns.bottom),
            ),
            left: edge(
                widths.and_then(|widths| widths.left),
                colors.and_then(|colors| colors.left),
                patterns.and_then(|patterns| patterns.left),
            ),
        };
        return ResolvedBorder::Edges(edges);
    }
    match uniform_border_width(&scene_view.border_width) {
        None => ResolvedBorder::Absent,
        Some(width) => ResolvedBorder::Stroke {
            width,
            color: fallback_color,
            pattern: if scene_view.stroke_dashed.unwrap_or(false) {
                ResolvedBorderPattern::Dash {
                    target_on: normalize_dimension(
                        scene_view.stroke_dash_length,
                        DEFAULT_DASH_LENGTH,
                    ),
                    target_off: normalize_dimension(scene_view.stroke_dash_gap, DEFAULT_DASH_GAP),
                    round_cap: scene_view.stroke_dash_round_cap.unwrap_or(false),
                }
            } else {
                ResolvedBorderPattern::Solid
            },
        },
    }
}

/// Resolves the document-shaped scene view into the complete transient input
/// consumed by the ordinary-view mount rule.
pub fn ordinary_view_input(scene_view: &SceneView) -> OrdinaryViewInput<'_> {
    let base_color = scene_view_base_color(scene_view.color, scene_view.color_fallback.as_deref());
    let border = resolved_scene_view_border(scene_view, base_color);

    OrdinaryViewInput {
        focusable: scene_view.focusable,
        node_id: &scene_view.node_id,
        artboard_id: &scene_view.artboard_id,
        name: &scene_view.name,
        x: scene_view.runtime_x.unwrap_or(scene_view.x),
        y: scene_view.runtime_y.unwrap_or(scene_view.y),
        x_binding: scene_view.x_binding,
        y_binding: scene_view.y_binding,
        width: normalize_box_dimension(Some(scene_view.width), DEFAULT_VIEW_WIDTH),
        height: normalize_box_dimension(Some(scene_view.height), DEFAULT_VIEW_HEIGHT),
        rotation: scene_view.rotation,
        scale_x: scene_view.scale_x,
        scale_y: scene_view.scale_y,
        opacity: scene_view.opacity,
        border,
        corner_radii: scene_view
            .border_radius
            .as_ref()
            .map(|radii| OrdinaryCornerRadii {
                top_left: radii.top_left.unwrap_or(0.0),
                top_right: radii.top_right.unwrap_or(0.0),
                bottom_right: radii.bottom_right.unwrap_or(0.0),
                bottom_left: radii.bottom_left.unwrap_or(0.0),
            }),
        fill_color: OrdinaryFillColorInput {
            background_color: scene_view.background_color,
            color: scene_view.color,
            color_fallback: scene_view.color_fallback.as_deref(),
        },
        background_gradient: scene_view.background_gradient.as_ref(),
        vector_geometry: scene_view.vector_geometry.as_ref(),
        box_shadows: &scene_view.box_shadows,
    }
}

/// Returns a lowered path with its terminal paint-order segment, or the
/// serialized z-index compatibility path for views materialized without
/// lowering.
pub fn effective_stacking_path(
    stacking_path: &[StackingSegment],
    z_index: Option<f64>,
    paint_order: Option<usize>,
) -> Cow<'_, [StackingSegment]> {
    if let Some(paint_order) = paint_order {
        let mut effective_path = Vec::with_capacity(stacking_path.len() + 1);
        effective_path.extend_from_slice(stacking_path);
        effective_path.push(StackingSegment {
            z: 0.0,
            seq: paint_order,
        });
        Cow::Owned(effective_path)
    } else if let Some(z_index) = z_index {
        Cow::Owned(vec![StackingSegment { z: z_index, seq: 0 }])
    } else {
        Cow::Borrowed(&[])
    }
}

/// Compares hierarchical stacking paths element-wise with implicit zero
/// padding for the shorter path.
///
/// Known accepted deviation: zero padding puts a negative authored child such
/// as `[10, -1]` below its `[10]` container background. CSS would place it
/// above the background but below content; the shared ordering deliberately
/// keeps the simpler padding rule.
///
/// Segment z levels compare via IEEE `total_cmp` so malformed paths carrying
/// `NaN` still yield the total order every `sort_by` caller requires. Signed
/// zero is normalized before that comparison, then context-root paint order
/// disambiguates equal-z sibling contexts. Default padding is safe because
/// compare-time keys end in a unique terminal segment, so two distinct
/// lowered views always differ at or before the shorter key's terminal.
pub fn compare_stacking_paths(a: &[StackingSegment], b: &[StackingSegment]) -> Ordering {
    for index in 0..a.len().max(b.len()) {
        let left = a.get(index).copied().unwrap_or_default();
        let right = b.get(index).copied().unwrap_or_default();
        let left_z = if left.z == 0.0 { 0.0 } else { left.z };
        let right_z = if right.z == 0.0 { 0.0 } else { right.z };
        let ordering = left_z
            .total_cmp(&right_z)
            .then_with(|| left.seq.cmp(&right.seq));
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

/// Returns visible views in their canonical runtime emission order.
pub fn ordered_visible_scene_views(scene_views: &[SceneView]) -> Vec<&SceneView> {
    let mut ordered = scene_views
        .iter()
        .filter(|scene_view| scene_view.visible != Some(false))
        .collect::<Vec<_>>();
    ordered.sort_by(|left, right| {
        left.artboard_id
            .cmp(&right.artboard_id)
            .then_with(|| {
                let left_path =
                    effective_stacking_path(&left.stacking_path, left.z_index, left.paint_order);
                let right_path =
                    effective_stacking_path(&right.stacking_path, right.z_index, right.paint_order);
                compare_stacking_paths(&right_path, &left_path)
            })
            .then_with(|| {
                right
                    .paint_order
                    .unwrap_or(0)
                    .cmp(&left.paint_order.unwrap_or(0))
            })
            .then_with(|| right.node_id.cmp(&left.node_id))
    });
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ordinary_view_rule::{
        OrdinaryFillColorInput, ResolvedBorder, ResolvedBorderPattern,
    };
    use crate::{SceneViewBoxEdges, SceneViewCornerRadii};

    fn segment(z: f64, seq: usize) -> StackingSegment {
        StackingSegment { z, seq }
    }

    #[test]
    fn ordinary_input_preserves_document_view_defaults_and_border_semantics() {
        let view = SceneView {
            node_id: "card".to_string(),
            artboard_id: "screen".to_string(),
            name: "Card".to_string(),
            x: 10.0,
            y: 20.0,
            width: f32::NAN,
            height: -1.0,
            color_fallback: Some("text".to_string()),
            border_width: Some(SceneViewBoxEdges {
                top: Some(4.0),
                right: Some(4.0),
                bottom: Some(4.0),
                left: Some(4.0),
            }),
            border_radius: Some(SceneViewCornerRadii {
                top_left: Some(10.0),
                top_right: None,
                bottom_right: Some(f32::NAN),
                bottom_left: Some(-3.0),
            }),
            stroke_dashed: Some(true),
            stroke_dash_length: Some(f32::INFINITY),
            stroke_dash_gap: Some(0.0),
            ..SceneView::default()
        };

        let input = ordinary_view_input(&view);
        assert_eq!(input.node_id, "card");
        assert_eq!(input.artboard_id, "screen");
        assert_eq!(input.name, "Card");
        assert_eq!((input.x, input.y), (10.0, 20.0));
        assert_eq!((input.width, input.height), (120.0, 48.0));
        assert_eq!(
            (input.rotation, input.scale_x, input.scale_y),
            (None, None, None)
        );
        assert_eq!(input.opacity, None);
        assert_eq!(
            input.border,
            ResolvedBorder::Stroke {
                width: 4.0,
                color: 0xffff_ffff,
                pattern: ResolvedBorderPattern::Dash {
                    target_on: 6.0,
                    target_off: 4.0,
                    round_cap: false,
                },
            }
        );
        let radii = input.corner_radii.expect("authored radii remain present");
        assert_eq!(radii.top_left, 10.0);
        assert_eq!(radii.top_right, 0.0);
        assert!(radii.bottom_right.is_nan());
        assert_eq!(radii.bottom_left, -3.0);
        assert_eq!(
            input.fill_color,
            OrdinaryFillColorInput {
                background_color: None,
                color: None,
                color_fallback: Some("text"),
            }
        );
    }

    #[test]
    fn ordinary_input_preserves_explicit_zero_box_dimensions() {
        let view = SceneView {
            node_id: "collapsed".to_string(),
            artboard_id: "screen".to_string(),
            name: "Collapsed".to_string(),
            width: 0.0,
            height: 0.0,
            ..SceneView::default()
        };

        let input = ordinary_view_input(&view);
        assert_eq!((input.width, input.height), (0.0, 0.0));
    }

    #[test]
    fn compatibility_scene_view_preserves_a_nonuniform_dash_pattern_as_edge_paths() {
        let view = SceneView {
            node_id: "side-dash".to_string(),
            artboard_id: "screen".to_string(),
            name: "Side dash".to_string(),
            width: 100.0,
            height: 80.0,
            border_width: Some(SceneViewBoxEdges {
                top: Some(2.0),
                right: Some(1.0),
                bottom: Some(2.0),
                left: Some(1.0),
            }),
            stroke_dashed: Some(true),
            ..SceneView::default()
        };

        let ResolvedBorder::Edges(edges) = ordinary_view_input(&view).border else {
            panic!("nonuniform dashed border must use explicit edge paths");
        };
        for side in [edges.top, edges.right, edges.bottom, edges.left] {
            let edge = side.expect("all four edges");
            assert_eq!(
                edge.pattern,
                ResolvedBorderPattern::Dash {
                    target_on: 6.0,
                    target_off: 4.0,
                    round_cap: false,
                }
            );
        }
    }

    #[test]
    fn visible_views_follow_artboard_z_index_and_node_id_order() {
        fn view(artboard_id: &str, node_id: &str, z_index: Option<f64>) -> SceneView {
            SceneView {
                artboard_id: artboard_id.to_string(),
                node_id: node_id.to_string(),
                z_index,
                ..SceneView::default()
            }
        }

        let mut hidden = view("a", "hidden", Some(100.0));
        hidden.visible = Some(false);
        let views = vec![
            view("b", "last-artboard", Some(100.0)),
            view("a", "same-z-a", Some(1.0)),
            hidden,
            view("a", "same-z-c", Some(1.0)),
            view("a", "highest-z", Some(2.0)),
            view("a", "default-z", None),
        ];

        assert_eq!(
            ordered_visible_scene_views(&views)
                .into_iter()
                .map(|view| view.node_id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "highest-z",
                "same-z-c",
                "same-z-a",
                "default-z",
                "last-artboard",
            ]
        );
    }

    #[test]
    fn stacking_paths_zero_pad_and_totally_order_nan_elements() {
        assert_eq!(
            compare_stacking_paths(&[segment(10.0, 0)], &[segment(10.0, 0), segment(1.0, 1)],),
            Ordering::Less,
        );
        assert_eq!(
            compare_stacking_paths(&[segment(10.0, 0), segment(1.0, 1)], &[segment(5.0, 2)]),
            Ordering::Greater,
        );
        assert_eq!(
            compare_stacking_paths(&[segment(5.0, 0)], &[segment(10.0, 0)]),
            Ordering::Less,
        );
        assert_eq!(compare_stacking_paths(&[], &[]), Ordering::Equal);
        assert_eq!(
            compare_stacking_paths(&[segment(10.0, 0), segment(-1.0, 1)], &[segment(10.0, 0)],),
            Ordering::Less,
        );
        // NaN elements take IEEE total_cmp's fixed position (above all finite
        // values) instead of comparing equal-and-skipped, which would break
        // transitivity: [NaN,1] < [4,2] < [5,0] < [NaN,1] must not cycle.
        assert_eq!(
            compare_stacking_paths(
                &[segment(f64::NAN, 0), segment(1.0, 1)],
                &[segment(4.0, 0), segment(2.0, 1)],
            ),
            Ordering::Greater,
        );
        assert_eq!(
            compare_stacking_paths(
                &[segment(5.0, 0), segment(0.0, 1)],
                &[segment(f64::NAN, 0), segment(1.0, 1)],
            ),
            Ordering::Less,
        );
        assert_eq!(
            compare_stacking_paths(
                &[segment(f64::NAN, 0), segment(1.0, 1)],
                &[segment(f64::NAN, 0), segment(1.0, 1)],
            ),
            Ordering::Equal,
        );
    }

    #[test]
    fn equal_z_contexts_compare_by_sequence_and_normalize_signed_zero() {
        assert_eq!(
            compare_stacking_paths(&[segment(-0.0, 1)], &[segment(0.0, 1)]),
            Ordering::Equal,
        );
        assert_eq!(
            compare_stacking_paths(&[segment(10.0, 1)], &[segment(10.0, 2)]),
            Ordering::Less,
        );
        assert_eq!(
            compare_stacking_paths(&[segment(-0.0, 1)], &[segment(0.0, 2)]),
            Ordering::Less,
        );

        let negative_zero_fallback = effective_stacking_path(&[], Some(-0.0), None);
        let positive_zero_fallback = effective_stacking_path(&[], Some(0.0), None);
        assert_eq!(
            compare_stacking_paths(&negative_zero_fallback, &positive_zero_fallback),
            Ordering::Equal,
        );
    }

    #[test]
    fn terminal_segments_keep_zero_z_contexts_in_document_order() {
        // A, B(z:0), C: B's context-root sequence sits between A and C, so
        // front-to-back remains C, B, A without a caller-level tie.
        let views = vec![
            SceneView {
                artboard_id: "screen".into(),
                node_id: "a".into(),
                paint_order: Some(0),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "b-zero".into(),
                z_index: Some(0.0),
                stacking_path: vec![segment(0.0, 1)],
                paint_order: Some(1),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "c".into(),
                paint_order: Some(2),
                ..SceneView::default()
            },
        ];
        assert_eq!(
            ordered_visible_scene_views(&views)
                .into_iter()
                .map(|view| view.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["c", "b-zero", "a"],
        );
    }

    #[test]
    fn zero_z_context_with_positive_z_child_remains_atomic_below_later_sibling() {
        let views = vec![
            SceneView {
                artboard_id: "screen".into(),
                node_id: "container-a".into(),
                z_index: Some(0.0),
                stacking_path: vec![segment(0.0, 0)],
                paint_order: Some(0),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "a-authored-child".into(),
                z_index: Some(1.0),
                stacking_path: vec![segment(0.0, 0), segment(1.0, 1)],
                paint_order: Some(1),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "later-sibling-b".into(),
                paint_order: Some(2),
                ..SceneView::default()
            },
        ];

        let container_path =
            effective_stacking_path(&views[0].stacking_path, views[0].z_index, Some(0));
        let child_path =
            effective_stacking_path(&views[1].stacking_path, views[1].z_index, Some(1));
        let sibling_path =
            effective_stacking_path(&views[2].stacking_path, views[2].z_index, Some(2));
        assert!(matches!(&container_path, Cow::Owned(_)));
        assert_eq!(container_path.as_ref(), [segment(0.0, 0), segment(0.0, 0)],);
        assert_eq!(
            child_path.as_ref(),
            [segment(0.0, 0), segment(1.0, 1), segment(0.0, 1)],
        );
        assert_eq!(sibling_path.as_ref(), [segment(0.0, 2)]);
        assert_eq!(
            compare_stacking_paths(&container_path, &child_path),
            Ordering::Less,
        );
        assert_eq!(
            compare_stacking_paths(&child_path, &sibling_path),
            Ordering::Less,
        );
        assert_eq!(
            compare_stacking_paths(&container_path, &sibling_path),
            Ordering::Less,
        );

        assert_eq!(
            ordered_visible_scene_views(&views)
                .into_iter()
                .map(|view| view.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["later-sibling-b", "a-authored-child", "container-a"],
        );
    }

    #[test]
    fn flattened_descendants_emit_before_parents_for_reverse_runtime_paint() {
        let views = vec![
            SceneView {
                artboard_id: "screen".into(),
                node_id: "z-parent".into(),
                z_index: Some(1.0),
                paint_order: Some(0),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "a-child".into(),
                z_index: Some(0.0),
                paint_order: Some(1),
                ..SceneView::default()
            },
        ];

        assert_eq!(
            ordered_visible_scene_views(&views)
                .into_iter()
                .map(|view| view.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["a-child", "z-parent"],
        );
    }

    #[test]
    fn raised_container_keeps_nested_stacking_context_in_topmost_first_order() {
        let views = vec![
            SceneView {
                artboard_id: "screen".into(),
                node_id: "container".into(),
                background_color: Some(0xff_ff_ff_ff),
                z_index: Some(10.0),
                stacking_path: vec![segment(10.0, 0)],
                paint_order: Some(0),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "inheriting-child".into(),
                stacking_path: vec![segment(10.0, 0)],
                paint_order: Some(1),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "authored-child".into(),
                z_index: Some(1.0),
                stacking_path: vec![segment(10.0, 0), segment(1.0, 2)],
                paint_order: Some(2),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "container-sibling".into(),
                z_index: Some(5.0),
                stacking_path: vec![segment(5.0, 3)],
                paint_order: Some(3),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "baseline".into(),
                paint_order: Some(4),
                ..SceneView::default()
            },
        ];

        assert_eq!(
            ordered_visible_scene_views(&views)
                .into_iter()
                .map(|view| view.node_id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "authored-child",
                "inheriting-child",
                "container",
                "container-sibling",
                "baseline",
            ],
        );
    }

    #[test]
    fn equal_z_sibling_stacking_contexts_remain_atomic() {
        let views = vec![
            SceneView {
                artboard_id: "screen".into(),
                node_id: "container-a".into(),
                stacking_path: vec![segment(10.0, 0)],
                paint_order: Some(0),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "a-authored-child".into(),
                stacking_path: vec![segment(10.0, 0), segment(1.0, 1)],
                paint_order: Some(1),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "container-b".into(),
                stacking_path: vec![segment(10.0, 2)],
                paint_order: Some(2),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "screen".into(),
                node_id: "b-inheriting-child".into(),
                stacking_path: vec![segment(10.0, 2)],
                paint_order: Some(3),
                ..SceneView::default()
            },
        ];

        assert_eq!(
            ordered_visible_scene_views(&views)
                .into_iter()
                .map(|view| view.node_id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "b-inheriting-child",
                "container-b",
                "a-authored-child",
                "container-a",
            ],
        );
    }
}
