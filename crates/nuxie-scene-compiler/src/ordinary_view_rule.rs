use crate::portable_math::PortableMath;
pub const DEFAULT_OPACITY: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrdinaryFillColorInput<'a> {
    pub background_color: Option<u32>,
    pub color: Option<u32>,
    pub color_fallback: Option<&'a str>,
}

pub fn resolve_ordinary_view_fill_color(input: OrdinaryFillColorInput<'_>) -> u32 {
    input
        .background_color
        .unwrap_or_else(|| crate::scene_view_base_color(input.color, input.color_fallback))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResolvedBorderPattern {
    Solid,
    Dash {
        target_on: f32,
        target_off: f32,
        round_cap: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OrdinaryBorderSide {
    Top,
    Right,
    Bottom,
    Left,
}

impl OrdinaryBorderSide {
    pub const ALL: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Right => "Right",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedBorderEdge {
    pub width: f32,
    pub color: u32,
    pub pattern: ResolvedBorderPattern,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResolvedBorderEdges {
    pub top: Option<ResolvedBorderEdge>,
    pub right: Option<ResolvedBorderEdge>,
    pub bottom: Option<ResolvedBorderEdge>,
    pub left: Option<ResolvedBorderEdge>,
}

impl ResolvedBorderEdges {
    pub const fn edge(self, side: OrdinaryBorderSide) -> Option<ResolvedBorderEdge> {
        match side {
            OrdinaryBorderSide::Top => self.top,
            OrdinaryBorderSide::Right => self.right,
            OrdinaryBorderSide::Bottom => self.bottom,
            OrdinaryBorderSide::Left => self.left,
        }
    }
}

/// A uniform border keeps native Rive stroke semantics. Side-specific borders
/// use explicit paths so widths, colors, rounded corners, and dash patterns
/// remain truthful without leaking schema keys into the shared lowering rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResolvedBorder {
    Absent,
    Stroke {
        width: f32,
        color: u32,
        pattern: ResolvedBorderPattern,
    },
    Edges(ResolvedBorderEdges),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryViewObject {
    ShadowShape(usize, bool),
    ShadowRectangle(usize, bool),
    ShadowFill(usize, bool),
    ShadowColor(usize, bool),
    ShadowFeather(usize, bool),
    BorderClipSourceShape(OrdinaryBorderSide),
    BorderClipSourcePath(OrdinaryBorderSide),
    BorderClipSourceVertex(OrdinaryBorderSide, usize),
    BorderClippingShape(OrdinaryBorderSide),
    BorderShape(OrdinaryBorderSide),
    BorderPath(OrdinaryBorderSide),
    BorderVertex(OrdinaryBorderSide, usize),
    BorderFill(OrdinaryBorderSide),
    BorderStroke(OrdinaryBorderSide),
    BorderColor(OrdinaryBorderSide),
    BorderDashPath(OrdinaryBorderSide),
    BorderDash(OrdinaryBorderSide, usize),
    BorderUniformShape,
    ContentShape,
    ClipShape,
    Shape,
    Rectangle,
    VectorPath(usize),
    VectorVertex(usize, usize),
    BackgroundRectangle,
    ClipRectangle,
    Fill,
    SolidColor,
    LinearGradient,
    GradientStop(usize),
    VectorStrokeShape,
    VectorStrokePath(usize),
    VectorStrokeVertex(usize,usize),
    VectorClipShape(usize),
    VectorClipPath(usize,usize),
    VectorClipVertex(usize,usize,usize),
    VectorClippingShape(usize),
    VectorGradient(bool),
    VectorGradientStop(bool, usize),
    Stroke,
    StrokeColor,
    DashPath,
    Dash(usize),
}

/// Additive transforms from one semantic rectangle key to one physical path.
///
/// A CSS border box can require three independent Rive paths: the stroke
/// centerline, the painted background, and the padding-box clip. Animation
/// consumers apply these deltas to every numeric key before clamping the
/// resulting physical geometry at zero.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OrdinaryViewAnimationNumberDeltas {
    pub width: f32,
    pub height: f32,
    pub corner_radius_top_left: f32,
    pub corner_radius_top_right: f32,
    pub corner_radius_bottom_right: f32,
    pub corner_radius_bottom_left: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrdinaryViewPhysicalAnimationTarget {
    pub object: OrdinaryViewObject,
    pub number_deltas: OrdinaryViewAnimationNumberDeltas,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryViewAnimationTargetDeclaration<'a> {
    pub node_id: &'a str,
    pub role: crate::animation_lowering::SceneAnimationTargetRole,
    pub primary: OrdinaryViewPhysicalAnimationTarget,
    pub companions: Vec<OrdinaryViewPhysicalAnimationTarget>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryViewParent<'a> {
    Artboard(&'a str),
    Object(OrdinaryViewObject),
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryShapeSpec {
    pub name: String,
    pub translate_x: f32,
    pub translate_y: f32,
    pub rotation: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OrdinaryCornerRadii {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrdinaryRectangleCornerRadii {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
    pub linked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryRectangleSpec {
    pub name: String,
    pub width: f32,
    pub height: f32,
    /// Present only when at least one normalized radius is non-zero. The
    /// linked decision lives in the same typed value so sinks only map it.
    pub corner_radii: Option<OrdinaryRectangleCornerRadii>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryPointsPathSpec {
    pub name: String,
    pub is_closed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryCubicDetachedVertexSpec {
    pub vertex_index: usize,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub in_rotation: f32,
    pub in_distance: f32,
    pub out_rotation: f32,
    pub out_distance: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryFillRule {
    NonZero,
    EvenOdd,
    Clockwise,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryFillSpec {
    pub name: String,
    pub rule: OrdinaryFillRule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinarySolidColorSpec {
    pub name: String,
    pub color: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryFeatherSpace {
    Local,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryFeatherSpec {
    pub name: String,
    pub space: OrdinaryFeatherSpace,
    pub strength: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub inner: bool,
}

/// One background `linear-gradient(...)` paint, with the gradient line's
/// endpoints already resolved into shape-local coordinates (the rectangle
/// path is centered on the shape origin).
#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryLinearGradientSpec {
    pub name: String,
    pub start_x: f32,
    pub start_y: f32,
    pub end_x: f32,
    pub end_y: f32,
    pub opacity: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryGradientStopSpec {
    pub stop_index: usize,
    pub name: String,
    pub color: u32,
    /// Normalized position along the gradient line (0..1).
    pub position: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryStrokeCap {
    Square,
    Butt,
    Round,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryStrokeJoin {
    Bevel,
    Miter,
    Round,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryStrokeSpec {
    pub name: String,
    pub thickness: f32,
    pub cap: OrdinaryStrokeCap,
    pub join: OrdinaryStrokeJoin,
    pub transform_affects_stroke: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryDashPathSpec {
    pub name: String,
    pub offset: f32,
    pub offset_is_percentage: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryDashSpec {
    pub run_index: usize,
    pub name: String,
    pub length: f32,
    pub length_is_percentage: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OrdinaryViewObjectSpec {
    ShadowShape {
        shadow_index: usize,
        inset: bool,
        world_opacity: f32,
        spec: OrdinaryShapeSpec,
    },
    ShadowRectangle {
        shadow_index: usize,
        inset: bool,
        spec: OrdinaryRectangleSpec,
    },
    ShadowFill {
        shadow_index: usize,
        inset: bool,
        spec: OrdinaryFillSpec,
    },
    ShadowColor {
        shadow_index: usize,
        inset: bool,
        spec: OrdinarySolidColorSpec,
    },
    ShadowFeather {
        shadow_index: usize,
        spec: OrdinaryFeatherSpec,
    },
    BorderClipSourceShape {
        side: OrdinaryBorderSide,
        spec: OrdinaryShapeSpec,
    },
    BorderClipSourcePath {
        side: OrdinaryBorderSide,
        spec: OrdinaryPointsPathSpec,
    },
    BorderClipSourceVertex {
        side: OrdinaryBorderSide,
        spec: OrdinaryCubicDetachedVertexSpec,
    },
    BorderShape {
        side: OrdinaryBorderSide,
        spec: OrdinaryShapeSpec,
    },
    BorderPath {
        side: OrdinaryBorderSide,
        spec: OrdinaryPointsPathSpec,
    },
    BorderVertex {
        side: OrdinaryBorderSide,
        spec: OrdinaryCubicDetachedVertexSpec,
    },
    BorderFill {
        side: OrdinaryBorderSide,
        spec: OrdinaryFillSpec,
    },
    BorderStroke {
        side: OrdinaryBorderSide,
        spec: OrdinaryStrokeSpec,
    },
    BorderColor {
        side: OrdinaryBorderSide,
        spec: OrdinarySolidColorSpec,
    },
    BorderDashPath {
        side: OrdinaryBorderSide,
        spec: OrdinaryDashPathSpec,
    },
    BorderUniformShape(OrdinaryShapeSpec),
    BorderDash {
        side: OrdinaryBorderSide,
        spec: OrdinaryDashSpec,
    },
    ContentShape(OrdinaryShapeSpec),
    ClipShape(OrdinaryShapeSpec),
    Shape(OrdinaryShapeSpec),
    Rectangle(OrdinaryRectangleSpec),
    VectorPath { index: usize, spec: OrdinaryPointsPathSpec },
    VectorVertex { contour: usize, spec: OrdinaryCubicDetachedVertexSpec },
    BackgroundRectangle(OrdinaryRectangleSpec),
    ClipRectangle(OrdinaryRectangleSpec),
    Fill(OrdinaryFillSpec),
    SolidColor(OrdinarySolidColorSpec),
    LinearGradient(OrdinaryLinearGradientSpec),
    /// A background `radial-gradient(...)`, in the place and under the key
    /// of the background's linear gradient: `start` is its center and `end`
    /// a point on its circle.
    RadialGradient(OrdinaryLinearGradientSpec),
    GradientStop(OrdinaryGradientStopSpec),
    VectorStrokeShape(OrdinaryShapeSpec),
    VectorStrokePath { index:usize, spec:OrdinaryPointsPathSpec },
    VectorStrokeVertex { contour:usize, spec:OrdinaryCubicDetachedVertexSpec },
    VectorClipShape { index:usize, spec:OrdinaryShapeSpec },
    VectorClipPath { clip:usize, index:usize, spec:OrdinaryPointsPathSpec },
    VectorClipVertex { clip:usize, contour:usize, spec:OrdinaryCubicDetachedVertexSpec },
    VectorGradient { stroke: bool, radial: bool, spec: OrdinaryLinearGradientSpec },
    VectorGradientStop { stroke: bool, spec: OrdinaryGradientStopSpec },
    Stroke(OrdinaryStrokeSpec),
    StrokeColor(OrdinarySolidColorSpec),
    DashPath(OrdinaryDashPathSpec),
    Dash(OrdinaryDashSpec),
}

impl OrdinaryViewObjectSpec {
    pub const fn object(&self) -> OrdinaryViewObject {
        match self {
            Self::ShadowShape {
                shadow_index,
                inset,
                ..
            } => OrdinaryViewObject::ShadowShape(*shadow_index, *inset),
            Self::ShadowRectangle {
                shadow_index,
                inset,
                ..
            } => OrdinaryViewObject::ShadowRectangle(*shadow_index, *inset),
            Self::ShadowFill {
                shadow_index,
                inset,
                ..
            } => OrdinaryViewObject::ShadowFill(*shadow_index, *inset),
            Self::ShadowColor {
                shadow_index,
                inset,
                ..
            } => OrdinaryViewObject::ShadowColor(*shadow_index, *inset),
            Self::ShadowFeather {
                shadow_index, spec, ..
            } => OrdinaryViewObject::ShadowFeather(*shadow_index, spec.inner),
            Self::BorderClipSourceShape { side, .. } => {
                OrdinaryViewObject::BorderClipSourceShape(*side)
            }
            Self::BorderClipSourcePath { side, .. } => {
                OrdinaryViewObject::BorderClipSourcePath(*side)
            }
            Self::BorderClipSourceVertex { side, spec } => {
                OrdinaryViewObject::BorderClipSourceVertex(*side, spec.vertex_index)
            }
            Self::BorderShape { side, .. } => OrdinaryViewObject::BorderShape(*side),
            Self::BorderPath { side, .. } => OrdinaryViewObject::BorderPath(*side),
            Self::BorderVertex { side, spec } => {
                OrdinaryViewObject::BorderVertex(*side, spec.vertex_index)
            }
            Self::BorderFill { side, .. } => OrdinaryViewObject::BorderFill(*side),
            Self::BorderStroke { side, .. } => OrdinaryViewObject::BorderStroke(*side),
            Self::BorderColor { side, .. } => OrdinaryViewObject::BorderColor(*side),
            Self::BorderDashPath { side, .. } => OrdinaryViewObject::BorderDashPath(*side),
            Self::BorderDash { side, spec } => {
                OrdinaryViewObject::BorderDash(*side, spec.run_index)
            }
            Self::BorderUniformShape(_) => OrdinaryViewObject::BorderUniformShape,
            Self::ContentShape(_) => OrdinaryViewObject::ContentShape,
            Self::ClipShape(_) => OrdinaryViewObject::ClipShape,
            Self::Shape(_) => OrdinaryViewObject::Shape,
            Self::Rectangle(_) => OrdinaryViewObject::Rectangle,
            Self::VectorPath { index, .. } => OrdinaryViewObject::VectorPath(*index),
            Self::VectorVertex { contour, spec } => OrdinaryViewObject::VectorVertex(*contour, spec.vertex_index),
            Self::BackgroundRectangle(_) => OrdinaryViewObject::BackgroundRectangle,
            Self::ClipRectangle(_) => OrdinaryViewObject::ClipRectangle,
            Self::Fill(_) => OrdinaryViewObject::Fill,
            Self::SolidColor(_) => OrdinaryViewObject::SolidColor,
            Self::LinearGradient(_) | Self::RadialGradient(_) => {
                OrdinaryViewObject::LinearGradient
            }
            Self::GradientStop(spec) => OrdinaryViewObject::GradientStop(spec.stop_index),
            Self::VectorStrokeShape(_) => OrdinaryViewObject::VectorStrokeShape,
            Self::VectorStrokePath {index,..} => OrdinaryViewObject::VectorStrokePath(*index),
            Self::VectorStrokeVertex {contour,spec} => OrdinaryViewObject::VectorStrokeVertex(*contour,spec.vertex_index),
            Self::VectorClipShape {index,..} => OrdinaryViewObject::VectorClipShape(*index),
            Self::VectorClipPath {clip,index,..} => OrdinaryViewObject::VectorClipPath(*clip,*index),
            Self::VectorClipVertex {clip,contour,spec} => OrdinaryViewObject::VectorClipVertex(*clip,*contour,spec.vertex_index),
            Self::VectorGradient {stroke,..} => OrdinaryViewObject::VectorGradient(*stroke),
            Self::VectorGradientStop {stroke,spec} => OrdinaryViewObject::VectorGradientStop(*stroke,spec.stop_index),
            Self::Stroke(_) => OrdinaryViewObject::Stroke,
            Self::StrokeColor(_) => OrdinaryViewObject::StrokeColor,
            Self::DashPath(_) => OrdinaryViewObject::DashPath,
            Self::Dash(spec) => OrdinaryViewObject::Dash(spec.run_index),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryViewObjectDeclaration<'a> {
    pub node_id: &'a str,
    pub parent: OrdinaryViewParent<'a>,
    pub spec: OrdinaryViewObjectSpec,
}

impl OrdinaryViewObjectDeclaration<'_> {
    pub fn object(&self) -> OrdinaryViewObject {
        self.spec.object()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrdinaryViewClippingDeclaration<'a> {
    pub node_id: &'a str,
    pub object: OrdinaryViewObject,
    pub parent: OrdinaryViewObject,
    pub source: OrdinaryViewObject,
    pub name: String,
    pub fill_rule: OrdinaryFillRule,
    pub is_visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryViewSceneSlot {
    ShapeTranslateX,
    ShapeTranslateY,
    ShapeWorldOpacity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryViewInputSlot {
    X,
    Y,
    Opacity,
    /// An `<svg>` row's `rigShowsBones`.
    ShowsBones,
}

/// Mount-time proof that one flattened scene axis can keep reading the
/// corresponding direct durable `style.x`/`style.y` leaf.
///
/// Structural is deliberately first-class rather than an absent rule: x/y are
/// total Value classifications, so every ordinary mount installs their edges.
/// A rule which cannot preserve the lowering's dependency shape escalates that
/// edge to the unit's structural remount scope before any frame write.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum OrdinaryViewAxisBinding {
    DirectPx {
        origin_offset: f32,
    },
    #[default]
    Structural,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OrdinaryViewValueRule {
    ShapeTranslateX {
        binding: OrdinaryViewAxisBinding,
        center_offset: f32,
    },
    ShapeTranslateY {
        binding: OrdinaryViewAxisBinding,
        center_offset: f32,
    },
    ShapeWorldOpacity {
        default_value: f32,
    },
    /// A bone's bar on the editor canvas: drawn while its drawing's
    /// `rigShowsBones` is on, hidden while it is off or unset.
    ShownBoneOpacity,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OrdinaryViewValueEvaluation {
    Write(f32),
    Structural,
}

impl OrdinaryViewValueRule {
    pub const fn input(self) -> OrdinaryViewInputSlot {
        match self {
            Self::ShapeTranslateX { .. } => OrdinaryViewInputSlot::X,
            Self::ShapeTranslateY { .. } => OrdinaryViewInputSlot::Y,
            Self::ShapeWorldOpacity { .. } => OrdinaryViewInputSlot::Opacity,
            Self::ShownBoneOpacity => OrdinaryViewInputSlot::ShowsBones,
        }
    }

    pub const fn target(self) -> OrdinaryViewSceneSlot {
        match self {
            Self::ShapeTranslateX { .. } => OrdinaryViewSceneSlot::ShapeTranslateX,
            Self::ShapeTranslateY { .. } => OrdinaryViewSceneSlot::ShapeTranslateY,
            Self::ShapeWorldOpacity { .. } | Self::ShownBoneOpacity => {
                OrdinaryViewSceneSlot::ShapeWorldOpacity
            }
        }
    }

    /// The Rive property default used for sparse record emission. This is not
    /// the evaluator's missing-input policy: losing a direct x/y leaf remains
    /// Structural even though the scene property's encoded default is zero.
    pub const fn scene_default_value(self) -> f32 {
        match self {
            Self::ShapeWorldOpacity { default_value } => default_value,
            Self::ShownBoneOpacity => 1.0,
            Self::ShapeTranslateX { .. } | Self::ShapeTranslateY { .. } => 0.0,
        }
    }

    /// Applies the rule's retained mount-time adjustment to an already
    /// flattened value. Axis bindings may be Structural and still have an
    /// authoritative initial coordinate; provenance governs later reads, not
    /// the first scene declaration.
    pub fn initial(self, flattened_value: f32) -> f32 {
        match self {
            Self::ShapeTranslateX { center_offset, .. }
            | Self::ShapeTranslateY { center_offset, .. } => flattened_value + center_offset,
            Self::ShapeWorldOpacity { default_value } => {
                normalize_opacity(Some(flattened_value), default_value)
            }
            Self::ShownBoneOpacity => shown_bone_opacity(flattened_value),
        }
    }

    pub fn evaluate(self, value: Option<f32>) -> OrdinaryViewValueEvaluation {
        match self {
            Self::ShapeTranslateX {
                binding,
                center_offset,
            }
            | Self::ShapeTranslateY {
                binding,
                center_offset,
            } => match (binding, value.filter(|value| value.is_finite())) {
                (OrdinaryViewAxisBinding::DirectPx { origin_offset }, Some(value)) => {
                    let derived = value + origin_offset + center_offset;
                    if derived.is_finite() {
                        OrdinaryViewValueEvaluation::Write(derived)
                    } else {
                        OrdinaryViewValueEvaluation::Structural
                    }
                }
                (OrdinaryViewAxisBinding::DirectPx { .. }, None)
                | (OrdinaryViewAxisBinding::Structural, _) => {
                    OrdinaryViewValueEvaluation::Structural
                }
            },
            Self::ShapeWorldOpacity { default_value } => {
                OrdinaryViewValueEvaluation::Write(normalize_opacity(value, default_value))
            }
            Self::ShownBoneOpacity => {
                OrdinaryViewValueEvaluation::Write(shown_bone_opacity(value.unwrap_or(0.0)))
            }
        }
    }
}

/// A bone's bar draws whole or not at all: 1 for a drawing whose bones
/// show (any value but 0), else 0.
fn shown_bone_opacity(shown: f32) -> f32 {
    if shown != 0.0 && !shown.is_nan() { 1.0 } else { 0.0 }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrdinaryViewValueDeclaration<'a> {
    pub node_id: &'a str,
    pub rule: OrdinaryViewValueRule,
    pub initial_value: f32,
}

/// Solved-geometry recomputation for per-edge borders. Vertex positions and
/// cubic handles are authored from the lowering's dimensions, so hug-sized
/// owners need them re-derived from the solved box. Re-running the lowering
/// itself (rather than duplicating the corner math) keeps this correct by
/// construction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeBorderShapeGeometry {
    pub side: OrdinaryBorderSide,
    pub translate_x: f32,
    pub translate_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeBorderVertexGeometry {
    pub side: OrdinaryBorderSide,
    pub vertex_index: usize,
    pub x: f32,
    pub y: f32,
    pub in_rotation: f32,
    pub in_distance: f32,
    pub out_rotation: f32,
    pub out_distance: f32,
}

#[derive(Default)]
struct EdgeBorderGeometrySink {
    shapes: Vec<EdgeBorderShapeGeometry>,
    vertices: Vec<EdgeBorderVertexGeometry>,
}

impl<'a> OrdinaryViewSink<'a> for EdgeBorderGeometrySink {
    fn object(&mut self, declaration: OrdinaryViewObjectDeclaration<'a>) {
        match declaration.spec {
            OrdinaryViewObjectSpec::BorderShape { side, spec } => {
                self.shapes.push(EdgeBorderShapeGeometry {
                    side,
                    translate_x: spec.translate_x,
                    translate_y: spec.translate_y,
                });
            }
            OrdinaryViewObjectSpec::BorderVertex { side, spec } => {
                self.vertices.push(EdgeBorderVertexGeometry {
                    side,
                    vertex_index: spec.vertex_index,
                    x: spec.x,
                    y: spec.y,
                    in_rotation: spec.in_rotation,
                    in_distance: spec.in_distance,
                    out_rotation: spec.out_rotation,
                    out_distance: spec.out_distance,
                });
            }
            _ => {}
        }
    }
    fn clipping_shape(&mut self, _declaration: OrdinaryViewClippingDeclaration<'a>) {}
    fn value(&mut self, _declaration: OrdinaryViewValueDeclaration<'a>) {}
    fn animation_target(&mut self, _declaration: OrdinaryViewAnimationTargetDeclaration<'a>) {}
}

pub fn edge_border_solved_geometry(
    width: f32,
    height: f32,
    corner_radii: Option<OrdinaryCornerRadii>,
    edges: ResolvedBorderEdges,
) -> (Vec<EdgeBorderShapeGeometry>, Vec<EdgeBorderVertexGeometry>) {
    let mut sink = EdgeBorderGeometrySink::default();
    mount_ordinary_view(
        OrdinaryViewInput {
            focusable: false,
            vector_geometry: None,
            node_id: "edge-border-recompute",
            artboard_id: "edge-border-recompute",
            name: "edge border recompute",
            x: 0.0,
            y: 0.0,
            x_binding: OrdinaryViewAxisBinding::Structural,
            y_binding: OrdinaryViewAxisBinding::Structural,
            width,
            height,
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
            border: ResolvedBorder::Edges(edges),
            corner_radii,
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
    (sink.shapes, sink.vertices)
}

pub trait OrdinaryViewSink<'a> {
    fn object(&mut self, declaration: OrdinaryViewObjectDeclaration<'a>);
    fn clipping_shape(&mut self, declaration: OrdinaryViewClippingDeclaration<'a>);
    fn value(&mut self, declaration: OrdinaryViewValueDeclaration<'a>);
    fn animation_target(&mut self, declaration: OrdinaryViewAnimationTargetDeclaration<'a>);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrdinaryViewInput<'a> {
    pub focusable: bool,
    pub node_id: &'a str,
    pub artboard_id: &'a str,
    pub name: &'a str,
    pub x: f32,
    pub y: f32,
    pub x_binding: OrdinaryViewAxisBinding,
    pub y_binding: OrdinaryViewAxisBinding,
    pub width: f32,
    pub height: f32,
    pub rotation: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub opacity: Option<f32>,
    pub border: ResolvedBorder,
    pub corner_radii: Option<OrdinaryCornerRadii>,
    pub fill_color: OrdinaryFillColorInput<'a>,
    /// Token-resolved `background: linear-gradient(...)`. When present with
    /// at least two stops it replaces the solid fill paint.
    pub background_gradient: Option<&'a crate::SceneViewGradient>,
    pub vector_geometry: Option<&'a crate::vector_geometry::VectorGeometry>,
    /// Token-resolved CSS/RN shadows in CSS paint order (first is topmost).
    pub box_shadows: &'a [crate::SceneViewBoxShadow],
}

fn optional_non_default(value: Option<f32>, default: f32) -> Option<f32> {
    value
        .filter(|value| value.is_finite())
        .filter(|value| *value != default)
}

fn normalize_opacity(value: Option<f32>, default: f32) -> f32 {
    value
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 1.0))
        .unwrap_or(default)
}

fn normalize_radius(value: f32, inset: f32) -> f32 {
    ((if value.is_finite() { value } else { 0.0 }).max(0.0) - inset).max(0.0)
}

pub fn normalize_ordinary_corner_radii(
    radii: Option<OrdinaryCornerRadii>,
    inset: f32,
) -> Option<OrdinaryRectangleCornerRadii> {
    let radii = radii?;
    let top_left = normalize_radius(radii.top_left, inset);
    let top_right = normalize_radius(radii.top_right, inset);
    let bottom_right = normalize_radius(radii.bottom_right, inset);
    let bottom_left = normalize_radius(radii.bottom_left, inset);
    if top_left <= 0.0 && top_right <= 0.0 && bottom_right <= 0.0 && bottom_left <= 0.0 {
        return None;
    }
    let linked = (top_left - top_right).abs() < f32::EPSILON
        && (top_right - bottom_right).abs() < f32::EPSILON
        && (bottom_right - bottom_left).abs() < f32::EPSILON;
    Some(OrdinaryRectangleCornerRadii {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
        linked,
    })
}

/// Exact physical boxes produced by one uniform CSS/RN border width.
///
/// The semantic border box remains `width`/`height`. Rive's stroke rides an
/// inset centerline, while the content clip follows the padding box. Dynamic
/// style bindings use this same function for both branches so their hot values
/// cannot drift from cold ordinary-view materialization.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrdinaryUniformBorderGeometry {
    pub rectangle_width: f32,
    pub rectangle_height: f32,
    pub rectangle_radii: Option<OrdinaryRectangleCornerRadii>,
    pub clip_width: f32,
    pub clip_height: f32,
    pub clip_radii: Option<OrdinaryRectangleCornerRadii>,
}

pub fn resolve_uniform_border_geometry(
    width: f32,
    height: f32,
    radii: Option<OrdinaryCornerRadii>,
    border_width: f32,
) -> Option<OrdinaryUniformBorderGeometry> {
    if !width.is_finite() || !height.is_finite() || !border_width.is_finite() || border_width < 0.0
    {
        return None;
    }
    let insets = BorderInsets {
        top: border_width,
        right: border_width,
        bottom: border_width,
        left: border_width,
    };
    Some(OrdinaryUniformBorderGeometry {
        rectangle_width: (width - border_width).max(0.0),
        rectangle_height: (height - border_width).max(0.0),
        rectangle_radii: normalize_ordinary_corner_radii(radii, border_width / 2.0),
        clip_width: (width - insets.width()).max(0.0),
        clip_height: (height - insets.height()).max(0.0),
        clip_radii: padding_box_corner_radii(radii, insets),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct BorderInsets {
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
}

impl BorderInsets {
    fn from_border(border: ResolvedBorder) -> Self {
        match border {
            ResolvedBorder::Absent => Self::default(),
            ResolvedBorder::Stroke { width, .. } => Self {
                top: width,
                right: width,
                bottom: width,
                left: width,
            },
            ResolvedBorder::Edges(edges) => Self {
                top: edge_width(edges, OrdinaryBorderSide::Top),
                right: edge_width(edges, OrdinaryBorderSide::Right),
                bottom: edge_width(edges, OrdinaryBorderSide::Bottom),
                left: edge_width(edges, OrdinaryBorderSide::Left),
            },
        }
    }

    fn width(self) -> f32 {
        self.left + self.right
    }

    fn height(self) -> f32 {
        self.top + self.bottom
    }
}

fn padding_box_corner_radii(
    radii: Option<OrdinaryCornerRadii>,
    insets: BorderInsets,
) -> Option<OrdinaryRectangleCornerRadii> {
    let radii = radii?;
    // CSS inner radii are elliptical when adjacent border widths differ. Rive
    // rectangles expose one scalar per corner, so retain the largest circle
    // wholly contained by that ellipse: min(rx, ry), or equivalently subtract
    // the larger adjacent inset.
    let top_left = normalize_radius(radii.top_left, insets.top.max(insets.left));
    let top_right = normalize_radius(radii.top_right, insets.top.max(insets.right));
    let bottom_right = normalize_radius(radii.bottom_right, insets.bottom.max(insets.right));
    let bottom_left = normalize_radius(radii.bottom_left, insets.bottom.max(insets.left));
    if top_left <= 0.0 && top_right <= 0.0 && bottom_right <= 0.0 && bottom_left <= 0.0 {
        return None;
    }
    let linked = (top_left - top_right).abs() < f32::EPSILON
        && (top_right - bottom_right).abs() < f32::EPSILON
        && (bottom_right - bottom_left).abs() < f32::EPSILON;
    Some(OrdinaryRectangleCornerRadii {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
        linked,
    })
}

fn physical_number_deltas(
    width_inset: f32,
    height_inset: f32,
    corner_insets: BorderInsets,
) -> OrdinaryViewAnimationNumberDeltas {
    OrdinaryViewAnimationNumberDeltas {
        width: -width_inset,
        height: -height_inset,
        corner_radius_top_left: -corner_insets.top.max(corner_insets.left),
        corner_radius_top_right: -corner_insets.top.max(corner_insets.right),
        corner_radius_bottom_right: -corner_insets.bottom.max(corner_insets.right),
        corner_radius_bottom_left: -corner_insets.bottom.max(corner_insets.left),
    }
}

fn shadow_color(color: u32, opacity: f32) -> u32 {
    let opacity = if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        DEFAULT_OPACITY
    };
    let alpha = ((color >> 24) & 0xff) as f32;
    let alpha = (alpha * opacity).round().clamp(0.0, 255.0) as u32;
    (color & 0x00ff_ffff) | (alpha << 24)
}

fn shadow_corner_radii(
    radii: Option<OrdinaryCornerRadii>,
    spread: f32,
    inset: bool,
) -> Option<OrdinaryRectangleCornerRadii> {
    let radii = radii?;
    let adjustment = if inset { -spread } else { spread };
    let adjust = |value: f32| ((if value.is_finite() { value } else { 0.0 }) + adjustment).max(0.0);
    let top_left = adjust(radii.top_left);
    let top_right = adjust(radii.top_right);
    let bottom_right = adjust(radii.bottom_right);
    let bottom_left = adjust(radii.bottom_left);
    let linked = (top_left - top_right).abs() < f32::EPSILON
        && (top_right - bottom_right).abs() < f32::EPSILON
        && (bottom_right - bottom_left).abs() < f32::EPSILON;
    Some(OrdinaryRectangleCornerRadii {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
        linked,
    })
}

fn mount_shadow<'a>(
    input: OrdinaryViewInput<'a>,
    shadow_index: usize,
    shadow: &crate::SceneViewBoxShadow,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    let spread = if shadow.spread_distance.is_finite() {
        shadow.spread_distance
    } else {
        0.0
    };
    let dimension_adjustment = if shadow.inset { -spread } else { spread } * 2.0;
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Artboard(input.artboard_id),
        spec: OrdinaryViewObjectSpec::ShadowShape {
            shadow_index,
            inset: shadow.inset,
            world_opacity: normalize_opacity(input.opacity, DEFAULT_OPACITY),
            spec: OrdinaryShapeSpec {
                name: format!("{} Shadow {shadow_index} Shape", input.name),
                translate_x: input.x + input.width / 2.0,
                translate_y: input.y + input.height / 2.0,
                rotation: optional_non_default(input.rotation, 0.0),
                scale_x: optional_non_default(input.scale_x, 1.0),
                scale_y: optional_non_default(input.scale_y, 1.0),
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::ShadowShape(
            shadow_index,
            shadow.inset,
        )),
        spec: OrdinaryViewObjectSpec::ShadowRectangle {
            shadow_index,
            inset: shadow.inset,
            spec: OrdinaryRectangleSpec {
                name: format!("{} Shadow {shadow_index} Rectangle", input.name),
                width: (input.width + dimension_adjustment).max(0.0),
                height: (input.height + dimension_adjustment).max(0.0),
                corner_radii: shadow_corner_radii(input.corner_radii, spread, shadow.inset),
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::ShadowShape(
            shadow_index,
            shadow.inset,
        )),
        spec: OrdinaryViewObjectSpec::ShadowFill {
            shadow_index,
            inset: shadow.inset,
            spec: OrdinaryFillSpec {
                name: format!("{} Shadow {shadow_index} Fill", input.name),
                rule: OrdinaryFillRule::Clockwise,
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::ShadowFill(
            shadow_index,
            shadow.inset,
        )),
        spec: OrdinaryViewObjectSpec::ShadowColor {
            shadow_index,
            inset: shadow.inset,
            spec: OrdinarySolidColorSpec {
                name: format!("{} Shadow {shadow_index} Color", input.name),
                color: shadow_color(shadow.color, shadow.opacity),
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::ShadowFill(
            shadow_index,
            shadow.inset,
        )),
        spec: OrdinaryViewObjectSpec::ShadowFeather {
            shadow_index,
            spec: OrdinaryFeatherSpec {
                name: format!("{} Shadow {shadow_index} Feather", input.name),
                space: OrdinaryFeatherSpace::Local,
                strength: shadow.blur_radius.max(0.0),
                offset_x: shadow.offset_x,
                offset_y: shadow.offset_y,
                inner: shadow.inset,
            },
        },
    });
}

fn normalized_border_edges(edges: ResolvedBorderEdges) -> ResolvedBorderEdges {
    let normalize = |edge: Option<ResolvedBorderEdge>| {
        edge.filter(|edge| edge.width.is_finite() && edge.width > 0.0)
    };
    ResolvedBorderEdges {
        top: normalize(edges.top),
        right: normalize(edges.right),
        bottom: normalize(edges.bottom),
        left: normalize(edges.left),
    }
}

fn fit_border_edge_pair(
    first: Option<ResolvedBorderEdge>,
    second: Option<ResolvedBorderEdge>,
    extent: f32,
) -> (Option<ResolvedBorderEdge>, Option<ResolvedBorderEdge>) {
    let first_width = first.map_or(0.0, |edge| edge.width);
    let second_width = second.map_or(0.0, |edge| edge.width);
    let sum = first_width + second_width;
    let scale = if sum > extent.max(0.0) && sum > 0.0 {
        extent.max(0.0) / sum
    } else {
        1.0
    };
    (
        first.map(|edge| ResolvedBorderEdge {
            width: edge.width * scale,
            ..edge
        }),
        second.map(|edge| ResolvedBorderEdge {
            width: edge.width * scale,
            ..edge
        }),
    )
}

fn fitted_border_edges(
    input: OrdinaryViewInput<'_>,
    edges: ResolvedBorderEdges,
) -> ResolvedBorderEdges {
    let (top, bottom) = fit_border_edge_pair(edges.top, edges.bottom, input.height);
    let (left, right) = fit_border_edge_pair(edges.left, edges.right, input.width);
    ResolvedBorderEdges {
        top,
        right,
        bottom,
        left,
    }
}

#[derive(Debug, Clone, Copy)]
struct BorderPoint {
    x: f32,
    y: f32,
}

impl BorderPoint {
    fn midpoint(self, other: Self) -> Self {
        Self {
            x: (self.x + other.x) / 2.0,
            y: (self.y + other.y) / 2.0,
        }
    }

    fn nearly_equals(self, other: Self) -> bool {
        (self.x - other.x).abs() <= f32::EPSILON && (self.y - other.y).abs() <= f32::EPSILON
    }

    fn distance(self, other: Self) -> f32 {
        (self.x - other.x).portable_hypot(self.y - other.y)
    }
}

#[derive(Debug, Clone, Copy)]
struct BorderCubicSegment {
    start: BorderPoint,
    control_1: BorderPoint,
    control_2: BorderPoint,
    end: BorderPoint,
}

impl BorderCubicSegment {
    fn line(start: BorderPoint, end: BorderPoint) -> Self {
        Self {
            start,
            control_1: BorderPoint {
                x: start.x + (end.x - start.x) / 3.0,
                y: start.y + (end.y - start.y) / 3.0,
            },
            control_2: BorderPoint {
                x: start.x + 2.0 * (end.x - start.x) / 3.0,
                y: start.y + 2.0 * (end.y - start.y) / 3.0,
            },
            end,
        }
    }

    fn midpoint(self, other: Self) -> Self {
        Self {
            start: self.start.midpoint(other.start),
            control_1: self.control_1.midpoint(other.control_1),
            control_2: self.control_2.midpoint(other.control_2),
            end: self.end.midpoint(other.end),
        }
    }

    fn point(self, t: f32) -> BorderPoint {
        let one_minus_t = 1.0 - t;
        let a = one_minus_t * one_minus_t * one_minus_t;
        let b = 3.0 * one_minus_t * one_minus_t * t;
        let c = 3.0 * one_minus_t * t * t;
        let d = t * t * t;
        BorderPoint {
            x: a * self.start.x + b * self.control_1.x + c * self.control_2.x + d * self.end.x,
            y: a * self.start.y + b * self.control_1.y + c * self.control_2.y + d * self.end.y,
        }
    }

    fn approximate_length(self) -> f32 {
        let mut previous = self.start;
        let mut length = 0.0;
        for step in 1..=16 {
            let point = self.point(step as f32 / 16.0);
            length += previous.distance(point);
            previous = point;
        }
        length
    }
}

#[derive(Debug, Clone, Copy)]
struct BorderEllipse {
    center: BorderPoint,
    radius_x: f32,
    radius_y: f32,
}

impl BorderEllipse {
    fn point(self, angle: f32) -> BorderPoint {
        BorderPoint {
            x: self.center.x + self.radius_x * angle.portable_cos(),
            y: self.center.y + self.radius_y * angle.portable_sin(),
        }
    }

    fn segment(
        self,
        start_angle: f32,
        end_angle: f32,
        fallback_start: BorderPoint,
        fallback_end: BorderPoint,
    ) -> BorderCubicSegment {
        if self.radius_x <= f32::EPSILON || self.radius_y <= f32::EPSILON {
            return BorderCubicSegment::line(fallback_start, fallback_end);
        }
        let start = self.point(start_angle);
        let end = self.point(end_angle);
        let alpha = 4.0 / 3.0 * ((end_angle - start_angle) / 4.0).portable_tan();
        let start_tangent = BorderPoint {
            x: -self.radius_x * start_angle.portable_sin(),
            y: self.radius_y * start_angle.portable_cos(),
        };
        let end_tangent = BorderPoint {
            x: -self.radius_x * end_angle.portable_sin(),
            y: self.radius_y * end_angle.portable_cos(),
        };
        BorderCubicSegment {
            start,
            control_1: BorderPoint {
                x: start.x + alpha * start_tangent.x,
                y: start.y + alpha * start_tangent.y,
            },
            control_2: BorderPoint {
                x: end.x - alpha * end_tangent.x,
                y: end.y - alpha * end_tangent.y,
            },
            end,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct BorderCornerGeometry {
    outer: BorderEllipse,
    outer_split: BorderPoint,
    outer_split_angle: f32,
    inner: BorderEllipse,
    inner_split: BorderPoint,
    inner_split_angle: f32,
}

#[derive(Debug, Clone, Copy)]
struct BorderPathVertex {
    point: BorderPoint,
    incoming: BorderPoint,
    outgoing: BorderPoint,
}

struct BorderPathBuilder {
    vertices: Vec<BorderPathVertex>,
}

impl BorderPathBuilder {
    fn new(start: BorderPoint) -> Self {
        Self {
            vertices: vec![BorderPathVertex {
                point: start,
                incoming: BorderPoint { x: 0.0, y: 0.0 },
                outgoing: BorderPoint { x: 0.0, y: 0.0 },
            }],
        }
    }

    fn line_to(&mut self, point: BorderPoint) {
        if self
            .vertices
            .last()
            .is_some_and(|vertex| vertex.point.nearly_equals(point))
        {
            return;
        }
        self.vertices.push(BorderPathVertex {
            point,
            incoming: BorderPoint { x: 0.0, y: 0.0 },
            outgoing: BorderPoint { x: 0.0, y: 0.0 },
        });
    }

    fn cubic(&mut self, segment: BorderCubicSegment) {
        if self
            .vertices
            .last()
            .is_some_and(|vertex| !vertex.point.nearly_equals(segment.start))
        {
            self.line_to(segment.start);
        }
        let Some(previous) = self.vertices.last_mut() else {
            return;
        };
        if previous.point.nearly_equals(segment.end)
            && previous.point.nearly_equals(segment.control_1)
            && segment.end.nearly_equals(segment.control_2)
        {
            return;
        }
        previous.outgoing = BorderPoint {
            x: segment.control_1.x - previous.point.x,
            y: segment.control_1.y - previous.point.y,
        };
        self.vertices.push(BorderPathVertex {
            point: segment.end,
            incoming: BorderPoint {
                x: segment.control_2.x - segment.end.x,
                y: segment.control_2.y - segment.end.y,
            },
            outgoing: BorderPoint { x: 0.0, y: 0.0 },
        });
    }

    fn arc(
        &mut self,
        ellipse: BorderEllipse,
        start_angle: f32,
        end_angle: f32,
        fallback_start: BorderPoint,
        fallback_end: BorderPoint,
    ) {
        self.cubic(ellipse.segment(start_angle, end_angle, fallback_start, fallback_end));
    }

    fn approximate_length(&self) -> f32 {
        self.vertices
            .windows(2)
            .map(|pair| {
                let start = pair[0];
                let end = pair[1];
                BorderCubicSegment {
                    start: start.point,
                    control_1: BorderPoint {
                        x: start.point.x + start.outgoing.x,
                        y: start.point.y + start.outgoing.y,
                    },
                    control_2: BorderPoint {
                        x: end.point.x + end.incoming.x,
                        y: end.point.y + end.incoming.y,
                    },
                    end: end.point,
                }
                .approximate_length()
            })
            .sum()
    }

    /// Continue the authored centerline past its terminal side-ownership split.
    ///
    /// The extension is painted only by the dash sequence's terminal OFF run.
    /// A full stroke width puts the round-cap endpoint at least one cap radius
    /// beyond the clipping boundary, so the side wedge removes it completely.
    fn extend_terminal_tangent(&mut self, distance: f32, fallback_direction: BorderPoint) -> f32 {
        if !(distance.is_finite() && distance > 0.0) {
            return 0.0;
        }
        let Some(terminal) = self.vertices.last().copied() else {
            return 0.0;
        };
        let tangent = BorderPoint {
            x: -terminal.incoming.x,
            y: -terminal.incoming.y,
        };
        let tangent_length = tangent.x.portable_hypot(tangent.y);
        let (direction, direction_length) = if tangent_length > f32::EPSILON {
            (tangent, tangent_length)
        } else {
            let fallback_length = fallback_direction.x.portable_hypot(fallback_direction.y);
            (fallback_direction, fallback_length)
        };
        if direction_length <= f32::EPSILON {
            return 0.0;
        }
        self.line_to(BorderPoint {
            x: terminal.point.x + direction.x / direction_length * distance,
            y: terminal.point.y + direction.y / direction_length * distance,
        });
        distance
    }
}

fn vector_polar(vector: BorderPoint) -> (f32, f32) {
    let distance = vector.x.portable_hypot(vector.y);
    if distance <= f32::EPSILON {
        (0.0, 0.0)
    } else {
        (vector.y.portable_atan2(vector.x), distance)
    }
}

fn edge_width(edges: ResolvedBorderEdges, side: OrdinaryBorderSide) -> f32 {
    edges.edge(side).map_or(0.0, |edge| edge.width)
}

fn first_ray_ellipse_intersection(
    direction: BorderPoint,
    ellipse: BorderEllipse,
) -> Option<BorderPoint> {
    if ellipse.radius_x <= f32::EPSILON || ellipse.radius_y <= f32::EPSILON {
        return None;
    }
    let dx = direction.x / ellipse.radius_x;
    let dy = direction.y / ellipse.radius_y;
    let cx = ellipse.center.x / ellipse.radius_x;
    let cy = ellipse.center.y / ellipse.radius_y;
    let a = dx * dx + dy * dy;
    let b = -2.0 * (dx * cx + dy * cy);
    let c = cx * cx + cy * cy - 1.0;
    if a <= f32::EPSILON {
        return None;
    }
    let discriminant = (b * b - 4.0 * a * c).max(0.0);
    let root = discriminant.sqrt();
    let t = [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)]
        .into_iter()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .min_by(f32::total_cmp)?;
    Some(BorderPoint {
        x: direction.x * t,
        y: direction.y * t,
    })
}

fn border_corner_geometry(
    input: OrdinaryViewInput<'_>,
    edges: ResolvedBorderEdges,
    horizontal_side: OrdinaryBorderSide,
    vertical_side: OrdinaryBorderSide,
    radius: f32,
    sign_x: f32,
    sign_y: f32,
) -> BorderCornerGeometry {
    let half_width = input.width.max(0.0) / 2.0;
    let half_height = input.height.max(0.0) / 2.0;
    let horizontal_width = edge_width(edges, horizontal_side);
    let vertical_width = edge_width(edges, vertical_side);
    // Match native rounded rectangles so custom border wedges cannot
    // overlap or escape a box whose layout is smaller than its authored radius.
    let radius = if radius.is_finite() {
        radius.abs().min(half_width.min(half_height))
    } else {
        0.0
    };
    let outer_local = BorderEllipse {
        center: BorderPoint {
            x: radius,
            y: radius,
        },
        radius_x: radius,
        radius_y: radius,
    };
    let direction = BorderPoint {
        x: horizontal_width,
        y: vertical_width,
    };
    let outer_split_local = first_ray_ellipse_intersection(direction, outer_local)
        .unwrap_or(BorderPoint { x: 0.0, y: 0.0 });
    let inner_radius_x = (radius - horizontal_width).max(0.0);
    let inner_radius_y = (radius - vertical_width).max(0.0);
    let inner_local = BorderEllipse {
        center: BorderPoint {
            x: horizontal_width + inner_radius_x,
            y: vertical_width + inner_radius_y,
        },
        radius_x: inner_radius_x,
        radius_y: inner_radius_y,
    };
    let inner_split_local =
        first_ray_ellipse_intersection(direction, inner_local).unwrap_or(BorderPoint {
            x: horizontal_width,
            y: vertical_width,
        });
    let map = |point: BorderPoint| BorderPoint {
        x: sign_x * half_width - sign_x * point.x,
        y: sign_y * half_height - sign_y * point.y,
    };
    let map_ellipse = |ellipse: BorderEllipse| BorderEllipse {
        center: map(ellipse.center),
        radius_x: ellipse.radius_x,
        radius_y: ellipse.radius_y,
    };
    let outer = map_ellipse(outer_local);
    let inner = map_ellipse(inner_local);
    let outer_split = map(outer_split_local);
    let inner_split = map(inner_split_local);
    let angle = |ellipse: BorderEllipse, point: BorderPoint, fallback: f32| {
        if ellipse.radius_x <= f32::EPSILON || ellipse.radius_y <= f32::EPSILON {
            fallback
        } else {
            ((point.y - ellipse.center.y) / ellipse.radius_y)
                .portable_atan2((point.x - ellipse.center.x) / ellipse.radius_x)
        }
    };
    let fallback = match (sign_x.is_sign_negative(), sign_y.is_sign_negative()) {
        (true, true) => -3.0 * std::f32::consts::FRAC_PI_4,
        (false, true) => -std::f32::consts::FRAC_PI_4,
        (false, false) => std::f32::consts::FRAC_PI_4,
        (true, false) => 3.0 * std::f32::consts::FRAC_PI_4,
    };
    BorderCornerGeometry {
        outer,
        outer_split,
        outer_split_angle: angle(outer, outer_split, fallback),
        inner,
        inner_split,
        inner_split_angle: angle(inner, inner_split, fallback),
    }
}

fn border_corners(
    input: OrdinaryViewInput<'_>,
    edges: ResolvedBorderEdges,
) -> [BorderCornerGeometry; 4] {
    let radii = input.corner_radii.unwrap_or_default();
    [
        border_corner_geometry(
            input,
            edges,
            OrdinaryBorderSide::Left,
            OrdinaryBorderSide::Top,
            radii.top_left,
            -1.0,
            -1.0,
        ),
        border_corner_geometry(
            input,
            edges,
            OrdinaryBorderSide::Right,
            OrdinaryBorderSide::Top,
            radii.top_right,
            1.0,
            -1.0,
        ),
        border_corner_geometry(
            input,
            edges,
            OrdinaryBorderSide::Right,
            OrdinaryBorderSide::Bottom,
            radii.bottom_right,
            1.0,
            1.0,
        ),
        border_corner_geometry(
            input,
            edges,
            OrdinaryBorderSide::Left,
            OrdinaryBorderSide::Bottom,
            radii.bottom_left,
            -1.0,
            1.0,
        ),
    ]
}

fn solid_border_edge_path(
    side: OrdinaryBorderSide,
    corners: [BorderCornerGeometry; 4],
) -> BorderPathBuilder {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let [top_left, top_right, bottom_right, bottom_left] = corners;
    let mut path = match side {
        OrdinaryBorderSide::Top => BorderPathBuilder::new(top_left.outer_split),
        OrdinaryBorderSide::Right => BorderPathBuilder::new(top_right.outer_split),
        OrdinaryBorderSide::Bottom => BorderPathBuilder::new(bottom_right.outer_split),
        OrdinaryBorderSide::Left => BorderPathBuilder::new(bottom_left.outer_split),
    };
    match side {
        OrdinaryBorderSide::Top => {
            path.arc(
                top_left.outer,
                top_left.outer_split_angle,
                -FRAC_PI_2,
                top_left.outer_split,
                top_left.outer.point(-FRAC_PI_2),
            );
            path.line_to(top_right.outer.point(-FRAC_PI_2));
            path.arc(
                top_right.outer,
                -FRAC_PI_2,
                top_right.outer_split_angle,
                top_right.outer.point(-FRAC_PI_2),
                top_right.outer_split,
            );
            path.line_to(top_right.inner_split);
            path.arc(
                top_right.inner,
                top_right.inner_split_angle,
                -FRAC_PI_2,
                top_right.inner_split,
                top_right.inner.point(-FRAC_PI_2),
            );
            path.line_to(top_left.inner.point(-FRAC_PI_2));
            path.arc(
                top_left.inner,
                -FRAC_PI_2,
                top_left.inner_split_angle,
                top_left.inner.point(-FRAC_PI_2),
                top_left.inner_split,
            );
        }
        OrdinaryBorderSide::Right => {
            path.arc(
                top_right.outer,
                top_right.outer_split_angle,
                0.0,
                top_right.outer_split,
                top_right.outer.point(0.0),
            );
            path.line_to(bottom_right.outer.point(0.0));
            path.arc(
                bottom_right.outer,
                0.0,
                bottom_right.outer_split_angle,
                bottom_right.outer.point(0.0),
                bottom_right.outer_split,
            );
            path.line_to(bottom_right.inner_split);
            path.arc(
                bottom_right.inner,
                bottom_right.inner_split_angle,
                0.0,
                bottom_right.inner_split,
                bottom_right.inner.point(0.0),
            );
            path.line_to(top_right.inner.point(0.0));
            path.arc(
                top_right.inner,
                0.0,
                top_right.inner_split_angle,
                top_right.inner.point(0.0),
                top_right.inner_split,
            );
        }
        OrdinaryBorderSide::Bottom => {
            path.arc(
                bottom_right.outer,
                bottom_right.outer_split_angle,
                FRAC_PI_2,
                bottom_right.outer_split,
                bottom_right.outer.point(FRAC_PI_2),
            );
            path.line_to(bottom_left.outer.point(FRAC_PI_2));
            path.arc(
                bottom_left.outer,
                FRAC_PI_2,
                bottom_left.outer_split_angle,
                bottom_left.outer.point(FRAC_PI_2),
                bottom_left.outer_split,
            );
            path.line_to(bottom_left.inner_split);
            path.arc(
                bottom_left.inner,
                bottom_left.inner_split_angle,
                FRAC_PI_2,
                bottom_left.inner_split,
                bottom_left.inner.point(FRAC_PI_2),
            );
            path.line_to(bottom_right.inner.point(FRAC_PI_2));
            path.arc(
                bottom_right.inner,
                FRAC_PI_2,
                bottom_right.inner_split_angle,
                bottom_right.inner.point(FRAC_PI_2),
                bottom_right.inner_split,
            );
        }
        OrdinaryBorderSide::Left => {
            path.arc(
                bottom_left.outer,
                bottom_left.outer_split_angle,
                PI,
                bottom_left.outer_split,
                bottom_left.outer.point(PI),
            );
            path.line_to(top_left.outer.point(PI));
            path.arc(
                top_left.outer,
                PI,
                top_left.outer_split_angle + TAU,
                top_left.outer.point(PI),
                top_left.outer_split,
            );
            path.line_to(top_left.inner_split);
            path.arc(
                top_left.inner,
                top_left.inner_split_angle + TAU,
                PI,
                top_left.inner_split,
                top_left.inner.point(PI),
            );
            path.line_to(bottom_left.inner.point(PI));
            path.arc(
                bottom_left.inner,
                PI,
                bottom_left.inner_split_angle,
                bottom_left.inner.point(PI),
                bottom_left.inner_split,
            );
        }
    }
    path
}

fn center_border_outline(corners: [BorderCornerGeometry; 4]) -> BorderPathBuilder {
    use std::f32::consts::{FRAC_PI_2, PI};
    let centers = corners.map(|corner| BorderEllipse {
        center: corner.outer.center.midpoint(corner.inner.center),
        radius_x: (corner.outer.radius_x + corner.inner.radius_x) / 2.0,
        radius_y: (corner.outer.radius_y + corner.inner.radius_y) / 2.0,
    });
    let mut path = BorderPathBuilder::new(centers[0].point(-FRAC_PI_2));
    for (corner, start) in [
        (centers[1], -FRAC_PI_2),
        (centers[2], 0.0),
        (centers[3], FRAC_PI_2),
        (centers[0], PI),
    ] {
        path.line_to(corner.point(start));
        path.arc(
            corner,
            start,
            start + FRAC_PI_2,
            corner.point(start),
            corner.point(start + FRAC_PI_2),
        );
    }
    path
}

fn center_border_edge_path(
    side: OrdinaryBorderSide,
    corners: [BorderCornerGeometry; 4],
) -> BorderPathBuilder {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let [top_left, top_right, bottom_right, bottom_left] = corners;
    let center_arc = |outer: BorderEllipse,
                      outer_start: f32,
                      outer_end: f32,
                      outer_start_point: BorderPoint,
                      outer_end_point: BorderPoint,
                      inner: BorderEllipse,
                      inner_start: f32,
                      inner_end: f32,
                      inner_start_point: BorderPoint,
                      inner_end_point: BorderPoint| {
        outer
            .segment(outer_start, outer_end, outer_start_point, outer_end_point)
            .midpoint(inner.segment(inner_start, inner_end, inner_start_point, inner_end_point))
    };
    let mut path = match side {
        OrdinaryBorderSide::Top => {
            BorderPathBuilder::new(top_left.outer_split.midpoint(top_left.inner_split))
        }
        OrdinaryBorderSide::Right => {
            BorderPathBuilder::new(top_right.outer_split.midpoint(top_right.inner_split))
        }
        OrdinaryBorderSide::Bottom => {
            BorderPathBuilder::new(bottom_right.outer_split.midpoint(bottom_right.inner_split))
        }
        OrdinaryBorderSide::Left => {
            BorderPathBuilder::new(bottom_left.outer_split.midpoint(bottom_left.inner_split))
        }
    };
    match side {
        OrdinaryBorderSide::Top => {
            path.cubic(center_arc(
                top_left.outer,
                top_left.outer_split_angle,
                -FRAC_PI_2,
                top_left.outer_split,
                top_left.outer.point(-FRAC_PI_2),
                top_left.inner,
                top_left.inner_split_angle,
                -FRAC_PI_2,
                top_left.inner_split,
                top_left.inner.point(-FRAC_PI_2),
            ));
            path.line_to(
                top_right
                    .outer
                    .point(-FRAC_PI_2)
                    .midpoint(top_right.inner.point(-FRAC_PI_2)),
            );
            path.cubic(center_arc(
                top_right.outer,
                -FRAC_PI_2,
                top_right.outer_split_angle,
                top_right.outer.point(-FRAC_PI_2),
                top_right.outer_split,
                top_right.inner,
                -FRAC_PI_2,
                top_right.inner_split_angle,
                top_right.inner.point(-FRAC_PI_2),
                top_right.inner_split,
            ));
        }
        OrdinaryBorderSide::Right => {
            path.cubic(center_arc(
                top_right.outer,
                top_right.outer_split_angle,
                0.0,
                top_right.outer_split,
                top_right.outer.point(0.0),
                top_right.inner,
                top_right.inner_split_angle,
                0.0,
                top_right.inner_split,
                top_right.inner.point(0.0),
            ));
            path.line_to(
                bottom_right
                    .outer
                    .point(0.0)
                    .midpoint(bottom_right.inner.point(0.0)),
            );
            path.cubic(center_arc(
                bottom_right.outer,
                0.0,
                bottom_right.outer_split_angle,
                bottom_right.outer.point(0.0),
                bottom_right.outer_split,
                bottom_right.inner,
                0.0,
                bottom_right.inner_split_angle,
                bottom_right.inner.point(0.0),
                bottom_right.inner_split,
            ));
        }
        OrdinaryBorderSide::Bottom => {
            path.cubic(center_arc(
                bottom_right.outer,
                bottom_right.outer_split_angle,
                FRAC_PI_2,
                bottom_right.outer_split,
                bottom_right.outer.point(FRAC_PI_2),
                bottom_right.inner,
                bottom_right.inner_split_angle,
                FRAC_PI_2,
                bottom_right.inner_split,
                bottom_right.inner.point(FRAC_PI_2),
            ));
            path.line_to(
                bottom_left
                    .outer
                    .point(FRAC_PI_2)
                    .midpoint(bottom_left.inner.point(FRAC_PI_2)),
            );
            path.cubic(center_arc(
                bottom_left.outer,
                FRAC_PI_2,
                bottom_left.outer_split_angle,
                bottom_left.outer.point(FRAC_PI_2),
                bottom_left.outer_split,
                bottom_left.inner,
                FRAC_PI_2,
                bottom_left.inner_split_angle,
                bottom_left.inner.point(FRAC_PI_2),
                bottom_left.inner_split,
            ));
        }
        OrdinaryBorderSide::Left => {
            path.cubic(center_arc(
                bottom_left.outer,
                bottom_left.outer_split_angle,
                PI,
                bottom_left.outer_split,
                bottom_left.outer.point(PI),
                bottom_left.inner,
                bottom_left.inner_split_angle,
                PI,
                bottom_left.inner_split,
                bottom_left.inner.point(PI),
            ));
            path.line_to(top_left.outer.point(PI).midpoint(top_left.inner.point(PI)));
            path.cubic(center_arc(
                top_left.outer,
                PI,
                top_left.outer_split_angle + TAU,
                top_left.outer.point(PI),
                top_left.outer_split,
                top_left.inner,
                PI,
                top_left.inner_split_angle + TAU,
                top_left.inner.point(PI),
                top_left.inner_split,
            ));
        }
    }
    path
}

/// Preserve the authored cadence across the side-owned centerline. A terminal
/// geometry guard is deliberately added only to the final OFF run: it cannot
/// change the owned ON count, and one full cadence of slack prevents the
/// repeated pattern from wrapping back to ON before the guard endpoint.
fn border_side_dash_runs(
    owned_length: f32,
    dash: f32,
    target_gap: f32,
    terminal_guard_length: f32,
) -> Option<Vec<f32>> {
    if !(owned_length.is_finite() && owned_length > 0.0)
        || !(dash.is_finite() && dash >= 0.0)
        || !(target_gap.is_finite() && target_gap > 0.0)
        || !(terminal_guard_length.is_finite() && terminal_guard_length >= 0.0)
    {
        return None;
    }
    let step = dash + target_gap;
    let count = ((owned_length / step).ceil() as i64).max(1);
    let mut runs = Vec::with_capacity(count as usize * 2);
    for _ in 0..count {
        runs.push(dash);
        runs.push(target_gap);
    }
    if let Some(final_off) = runs.last_mut() {
        *final_off += terminal_guard_length
            + if terminal_guard_length > 0.0 {
                step
            } else {
                0.0
            };
    }
    Some(runs)
}

const fn clockwise_border_guard_direction(side: OrdinaryBorderSide) -> BorderPoint {
    match side {
        OrdinaryBorderSide::Top => BorderPoint { x: 0.0, y: 1.0 },
        OrdinaryBorderSide::Right => BorderPoint { x: -1.0, y: 0.0 },
        OrdinaryBorderSide::Bottom => BorderPoint { x: 0.0, y: -1.0 },
        OrdinaryBorderSide::Left => BorderPoint { x: 1.0, y: 0.0 },
    }
}

fn mount_border_clip_source<'a>(
    input: OrdinaryViewInput<'a>,
    side: OrdinaryBorderSide,
    path: BorderPathBuilder,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
        spec: OrdinaryViewObjectSpec::BorderClipSourceShape {
            side,
            spec: OrdinaryShapeSpec {
                name: format!("{} Border {} Clip Source", input.name, side.name()),
                translate_x: 0.0,
                translate_y: 0.0,
                rotation: None,
                scale_x: None,
                scale_y: None,
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderClipSourceShape(side)),
        spec: OrdinaryViewObjectSpec::BorderClipSourcePath {
            side,
            spec: OrdinaryPointsPathSpec {
                name: format!("{} Border {} Clip Source Path", input.name, side.name()),
                is_closed: true,
            },
        },
    });
    for (vertex_index, vertex) in path.vertices.into_iter().enumerate() {
        let (in_rotation, in_distance) = vector_polar(vertex.incoming);
        let (out_rotation, out_distance) = vector_polar(vertex.outgoing);
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderClipSourcePath(side)),
            spec: OrdinaryViewObjectSpec::BorderClipSourceVertex {
                side,
                spec: OrdinaryCubicDetachedVertexSpec {
                    vertex_index,
                    name: format!(
                        "{} Border {} Clip Source Vertex {vertex_index}",
                        input.name,
                        side.name()
                    ),
                    x: vertex.point.x,
                    y: vertex.point.y,
                    in_rotation,
                    in_distance,
                    out_rotation,
                    out_distance,
                },
            },
        });
    }
}

fn mount_border_edge<'a>(
    input: OrdinaryViewInput<'a>,
    edges: ResolvedBorderEdges,
    side: OrdinaryBorderSide,
    edge: ResolvedBorderEdge,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    let corners = border_corners(input, edges);
    let closed_pattern = matches!(edge.pattern, ResolvedBorderPattern::Dash { .. })
        && input.corner_radii.is_some_and(|r| {
            r.top_left != 0.0 || r.top_right != 0.0 || r.bottom_left != 0.0 || r.bottom_right != 0.0
        });
    let (mut path, is_closed, clip_source) = match edge.pattern {
        ResolvedBorderPattern::Solid => (solid_border_edge_path(side, corners), true, None),
        ResolvedBorderPattern::Dash { .. } => (
            if closed_pattern {
                center_border_outline(corners)
            } else {
                center_border_edge_path(side, corners)
            },
            closed_pattern,
            Some(solid_border_edge_path(side, corners)),
        ),
    };
    let owned_path_length = path.approximate_length();
    let terminal_guard_length = match edge.pattern {
        ResolvedBorderPattern::Dash {
            round_cap: true, ..
        } => {
            if closed_pattern {
                0.0
            } else {
                path.extend_terminal_tangent(edge.width, clockwise_border_guard_direction(side))
            }
        }
        ResolvedBorderPattern::Solid
        | ResolvedBorderPattern::Dash {
            round_cap: false, ..
        } => 0.0,
    };
    if let Some(clip_source) = clip_source {
        mount_border_clip_source(input, side, clip_source, sink);
    }
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
        spec: OrdinaryViewObjectSpec::BorderShape {
            side,
            spec: OrdinaryShapeSpec {
                name: format!("{} Border {} Shape", input.name, side.name()),
                translate_x: 0.0,
                translate_y: 0.0,
                rotation: None,
                scale_x: None,
                scale_y: None,
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderShape(side)),
        spec: OrdinaryViewObjectSpec::BorderPath {
            side,
            spec: OrdinaryPointsPathSpec {
                name: format!("{} Border {} Path", input.name, side.name()),
                is_closed,
            },
        },
    });
    for (vertex_index, vertex) in path.vertices.into_iter().enumerate() {
        let (in_rotation, in_distance) = vector_polar(vertex.incoming);
        let (out_rotation, out_distance) = vector_polar(vertex.outgoing);
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderPath(side)),
            spec: OrdinaryViewObjectSpec::BorderVertex {
                side,
                spec: OrdinaryCubicDetachedVertexSpec {
                    vertex_index,
                    name: format!(
                        "{} Border {} Vertex {vertex_index}",
                        input.name,
                        side.name()
                    ),
                    x: vertex.point.x,
                    y: vertex.point.y,
                    in_rotation,
                    in_distance,
                    out_rotation,
                    out_distance,
                },
            },
        });
    }
    match edge.pattern {
        ResolvedBorderPattern::Solid => mount_solid_border_edge_paint(input, side, edge, sink),
        ResolvedBorderPattern::Dash {
            target_on,
            target_off,
            round_cap,
        } => mount_patterned_border_edge_paint(
            input,
            side,
            edge,
            owned_path_length,
            terminal_guard_length,
            target_on,
            target_off,
            round_cap,
            closed_pattern,
            sink,
        ),
    }
    if matches!(edge.pattern, ResolvedBorderPattern::Dash { .. }) {
        sink.clipping_shape(OrdinaryViewClippingDeclaration {
            node_id: input.node_id,
            object: OrdinaryViewObject::BorderClippingShape(side),
            parent: OrdinaryViewObject::BorderShape(side),
            source: OrdinaryViewObject::BorderClipSourceShape(side),
            name: format!("{} Border {} Clip", input.name, side.name()),
            fill_rule: OrdinaryFillRule::NonZero,
            is_visible: true,
        });
    }
}

fn mount_solid_border_edge_paint<'a>(
    input: OrdinaryViewInput<'a>,
    side: OrdinaryBorderSide,
    edge: ResolvedBorderEdge,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderShape(side)),
        spec: OrdinaryViewObjectSpec::BorderFill {
            side,
            spec: OrdinaryFillSpec {
                name: format!("{} Border {} Fill", input.name, side.name()),
                rule: OrdinaryFillRule::NonZero,
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderFill(side)),
        spec: OrdinaryViewObjectSpec::BorderColor {
            side,
            spec: OrdinarySolidColorSpec {
                name: format!("{} Border {} Color", input.name, side.name()),
                color: edge.color,
            },
        },
    });
}

// Rounded CSS borders distribute one repeating pattern over the closed outline;
// the individual side wedges select its paint, rather than restarting its phase.
// Reference: Blink BoxBorderPainter::DrawCurvedDashedDottedBoxSide and
// StyledStrokeData::SetupPaintDashPathEffect (closed-path gap fitting).
fn closed_border_dash_runs(length: f32, width: f32, round_cap: bool) -> Option<Vec<f32>> {
    let length = length.floor();
    let (on, gap) = if round_cap {
        (width, width)
    } else if width >= 3.0 {
        (2.0 * width, width)
    } else {
        (3.0 * width, 2.0 * width)
    };
    if length <= 2.0 * on {
        return None;
    }
    if !round_cap && length <= 2.0 * (on + gap) {
        let scale = length / (2.0 * (on + gap));
        return Some(vec![on * scale, gap * scale]);
    }
    let count = (length / (on + gap)).floor().max(1.0);
    let lower_gap = (length - count * on) / count;
    let upper_gap = (length - (count + 1.0) * on) / (count + 1.0);
    let fitted = if upper_gap <= 0.0 || (lower_gap - gap).abs() < (upper_gap - gap).abs() {
        lower_gap
    } else {
        upper_gap
    };
    Some(if round_cap {
        // Blink slightly contracts the dot cadence to retain the endpoint dot.
        vec![crate::DOTTED_BORDER_DASH_EPSILON, fitted + width - 0.01]
    } else {
        vec![on, fitted]
    })
}

fn mount_patterned_border_edge_paint<'a>(
    input: OrdinaryViewInput<'a>,
    side: OrdinaryBorderSide,
    edge: ResolvedBorderEdge,
    owned_path_length: f32,
    terminal_guard_length: f32,
    target_on: f32,
    target_off: f32,
    round_cap: bool,
    closed_pattern: bool,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderShape(side)),
        spec: OrdinaryViewObjectSpec::BorderStroke {
            side,
            spec: OrdinaryStrokeSpec {
                name: format!("{} Border {} Stroke", input.name, side.name()),
                thickness: if closed_pattern && !round_cap {
                    // Cover the curved side wedge completely; its clip owns the
                    // visible thickness. Matches Blink's 2 * 1.1 stroke outset.
                    edge.width * 2.2
                } else {
                    edge.width
                },
                cap: if round_cap {
                    OrdinaryStrokeCap::Round
                } else {
                    OrdinaryStrokeCap::Butt
                },
                join: OrdinaryStrokeJoin::Miter,
                transform_affects_stroke: true,
            },
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderStroke(side)),
        spec: OrdinaryViewObjectSpec::BorderColor {
            side,
            spec: OrdinarySolidColorSpec {
                name: format!("{} Border {} Color", input.name, side.name()),
                color: edge.color,
            },
        },
    });
    let runs = if closed_pattern {
        closed_border_dash_runs(owned_path_length, edge.width, round_cap)
    } else {
        border_side_dash_runs(
            owned_path_length,
            target_on,
            target_off,
            terminal_guard_length,
        )
    };
    let Some(runs) = runs else {
        return;
    };
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderStroke(side)),
        spec: OrdinaryViewObjectSpec::BorderDashPath {
            side,
            spec: OrdinaryDashPathSpec {
                name: format!("{} Border {} Dash Path", input.name, side.name()),
                offset: if closed_pattern {
                    0.0
                } else {
                    -target_on / 2.0
                },
                offset_is_percentage: false,
            },
        },
    });
    for (run_index, length) in runs.into_iter().enumerate() {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::BorderDashPath(side)),
            spec: OrdinaryViewObjectSpec::BorderDash {
                side,
                spec: OrdinaryDashSpec {
                    run_index,
                    name: format!(
                        "{} Border {} Dash {} {run_index}",
                        input.name,
                        side.name(),
                        if run_index % 2 == 0 { "on" } else { "off" }
                    ),
                    length,
                    length_is_percentage: false,
                },
            },
        });
    }
}

fn normalized_ordinary_view_border(input: OrdinaryViewInput<'_>) -> ResolvedBorder {
    match input.border {
        ResolvedBorder::Stroke {
            width,
            color,
            pattern,
        } if width.is_finite() && width > 0.0 => ResolvedBorder::Stroke {
            width,
            color,
            pattern,
        },
        ResolvedBorder::Edges(edges) => {
            // Fit visibility without erasing authored edge ownership. A zero
            // initial extent can grow through native layout/animation later;
            // it must retain the same background/border layering and targets.
            // Authored zero/invalid widths are still removed before fitting.
            let edges = fitted_border_edges(input, normalized_border_edges(edges));
            if OrdinaryBorderSide::ALL
                .into_iter()
                .any(|side| edges.edge(side).is_some())
            {
                ResolvedBorder::Edges(edges)
            } else {
                ResolvedBorder::Absent
            }
        }
        ResolvedBorder::Absent | ResolvedBorder::Stroke { .. } => ResolvedBorder::Absent,
    }
}

/// Whether this ordinary view owns a distinct no-paint padding-box clipping
/// geometry. Invalid and zero-width authored borders normalize to absent, so
/// callers never need to reproduce border normalization to choose a clip root.
pub fn ordinary_view_has_padding_box_clip(input: OrdinaryViewInput<'_>) -> bool {
    !matches!(
        normalized_ordinary_view_border(input),
        ResolvedBorder::Absent
    )
}

/// How a uniform border's stroke centerline gets its geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryBorderStrategy {
    /// The centerline rectangle is authored at its physical size. Correct
    /// wherever the view's paint parents flat to the artboard (the publish
    /// path), where no ancestor layout rewrites parametric path sizes.
    AuthoredCenterline,
    /// The centerline rides an absolutely-positioned layout inset by half the
    /// border width, and runtime content-sizing derives the rectangle from
    /// the solved bounds. Required wherever the view's paint parents under a
    /// LayoutComponent (the editor mount path), where content-sizing would
    /// destroy an authored centerline.
    InsetLayout,
}

pub fn mount_ordinary_view<'a>(
    input: OrdinaryViewInput<'a>,
    border_strategy: OrdinaryBorderStrategy,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    if let Some(geometry) = input.vector_geometry {
        mount_vector_view(input, geometry, sink);
        mount_transform_values(input, sink);
        return;
    }
    let border = normalized_ordinary_view_border(input);
    let border_width = match border {
        ResolvedBorder::Absent | ResolvedBorder::Edges(_) => 0.0,
        ResolvedBorder::Stroke { width, .. } => width,
    };
    let border_inset = border_width / 2.0;
    let uniform_border_geometry = matches!(border, ResolvedBorder::Stroke { .. }).then(|| {
        resolve_uniform_border_geometry(input.width, input.height, input.corner_radii, border_width)
            .expect("normalized uniform border geometry is finite and nonnegative")
    });
    let corner_radii = uniform_border_geometry
        .map(|geometry| geometry.rectangle_radii)
        .unwrap_or_else(|| normalize_ordinary_corner_radii(input.corner_radii, border_inset));
    let border_insets = BorderInsets::from_border(border);
    let has_border = !matches!(border, ResolvedBorder::Absent);

    // Rive traverses drawable siblings in reverse record order. The uniform
    // border paints topmost (CSS paints borders above inset shadows), inset
    // shadows precede the primary shape, and outer shadows follow it.
    //
    // The uniform border rides its own absolutely-positioned layout inset by
    // half the border width. Ancestor layouts content-size parametric paths
    // to their solved bounds, which destroys an authored inset centerline;
    // parenting the centerline to a layout that *solves at* the centerline
    // box turns that same mechanism into the geometry authority.
    let border_inset_layout = border_strategy == OrdinaryBorderStrategy::InsetLayout;
    for (shadow_index, shadow) in input.box_shadows.iter().enumerate().rev() {
        if shadow.inset {
            mount_shadow(input, shadow_index, shadow, sink);
        }
    }

    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Artboard(input.artboard_id),
        spec: OrdinaryViewObjectSpec::Shape(OrdinaryShapeSpec {
            name: format!("{} Shape", input.name),
            // Initial translations are applied by the same typed declarations
            // retained as value rules below. Keeping a second calculation here
            // would let mount and hot updates drift.
            translate_x: 0.0,
            translate_y: 0.0,
            rotation: optional_non_default(input.rotation, 0.0),
            scale_x: optional_non_default(input.scale_x, 1.0),
            scale_y: optional_non_default(input.scale_y, 1.0),
        }),
    });
    // The uniform border's stroke rides a dedicated child shape. Mount
    // adoption moves it under the authored layout family's retained
    // centerline layout (absolute, inset borderWidth/2), whose solved bounds
    // derive the rectangle via runtime content-sizing; its authored translate
    // is that layout's local center. Without an adopting layout owner it
    // stays under the primary Shape, matching the flat-graph behavior.
    if let (true, Some(geometry)) = (border_inset_layout, uniform_border_geometry) {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
            spec: OrdinaryViewObjectSpec::BorderUniformShape(OrdinaryShapeSpec {
                name: format!("{} Border Shape", input.name),
                translate_x: geometry.rectangle_width / 2.0,
                translate_y: geometry.rectangle_height / 2.0,
                rotation: None,
                scale_x: None,
                scale_y: None,
            }),
        });
    }
    // Side shapes are local children of the primary Shape, so its retained
    // translation, opacity, rotation, scale, clipping, and runtime parentage
    // remain the single transform authority for the complete CSS border box.
    if let ResolvedBorder::Edges(edges) = border {
        for side in OrdinaryBorderSide::ALL {
            if let Some(edge) = edges.edge(side) {
                mount_border_edge(input, edges, side, edge, sink);
            }
        }
    }
    let has_uniform_stroke = matches!(border, ResolvedBorder::Stroke { .. });
    let primary_number_deltas = match border {
        ResolvedBorder::Stroke { width, .. } => physical_number_deltas(
            width,
            width,
            BorderInsets {
                top: width / 2.0,
                right: width / 2.0,
                bottom: width / 2.0,
                left: width / 2.0,
            },
        ),
        ResolvedBorder::Absent | ResolvedBorder::Edges(_) => {
            OrdinaryViewAnimationNumberDeltas::default()
        }
    };
    if has_border {
        // A uniform Rive stroke rides an inset centerline. Explicit edge
        // borders keep an unpainted border-box rectangle as the same semantic
        // target, so animation identity does not depend on paint strategy.
        let (width, height, radii) = if has_uniform_stroke {
            let geometry = uniform_border_geometry
                .expect("uniform stroke retains its exact physical geometry");
            (
                geometry.rectangle_width,
                geometry.rectangle_height,
                geometry.rectangle_radii,
            )
        } else {
            (
                input.width.max(0.0),
                input.height.max(0.0),
                normalize_ordinary_corner_radii(input.corner_radii, 0.0),
            )
        };
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(if has_uniform_stroke && border_inset_layout {
                OrdinaryViewObject::BorderUniformShape
            } else {
                OrdinaryViewObject::Shape
            }),
            spec: OrdinaryViewObjectSpec::Rectangle(OrdinaryRectangleSpec {
                name: format!("{} Rectangle", input.name),
                width,
                height,
                corner_radii: radii,
            }),
        });
    }
    let has_content_shape = has_border;
    let content_parent = if has_content_shape {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
            spec: OrdinaryViewObjectSpec::ContentShape(OrdinaryShapeSpec {
                name: format!("{} Content Shape", input.name),
                translate_x: 0.0,
                translate_y: 0.0,
                rotation: None,
                scale_x: None,
                scale_y: None,
            }),
        });
        OrdinaryViewObject::ContentShape
    } else {
        OrdinaryViewObject::Shape
    };
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(content_parent),
        spec: if has_content_shape {
            // CSS `background-clip` defaults to `border-box`: a background
            // remains visible through dashed/dotted gaps and underneath
            // translucent border paint. It therefore needs the full outer
            // box and authored radii, independent of the inset stroke path.
            OrdinaryViewObjectSpec::BackgroundRectangle(OrdinaryRectangleSpec {
                name: format!("{} Background Rectangle", input.name),
                width: input.width.max(0.0),
                height: input.height.max(0.0),
                corner_radii: normalize_ordinary_corner_radii(input.corner_radii, 0.0),
            })
        } else {
            OrdinaryViewObjectSpec::Rectangle(OrdinaryRectangleSpec {
                name: format!("{} Rectangle", input.name),
                width: (input.width - border_width).max(0.0),
                height: (input.height - border_width).max(0.0),
                corner_radii,
            })
        },
    });
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(content_parent),
        spec: OrdinaryViewObjectSpec::Fill(OrdinaryFillSpec {
            name: format!("{} Fill", input.name),
            rule: OrdinaryFillRule::NonZero,
        }),
    });
    mount_fill_paint(input, sink);

    if has_border {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
            spec: OrdinaryViewObjectSpec::ClipShape(OrdinaryShapeSpec {
                name: format!("{} Clip Shape", input.name),
                translate_x: (border_insets.left - border_insets.right) / 2.0,
                translate_y: (border_insets.top - border_insets.bottom) / 2.0,
                rotation: None,
                scale_x: None,
                scale_y: None,
            }),
        });
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::ClipShape),
            spec: OrdinaryViewObjectSpec::ClipRectangle(OrdinaryRectangleSpec {
                name: format!("{} Clip Rectangle", input.name),
                width: uniform_border_geometry
                    .map(|geometry| geometry.clip_width)
                    .unwrap_or_else(|| (input.width - border_insets.width()).max(0.0)),
                height: uniform_border_geometry
                    .map(|geometry| geometry.clip_height)
                    .unwrap_or_else(|| (input.height - border_insets.height()).max(0.0)),
                corner_radii: uniform_border_geometry
                    .map(|geometry| geometry.clip_radii)
                    .unwrap_or_else(|| padding_box_corner_radii(input.corner_radii, border_insets)),
            }),
        });
    }

    sink.animation_target(OrdinaryViewAnimationTargetDeclaration {
        node_id: input.node_id,
        role: crate::animation_lowering::SceneAnimationTargetRole::Rectangle,
        primary: OrdinaryViewPhysicalAnimationTarget {
            object: OrdinaryViewObject::Rectangle,
            number_deltas: primary_number_deltas,
        },
        companions: has_border
            .then(|| {
                vec![
                    OrdinaryViewPhysicalAnimationTarget {
                        object: OrdinaryViewObject::BackgroundRectangle,
                        number_deltas: OrdinaryViewAnimationNumberDeltas::default(),
                    },
                    OrdinaryViewPhysicalAnimationTarget {
                        object: OrdinaryViewObject::ClipRectangle,
                        number_deltas: physical_number_deltas(
                            border_insets.width(),
                            border_insets.height(),
                            border_insets,
                        ),
                    },
                ]
            })
            .unwrap_or_default(),
    });

    if let ResolvedBorder::Stroke {
        width,
        color,
        pattern,
    } = border
    {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(if border_inset_layout {
                OrdinaryViewObject::BorderUniformShape
            } else {
                OrdinaryViewObject::Shape
            }),
            spec: OrdinaryViewObjectSpec::Stroke(OrdinaryStrokeSpec {
                name: format!("{} Stroke", input.name),
                thickness: width,
                cap: match pattern {
                    ResolvedBorderPattern::Dash {
                        round_cap: true, ..
                    } => OrdinaryStrokeCap::Round,
                    ResolvedBorderPattern::Solid
                    | ResolvedBorderPattern::Dash {
                        round_cap: false, ..
                    } => OrdinaryStrokeCap::Butt,
                },
                join: if matches!(
                    pattern,
                    ResolvedBorderPattern::Dash {
                        round_cap: true,
                        ..
                    }
                ) {
                    OrdinaryStrokeJoin::Round
                } else {
                    OrdinaryStrokeJoin::Miter
                },
                transform_affects_stroke: true,
            }),
        });
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::Stroke),
            spec: OrdinaryViewObjectSpec::StrokeColor(OrdinarySolidColorSpec {
                name: format!("{} Stroke Color", input.name),
                color,
            }),
        });

        if let ResolvedBorderPattern::Dash {
            target_on,
            target_off,
            round_cap,
        } = pattern
        {
            let target_on = if target_on.is_finite() && target_on > 0.0 {
                target_on
            } else {
                6.0
            };
            let target_off = if target_off.is_finite() && target_off > 0.0 {
                target_off
            } else {
                4.0
            };
            sink.object(OrdinaryViewObjectDeclaration {
                node_id: input.node_id,
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Stroke),
                spec: OrdinaryViewObjectSpec::DashPath(OrdinaryDashPathSpec {
                    name: format!("{} Stroke Dash Path", input.name),
                    offset: if round_cap { -target_on / 2.0 } else { 0.0 },
                    offset_is_percentage: false,
                }),
            });

            let inset_radii = corner_radii
                .map(|radii| {
                    [
                        radii.top_left,
                        radii.top_right,
                        radii.bottom_right,
                        radii.bottom_left,
                    ]
                })
                .unwrap_or([0.0; 4]);
            let (runs, fitted) = match crate::fitted_border_dash_runs(
                target_on,
                target_off,
                (input.width - width).max(0.0),
                (input.height - width).max(0.0),
                inset_radii,
                width / 2.0,
            ) {
                Some(runs) => (runs, true),
                None => (vec![target_on, target_off], false),
            };
            let perimeter = runs.iter().map(|run| f64::from(*run)).sum::<f64>();
            let mut emitted = 0.0f64;
            for (run_index, run) in runs.iter().enumerate() {
                let length = if !fitted {
                    f64::from(*run)
                } else if run_index == runs.len() - 1 {
                    (1.0 - emitted).max(0.0)
                } else if perimeter > 0.0 {
                    (f64::from(*run) / perimeter).max(0.0)
                } else {
                    0.0
                };
                emitted += length;
                sink.object(OrdinaryViewObjectDeclaration {
                    node_id: input.node_id,
                    parent: OrdinaryViewParent::Object(OrdinaryViewObject::DashPath),
                    spec: OrdinaryViewObjectSpec::Dash(OrdinaryDashSpec {
                        run_index,
                        name: format!(
                            "{} Stroke Dash {} {}",
                            input.name,
                            if run_index % 2 == 0 { "on" } else { "off" },
                            run_index
                        ),
                        length: length as f32,
                        length_is_percentage: fitted,
                    }),
                });
            }
        }
    }

    for (shadow_index, shadow) in input.box_shadows.iter().enumerate() {
        if !shadow.inset {
            mount_shadow(input, shadow_index, shadow, sink);
        }
    }

    mount_transform_values(input, sink);
}

fn mount_transform_values<'a>(input: OrdinaryViewInput<'a>, sink: &mut impl OrdinaryViewSink<'a>) {
    let x_rule = OrdinaryViewValueRule::ShapeTranslateX {
        binding: input.x_binding,
        center_offset: input.width / 2.0,
    };
    sink.value(OrdinaryViewValueDeclaration {
        node_id: input.node_id,
        rule: x_rule,
        initial_value: x_rule.initial(input.x),
    });
    let y_rule = OrdinaryViewValueRule::ShapeTranslateY {
        binding: input.y_binding,
        center_offset: input.height / 2.0,
    };
    sink.value(OrdinaryViewValueDeclaration {
        node_id: input.node_id,
        rule: y_rule,
        initial_value: y_rule.initial(input.y),
    });
    let opacity_rule = OrdinaryViewValueRule::ShapeWorldOpacity {
        default_value: DEFAULT_OPACITY,
    };
    sink.value(OrdinaryViewValueDeclaration {
        node_id: input.node_id,
        rule: opacity_rule,
        initial_value: match opacity_rule.evaluate(input.opacity) {
            OrdinaryViewValueEvaluation::Write(value) => value,
            OrdinaryViewValueEvaluation::Structural => {
                unreachable!("opacity evaluation never changes dependency shape")
            }
        },
    });
}

fn mount_vector_view<'a>(input: OrdinaryViewInput<'a>, geometry: &crate::vector_geometry::VectorGeometry, sink: &mut impl OrdinaryViewSink<'a>) {
    let shape = OrdinaryViewObject::Shape;
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id, parent: OrdinaryViewParent::Artboard(input.artboard_id),
        spec: OrdinaryViewObjectSpec::Shape(OrdinaryShapeSpec {
            name: format!("{} Shape", input.name), translate_x: 0.0, translate_y: 0.0,
            rotation: optional_non_default(input.rotation, 0.0),
            scale_x: optional_non_default(input.scale_x, 1.0), scale_y: optional_non_default(input.scale_y, 1.0),
        }),
    });
    mount_vector_clips(input,geometry,sink);
    let sx = input.width / geometry.width;
    let sy = input.height / geometry.height;
    for (index, contour) in geometry.contours.iter().enumerate() {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id, parent: OrdinaryViewParent::Object(shape),
            spec: OrdinaryViewObjectSpec::VectorPath { index, spec: OrdinaryPointsPathSpec {
                name: format!("{} Path {}", input.name, index), is_closed: contour.closed,
            }},
        });
        for (vertex_index, vertex) in contour.vertices.iter().enumerate() {
            let handle = |angle: f32, distance: f32| {
                let x = angle.portable_cos() * distance * sx;
                let y = angle.portable_sin() * distance * sy;
                (y.portable_atan2(x), x.portable_hypot(y))
            };
            let (in_rotation, in_distance) = handle(vertex.in_rotation, vertex.in_distance);
            let (out_rotation, out_distance) = handle(vertex.out_rotation, vertex.out_distance);
            sink.object(OrdinaryViewObjectDeclaration {
                node_id: input.node_id, parent: OrdinaryViewParent::Object(OrdinaryViewObject::VectorPath(index)),
                spec: OrdinaryViewObjectSpec::VectorVertex { contour: index, spec: OrdinaryCubicDetachedVertexSpec {
                    vertex_index, name: format!("Vertex {vertex_index}"),
                    x: vertex.x * sx - input.width / 2.0, y: vertex.y * sy - input.height / 2.0,
                    in_rotation, in_distance, out_rotation, out_distance,
                }},
            });
        }
    }
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id, parent: OrdinaryViewParent::Object(shape),
        spec: OrdinaryViewObjectSpec::Fill(OrdinaryFillSpec { name: format!("{} Fill", input.name), rule: if geometry.even_odd { OrdinaryFillRule::EvenOdd } else { OrdinaryFillRule::NonZero } }),
    });
    if let Some(gradient) = &geometry.fill_gradient { mount_vector_gradient(input,geometry,gradient,false,sink); }
    else { mount_fill_paint(input, sink); }
    if let ResolvedBorder::Stroke { width, color, .. } = input.border {
        let stroke_parent=if let Some(contours)=&geometry.stroke_contours {mount_vector_stroke_paths(input,geometry,contours,sink);OrdinaryViewObject::VectorStrokeShape}else{shape};
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id, parent: OrdinaryViewParent::Object(stroke_parent),
            spec: OrdinaryViewObjectSpec::Stroke(OrdinaryStrokeSpec {
                name: format!("{} Stroke", input.name), thickness: width, transform_affects_stroke: true,
                cap: match geometry.stroke_cap { 1 => OrdinaryStrokeCap::Round, 2 => OrdinaryStrokeCap::Square, _ => OrdinaryStrokeCap::Butt },
                join: match geometry.stroke_join { 1 => OrdinaryStrokeJoin::Round, 2 => OrdinaryStrokeJoin::Bevel, _ => OrdinaryStrokeJoin::Miter },
            }),
        });
        if let Some(gradient) = &geometry.stroke_gradient { mount_vector_gradient(input,geometry,gradient,true,sink); }
        else { sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id, parent: OrdinaryViewParent::Object(OrdinaryViewObject::Stroke),
            spec: OrdinaryViewObjectSpec::StrokeColor(OrdinarySolidColorSpec { name: format!("{} Stroke Color", input.name), color }),
        }); }
    }
}

fn mount_fill_paint<'a>(input: OrdinaryViewInput<'a>, sink: &mut impl OrdinaryViewSink<'a>) {
    match input
        .background_gradient
        .filter(|gradient| gradient.stops.len() >= 2)
    {
        Some(gradient) => {
            // Layout cannot drive gradient endpoints at runtime, so the line
            // spans the resolved box estimate when the lowering produced one,
            // falling back to the view's static box. Endpoints shift by half
            // the box because the rectangle path is centered on the shape
            // origin while CSS measures from the box's top-left corner.
            let (box_width, box_height) = if gradient.box_width > 0.0 && gradient.box_height > 0.0 {
                (gradient.box_width, gradient.box_height)
            } else {
                (input.width, input.height)
            };
            // A radial gradient is a circle here, with the ending shape's
            // radius across: a box that paints itself on its layout box
            // replaces these ends with a `BoxGradient`, which also draws an
            // ellipse.
            let (start_x, start_y, end_x, end_y) = match &gradient.radial {
                Some(radial) => {
                    let (center_x, center_y, radius_x, _) =
                        crate::css_radial_gradient_geometry(radial, box_width, box_height);
                    (center_x, center_y, center_x + radius_x, center_y)
                }
                None => {
                    crate::css_linear_gradient_endpoints(gradient.angle_deg, box_width, box_height)
                }
            };
            let spec = OrdinaryLinearGradientSpec {
                name: format!("{} Gradient", input.name),
                start_x: start_x - box_width / 2.0,
                start_y: start_y - box_height / 2.0,
                end_x: end_x - box_width / 2.0,
                end_y: end_y - box_height / 2.0,
                opacity: DEFAULT_OPACITY,
            };
            sink.object(OrdinaryViewObjectDeclaration {
                node_id: input.node_id,
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Fill),
                spec: if gradient.radial.is_some() {
                    OrdinaryViewObjectSpec::RadialGradient(spec)
                } else {
                    OrdinaryViewObjectSpec::LinearGradient(spec)
                },
            });
            sink.animation_target(OrdinaryViewAnimationTargetDeclaration {
                node_id: input.node_id,
                role: crate::animation_lowering::SceneAnimationTargetRole::Gradient,
                primary: OrdinaryViewPhysicalAnimationTarget {
                    object: OrdinaryViewObject::LinearGradient,
                    number_deltas: OrdinaryViewAnimationNumberDeltas::default(),
                },
                companions: Vec::new(),
            });
            for (stop_index, stop) in gradient.stops.iter().enumerate() {
                sink.animation_target(OrdinaryViewAnimationTargetDeclaration {
                    node_id: input.node_id,
                    role: crate::animation_lowering::SceneAnimationTargetRole::GradientStop(
                        stop_index,
                    ),
                    primary: OrdinaryViewPhysicalAnimationTarget {
                        object: OrdinaryViewObject::GradientStop(stop_index),
                        number_deltas: OrdinaryViewAnimationNumberDeltas::default(),
                    },
                    companions: Vec::new(),
                });
                sink.object(OrdinaryViewObjectDeclaration {
                    node_id: input.node_id,
                    parent: OrdinaryViewParent::Object(OrdinaryViewObject::LinearGradient),
                    spec: OrdinaryViewObjectSpec::GradientStop(OrdinaryGradientStopSpec {
                        stop_index,
                        name: format!("{} Gradient Stop {stop_index}", input.name),
                        color: stop.color,
                        position: stop.position.clamp(0.0, 1.0),
                    }),
                });
            }
        }
        None => {
            sink.object(OrdinaryViewObjectDeclaration {
                node_id: input.node_id,
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::Fill),
                spec: OrdinaryViewObjectSpec::SolidColor(OrdinarySolidColorSpec {
                    name: format!("{} Color", input.name),
                    color: resolve_ordinary_view_fill_color(input.fill_color),
                }),
            });
        }
    }
}

fn mount_vector_gradient<'a>(
    input: OrdinaryViewInput<'a>,
    geometry: &crate::vector_geometry::VectorGeometry,
    gradient: &crate::vector_geometry::VectorGradient,
    stroke: bool,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    let sx = input.width / geometry.width;
    let sy = input.height / geometry.height;
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(if stroke {
            OrdinaryViewObject::Stroke
        } else {
            OrdinaryViewObject::Fill
        }),
        spec: OrdinaryViewObjectSpec::VectorGradient {
            stroke,
            radial: gradient.radial,
            spec: OrdinaryLinearGradientSpec {
                name: format!("{} Vector Gradient", input.name),
                start_x: gradient.start_x * sx - input.width / 2.0,
                start_y: gradient.start_y * sy - input.height / 2.0,
                end_x: gradient.end_x * sx - input.width / 2.0,
                end_y: gradient.end_y * sy - input.height / 2.0,
                opacity: 1.0,
            },
        },
    });
    for (stop_index, stop) in gradient.stops.iter().enumerate() {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::VectorGradient(stroke)),
            spec: OrdinaryViewObjectSpec::VectorGradientStop {
                stroke,
                spec: OrdinaryGradientStopSpec {
                    stop_index,
                    name: format!("{} Vector Stop {stop_index}", input.name),
                    color: stop.color,
                    position: stop.position,
                },
            },
        });
    }
}

fn mount_vector_clips<'a>(
    input: OrdinaryViewInput<'a>,
    geometry: &crate::vector_geometry::VectorGeometry,
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    let sx = input.width / geometry.width;
    let sy = input.height / geometry.height;
    for (index, clip) in geometry.clips.iter().enumerate() {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
            spec: OrdinaryViewObjectSpec::VectorClipShape {
                index,
                spec: OrdinaryShapeSpec {
                    name: format!("{} Clip {index} Source", input.name),
                    translate_x: 0.0,
                    translate_y: 0.0,
                    rotation: None,
                    scale_x: None,
                    scale_y: None,
                },
            },
        });
        for (contour_index, contour) in clip.contours.iter().enumerate() {
            sink.object(OrdinaryViewObjectDeclaration {
                node_id: input.node_id,
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::VectorClipShape(index)),
                spec: OrdinaryViewObjectSpec::VectorClipPath {
                    clip: index,
                    index: contour_index,
                    spec: OrdinaryPointsPathSpec {
                        name: format!("Clip {index} Path {contour_index}"),
                        is_closed: contour.closed,
                    },
                },
            });
            for (vertex_index, v) in contour.vertices.iter().enumerate() {
                let handle = |angle: f32, distance: f32| {
                    let x = angle.portable_cos() * distance * sx;
                    let y = angle.portable_sin() * distance * sy;
                    (y.portable_atan2(x), x.portable_hypot(y))
                };
                let (in_rotation, in_distance) = handle(v.in_rotation, v.in_distance);
                let (out_rotation, out_distance) = handle(v.out_rotation, v.out_distance);
                sink.object(OrdinaryViewObjectDeclaration {
                    node_id: input.node_id,
                    parent: OrdinaryViewParent::Object(OrdinaryViewObject::VectorClipPath(
                        index,
                        contour_index,
                    )),
                    spec: OrdinaryViewObjectSpec::VectorClipVertex {
                        clip: index,
                        contour: contour_index,
                        spec: OrdinaryCubicDetachedVertexSpec {
                            vertex_index,
                            name: format!("Clip Vertex {vertex_index}"),
                            x: v.x * sx - input.width / 2.0,
                            y: v.y * sy - input.height / 2.0,
                            in_rotation,
                            in_distance,
                            out_rotation,
                            out_distance,
                        },
                    },
                });
            }
        }
        sink.clipping_shape(OrdinaryViewClippingDeclaration {
            node_id: input.node_id,
            object: OrdinaryViewObject::VectorClippingShape(index),
            parent: OrdinaryViewObject::Shape,
            source: OrdinaryViewObject::VectorClipShape(index),
            name: format!("{} Clip {index}", input.name),
            fill_rule: if clip.even_odd {
                OrdinaryFillRule::EvenOdd
            } else {
                OrdinaryFillRule::NonZero
            },
            is_visible: true,
        });
    }
}

fn mount_vector_stroke_paths<'a>(
    input: OrdinaryViewInput<'a>,
    geometry: &crate::vector_geometry::VectorGeometry,
    contours: &[crate::vector_geometry::VectorContour],
    sink: &mut impl OrdinaryViewSink<'a>,
) {
    let sx = input.width / geometry.width;
    let sy = input.height / geometry.height;
    sink.object(OrdinaryViewObjectDeclaration {
        node_id: input.node_id,
        parent: OrdinaryViewParent::Object(OrdinaryViewObject::Shape),
        spec: OrdinaryViewObjectSpec::VectorStrokeShape(OrdinaryShapeSpec {
            name: format!("{} Dashed Stroke", input.name),
            translate_x: 0.0,
            translate_y: 0.0,
            rotation: None,
            scale_x: None,
            scale_y: None,
        }),
    });
    for (index, contour) in contours.iter().enumerate() {
        sink.object(OrdinaryViewObjectDeclaration {
            node_id: input.node_id,
            parent: OrdinaryViewParent::Object(OrdinaryViewObject::VectorStrokeShape),
            spec: OrdinaryViewObjectSpec::VectorStrokePath {
                index,
                spec: OrdinaryPointsPathSpec {
                    name: format!("{} Dash {index}", input.name),
                    is_closed: contour.closed,
                },
            },
        });
        for (vertex_index, v) in contour.vertices.iter().enumerate() {
            let handle = |angle: f32, distance: f32| {
                let x = angle.portable_cos() * distance * sx;
                let y = angle.portable_sin() * distance * sy;
                (y.portable_atan2(x), x.portable_hypot(y))
            };
            let (in_rotation, in_distance) = handle(v.in_rotation, v.in_distance);
            let (out_rotation, out_distance) = handle(v.out_rotation, v.out_distance);
            sink.object(OrdinaryViewObjectDeclaration {
                node_id: input.node_id,
                parent: OrdinaryViewParent::Object(OrdinaryViewObject::VectorStrokePath(index)),
                spec: OrdinaryViewObjectSpec::VectorStrokeVertex {
                    contour: index,
                    spec: OrdinaryCubicDetachedVertexSpec {
                        vertex_index,
                        name: format!("Dash Vertex {vertex_index}"),
                        x: v.x * sx - input.width / 2.0,
                        y: v.y * sy - input.height / 2.0,
                        in_rotation,
                        in_distance,
                        out_rotation,
                        out_distance,
                    },
                },
            });
        }
    }
}
