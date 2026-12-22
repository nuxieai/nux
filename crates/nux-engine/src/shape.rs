//! Flat typed pools for vector shapes, parametric paths, and shape paints
//! (`ShapeTable`).
//!
//! Single source of truth: no `Box<dyn CoreObject>`, no `Rc<RefCell<Vertex>>`,
//! and no shadow `ShapeCells`/`PaintCells` mirrors. Rebuilds visit only
//! `dirty_shapes` and `dirty_paints` in O(dirty).

use nux_kernels::css_layout::keys as css_keys;
use nux_kernels::math::{
    aabb::Aabb, circle_constant::CIRCLE_CONSTANT, contour_measure::ContourMeasureIter,
    mat2d::Mat2D, raw_path::RawPath, vec2d::Vec2D,
};
use nux_render_api::{
    BlendMode, ColorInt, Factory, FillRule, PaintVertex, RenderPaint, RenderPaintStyle, RenderPath,
    RenderShader, StrokeCap, StrokeJoin,
};

use crate::id::{BoxId, NodeIdx, PaintId, PathId, ShapeId, TextStyleId, VertexId};
use crate::nxcb::BorrowedValue;
use crate::rig::RigTable;
use crate::transform::TransformTable;
use crate::tree::{NodeKind, TreeTable};

/// Schema type keys for vector geometry, paints, gradients, and path effects.
pub const TYPE_SHAPE: u16 = 3;
pub const TYPE_ELLIPSE: u16 = 4;
pub const TYPE_STRAIGHT_VERTEX: u16 = 5;
pub const TYPE_CUBIC_DETACHED_VERTEX: u16 = 6;
pub const TYPE_RECTANGLE: u16 = 7;
pub const TYPE_TRIANGLE: u16 = 8;
pub const TYPE_POINTS_PATH: u16 = 16;
pub const TYPE_RADIAL_GRADIENT: u16 = 17;
pub const TYPE_SOLID_COLOR: u16 = 18;
pub const TYPE_GRADIENT_STOP: u16 = 19;
pub const TYPE_FILL: u16 = 20;
pub const TYPE_LINEAR_GRADIENT: u16 = 22;
pub const TYPE_STROKE: u16 = 24;
pub const TYPE_CUBIC_ASYMMETRIC_VERTEX: u16 = 34;
pub const TYPE_CUBIC_MIRRORED_VERTEX: u16 = 35;
pub const TYPE_TRIM_PATH: u16 = 47;
pub const TYPE_POLYGON: u16 = 51;
pub const TYPE_STAR: u16 = 52;
pub const TYPE_DASH_PATH: u16 = 506;
pub const TYPE_DASH: u16 = 507;
pub const TYPE_FEATHER: u16 = 533;

/// Gradient, stop, trim, dash, and feather property keys.
pub const PROP_GRADIENT_START_Y: u16 = 33;
pub const PROP_GRADIENT_END_X: u16 = 34;
pub const PROP_GRADIENT_END_Y: u16 = 35;
pub const PROP_GRADIENT_STOP_COLOR: u16 = 38;
pub const PROP_GRADIENT_STOP_POSITION: u16 = 39;
pub const PROP_GRADIENT_START_X: u16 = 42;
pub const PROP_GRADIENT_OPACITY: u16 = 46;
pub const PROP_TRIM_START: u16 = 114;
pub const PROP_TRIM_END: u16 = 115;
pub const PROP_TRIM_OFFSET: u16 = 116;
pub const PROP_TRIM_MODE: u16 = 117;
pub const PROP_DASH_PATH_OFFSET: u16 = 690;
pub const PROP_DASH_PATH_OFFSET_PCT: u16 = 691;
pub const PROP_DASH_LENGTH: u16 = 692;
pub const PROP_DASH_LENGTH_PCT: u16 = 693;
pub const PROP_FEATHER_SPACE: u16 = 748;
pub const PROP_FEATHER_STRENGTH: u16 = 749;
pub const PROP_FEATHER_OFFSET_X: u16 = 750;
pub const PROP_FEATHER_OFFSET_Y: u16 = 751;
pub const PROP_FEATHER_INNER: u16 = 752;
pub const PROP_FEATHER_ENABLED: u16 = 755;

/// Property keys for `PointsPath` and `PathVertex` subclasses.
pub const PROP_VERTEX_X: u16 = 24;
pub const PROP_VERTEX_Y: u16 = 25;
pub const PROP_STRAIGHT_RADIUS: u16 = 26;
pub const PROP_PATH_IS_CLOSED: u16 = 32;
pub const PROP_CUBIC_ASYM_ROTATION: u16 = 79;
pub const PROP_CUBIC_ASYM_IN_DIST: u16 = 80;
pub const PROP_CUBIC_ASYM_OUT_DIST: u16 = 81;
pub const PROP_CUBIC_MIRROR_ROTATION: u16 = 82;
pub const PROP_CUBIC_MIRROR_DIST: u16 = 83;
pub const PROP_CUBIC_DETACHED_IN_ROT: u16 = 84;
pub const PROP_CUBIC_DETACHED_IN_DIST: u16 = 85;
pub const PROP_CUBIC_DETACHED_OUT_ROT: u16 = 86;
pub const PROP_CUBIC_DETACHED_OUT_DIST: u16 = 87;

/// Schema property keys for parametric paths and shape paints.
pub const PROP_PATH_WIDTH: u16 = 20;
pub const PROP_PATH_HEIGHT: u16 = 21;
pub const PROP_PATH_ORIGIN_X: u16 = 123;
pub const PROP_PATH_ORIGIN_Y: u16 = 124;
pub const PROP_RECT_CORNER_TL: u16 = 31;
pub const PROP_RECT_CORNER_TR: u16 = 161;
pub const PROP_RECT_CORNER_BL: u16 = 162;
pub const PROP_RECT_CORNER_BR: u16 = 163;
pub const PROP_RECT_LINK_CORNER: u16 = 164;
pub const PROP_SOLID_COLOR_VALUE: u16 = 37;
pub const PROP_FILL_RULE: u16 = 40;
pub const PROP_PAINT_IS_VISIBLE: u16 = 41;
pub const PROP_STROKE_THICKNESS: u16 = 47;
pub const PROP_STROKE_CAP: u16 = 48;
pub const PROP_STROKE_JOIN: u16 = 49;
pub const PROP_STROKE_TRANSFORM_AFFECTS: u16 = 50;
pub const PROP_PAINT_BLEND_MODE: u16 = 747;
pub const PROP_POLYGON_POINTS: u16 = 125;
pub const PROP_POLYGON_CORNER_RADIUS: u16 = 126;
pub const PROP_STAR_INNER_RADIUS: u16 = 127;

/// Default solid color matching upstream `SolidColorBase::default()`.
pub const DEFAULT_SOLID_COLOR: u32 = 0xFF74_7474;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathKind {
    Rectangle {
        width: f32,
        height: f32,
        origin_x: f32,
        origin_y: f32,
        link_corner_radius: bool,
        corner_tl: f32,
        corner_tr: f32,
        corner_bl: f32,
        corner_br: f32,
    },
    Ellipse {
        width: f32,
        height: f32,
        origin_x: f32,
        origin_y: f32,
    },
    Triangle {
        width: f32,
        height: f32,
        origin_x: f32,
        origin_y: f32,
    },
    Polygon {
        width: f32,
        height: f32,
        origin_x: f32,
        origin_y: f32,
        points: u32,
        corner_radius: f32,
    },
    Star {
        width: f32,
        height: f32,
        origin_x: f32,
        origin_y: f32,
        points: u32,
        corner_radius: f32,
        inner_radius: f32,
    },
    Points {
        is_closed: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VertexKind {
    Straight {
        radius: f32,
    },
    CubicMirrored {
        rotation: f32,
        distance: f32,
    },
    CubicAsymmetric {
        rotation: f32,
        in_distance: f32,
        out_distance: f32,
    },
    CubicDetached {
        in_rotation: f32,
        in_distance: f32,
        out_rotation: f32,
        out_distance: f32,
    },
}

impl VertexKind {
    pub fn from_type_key(type_key: u16) -> Option<Self> {
        match type_key {
            TYPE_STRAIGHT_VERTEX => Some(Self::Straight { radius: 0.0 }),
            TYPE_CUBIC_MIRRORED_VERTEX => Some(Self::CubicMirrored {
                rotation: 0.0,
                distance: 0.0,
            }),
            TYPE_CUBIC_ASYMMETRIC_VERTEX => Some(Self::CubicAsymmetric {
                rotation: 0.0,
                in_distance: 0.0,
                out_distance: 0.0,
            }),
            TYPE_CUBIC_DETACHED_VERTEX => Some(Self::CubicDetached {
                in_rotation: 0.0,
                in_distance: 0.0,
                out_rotation: 0.0,
                out_distance: 0.0,
            }),
            _ => None,
        }
    }
}

pub struct VertexEntry {
    pub alive: bool,
    pub owner_path: PathId,
    pub node: NodeIdx,
    pub x: f32,
    pub y: f32,
    pub kind: VertexKind,
}

impl PathKind {
    pub fn from_type_key(type_key: u16) -> Option<Self> {
        match type_key {
            TYPE_RECTANGLE => Some(Self::Rectangle {
                width: 0.0,
                height: 0.0,
                origin_x: 0.5,
                origin_y: 0.5,
                link_corner_radius: true,
                corner_tl: 0.0,
                corner_tr: 0.0,
                corner_bl: 0.0,
                corner_br: 0.0,
            }),
            TYPE_ELLIPSE => Some(Self::Ellipse {
                width: 0.0,
                height: 0.0,
                origin_x: 0.5,
                origin_y: 0.5,
            }),
            TYPE_TRIANGLE => Some(Self::Triangle {
                width: 0.0,
                height: 0.0,
                origin_x: 0.5,
                origin_y: 0.5,
            }),
            TYPE_POLYGON => Some(Self::Polygon {
                width: 0.0,
                height: 0.0,
                origin_x: 0.5,
                origin_y: 0.5,
                points: 5,
                corner_radius: 0.0,
            }),
            TYPE_STAR => Some(Self::Star {
                width: 0.0,
                height: 0.0,
                origin_x: 0.5,
                origin_y: 0.5,
                points: 5,
                corner_radius: 0.0,
                inner_radius: 0.5,
            }),
            TYPE_POINTS_PATH => Some(Self::Points { is_closed: false }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaintKind {
    Fill {
        fill_rule: FillRule,
    },
    Stroke {
        thickness: f32,
        cap: StrokeCap,
        join: StrokeJoin,
        transform_affects_stroke: bool,
    },
}

pub struct ShapeEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub paths: Vec<PathId>,
    pub paints: Vec<PaintId>,
    pub composed: RawPath,
    pub render_path: Option<Box<dyn RenderPath>>,
    pub bounds: Aabb,
    queued: bool,
}

pub struct PathEntry {
    pub alive: bool,
    pub owner_shape: ShapeId,
    pub node: NodeIdx,
    pub kind: PathKind,
    pub vertices: Vec<VertexId>,
}

/// Which scene entity owns a [`PaintEntry`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintOwner {
    Shape(ShapeId),
    TextStyle(TextStyleId),
    Box(BoxId),
    Detached,
}

#[derive(Clone, Debug)]
pub struct GradientSpec {
    pub is_radial: bool,
    pub start_x: f32,
    pub start_y: f32,
    pub end_x: f32,
    pub end_y: f32,
    pub opacity: f32,
    /// `(stop_node, position, color)` entries.
    pub stops: Vec<(NodeIdx, f32, ColorInt)>,
    /// Optional CSS `BoxGradient` property slab (`css_keys::BOX_GRADIENT`).
    pub box_gradient_values: Option<Vec<f32>>,
    /// Shader transform for elliptical CSS radial gradients.
    pub shader_transform: Option<Mat2D>,
}

impl Default for GradientSpec {
    fn default() -> Self {
        Self {
            is_radial: false,
            start_x: 0.0,
            start_y: 0.0,
            end_x: 100.0,
            end_y: 0.0,
            opacity: 1.0,
            stops: Vec::new(),
            box_gradient_values: None,
            shader_transform: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FeatherSpec {
    pub strength: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub inner: bool,
    pub enabled: bool,
}

impl Default for FeatherSpec {
    fn default() -> Self {
        Self {
            strength: 12.0,
            offset_x: 0.0,
            offset_y: 0.0,
            inner: false,
            enabled: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TrimSpec {
    pub start: f32,
    pub end: f32,
    pub offset: f32,
    /// 1 = Sequential, 2 = Synchronized.
    pub mode: u32,
}

impl Default for TrimSpec {
    fn default() -> Self {
        Self {
            start: 0.0,
            end: 1.0,
            offset: 0.0,
            mode: 1,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DashSpec {
    pub offset: f32,
    pub offset_is_percentage: bool,
    /// `(dash_node, length, is_percentage)` alternating dash / gap lengths.
    pub dashes: Vec<(NodeIdx, f32, bool)>,
}

pub struct PaintEntry {
    pub alive: bool,
    pub owner: PaintOwner,
    pub owner_node: NodeIdx,
    pub node: NodeIdx,
    pub kind: PaintKind,
    pub visible: bool,
    pub color: ColorInt,
    pub blend_mode: BlendMode,
    pub gradient: Option<GradientSpec>,
    pub feather: Option<FeatherSpec>,
    pub trim: Option<TrimSpec>,
    pub dash: Option<DashSpec>,
    pub has_box_border: bool,
    pub box_border_sides: u32,
    pub box_border_style: u32,
    pub shadow_spread: f32,
    pub render_paint: Option<Box<dyn RenderPaint>>,
    pub render_shader: Option<Box<dyn RenderShader>>,
    pub effect_render_path: Option<Box<dyn RenderPath>>,
    pub effect_dirty: bool,
    pub last_rendered_opacity: f32,
    queued: bool,
}

/// Statistics returned by [`ShapeTable::rebuild_dirty`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeRebuildStats {
    pub shapes_rebuilt: usize,
    pub paints_synced: usize,
}

/// Flat typed pools for shapes, paths, and paints.
pub struct ShapeTable {
    shapes: Vec<ShapeEntry>,
    paths: Vec<PathEntry>,
    vertices: Vec<VertexEntry>,
    paints: Vec<PaintEntry>,
    dirty_shapes: Vec<ShapeId>,
    dirty_paints: Vec<PaintId>,
    free_shapes: Vec<ShapeId>,
    free_paths: Vec<PathId>,
    free_vertices: Vec<VertexId>,
    free_paints: Vec<PaintId>,
    temp_path: RawPath,
    skinned_dirty_scratch: Vec<ShapeId>,
}

impl ShapeTable {
    pub fn new() -> Self {
        Self {
            shapes: Vec::new(),
            paths: Vec::new(),
            vertices: Vec::new(),
            paints: Vec::new(),
            dirty_shapes: Vec::new(),
            dirty_paints: Vec::new(),
            free_shapes: Vec::new(),
            free_paths: Vec::new(),
            free_vertices: Vec::new(),
            free_paints: Vec::new(),
            temp_path: RawPath::default(),
            skinned_dirty_scratch: Vec::new(),
        }
    }

    #[inline]
    pub fn shape(&self, id: ShapeId) -> Option<&ShapeEntry> {
        self.shapes.get(id.as_usize()).filter(|s| s.alive)
    }

    #[inline]
    pub fn paint(&self, id: PaintId) -> Option<&PaintEntry> {
        self.paints.get(id.as_usize()).filter(|p| p.alive)
    }

    #[inline]
    pub fn paint_mut(&mut self, id: PaintId) -> Option<&mut PaintEntry> {
        self.paints.get_mut(id.as_usize()).filter(|p| p.alive)
    }

    /// Builds arc-length parameterized stroke ribbon vertices for `shape_id`,
    /// applying any `TrimPath`, `DashPath`, and `StrokeCap` attached to `stroke_paint_id`.
    pub fn build_stroke_ribbon_for_paint(
        &self,
        shape_id: ShapeId,
        stroke_paint_id: Option<PaintId>,
        thickness: f32,
    ) -> Option<(Aabb, Vec<PaintVertex>)> {
        let shape = self.shape(shape_id)?;
        let paint = stroke_paint_id.and_then(|pid| self.paint(pid));
        let cap = paint.map_or(StrokeCap::Butt, |p| match p.kind {
            PaintKind::Stroke { cap, .. } => cap,
            PaintKind::Fill { .. } => StrokeCap::Butt,
        });
        if let Some(paint) = paint
            && (paint.trim.is_some() || paint.dash.as_ref().is_some_and(|d| !d.dashes.is_empty()))
        {
            let mut effective = RawPath::default();
            apply_trim_and_dash(
                &shape.composed,
                paint.trim,
                paint.dash.as_ref(),
                &mut effective,
            );
            return build_stroke_ribbon_vertices_with_cap(&effective, thickness, cap);
        }
        build_stroke_ribbon_vertices_with_cap(&shape.composed, thickness, cap)
    }

    pub fn alloc_shape(&mut self, node: NodeIdx) -> ShapeId {
        let id = if let Some(reused) = self.free_shapes.pop() {
            if let Some(entry) = self.shapes.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.node = node;
                entry.paths.clear();
                entry.paints.clear();
                entry.composed.rewind();
                entry.bounds = Aabb::default();
                entry.queued = false;
            }
            reused
        } else {
            let id = ShapeId(self.shapes.len() as u32);
            self.shapes.push(ShapeEntry {
                alive: true,
                node,
                paths: Vec::new(),
                paints: Vec::new(),
                composed: RawPath::default(),
                render_path: None,
                bounds: Aabb::default(),
                queued: false,
            });
            id
        };
        self.mark_shape_dirty(id);
        id
    }

    pub fn alloc_path(&mut self, owner_shape: ShapeId, node: NodeIdx, kind: PathKind) -> PathId {
        let id = if let Some(reused) = self.free_paths.pop() {
            if let Some(entry) = self.paths.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.owner_shape = owner_shape;
                entry.node = node;
                entry.kind = kind;
                entry.vertices.clear();
            }
            reused
        } else {
            let id = PathId(self.paths.len() as u32);
            self.paths.push(PathEntry {
                alive: true,
                owner_shape,
                node,
                kind,
                vertices: Vec::new(),
            });
            id
        };
        if let Some(shape) = self.shapes.get_mut(owner_shape.as_usize())
            && shape.alive
        {
            shape.paths.push(id);
        }
        self.mark_shape_dirty(owner_shape);
        id
    }

    pub fn alloc_vertex(
        &mut self,
        owner_path: PathId,
        node: NodeIdx,
        kind: VertexKind,
    ) -> VertexId {
        let id = if let Some(reused) = self.free_vertices.pop() {
            if let Some(entry) = self.vertices.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.owner_path = owner_path;
                entry.node = node;
                entry.x = 0.0;
                entry.y = 0.0;
                entry.kind = kind;
            }
            reused
        } else {
            let id = VertexId(self.vertices.len() as u32);
            self.vertices.push(VertexEntry {
                alive: true,
                owner_path,
                node,
                x: 0.0,
                y: 0.0,
                kind,
            });
            id
        };
        if let Some(path) = self.paths.get_mut(owner_path.as_usize())
            && path.alive
        {
            path.vertices.push(id);
            let owner_shape = path.owner_shape;
            self.mark_shape_dirty(owner_shape);
        }
        id
    }

    pub fn retire_vertex(&mut self, id: VertexId) {
        if let Some(entry) = self.vertices.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            let owner_path = entry.owner_path;
            if let Some(path) = self.paths.get_mut(owner_path.as_usize()) {
                path.vertices.retain(|&v| v != id);
                let owner_shape = path.owner_shape;
                self.mark_shape_dirty(owner_shape);
            }
            self.free_vertices.push(id);
        }
    }

    pub fn set_vertex_property(
        &mut self,
        id: VertexId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(v) = self.vertices.get_mut(id.as_usize()) else {
            return false;
        };
        if !v.alive {
            return false;
        }
        let owner_path = v.owner_path;
        let changed = match (property, value) {
            (PROP_VERTEX_X, BorrowedValue::Number(n)) => set_f32(&mut v.x, n),
            (PROP_VERTEX_Y, BorrowedValue::Number(n)) => set_f32(&mut v.y, n),
            (PROP_STRAIGHT_RADIUS, BorrowedValue::Number(n)) => {
                if let VertexKind::Straight { radius } = &mut v.kind {
                    set_f32(radius, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_MIRROR_ROTATION, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicMirrored { rotation, .. } = &mut v.kind {
                    set_f32(rotation, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_MIRROR_DIST, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicMirrored { distance, .. } = &mut v.kind {
                    set_f32(distance, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_ASYM_ROTATION, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicAsymmetric { rotation, .. } = &mut v.kind {
                    set_f32(rotation, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_ASYM_IN_DIST, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicAsymmetric { in_distance, .. } = &mut v.kind {
                    set_f32(in_distance, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_ASYM_OUT_DIST, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicAsymmetric { out_distance, .. } = &mut v.kind {
                    set_f32(out_distance, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_DETACHED_IN_ROT, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicDetached { in_rotation, .. } = &mut v.kind {
                    set_f32(in_rotation, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_DETACHED_IN_DIST, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicDetached { in_distance, .. } = &mut v.kind {
                    set_f32(in_distance, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_DETACHED_OUT_ROT, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicDetached { out_rotation, .. } = &mut v.kind {
                    set_f32(out_rotation, n)
                } else {
                    false
                }
            }
            (PROP_CUBIC_DETACHED_OUT_DIST, BorrowedValue::Number(n)) => {
                if let VertexKind::CubicDetached { out_distance, .. } = &mut v.kind {
                    set_f32(out_distance, n)
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed
            && let Some(path) = self.paths.get(owner_path.as_usize())
            && path.alive
        {
            let owner_shape = path.owner_shape;
            self.mark_shape_dirty(owner_shape);
        }
        changed
    }

    /// Mark all shapes owning a skinned path dirty so their deformed vertices rebuild.
    pub fn mark_skinned_shapes_dirty(&mut self, rigs: &RigTable) {
        if rigs.is_empty() {
            return;
        }
        let mut to_mark = std::mem::take(&mut self.skinned_dirty_scratch);
        to_mark.clear();
        for p in &self.paths {
            if p.alive && rigs.skin_for_path(p.node).is_some() {
                to_mark.push(p.owner_shape);
            }
        }
        for &shape_id in &to_mark {
            self.mark_shape_dirty(shape_id);
        }
        self.skinned_dirty_scratch = to_mark;
    }

    pub fn alloc_paint(
        &mut self,
        owner: PaintOwner,
        owner_node: NodeIdx,
        node: NodeIdx,
        kind: PaintKind,
    ) -> PaintId {
        let id = if let Some(reused) = self.free_paints.pop() {
            if let Some(entry) = self.paints.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.owner = owner;
                entry.owner_node = owner_node;
                entry.node = node;
                entry.kind = kind;
                entry.visible = true;
                entry.color = DEFAULT_SOLID_COLOR;
                entry.blend_mode = BlendMode::SrcOver;
                entry.gradient = None;
                entry.feather = None;
                entry.trim = None;
                entry.dash = None;
                entry.has_box_border = false;
                entry.box_border_sides = 0x0f;
                entry.box_border_style = 0;
                entry.shadow_spread = 0.0;
                entry.render_shader = None;
                entry.effect_render_path = None;
                entry.effect_dirty = false;
                entry.last_rendered_opacity = f32::NAN;
                entry.queued = false;
            }
            reused
        } else {
            let id = PaintId(self.paints.len() as u32);
            self.paints.push(PaintEntry {
                alive: true,
                owner,
                owner_node,
                node,
                kind,
                visible: true,
                color: DEFAULT_SOLID_COLOR,
                blend_mode: BlendMode::SrcOver,
                gradient: None,
                feather: None,
                trim: None,
                dash: None,
                has_box_border: false,
                box_border_sides: 0x0f,
                box_border_style: 0,
                shadow_spread: 0.0,
                render_paint: None,
                render_shader: None,
                effect_render_path: None,
                effect_dirty: false,
                last_rendered_opacity: f32::NAN,
                queued: false,
            });
            id
        };
        if let PaintOwner::Shape(owner_shape) = owner
            && let Some(shape) = self.shapes.get_mut(owner_shape.as_usize())
            && shape.alive
        {
            shape.paints.push(id);
        }
        self.mark_paint_dirty(id);
        id
    }

    pub fn retire_shape(&mut self, id: ShapeId) {
        if let Some(entry) = self.shapes.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            entry.paths.clear();
            entry.paints.clear();
            entry.composed.rewind();
            entry.queued = false;
            self.free_shapes.push(id);
        }
    }

    pub fn retire_path(&mut self, id: PathId) {
        let owner = if let Some(entry) = self.paths.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            let owner = entry.owner_shape;
            self.free_paths.push(id);
            Some(owner)
        } else {
            None
        };
        if let Some(owner) = owner
            && let Some(shape) = self.shapes.get_mut(owner.as_usize())
            && shape.alive
        {
            shape.paths.retain(|&p| p != id);
            self.mark_shape_dirty(owner);
        }
    }

    pub fn retire_paint(&mut self, id: PaintId) -> Option<PaintOwner> {
        let owner = if let Some(entry) = self.paints.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            entry.queued = false;
            let owner = entry.owner;
            self.free_paints.push(id);
            Some(owner)
        } else {
            None
        };
        if let Some(PaintOwner::Shape(owner_shape)) = owner
            && let Some(shape) = self.shapes.get_mut(owner_shape.as_usize())
            && shape.alive
        {
            shape.paints.retain(|&p| p != id);
        }
        owner
    }

    #[inline]
    pub fn mark_shape_dirty(&mut self, id: ShapeId) {
        if let Some(entry) = self.shapes.get_mut(id.as_usize())
            && entry.alive
            && !entry.queued
        {
            entry.queued = true;
            self.dirty_shapes.push(id);
        }
    }

    #[inline]
    pub fn mark_paint_dirty(&mut self, id: PaintId) {
        if let Some(entry) = self.paints.get_mut(id.as_usize())
            && entry.alive
            && !entry.queued
        {
            entry.queued = true;
            self.dirty_paints.push(id);
        }
    }

    /// Write a property on a [`PathId`]. Returns `true` if the value changed.
    pub fn set_path_property(
        &mut self,
        id: PathId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.paths.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        let owner = entry.owner_shape;
        let changed = match (&mut entry.kind, property, value) {
            (
                PathKind::Rectangle { width, .. }
                | PathKind::Ellipse { width, .. }
                | PathKind::Triangle { width, .. }
                | PathKind::Polygon { width, .. }
                | PathKind::Star { width, .. },
                PROP_PATH_WIDTH,
                BorrowedValue::Number(v),
            ) => set_f32(width, v),
            (
                PathKind::Rectangle { height, .. }
                | PathKind::Ellipse { height, .. }
                | PathKind::Triangle { height, .. }
                | PathKind::Polygon { height, .. }
                | PathKind::Star { height, .. },
                PROP_PATH_HEIGHT,
                BorrowedValue::Number(v),
            ) => set_f32(height, v),
            (
                PathKind::Rectangle { origin_x, .. }
                | PathKind::Ellipse { origin_x, .. }
                | PathKind::Triangle { origin_x, .. }
                | PathKind::Polygon { origin_x, .. }
                | PathKind::Star { origin_x, .. },
                PROP_PATH_ORIGIN_X,
                BorrowedValue::Number(v),
            ) => set_f32(origin_x, v),
            (
                PathKind::Rectangle { origin_y, .. }
                | PathKind::Ellipse { origin_y, .. }
                | PathKind::Triangle { origin_y, .. }
                | PathKind::Polygon { origin_y, .. }
                | PathKind::Star { origin_y, .. },
                PROP_PATH_ORIGIN_Y,
                BorrowedValue::Number(v),
            ) => set_f32(origin_y, v),
            (
                PathKind::Rectangle { corner_tl, .. },
                PROP_RECT_CORNER_TL,
                BorrowedValue::Number(v),
            ) => set_f32(corner_tl, v),
            (
                PathKind::Rectangle { corner_tr, .. },
                PROP_RECT_CORNER_TR,
                BorrowedValue::Number(v),
            ) => set_f32(corner_tr, v),
            (
                PathKind::Rectangle { corner_bl, .. },
                PROP_RECT_CORNER_BL,
                BorrowedValue::Number(v),
            ) => set_f32(corner_bl, v),
            (
                PathKind::Rectangle { corner_br, .. },
                PROP_RECT_CORNER_BR,
                BorrowedValue::Number(v),
            ) => set_f32(corner_br, v),
            (
                PathKind::Rectangle {
                    link_corner_radius, ..
                },
                PROP_RECT_LINK_CORNER,
                BorrowedValue::Bool(v),
            ) => {
                if *link_corner_radius != v {
                    *link_corner_radius = v;
                    true
                } else {
                    false
                }
            }
            (
                PathKind::Polygon { points, .. } | PathKind::Star { points, .. },
                PROP_POLYGON_POINTS,
                BorrowedValue::Unsigned(v),
            ) => {
                if *points != v {
                    *points = v;
                    true
                } else {
                    false
                }
            }
            (
                PathKind::Polygon { corner_radius, .. } | PathKind::Star { corner_radius, .. },
                PROP_POLYGON_CORNER_RADIUS,
                BorrowedValue::Number(v),
            ) => set_f32(corner_radius, v),
            (
                PathKind::Star { inner_radius, .. },
                PROP_STAR_INNER_RADIUS,
                BorrowedValue::Number(v),
            ) => set_f32(inner_radius, v),
            (PathKind::Points { is_closed }, PROP_PATH_IS_CLOSED, BorrowedValue::Bool(v)) => {
                if *is_closed != v {
                    *is_closed = v;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            self.mark_shape_dirty(owner);
        }
        changed
    }

    /// Write a property on a [`PaintId`] (including `SolidColor::colorValue`).
    pub fn set_paint_property(
        &mut self,
        id: PaintId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        let changed = match (property, value) {
            (PROP_SOLID_COLOR_VALUE, BorrowedValue::Color(c)) => {
                if entry.color != c {
                    entry.color = c;
                    true
                } else {
                    false
                }
            }
            (PROP_PAINT_IS_VISIBLE, BorrowedValue::Bool(v)) => {
                if entry.visible != v {
                    entry.visible = v;
                    true
                } else {
                    false
                }
            }
            (PROP_PAINT_BLEND_MODE, BorrowedValue::Unsigned(v)) => {
                let next = decode_blend_mode(v);
                if entry.blend_mode != next {
                    entry.blend_mode = next;
                    true
                } else {
                    false
                }
            }
            (PROP_FILL_RULE, BorrowedValue::Unsigned(v)) => {
                if let PaintKind::Fill { fill_rule } = &mut entry.kind {
                    let next = if v == 1 {
                        FillRule::EvenOdd
                    } else {
                        FillRule::NonZero
                    };
                    if *fill_rule != next {
                        *fill_rule = next;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            (PROP_STROKE_THICKNESS, BorrowedValue::Number(v)) => {
                if let PaintKind::Stroke { thickness, .. } = &mut entry.kind {
                    set_f32(thickness, v)
                } else {
                    false
                }
            }
            (PROP_STROKE_CAP, BorrowedValue::Unsigned(v)) => {
                if let PaintKind::Stroke { cap, .. } = &mut entry.kind {
                    let next = match v {
                        1 => StrokeCap::Round,
                        2 => StrokeCap::Square,
                        _ => StrokeCap::Butt,
                    };
                    if *cap != next {
                        *cap = next;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            (PROP_STROKE_JOIN, BorrowedValue::Unsigned(v)) => {
                if let PaintKind::Stroke { join, .. } = &mut entry.kind {
                    let next = match v {
                        1 => StrokeJoin::Round,
                        2 => StrokeJoin::Bevel,
                        _ => StrokeJoin::Miter,
                    };
                    if *join != next {
                        *join = next;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            (PROP_STROKE_TRANSFORM_AFFECTS, BorrowedValue::Bool(v)) => {
                if let PaintKind::Stroke {
                    transform_affects_stroke,
                    ..
                } = &mut entry.kind
                {
                    if *transform_affects_stroke != v {
                        *transform_affects_stroke = v;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            self.mark_paint_dirty(id);
        }
        changed
    }

    pub fn attach_box_border(&mut self, id: PaintId) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            p.has_box_border = true;
            self.mark_paint_dirty(id);
        }
    }

    pub fn attach_box_gradient(&mut self, id: PaintId) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            let g = p.gradient.get_or_insert_with(GradientSpec::default);
            if g.box_gradient_values.is_none()
                && let Some((first, count)) = css_keys::range(css_keys::BOX_GRADIENT)
            {
                let defaults: Vec<f32> = (0..count)
                    .map(|off| css_keys::default_value(first.saturating_add(off as u16)))
                    .collect();
                g.box_gradient_values = Some(defaults);
            }
            self.mark_paint_dirty(id);
        }
    }

    pub fn attach_gradient(&mut self, id: PaintId, is_radial: bool) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            let existing = p.gradient.as_mut();
            if let Some(g) = existing {
                g.is_radial = is_radial;
            } else {
                p.gradient = Some(GradientSpec {
                    is_radial,
                    ..GradientSpec::default()
                });
            }
            self.mark_paint_dirty(id);
        }
    }

    pub fn add_gradient_stop(&mut self, id: PaintId, stop_node: NodeIdx) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            let g = p.gradient.get_or_insert_with(GradientSpec::default);
            g.stops.push((stop_node, 0.0, DEFAULT_SOLID_COLOR));
            self.mark_paint_dirty(id);
        }
    }

    pub fn set_gradient_property(
        &mut self,
        id: PaintId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        let g = p.gradient.get_or_insert_with(GradientSpec::default);
        let changed = if let Some((first, count)) = css_keys::range(css_keys::BOX_GRADIENT)
            && let Some(off) = property.checked_sub(first)
            && usize::from(off) < count
            && css_keys::owner(property).is_some_and(|(o, _)| o == css_keys::BOX_GRADIENT)
        {
            let numeric = match value {
                BorrowedValue::Number(v) => v,
                BorrowedValue::Unsigned(v) => v as f32,
                BorrowedValue::Bool(v) => {
                    if v {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => return false,
            };
            let vals = g.box_gradient_values.get_or_insert_with(|| {
                (0..count)
                    .map(|i| css_keys::default_value(first.saturating_add(i as u16)))
                    .collect()
            });
            let slot = &mut vals[usize::from(off)];
            if slot.to_bits() != numeric.to_bits() {
                *slot = numeric;
                true
            } else {
                false
            }
        } else {
            match (property, value) {
                (PROP_GRADIENT_START_X, BorrowedValue::Number(v)) => set_f32(&mut g.start_x, v),
                (PROP_GRADIENT_START_Y, BorrowedValue::Number(v)) => set_f32(&mut g.start_y, v),
                (PROP_GRADIENT_END_X, BorrowedValue::Number(v)) => set_f32(&mut g.end_x, v),
                (PROP_GRADIENT_END_Y, BorrowedValue::Number(v)) => set_f32(&mut g.end_y, v),
                (PROP_GRADIENT_OPACITY, BorrowedValue::Number(v)) => set_f32(&mut g.opacity, v),
                _ => false,
            }
        };
        if changed {
            self.mark_paint_dirty(id);
        }
        changed
    }

    pub fn set_gradient_stop_property(
        &mut self,
        id: PaintId,
        stop_node: NodeIdx,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        let Some(g) = p.gradient.as_mut() else {
            return false;
        };
        let Some(stop) = g.stops.iter_mut().find(|s| s.0 == stop_node) else {
            return false;
        };
        let changed = match (property, value) {
            (PROP_GRADIENT_STOP_COLOR, BorrowedValue::Color(c)) => {
                if stop.2 != c {
                    stop.2 = c;
                    true
                } else {
                    false
                }
            }
            (PROP_GRADIENT_STOP_POSITION, BorrowedValue::Number(pos)) => {
                set_f32(&mut stop.1, pos.clamp(0.0, 1.0))
            }
            _ => false,
        };
        if changed {
            self.mark_paint_dirty(id);
        }
        changed
    }

    pub fn attach_feather(&mut self, id: PaintId) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            p.feather.get_or_insert_with(FeatherSpec::default);
            self.mark_paint_dirty(id);
        }
    }

    pub fn set_feather_property(
        &mut self,
        id: PaintId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        let f = p.feather.get_or_insert_with(FeatherSpec::default);
        let changed = match (property, value) {
            (PROP_FEATHER_STRENGTH, BorrowedValue::Number(v)) => {
                set_f32(&mut f.strength, v.max(0.0))
            }
            (PROP_FEATHER_OFFSET_X, BorrowedValue::Number(v)) => set_f32(&mut f.offset_x, v),
            (PROP_FEATHER_OFFSET_Y, BorrowedValue::Number(v)) => set_f32(&mut f.offset_y, v),
            (PROP_FEATHER_INNER, BorrowedValue::Bool(b)) => {
                if f.inner != b {
                    f.inner = b;
                    true
                } else {
                    false
                }
            }
            (PROP_FEATHER_ENABLED, BorrowedValue::Bool(b)) => {
                if f.enabled != b {
                    f.enabled = b;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            self.mark_paint_dirty(id);
        }
        changed
    }

    pub fn attach_trim(&mut self, id: PaintId) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            p.trim.get_or_insert_with(TrimSpec::default);
            p.effect_dirty = true;
            if let PaintOwner::Shape(sid) = p.owner {
                self.mark_shape_dirty(sid);
            }
        }
    }

    pub fn set_trim_property(
        &mut self,
        id: PaintId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        let owner = p.owner;
        let t = p.trim.get_or_insert_with(TrimSpec::default);
        let changed = match (property, value) {
            (PROP_TRIM_START, BorrowedValue::Number(v)) => set_f32(&mut t.start, v),
            (PROP_TRIM_END, BorrowedValue::Number(v)) => set_f32(&mut t.end, v),
            (PROP_TRIM_OFFSET, BorrowedValue::Number(v)) => set_f32(&mut t.offset, v),
            (PROP_TRIM_MODE, BorrowedValue::Unsigned(v)) => {
                if t.mode != v {
                    t.mode = v;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            p.effect_dirty = true;
            if let PaintOwner::Shape(sid) = owner {
                self.mark_shape_dirty(sid);
            }
        }
        changed
    }

    pub fn attach_dash_path(&mut self, id: PaintId) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            p.dash.get_or_insert_with(DashSpec::default);
            p.effect_dirty = true;
            if let PaintOwner::Shape(sid) = p.owner {
                self.mark_shape_dirty(sid);
            }
        }
    }

    pub fn add_dash(&mut self, id: PaintId, dash_node: NodeIdx) {
        if let Some(p) = self.paints.get_mut(id.as_usize())
            && p.alive
        {
            let owner = p.owner;
            let d = p.dash.get_or_insert_with(DashSpec::default);
            d.dashes.push((dash_node, 10.0, false));
            p.effect_dirty = true;
            if let PaintOwner::Shape(sid) = owner {
                self.mark_shape_dirty(sid);
            }
        }
    }

    pub fn set_dash_path_property(
        &mut self,
        id: PaintId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        let owner = p.owner;
        let d = p.dash.get_or_insert_with(DashSpec::default);
        let changed = match (property, value) {
            (PROP_DASH_PATH_OFFSET, BorrowedValue::Number(v)) => set_f32(&mut d.offset, v),
            (PROP_DASH_PATH_OFFSET_PCT, BorrowedValue::Bool(b)) => {
                if d.offset_is_percentage != b {
                    d.offset_is_percentage = b;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            p.effect_dirty = true;
            if let PaintOwner::Shape(sid) = owner {
                self.mark_shape_dirty(sid);
            }
        }
        changed
    }

    pub fn set_dash_property(
        &mut self,
        id: PaintId,
        dash_node: NodeIdx,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        let owner = p.owner;
        let Some(d) = p.dash.as_mut() else {
            return false;
        };
        let Some(item) = d.dashes.iter_mut().find(|x| x.0 == dash_node) else {
            return false;
        };
        let changed = match (property, value) {
            (PROP_DASH_LENGTH, BorrowedValue::Number(v)) => set_f32(&mut item.1, v.max(0.0)),
            (PROP_DASH_LENGTH_PCT, BorrowedValue::Bool(b)) => {
                if item.2 != b {
                    item.2 = b;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            p.effect_dirty = true;
            if let PaintOwner::Shape(sid) = owner {
                self.mark_shape_dirty(sid);
            }
        }
        changed
    }

    pub fn set_box_border_property(
        &mut self,
        id: PaintId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        match (property, value) {
            (css_keys::BORDER_SIDES, BorrowedValue::Unsigned(v)) => {
                p.box_border_sides = v;
                true
            }
            (css_keys::BORDER_STYLE, BorrowedValue::Unsigned(v)) => {
                p.box_border_style = v;
                true
            }
            _ => false,
        }
    }

    pub fn set_box_shadow_property(
        &mut self,
        id: PaintId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        match (property, value) {
            (css_keys::SHADOW_SPREAD, BorrowedValue::Number(v)) => set_f32(&mut p.shadow_spread, v),
            _ => false,
        }
    }

    /// Resolve CSS box-gradient geometry over the box's padding box using
    /// `nux_kernels::css_layout::paint::gradient_geometry`.
    pub fn sync_box_gradient_size(&mut self, id: PaintId, padding_box: Aabb) {
        let Some(p) = self.paints.get_mut(id.as_usize()) else {
            return;
        };
        if !p.alive {
            return;
        }
        if let Some(g) = p.gradient.as_mut()
            && let Some(vals) = g.box_gradient_values.as_deref()
            && let Some((first, _)) = css_keys::range(css_keys::BOX_GRADIENT)
        {
            let css_vals = nux_kernels::css_layout::style::CssValues {
                first,
                values: vals,
            };
            if let Some(geom) = nux_kernels::css_layout::paint::gradient_geometry(
                css_vals,
                padding_box,
                g.is_radial,
            ) {
                let xf = (geom.transform != Mat2D::identity()).then_some(geom.transform);
                let xf_changed = g.shader_transform != xf;
                g.shader_transform = xf;
                if set_f32(&mut g.start_x, geom.start.x)
                    | set_f32(&mut g.start_y, geom.start.y)
                    | set_f32(&mut g.end_x, geom.end.x)
                    | set_f32(&mut g.end_y, geom.end.y)
                    | xf_changed
                {
                    p.last_rendered_opacity = f32::NAN;
                }
            }
        }
    }

    /// Walk up from `cursor` to find the enclosing `PaintId`.
    pub fn find_enclosing_paint(tree: &TreeTable, mut cursor: NodeIdx) -> Option<PaintId> {
        while cursor.is_some() {
            if tree.kind(cursor) == NodeKind::Paint {
                return Some(PaintId(tree.payload(cursor)));
            }
            cursor = tree.parent(cursor);
        }
        None
    }

    /// Rebuild only dirty shapes' geometry & GPU paths, and sync only dirty paints.
    pub fn rebuild_dirty(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        rigs: &RigTable,
        factory: &mut dyn Factory,
    ) -> ShapeRebuildStats {
        let mut stats = ShapeRebuildStats::default();

        // 1. Rebuild only dirty shapes.
        let mut idx = 0usize;
        while idx < self.dirty_shapes.len() {
            let Some(&shape_id) = self.dirty_shapes.get(idx) else {
                break;
            };
            idx = idx.saturating_add(1);
            let si = shape_id.as_usize();
            let (alive, shape_node) = match self.shapes.get_mut(si) {
                Some(s) => {
                    s.queued = false;
                    (s.alive, s.node)
                }
                None => continue,
            };
            if !alive {
                continue;
            }

            // Build composed RawPath from child paths in local shape space.
            let mut composed = match self.shapes.get_mut(si) {
                Some(s) => std::mem::take(&mut s.composed),
                None => continue,
            };
            composed.rewind();

            let path_ids_len = self.shapes.get(si).map_or(0, |s| s.paths.len());
            for pi in 0..path_ids_len {
                let Some(path_id) = self.shapes.get(si).and_then(|s| s.paths.get(pi).copied())
                else {
                    continue;
                };
                let Some(path_entry) = self.paths.get(path_id.as_usize()) else {
                    continue;
                };
                if !path_entry.alive {
                    continue;
                }
                self.temp_path.rewind();
                let mut already_world_space = false;
                if let PathKind::Points { is_closed } = path_entry.kind {
                    let skin_id = rigs.skin_for_path(path_entry.node);
                    already_world_space = skin_id.is_some();
                    build_points_path(
                        &path_entry.vertices,
                        &self.vertices,
                        is_closed,
                        skin_id,
                        rigs,
                        &mut self.temp_path,
                    );
                } else {
                    build_parametric_path(path_entry.kind, &mut self.temp_path);
                }
                let rel_xform = if already_world_space {
                    let mut inv_shape = Mat2D::default();
                    if transforms.world(shape_node).invert(&mut inv_shape) {
                        inv_shape
                    } else {
                        Mat2D::default()
                    }
                } else {
                    compute_path_relative_transform(tree, transforms, path_entry.node, shape_node)
                };
                if rel_xform == Mat2D::default() {
                    composed.add_path(&self.temp_path, None);
                } else {
                    composed.add_path(&self.temp_path, Some(&rel_xform));
                }
            }

            let bounds = composed.bounds();
            let fill_rule = self
                .shapes
                .get(si)
                .and_then(|s| s.paints.first().copied())
                .and_then(|pid| self.paints.get(pid.as_usize()))
                .and_then(|p| match p.kind {
                    PaintKind::Fill { fill_rule } => Some(fill_rule),
                    PaintKind::Stroke { .. } => None,
                })
                .unwrap_or(FillRule::Clockwise);

            if let Some(shape) = self.shapes.get_mut(si) {
                let rp = shape
                    .render_path
                    .get_or_insert_with(|| factory.make_empty_render_path());
                rp.rewind();
                rp.fill_rule(fill_rule);
                rp.add_raw_path(composed.as_render_path_ref());
                shape.composed = composed;
                shape.bounds = bounds;
            }

            // Rebuild any per-paint TrimPath / DashPath effect paths attached to this shape.
            let paint_ids_len = self.shapes.get(si).map_or(0, |s| s.paints.len());
            for pi in 0..paint_ids_len {
                let Some(paint_id) = self.shapes.get(si).and_then(|s| s.paints.get(pi).copied())
                else {
                    continue;
                };
                let needs_effect = self
                    .paints
                    .get(paint_id.as_usize())
                    .is_some_and(|p| p.alive && (p.trim.is_some() || p.dash.is_some()));
                if !needs_effect {
                    continue;
                }
                let trim_copy = self.paints[paint_id.as_usize()].trim;
                let dash_copy = self.paints[paint_id.as_usize()].dash.clone();
                let mut effect_raw = RawPath::default();
                if let Some(shape) = self.shapes.get(si) {
                    apply_trim_and_dash(
                        &shape.composed,
                        trim_copy,
                        dash_copy.as_ref(),
                        &mut effect_raw,
                    );
                }
                if let Some(paint) = self.paints.get_mut(paint_id.as_usize()) {
                    let rp = paint
                        .effect_render_path
                        .get_or_insert_with(|| factory.make_empty_render_path());
                    rp.rewind();
                    rp.fill_rule(fill_rule);
                    rp.add_raw_path(effect_raw.as_render_path_ref());
                    paint.effect_dirty = false;
                }
            }
            stats.shapes_rebuilt = stats.shapes_rebuilt.saturating_add(1);
        }
        self.dirty_shapes.clear();

        // 2. Sync only dirty paints.
        let mut pidx = 0usize;
        while pidx < self.dirty_paints.len() {
            let Some(&paint_id) = self.dirty_paints.get(pidx) else {
                break;
            };
            pidx = pidx.saturating_add(1);
            let pi = paint_id.as_usize();
            let Some(paint) = self.paints.get_mut(pi) else {
                continue;
            };
            paint.queued = false;
            if !paint.alive {
                continue;
            }
            let owner_node = paint.owner_node;
            let opacity = if owner_node.is_some() {
                transforms.render_opacity(owner_node)
            } else {
                1.0
            };
            sync_render_paint(paint, opacity, factory);
            stats.paints_synced = stats.paints_synced.saturating_add(1);
        }
        self.dirty_paints.clear();

        stats
    }

    /// Ensure a paint's GPU `RenderPaint` reflects the shape's current `render_opacity`.
    pub fn ensure_paint_opacity(
        &mut self,
        id: PaintId,
        render_opacity: f32,
        factory: &mut dyn Factory,
    ) {
        let Some(paint) = self.paints.get_mut(id.as_usize()) else {
            return;
        };
        if !paint.alive {
            return;
        }
        if paint.render_paint.is_none()
            || paint.last_rendered_opacity.to_bits() != render_opacity.to_bits()
        {
            sync_render_paint(paint, render_opacity, factory);
        }
    }

    /// Find the enclosing paint owner (`Shape`, `TextStyle`, or `Box`) above `parent_idx`.
    pub fn find_paint_owner(
        tree: &TreeTable,
        mut cursor: NodeIdx,
    ) -> Option<(PaintOwner, NodeIdx)> {
        while cursor.is_some() {
            match tree.kind(cursor) {
                NodeKind::Shape => {
                    return Some((PaintOwner::Shape(ShapeId(tree.payload(cursor))), cursor));
                }
                NodeKind::TextStyle => {
                    let style_id = TextStyleId(tree.payload(cursor));
                    // Opacity lives on the enclosing Text node (or style's parent).
                    let owner_node = tree.parent(cursor);
                    return Some((
                        PaintOwner::TextStyle(style_id),
                        if owner_node.is_some() {
                            owner_node
                        } else {
                            cursor
                        },
                    ));
                }
                NodeKind::Box | NodeKind::Root => {
                    return Some((PaintOwner::Box(BoxId(tree.payload(cursor))), cursor));
                }
                NodeKind::TextInputText
                | NodeKind::TextInputCursor
                | NodeKind::TextInputSelection => {
                    return Some((PaintOwner::Detached, cursor));
                }
                _ => cursor = tree.parent(cursor),
            }
        }
        None
    }

    /// Find the enclosing `ShapeId` above `parent_idx` (walking up from `parent_idx`).
    pub fn find_enclosing_shape(tree: &TreeTable, mut cursor: NodeIdx) -> Option<ShapeId> {
        while cursor.is_some() {
            if tree.kind(cursor) == NodeKind::Shape {
                return Some(ShapeId(tree.payload(cursor)));
            }
            cursor = tree.parent(cursor);
        }
        None
    }
}

impl Default for ShapeTable {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn set_f32(slot: &mut f32, value: f32) -> bool {
    if slot.to_bits() != value.to_bits() {
        *slot = value;
        true
    } else {
        false
    }
}

#[inline]
pub fn color_modulate_opacity(value: ColorInt, opacity: f32) -> ColorInt {
    let base_alpha = ((value >> 24) & 0xFF) as f32 / 255.0;
    let modulated = (base_alpha * opacity * 255.0).round().clamp(0.0, 255.0) as u32;
    (value & 0x00FF_FFFF) | (modulated << 24)
}

fn decode_blend_mode(value: u32) -> BlendMode {
    match value {
        3 => BlendMode::SrcOver,
        12 => BlendMode::Screen,
        13 => BlendMode::Overlay,
        14 => BlendMode::Darken,
        15 => BlendMode::Lighten,
        16 => BlendMode::ColorDodge,
        17 => BlendMode::ColorBurn,
        18 => BlendMode::HardLight,
        19 => BlendMode::SoftLight,
        20 => BlendMode::Difference,
        21 => BlendMode::Exclusion,
        22 => BlendMode::Multiply,
        23 => BlendMode::Hue,
        24 => BlendMode::Saturation,
        25 => BlendMode::Color,
        26 => BlendMode::Luminosity,
        _ => BlendMode::SrcOver,
    }
}

fn sync_render_paint(paint: &mut PaintEntry, opacity: f32, factory: &mut dyn Factory) {
    let rp = paint
        .render_paint
        .get_or_insert_with(|| factory.make_render_paint());
    match paint.kind {
        PaintKind::Fill { .. } => {
            rp.style(RenderPaintStyle::Fill);
        }
        PaintKind::Stroke {
            thickness,
            cap,
            join,
            ..
        } => {
            rp.style(RenderPaintStyle::Stroke);
            rp.thickness(thickness);
            rp.cap(cap);
            rp.join(join);
        }
    }
    rp.blend_mode(paint.blend_mode);
    if let Some(feather) = paint.feather {
        rp.feather(if feather.enabled {
            feather.strength
        } else {
            0.0
        });
    } else {
        rp.feather(0.0);
    }
    if let Some(g) = paint.gradient.as_ref()
        && !g.stops.is_empty()
    {
        rp.color(color_modulate_opacity(paint.color, opacity));
        let mut sorted: Vec<(f32, ColorInt)> = g
            .stops
            .iter()
            .map(|&(_, pos, col)| (pos, color_modulate_opacity(col, opacity * g.opacity)))
            .collect();
        crate::compact_sort::sort_by(&mut sorted, |a, b| a.0.total_cmp(&b.0));
        let stops: Vec<f32> = sorted.iter().map(|s| s.0).collect();
        let colors: Vec<ColorInt> = sorted.iter().map(|s| s.1).collect();
        let shader = if g.is_radial {
            let radius = (g.end_x - g.start_x).hypot(g.end_y - g.start_y).max(1e-4);
            factory.make_radial_gradient(g.start_x, g.start_y, radius, &colors, &stops)
        } else {
            factory.make_linear_gradient(g.start_x, g.start_y, g.end_x, g.end_y, &colors, &stops)
        };
        rp.shader(Some(shader.as_ref()));
        if let Some(xf) = g.shader_transform {
            rp.shader_transform(nux_render_api::Mat2D(*xf.values()));
        } else {
            rp.shader_transform(nux_render_api::Mat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        }
        paint.render_shader = Some(shader);
    } else {
        // Clear any gradient shader before applying solid color: immediate
        // `RiveRenderPaint::shader(None)` resets `m_simpleValue.color` to
        // opaque black (`0xff000000`), and deferred `DeferredRenderPaint::shader(None)`
        // clears `color_known` so the following `rp.color(...)` always lands.
        rp.shader(None);
        paint.render_shader = None;
        rp.color(color_modulate_opacity(paint.color, opacity));
    }
    paint.last_rendered_opacity = opacity;
}

fn apply_trim_and_dash(
    source: &RawPath,
    trim: Option<TrimSpec>,
    dash: Option<&DashSpec>,
    out: &mut RawPath,
) {
    let mut trimmed = RawPath::default();
    let working = if let Some(t) = trim {
        apply_trim_path(source, t, &mut trimmed);
        &trimmed
    } else {
        source
    };
    if let Some(d) = dash
        && !d.dashes.is_empty()
    {
        apply_dash_path(working, d, out);
    } else {
        out.add_path(working, None);
    }
}

fn apply_trim_path(source: &RawPath, trim: TrimSpec, out: &mut RawPath) {
    let mut iter = ContourMeasureIter::new(source, 0.25);
    let mut contours = Vec::new();
    let mut total_len = 0.0f32;
    while let Some(c) = iter.next() {
        total_len += c.length();
        contours.push(c);
    }
    if total_len <= 1e-5 {
        return;
    }
    let s_raw = trim.start.min(trim.end);
    let e_raw = trim.start.max(trim.end);
    let seg_start = (s_raw + trim.offset).rem_euclid(1.0);
    let span = (e_raw - s_raw).clamp(0.0, 1.0);
    if span <= 1e-6 {
        return;
    }
    if span >= 1.0 - 1e-6 {
        out.add_path(source, None);
        return;
    }
    let seg_end = seg_start + span;
    if trim.mode == 2 {
        // Synchronized: trim each contour independently.
        for c in &contours {
            let len = c.length();
            if len <= 1e-5 {
                continue;
            }
            if seg_end <= 1.0 {
                c.get_segment(seg_start * len, seg_end * len, out, true);
            } else {
                c.get_segment(seg_start * len, len, out, true);
                c.get_segment(0.0, (seg_end - 1.0) * len, out, true);
            }
        }
    } else {
        // Sequential: trim across total length.
        let ranges: [(f32, f32); 2] = if seg_end <= 1.0 {
            [(seg_start * total_len, seg_end * total_len), (0.0, 0.0)]
        } else {
            [
                (seg_start * total_len, total_len),
                (0.0, (seg_end - 1.0) * total_len),
            ]
        };
        for &(r0, r1) in &ranges {
            if r1 <= r0 + 1e-5 {
                continue;
            }
            let mut acc = 0.0f32;
            for c in &contours {
                let len = c.length();
                let c0 = acc;
                let c1 = acc + len;
                acc = c1;
                let lo = r0.max(c0);
                let hi = r1.min(c1);
                if hi > lo + 1e-5 {
                    c.get_segment(lo - c0, hi - c0, out, true);
                }
            }
        }
    }
}

fn apply_dash_path(source: &RawPath, dash: &DashSpec, out: &mut RawPath) {
    let mut iter = ContourMeasureIter::new(source, 0.25);
    while let Some(c) = iter.next() {
        let len = c.length();
        if len <= 1e-5 {
            continue;
        }
        let mut pattern: Vec<f32> = dash
            .dashes
            .iter()
            .map(|&(_, v, is_pct)| if is_pct { v * len } else { v }.max(0.0))
            .collect();
        if pattern.len() % 2 == 1 {
            let copy = pattern.clone();
            pattern.extend(copy);
        }
        let period: f32 = pattern.iter().sum();
        if period <= 1e-4 {
            out.add_path(source, None);
            return;
        }
        let mut offset = if dash.offset_is_percentage {
            dash.offset * len
        } else {
            dash.offset
        }
        .rem_euclid(period);
        let mut idx = 0usize;
        while idx < pattern.len() && offset >= pattern[idx] {
            offset -= pattern[idx];
            idx = (idx + 1) % pattern.len();
        }
        let mut dist = 0.0f32;
        let mut draw_on = idx % 2 == 0;
        let mut cur_rem = (pattern[idx] - offset).max(1e-4);
        while dist < len - 1e-4 {
            let step = cur_rem.min(len - dist);
            if draw_on && step > 1e-4 {
                c.get_segment(dist, dist + step, out, true);
            }
            dist += step;
            idx = (idx + 1) % pattern.len();
            draw_on = idx % 2 == 0;
            cur_rem = pattern[idx].max(1e-4);
        }
    }
}

fn compute_path_relative_transform(
    tree: &TreeTable,
    transforms: &TransformTable,
    path_node: NodeIdx,
    shape_node: NodeIdx,
) -> Mat2D {
    let mut acc = transforms.local(path_node);
    let mut cursor = tree.parent(path_node);
    while cursor.is_some() && cursor != shape_node {
        acc = transforms.local(cursor) * acc;
        cursor = tree.parent(cursor);
    }
    acc
}

fn build_parametric_path(kind: PathKind, out: &mut RawPath) {
    match kind {
        PathKind::Rectangle {
            width,
            height,
            origin_x,
            origin_y,
            link_corner_radius,
            corner_tl,
            corner_tr,
            corner_bl,
            corner_br,
        } => {
            let ox = -origin_x * width;
            let oy = -origin_y * height;
            let r_tl = corner_tl;
            let r_tr = if link_corner_radius { r_tl } else { corner_tr };
            let r_br = if link_corner_radius { r_tl } else { corner_br };
            let r_bl = if link_corner_radius { r_tl } else { corner_bl };
            let verts = [
                (Vec2D::new(ox, oy), r_tl),
                (Vec2D::new(ox + width, oy), r_tr),
                (Vec2D::new(ox + width, oy + height), r_br),
                (Vec2D::new(ox, oy + height), r_bl),
            ];
            build_closed_straight_polygon(&verts, out);
        }
        PathKind::Ellipse {
            width,
            height,
            origin_x,
            origin_y,
        } => {
            let rx = width / 2.0;
            let ry = height / 2.0;
            let ox = -origin_x * width + rx;
            let oy = -origin_y * height + ry;
            let cx = rx * CIRCLE_CONSTANT;
            let cy = ry * CIRCLE_CONSTANT;

            let p0 = Vec2D::new(ox, oy - ry);
            let p1 = Vec2D::new(ox + rx, oy);
            let p2 = Vec2D::new(ox, oy + ry);
            let p3 = Vec2D::new(ox - rx, oy);

            out.move_to_point(p0);
            out.cubic_to_points(
                Vec2D::new(ox + cx, oy - ry),
                Vec2D::new(ox + rx, oy - cy),
                p1,
            );
            out.cubic_to_points(
                Vec2D::new(ox + rx, oy + cy),
                Vec2D::new(ox + cx, oy + ry),
                p2,
            );
            out.cubic_to_points(
                Vec2D::new(ox - cx, oy + ry),
                Vec2D::new(ox - rx, oy + cy),
                p3,
            );
            out.cubic_to_points(
                Vec2D::new(ox - rx, oy - cy),
                Vec2D::new(ox - cx, oy - ry),
                p0,
            );
            out.close();
        }
        PathKind::Triangle {
            width,
            height,
            origin_x,
            origin_y,
        } => {
            let ox = -origin_x * width;
            let oy = -origin_y * height;
            let verts = [
                (Vec2D::new(ox + width * 0.5, oy), 0.0),
                (Vec2D::new(ox + width, oy + height), 0.0),
                (Vec2D::new(ox, oy + height), 0.0),
            ];
            build_closed_straight_polygon(&verts, out);
        }
        PathKind::Polygon {
            width,
            height,
            origin_x,
            origin_y,
            points,
            corner_radius,
        } => {
            let n = points.max(3) as usize;
            let rx = width * 0.5;
            let ry = height * 0.5;
            let ox = -origin_x * width + rx;
            let oy = -origin_y * height + ry;
            let mut verts = Vec::with_capacity(n);
            let step = std::f32::consts::TAU / (n as f32);
            let mut angle = -std::f32::consts::FRAC_PI_2;
            for _ in 0..n {
                verts.push((
                    Vec2D::new(ox + angle.cos() * rx, oy + angle.sin() * ry),
                    corner_radius,
                ));
                angle += step;
            }
            build_closed_straight_polygon(&verts, out);
        }
        PathKind::Star {
            width,
            height,
            origin_x,
            origin_y,
            points,
            corner_radius,
            inner_radius,
        } => {
            let n = points.max(3) as usize;
            let total = n.saturating_mul(2);
            let rx = width * 0.5;
            let ry = height * 0.5;
            let ox = -origin_x * width + rx;
            let oy = -origin_y * height + ry;
            let mut verts = Vec::with_capacity(total);
            let step = std::f32::consts::TAU / (total as f32);
            let mut angle = -std::f32::consts::FRAC_PI_2;
            for i in 0..total {
                let scale = if i % 2 == 0 { 1.0 } else { inner_radius };
                verts.push((
                    Vec2D::new(ox + angle.cos() * rx * scale, oy + angle.sin() * ry * scale),
                    corner_radius,
                ));
                angle += step;
            }
            build_closed_straight_polygon(&verts, out);
        }
        PathKind::Points { .. } => {}
    }
}

fn build_points_path(
    vertex_ids: &[VertexId],
    vertices: &[VertexEntry],
    is_closed: bool,
    skin_id: Option<crate::id::SkinId>,
    rigs: &RigTable,
    out: &mut RawPath,
) {
    struct ResolvedVert {
        pos: Vec2D,
        in_pt: Vec2D,
        out_pt: Vec2D,
        is_cubic: bool,
        radius: f32,
    }
    let mut resolved: Vec<ResolvedVert> = Vec::with_capacity(vertex_ids.len());
    for &vid in vertex_ids {
        let Some(v) = vertices.get(vid.as_usize()) else {
            continue;
        };
        if !v.alive {
            continue;
        }
        let base_pos = Vec2D::new(v.x, v.y);
        let (raw_in, raw_out, is_cubic, radius) = match v.kind {
            VertexKind::Straight { radius } => (base_pos, base_pos, false, radius),
            VertexKind::CubicMirrored { rotation, distance } => {
                let dx = rotation.cos() * distance;
                let dy = rotation.sin() * distance;
                (
                    Vec2D::new(base_pos.x - dx, base_pos.y - dy),
                    Vec2D::new(base_pos.x + dx, base_pos.y + dy),
                    true,
                    0.0,
                )
            }
            VertexKind::CubicAsymmetric {
                rotation,
                in_distance,
                out_distance,
            } => {
                let c = rotation.cos();
                let s = rotation.sin();
                (
                    Vec2D::new(base_pos.x - c * in_distance, base_pos.y - s * in_distance),
                    Vec2D::new(base_pos.x + c * out_distance, base_pos.y + s * out_distance),
                    true,
                    0.0,
                )
            }
            VertexKind::CubicDetached {
                in_rotation,
                in_distance,
                out_rotation,
                out_distance,
            } => (
                Vec2D::new(
                    base_pos.x + in_rotation.cos() * in_distance,
                    base_pos.y + in_rotation.sin() * in_distance,
                ),
                Vec2D::new(
                    base_pos.x + out_rotation.cos() * out_distance,
                    base_pos.y + out_rotation.sin() * out_distance,
                ),
                true,
                0.0,
            ),
        };
        let (pos, in_pt, out_pt) = if let Some(sid) = skin_id
            && let Some(w) = rigs.weight_for_vertex(v.node)
        {
            let p = rigs.deform_point(sid, base_pos, w.indices, w.values);
            if is_cubic {
                let ip = rigs.deform_point(sid, raw_in, w.in_indices, w.in_values);
                let op = rigs.deform_point(sid, raw_out, w.out_indices, w.out_values);
                (p, ip, op)
            } else {
                (p, p, p)
            }
        } else {
            (base_pos, raw_in, raw_out)
        };
        resolved.push(ResolvedVert {
            pos,
            in_pt,
            out_pt,
            is_cubic,
            radius,
        });
    }

    if resolved.is_empty() {
        return;
    }
    if resolved.iter().all(|v| !v.is_cubic) && is_closed {
        let straight: Vec<(Vec2D, f32)> = resolved.iter().map(|v| (v.pos, v.radius)).collect();
        build_closed_straight_polygon(&straight, out);
        return;
    }

    out.move_to_point(resolved[0].pos);
    let len = resolved.len();
    let seg_count = if is_closed {
        len
    } else {
        len.saturating_sub(1)
    };
    for i in 0..seg_count {
        let a = &resolved[i];
        let b = &resolved[(i + 1) % len];
        if a.is_cubic || b.is_cubic {
            out.cubic_to_points(a.out_pt, b.in_pt, b.pos);
        } else {
            out.line_to_point(b.pos);
        }
    }
    if is_closed {
        out.close();
    }
}

fn compute_ideal_control_point_distance(to_prev: Vec2D, to_next: Vec2D, radius: f32) -> f32 {
    let dot = Vec2D::dot(to_prev, to_next).clamp(-1.0, 1.0);
    let angle = dot.acos();
    let half = angle * 0.5;
    let tan_half = half.tan();
    if tan_half.abs() < 1e-6 {
        return radius * CIRCLE_CONSTANT;
    }
    // Matches Rive's StraightVertex rounding control point distance.
    let circle_radius = radius * tan_half;
    let arc_angle = std::f32::consts::PI - angle;
    let handle = (4.0 / 3.0) * (arc_angle / 4.0).tan() * circle_radius;
    handle.min(radius)
}

fn build_closed_straight_polygon(verts: &[(Vec2D, f32)], out: &mut RawPath) {
    let len = verts.len();
    if len < 2 {
        return;
    }
    let mut start_point = Vec2D::default();
    for i in 0..len {
        let Some(&(pos, radius)) = verts.get(i) else {
            break;
        };
        if radius != 0.0 {
            let prev_idx = if i == 0 { len - 1 } else { i - 1 };
            let next_idx = (i + 1) % len;
            let prev_pos = verts.get(prev_idx).map_or(pos, |v| v.0);
            let next_pos = verts.get(next_idx).map_or(pos, |v| v.0);
            let mut to_prev = prev_pos - pos;
            let prev_len = to_prev.normalize_length();
            let mut to_next = next_pos - pos;
            let next_len = to_next.normalize_length();
            let render_radius = (prev_len * 0.5).min((next_len * 0.5).min(radius.abs()));
            let ideal = compute_ideal_control_point_distance(to_prev, to_next, render_radius);
            let corner_start = Vec2D::scale_and_add(pos, to_prev, render_radius);
            let c1 = Vec2D::scale_and_add(pos, to_prev, render_radius - ideal);
            let c2 = Vec2D::scale_and_add(pos, to_next, render_radius - ideal);
            let corner_end = Vec2D::scale_and_add(pos, to_next, render_radius);
            if i == 0 {
                start_point = corner_start;
                out.move_to_point(corner_start);
            } else {
                out.line_to_point(corner_start);
            }
            out.cubic_to_points(c1, c2, corner_end);
        } else if i == 0 {
            start_point = pos;
            out.move_to_point(pos);
        } else {
            out.line_to_point(pos);
        }
    }
    out.line_to_point(start_point);
    out.close();
}

/// Tessellates `path` into a stroked triangle ribbon of width `thickness` with
/// arc-length parameterized `stroke_uv` using [`StrokeCap::Butt`].
/// - `stroke_uv.x` runs from `0.0` to `1.0` along the total measured centerline arc length.
/// - `stroke_uv.y` runs from `0.0` (left normal edge) to `1.0` (right normal edge).
///
/// Returns `(expanded_bounds, vertices)` where every vertex's `local_pos`, `uv`,
/// and `clip_pos` are mapped into `expanded_bounds`.
pub fn build_stroke_ribbon_vertices(
    path: &RawPath,
    thickness: f32,
) -> Option<(Aabb, Vec<PaintVertex>)> {
    build_stroke_ribbon_vertices_with_cap(path, thickness, StrokeCap::Butt)
}

/// Tessellates `path` into a stroked triangle ribbon of width `thickness` and
/// end-cap style `cap` on open contours (`!contour.is_closed()`):
/// - [`StrokeCap::Butt`]: terminates flush at the contour endpoints.
/// - [`StrokeCap::Square`]: extends open start/end endpoints by `thickness * 0.5`
///   along the endpoint tangent with `stroke_u` clamped to the endpoint value.
/// - [`StrokeCap::Round`]: adds semicircle triangle fans of radius `thickness * 0.5`
///   at open start/end endpoints with `stroke_u` clamped to the endpoint value and
///   continuous across-stroke `stroke_v` (`0.5 - 0.5 * cos(theta)`: `0.0` at left rim,
///   `0.5` at center and apex tip, `1.0` at right rim).
pub fn build_stroke_ribbon_vertices_with_cap(
    path: &RawPath,
    thickness: f32,
    cap: StrokeCap,
) -> Option<(Aabb, Vec<PaintVertex>)> {
    const MAX_RIBBON_VERTICES: usize = 65_536;
    if !thickness.is_finite() || thickness <= 0.0 || path.empty() {
        return None;
    }
    let mut iter = ContourMeasureIter::new(path, 0.25);
    let mut contours = Vec::new();
    while let Some(contour) = iter.next() {
        if contour.length().is_finite() && contour.length() > 1e-4 {
            contours.push(contour);
        }
    }
    if contours.is_empty() {
        return None;
    }
    let total_len: f32 = contours.iter().map(|c| c.length()).sum();
    if !total_len.is_finite() || total_len <= 1e-4 {
        return None;
    }

    let half_w = thickness * 0.5;
    let mut body_vertices = 0usize;
    let mut open_contours = 0usize;
    for c in &contours {
        let segs = ((c.length() / 2.0).ceil() as usize).clamp(1, 512);
        body_vertices = body_vertices.saturating_add(segs.saturating_mul(6));
        if !c.is_closed() {
            open_contours = open_contours.saturating_add(1);
        }
    }
    if body_vertices == 0 || body_vertices > MAX_RIBBON_VERTICES {
        return None;
    }

    // Fit caps inside the remaining vertex budget by coarsening round-cap tessellation
    // or falling back to Butt caps before ever dropping a renderable stroke ribbon.
    let remaining_budget = MAX_RIBBON_VERTICES - body_vertices;
    // Always even in 2..=24 so the semicircle fan includes the exact apex at theta = PI / 2.
    let desired_round_steps =
        ((((half_w * std::f32::consts::PI / 2.0).ceil() as usize).clamp(8, 24) + 1) & !1).min(24);
    let (effective_cap, round_cap_steps, cap_verts_per_open_contour) = if open_contours == 0 {
        (StrokeCap::Butt, 0usize, 0usize)
    } else {
        match cap {
            StrokeCap::Butt => (StrokeCap::Butt, 0, 0),
            StrokeCap::Square => {
                if open_contours.saturating_mul(12) <= remaining_budget {
                    (StrokeCap::Square, 0, 12)
                } else {
                    (StrokeCap::Butt, 0, 0)
                }
            }
            StrokeCap::Round => {
                let desired_total = open_contours.saturating_mul(desired_round_steps * 6);
                if desired_total <= remaining_budget {
                    (
                        StrokeCap::Round,
                        desired_round_steps,
                        desired_round_steps * 6,
                    )
                } else {
                    let max_even_steps = (remaining_budget / open_contours.saturating_mul(6)) & !1;
                    if max_even_steps >= 2 {
                        let steps = max_even_steps.min(desired_round_steps);
                        (StrokeCap::Round, steps, steps * 6)
                    } else {
                        (StrokeCap::Butt, 0, 0)
                    }
                }
            }
        }
    };
    let total_vertices =
        body_vertices.saturating_add(open_contours.saturating_mul(cap_verts_per_open_contour));

    struct ContourCapEnd {
        center: Vec2D,
        outward: Vec2D,
        normal: Vec2D,
        left: Vec2D,
        right: Vec2D,
        stroke_u: f32,
        is_end: bool,
    }
    struct ContourStrip {
        samples: Vec<(Vec2D, Vec2D, f32)>,
        start_cap: Option<ContourCapEnd>,
        end_cap: Option<ContourCapEnd>,
    }

    let mut strips: Vec<ContourStrip> = Vec::with_capacity(contours.len());
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut include_pt = |p: Vec2D| {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    };
    let mut cum_len = 0.0f32;

    for contour in &contours {
        let len = contour.length();
        let steps = ((len / 2.0).ceil() as usize).clamp(1, 512);
        let mut samples = Vec::with_capacity(steps + 1);
        let mut first_end: Option<(Vec2D, Vec2D, Vec2D, Vec2D, Vec2D, f32)> = None;
        let mut last_end: Option<(Vec2D, Vec2D, Vec2D, Vec2D, Vec2D, f32)> = None;
        for i in 0..=steps {
            let d = if i == steps {
                len
            } else {
                len * (i as f32 / steps as f32)
            };
            let pt = contour.get_pos_tan(d);
            let normalize_dir = |v: Vec2D| -> Option<Vec2D> {
                if !v.x.is_finite() || !v.y.is_finite() {
                    return None;
                }
                let l = v.x.hypot(v.y);
                (l.is_finite() && l > 1e-12).then(|| Vec2D::new(v.x / l, v.y / l))
            };
            let tan = normalize_dir(pt.tan)
                .or_else(|| {
                    let probe = (len * 1e-3).clamp(1e-4, 0.5).min(len * 0.5);
                    let delta = if i == 0 {
                        let next = contour.get_pos_tan(probe).pos;
                        Vec2D::new(next.x - pt.pos.x, next.y - pt.pos.y)
                    } else {
                        let prev = contour.get_pos_tan((d - probe).max(0.0)).pos;
                        Vec2D::new(pt.pos.x - prev.x, pt.pos.y - prev.y)
                    };
                    normalize_dir(delta)
                })
                .unwrap_or(Vec2D::new(1.0, 0.0));
            let normal = Vec2D::new(-tan.y, tan.x);
            let left = Vec2D::new(pt.pos.x + normal.x * half_w, pt.pos.y + normal.y * half_w);
            let right = Vec2D::new(pt.pos.x - normal.x * half_w, pt.pos.y - normal.y * half_w);
            include_pt(left);
            include_pt(right);
            let stroke_u = ((cum_len + d) / total_len).clamp(0.0, 1.0);
            if i == 0 {
                first_end = Some((pt.pos, tan, normal, left, right, stroke_u));
            }
            if i == steps {
                last_end = Some((pt.pos, tan, normal, left, right, stroke_u));
            }
            samples.push((left, right, stroke_u));
        }

        let (start_cap, end_cap) = if !contour.is_closed() && effective_cap != StrokeCap::Butt {
            let mut expand_cap_bounds =
                |center: Vec2D, outward: Vec2D, normal: Vec2D| match effective_cap {
                    StrokeCap::Square => {
                        let ext = Vec2D::new(
                            center.x + outward.x * half_w,
                            center.y + outward.y * half_w,
                        );
                        include_pt(Vec2D::new(
                            ext.x + normal.x * half_w,
                            ext.y + normal.y * half_w,
                        ));
                        include_pt(Vec2D::new(
                            ext.x - normal.x * half_w,
                            ext.y - normal.y * half_w,
                        ));
                    }
                    StrokeCap::Round => {
                        for k in 1..round_cap_steps {
                            let theta = std::f32::consts::PI * (k as f32 / round_cap_steps as f32);
                            let (sin_t, cos_t) = theta.sin_cos();
                            let rim = Vec2D::new(
                                center.x + (normal.x * cos_t + outward.x * sin_t) * half_w,
                                center.y + (normal.y * cos_t + outward.y * sin_t) * half_w,
                            );
                            include_pt(rim);
                        }
                    }
                    StrokeCap::Butt => {}
                };
            let sc = first_end.map(|(center, tan, normal, left, right, stroke_u)| {
                let outward = Vec2D::new(-tan.x, -tan.y);
                expand_cap_bounds(center, outward, normal);
                ContourCapEnd {
                    center,
                    outward,
                    normal,
                    left,
                    right,
                    stroke_u,
                    is_end: false,
                }
            });
            let ec = last_end.map(|(center, tan, normal, left, right, stroke_u)| {
                let outward = tan;
                expand_cap_bounds(center, outward, normal);
                ContourCapEnd {
                    center,
                    outward,
                    normal,
                    left,
                    right,
                    stroke_u,
                    is_end: true,
                }
            });
            (sc, ec)
        } else {
            (None, None)
        };

        strips.push(ContourStrip {
            samples,
            start_cap,
            end_cap,
        });
        cum_len += len;
    }

    let w = (max_x - min_x).max(0.0);
    let h = (max_y - min_y).max(0.0);
    if w <= 0.0 || h <= 0.0 || !w.is_finite() || !h.is_finite() {
        return None;
    }

    let mut verts = Vec::with_capacity(total_vertices);
    let make_vert = |p: Vec2D, stroke_u: f32, stroke_v: f32| -> PaintVertex {
        let lx = p.x - min_x;
        let ly = p.y - min_y;
        let u = lx / w;
        let v = ly / h;
        PaintVertex {
            clip_pos: [u * 2.0 - 1.0, 1.0 - v * 2.0],
            local_pos: [lx, ly],
            uv: [u, v],
            stroke_uv: [stroke_u, stroke_v],
            glyph_uv: [u, v],
        }
    };

    let emit_cap = |cap_end: &ContourCapEnd, verts: &mut Vec<PaintVertex>| match effective_cap {
        StrokeCap::Butt => {}
        StrokeCap::Square => {
            let ext = Vec2D::new(
                cap_end.center.x + cap_end.outward.x * half_w,
                cap_end.center.y + cap_end.outward.y * half_w,
            );
            let ext_l = Vec2D::new(
                ext.x + cap_end.normal.x * half_w,
                ext.y + cap_end.normal.y * half_w,
            );
            let ext_r = Vec2D::new(
                ext.x - cap_end.normal.x * half_w,
                ext.y - cap_end.normal.y * half_w,
            );
            let vl_ext = make_vert(ext_l, cap_end.stroke_u, 0.0);
            let vr_ext = make_vert(ext_r, cap_end.stroke_u, 1.0);
            let vl_base = make_vert(cap_end.left, cap_end.stroke_u, 0.0);
            let vr_base = make_vert(cap_end.right, cap_end.stroke_u, 1.0);
            if cap_end.is_end {
                verts.extend_from_slice(&[vl_base, vr_base, vl_ext, vl_ext, vr_base, vr_ext]);
            } else {
                verts.extend_from_slice(&[vl_ext, vr_ext, vl_base, vl_base, vr_ext, vr_base]);
            }
        }
        StrokeCap::Round => {
            let vc = make_vert(cap_end.center, cap_end.stroke_u, 0.5);
            let rim_point_and_v = |k: usize| -> (Vec2D, f32) {
                if k == 0 {
                    (cap_end.left, 0.0)
                } else if k == round_cap_steps {
                    (cap_end.right, 1.0)
                } else {
                    let theta = std::f32::consts::PI * (k as f32 / round_cap_steps as f32);
                    let (sin_t, cos_t) = theta.sin_cos();
                    let pt = Vec2D::new(
                        cap_end.center.x
                            + (cap_end.normal.x * cos_t + cap_end.outward.x * sin_t) * half_w,
                        cap_end.center.y
                            + (cap_end.normal.y * cos_t + cap_end.outward.y * sin_t) * half_w,
                    );
                    let stroke_v = (0.5 - 0.5 * cos_t).clamp(0.0, 1.0);
                    (pt, stroke_v)
                }
            };
            for k in 0..round_cap_steps {
                let (p0, sv0) = rim_point_and_v(k);
                let (p1, sv1) = rim_point_and_v(k + 1);
                let v0 = make_vert(p0, cap_end.stroke_u, sv0);
                let v1 = make_vert(p1, cap_end.stroke_u, sv1);
                if cap_end.is_end {
                    verts.extend_from_slice(&[vc, v1, v0]);
                } else {
                    verts.extend_from_slice(&[vc, v0, v1]);
                }
            }
        }
    };

    for strip in &strips {
        if let Some(sc) = &strip.start_cap {
            emit_cap(sc, &mut verts);
        }
        for pair in strip.samples.windows(2) {
            let (l0, r0, u0) = pair[0];
            let (l1, r1, u1) = pair[1];
            let vl0 = make_vert(l0, u0, 0.0);
            let vr0 = make_vert(r0, u0, 1.0);
            let vl1 = make_vert(l1, u1, 0.0);
            let vr1 = make_vert(r1, u1, 1.0);
            verts.extend_from_slice(&[vl0, vr0, vl1, vl1, vr0, vr1]);
        }
        if let Some(ec) = &strip.end_cap {
            emit_cap(ec, &mut verts);
        }
    }

    if verts.is_empty() {
        return None;
    }
    Some((Aabb::new(min_x, min_y, max_x, max_y), verts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroke_ribbon_vertices_parameterize_open_and_closed_paths() {
        // Horizontal open line (0, 20) -> (100, 20) with stroke thickness 8.
        let mut line = RawPath::default();
        line.move_to(0.0, 20.0);
        line.line_to(100.0, 20.0);
        let (bounds, verts) =
            build_stroke_ribbon_vertices(&line, 8.0).expect("open line stroke ribbon");
        assert!((bounds.min_x - 0.0).abs() < 1e-4);
        assert!((bounds.max_x - 100.0).abs() < 1e-4);
        assert!((bounds.min_y - 16.0).abs() < 1e-4);
        assert!((bounds.max_y - 24.0).abs() < 1e-4);
        assert_eq!(verts.len() % 6, 0);
        assert!((verts.first().unwrap().stroke_uv[0] - 0.0).abs() < 1e-5);
        assert!((verts.last().unwrap().stroke_uv[0] - 1.0).abs() < 1e-5);
        assert!(verts.iter().any(|v| (v.stroke_uv[1] - 0.0).abs() < 1e-5));
        assert!(verts.iter().any(|v| (v.stroke_uv[1] - 1.0).abs() < 1e-5));
        // Midpoint vertex at x=50 should have stroke_uv.x == 0.5.
        let mid = verts
            .iter()
            .find(|v| (v.local_pos[0] - 50.0).abs() < 1.5)
            .expect("midpoint vertex");
        assert!((mid.stroke_uv[0] - 0.5).abs() < 0.02);

        // Closed rectangle path.
        let mut rect = RawPath::default();
        rect.move_to(10.0, 10.0);
        rect.line_to(50.0, 10.0);
        rect.line_to(50.0, 30.0);
        rect.line_to(10.0, 30.0);
        rect.close();
        let (rbounds, rverts) =
            build_stroke_ribbon_vertices(&rect, 4.0).expect("closed rect stroke ribbon");
        assert!((rbounds.min_x - 8.0).abs() < 1e-4);
        assert!((rbounds.max_x - 52.0).abs() < 1e-4);
        assert!((rbounds.min_y - 8.0).abs() < 1e-4);
        assert!((rbounds.max_y - 32.0).abs() < 1e-4);
        assert!(!rverts.is_empty());
        assert!((rverts.first().unwrap().stroke_uv[0] - 0.0).abs() < 1e-5);
        assert!((rverts.last().unwrap().stroke_uv[0] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn stroke_ribbon_returns_none_instead_of_truncating_above_vertex_cap() {
        // 30 contours of length 1024 => 30 * 512 * 6 = 92_160 > 65_536 vertices.
        let mut huge = RawPath::default();
        for i in 0..30 {
            let y = (i as f32) * 10.0;
            huge.move_to(0.0, y);
            huge.line_to(1024.0, y);
        }
        assert!(
            build_stroke_ribbon_vertices(&huge, 4.0).is_none(),
            "oversized stroke path must return None instead of silently truncating"
        );
    }

    #[test]
    fn stroke_ribbon_for_paint_applies_trim_and_dash_effects() {
        let mut shapes = ShapeTable::new();
        let shape_id = shapes.alloc_shape(NodeIdx(1));
        let paint_id = shapes.alloc_paint(
            PaintOwner::Shape(shape_id),
            NodeIdx(1),
            NodeIdx(2),
            PaintKind::Stroke {
                thickness: 6.0,
                cap: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                transform_affects_stroke: true,
            },
        );
        // Set composed path to (0, 20) -> (100, 20) directly for focused unit check.
        shapes.shapes[shape_id.as_usize()]
            .composed
            .move_to(0.0, 20.0);
        shapes.shapes[shape_id.as_usize()]
            .composed
            .line_to(100.0, 20.0);
        // Attach a 0.0..0.5 trim -> ribbon must cover only x in [0, 50].
        shapes.attach_trim(paint_id);
        shapes.set_trim_property(paint_id, PROP_TRIM_START, BorrowedValue::Number(0.0));
        shapes.set_trim_property(paint_id, PROP_TRIM_END, BorrowedValue::Number(0.5));
        let (bounds, verts) = shapes
            .build_stroke_ribbon_for_paint(shape_id, Some(paint_id), 6.0)
            .expect("trimmed stroke ribbon");
        assert!((bounds.min_x - 0.0).abs() < 1e-3);
        assert!((bounds.max_x - 50.0).abs() < 1e-2);
        assert!((bounds.min_y - 17.0).abs() < 1e-3);
        assert!((bounds.max_y - 23.0).abs() < 1e-3);
        assert!(!verts.is_empty());

        // Attach a DashPath (10px dash, 10px gap) -> produces multiple dashed segments within [0, 50].
        shapes.attach_dash_path(paint_id);
        shapes.add_dash(paint_id, NodeIdx(3));
        shapes.add_dash(paint_id, NodeIdx(4));
        let (dbounds, dverts) = shapes
            .build_stroke_ribbon_for_paint(shape_id, Some(paint_id), 6.0)
            .expect("trimmed + dashed stroke ribbon");
        assert!(dbounds.max_x <= 50.1);
        assert!(dverts.len() < verts.len());
    }

    #[test]
    fn stroke_ribbon_open_caps_extend_bounds_for_square_and_round_not_butt() {
        let mut line = RawPath::default();
        line.move_to(0.0, 20.0);
        line.line_to(100.0, 20.0);
        let thickness = 8.0;
        let half_w = thickness * 0.5;

        let (butt_bounds, butt_verts) =
            build_stroke_ribbon_vertices_with_cap(&line, thickness, StrokeCap::Butt)
                .expect("butt ribbon");
        assert!((butt_bounds.min_x - 0.0).abs() < 1e-4);
        assert!((butt_bounds.max_x - 100.0).abs() < 1e-4);
        assert!((butt_bounds.min_y - 16.0).abs() < 1e-4);
        assert!((butt_bounds.max_y - 24.0).abs() < 1e-4);

        let (sq_bounds, sq_verts) =
            build_stroke_ribbon_vertices_with_cap(&line, thickness, StrokeCap::Square)
                .expect("square ribbon");
        assert!((sq_bounds.min_x - (-half_w)).abs() < 1e-4);
        assert!((sq_bounds.max_x - (100.0 + half_w)).abs() < 1e-4);
        assert!((sq_bounds.min_y - 16.0).abs() < 1e-4);
        assert!((sq_bounds.max_y - 24.0).abs() < 1e-4);
        assert_eq!(sq_verts.len(), butt_verts.len() + 12);
        assert!((sq_verts.first().unwrap().stroke_uv[0] - 0.0).abs() < 1e-5);
        assert!((sq_verts.last().unwrap().stroke_uv[0] - 1.0).abs() < 1e-5);

        let (rd_bounds, rd_verts) =
            build_stroke_ribbon_vertices_with_cap(&line, thickness, StrokeCap::Round)
                .expect("round ribbon");
        assert!((rd_bounds.min_x - (-half_w)).abs() < 1e-4);
        assert!((rd_bounds.max_x - (100.0 + half_w)).abs() < 1e-4);
        assert!((rd_bounds.min_y - 16.0).abs() < 1e-4);
        assert!((rd_bounds.max_y - 24.0).abs() < 1e-4);
        assert!(rd_verts.len() > sq_verts.len());
        assert!((rd_verts.first().unwrap().stroke_uv[0] - 0.0).abs() < 1e-5);
        assert!((rd_verts.last().unwrap().stroke_uv[0] - 1.0).abs() < 1e-5);
        // Round caps must emit center vertices at stroke_v == 0.5 and continuous
        // across-stroke stroke_v on rim vertices (0.5 at both apex tips, no 0.0/1.0 seam).
        assert!(
            rd_verts
                .iter()
                .any(|v| (v.stroke_uv[0] - 0.0).abs() < 1e-5 && (v.stroke_uv[1] - 0.5).abs() < 1e-5)
        );
        assert!(
            rd_verts
                .iter()
                .any(|v| (v.stroke_uv[0] - 1.0).abs() < 1e-5 && (v.stroke_uv[1] - 0.5).abs() < 1e-5)
        );
        let mut start_tip_hits = 0usize;
        let mut end_tip_hits = 0usize;
        for v in &rd_verts {
            if v.local_pos[0].abs() < 1e-4 {
                start_tip_hits += 1;
                assert!(
                    (v.stroke_uv[1] - 0.5).abs() < 1e-4,
                    "start round-cap apex vertex must have continuous stroke_v == 0.5, got {:?}",
                    v.stroke_uv
                );
            }
            if (v.local_pos[0] - (100.0 + thickness)).abs() < 1e-4 {
                end_tip_hits += 1;
                assert!(
                    (v.stroke_uv[1] - 0.5).abs() < 1e-4,
                    "end round-cap apex vertex must have continuous stroke_v == 0.5, got {:?}",
                    v.stroke_uv
                );
            }
        }
        assert_eq!(
            start_tip_hits, 2,
            "two triangles must meet at start cap apex"
        );
        assert_eq!(end_tip_hits, 2, "two triangles must meet at end cap apex");
        // Every triangle in both Square and Round ribbons must keep consistent positive winding.
        for verts in [&sq_verts, &rd_verts] {
            assert_eq!(verts.len() % 3, 0);
            for tri in verts.chunks_exact(3) {
                let a = tri[0].local_pos;
                let b = tri[1].local_pos;
                let c = tri[2].local_pos;
                let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                assert!(
                    cross > 0.0,
                    "expected positive triangle winding, got {cross}"
                );
            }
        }

        // High contour count where full round-cap tessellation would exceed MAX_RIBBON_VERTICES
        // must gracefully coarsen/fallback within the budget instead of dropping the ribbon.
        let mut many_open = RawPath::default();
        for i in 0..450 {
            let y = (i as f32) * 40.0;
            many_open.move_to(0.0, y);
            many_open.line_to(2.0, y);
        }
        let (_many_bounds, many_verts) =
            build_stroke_ribbon_vertices_with_cap(&many_open, 32.0, StrokeCap::Round)
                .expect("450 short open contours with round caps must stay within vertex budget");
        assert!(many_verts.len() <= 65_536);
        assert!(many_verts.len() > 450 * 6);

        // Vertical cubic with a tiny non-zero endpoint handle (0, 1e-6) must orient its
        // round cap along the curve's vertical tangent (extending min_y by -half_w),
        // NOT falling back to +X.
        let mut vert_cubic = RawPath::default();
        vert_cubic.move_to(50.0, 20.0);
        vert_cubic.cubic_to(50.0, 20.000_002, 50.0, 79.999_998, 50.0, 80.0);
        let (vc_bounds, _vc_verts) =
            build_stroke_ribbon_vertices_with_cap(&vert_cubic, 8.0, StrokeCap::Round)
                .expect("vertical cubic round ribbon");
        assert!(
            (vc_bounds.min_y - 16.0).abs() < 1e-2,
            "start cap must extend upward along vertical tangent, got min_y={}",
            vc_bounds.min_y
        );
        assert!(
            (vc_bounds.max_y - 84.0).abs() < 1e-2,
            "end cap must extend downward along vertical tangent, got max_y={}",
            vc_bounds.max_y
        );
        assert!(
            (vc_bounds.min_x - 46.0).abs() < 1e-2 && (vc_bounds.max_x - 54.0).abs() < 1e-2,
            "vertical cubic x bounds must stay [46, 54], got [{}, {}]",
            vc_bounds.min_x,
            vc_bounds.max_x
        );

        // Closed contours must NOT receive end caps regardless of authored StrokeCap.
        let mut rect = RawPath::default();
        rect.move_to(10.0, 10.0);
        rect.line_to(50.0, 10.0);
        rect.line_to(50.0, 30.0);
        rect.line_to(10.0, 30.0);
        rect.close();
        let (cb_bounds, cb_verts) =
            build_stroke_ribbon_vertices_with_cap(&rect, 4.0, StrokeCap::Butt)
                .expect("closed butt");
        let (cr_bounds, cr_verts) =
            build_stroke_ribbon_vertices_with_cap(&rect, 4.0, StrokeCap::Round)
                .expect("closed round");
        let (cs_bounds, cs_verts) =
            build_stroke_ribbon_vertices_with_cap(&rect, 4.0, StrokeCap::Square)
                .expect("closed square");
        assert_eq!(cr_verts.len(), cb_verts.len());
        assert_eq!(cs_verts.len(), cb_verts.len());
        assert!((cr_bounds.min_x - cb_bounds.min_x).abs() < 1e-4);
        assert!((cs_bounds.max_x - cb_bounds.max_x).abs() < 1e-4);

        // ShapeTable::build_stroke_ribbon_for_paint must carry authored StrokeCap through.
        let mut shapes = ShapeTable::new();
        let shape_id = shapes.alloc_shape(NodeIdx(1));
        let paint_id = shapes.alloc_paint(
            PaintOwner::Shape(shape_id),
            NodeIdx(1),
            NodeIdx(2),
            PaintKind::Stroke {
                thickness,
                cap: StrokeCap::Round,
                join: StrokeJoin::Miter,
                transform_affects_stroke: true,
            },
        );
        shapes.shapes[shape_id.as_usize()]
            .composed
            .move_to(0.0, 20.0);
        shapes.shapes[shape_id.as_usize()]
            .composed
            .line_to(100.0, 20.0);
        let (paint_bounds, _) = shapes
            .build_stroke_ribbon_for_paint(shape_id, Some(paint_id), thickness)
            .expect("paint round stroke ribbon");
        assert!((paint_bounds.min_x - (-half_w)).abs() < 1e-4);
        assert!((paint_bounds.max_x - (100.0 + half_w)).abs() < 1e-4);
    }

    #[test]
    fn sync_render_paint_clears_shader_before_setting_solid_color() {
        use nux_render_api::{
            ImageDecodeError, Mat2D as RenderMat2D, RawPath as ApiRawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderImage,
        };
        use std::any::Any;
        use std::cell::Cell;
        use std::rc::Rc;

        struct DummyShader;
        impl RenderShader for DummyShader {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn retain_shader(&self) -> Rc<dyn RenderShader> {
                Rc::new(DummyShader)
            }
            fn shader_identity(&self) -> usize {
                1
            }
        }

        // Mirrors upstream `RiveRenderPaint::shader(nullptr)` resetting
        // `m_simpleValue.color` to opaque black (`0xff000000`).
        struct ImmediateLikePaint {
            color: Rc<Cell<ColorInt>>,
            has_shader: Rc<Cell<bool>>,
        }
        impl RenderPaint for ImmediateLikePaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, value: ColorInt) {
                self.color.set(value);
                self.has_shader.set(false);
            }
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, value: Option<&dyn RenderShader>) {
                self.has_shader.set(value.is_some());
                self.color.set(0xff00_0000);
            }
            fn shader_transform(&mut self, _: RenderMat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct ImmediateLikeFactory {
            color: Rc<Cell<ColorInt>>,
            has_shader: Rc<Cell<bool>>,
        }
        impl Factory for ImmediateLikeFactory {
            fn make_render_buffer(
                &mut self,
                _: RenderBufferType,
                _: RenderBufferFlags,
                _: usize,
            ) -> Box<dyn RenderBuffer> {
                unimplemented!()
            }
            fn make_linear_gradient(
                &mut self,
                _: f32,
                _: f32,
                _: f32,
                _: f32,
                _: &[ColorInt],
                _: &[f32],
            ) -> Box<dyn RenderShader> {
                Box::new(DummyShader)
            }
            fn make_radial_gradient(
                &mut self,
                _: f32,
                _: f32,
                _: f32,
                _: &[ColorInt],
                _: &[f32],
            ) -> Box<dyn RenderShader> {
                Box::new(DummyShader)
            }
            fn make_render_path(&mut self, _: ApiRawPath, _: FillRule) -> Box<dyn RenderPath> {
                unimplemented!()
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                unimplemented!()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(ImmediateLikePaint {
                    color: Rc::clone(&self.color),
                    has_shader: Rc::clone(&self.has_shader),
                })
            }
            fn decode_image(&mut self, _: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                unimplemented!()
            }
        }

        let color_cell = Rc::new(Cell::new(0));
        let has_shader_cell = Rc::new(Cell::new(false));
        let mut factory = ImmediateLikeFactory {
            color: Rc::clone(&color_cell),
            has_shader: Rc::clone(&has_shader_cell),
        };

        let mut shapes = ShapeTable::new();
        let shape_id = shapes.alloc_shape(NodeIdx(1));
        let paint_id = shapes.alloc_paint(
            PaintOwner::Shape(shape_id),
            NodeIdx(1),
            NodeIdx(2),
            PaintKind::Fill {
                fill_rule: FillRule::NonZero,
            },
        );
        shapes.set_paint_property(
            paint_id,
            PROP_SOLID_COLOR_VALUE,
            BorrowedValue::Color(0xffee_f3ea),
        );

        // 1. Initial solid paint sync must preserve authored color.
        sync_render_paint(&mut shapes.paints[paint_id.as_usize()], 1.0, &mut factory);
        assert!(!has_shader_cell.get());
        assert_eq!(color_cell.get(), 0xffee_f3ea);

        // 2. Opacity update must modulate without wiping to black.
        shapes.ensure_paint_opacity(paint_id, 0.5, &mut factory);
        assert!(!has_shader_cell.get());
        assert_eq!(color_cell.get(), color_modulate_opacity(0xffee_f3ea, 0.5));

        // 3. Gradient -> solid transition must clear shader and restore solid color.
        shapes.paints[paint_id.as_usize()].gradient = Some(GradientSpec {
            is_radial: false,
            start_x: 0.0,
            start_y: 0.0,
            end_x: 100.0,
            end_y: 0.0,
            opacity: 1.0,
            stops: vec![
                (NodeIdx(3), 0.0, 0xfff4_cb7c),
                (NodeIdx(4), 1.0, 0xffe9_b64f),
            ],
            shader_transform: None,
            box_gradient_values: None,
        });
        sync_render_paint(&mut shapes.paints[paint_id.as_usize()], 1.0, &mut factory);
        assert!(has_shader_cell.get());

        shapes.paints[paint_id.as_usize()].gradient = None;
        shapes.set_paint_property(
            paint_id,
            PROP_SOLID_COLOR_VALUE,
            BorrowedValue::Color(0xfff4_cb7c),
        );
        sync_render_paint(&mut shapes.paints[paint_id.as_usize()], 1.0, &mut factory);
        assert!(!has_shader_cell.get());
        assert_eq!(color_cell.get(), 0xfff4_cb7c);
    }
}
