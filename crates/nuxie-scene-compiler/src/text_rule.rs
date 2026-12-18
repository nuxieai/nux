use crate::ordinary_view_rule::OrdinaryViewAxisBinding;
use crate::{
    rive_font_asset_unique_name, rive_font_request_key_for, rive_scene_is_text_component,
    rive_scene_is_text_input_component, rive_scene_is_text_or_text_input_component,
    rive_text_align_value, rive_text_overflow_value, rive_text_value, rive_text_wrap_value,
    scene_view_base_color, SceneTextModifier, SceneView, SceneViewAxisSizing, SceneViewTextRun,
};

const DEFAULT_TEXT_FONT_SIZE: f32 = 18.0;
const DEFAULT_TEXT_LETTER_SPACING: f32 = 0.0;
const DEFAULT_VIEW_WIDTH: f32 = 120.0;
const DEFAULT_VIEW_HEIGHT: f32 = 48.0;
const RIVE_NATURAL_LINE_HEIGHT: f32 = -1.0;

pub(crate) fn resolved_text_line_height(
    font_size: Option<f32>,
    line_height: Option<f32>,
) -> f32 {
    line_height
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or_else(|| normalize_dimension(font_size, DEFAULT_TEXT_FONT_SIZE) + 6.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextSizing {
    AutoWidth,
    AutoHeight,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Right,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextWrap {
    Wrap,
    NoWrap,
}

/// Where a line may break inside a word, as CSS `overflow-wrap` and
/// `word-break` decide it. Upstream Rive's `Text.wordBreak` has the same
/// three modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextWordBreak {
    /// `overflow-wrap: normal`: lines break only between words, and a word
    /// longer than its line overflows.
    Normal,
    /// `overflow-wrap: anywhere | break-word`: a word that does not fit on a
    /// line of its own is cut where it reaches the edge.
    BreakWord,
    /// `word-break: break-all`: every line is filled to the edge, cutting
    /// words anywhere.
    BreakAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextOverflow {
    Visible,
    Hidden,
    Clipped,
    Ellipsis,
    Fit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFillRule {
    NonZero,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextObject {
    Text,
    ValueRun(usize),
    StylePaint(usize),
    Fill(usize),
    SolidColor(usize),
    /// The run style's decoration, only when the run has one.
    Decoration(usize),
    FontAsset(usize),
    /// A text modifier group, by its place on the text.
    ModifierGroup(usize),
    /// A range, by its group's place and its own place in the group.
    ModifierRange(usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextTarget {
    Artboard(String),
    Object(TextObject),
    Backboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextRelationshipKind {
    ParentChild,
    ExplicitReference,
    ImportContext,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRelationship {
    pub target: TextTarget,
    pub kind: TextRelationshipKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextViewSpec {
    pub name: String,
    pub sizing: TextSizing,
    pub width: f32,
    pub height: f32,
    pub rotation: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub align: TextAlign,
    pub wrap: TextWrap,
    pub word_break: TextWordBreak,
    pub overflow: TextOverflow,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextValueRunSpec {
    pub run_index: usize,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextStylePaintSpec {
    pub run_index: usize,
    pub name: String,
    pub font_size: f32,
    pub scales_with_device: bool,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub font_request_key: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextFillSpec {
    pub run_index: usize,
    pub name: String,
    pub rule: TextFillRule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextSolidColorSpec {
    pub run_index: usize,
    pub name: String,
    pub color: u32,
}

/// A run style's lines: [`TEXT_DECORATION_UNDERLINE`] and
/// [`TEXT_DECORATION_LINE_THROUGH`] bits, never zero. The runtime draws them
/// under or through every glyph of the run, from the font's own metrics.
#[derive(Debug, Clone, PartialEq)]
pub struct TextDecorationSpec {
    pub run_index: usize,
    pub name: String,
    pub line: u32,
}

/// `TextStyleDecoration.line` bits (Nuxie runtime type 60002).
pub const TEXT_DECORATION_UNDERLINE: u32 = 1;
pub const TEXT_DECORATION_LINE_THROUGH: u32 = 2;

/// The decoration bits for a CSS `text-decoration` value.
pub fn text_decoration_line(value: Option<&str>) -> u32 {
    value.map_or(0, |value| {
        value
            .split_whitespace()
            .map(|keyword| match keyword {
                "underline" => TEXT_DECORATION_UNDERLINE,
                "line-through" => TEXT_DECORATION_LINE_THROUGH,
                _ => 0,
            })
            .fold(0, |line, bit| line | bit)
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextFontAssetSpec {
    pub run_index: usize,
    /// Semantic font identity used by sinks to own cross-node deduplication.
    pub request_key: String,
    pub name: String,
}

/// `TextModifierRange.typeValue`: a range measured as a share of the text.
const TEXT_RANGE_TYPE_PERCENT: u32 = 0;
/// `TextModifierRange.modeValue`: a range adds to those before it.
const TEXT_RANGE_MODE_ADD: u32 = 0;

/// A `TextModifierGroup`: the pose a covered character takes.
#[derive(Debug, Clone, PartialEq)]
pub struct TextModifierSpec {
    pub modifier_index: usize,
    pub name: String,
    pub modifier_flags: u32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub opacity: f32,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

/// A `TextModifierRange`: which characters take the pose, and how strongly.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRangeSpec {
    pub modifier_index: usize,
    pub range_index: usize,
    pub name: String,
    pub units_value: u32,
    pub type_value: u32,
    pub mode_value: u32,
    pub clamp: bool,
    pub modify_from: f32,
    pub modify_to: f32,
    pub strength: f32,
    pub falloff_from: f32,
    pub falloff_to: f32,
    pub offset: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TextObjectSpec {
    Text(TextViewSpec),
    ValueRun(TextValueRunSpec),
    StylePaint(TextStylePaintSpec),
    Fill(TextFillSpec),
    SolidColor(TextSolidColorSpec),
    Decoration(TextDecorationSpec),
    FontAsset(TextFontAssetSpec),
    Modifier(TextModifierSpec),
    ModifierRange(TextRangeSpec),
}

impl TextObjectSpec {
    pub const fn object(&self) -> TextObject {
        match self {
            Self::Text(_) => TextObject::Text,
            Self::ValueRun(spec) => TextObject::ValueRun(spec.run_index),
            Self::StylePaint(spec) => TextObject::StylePaint(spec.run_index),
            Self::Fill(spec) => TextObject::Fill(spec.run_index),
            Self::SolidColor(spec) => TextObject::SolidColor(spec.run_index),
            Self::Decoration(spec) => TextObject::Decoration(spec.run_index),
            Self::FontAsset(spec) => TextObject::FontAsset(spec.run_index),
            Self::Modifier(spec) => TextObject::ModifierGroup(spec.modifier_index),
            Self::ModifierRange(spec) => {
                TextObject::ModifierRange(spec.modifier_index, spec.range_index)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextObjectDeclaration {
    pub node_id: String,
    pub spec: TextObjectSpec,
    pub relationships: Vec<TextRelationship>,
}

impl TextObjectDeclaration {
    pub const fn object(&self) -> TextObject {
        self.spec.object()
    }
}

pub trait TextViewSink {
    fn object(&mut self, declaration: TextObjectDeclaration);
    fn value(&mut self, declaration: TextViewValueDeclaration);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextViewInputSlot {
    X,
    Y,
    Opacity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextViewSceneSlot {
    TextTranslateX,
    TextTranslateY,
    TextWorldOpacity,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextViewValueRule {
    TextTranslateX { binding: OrdinaryViewAxisBinding },
    TextTranslateY { binding: OrdinaryViewAxisBinding },
    TextWorldOpacity { default_value: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextViewValueEvaluation {
    Write(f32),
    Structural,
}

impl TextViewValueRule {
    pub const fn input(self) -> TextViewInputSlot {
        match self {
            Self::TextTranslateX { .. } => TextViewInputSlot::X,
            Self::TextTranslateY { .. } => TextViewInputSlot::Y,
            Self::TextWorldOpacity { .. } => TextViewInputSlot::Opacity,
        }
    }

    pub const fn target(self) -> TextViewSceneSlot {
        match self {
            Self::TextTranslateX { .. } => TextViewSceneSlot::TextTranslateX,
            Self::TextTranslateY { .. } => TextViewSceneSlot::TextTranslateY,
            Self::TextWorldOpacity { .. } => TextViewSceneSlot::TextWorldOpacity,
        }
    }

    /// Sparse-record default. Text translations are deliberately always
    /// encoded, including zero, to preserve the established publish shape.
    pub const fn scene_default_value(self) -> Option<f32> {
        match self {
            Self::TextTranslateX { .. } | Self::TextTranslateY { .. } => None,
            Self::TextWorldOpacity { default_value } => Some(default_value),
        }
    }

    /// Mount receives an already flattened coordinate. Provenance controls
    /// later reads, not the authoritative first declaration.
    pub fn initial(self, flattened_value: f32) -> f32 {
        match self {
            Self::TextTranslateX { .. } | Self::TextTranslateY { .. } => flattened_value,
            Self::TextWorldOpacity { default_value } => {
                normalize_opacity(Some(flattened_value), default_value)
            }
        }
    }

    pub fn evaluate(self, value: Option<f32>) -> TextViewValueEvaluation {
        match self {
            Self::TextTranslateX { binding } | Self::TextTranslateY { binding } => {
                match (binding, value.filter(|value| value.is_finite())) {
                    (OrdinaryViewAxisBinding::DirectPx { origin_offset }, Some(value)) => {
                        let derived = value + origin_offset;
                        if derived.is_finite() {
                            TextViewValueEvaluation::Write(derived)
                        } else {
                            TextViewValueEvaluation::Structural
                        }
                    }
                    (OrdinaryViewAxisBinding::DirectPx { .. }, None)
                    | (OrdinaryViewAxisBinding::Structural, _) => {
                        TextViewValueEvaluation::Structural
                    }
                }
            }
            Self::TextWorldOpacity { default_value } => {
                TextViewValueEvaluation::Write(normalize_opacity(value, default_value))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextViewValueDeclaration {
    pub node_id: String,
    pub rule: TextViewValueRule,
    pub initial_value: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextRunInput {
    pub text: String,
    pub font_size: f32,
    pub scales_with_device: bool,
    pub line_height: f32,
    /// Whether `line_height` came from an explicit CSS value rather than the
    /// runtime-facing fallback used for `normal`.
    pub line_height_is_authored: bool,
    pub letter_spacing: f32,
    pub color: u32,
    /// Decoration bits ([`text_decoration_line`]); 0 draws no line.
    pub decoration: u32,
    pub font_request_key: String,
    pub font_asset_name: String,
}

/// The exact line-height value written to retained Rive text styles and any
/// projection that must mirror them. Rive uses `-1` for its font-natural
/// line height; synthesized compiler fallbacks must never cross this seam.
pub fn rive_text_style_line_height(run: &TextRunInput) -> f32 {
    if run.line_height_is_authored {
        run.line_height
    } else {
        RIVE_NATURAL_LINE_HEIGHT
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextViewInput {
    pub node_id: String,
    pub artboard_id: String,
    pub name: String,
    pub text_name: String,
    pub x: f32,
    pub y: f32,
    pub x_binding: OrdinaryViewAxisBinding,
    pub y_binding: OrdinaryViewAxisBinding,
    pub width: f32,
    pub height: f32,
    pub sizing: TextSizing,
    pub rotation: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub opacity: Option<f32>,
    pub align: TextAlign,
    pub wrap: TextWrap,
    pub word_break: TextWordBreak,
    pub overflow: TextOverflow,
    pub runs: Vec<TextRunInput>,
    pub modifiers: Vec<SceneTextModifier>,
}

fn relationship(target: TextTarget, kind: TextRelationshipKind) -> TextRelationship {
    TextRelationship { target, kind }
}

/// Declares one complete text subtree. The rule owns declaration order and
/// semantic relationships; sinks own runtime-specific object identities,
/// records, and cross-node font-asset deduplication.
pub fn mount_text_view(input: TextViewInput, sink: &mut impl TextViewSink) {
    let node_id = input.node_id.clone();
    sink.object(TextObjectDeclaration {
        node_id: node_id.clone(),
        spec: TextObjectSpec::Text(TextViewSpec {
            name: input.text_name.clone(),
            sizing: input.sizing,
            width: input.width,
            height: input.height,
            rotation: input.rotation,
            scale_x: input.scale_x,
            scale_y: input.scale_y,
            align: input.align,
            wrap: input.wrap,
            word_break: input.word_break,
            overflow: input.overflow,
        }),
        relationships: vec![relationship(
            TextTarget::Artboard(input.artboard_id),
            TextRelationshipKind::ParentChild,
        )],
    });

    let x_rule = TextViewValueRule::TextTranslateX {
        binding: input.x_binding,
    };
    sink.value(TextViewValueDeclaration {
        node_id: node_id.clone(),
        rule: x_rule,
        initial_value: x_rule.initial(input.x),
    });
    let y_rule = TextViewValueRule::TextTranslateY {
        binding: input.y_binding,
    };
    sink.value(TextViewValueDeclaration {
        node_id: node_id.clone(),
        rule: y_rule,
        initial_value: y_rule.initial(input.y),
    });
    let opacity_rule = TextViewValueRule::TextWorldOpacity { default_value: 1.0 };
    sink.value(TextViewValueDeclaration {
        node_id: node_id.clone(),
        rule: opacity_rule,
        initial_value: match opacity_rule.evaluate(input.opacity) {
            TextViewValueEvaluation::Write(value) => value,
            TextViewValueEvaluation::Structural => {
                unreachable!("opacity evaluation never changes dependency shape")
            }
        },
    });

    for (run_index, run) in input.runs.into_iter().enumerate() {
        let emitted_line_height = rive_text_style_line_height(&run);
        let font_request_key = run.font_request_key;
        let run_suffix = if run_index == 0 {
            String::new()
        } else {
            format!(" {run_index}")
        };
        let run_name = if run_index == 0 {
            format!("{} Run", input.text_name)
        } else {
            format!("{} Run {run_index}", input.text_name)
        };

        sink.object(TextObjectDeclaration {
            node_id: node_id.clone(),
            spec: TextObjectSpec::ValueRun(TextValueRunSpec {
                run_index,
                name: run_name,
                text: run.text,
            }),
            relationships: vec![
                relationship(
                    TextTarget::Object(TextObject::Text),
                    TextRelationshipKind::ParentChild,
                ),
                relationship(
                    TextTarget::Object(TextObject::StylePaint(run_index)),
                    TextRelationshipKind::ExplicitReference,
                ),
            ],
        });
        sink.object(TextObjectDeclaration {
            node_id: node_id.clone(),
            spec: TextObjectSpec::StylePaint(TextStylePaintSpec {
                run_index,
                name: format!("{} Style{run_suffix}", input.name),
                font_size: run.font_size,
                scales_with_device: run.scales_with_device,
                line_height: emitted_line_height,
                letter_spacing: run.letter_spacing,
                font_request_key: font_request_key.clone(),
            }),
            relationships: vec![relationship(
                TextTarget::Object(TextObject::Text),
                TextRelationshipKind::ParentChild,
            )],
        });
        sink.object(TextObjectDeclaration {
            node_id: node_id.clone(),
            spec: TextObjectSpec::Fill(TextFillSpec {
                run_index,
                name: format!("{} Fill{run_suffix}", input.name),
                rule: TextFillRule::NonZero,
            }),
            relationships: vec![relationship(
                TextTarget::Object(TextObject::StylePaint(run_index)),
                TextRelationshipKind::ParentChild,
            )],
        });
        sink.object(TextObjectDeclaration {
            node_id: node_id.clone(),
            spec: TextObjectSpec::SolidColor(TextSolidColorSpec {
                run_index,
                name: format!("{} Color{run_suffix}", input.name),
                color: run.color,
            }),
            relationships: vec![relationship(
                TextTarget::Object(TextObject::Fill(run_index)),
                TextRelationshipKind::ParentChild,
            )],
        });
        if run.decoration != 0 {
            sink.object(TextObjectDeclaration {
                node_id: node_id.clone(),
                spec: TextObjectSpec::Decoration(TextDecorationSpec {
                    run_index,
                    name: format!("{} Decoration{run_suffix}", input.name),
                    line: run.decoration,
                }),
                relationships: vec![relationship(
                    TextTarget::Object(TextObject::StylePaint(run_index)),
                    TextRelationshipKind::ParentChild,
                )],
            });
        }
        sink.object(TextObjectDeclaration {
            node_id: node_id.clone(),
            spec: TextObjectSpec::FontAsset(TextFontAssetSpec {
                run_index,
                request_key: font_request_key,
                name: run.font_asset_name,
            }),
            relationships: vec![relationship(
                TextTarget::Backboard,
                TextRelationshipKind::ImportContext,
            )],
        });
    }

    // Modifiers trail every run, so text without one keeps its established
    // record stream. Each range is percent, adds and clamps, so two that
    // overlap can't push a character past its pose.
    for (modifier_index, modifier) in input.modifiers.into_iter().enumerate() {
        sink.object(TextObjectDeclaration {
            node_id: node_id.clone(),
            spec: TextObjectSpec::Modifier(TextModifierSpec {
                modifier_index,
                name: modifier.name,
                modifier_flags: modifier.modifier_flags,
                origin_x: modifier.origin_x,
                origin_y: modifier.origin_y,
                opacity: modifier.opacity,
                x: modifier.x,
                y: modifier.y,
                rotation: modifier.rotation,
                scale_x: modifier.scale_x,
                scale_y: modifier.scale_y,
            }),
            relationships: vec![relationship(
                TextTarget::Object(TextObject::Text),
                TextRelationshipKind::ParentChild,
            )],
        });
        for (range_index, range) in modifier.ranges.into_iter().enumerate() {
            sink.object(TextObjectDeclaration {
                node_id: node_id.clone(),
                spec: TextObjectSpec::ModifierRange(TextRangeSpec {
                    modifier_index,
                    range_index,
                    name: range.name,
                    units_value: range.units_value,
                    type_value: TEXT_RANGE_TYPE_PERCENT,
                    mode_value: TEXT_RANGE_MODE_ADD,
                    clamp: true,
                    modify_from: range.modify_from,
                    modify_to: range.modify_to,
                    strength: range.strength,
                    falloff_from: range.falloff_from,
                    falloff_to: range.falloff_to,
                    offset: range.offset,
                }),
                relationships: vec![relationship(
                    TextTarget::Object(TextObject::ModifierGroup(modifier_index)),
                    TextRelationshipKind::ParentChild,
                )],
            });
        }
    }
}

fn normalize_dimension(value: Option<f32>, fallback: f32) -> f32 {
    value
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(fallback)
}

fn finite_or_zero(value: Option<f32>) -> f32 {
    value.filter(|value| value.is_finite()).unwrap_or(0.0)
}

fn optional_non_default(value: Option<f32>, default: f32) -> Option<f32> {
    value
        .filter(|value| value.is_finite())
        .filter(|value| (*value - default).abs() > f32::EPSILON)
}

fn normalize_opacity(value: Option<f32>, default: f32) -> f32 {
    value
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 1.0))
        .unwrap_or(default)
}

pub fn is_text_scene_view(scene_view: &SceneView) -> bool {
    rive_scene_is_text_or_text_input_component(scene_view.component_type.as_deref())
}

pub fn is_text_input_scene_view(scene_view: &SceneView) -> bool {
    rive_scene_is_text_input_component(scene_view.component_type.as_deref())
}

/// Text with no authored content draws nothing, like an empty span in a
/// browser; it never falls back to placeholder copy (UNIV-3645).
pub fn text_value_for_scene_view(scene_view: &SceneView) -> String {
    rive_text_value(
        scene_view.text_value.as_deref(),
        scene_view.text_transform.as_deref(),
        "",
    )
}

pub fn text_value_for_text_run_scene_view(scene_view: &SceneView) -> String {
    let value = scene_view.text_value.as_deref().unwrap_or_default();
    if scene_view.text_transform.as_deref() == Some("uppercase") {
        value.to_uppercase()
    } else {
        value.to_string()
    }
}

fn text_slice_by_char_range(value: &str, start: u32, end: u32) -> Option<String> {
    let start = usize::try_from(start).ok()?;
    let end = usize::try_from(end).ok()?;
    (start <= end).then_some(())?;
    let chars = value.chars().collect::<Vec<_>>();
    (end <= chars.len()).then(|| chars[start..end].iter().collect::<String>())
}

pub fn text_value_for_scene_text_run(
    scene_view: &SceneView,
    run: &SceneViewTextRun,
) -> Option<String> {
    if let Some(text) = run.text.as_ref() {
        return Some(text.clone());
    }
    let ranged_text = run.start.zip(run.end).and_then(|(start, end)| {
        text_slice_by_char_range(&text_value_for_scene_view(scene_view), start, end)
    });
    ranged_text.or_else(|| run.binding.as_ref().map(|_| String::new()))
}

pub fn scene_view_for_text_run(
    scene_view: &SceneView,
    run: &SceneViewTextRun,
) -> Option<SceneView> {
    let text = text_value_for_scene_text_run(scene_view, run)?;
    let mut next = scene_view.clone();
    next.text_runs.clear();
    next.text_value = Some(text);
    if let Some(color) = run.color {
        next.color = Some(color);
        next.text_color = Some(color);
    }
    next.font_size = run.font_size.or(next.font_size);
    next.line_height = run.line_height.or(next.line_height);
    next.letter_spacing = run.letter_spacing.or(next.letter_spacing);
    next.text_decoration = run.text_decoration.clone().or(next.text_decoration);
    next.text_size_adjust = run.text_size_adjust.clone().or(next.text_size_adjust);
    next.font_asset_id = run.font_asset_id.or(next.font_asset_id);
    next.font_asset_object_key = run
        .font_asset_object_key
        .clone()
        .or(next.font_asset_object_key);
    next.font_asset_unique_name = run
        .font_asset_unique_name
        .clone()
        .or(next.font_asset_unique_name);
    next.font_family = run.font_family.clone().or(next.font_family);
    next.font_weight = run.font_weight.clone().or(next.font_weight);
    next.font_style = run.font_style.clone().or(next.font_style);
    Some(next)
}

pub fn text_run_scene_views(scene_view: &SceneView) -> Vec<SceneView> {
    text_run_scene_views_with_dynamic_content(scene_view)
        .into_iter()
        .map(|(run_scene_view, _)| run_scene_view)
        .collect()
}

fn text_run_scene_views_with_dynamic_content(scene_view: &SceneView) -> Vec<(SceneView, bool)> {
    let mut run_scene_views = scene_view
        .text_runs
        .iter()
        .filter_map(|run| {
            scene_view_for_text_run(scene_view, run)
                .map(|run_scene_view| (run_scene_view, run.binding.is_some()))
        })
        .collect::<Vec<_>>();
    if !run_scene_views.is_empty() {
        if text_strut_run_offset(scene_view) != 0 {
            let mut strut = scene_view.clone();
            strut.text_runs.clear();
            strut.text_value = Some(String::new());
            run_scene_views.insert(0, (strut, false));
        }
        return run_scene_views;
    }
    // Content-free views keep one empty run so every mount still owns a
    // text object to bind, edit, and measure.
    let mut fallback = scene_view.clone();
    fallback.text_runs.clear();
    vec![(fallback, false)]
}

/// The mounted run offset of authored content. CSS takes its paragraph strut
/// from the element, even when its first characters have a different style.
/// Keep this in step with mounting so bindings and themed paints address the
/// authored runs rather than the empty strut.
pub fn text_strut_run_offset(scene_view: &SceneView) -> usize {
    if !rive_scene_is_text_component(scene_view.component_type.as_deref()) {
        return 0;
    }
    let Some(first) = scene_view
        .text_runs
        .iter()
        .find_map(|run| scene_view_for_text_run(scene_view, run))
    else {
        return 0;
    };
    let line_height = |view: &SceneView| {
        view.line_height
            .filter(|value| value.is_finite() && *value >= 0.0)
    };
    usize::from(
        rive_font_request_key_for(&first) != rive_font_request_key_for(scene_view)
            || normalize_dimension(first.font_size, DEFAULT_TEXT_FONT_SIZE)
                != normalize_dimension(scene_view.font_size, DEFAULT_TEXT_FONT_SIZE)
            || line_height(&first) != line_height(scene_view)
            || (first.text_size_adjust.as_deref() == Some("none"))
                != (scene_view.text_size_adjust.as_deref() == Some("none")),
    )
}

fn trimmed_optional_string(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub fn scene_view_text_name(scene_view: &SceneView) -> String {
    trimmed_optional_string(&scene_view.rendered_node_id)
        .or_else(|| trimmed_optional_string(&scene_view.view_node_id))
        .unwrap_or_else(|| scene_view.node_id.clone())
}

pub fn scene_view_text_run_name(scene_view: &SceneView) -> String {
    format!("{} Run", scene_view_text_name(scene_view))
}

pub fn scene_view_text_run_name_at(scene_view: &SceneView, run_index: usize) -> String {
    if run_index == 0 {
        scene_view_text_run_name(scene_view)
    } else {
        format!("{} Run {run_index}", scene_view_text_name(scene_view))
    }
}

pub fn scene_view_text_color(scene_view: &SceneView) -> u32 {
    scene_view.text_color.unwrap_or_else(|| {
        scene_view_base_color(scene_view.color, scene_view.color_fallback.as_deref())
    })
}

fn text_align(scene_view: &SceneView) -> TextAlign {
    match rive_text_align_value(scene_view.text_align.as_deref(), false) {
        1 => TextAlign::Right,
        2 => TextAlign::Center,
        _ => TextAlign::Left,
    }
}

fn text_wrap(scene_view: &SceneView) -> TextWrap {
    match rive_text_wrap_value(
        scene_view.text_wrap.as_deref(),
        scene_view.text_white_space.as_deref(),
        scene_view.text_overflow.as_deref(),
    ) {
        1 => TextWrap::NoWrap,
        _ => TextWrap::Wrap,
    }
}

/// CSS line breaking: `word-break: break-all` wins over `overflow-wrap`,
/// and with neither set a word is never cut, except in a text field.
fn text_word_break(scene_view: &SceneView) -> TextWordBreak {
    match (
        scene_view.text_word_break.as_deref(),
        scene_view.text_overflow_wrap.as_deref(),
    ) {
        (Some("break-all"), _) => TextWordBreak::BreakAll,
        // The legacy `word-break: break-word` value is `overflow-wrap: anywhere`.
        (Some("break-word"), _) | (_, Some("anywhere" | "break-word")) => TextWordBreak::BreakWord,
        // A text field breaks long words, as a browser's textarea does.
        _ if rive_scene_is_text_input_component(scene_view.component_type.as_deref()) => {
            TextWordBreak::BreakWord
        }
        _ => TextWordBreak::Normal,
    }
}

fn text_overflow(scene_view: &SceneView) -> TextOverflow {
    match rive_text_overflow_value(
        scene_view.text_overflow.as_deref(),
        scene_view.overflow.as_deref(),
        scene_view.overflow_x.as_deref(),
        scene_view.overflow_y.as_deref(),
    ) {
        1 => TextOverflow::Hidden,
        2 => TextOverflow::Clipped,
        3 => TextOverflow::Ellipsis,
        4 => TextOverflow::Fit,
        _ => TextOverflow::Visible,
    }
}

fn text_sizing(scene_view: &SceneView) -> TextSizing {
    if !rive_scene_is_text_component(scene_view.component_type.as_deref())
        || (scene_view.text_value.is_none() && scene_view.text_runs.is_empty())
    {
        return TextSizing::Fixed;
    }
    // AutoWidth lets upstream measure at the wrapper's offered width. The
    // stored Text width is only a compiler estimate and must not clamp it.
    // The wrapper still owns an authored height independently of measurement.
    if scene_view.component_type.as_deref() == Some("Text")
        && scene_view.width_sizing == SceneViewAxisSizing::Hug
    {
        return TextSizing::AutoWidth;
    }
    // Fill's stored height is a compiler estimate. Layout owns the actual
    // height, so measure the lines against its offered width. An authored
    // fixed height remains the Text's box, independently of its line height.
    match scene_view.height_sizing {
        SceneViewAxisSizing::Hug | SceneViewAxisSizing::Fill => TextSizing::AutoWidth,
        SceneViewAxisSizing::Fixed => TextSizing::Fixed,
    }
}

fn materialize_css_em_dash_break_opportunities(text: &str) -> String {
    if !text.contains('—') {
        return text.to_owned();
    }
    let mut materialized = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        materialized.push(character);
        if character == '—'
            && characters
                .peek()
                .is_some_and(|next| !next.is_whitespace() && *next != '\u{200b}')
        {
            // Rive's retained line breaker owns only whitespace transitions.
            // Materialize CSS's break-after-em-dash opportunity as an
            // invisible whitespace boundary for immutable wrapped text.
            materialized.push('\u{200b}');
        }
    }
    materialized
}

/// Resolves the document-shaped scene view into the complete transient input
/// consumed by the per-node text mount rule. Asset allocation remains a sink
/// concern; the shared input retains semantic request keys only.
pub fn text_view_input(scene_view: &SceneView) -> TextViewInput {
    let text_content_insets = scene_view.text_layout_insets();
    let text_content_box = scene_view.text_content_box();
    let x_binding = match scene_view.x_binding {
        OrdinaryViewAxisBinding::DirectPx { origin_offset } => OrdinaryViewAxisBinding::DirectPx {
            origin_offset: origin_offset + text_content_insets.left,
        },
        OrdinaryViewAxisBinding::Structural => OrdinaryViewAxisBinding::Structural,
    };
    let y_binding = match scene_view.y_binding {
        OrdinaryViewAxisBinding::DirectPx { origin_offset } => OrdinaryViewAxisBinding::DirectPx {
            origin_offset: origin_offset + text_content_insets.top,
        },
        OrdinaryViewAxisBinding::Structural => OrdinaryViewAxisBinding::Structural,
    };
    let wrap = text_wrap(scene_view);
    let run_scene_views = text_run_scene_views_with_dynamic_content(scene_view);
    let runs = run_scene_views
        .into_iter()
        .map(|(run_scene_view, is_dynamic)| {
            let request_key = rive_font_request_key_for(&run_scene_view);
            let font_asset_name = run_scene_view
                .font_asset_unique_name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| rive_font_asset_unique_name(&request_key));
            let font_size = normalize_dimension(run_scene_view.font_size, DEFAULT_TEXT_FONT_SIZE);
            let authored_line_height = run_scene_view
                .line_height
                .filter(|value| value.is_finite() && *value >= 0.0);
            let text = text_value_for_text_run_scene_view(&run_scene_view);
            TextRunInput {
                text: if wrap == TextWrap::Wrap && !is_dynamic {
                    materialize_css_em_dash_break_opportunities(&text)
                } else {
                    text
                },
                font_size,
                scales_with_device: run_scene_view.text_size_adjust.as_deref() != Some("none"),
                line_height: resolved_text_line_height(
                    run_scene_view.font_size,
                    run_scene_view.line_height,
                ),
                line_height_is_authored: authored_line_height.is_some(),
                letter_spacing: finite_or_zero(
                    run_scene_view
                        .letter_spacing
                        .or(Some(DEFAULT_TEXT_LETTER_SPACING)),
                ),
                color: scene_view_text_color(&run_scene_view),
                decoration: text_decoration_line(run_scene_view.text_decoration.as_deref()),
                font_request_key: request_key,
                font_asset_name,
            }
        })
        .collect();

    TextViewInput {
        node_id: scene_view.node_id.clone(),
        artboard_id: scene_view.artboard_id.clone(),
        name: scene_view.name.clone(),
        text_name: scene_view_text_name(scene_view),
        x: scene_view.runtime_x.unwrap_or(scene_view.x) + text_content_insets.left,
        y: scene_view.runtime_y.unwrap_or(scene_view.y) + text_content_insets.top,
        x_binding,
        y_binding,
        width: normalize_dimension(Some(text_content_box.width), DEFAULT_VIEW_WIDTH),
        height: normalize_dimension(Some(text_content_box.height), DEFAULT_VIEW_HEIGHT),
        sizing: text_sizing(scene_view),
        rotation: optional_non_default(scene_view.rotation, 0.0),
        scale_x: optional_non_default(scene_view.scale_x, 1.0),
        scale_y: optional_non_default(scene_view.scale_y, 1.0),
        opacity: scene_view.opacity,
        align: text_align(scene_view),
        wrap,
        word_break: text_word_break(scene_view),
        overflow: text_overflow(scene_view),
        runs,
        modifiers: scene_view.text_modifiers.clone(),
    }
}
