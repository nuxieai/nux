use nuxie_scene_compiler::animation_lowering::SceneAnimationTargetRole;
use nuxie_scene_compiler::ordinary_view_rule::{
    mount_ordinary_view, ordinary_view_has_padding_box_clip, resolve_ordinary_view_fill_color,
    resolve_uniform_border_geometry, OrdinaryBorderSide, OrdinaryBorderStrategy,
    OrdinaryCornerRadii, OrdinaryDashPathSpec, OrdinaryDashSpec, OrdinaryFeatherSpace,
    OrdinaryFillColorInput, OrdinaryFillRule, OrdinaryFillSpec, OrdinaryGradientStopSpec,
    OrdinaryLinearGradientSpec, OrdinaryRectangleCornerRadii, OrdinaryRectangleSpec,
    OrdinaryShapeSpec, OrdinarySolidColorSpec, OrdinaryStrokeCap, OrdinaryStrokeJoin,
    OrdinaryStrokeSpec, OrdinaryViewAnimationNumberDeltas, OrdinaryViewAnimationTargetDeclaration,
    OrdinaryViewAxisBinding, OrdinaryViewClippingDeclaration, OrdinaryViewInput,
    OrdinaryViewInputSlot, OrdinaryViewObject, OrdinaryViewObjectDeclaration,
    OrdinaryViewObjectSpec, OrdinaryViewParent, OrdinaryViewSceneSlot, OrdinaryViewSink,
    OrdinaryViewValueDeclaration, OrdinaryViewValueEvaluation, OrdinaryViewValueRule,
    ResolvedBorder, ResolvedBorderEdge, ResolvedBorderEdges, ResolvedBorderPattern,
};
use nuxie_scene_compiler::{
    begin_style_drop_collection, resolve_authored_border, take_style_drops, JsonMap,
    SceneViewBoxShadow, SceneViewGradient, SceneViewGradientStop, StyleDropReason,
    DOTTED_BORDER_DASH_EPSILON,
};
use serde_json::json;

#[test]
fn dotted_round_caps_do_not_visibly_elongate_the_dot() {
    for width in [1.0, 2.0, 4.0, 6.0] {
        let (on, off) = nuxie_scene_compiler::border_style_dash_pattern(
            nuxie_scene_compiler::AuthoredBorderStyle::Dotted,
            width,
        )
        .expect("dotted border has a pattern");
        // Round caps have diameter `width`; the ON segment extends it.
        // Keep the circle's elongation below one hundredth of a CSS pixel.
        assert!(on > 0.0, "zero is omitted by the binary writer");
        assert!((width + on - width).abs() < 0.01);
        assert!((on + off - 2.0 * width).abs() < 0.0001);
    }
}

#[derive(Debug, PartialEq)]
enum Call<'a> {
    Object(OrdinaryViewObjectDeclaration<'a>),
    Value(OrdinaryViewValueDeclaration<'a>),
}

#[derive(Default)]
struct RecordingSink<'a> {
    calls: Vec<Call<'a>>,
    clipping_shapes: Vec<OrdinaryViewClippingDeclaration<'a>>,
    animation_targets: Vec<OrdinaryViewAnimationTargetDeclaration<'a>>,
}

#[test]
fn uniform_border_geometry_matches_the_exact_stroke_and_padding_boxes() {
    let outer = resolve_uniform_border_geometry(
        180.0,
        72.0,
        Some(OrdinaryCornerRadii {
            top_left: 12.0,
            top_right: 12.0,
            bottom_right: 12.0,
            bottom_left: 12.0,
        }),
        1.5,
    )
    .expect("outer border geometry");
    assert_eq!(
        (outer.rectangle_width, outer.rectangle_height),
        (178.5, 70.5)
    );
    assert_eq!((outer.clip_width, outer.clip_height), (177.0, 69.0));
    assert_eq!(outer.rectangle_radii.expect("stroke radii").top_left, 11.25);
    assert_eq!(outer.clip_radii.expect("clip radii").top_left, 10.5);

    let indicator = resolve_uniform_border_geometry(
        18.0,
        18.0,
        Some(OrdinaryCornerRadii {
            top_left: 9.0,
            top_right: 9.0,
            bottom_right: 9.0,
            bottom_left: 9.0,
        }),
        0.0,
    )
    .expect("indicator border geometry");
    assert_eq!(
        (indicator.rectangle_width, indicator.rectangle_height),
        (18.0, 18.0)
    );
    assert_eq!((indicator.clip_width, indicator.clip_height), (18.0, 18.0));
    assert_eq!(
        indicator
            .rectangle_radii
            .expect("zero-width stroke radii")
            .top_left,
        9.0
    );
    assert_eq!(
        indicator
            .clip_radii
            .expect("zero-width clip radii")
            .top_left,
        9.0
    );
}

#[test]
fn direct_axis_rule_retains_the_lowered_origin_and_center_offset() {
    let rule = OrdinaryViewValueRule::ShapeTranslateX {
        binding: OrdinaryViewAxisBinding::DirectPx {
            origin_offset: 30.0,
        },
        center_offset: 40.0,
    };

    assert_eq!(rule.input(), OrdinaryViewInputSlot::X);
    assert_eq!(rule.target(), OrdinaryViewSceneSlot::ShapeTranslateX);
    assert_eq!(rule.scene_default_value(), 0.0);
    assert_eq!(rule.initial(42.0), 82.0);
    assert_eq!(
        rule.evaluate(Some(12.0)),
        OrdinaryViewValueEvaluation::Write(82.0),
    );
    assert_eq!(
        rule.evaluate(None),
        OrdinaryViewValueEvaluation::Structural,
        "losing the direct x carrier can re-enable flow or far-edge anchoring",
    );
}

/// A bone's bar on the editor canvas reads its drawing's `rigShowsBones`
/// and is drawn whole while it is on, and not at all while it is off or
/// unset, so showing bones never needs a remount (UNIV-6791).
#[test]
fn a_bone_bar_shows_while_its_drawing_shows_bones() {
    let rule = OrdinaryViewValueRule::ShownBoneOpacity;
    assert_eq!(rule.input(), OrdinaryViewInputSlot::ShowsBones);
    assert_eq!(rule.target(), OrdinaryViewSceneSlot::ShapeWorldOpacity);
    assert_eq!(rule.initial(1.0), 1.0);
    assert_eq!(rule.initial(0.0), 0.0);
    assert_eq!(rule.evaluate(Some(1.0)), OrdinaryViewValueEvaluation::Write(1.0));
    assert_eq!(rule.evaluate(Some(0.0)), OrdinaryViewValueEvaluation::Write(0.0));
    assert_eq!(rule.evaluate(None), OrdinaryViewValueEvaluation::Write(0.0));
    assert_eq!(rule.evaluate(Some(f32::NAN)), OrdinaryViewValueEvaluation::Write(0.0));
}

impl<'a> OrdinaryViewSink<'a> for RecordingSink<'a> {
    fn object(&mut self, declaration: OrdinaryViewObjectDeclaration<'a>) {
        self.calls.push(Call::Object(declaration));
    }

    fn clipping_shape(&mut self, declaration: OrdinaryViewClippingDeclaration<'a>) {
        self.clipping_shapes.push(declaration);
    }

    fn value(&mut self, declaration: OrdinaryViewValueDeclaration<'a>) {
        self.calls.push(Call::Value(declaration));
    }

    fn animation_target(&mut self, declaration: OrdinaryViewAnimationTargetDeclaration<'a>) {
        self.animation_targets.push(declaration);
    }
}

#[test]
fn asymmetric_border_owns_distinct_background_and_padding_clip_geometry() {
    let mut sink = RecordingSink::default();
    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "panel",
            artboard_id: "screen",
            name: "Panel",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 120.0,
            height: 80.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Edges(ResolvedBorderEdges {
                top: Some(ResolvedBorderEdge {
                    width: 8.0,
                    color: 0xff11_2233,
                    pattern: ResolvedBorderPattern::Solid,
                }),
                right: Some(ResolvedBorderEdge {
                    width: 4.0,
                    color: 0xff11_2233,
                    pattern: ResolvedBorderPattern::Solid,
                }),
                bottom: Some(ResolvedBorderEdge {
                    width: 6.0,
                    color: 0xff11_2233,
                    pattern: ResolvedBorderPattern::Solid,
                }),
                left: Some(ResolvedBorderEdge {
                    width: 2.0,
                    color: 0xff11_2233,
                    pattern: ResolvedBorderPattern::Solid,
                }),
            }),
            corner_radii: Some(OrdinaryCornerRadii {
                top_left: 18.0,
                top_right: 16.0,
                bottom_right: 14.0,
                bottom_left: 12.0,
            }),
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xff44_5566),
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    let objects = sink
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Object(declaration) => Some(declaration),
            Call::Value(_) => None,
        })
        .collect::<Vec<_>>();
    let declaration = |object| {
        objects
            .iter()
            .copied()
            .find(|declaration| declaration.object() == object)
            .unwrap_or_else(|| panic!("missing {object:?}"))
    };

    let OrdinaryViewObjectSpec::Rectangle(stroke_box) =
        &declaration(OrdinaryViewObject::Rectangle).spec
    else {
        panic!("semantic rectangle");
    };
    assert_eq!((stroke_box.width, stroke_box.height), (120.0, 80.0));
    assert_eq!(stroke_box.corner_radii.expect("outer radii").top_left, 18.0);

    let background = declaration(OrdinaryViewObject::BackgroundRectangle);
    assert_eq!(
        background.parent,
        OrdinaryViewParent::Object(OrdinaryViewObject::ContentShape)
    );
    let OrdinaryViewObjectSpec::BackgroundRectangle(background_box) = &background.spec else {
        panic!("background rectangle");
    };
    assert_eq!((background_box.width, background_box.height), (120.0, 80.0));

    let clip_shape = declaration(OrdinaryViewObject::ClipShape);
    assert_eq!(
        clip_shape.parent,
        OrdinaryViewParent::Object(OrdinaryViewObject::Shape)
    );
    let OrdinaryViewObjectSpec::ClipShape(clip_shape) = &clip_shape.spec else {
        panic!("clip shape");
    };
    assert_eq!(
        (clip_shape.translate_x, clip_shape.translate_y),
        (-1.0, 1.0)
    );
    assert!(objects.iter().all(|declaration| {
        declaration.parent != OrdinaryViewParent::Object(OrdinaryViewObject::ClipShape)
            || declaration.object() == OrdinaryViewObject::ClipRectangle
    }));

    let clip = declaration(OrdinaryViewObject::ClipRectangle);
    assert_eq!(
        clip.parent,
        OrdinaryViewParent::Object(OrdinaryViewObject::ClipShape)
    );
    let OrdinaryViewObjectSpec::ClipRectangle(clip_box) = &clip.spec else {
        panic!("clip rectangle");
    };
    assert_eq!((clip_box.width, clip_box.height), (114.0, 66.0));
    let clip_radii = clip_box.corner_radii.expect("padding-box inner radii");
    assert_eq!(
        (
            clip_radii.top_left,
            clip_radii.top_right,
            clip_radii.bottom_right,
            clip_radii.bottom_left,
        ),
        (10.0, 8.0, 8.0, 6.0),
    );

    let [target] = sink.animation_targets.as_slice() else {
        panic!("one semantic rectangle target declaration");
    };
    assert_eq!(target.node_id, "panel");
    assert_eq!(target.role, SceneAnimationTargetRole::Rectangle);
    assert_eq!(target.primary.object, OrdinaryViewObject::Rectangle);
    assert_eq!(
        target.primary.number_deltas,
        OrdinaryViewAnimationNumberDeltas::default()
    );
    assert_eq!(target.companions.len(), 2);
    assert_eq!(
        target.companions[0].object,
        OrdinaryViewObject::BackgroundRectangle
    );
    assert_eq!(
        target.companions[0].number_deltas,
        OrdinaryViewAnimationNumberDeltas::default()
    );
    assert_eq!(
        target.companions[1].object,
        OrdinaryViewObject::ClipRectangle
    );
    assert_eq!(
        target.companions[1].number_deltas,
        OrdinaryViewAnimationNumberDeltas {
            width: -6.0,
            height: -14.0,
            corner_radius_top_left: -8.0,
            corner_radius_top_right: -8.0,
            corner_radius_bottom_right: -6.0,
            corner_radius_bottom_left: -6.0,
        }
    );
}

#[test]
fn zero_and_invalid_borders_keep_the_borderless_full_box_contract() {
    let invalid_edge = |width| {
        Some(ResolvedBorderEdge {
            width,
            color: 0xff11_2233,
            pattern: ResolvedBorderPattern::Solid,
        })
    };
    let borders = [
        ResolvedBorder::Stroke {
            width: 0.0,
            color: 0xff11_2233,
            pattern: ResolvedBorderPattern::Solid,
        },
        ResolvedBorder::Stroke {
            width: -2.0,
            color: 0xff11_2233,
            pattern: ResolvedBorderPattern::Solid,
        },
        ResolvedBorder::Stroke {
            width: f32::NAN,
            color: 0xff11_2233,
            pattern: ResolvedBorderPattern::Solid,
        },
        ResolvedBorder::Edges(ResolvedBorderEdges {
            top: invalid_edge(0.0),
            right: invalid_edge(-1.0),
            bottom: invalid_edge(f32::NAN),
            left: invalid_edge(f32::INFINITY),
        }),
    ];

    for border in borders {
        let input = OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "panel",
            artboard_id: "screen",
            name: "Panel",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 120.0,
            height: 80.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border,
            corner_radii: Some(OrdinaryCornerRadii {
                top_left: 18.0,
                top_right: 16.0,
                bottom_right: 14.0,
                bottom_left: 12.0,
            }),
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xff44_5566),
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &[],
        };
        assert!(!ordinary_view_has_padding_box_clip(input));

        let mut sink = RecordingSink::default();
        mount_ordinary_view(input, OrdinaryBorderStrategy::AuthoredCenterline, &mut sink);
        let objects = sink
            .calls
            .iter()
            .filter_map(|call| match call {
                Call::Object(declaration) => Some(declaration),
                Call::Value(_) => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            objects
                .iter()
                .map(|declaration| declaration.object())
                .collect::<Vec<_>>(),
            [
                OrdinaryViewObject::Shape,
                OrdinaryViewObject::Rectangle,
                OrdinaryViewObject::Fill,
                OrdinaryViewObject::SolidColor,
            ],
        );
        let OrdinaryViewObjectSpec::Rectangle(rectangle) = &objects[1].spec else {
            panic!("borderless rectangle")
        };
        assert_eq!((rectangle.width, rectangle.height), (120.0, 80.0));

        let [target] = sink.animation_targets.as_slice() else {
            panic!("one semantic target")
        };
        assert_eq!(target.primary.object, OrdinaryViewObject::Rectangle);
        assert_eq!(
            target.primary.number_deltas,
            OrdinaryViewAnimationNumberDeltas::default()
        );
        assert!(target.companions.is_empty());
    }
}

#[test]
fn value_rule_normalizes_missing_nonfinite_and_out_of_range_inputs() {
    let rule = OrdinaryViewValueRule::ShapeWorldOpacity { default_value: 1.0 };
    let next_after_zero = f32::from_bits(1);
    let next_before_one = f32::from_bits(1.0f32.to_bits() - 1);

    for (input, expected) in [
        (None, 1.0),
        (Some(f32::NAN), 1.0),
        (Some(f32::NEG_INFINITY), 1.0),
        (Some(f32::INFINITY), 1.0),
        (Some(-0.25), 0.0),
        (Some(next_after_zero), next_after_zero),
        (Some(0.4), 0.4),
        (Some(next_before_one), next_before_one),
        (Some(1.25), 1.0),
    ] {
        assert_eq!(
            rule.evaluate(input),
            OrdinaryViewValueEvaluation::Write(expected),
        );
    }
}

#[test]
fn declares_complete_base_rectangle_semantics() {
    let mut sink = RecordingSink::default();

    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "hero",
            artboard_id: "screen",
            name: "Hero",
            x: 10.0,
            y: 20.0,
            x_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
            y_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
            width: 100.0,
            height: 80.0,
            rotation: Some(0.25),
            scale_x: Some(1.0),
            scale_y: Some(0.5),
            opacity: Some(0.4),
            border: ResolvedBorder::Stroke {
                width: 4.0,
                color: 0xff77_8899,
                pattern: ResolvedBorderPattern::Solid,
            },
            corner_radii: Some(OrdinaryCornerRadii {
                top_left: 10.0,
                top_right: 4.0,
                bottom_right: f32::NAN,
                bottom_left: -3.0,
            }),
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xff11_2233),
                color: Some(0xff44_5566),
                color_fallback: Some("text"),
            },
            background_gradient: None,
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    assert_eq!(sink.calls.len(), 13);
    assert_eq!(
        sink.calls[..10],
        [
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Artboard("screen"),
                spec: OrdinaryViewObjectSpec::Shape(OrdinaryShapeSpec {
                    name: "Hero Shape".to_string(),
                    translate_x: 0.0,
                    translate_y: 0.0,
                    rotation: Some(0.25),
                    scale_x: None,
                    scale_y: Some(0.5),
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::Rectangle(OrdinaryRectangleSpec {
                    name: "Hero Rectangle".to_string(),
                    width: 96.0,
                    height: 76.0,
                    corner_radii: Some(OrdinaryRectangleCornerRadii {
                        top_left: 8.0,
                        top_right: 2.0,
                        bottom_right: 0.0,
                        bottom_left: 0.0,
                        linked: false,
                    }),
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::ContentShape(OrdinaryShapeSpec {
                    name: "Hero Content Shape".to_string(),
                    translate_x: 0.0,
                    translate_y: 0.0,
                    rotation: None,
                    scale_x: None,
                    scale_y: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::ContentShape),
                spec: OrdinaryViewObjectSpec::BackgroundRectangle(OrdinaryRectangleSpec {
                    name: "Hero Background Rectangle".to_string(),
                    width: 100.0,
                    height: 80.0,
                    corner_radii: Some(OrdinaryRectangleCornerRadii {
                        top_left: 10.0,
                        top_right: 4.0,
                        bottom_right: 0.0,
                        bottom_left: 0.0,
                        linked: false,
                    }),
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::ContentShape),
                spec: OrdinaryViewObjectSpec::Fill(OrdinaryFillSpec {
                    name: "Hero Fill".to_string(),
                    rule: OrdinaryFillRule::NonZero,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Fill),
                spec: OrdinaryViewObjectSpec::SolidColor(OrdinarySolidColorSpec {
                    name: "Hero Color".to_string(),
                    color: 0xff11_2233,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::ClipShape(OrdinaryShapeSpec {
                    name: "Hero Clip Shape".to_string(),
                    translate_x: 0.0,
                    translate_y: 0.0,
                    rotation: None,
                    scale_x: None,
                    scale_y: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::ClipShape),
                spec: OrdinaryViewObjectSpec::ClipRectangle(OrdinaryRectangleSpec {
                    name: "Hero Clip Rectangle".to_string(),
                    width: 92.0,
                    height: 72.0,
                    corner_radii: Some(OrdinaryRectangleCornerRadii {
                        top_left: 6.0,
                        top_right: 0.0,
                        bottom_right: 0.0,
                        bottom_left: 0.0,
                        linked: false,
                    }),
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::Stroke(OrdinaryStrokeSpec {
                    name: "Hero Stroke".to_string(),
                    thickness: 4.0,
                    cap: OrdinaryStrokeCap::Butt,
                    join: OrdinaryStrokeJoin::Miter,
                    transform_affects_stroke: true,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "hero",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Stroke),
                spec: OrdinaryViewObjectSpec::StrokeColor(OrdinarySolidColorSpec {
                    name: "Hero Stroke Color".to_string(),
                    color: 0xff77_8899,
                }),
            }),
        ]
    );

    assert_eq!(
        sink.calls[10],
        Call::Value(OrdinaryViewValueDeclaration {
            node_id: "hero",
            rule: OrdinaryViewValueRule::ShapeTranslateX {
                binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
                center_offset: 50.0,
            },
            initial_value: 60.0,
        })
    );
    assert_eq!(
        sink.calls[11],
        Call::Value(OrdinaryViewValueDeclaration {
            node_id: "hero",
            rule: OrdinaryViewValueRule::ShapeTranslateY {
                binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
                center_offset: 40.0,
            },
            initial_value: 60.0,
        })
    );

    let Call::Value(opacity) = &sink.calls[12] else {
        panic!("ordinary view must declare its opacity binding");
    };
    assert_eq!(opacity.node_id, "hero");
    assert_eq!(
        opacity.rule,
        OrdinaryViewValueRule::ShapeWorldOpacity { default_value: 1.0 }
    );
    assert_eq!(opacity.initial_value, 0.4);
}

#[test]
fn solid_edge_borders_emit_closed_filled_paths_above_the_base_shape() {
    let mut sink = RecordingSink::default();
    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "card",
            artboard_id: "screen",
            name: "Card",
            x: 10.0,
            y: 20.0,
            x_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
            y_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
            width: 100.0,
            height: 80.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: Some(0.4),
            border: ResolvedBorder::Edges(ResolvedBorderEdges {
                top: Some(ResolvedBorderEdge {
                    width: 8.0,
                    color: 0xff11_2233,
                    pattern: ResolvedBorderPattern::Solid,
                }),
                left: Some(ResolvedBorderEdge {
                    width: 2.0,
                    color: 0xff44_5566,
                    pattern: ResolvedBorderPattern::Solid,
                }),
                ..ResolvedBorderEdges::default()
            }),
            corner_radii: None,
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xffaa_bbcc),
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    let objects = sink
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Object(declaration) => Some(declaration),
            Call::Value(_) => None,
        })
        .collect::<Vec<_>>();
    let object_keys = objects
        .iter()
        .map(|declaration| declaration.object())
        .collect::<Vec<_>>();
    assert_eq!(object_keys[0], OrdinaryViewObject::Shape);
    assert_eq!(
        object_keys[1..9],
        [
            OrdinaryViewObject::BorderShape(OrdinaryBorderSide::Top),
            OrdinaryViewObject::BorderPath(OrdinaryBorderSide::Top),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Top, 0),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Top, 1),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Top, 2),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Top, 3),
            OrdinaryViewObject::BorderFill(OrdinaryBorderSide::Top),
            OrdinaryViewObject::BorderColor(OrdinaryBorderSide::Top),
        ]
    );
    assert_eq!(
        object_keys[9..17],
        [
            OrdinaryViewObject::BorderShape(OrdinaryBorderSide::Left),
            OrdinaryViewObject::BorderPath(OrdinaryBorderSide::Left),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Left, 0),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Left, 1),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Left, 2),
            OrdinaryViewObject::BorderVertex(OrdinaryBorderSide::Left, 3),
            OrdinaryViewObject::BorderFill(OrdinaryBorderSide::Left),
            OrdinaryViewObject::BorderColor(OrdinaryBorderSide::Left),
        ]
    );
    assert_eq!(
        object_keys[17..],
        [
            OrdinaryViewObject::Rectangle,
            OrdinaryViewObject::ContentShape,
            OrdinaryViewObject::BackgroundRectangle,
            OrdinaryViewObject::Fill,
            OrdinaryViewObject::SolidColor,
            OrdinaryViewObject::ClipShape,
            OrdinaryViewObject::ClipRectangle,
        ]
    );
    let OrdinaryViewObjectSpec::BorderShape {
        spec: top_shape, ..
    } = &objects[1].spec
    else {
        panic!("top edge shape");
    };
    assert_eq!((top_shape.translate_x, top_shape.translate_y), (0.0, 0.0));
    let OrdinaryViewObjectSpec::BorderPath { spec: top_path, .. } = &objects[2].spec else {
        panic!("top edge path");
    };
    assert!(top_path.is_closed);
    let top_points = objects[3..7]
        .iter()
        .map(|object| match &object.spec {
            OrdinaryViewObjectSpec::BorderVertex { spec, .. } => (spec.x, spec.y),
            _ => panic!("top edge vertex"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        top_points,
        vec![(-50.0, -40.0), (50.0, -40.0), (50.0, -32.0), (-48.0, -32.0)]
    );
    let OrdinaryViewObjectSpec::BorderShape {
        spec: left_shape, ..
    } = &objects[9].spec
    else {
        panic!("left edge shape");
    };
    assert_eq!((left_shape.translate_x, left_shape.translate_y), (0.0, 0.0));
    let left_points = objects[11..15]
        .iter()
        .map(|object| match &object.spec {
            OrdinaryViewObjectSpec::BorderVertex { spec, .. } => (spec.x, spec.y),
            _ => panic!("left edge vertex"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        left_points,
        vec![(-50.0, 40.0), (-50.0, -40.0), (-48.0, -32.0), (-48.0, 40.0)]
    );
    assert_eq!(
        objects[17].parent,
        OrdinaryViewParent::Object(OrdinaryViewObject::Shape)
    );
    let OrdinaryViewObjectSpec::Rectangle(semantic_rectangle) = &objects[17].spec else {
        panic!("semantic border-box rectangle");
    };
    assert_eq!(
        (semantic_rectangle.width, semantic_rectangle.height),
        (100.0, 80.0)
    );
    let OrdinaryViewObjectSpec::BackgroundRectangle(background_rectangle) = &objects[19].spec
    else {
        panic!("background rectangle");
    };
    assert_eq!(
        (background_rectangle.width, background_rectangle.height),
        (100.0, 80.0)
    );
    assert_eq!(
        objects[19].parent,
        OrdinaryViewParent::Object(OrdinaryViewObject::ContentShape)
    );
}

#[test]
fn rounded_mixed_border_edges_emit_curved_solid_dashed_and_dotted_paths() {
    let mut sink = RecordingSink::default();
    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "mixed",
            artboard_id: "screen",
            name: "Mixed",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 120.0,
            height: 80.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Edges(ResolvedBorderEdges {
                top: Some(ResolvedBorderEdge {
                    width: 8.0,
                    color: 0xff11_2233,
                    pattern: ResolvedBorderPattern::Solid,
                }),
                right: Some(ResolvedBorderEdge {
                    width: 4.0,
                    color: 0xff44_5566,
                    pattern: ResolvedBorderPattern::Dash {
                        target_on: 8.0,
                        target_off: 4.0,
                        round_cap: false,
                    },
                }),
                bottom: Some(ResolvedBorderEdge {
                    width: 6.0,
                    color: 0xff77_8899,
                    pattern: ResolvedBorderPattern::Dash {
                        target_on: DOTTED_BORDER_DASH_EPSILON,
                        target_off: 12.0 - DOTTED_BORDER_DASH_EPSILON,
                        round_cap: true,
                    },
                }),
                left: Some(ResolvedBorderEdge {
                    width: 2.0,
                    color: 0xffaa_bbcc,
                    pattern: ResolvedBorderPattern::Solid,
                }),
            }),
            corner_radii: Some(OrdinaryCornerRadii {
                top_left: 16.0,
                top_right: 16.0,
                bottom_right: 16.0,
                bottom_left: 16.0,
            }),
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xff00_0000),
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    let declarations = sink.calls.iter().filter_map(|call| match call {
        Call::Object(declaration) => Some(declaration),
        Call::Value(_) => None,
    });
    let top_path = declarations
        .clone()
        .find_map(|declaration| match &declaration.spec {
            OrdinaryViewObjectSpec::BorderPath {
                side: OrdinaryBorderSide::Top,
                spec,
            } => Some(spec),
            _ => None,
        })
        .expect("top path");
    assert!(top_path.is_closed);
    let right_path = declarations
        .clone()
        .find_map(|declaration| match &declaration.spec {
            OrdinaryViewObjectSpec::BorderPath {
                side: OrdinaryBorderSide::Right,
                spec,
            } => Some(spec),
            _ => None,
        })
        .expect("right path");
    assert!(right_path.is_closed);

    for side in [OrdinaryBorderSide::Right, OrdinaryBorderSide::Bottom] {
        let clip_source_shape = declarations
            .clone()
            .find(|declaration| {
                matches!(
                    &declaration.spec,
                    OrdinaryViewObjectSpec::BorderClipSourceShape {
                        side: candidate,
                        ..
                    } if *candidate == side
                )
            })
            .unwrap_or_else(|| panic!("missing {side:?} clip source shape"));
        assert_eq!(
            clip_source_shape.parent,
            OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
            "the no-paint clip source is a sibling of the stroked side shape",
        );
        let clip_source_path = declarations
            .clone()
            .find(|declaration| {
                matches!(
                    &declaration.spec,
                    OrdinaryViewObjectSpec::BorderClipSourcePath {
                        side: candidate,
                        spec,
                    } if *candidate == side && spec.is_closed
                )
            })
            .unwrap_or_else(|| panic!("missing closed {side:?} clip source path"));
        assert_eq!(
            clip_source_path.parent,
            OrdinaryViewParent::Object(OrdinaryViewObject::BorderClipSourceShape(side)),
        );
        assert!(declarations.clone().any(|declaration| {
            matches!(
                &declaration.spec,
                OrdinaryViewObjectSpec::BorderClipSourceVertex {
                    side: candidate,
                    ..
                } if *candidate == side
            ) && declaration.parent
                == OrdinaryViewParent::Object(OrdinaryViewObject::BorderClipSourcePath(side))
        }));
    }
    for side in [OrdinaryBorderSide::Top, OrdinaryBorderSide::Left] {
        assert!(
            declarations.clone().all(|declaration| {
                !matches!(
                    &declaration.spec,
                    OrdinaryViewObjectSpec::BorderClipSourceShape {
                        side: candidate,
                        ..
                    } if *candidate == side
                )
            }),
            "solid {side:?} edges need no clipping source",
        );
    }
    assert_eq!(
        sink.clipping_shapes,
        vec![
            OrdinaryViewClippingDeclaration {
                node_id: "mixed",
                object: OrdinaryViewObject::BorderClippingShape(OrdinaryBorderSide::Right),
                parent: OrdinaryViewObject::BorderShape(OrdinaryBorderSide::Right),
                source: OrdinaryViewObject::BorderClipSourceShape(OrdinaryBorderSide::Right),
                name: "Mixed Border Right Clip".to_string(),
                fill_rule: OrdinaryFillRule::NonZero,
                is_visible: true,
            },
            OrdinaryViewClippingDeclaration {
                node_id: "mixed",
                object: OrdinaryViewObject::BorderClippingShape(OrdinaryBorderSide::Bottom),
                parent: OrdinaryViewObject::BorderShape(OrdinaryBorderSide::Bottom),
                source: OrdinaryViewObject::BorderClipSourceShape(OrdinaryBorderSide::Bottom),
                name: "Mixed Border Bottom Clip".to_string(),
                fill_rule: OrdinaryFillRule::NonZero,
                is_visible: true,
            },
        ],
        "only patterned side shapes are clipped to their exact CSS ownership wedges",
    );

    let vertices = declarations
        .clone()
        .filter_map(|declaration| match &declaration.spec {
            OrdinaryViewObjectSpec::BorderVertex { spec, .. } => Some(spec),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        vertices.len() >= 20,
        "rounded paths retain their corner sectors"
    );
    assert!(vertices.iter().all(|vertex| {
        [
            vertex.x,
            vertex.y,
            vertex.in_rotation,
            vertex.in_distance,
            vertex.out_rotation,
            vertex.out_distance,
        ]
        .into_iter()
        .all(f32::is_finite)
    }));
    assert!(vertices
        .iter()
        .any(|vertex| { vertex.in_distance > 0.0 || vertex.out_distance > 0.0 }));

    let edge_stroke_cap = |side| {
        declarations
            .clone()
            .find_map(|declaration| match &declaration.spec {
                OrdinaryViewObjectSpec::BorderStroke {
                    side: candidate,
                    spec,
                } if *candidate == side => Some(spec.cap),
                _ => None,
            })
            .expect("patterned edge stroke")
    };
    assert_eq!(
        edge_stroke_cap(OrdinaryBorderSide::Right),
        OrdinaryStrokeCap::Butt
    );
    assert_eq!(
        edge_stroke_cap(OrdinaryBorderSide::Bottom),
        OrdinaryStrokeCap::Round
    );
    let right_dash_path = declarations
        .clone()
        .find_map(|declaration| match &declaration.spec {
            OrdinaryViewObjectSpec::BorderDashPath {
                side: OrdinaryBorderSide::Right,
                spec,
            } => Some(spec),
            _ => None,
        })
        .expect("right dash path");
    assert_eq!(right_dash_path.offset, 0.0);
    assert!(!right_dash_path.offset_is_percentage);
    let right_runs = declarations
        .clone()
        .filter_map(|declaration| match &declaration.spec {
            OrdinaryViewObjectSpec::BorderDash {
                side: OrdinaryBorderSide::Right,
                spec,
            } => Some(spec),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        right_runs.len(),
        2,
        "one repeating dash pair spans the complete closed outline"
    );
    assert!(right_runs.iter().enumerate().all(|(index, run)| {
        run.run_index == index
            && if index % 2 == 0 {
                run.length == 8.0
            } else {
                (run.length - 4.0).abs() < 0.3
            }
            && !run.length_is_percentage
    }));

    let bottom_dash_path = declarations
        .clone()
        .find_map(|declaration| match &declaration.spec {
            OrdinaryViewObjectSpec::BorderDashPath {
                side: OrdinaryBorderSide::Bottom,
                spec,
            } => Some(spec),
            _ => None,
        })
        .expect("bottom dash path");
    assert_eq!(bottom_dash_path.offset, 0.0);
    assert!(!bottom_dash_path.offset_is_percentage);
    let bottom_runs = declarations
        .clone()
        .filter_map(|declaration| match &declaration.spec {
            OrdinaryViewObjectSpec::BorderDash {
                side: OrdinaryBorderSide::Bottom,
                spec,
            } => Some(spec),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        bottom_runs.len(),
        2,
        "one repeating dot pair spans the complete closed outline"
    );
    assert!(bottom_runs.iter().enumerate().all(|(index, run)| {
        run.run_index == index
            && if index % 2 == 0 {
                run.length == DOTTED_BORDER_DASH_EPSILON
            } else {
                (run.length - 12.0).abs() < 0.3
            }
            && !run.length_is_percentage
    }));
}

#[test]
fn rounded_pattern_uses_the_full_outline_without_a_terminal_guard() {
    let edge_width = 6.0;
    let mounted_bottom = |target_off| {
        let mut sink = RecordingSink::default();
        mount_ordinary_view(
            OrdinaryViewInput {
                focusable: false,
                vector_geometry: None,
                node_id: "mixed",
                artboard_id: "screen",
                name: "Mixed",
                x: 0.0,
                y: 0.0,
                x_binding: OrdinaryViewAxisBinding::Structural,
                y_binding: OrdinaryViewAxisBinding::Structural,
                width: 120.0,
                height: 80.0,
                rotation: None,
                scale_x: None,
                scale_y: None,
                opacity: None,
                border: ResolvedBorder::Edges(ResolvedBorderEdges {
                    top: Some(ResolvedBorderEdge {
                        width: 8.0,
                        color: 0xff11_2233,
                        pattern: ResolvedBorderPattern::Solid,
                    }),
                    right: Some(ResolvedBorderEdge {
                        width: 4.0,
                        color: 0xff44_5566,
                        pattern: ResolvedBorderPattern::Dash {
                            target_on: 8.0,
                            target_off: 4.0,
                            round_cap: false,
                        },
                    }),
                    bottom: Some(ResolvedBorderEdge {
                        width: edge_width,
                        color: 0xff77_8899,
                        pattern: ResolvedBorderPattern::Dash {
                            target_on: DOTTED_BORDER_DASH_EPSILON,
                            target_off,
                            round_cap: true,
                        },
                    }),
                    left: Some(ResolvedBorderEdge {
                        width: 2.0,
                        color: 0xffaa_bbcc,
                        pattern: ResolvedBorderPattern::Solid,
                    }),
                }),
                corner_radii: Some(OrdinaryCornerRadii {
                    top_left: 16.0,
                    top_right: 16.0,
                    bottom_right: 16.0,
                    bottom_left: 16.0,
                }),
                fill_color: OrdinaryFillColorInput {
                    background_color: Some(0xff00_0000),
                    color: None,
                    color_fallback: None,
                },
                background_gradient: None,
                box_shadows: &[],
            },
            OrdinaryBorderStrategy::AuthoredCenterline,
            &mut sink,
        );
        let path_vertices = sink
            .calls
            .iter()
            .filter_map(|call| match call {
                Call::Object(OrdinaryViewObjectDeclaration {
                    spec:
                        OrdinaryViewObjectSpec::BorderVertex {
                            side: OrdinaryBorderSide::Bottom,
                            spec,
                        },
                    ..
                }) => Some(spec.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let clip_vertices = sink
            .calls
            .iter()
            .filter_map(|call| match call {
                Call::Object(OrdinaryViewObjectDeclaration {
                    spec:
                        OrdinaryViewObjectSpec::BorderClipSourceVertex {
                            side: OrdinaryBorderSide::Bottom,
                            spec,
                        },
                    ..
                }) => Some(spec.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let runs = sink
            .calls
            .iter()
            .filter_map(|call| match call {
                Call::Object(OrdinaryViewObjectDeclaration {
                    spec:
                        OrdinaryViewObjectSpec::BorderDash {
                            side: OrdinaryBorderSide::Bottom,
                            spec,
                        },
                    ..
                }) => Some(spec.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        (path_vertices, clip_vertices, runs)
    };

    let short_gap = 4.0;
    let long_gap = 12.0 - DOTTED_BORDER_DASH_EPSILON;
    let (short_path, short_clip, short_runs) = mounted_bottom(short_gap);
    let (long_path, long_clip, _) = mounted_bottom(long_gap);
    assert_eq!(
        short_path, long_path,
        "authored cadence must never trim or otherwise move border geometry",
    );
    assert_eq!(
        short_clip, long_clip,
        "the exact CSS side-ownership wedge depends only on border geometry",
    );

    assert_eq!(
        short_path.len(),
        9,
        "four straight edges and four corner arcs"
    );
    let start = &short_path[0];
    let end = short_path.last().unwrap();
    let nearly_equal = |left: f32, right: f32| (left - right).abs() <= 1.0e-4;
    assert!(
        nearly_equal(start.x, -44.0) && nearly_equal(start.y, -36.0),
        "CSS begins the pattern at the top-left top tangent"
    );
    assert!(nearly_equal(start.x, end.x) && nearly_equal(start.y, end.y));
    assert_eq!(short_runs.len(), 2);
    assert_eq!(short_runs[0].length, DOTTED_BORDER_DASH_EPSILON);
}

#[test]
fn sub_two_cadence_patterned_edges_keep_one_on_off_pair_and_round_guard_off() {
    let round_edge_width = 2.0;
    let dotted_gap = 12.0 - DOTTED_BORDER_DASH_EPSILON;
    let mut sink = RecordingSink::default();
    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "compact",
            artboard_id: "screen",
            name: "Compact",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 8.0,
            height: 8.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Edges(ResolvedBorderEdges {
                right: Some(ResolvedBorderEdge {
                    width: 2.0,
                    color: 0xff44_5566,
                    pattern: ResolvedBorderPattern::Dash {
                        target_on: 8.0,
                        target_off: 4.0,
                        round_cap: false,
                    },
                }),
                bottom: Some(ResolvedBorderEdge {
                    width: round_edge_width,
                    color: 0xff77_8899,
                    pattern: ResolvedBorderPattern::Dash {
                        target_on: DOTTED_BORDER_DASH_EPSILON,
                        target_off: dotted_gap,
                        round_cap: true,
                    },
                }),
                ..ResolvedBorderEdges::default()
            }),
            corner_radii: None,
            fill_color: OrdinaryFillColorInput {
                background_color: None,
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    let runs_for = |side| {
        sink.calls
            .iter()
            .filter_map(|call| match call {
                Call::Object(OrdinaryViewObjectDeclaration {
                    spec:
                        OrdinaryViewObjectSpec::BorderDash {
                            side: candidate,
                            spec,
                        },
                    ..
                }) if *candidate == side => Some(spec),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let dashed_runs = runs_for(OrdinaryBorderSide::Right);
    assert_eq!(
        dashed_runs
            .iter()
            .map(|run| (run.run_index, run.length))
            .collect::<Vec<_>>(),
        vec![(0, 8.0), (1, 4.0)],
        "a short butt-dashed edge must not degrade to a continuous stroke",
    );

    let dotted_runs = runs_for(OrdinaryBorderSide::Bottom);
    assert_eq!(
        dotted_runs
            .iter()
            .map(|run| run.run_index)
            .collect::<Vec<_>>(),
        vec![0, 1],
        "a short round-dotted edge still owns one finite ON/OFF pair",
    );
    assert_eq!(dotted_runs[0].length, DOTTED_BORDER_DASH_EPSILON);
    assert_eq!(
        dotted_runs[1].length,
        dotted_gap + round_edge_width + DOTTED_BORDER_DASH_EPSILON + dotted_gap,
        "the terminal tail and phase slack extend only the final OFF run",
    );
}

#[test]
fn shadows_preserve_css_paint_order_geometry_alpha_and_feather_semantics() {
    let shadows = [
        SceneViewBoxShadow {
            color: 0x8011_2233,
            opacity: 0.5,
            offset_x: 4.0,
            offset_y: 6.0,
            blur_radius: 8.0,
            spread_distance: 3.0,
            inset: false,
        },
        SceneViewBoxShadow {
            color: 0xff44_5566,
            opacity: 0.25,
            offset_x: -2.0,
            offset_y: 1.0,
            blur_radius: 5.0,
            spread_distance: 2.0,
            inset: true,
        },
        SceneViewBoxShadow {
            color: 0xff77_8899,
            opacity: 1.0,
            offset_x: 0.0,
            offset_y: 10.0,
            blur_radius: 12.0,
            spread_distance: -1.0,
            inset: false,
        },
    ];
    let mut sink = RecordingSink::default();

    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "card",
            artboard_id: "screen",
            name: "Card",
            x: 10.0,
            y: 20.0,
            x_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
            y_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
            width: 100.0,
            height: 80.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Absent,
            corner_radii: Some(OrdinaryCornerRadii {
                top_left: 10.0,
                top_right: 10.0,
                bottom_right: 10.0,
                bottom_left: 10.0,
            }),
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xff00_0000),
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &shadows,
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    let objects = sink
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Object(declaration) => Some(declaration),
            Call::Value(_) => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        objects
            .iter()
            .map(|declaration| declaration.object())
            .collect::<Vec<_>>(),
        vec![
            OrdinaryViewObject::ShadowShape(1, true),
            OrdinaryViewObject::ShadowRectangle(1, true),
            OrdinaryViewObject::ShadowFill(1, true),
            OrdinaryViewObject::ShadowColor(1, true),
            OrdinaryViewObject::ShadowFeather(1, true),
            OrdinaryViewObject::Shape,
            OrdinaryViewObject::Rectangle,
            OrdinaryViewObject::Fill,
            OrdinaryViewObject::SolidColor,
            OrdinaryViewObject::ShadowShape(0, false),
            OrdinaryViewObject::ShadowRectangle(0, false),
            OrdinaryViewObject::ShadowFill(0, false),
            OrdinaryViewObject::ShadowColor(0, false),
            OrdinaryViewObject::ShadowFeather(0, false),
            OrdinaryViewObject::ShadowShape(2, false),
            OrdinaryViewObject::ShadowRectangle(2, false),
            OrdinaryViewObject::ShadowFill(2, false),
            OrdinaryViewObject::ShadowColor(2, false),
            OrdinaryViewObject::ShadowFeather(2, false),
        ]
    );

    let OrdinaryViewObjectSpec::ShadowRectangle { spec: inset, .. } = &objects[1].spec else {
        panic!("inset shadow must carry rectangle geometry");
    };
    for object in &objects {
        match &object.spec {
            OrdinaryViewObjectSpec::ShadowFill { spec, .. } => {
                assert_eq!(spec.rule, OrdinaryFillRule::Clockwise);
            }
            OrdinaryViewObjectSpec::Fill(spec) => {
                assert_eq!(spec.rule, OrdinaryFillRule::NonZero);
            }
            _ => {}
        }
    }
    assert_eq!((inset.width, inset.height), (96.0, 76.0));
    assert_eq!(inset.corner_radii.expect("inset radii").top_left, 8.0);

    let OrdinaryViewObjectSpec::ShadowRectangle { spec: outer, .. } = &objects[10].spec else {
        panic!("outer shadow must carry rectangle geometry");
    };
    assert_eq!((outer.width, outer.height), (106.0, 86.0));
    assert_eq!(outer.corner_radii.expect("outer radii").top_left, 13.0);

    let OrdinaryViewObjectSpec::ShadowColor { spec: color, .. } = &objects[12].spec else {
        panic!("outer shadow must carry its alpha-composed color");
    };
    assert_eq!(color.color, 0x4011_2233);

    let OrdinaryViewObjectSpec::ShadowFeather { spec: feather, .. } = &objects[13].spec else {
        panic!("outer shadow must carry feather semantics");
    };
    assert_eq!(feather.space, OrdinaryFeatherSpace::Local);
    assert_eq!(
        (
            feather.strength,
            feather.offset_x,
            feather.offset_y,
            feather.inner
        ),
        (8.0, 4.0, 6.0, false)
    );
}

#[test]
fn initial_declaration_and_hot_evaluator_share_normalization() {
    for (input, expected) in [
        (None, 1.0),
        (Some(f32::NAN), 1.0),
        (Some(f32::NEG_INFINITY), 1.0),
        (Some(-0.25), 0.0),
        (Some(0.4), 0.4),
        (Some(1.25), 1.0),
    ] {
        let mut sink = RecordingSink::default();
        mount_ordinary_view(
            OrdinaryViewInput {
                focusable: false,
                vector_geometry: None,
                node_id: "hero",
                artboard_id: "screen",
                name: "Hero",
                x: 0.0,
                y: 0.0,
                x_binding: OrdinaryViewAxisBinding::Structural,
                y_binding: OrdinaryViewAxisBinding::Structural,
                width: 120.0,
                height: 48.0,
                rotation: Some(f32::NAN),
                scale_x: Some(f32::INFINITY),
                scale_y: None,
                opacity: input,
                border: ResolvedBorder::Absent,
                corner_radii: None,
                fill_color: OrdinaryFillColorInput {
                    background_color: None,
                    color: None,
                    color_fallback: None,
                },
                background_gradient: None,
                box_shadows: &[],
            },
            OrdinaryBorderStrategy::AuthoredCenterline,
            &mut sink,
        );

        let Call::Value(declaration) = &sink.calls[6] else {
            panic!("ordinary view must declare its opacity binding");
        };
        assert_eq!(declaration.initial_value, expected);
        assert_eq!(
            declaration.rule.evaluate(input),
            OrdinaryViewValueEvaluation::Write(declaration.initial_value),
        );

        let Call::Object(shape) = &sink.calls[0] else {
            panic!("shape must be declared first");
        };
        let OrdinaryViewObjectSpec::Shape(shape) = &shape.spec else {
            panic!("shape declaration must carry shape semantics");
        };
        assert_eq!(shape.rotation, None);
        assert_eq!(shape.scale_x, None);
        assert_eq!(shape.scale_y, None);
    }
}

#[test]
fn dashed_border_declares_the_complete_semantic_subtree() {
    let mut sink = RecordingSink::default();

    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "card",
            artboard_id: "screen",
            name: "Card",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 10.0,
            height: 10.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Stroke {
                width: 2.0,
                color: 0xff44_5566,
                pattern: ResolvedBorderPattern::Dash {
                    target_on: 6.0,
                    target_off: 4.0,
                    round_cap: false,
                },
            },
            corner_radii: None,
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xff11_2233),
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    assert_eq!(
        sink.calls,
        vec![
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Artboard("screen"),
                spec: OrdinaryViewObjectSpec::Shape(OrdinaryShapeSpec {
                    name: "Card Shape".to_string(),
                    translate_x: 0.0,
                    translate_y: 0.0,
                    rotation: None,
                    scale_x: None,
                    scale_y: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::Rectangle(OrdinaryRectangleSpec {
                    name: "Card Rectangle".to_string(),
                    width: 8.0,
                    height: 8.0,
                    corner_radii: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::ContentShape(OrdinaryShapeSpec {
                    name: "Card Content Shape".to_string(),
                    translate_x: 0.0,
                    translate_y: 0.0,
                    rotation: None,
                    scale_x: None,
                    scale_y: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::ContentShape),
                spec: OrdinaryViewObjectSpec::BackgroundRectangle(OrdinaryRectangleSpec {
                    name: "Card Background Rectangle".to_string(),
                    width: 10.0,
                    height: 10.0,
                    corner_radii: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::ContentShape),
                spec: OrdinaryViewObjectSpec::Fill(OrdinaryFillSpec {
                    name: "Card Fill".to_string(),
                    rule: OrdinaryFillRule::NonZero,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Fill),
                spec: OrdinaryViewObjectSpec::SolidColor(OrdinarySolidColorSpec {
                    name: "Card Color".to_string(),
                    color: 0xff11_2233,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::ClipShape(OrdinaryShapeSpec {
                    name: "Card Clip Shape".to_string(),
                    translate_x: 0.0,
                    translate_y: 0.0,
                    rotation: None,
                    scale_x: None,
                    scale_y: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::ClipShape),
                spec: OrdinaryViewObjectSpec::ClipRectangle(OrdinaryRectangleSpec {
                    name: "Card Clip Rectangle".to_string(),
                    width: 6.0,
                    height: 6.0,
                    corner_radii: None,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
                spec: OrdinaryViewObjectSpec::Stroke(OrdinaryStrokeSpec {
                    name: "Card Stroke".to_string(),
                    thickness: 2.0,
                    cap: OrdinaryStrokeCap::Butt,
                    join: OrdinaryStrokeJoin::Miter,
                    transform_affects_stroke: true,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Stroke),
                spec: OrdinaryViewObjectSpec::StrokeColor(OrdinarySolidColorSpec {
                    name: "Card Stroke Color".to_string(),
                    color: 0xff44_5566,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Stroke),
                spec: OrdinaryViewObjectSpec::DashPath(OrdinaryDashPathSpec {
                    name: "Card Stroke Dash Path".to_string(),
                    offset: 0.0,
                    offset_is_percentage: false,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::DashPath),
                spec: OrdinaryViewObjectSpec::Dash(OrdinaryDashSpec {
                    run_index: 0,
                    name: "Card Stroke Dash on 0".to_string(),
                    length: 6.0,
                    length_is_percentage: false,
                }),
            }),
            Call::Object(OrdinaryViewObjectDeclaration {
                node_id: "card",
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::DashPath),
                spec: OrdinaryViewObjectSpec::Dash(OrdinaryDashSpec {
                    run_index: 1,
                    name: "Card Stroke Dash off 1".to_string(),
                    length: 4.0,
                    length_is_percentage: false,
                }),
            }),
            Call::Value(OrdinaryViewValueDeclaration {
                node_id: "card",
                rule: OrdinaryViewValueRule::ShapeTranslateX {
                    binding: OrdinaryViewAxisBinding::Structural,
                    center_offset: 5.0,
                },
                initial_value: 5.0,
            }),
            Call::Value(OrdinaryViewValueDeclaration {
                node_id: "card",
                rule: OrdinaryViewValueRule::ShapeTranslateY {
                    binding: OrdinaryViewAxisBinding::Structural,
                    center_offset: 5.0,
                },
                initial_value: 5.0,
            }),
            Call::Value(OrdinaryViewValueDeclaration {
                node_id: "card",
                rule: OrdinaryViewValueRule::ShapeWorldOpacity { default_value: 1.0 },
                initial_value: 1.0,
            }),
        ]
    );
}

#[test]
fn dotted_border_rounds_the_join_at_the_closed_path_seam() {
    let mut sink = RecordingSink::default();
    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "card",
            artboard_id: "screen",
            name: "Card",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 100.0,
            height: 80.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Stroke {
                width: 4.0,
                color: 0xff44_5566,
                pattern: ResolvedBorderPattern::Dash {
                    target_on: DOTTED_BORDER_DASH_EPSILON,
                    target_off: 8.0 - DOTTED_BORDER_DASH_EPSILON,
                    round_cap: true,
                },
            },
            corner_radii: None,
            fill_color: OrdinaryFillColorInput {
                background_color: None,
                color: None,
                color_fallback: None,
            },
            background_gradient: None,
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );
    let strokes: Vec<_> = sink
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Object(OrdinaryViewObjectDeclaration {
                spec: OrdinaryViewObjectSpec::Stroke(stroke),
                ..
            }) => Some(stroke),
            _ => None,
        })
        .collect();
    assert_eq!(strokes.len(), 1);
    assert_eq!(strokes[0].cap, OrdinaryStrokeCap::Round);
    // A dash straddling the closure still has a join. Miter would turn the
    // first dot into a square corner even though both open caps are round.
    assert_eq!(strokes[0].join, OrdinaryStrokeJoin::Round);
}

#[test]
fn fill_color_resolver_owns_precedence_and_fallbacks() {
    for (input, expected) in [
        (
            OrdinaryFillColorInput {
                background_color: Some(0xff01_0203),
                color: Some(0xff04_0506),
                color_fallback: Some("text"),
            },
            0xff01_0203,
        ),
        (
            OrdinaryFillColorInput {
                background_color: None,
                color: Some(0xff04_0506),
                color_fallback: Some("text"),
            },
            0xff04_0506,
        ),
        (
            OrdinaryFillColorInput {
                background_color: None,
                color: None,
                color_fallback: Some("text"),
            },
            0xffff_ffff,
        ),
        (
            OrdinaryFillColorInput {
                background_color: None,
                color: None,
                color_fallback: Some("transparent"),
            },
            0x0000_0000,
        ),
        (
            OrdinaryFillColorInput {
                background_color: None,
                color: None,
                color_fallback: None,
            },
            0xff2a_5fff,
        ),
    ] {
        assert_eq!(resolve_ordinary_view_fill_color(input), expected);
    }
}

#[test]
fn authored_border_resolution_preserves_solid_edges_and_solid_degradation() {
    let resolve = |style: serde_json::Value| {
        let style = style.as_object().expect("style object").clone();
        resolve_authored_border(&style, &JsonMap::new(), 0xffaa_bbcc)
    };

    assert_eq!(
        resolve(json!({ "borderWidth": 2 })),
        ResolvedBorder::Stroke {
            width: 2.0,
            color: 0xffaa_bbcc,
            pattern: ResolvedBorderPattern::Solid,
        }
    );
    assert_eq!(
        resolve(json!({ "borderWidth": 2, "borderLeftWidth": 0 })),
        ResolvedBorder::Edges(ResolvedBorderEdges {
            top: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
            right: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
            bottom: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
            left: None,
        })
    );
    assert_eq!(
        resolve(json!({ "borderTopWidth": 2, "borderLeftWidth": 1 })),
        ResolvedBorder::Edges(ResolvedBorderEdges {
            top: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
            right: None,
            bottom: None,
            left: Some(ResolvedBorderEdge {
                width: 1.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
        })
    );
    assert_eq!(
        resolve(json!({
            "borderWidth": 2,
            "borderColor": "#334455",
            "borderBottomColor": "#112233"
        })),
        ResolvedBorder::Edges(ResolvedBorderEdges {
            top: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xff33_4455,
                pattern: ResolvedBorderPattern::Solid,
            }),
            right: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xff33_4455,
                pattern: ResolvedBorderPattern::Solid,
            }),
            bottom: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xff11_2233,
                pattern: ResolvedBorderPattern::Solid,
            }),
            left: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xff33_4455,
                pattern: ResolvedBorderPattern::Solid,
            }),
        })
    );
    assert_eq!(
        resolve(json!({ "borderWidth": 2, "borderStyle": "none" })),
        ResolvedBorder::Absent
    );
    assert_eq!(
        resolve(json!({ "borderWidth": 2, "borderStyle": "hidden" })),
        ResolvedBorder::Absent
    );
    assert_eq!(
        resolve(json!({
            "borderWidth": 2,
            "borderStyle": "solid",
            "borderTopStyle": "hidden"
        })),
        ResolvedBorder::Edges(ResolvedBorderEdges {
            top: None,
            right: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
            bottom: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
            left: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xffaa_bbcc,
                pattern: ResolvedBorderPattern::Solid,
            }),
        })
    );
    assert_eq!(
        resolve(json!({
            "border": "2px solid #445566",
            "borderTop": "2px none #445566"
        })),
        ResolvedBorder::Edges(ResolvedBorderEdges {
            top: None,
            right: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xff44_5566,
                pattern: ResolvedBorderPattern::Solid,
            }),
            bottom: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xff44_5566,
                pattern: ResolvedBorderPattern::Solid,
            }),
            left: Some(ResolvedBorderEdge {
                width: 2.0,
                color: 0xff44_5566,
                pattern: ResolvedBorderPattern::Solid,
            }),
        })
    );
    assert_eq!(
        resolve(json!({
            "borderWidth": 2,
            "borderStyle": "dashed",
            "borderColor": "#445566"
        })),
        ResolvedBorder::Stroke {
            width: 2.0,
            color: 0xff44_5566,
            pattern: ResolvedBorderPattern::Dash {
                target_on: 6.0,
                target_off: 4.0,
                round_cap: false,
            },
        }
    );
    let mixed = resolve(json!({
        "borderWidth": 4,
        "borderStyle": "solid",
        "borderTopStyle": "dashed",
        "borderBottomStyle": "dotted",
        "borderRightColor": "#112233"
    }));
    let ResolvedBorder::Edges(mixed) = mixed else {
        panic!("mixed side patterns require explicit edges");
    };
    assert_eq!(
        mixed.top.expect("top").pattern,
        ResolvedBorderPattern::Dash {
            target_on: 8.0,
            target_off: 4.0,
            round_cap: false,
        }
    );
    assert_eq!(
        mixed.bottom.expect("bottom").pattern,
        ResolvedBorderPattern::Dash {
            target_on: DOTTED_BORDER_DASH_EPSILON,
            target_off: 8.0 - DOTTED_BORDER_DASH_EPSILON,
            round_cap: true,
        }
    );
    assert_eq!(mixed.right.expect("right").color, 0xff11_2233);
    assert_eq!(
        mixed.left.expect("left").pattern,
        ResolvedBorderPattern::Solid
    );

    begin_style_drop_collection();
    assert_eq!(
        resolve(json!({
            "borderWidth": 2,
            "borderStyle": "double",
            "borderColor": "#445566"
        })),
        ResolvedBorder::Stroke {
            width: 2.0,
            color: 0xff44_5566,
            pattern: ResolvedBorderPattern::Solid,
        }
    );
    let report = take_style_drops();
    assert_eq!(report.total, 1);
    assert_eq!(report.drops.len(), 1);
    assert_eq!(report.drops[0].property.as_deref(), Some("borderStyle"));
    assert_eq!(report.drops[0].reason, StyleDropReason::UnsupportedValue);

    begin_style_drop_collection();
    assert_eq!(
        resolve(json!({
            "borderWidth": 2,
            "border": "2px double #445566"
        })),
        ResolvedBorder::Stroke {
            width: 2.0,
            color: 0xff44_5566,
            pattern: ResolvedBorderPattern::Solid,
        }
    );
    let report = take_style_drops();
    assert_eq!(report.total, 1);
    assert_eq!(report.drops.len(), 1);
    assert_eq!(report.drops[0].property.as_deref(), Some("border"));
    assert_eq!(report.drops[0].reason, StyleDropReason::UnsupportedValue);
}

#[test]
fn background_gradient_replaces_the_solid_fill_paint() {
    let gradient = SceneViewGradient {
        angle_deg: 180.0,
        radial: None,
        box_width: 0.0,
        box_height: 0.0,
        stops: vec![
            SceneViewGradientStop {
                color: 0xff09_0e38,
                position: 0.0,
            },
            SceneViewGradientStop {
                color: 0xff05_0410,
                position: 1.0,
            },
        ],
    };
    let mut sink = RecordingSink::default();

    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "hero",
            artboard_id: "screen",
            name: "Hero",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 400.0,
            height: 800.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Absent,
            corner_radii: None,
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0x0000_0000),
                color: Some(0x0000_0000),
                color_fallback: None,
            },
            background_gradient: Some(&gradient),
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    let objects = sink
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Object(declaration) => Some(declaration),
            Call::Value(_) => None,
        })
        .collect::<Vec<_>>();
    assert!(
        objects
            .iter()
            .all(|declaration| !matches!(declaration.object(), OrdinaryViewObject::SolidColor)),
        "gradient views must not also declare a solid fill color",
    );
    // 180deg spans top-to-bottom; the rectangle path is centered on the shape
    // origin, so the line runs -h/2 .. h/2 at x = 0.
    assert_eq!(
        objects[3],
        &OrdinaryViewObjectDeclaration {
            node_id: "hero",
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::Fill),
            spec: OrdinaryViewObjectSpec::LinearGradient(OrdinaryLinearGradientSpec {
                name: "Hero Gradient".to_string(),
                start_x: 0.0,
                start_y: -400.0,
                end_x: 0.0,
                end_y: 400.0,
                opacity: 1.0,
            }),
        }
    );
    assert_eq!(
        objects[4],
        &OrdinaryViewObjectDeclaration {
            node_id: "hero",
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::LinearGradient),
            spec: OrdinaryViewObjectSpec::GradientStop(OrdinaryGradientStopSpec {
                stop_index: 0,
                name: "Hero Gradient Stop 0".to_string(),
                color: 0xff09_0e38,
                position: 0.0,
            }),
        }
    );
    assert_eq!(
        objects[5],
        &OrdinaryViewObjectDeclaration {
            node_id: "hero",
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::LinearGradient),
            spec: OrdinaryViewObjectSpec::GradientStop(OrdinaryGradientStopSpec {
                stop_index: 1,
                name: "Hero Gradient Stop 1".to_string(),
                color: 0xff05_0410,
                position: 1.0,
            }),
        }
    );
}

/// A radial background on a view with no layout box is a circle placed
/// over the view's own box: `circle closest-side at 25% 20px` on a box 200
/// by 100 has its center at (50, 20) and a radius of 20, the distance to
/// the top side. The rectangle's center is the shape's origin, so the
/// center is at (-50, -30) there.
#[test]
fn radial_background_gradient_is_placed_over_the_views_box() {
    let gradient = SceneViewGradient {
        angle_deg: 180.0,
        radial: Some(nuxie_scene_compiler::CssRadialGradient {
            circle: true,
            size: nuxie_scene_compiler::CssRadialSize::ClosestSide,
            center_x: nuxie_scene_compiler::CssLengthPercent::Percent(25.0),
            center_y: nuxie_scene_compiler::CssLengthPercent::Px(20.0),
        }),
        box_width: 0.0,
        box_height: 0.0,
        stops: vec![
            SceneViewGradientStop {
                color: 0xffff_ffff,
                position: 0.0,
            },
            SceneViewGradientStop {
                color: 0x00ff_ffff,
                position: 1.0,
            },
        ],
    };
    let mut sink = RecordingSink::default();
    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
            vector_geometry: None,
            node_id: "glow",
            artboard_id: "screen",
            name: "Glow",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 200.0,
            height: 100.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Absent,
            corner_radii: None,
            fill_color: OrdinaryFillColorInput {
                background_color: None,
                color: None,
                color_fallback: None,
            },
            background_gradient: Some(&gradient),
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );
    let gradients = sink
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Object(declaration) => Some(&declaration.spec),
            Call::Value(_) => None,
        })
        .filter(|spec| {
            matches!(
                spec,
                OrdinaryViewObjectSpec::LinearGradient(_) | OrdinaryViewObjectSpec::RadialGradient(_)
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        gradients,
        vec![&OrdinaryViewObjectSpec::RadialGradient(
            OrdinaryLinearGradientSpec {
                name: "Glow Gradient".to_string(),
                start_x: -50.0,
                start_y: -30.0,
                end_x: -30.0,
                end_y: -30.0,
                opacity: 1.0,
            }
        )]
    );
}

#[test]
fn degenerate_background_gradient_falls_back_to_the_solid_fill() {
    let gradient = SceneViewGradient {
        angle_deg: 180.0,
        radial: None,
        box_width: 0.0,
        box_height: 0.0,
        stops: vec![SceneViewGradientStop {
            color: 0xff09_0e38,
            position: 0.0,
        }],
    };
    let mut sink = RecordingSink::default();

    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
                vector_geometry: None,
            node_id: "hero",
            artboard_id: "screen",
            name: "Hero",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 400.0,
            height: 800.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Absent,
            corner_radii: None,
            fill_color: OrdinaryFillColorInput {
                background_color: Some(0xff11_2233),
                color: None,
                color_fallback: None,
            },
            background_gradient: Some(&gradient),
            box_shadows: &[],
        },
        OrdinaryBorderStrategy::AuthoredCenterline,
        &mut sink,
    );

    assert!(sink.calls.iter().any(|call| matches!(
        call,
        Call::Object(OrdinaryViewObjectDeclaration {
            spec: OrdinaryViewObjectSpec::SolidColor(spec),
            ..
        }) if spec.color == 0xff11_2233
    )));
    assert!(!sink.calls.iter().any(|call| matches!(
        call,
        Call::Object(OrdinaryViewObjectDeclaration {
            spec: OrdinaryViewObjectSpec::LinearGradient(_),
            ..
        })
    )));
}
