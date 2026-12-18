use nuxie_scene_compiler::ordinary_view_rule::OrdinaryViewAxisBinding;
use nuxie_scene_compiler::text_rule::{
    TextFillRule, TextModifierSpec, TextObject, TextObjectDeclaration, TextObjectSpec,
    TextRangeSpec, TextRelationship, TextRelationshipKind, TextRunInput, TextSizing, TextTarget,
    TextValueRunSpec, TextViewInput, TextViewInputSlot, TextViewSceneSlot, TextViewSink,
    TextViewSpec, TextViewValueDeclaration, TextViewValueEvaluation, TextViewValueRule,
    TextWordBreak, TextWrap, mount_text_view, text_view_input,
};
use nuxie_scene_compiler::{
    SceneTextModifier, SceneTextModifierRange, SceneView, SceneViewAxisSizing, SceneViewTextRun,
};

#[derive(Debug, Default, PartialEq)]
struct RecordingSink {
    declarations: Vec<TextObjectDeclaration>,
    values: Vec<TextViewValueDeclaration>,
}

impl TextViewSink for RecordingSink {
    fn object(&mut self, declaration: TextObjectDeclaration) {
        self.declarations.push(declaration);
    }

    fn value(&mut self, declaration: TextViewValueDeclaration) {
        self.values.push(declaration);
    }
}

#[test]
fn styled_first_run_gets_the_elements_empty_strut() {
    let element = SceneView {
        component_type: Some("Text".into()),
        font_family: Some("Roboto".into()),
        font_size: Some(16.0),
        line_height: Some(24.0),
        text_value: Some("A\nB".into()),
        text_runs: vec![
            SceneViewTextRun {
                text: Some("A".into()),
                font_size: Some(28.0),
                line_height: Some(36.0),
                ..SceneViewTextRun::default()
            },
            SceneViewTextRun {
                text: Some("\nB".into()),
                ..SceneViewTextRun::default()
            },
        ],
        ..SceneView::default()
    };
    let input = text_view_input(&element);
    assert_eq!(
        input
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<Vec<_>>(),
        ["", "A", "\nB"]
    );
    assert_eq!(
        (input.runs[0].font_size, input.runs[0].line_height),
        (16.0, 24.0)
    );
    assert_eq!(
        (input.runs[1].font_size, input.runs[1].line_height),
        (28.0, 36.0)
    );
    assert_eq!(
        input
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        "A\nB"
    );
    let mut sink = RecordingSink::default();
    mount_text_view(input, &mut sink);
    assert!(sink.declarations.iter().any(|declaration| matches!(
        &declaration.spec,
        TextObjectSpec::ValueRun(run) if run.run_index == 0 && run.text.is_empty()
    )));
}

#[test]
fn matching_first_run_preserves_the_existing_text_declarations() {
    let plain = SceneView {
        component_type: Some("Text".into()),
        font_family: Some("Roboto".into()),
        font_size: Some(16.0),
        line_height: Some(24.0),
        text_value: Some("Before".into()),
        ..SceneView::default()
    };
    let explicit = SceneView {
        text_runs: vec![SceneViewTextRun {
            text: Some("Before".into()),
            font_family: Some("Roboto".into()),
            font_weight: Some(serde_json::json!(400)),
            font_style: Some("normal".into()),
            font_size: Some(16.0),
            line_height: Some(24.0),
            letter_spacing: Some(0.0),
            ..SceneViewTextRun::default()
        }],
        ..plain.clone()
    };
    let mut before = RecordingSink::default();
    mount_text_view(text_view_input(&plain), &mut before);
    let mut after = RecordingSink::default();
    mount_text_view(text_view_input(&explicit), &mut after);
    assert_eq!(before, after);

    let rich = SceneView {
        text_runs: vec![
            SceneViewTextRun {
                text: Some("Before".into()),
                ..SceneViewTextRun::default()
            },
            SceneViewTextRun {
                text: Some(" span".into()),
                font_size: Some(28.0),
                ..SceneViewTextRun::default()
            },
        ],
        ..plain
    };
    let input = text_view_input(&rich);
    assert_eq!(input.runs.len(), 2);
    assert_eq!(input.runs[0].text, "Before");
}

#[test]
fn strut_comparison_uses_resolved_font_metrics_and_keeps_inputs_unchanged() {
    let element = SceneView {
        component_type: Some("Text".into()),
        font_family: Some("Roboto".into()),
        font_size: Some(16.0),
        line_height: Some(24.0),
        ..SceneView::default()
    };
    for run in [
        SceneViewTextRun {
            font_family: Some("Inter".into()),
            ..SceneViewTextRun::default()
        },
        SceneViewTextRun {
            font_weight: Some(serde_json::json!(700)),
            ..SceneViewTextRun::default()
        },
        SceneViewTextRun {
            font_style: Some("italic".into()),
            ..SceneViewTextRun::default()
        },
        SceneViewTextRun {
            font_size: Some(28.0),
            ..SceneViewTextRun::default()
        },
        SceneViewTextRun {
            line_height: Some(36.0),
            ..SceneViewTextRun::default()
        },
    ] {
        let view = SceneView {
            text_runs: vec![SceneViewTextRun {
                text: Some("A".into()),
                ..run
            }],
            ..element.clone()
        };
        assert_eq!(text_view_input(&view).runs.len(), 2);
        if view.text_runs[0].font_family.as_deref() == Some("Inter") {
            let assets =
                nuxie_scene_compiler::asset_plan::build_rive_scene_asset_plan(&[view.clone()]);
            assert_eq!(
                assets
                    .fonts
                    .iter()
                    .map(|font| font.family.as_str())
                    .collect::<Vec<_>>(),
                ["Roboto", "Inter"]
            );
        }
        let field = SceneView {
            component_type: Some("TextInput".into()),
            ..view
        };
        assert_eq!(text_view_input(&field).runs.len(), 1);
    }
}

#[test]
fn letter_spacing_alone_does_not_add_a_strut() {
    let input = text_view_input(&SceneView {
        component_type: Some("Text".into()),
        font_size: Some(16.0),
        line_height: Some(24.0),
        letter_spacing: Some(0.0),
        text_runs: vec![SceneViewTextRun {
            text: Some("A".into()),
            letter_spacing: Some(2.0),
            ..SceneViewTextRun::default()
        }],
        ..SceneView::default()
    });
    assert_eq!(input.runs.len(), 1);
    assert_eq!(input.runs[0].text, "A");
    assert_eq!(input.runs[0].letter_spacing, 2.0);
}

#[test]
fn input_viewport_preserves_padding_and_leaves_glyph_alignment_to_native_input() {
    let field = SceneView {
        component_type: Some("TextInput".into()),
        x: 20.0,
        y: 100.0,
        width: 300.0,
        height: 56.0,
        font_size: Some(16.0),
        text_value: Some("Plan name".into()),
        y_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 3.0 },
        ..SceneView::default()
    };
    let text = text_view_input(&field);
    assert_eq!(text.y, 100.0);
    assert_eq!(text.height, 56.0);
    assert_eq!(field.text_content_box().y, text.y);
    assert_eq!(field.text_content_box().height, text.height);
    assert_eq!(text.y_binding, OrdinaryViewAxisBinding::DirectPx { origin_offset: 3.0 });
    assert_eq!(field.y, 100.0);
    assert_eq!(field.height, 56.0);

    let padded = SceneView {
        line_height: Some(20.0),
        text_content_insets: Some(nuxie_scene_compiler::SceneViewTextContentInsets {
            top: 6.0, right: 12.0, bottom: 10.0, left: 12.0,
        }),
        ..field.clone()
    };
    let text = text_view_input(&padded);
    assert_eq!((text.x, text.y, text.width, text.height), (32.0, 106.0, 276.0, 40.0));

    let label = SceneView { component_type: Some("Text".into()), ..field.clone() };
    assert_eq!(text_view_input(&label).y, 100.0);

    let multiline = SceneView { multiline: Some(true), ..field };
    let text = text_view_input(&multiline);
    assert_eq!(text.y, 100.0);
    assert_eq!(text.height, 56.0);
}

#[test]
fn text_wrap_decides_the_mode_before_white_space() {
    for (text_wrap, text_mode) in [
        (None, None),
        (Some("wrap"), Some(TextWrap::Wrap)),
        (Some("nowrap"), Some(TextWrap::NoWrap)),
        (Some("balance"), Some(TextWrap::Wrap)),
        (Some("pretty"), Some(TextWrap::Wrap)),
        (Some("noWrap"), Some(TextWrap::NoWrap)),
    ] {
        for (white_space, white_space_mode) in [
            (None, TextWrap::Wrap),
            (Some("normal"), TextWrap::Wrap),
            (Some("nowrap"), TextWrap::NoWrap),
            (Some("pre"), TextWrap::NoWrap),
            (Some("pre-wrap"), TextWrap::Wrap),
            (Some("pre-line"), TextWrap::Wrap),
        ] {
            let input = text_view_input(&SceneView {
                component_type: Some("Text".into()),
                text_value: Some("aaaa aaaaaaaa".into()),
                text_wrap: text_wrap.map(str::to_string),
                text_white_space: white_space.map(str::to_string),
                ..SceneView::default()
            });
            assert_eq!(
                input.wrap, text_mode.unwrap_or(white_space_mode),
                "text-wrap {text_wrap:?}, white-space {white_space:?}"
            );
        }
    }
}

#[test]
fn ellipsis_keeps_one_line_with_every_wrap_style() {
    for text_wrap in [
        None, Some("wrap"), Some("nowrap"), Some("balance"), Some("pretty"),
    ] {
        let input = text_view_input(&SceneView {
            component_type: Some("Text".into()),
            text_value: Some("aaaa aaaaaaaa".into()),
            text_wrap: text_wrap.map(str::to_string),
            text_white_space: Some("normal".into()),
            text_overflow: Some("ellipsis".into()),
            ..SceneView::default()
        });
        assert_eq!(input.wrap, TextWrap::NoWrap, "text-wrap {text_wrap:?}");
    }
}

#[test]
fn wrapped_static_text_materializes_css_em_dash_break_opportunities() {
    let wrapped = text_view_input(&SceneView {
        text_value: Some("Everything smarter—powered by Pro.".into()),
        text_wrap: Some("wrap".into()),
        ..SceneView::default()
    });
    assert_eq!(
        wrapped.runs[0].text,
        "Everything smarter—\u{200b}powered by Pro."
    );

    let no_wrap = text_view_input(&SceneView {
        text_value: Some("Everything smarter—powered by Pro.".into()),
        text_wrap: Some("nowrap".into()),
        ..SceneView::default()
    });
    assert_eq!(no_wrap.runs[0].text, "Everything smarter—powered by Pro.");
}

/// CSS breaks a line inside a word only when `overflow-wrap` or
/// `word-break` asks for it; `word-break: break-all` wins over
/// `overflow-wrap`. A text field breaks long words, as a textarea does.
#[test]
fn word_breaking_follows_css_overflow_wrap_and_word_break() {
    for (component_type, overflow_wrap, word_break, expected) in [
        ("Text", None, None, TextWordBreak::Normal),
        (
            "Text",
            Some("normal"),
            Some("normal"),
            TextWordBreak::Normal,
        ),
        ("Text", Some("break-word"), None, TextWordBreak::BreakWord),
        ("Text", Some("anywhere"), None, TextWordBreak::BreakWord),
        ("Text", None, Some("break-word"), TextWordBreak::BreakWord),
        ("Text", None, Some("break-all"), TextWordBreak::BreakAll),
        (
            "Text",
            Some("anywhere"),
            Some("break-all"),
            TextWordBreak::BreakAll,
        ),
        ("TextInput", None, None, TextWordBreak::BreakWord),
        (
            "TextInput",
            None,
            Some("break-all"),
            TextWordBreak::BreakAll,
        ),
    ] {
        let input = text_view_input(&SceneView {
            component_type: Some(component_type.into()),
            text_value: Some("843 JUMPING JACKS".into()),
            text_overflow_wrap: overflow_wrap.map(str::to_string),
            text_word_break: word_break.map(str::to_string),
            ..SceneView::default()
        });
        assert_eq!(
            input.word_break, expected,
            "{component_type} overflow-wrap {overflow_wrap:?} word-break {word_break:?}"
        );
        let mut sink = RecordingSink::default();
        mount_text_view(input, &mut sink);
        let Some(TextObjectSpec::Text(text)) = sink.declarations.first().map(|d| &d.spec) else {
            panic!("the text root is declared first");
        };
        assert_eq!(text.word_break, expected);
    }
}

#[test]
fn normal_line_height_uses_the_rive_natural_line_height_sentinel() {
    let input = text_view_input(&SceneView {
        font_size: Some(30.0),
        line_height: None,
        text_value: Some("Normal".into()),
        ..SceneView::default()
    });
    assert_eq!(input.runs[0].line_height, 36.0);
    assert!(!input.runs[0].line_height_is_authored);
    let mut sink = RecordingSink::default();

    mount_text_view(input, &mut sink);

    let style = sink
        .declarations
        .iter()
        .find_map(|declaration| match &declaration.spec {
            TextObjectSpec::StylePaint(spec) => Some(spec),
            _ => None,
        })
        .expect("text style paint declaration");
    assert_eq!(style.line_height, -1.0);
}

#[test]
fn text_sizing_uses_the_upstream_wrapper_measurement_contract() {
    // Hug-width Text measures its words independently of the wrapper's height.
    for (component_type, width, height, expected) in [
        (
            "Text",
            SceneViewAxisSizing::Fixed,
            SceneViewAxisSizing::Fixed,
            TextSizing::Fixed,
        ),
        (
            "Text",
            SceneViewAxisSizing::Hug,
            SceneViewAxisSizing::Fixed,
            TextSizing::AutoWidth,
        ),
        (
            "Text",
            SceneViewAxisSizing::Hug,
            SceneViewAxisSizing::Hug,
            TextSizing::AutoWidth,
        ),
        (
            "Text",
            SceneViewAxisSizing::Fixed,
            SceneViewAxisSizing::Hug,
            TextSizing::AutoWidth,
        ),
        (
            "Text",
            SceneViewAxisSizing::Fill,
            SceneViewAxisSizing::Hug,
            TextSizing::AutoWidth,
        ),
        (
            "Text",
            SceneViewAxisSizing::Hug,
            SceneViewAxisSizing::Fill,
            TextSizing::AutoWidth,
        ),
        (
            "TextInput",
            SceneViewAxisSizing::Hug,
            SceneViewAxisSizing::Hug,
            TextSizing::Fixed,
        ),
    ] {
        let scene_view = SceneView {
            component_type: Some(component_type.to_string()),
            text_value: Some("Value".to_string()),
            width_sizing: width,
            height_sizing: height,
            ..SceneView::default()
        };

        assert_eq!(
            text_view_input(&scene_view).sizing,
            expected,
            "{component_type} with {width:?}/{height:?}"
        );
    }
}

#[test]
fn empty_text_keeps_wrapper_measurement_for_later_bound_values() {
    let text = text_view_input(&SceneView {
        component_type: Some("Text".into()),
        text_value: Some(String::new()),
        width_sizing: SceneViewAxisSizing::Fill,
        height_sizing: SceneViewAxisSizing::Hug,
        ..SceneView::default()
    });

    assert_eq!(text.sizing, TextSizing::AutoWidth);
}

#[test]
fn value_rules_preserve_direct_axis_provenance_and_total_opacity_semantics() {
    let x = TextViewValueRule::TextTranslateX {
        binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 3.0 },
    };
    assert_eq!(x.input(), TextViewInputSlot::X);
    assert_eq!(x.target(), TextViewSceneSlot::TextTranslateX);
    assert_eq!(x.scene_default_value(), None);
    assert_eq!(x.initial(12.0), 12.0);
    assert_eq!(x.evaluate(Some(12.0)), TextViewValueEvaluation::Write(15.0));
    assert_eq!(x.evaluate(None), TextViewValueEvaluation::Structural);

    let y = TextViewValueRule::TextTranslateY {
        binding: OrdinaryViewAxisBinding::Structural,
    };
    assert_eq!(y.input(), TextViewInputSlot::Y);
    assert_eq!(y.target(), TextViewSceneSlot::TextTranslateY);
    assert_eq!(y.evaluate(Some(24.0)), TextViewValueEvaluation::Structural);

    let opacity = TextViewValueRule::TextWorldOpacity { default_value: 1.0 };
    assert_eq!(opacity.input(), TextViewInputSlot::Opacity);
    assert_eq!(opacity.target(), TextViewSceneSlot::TextWorldOpacity);
    assert_eq!(opacity.scene_default_value(), Some(1.0));
    for (input, expected) in [
        (None, 1.0),
        (Some(f32::NAN), 1.0),
        (Some(-0.25), 0.0),
        (Some(0.4), 0.4),
        (Some(1.25), 1.0),
    ] {
        assert_eq!(
            opacity.evaluate(input),
            TextViewValueEvaluation::Write(expected)
        );
    }
}

#[test]
fn declares_the_complete_text_subtree_and_its_semantic_relationships() {
    let mut sink = RecordingSink::default();

    mount_text_view(
        TextViewInput {
            node_id: "headline".to_string(),
            artboard_id: "screen".to_string(),
            name: "Headline".to_string(),
            text_name: "headline-rendered".to_string(),
            x: 12.0,
            y: 24.0,
            x_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 3.0 },
            y_binding: OrdinaryViewAxisBinding::Structural,
            width: 160.0,
            height: 48.0,
            sizing: TextSizing::Fixed,
            rotation: Some(0.25),
            scale_x: Some(1.5),
            scale_y: Some(0.75),
            opacity: Some(0.4),
            align: nuxie_scene_compiler::text_rule::TextAlign::Center,
            wrap: nuxie_scene_compiler::text_rule::TextWrap::NoWrap,
            word_break: TextWordBreak::BreakAll,
            overflow: nuxie_scene_compiler::text_rule::TextOverflow::Ellipsis,
            runs: vec![nuxie_scene_compiler::text_rule::TextRunInput {
                text: "HELLO".to_string(),
                font_size: 20.0,
                line_height: 28.0,
                line_height_is_authored: true,
                scales_with_device: true,
                letter_spacing: 1.5,
                color: 0xff11_2233,
                decoration: 0,
                font_request_key: "Inter::700::normal".to_string(),
                font_asset_name: "inter-bold".to_string(),
            }],
            modifiers: Vec::new(),
        },
        &mut sink,
    );

    assert_eq!(sink.declarations.len(), 6);
    assert_eq!(
        sink.declarations[0],
        TextObjectDeclaration {
            node_id: "headline".to_string(),
            spec: TextObjectSpec::Text(TextViewSpec {
                name: "headline-rendered".to_string(),
                width: 160.0,
                height: 48.0,
                rotation: Some(0.25),
                scale_x: Some(1.5),
                scale_y: Some(0.75),
                sizing: nuxie_scene_compiler::text_rule::TextSizing::Fixed,
                align: nuxie_scene_compiler::text_rule::TextAlign::Center,
                wrap: nuxie_scene_compiler::text_rule::TextWrap::NoWrap,
                word_break: TextWordBreak::BreakAll,
                overflow: nuxie_scene_compiler::text_rule::TextOverflow::Ellipsis,
            }),
            relationships: vec![TextRelationship {
                target: TextTarget::Artboard("screen".to_string()),
                kind: TextRelationshipKind::ParentChild,
            }],
        }
    );
    assert_eq!(sink.values.len(), 3);
    assert_eq!(sink.values[0].node_id, "headline");
    assert_eq!(sink.values[0].rule.input(), TextViewInputSlot::X);
    assert_eq!(
        sink.values[0].rule.target(),
        TextViewSceneSlot::TextTranslateX
    );
    assert_eq!(sink.values[0].initial_value, 12.0);
    assert_eq!(
        sink.values[0].rule,
        TextViewValueRule::TextTranslateX {
            binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 3.0 },
        }
    );
    assert_eq!(
        sink.values[1].rule,
        TextViewValueRule::TextTranslateY {
            binding: OrdinaryViewAxisBinding::Structural,
        }
    );
    assert_eq!(sink.values[1].initial_value, 24.0);
    assert_eq!(
        sink.values[2].rule,
        TextViewValueRule::TextWorldOpacity { default_value: 1.0 }
    );
    assert_eq!(sink.values[2].initial_value, 0.4);
    assert_eq!(
        sink.declarations[1].spec,
        TextObjectSpec::ValueRun(TextValueRunSpec {
            run_index: 0,
            name: "headline-rendered Run".to_string(),
            text: "HELLO".to_string(),
        })
    );
    assert_eq!(
        sink.declarations[1].relationships,
        vec![
            TextRelationship {
                target: TextTarget::Object(TextObject::Text),
                kind: TextRelationshipKind::ParentChild,
            },
            TextRelationship {
                target: TextTarget::Object(TextObject::StylePaint(0)),
                kind: TextRelationshipKind::ExplicitReference,
            },
        ]
    );
    assert!(matches!(
        sink.declarations[2].spec,
        TextObjectSpec::StylePaint(_)
    ));
    assert_eq!(
        sink.declarations[3].spec,
        TextObjectSpec::Fill(nuxie_scene_compiler::text_rule::TextFillSpec {
            run_index: 0,
            name: "Headline Fill".to_string(),
            rule: TextFillRule::NonZero,
        })
    );
    assert!(matches!(
        sink.declarations[4].spec,
        TextObjectSpec::SolidColor(_)
    ));
    assert!(matches!(
        sink.declarations[5].spec,
        TextObjectSpec::FontAsset(_)
    ));
}

fn two_runs(modifiers: Vec<SceneTextModifier>) -> TextViewInput {
    let run = |text: &str| TextRunInput {
        text: text.to_string(),
        font_size: 20.0,
        line_height: 28.0,
        line_height_is_authored: true,
        scales_with_device: true,
        letter_spacing: 0.0,
        color: 0xff11_2233,
        decoration: 0,
        font_request_key: "Inter::400::normal".to_string(),
        font_asset_name: "inter".to_string(),
    };
    TextViewInput {
        node_id: "line".to_string(),
        artboard_id: "screen".to_string(),
        name: "Line".to_string(),
        text_name: "line".to_string(),
        x: 0.0,
        y: 0.0,
        x_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
        y_binding: OrdinaryViewAxisBinding::DirectPx { origin_offset: 0.0 },
        width: 160.0,
        height: 48.0,
        sizing: TextSizing::Fixed,
        rotation: None,
        scale_x: None,
        scale_y: None,
        opacity: Some(1.0),
        align: nuxie_scene_compiler::text_rule::TextAlign::Left,
        wrap: TextWrap::Wrap,
        word_break: TextWordBreak::Normal,
        overflow: nuxie_scene_compiler::text_rule::TextOverflow::Visible,
        runs: vec![run("Read "), run("this")],
        modifiers,
    }
}

fn modifier(name: &str, ranges: &[&str]) -> SceneTextModifier {
    SceneTextModifier {
        name: name.to_string(),
        modifier_flags: 96,
        origin_x: 1.0,
        origin_y: 2.0,
        opacity: 0.25,
        x: 3.0,
        y: 4.0,
        rotation: 0.5,
        scale_x: 1.5,
        scale_y: 0.75,
        ranges: ranges
            .iter()
            .map(|name| SceneTextModifierRange {
                name: (*name).to_string(),
                units_value: 2,
                modify_from: 0.125,
                modify_to: 1.5,
                strength: 0.875,
                falloff_from: 0.5,
                falloff_to: 1.25,
                offset: 1.0,
            })
            .collect(),
    }
}

const TWO_RUN_OBJECTS: [TextObject; 11] = [
    TextObject::Text,
    TextObject::ValueRun(0),
    TextObject::StylePaint(0),
    TextObject::Fill(0),
    TextObject::SolidColor(0),
    TextObject::FontAsset(0),
    TextObject::ValueRun(1),
    TextObject::StylePaint(1),
    TextObject::Fill(1),
    TextObject::SolidColor(1),
    TextObject::FontAsset(1),
];

/// Groups and ranges trail every run, so a text with none keeps its stream.
#[test]
fn text_modifiers_declare_last_and_a_text_without_one_declares_what_it_did() {
    let mut sink = RecordingSink::default();
    mount_text_view(
        two_runs(vec![modifier("a", &["r1", "r2"]), modifier("b", &["r1"])]),
        &mut sink,
    );
    let objects: Vec<TextObject> = sink.declarations.iter().map(|d| d.object()).collect();
    let mut expected = TWO_RUN_OBJECTS.to_vec();
    expected.extend([
        TextObject::ModifierGroup(0),
        TextObject::ModifierRange(0, 0),
        TextObject::ModifierRange(0, 1),
        TextObject::ModifierGroup(1),
        TextObject::ModifierRange(1, 0),
    ]);
    assert_eq!(objects, expected);

    let group = &sink.declarations[11];
    assert_eq!(
        group.spec,
        TextObjectSpec::Modifier(TextModifierSpec {
            modifier_index: 0,
            name: "a".to_string(),
            modifier_flags: 96,
            origin_x: 1.0,
            origin_y: 2.0,
            opacity: 0.25,
            x: 3.0,
            y: 4.0,
            rotation: 0.5,
            scale_x: 1.5,
            scale_y: 0.75,
        })
    );
    assert_eq!(
        group.relationships,
        [TextRelationship {
            target: TextTarget::Object(TextObject::Text),
            kind: TextRelationshipKind::ParentChild,
        }]
    );
    let range = &sink.declarations[15];
    assert_eq!(
        range.spec,
        TextObjectSpec::ModifierRange(TextRangeSpec {
            modifier_index: 1,
            range_index: 0,
            name: "r1".to_string(),
            units_value: 2,
            // Percent, add and clamped, on every range.
            type_value: 0,
            mode_value: 0,
            clamp: true,
            modify_from: 0.125,
            modify_to: 1.5,
            strength: 0.875,
            falloff_from: 0.5,
            falloff_to: 1.25,
            offset: 1.0,
        })
    );
    assert_eq!(
        range.relationships,
        [TextRelationship {
            target: TextTarget::Object(TextObject::ModifierGroup(1)),
            kind: TextRelationshipKind::ParentChild,
        }]
    );

    let mut plain = RecordingSink::default();
    mount_text_view(two_runs(Vec::new()), &mut plain);
    let objects: Vec<TextObject> = plain.declarations.iter().map(|d| d.object()).collect();
    assert_eq!(objects, TWO_RUN_OBJECTS);
}

#[test]
fn text_view_input_takes_a_scene_views_modifiers() {
    let modifiers = vec![modifier("a", &["r1"])];
    let view = SceneView {
        component_type: Some("Text".into()),
        text_value: Some("Read this".into()),
        text_modifiers: modifiers.clone(),
        ..SceneView::default()
    };
    assert_eq!(text_view_input(&view).modifiers, modifiers);
}
