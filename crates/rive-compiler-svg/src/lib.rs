mod canvas;
pub use canvas::{
    CANVAS_SVG_ATTRIBUTES, CANVAS_SVG_ELEMENTS, CANVAS_SVG_VIEWPORT_ATTRIBUTES,
    SVG_ROOT_WRAPPER_ATTRIBUTES, validate_canvas_fragment, validate_canvas_svg,
};
mod clipping;
mod dashing;
mod editable;
mod gradient;
mod number;
pub use number::{HeldText, held_numbers, held_path_numbers, listed_numbers, read_number};
mod opacity;
mod stylesheet;
use editable::{paint, refuse};
use rive_compiler_core::portable_math::PortableMath;
mod geometry_edit;
pub use editable::{
    SvgArtwork, SvgCssSize, SvgElement, SvgLayer, SvgRefusal, SvgUnsupported, WalkOptions,
    parse_color, walk_editable_svg, walk_editable_svg_sized, walk_editable_svg_with,
    written_value_reads,
};
pub use geometry_edit::{SvgGeometryEdit, edit_geometry, svg_number, viewport_transform};
pub use gradient::{VectorGradient, VectorGradientStop};
use std::{f64::consts::FRAC_PI_2, str::FromStr};

use rive_compiler_core::{
    COMPILER_VERSION, DependencyReason, PUBLISHED_SCENE_FORMAT_MAJOR, PUBLISHED_SCENE_FORMAT_MINOR,
    RuntimeGraphCompileError, RuntimeGraphCompileReport, RuntimeGraphCompileSpec,
    RuntimeGraphDependencySpec, RuntimeGraphObjectSpec, RuntimeGraphPropertySpec,
    RuntimeGraphPropertyValueSpec, compile_runtime_graph_bundle,
    compile_runtime_graph_bundle_verified,
};
use roxmltree::Node;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use svgtypes::{Color, Paint, PathParser, PathSegment, PointsParser, Transform, ViewBox};
use thiserror::Error;

pub const SVG_TO_RIVE_LOWERER_VERSION: &str = "svg-to-rive.v11";

const TYPE_ARTBOARD: u16 = 1;
const TYPE_NODE: u16 = 2;
const TYPE_SHAPE: u16 = 3;
const TYPE_STRAIGHT_VERTEX: u16 = 5;
const TYPE_CUBIC_DETACHED_VERTEX: u16 = 6;
const TYPE_POINTS_PATH: u16 = 16;
const TYPE_SOLID_COLOR: u16 = 18;
const TYPE_FILL: u16 = 20;
const TYPE_BACKBOARD: u16 = 23;
const TYPE_STROKE: u16 = 24;

const PROP_COMPONENT_NAME: u16 = 4;
const PROP_LAYOUT_WIDTH: u16 = 7;
const PROP_LAYOUT_HEIGHT: u16 = 8;
const PROP_PATH_FLAGS: u16 = 128;
const PROP_PATH_IS_HOLE: u16 = 770;
const PROP_VERTEX_X: u16 = 24;
const PROP_VERTEX_Y: u16 = 25;
const PROP_POINTS_PATH_IS_CLOSED: u16 = 32;
const PROP_COLOR_VALUE: u16 = 37;
const PROP_FILL_RULE: u16 = 40;
const PROP_STROKE_THICKNESS: u16 = 47;
const PROP_STROKE_CAP: u16 = 48;
const PROP_STROKE_JOIN: u16 = 49;
const PROP_CUBIC_DETACHED_IN_ROTATION: u16 = 84;
const PROP_CUBIC_DETACHED_IN_DISTANCE: u16 = 85;
const PROP_CUBIC_DETACHED_OUT_ROTATION: u16 = 86;
const PROP_CUBIC_DETACHED_OUT_DISTANCE: u16 = 87;

const DEFAULT_FILL_RULE_NON_ZERO: u32 = 0;
const FILL_RULE_EVEN_ODD: u32 = 1;
const DEFAULT_CURRENT_COLOR: u32 = 0xff00_0000;
const DEFAULT_MAX_OBJECTS: usize = 8192;
const DEFAULT_MAX_VERTICES: usize = 4096;
const CIRCLE_KAPPA: f64 = 0.552_284_749_830_793_6;
const TWO_PI: f64 = std::f64::consts::PI * 2.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvgToRiveOptions {
    #[serde(default = "default_artboard_name")]
    pub artboard_name: String,
    #[serde(default = "default_current_color")]
    pub current_color: u32,
    #[serde(default = "default_max_objects")]
    pub max_objects: usize,
    #[serde(default = "default_max_vertices")]
    pub max_vertices: usize,
    #[serde(default = "default_verify_roundtrip")]
    pub verify_roundtrip: bool,
}

impl Default for SvgToRiveOptions {
    fn default() -> Self {
        Self {
            artboard_name: default_artboard_name(),
            current_color: default_current_color(),
            max_objects: default_max_objects(),
            max_vertices: default_max_vertices(),
            verify_roundtrip: default_verify_roundtrip(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvgToRiveOutput {
    pub riv_bytes: Vec<u8>,
    pub report: RuntimeGraphCompileReport,
    pub metadata: SvgToRiveMetadata,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvgRuntimeGraph {
    pub spec: RuntimeGraphCompileSpec,
    pub metadata: SvgToRiveMetadata,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvgToRiveMetadata {
    pub schema: String,
    pub cache_key: String,
    pub source_sha256: String,
    pub lowerer_version: String,
    pub compiler_version: String,
    pub artboard_name: String,
    pub view_box: SvgViewBox,
    pub object_count: usize,
    pub shape_count: usize,
    pub vertex_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvgViewBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Error)]
pub enum SvgToRiveError {
    #[error("svg markup is empty")]
    Empty,
    #[error("svg xml could not be parsed")]
    Xml,
    #[error("svg root element was not found")]
    MissingSvg,
    #[error("svg viewBox/width/height is invalid")]
    InvalidViewBox,
    #[error("svg contains an unsupported element or effect")]
    UnsupportedElement,
    #[error("svg contains unsupported paint")]
    UnsupportedPaint,
    #[error("unsupported SVG {feature} on <{element}> at {line}:{column}{advice}", advice = unsupported_advice(.feature))]
    UnsupportedFeature {
        element: String,
        feature: &'static str,
        line: u32,
        column: u32,
    },
    #[error("svg path data is invalid")]
    InvalidPath,
    #[error("svg transform is invalid")]
    InvalidTransform,
    #[error("{kind} limit exceeded: {actual} > {max}")]
    LimitExceeded {
        kind: &'static str,
        actual: usize,
        max: usize,
    },
    #[error(transparent)]
    Compile(#[from] RuntimeGraphCompileError),
}

pub fn compile_svg_to_rive(
    svg_markup: &str,
    options: SvgToRiveOptions,
) -> Result<SvgToRiveOutput, SvgToRiveError> {
    let graph = lower_svg_to_runtime_graph(svg_markup, options.clone())?;
    let compiled = if options.verify_roundtrip {
        compile_runtime_graph_bundle_verified(&graph.spec)?
    } else {
        compile_runtime_graph_bundle(&graph.spec)?
    };
    Ok(SvgToRiveOutput {
        riv_bytes: compiled.riv_bytes,
        report: compiled.report,
        metadata: graph.metadata,
    })
}

pub fn lower_svg_to_runtime_graph(
    svg_markup: &str,
    options: SvgToRiveOptions,
) -> Result<SvgRuntimeGraph, SvgToRiveError> {
    let icon = parse_vector_icon(svg_markup, options.current_color)?;
    if icon.shapes.is_empty() {
        return Err(SvgToRiveError::UnsupportedElement);
    }

    let source_sha256 = sha256_hex(svg_markup.as_bytes());
    let artboard_name = sanitize_artboard_name(&options.artboard_name);
    let mut objects = base_scene_objects(&artboard_name, icon.view_box);
    let mut vertex_count = 0usize;
    append_icon_objects(&mut objects, &icon, &mut vertex_count);

    if vertex_count > options.max_vertices {
        return Err(SvgToRiveError::LimitExceeded {
            kind: "vertex",
            actual: vertex_count,
            max: options.max_vertices,
        });
    }
    if objects.len() > options.max_objects {
        return Err(SvgToRiveError::LimitExceeded {
            kind: "object",
            actual: objects.len(),
            max: options.max_objects,
        });
    }

    if objects.iter().any(|object| object.type_key == 42) {
        let spec = RuntimeGraphCompileSpec {
            objects: objects.clone(),
            ..Default::default()
        };
        let ids = rive_compiler_core::runtime_graph_artboard_local_object_ids_by_object_key(&spec)?;
        for object in objects.iter_mut().filter(|object| object.type_key == 42) {
            let source = object
                .dependencies
                .iter()
                .find(|d| d.reason == DependencyReason::ExplicitReference)
                .expect("clip has a source");
            object
                .properties
                .push(uint_property(92, ids[&source.target_key]));
        }
    }
    let metadata = SvgToRiveMetadata {
        schema: "nuxie.svg-to-rive.metadata.v1".to_string(),
        cache_key: svg_cache_key(&source_sha256, &options, &artboard_name),
        source_sha256,
        lowerer_version: SVG_TO_RIVE_LOWERER_VERSION.to_string(),
        compiler_version: COMPILER_VERSION.to_string(),
        artboard_name,
        view_box: icon.view_box,
        object_count: objects.len(),
        shape_count: icon.shapes.len(),
        vertex_count,
    };

    Ok(SvgRuntimeGraph {
        spec: RuntimeGraphCompileSpec {
            major_version: PUBLISHED_SCENE_FORMAT_MAJOR,
            minor_version: PUBLISHED_SCENE_FORMAT_MINOR,
            file_id: 1,
            objects,
            animation_target_bindings: Vec::new(),
        },
        metadata,
    })
}

fn base_scene_objects(artboard_name: &str, view_box: SvgViewBox) -> Vec<RuntimeGraphObjectSpec> {
    vec![
        RuntimeGraphObjectSpec {
            object_key: "backboard".to_string(),
            stable_sort_key: "000_backboard".to_string(),
            type_key: TYPE_BACKBOARD,
            properties: Vec::new(),
            dependencies: Vec::new(),
        },
        RuntimeGraphObjectSpec {
            object_key: "artboard_icon".to_string(),
            stable_sort_key: "100_artboard_icon".to_string(),
            type_key: TYPE_ARTBOARD,
            properties: vec![
                string_property(PROP_COMPONENT_NAME, artboard_name),
                double_property(PROP_LAYOUT_WIDTH, view_box.width),
                double_property(PROP_LAYOUT_HEIGHT, view_box.height),
            ],
            dependencies: vec![parent_dependency("backboard")],
        },
    ]
}

fn append_icon_objects(
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    icon: &VectorIcon,
    vertex_count: &mut usize,
) {
    let root_key = "icon_root".to_string();
    objects.push(RuntimeGraphObjectSpec {
        object_key: root_key.clone(),
        stable_sort_key: "200_icon_root".to_string(),
        type_key: TYPE_NODE,
        properties: Vec::new(),
        dependencies: vec![parent_dependency("artboard_icon")],
    });

    for (shape_index, shape) in icon.shapes.iter().enumerate() {
        let shape_paint_order = icon.shapes.len().saturating_sub(shape_index + 1);
        let shape_key = format!("icon_shape/{shape_index}");
        objects.push(RuntimeGraphObjectSpec {
            object_key: shape_key.clone(),
            stable_sort_key: format!("300_shape_{shape_paint_order:04}_{shape_index:04}"),
            type_key: TYPE_SHAPE,
            properties: Vec::new(),
            dependencies: vec![parent_dependency(&root_key)],
        });

        for (contour_index, contour) in shape.contours.iter().enumerate() {
            let path_key = format!("icon_path/{shape_index}/{contour_index}");
            objects.push(RuntimeGraphObjectSpec {
                object_key: path_key.clone(),
                stable_sort_key: format!("400_path_{shape_index:04}_{contour_index:04}"),
                type_key: TYPE_POINTS_PATH,
                properties: {
                    let mut properties = Vec::new();
                    if contour.closed {
                        properties.push(bool_property(PROP_POINTS_PATH_IS_CLOSED, true));
                    }
                    if contour.path_flags != 0 {
                        properties.push(uint_property(PROP_PATH_FLAGS, contour.path_flags));
                    }
                    if contour.is_hole {
                        properties.push(bool_property(PROP_PATH_IS_HOLE, true));
                    }
                    properties
                },
                dependencies: vec![parent_dependency(&shape_key)],
            });

            for (vertex_index, vertex) in contour.vertices.iter().enumerate() {
                *vertex_count += 1;
                objects.push(RuntimeGraphObjectSpec {
                    object_key: format!("icon_vertex/{shape_index}/{contour_index}/{vertex_index}"),
                    stable_sort_key: format!(
                        "500_vertex_{shape_index:04}_{contour_index:04}_{vertex_index:04}"
                    ),
                    type_key: vertex_type_key(vertex),
                    properties: vertex_properties(vertex),
                    dependencies: vec![parent_dependency(&path_key)],
                });
            }
        }

        for (clip_index, clip) in shape.clips.iter().enumerate() {
            let source = format!("icon_clip_source/{shape_index}/{clip_index}");
            objects.push(RuntimeGraphObjectSpec {
                object_key: source.clone(),
                stable_sort_key: format!("310_clip_source_{shape_index:04}_{clip_index:04}"),
                type_key: TYPE_SHAPE,
                properties: Vec::new(),
                dependencies: vec![parent_dependency(&root_key)],
            });
            for (contour_index, contour) in clip.contours.iter().enumerate() {
                let path = format!("{source}/path/{contour_index}");
                objects.push(RuntimeGraphObjectSpec {
                    object_key: path.clone(),
                    stable_sort_key: format!(
                        "410_clip_path_{shape_index:04}_{clip_index:04}_{contour_index:04}"
                    ),
                    type_key: TYPE_POINTS_PATH,
                    properties: vec![bool_property(PROP_POINTS_PATH_IS_CLOSED, contour.closed)],
                    dependencies: vec![parent_dependency(&source)],
                });
                for (i, vertex) in contour.vertices.iter().enumerate() {
                    *vertex_count += 1;
                    objects.push(RuntimeGraphObjectSpec{object_key:format!("{path}/vertex/{i}"),stable_sort_key:format!("510_clip_vertex_{shape_index:04}_{clip_index:04}_{contour_index:04}_{i:04}"),type_key:vertex_type_key(vertex),properties:vertex_properties(vertex),dependencies:vec![parent_dependency(&path)]});
                }
            }
            objects.push(RuntimeGraphObjectSpec {
                object_key: format!("icon_clip/{shape_index}/{clip_index}"),
                stable_sort_key: format!("950_clip_{shape_index:04}_{clip_index:04}"),
                type_key: 42,
                properties: vec![uint_property(93, clip.fill_rule)],
                dependencies: vec![
                    parent_dependency(&shape_key),
                    RuntimeGraphDependencySpec {
                        target_key: source,
                        reason: DependencyReason::ExplicitReference,
                    },
                ],
            });
        }

        if let Some(fill) = shape.fill {
            let fill_key = format!("icon_fill/{shape_index}");
            objects.push(RuntimeGraphObjectSpec {
                object_key: fill_key.clone(),
                stable_sort_key: format!("600_fill_{shape_index:04}"),
                type_key: TYPE_FILL,
                properties: {
                    let mut properties = Vec::new();
                    if shape.fill_rule != DEFAULT_FILL_RULE_NON_ZERO {
                        properties.push(uint_property(PROP_FILL_RULE, shape.fill_rule));
                    }
                    properties
                },
                dependencies: vec![parent_dependency(&shape_key)],
            });
            if let Some(gradient) = &shape.fill_gradient {
                append_gradient(
                    objects,
                    gradient,
                    &fill_key,
                    &format!("icon_fill_color/{shape_index}"),
                    &format!("700_fill_color_{shape_index:04}"),
                );
            } else {
                objects.push(RuntimeGraphObjectSpec {
                    object_key: format!("icon_fill_color/{shape_index}"),
                    stable_sort_key: format!("700_fill_color_{shape_index:04}"),
                    type_key: TYPE_SOLID_COLOR,
                    properties: vec![color_property(PROP_COLOR_VALUE, fill.color)],
                    dependencies: vec![parent_dependency(&fill_key)],
                });
            }
        }

        if let Some(stroke) = shape.stroke {
            let stroke_parent = if let Some(contours) = &shape.stroke_contours {
                let stroke_shape = format!("icon_stroke_shape/{shape_index}");
                objects.push(RuntimeGraphObjectSpec {
                    object_key: stroke_shape.clone(),
                    stable_sort_key: format!("320_stroke_shape_{shape_index:04}"),
                    type_key: TYPE_SHAPE,
                    properties: Vec::new(),
                    dependencies: vec![parent_dependency(&shape_key)],
                });
                for (i, contour) in contours.iter().enumerate() {
                    let path = format!("{stroke_shape}/path/{i}");
                    objects.push(RuntimeGraphObjectSpec {
                        object_key: path.clone(),
                        stable_sort_key: format!("420_dash_path_{shape_index:04}_{i:04}"),
                        type_key: TYPE_POINTS_PATH,
                        properties: vec![bool_property(PROP_POINTS_PATH_IS_CLOSED, contour.closed)],
                        dependencies: vec![parent_dependency(&stroke_shape)],
                    });
                    for (j, vertex) in contour.vertices.iter().enumerate() {
                        *vertex_count += 1;
                        objects.push(RuntimeGraphObjectSpec {
                            object_key: format!("{path}/vertex/{j}"),
                            stable_sort_key: format!(
                                "520_dash_vertex_{shape_index:04}_{i:04}_{j:04}"
                            ),
                            type_key: vertex_type_key(vertex),
                            properties: vertex_properties(vertex),
                            dependencies: vec![parent_dependency(&path)],
                        });
                    }
                }
                stroke_shape
            } else {
                shape_key.clone()
            };
            let stroke_key = format!("icon_stroke/{shape_index}");
            objects.push(RuntimeGraphObjectSpec {
                object_key: stroke_key.clone(),
                stable_sort_key: format!("800_stroke_{shape_index:04}"),
                type_key: TYPE_STROKE,
                properties: {
                    let mut properties = Vec::new();
                    if (stroke.width - 1.0).abs() > f64::EPSILON {
                        properties.push(double_property(PROP_STROKE_THICKNESS, stroke.width));
                    }
                    if stroke.cap != 0 {
                        properties.push(uint_property(PROP_STROKE_CAP, stroke.cap));
                    }
                    if stroke.join != 0 {
                        properties.push(uint_property(PROP_STROKE_JOIN, stroke.join));
                    }
                    properties
                },
                dependencies: vec![parent_dependency(&stroke_parent)],
            });
            if let Some(gradient) = &shape.stroke_gradient {
                append_gradient(
                    objects,
                    gradient,
                    &stroke_key,
                    &format!("icon_stroke_color/{shape_index}"),
                    &format!("900_stroke_color_{shape_index:04}"),
                );
            } else {
                objects.push(RuntimeGraphObjectSpec {
                    object_key: format!("icon_stroke_color/{shape_index}"),
                    stable_sort_key: format!("900_stroke_color_{shape_index:04}"),
                    type_key: TYPE_SOLID_COLOR,
                    properties: vec![color_property(PROP_COLOR_VALUE, stroke.color)],
                    dependencies: vec![parent_dependency(&stroke_key)],
                });
            }
        }
    }
}

fn append_gradient(
    objects: &mut Vec<RuntimeGraphObjectSpec>,
    gradient: &VectorGradient,
    parent: &str,
    key: &str,
    sort: &str,
) {
    objects.push(RuntimeGraphObjectSpec {
        object_key: key.into(),
        stable_sort_key: sort.into(),
        type_key: if gradient.radial { 17 } else { 22 },
        properties: vec![
            double_property(42, gradient.start_x),
            double_property(33, gradient.start_y),
            double_property(34, gradient.end_x),
            double_property(35, gradient.end_y),
        ],
        dependencies: vec![parent_dependency(parent)],
    });
    for (i, stop) in gradient.stops.iter().enumerate() {
        objects.push(RuntimeGraphObjectSpec {
            object_key: format!("{key}/stop/{i}"),
            stable_sort_key: format!("{sort}_stop_{i:04}"),
            type_key: 19,
            properties: vec![
                color_property(38, stop.color),
                double_property(39, stop.position),
            ],
            dependencies: vec![parent_dependency(key)],
        });
    }
}

fn vertex_type_key(vertex: &VectorVertex) -> u16 {
    if vertex_has_cubic_handles(vertex) {
        TYPE_CUBIC_DETACHED_VERTEX
    } else {
        TYPE_STRAIGHT_VERTEX
    }
}

fn vertex_has_cubic_handles(vertex: &VectorVertex) -> bool {
    vertex.in_distance.abs() > f64::EPSILON || vertex.out_distance.abs() > f64::EPSILON
}

fn vertex_properties(vertex: &VectorVertex) -> Vec<RuntimeGraphPropertySpec> {
    let mut properties = vec![
        double_property(PROP_VERTEX_X, vertex.x),
        double_property(PROP_VERTEX_Y, vertex.y),
    ];
    if vertex_has_cubic_handles(vertex) {
        properties.extend([
            double_property(PROP_CUBIC_DETACHED_IN_ROTATION, vertex.in_rotation),
            double_property(PROP_CUBIC_DETACHED_IN_DISTANCE, vertex.in_distance),
            double_property(PROP_CUBIC_DETACHED_OUT_ROTATION, vertex.out_rotation),
            double_property(PROP_CUBIC_DETACHED_OUT_DISTANCE, vertex.out_distance),
        ]);
    }
    properties
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, Debug)]
struct CubicSegment {
    from: Point,
    control_a: Point,
    control_b: Point,
    to: Point,
}

#[derive(Clone, Copy, Debug)]
pub struct SvgTransform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}
type Matrix = SvgTransform;

impl Matrix {
    pub fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn translate(x: f64, y: f64) -> Self {
        Self {
            e: x,
            f: y,
            ..Self::identity()
        }
    }

    fn from_svg(transform: Transform) -> Self {
        Self {
            a: transform.a,
            b: transform.b,
            c: transform.c,
            d: transform.d,
            e: transform.e,
            f: transform.f,
        }
    }

    pub fn multiply(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    pub fn parse(value: &str) -> Result<Self, SvgToRiveError> {
        Transform::from_str(&held_numbers(value).text)
            .map(Self::from_svg)
            .map_err(|_| SvgToRiveError::InvalidTransform)
    }

    pub fn inverse(self) -> Result<Self, SvgToRiveError> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return Err(SvgToRiveError::InvalidTransform);
        }
        Ok(Self {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        })
    }

    pub fn point(self, x: f64, y: f64) -> (f64, f64) {
        let p = self.apply(Point { x, y });
        (p.x, p.y)
    }

    /// Only a similarity transform can be baked into vertices plus a scalar stroke.
    fn stroke_scale(self) -> Option<f64> {
        let scale = self
            .a
            .abs()
            .max(self.b.abs())
            .max(self.c.abs())
            .max(self.d.abs());
        // A scale past even what an `f64` holds is a stroke as wide as the
        // scene stores, held with the shape's other numbers in the walk.
        if scale.is_infinite() {
            return Some(scale);
        }
        if scale.is_nan() {
            return None;
        }
        if scale == 0.0 {
            return Some(0.0);
        }
        let [a, b, c, d] = [
            self.a / scale,
            self.b / scale,
            self.c / scale,
            self.d / scale,
        ];
        let x = a * a + b * b;
        let y = c * c + d * d;
        let tolerance = 1e-10 * x.max(y);
        if (x - y).abs() > tolerance || (a * c + b * d).abs() > tolerance {
            return None;
        }
        Some(scale * x.sqrt())
    }

    fn apply(self, point: Point) -> Point {
        Point {
            x: self.a * point.x + self.c * point.y + self.e,
            y: self.b * point.x + self.d * point.y + self.f,
        }
    }
}

/// Parsed SVG geometry for build-time consumers that draw directly, without
/// generating a runtime scene. Coordinates include SVG transforms and origin normalization.
#[derive(Clone, Debug)]
pub struct VectorIcon {
    pub view_box: SvgViewBox,
    pub shapes: Vec<VectorShape>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VectorShape {
    pub contours: Vec<VectorContour>,
    pub fill: Option<VectorPaint>,
    pub stroke: Option<VectorStroke>,
    pub fill_rule: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_gradient: Option<VectorGradient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_gradient: Option<VectorGradient>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<VectorClip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_contours: Option<Vec<VectorContour>>,
    /// The dashes [`Self::stroke_contours`] were cut by, as read. Never
    /// serialized, as [`Self::computed_stroke`] is not.
    #[serde(skip)]
    pub dash: Option<VectorDash>,
    /// The shape's `stroke` and `stroke-width` as they compute, each on
    /// its own, whether or not the two draw a stroke: [`Self::stroke`] is
    /// what is drawn. Never serialized: what a parse serializes is
    /// unchanged.
    #[serde(skip)]
    pub computed_stroke: ComputedStroke,
}

/// A dashed stroke's dashes as read, in the units its contours are drawn
/// in: the lengths of dash and gap, written twice over when an odd count
/// is written, as SVG repeats them; `stroke-dashoffset` as written, not
/// brought within the pattern; and how long each contour is
/// (`dashing::contour_length`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VectorDash {
    pub lengths: Vec<f64>,
    pub offset: f64,
    pub contour_lengths: Vec<f64>,
}

/// A shape's `stroke` and `stroke-width` as they compute, inherited as
/// each is ([`VectorShape::computed_stroke`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct ComputedStroke {
    /// The stroke's paint, at the shape's opacity and `stroke-opacity`;
    /// none for `stroke="none"`.
    pub paint: Option<VectorPaint>,
    /// The stroke's width as drawn, the shape's transform's scale of it
    /// included; none where that transform scales a stroke unevenly.
    pub width: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorClip {
    pub fill_rule: u32,
    pub contours: Vec<VectorContour>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VectorContour {
    pub closed: bool,
    pub is_hole: bool,
    pub path_flags: u32,
    pub vertices: Vec<VectorVertex>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct VectorVertex {
    pub x: f64,
    pub y: f64,
    pub in_rotation: f64,
    pub in_distance: f64,
    pub out_rotation: f64,
    pub out_distance: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct VectorPaint {
    pub color: u32,
    /// Whether the paint is the current color the parse was given: a
    /// `currentColor` paint whose `color` no element of the drawing sets
    /// to anything else. Its `color` is then that color at the paint's
    /// opacity, so a caller may draw it in another color at the same
    /// opacity. Never serialized: what a parse serializes is unchanged.
    #[serde(skip)]
    pub current_color: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct VectorStroke {
    pub color: u32,
    pub width: f64,
    pub cap: u32,
    pub join: u32,
    /// As [`VectorPaint::current_color`], for the stroke's paint.
    #[serde(skip)]
    pub current_color: bool,
}

#[derive(Clone, Copy, Debug)]
enum PaintValue {
    None,
    CurrentColor,
    Color(u32),
}

#[derive(Clone, Debug)]
struct SvgStyle {
    transform: Matrix,
    fill: PaintValue,
    stroke: PaintValue,
    color: u32,
    /// Whether `color` is still the current color the parse was given: no
    /// element above sets `color` to anything but `currentColor`.
    color_is_current: bool,
    opacity: f64,
    fill_opacity: f64,
    stroke_opacity: f64,
    stroke_width: f64,
    stroke_cap: u32,
    stroke_join: u32,
    fill_rule: u32,
    hidden: bool,
    clip_rule: u32,
    clip_path: Option<String>,
    mask: Option<String>,
    resources: Option<std::sync::Arc<SvgStyle>>,
    /// Held shared, so a node beneath the one that writes them copies a
    /// pointer, not the text.
    dash_array: Option<std::sync::Arc<str>>,
    dash_offset: std::sync::Arc<str>,
    gradients: std::sync::Arc<gradient::Library>,
    stylesheet: std::sync::Arc<stylesheet::Stylesheet>,
    fill_server: Option<String>,
    stroke_server: Option<String>,
    normalize: Matrix,
    viewport_width: f64,
    viewport_height: f64,
    /// Whether the walk holds the drawing to its inherited caps: depth,
    /// work, a path's contours and vertices, and the viewport's size
    /// ([`WalkOptions::capped`]).
    capped: bool,
    /// Whether a shape that draws nothing is kept ([`WalkOptions::keeps_empty`]).
    keeps_empty: bool,
    /// Whether dashes are read and not cut ([`WalkOptions::dashes_uncut`]).
    dashes_uncut: bool,
    /// The work the walk may still do beyond reading what is written
    /// once, when it is not capped ([`WalkOptions::work`]).
    work: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl SvgStyle {
    fn root(current_color: u32) -> Self {
        Self {
            transform: Matrix::identity(),
            fill: PaintValue::Color(0xff00_0000),
            stroke: PaintValue::None,
            color: current_color,
            color_is_current: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            stroke_cap: 0,
            stroke_join: 0,
            fill_rule: DEFAULT_FILL_RULE_NON_ZERO,
            hidden: false,
            clip_rule: 0,
            clip_path: None,
            mask: None,
            resources: None,
            dash_array: None,
            dash_offset: std::sync::Arc::from("0"),
            gradients: Default::default(),
            stylesheet: Default::default(),
            fill_server: None,
            stroke_server: None,
            normalize: Matrix::identity(),
            viewport_width: 0.0,
            viewport_height: 0.0,
            capped: true,
            keeps_empty: false,
            dashes_uncut: false,
            work: Default::default(),
        }
    }
}

/// Whether SVG reads `text` as a `transform` list, its numbers held
/// ([`held_numbers`]).
pub fn transform_reads(text: &str) -> bool {
    held_numbers(text).text.parse::<Transform>().is_ok()
}

/// Where path data `d` stops reading, in characters from its start: the
/// first command or number its reader cannot read, or `d`'s length when
/// it ends before a command's numbers do. None when the whole of it reads.
/// Its numbers are held first ([`held_path_numbers`]), so a number past what
/// the scene holds reads; the place is in `d` as written.
pub fn path_data_error(d: &str) -> Option<usize> {
    let held = held_path_numbers(d);
    for segment in PathParser::from(held.text.as_str()) {
        let Err(error) = segment else { continue };
        let length = d.chars().count();
        // The reader counts a place from 1.
        let at = match error {
            svgtypes::Error::UnexpectedEndOfStream => return Some(length),
            svgtypes::Error::UnexpectedData(at)
            | svgtypes::Error::InvalidNumber(at)
            | svgtypes::Error::InvalidChar(_, at)
            | svgtypes::Error::InvalidString(_, at) => at.saturating_sub(1),
            _ => 0,
        };
        return Some(held.written_at(at).min(length));
    }
    None
}

/// The commands of path data `d`, one letter each in upper case, a
/// command its numbers repeat counted again, as SVG reads `L1 1 2 2` as
/// two lines and the numbers after `M` as lines: the form path data
/// interpolates by, which takes two paths of the same commands in the
/// same order, absolute or relative. None when `d` does not read
/// ([`path_data_error`]).
pub fn path_commands(d: &str) -> Option<Vec<char>> {
    let held = held_path_numbers(d);
    let mut commands = Vec::new();
    for segment in PathParser::from(held.text.as_str()) {
        commands.push(match segment.ok()? {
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
        });
    }
    Some(commands)
}

pub fn parse_vector_icon(markup: &str, current_color: u32) -> Result<VectorIcon, SvgToRiveError> {
    if markup.trim().is_empty() {
        return Err(SvgToRiveError::Empty);
    }
    let document = roxmltree::Document::parse(markup).map_err(|_| SvgToRiveError::Xml)?;
    let root = document
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == "svg")
        .ok_or(SvgToRiveError::MissingSvg)?;
    if root.descendants().any(|n| {
        n.is_element()
            && (matches!(
                n.tag_name().name(),
                "use" | "symbol" | "style" | "clipPath" | "mask"
            ) || (matches!(n.tag_name().name(), "g" | "svg")
                && n.attribute("opacity").is_some_and(|v| {
                    let alpha = parse_opacity(v);
                    alpha > 0.0 && alpha < 1.0
                }))
                || n.attributes().any(|a| {
                    matches!(a.name(), "clip-path" | "mask")
                        || (a.name() == "style"
                            && (a.value().contains("clip-path") || a.value().contains("mask")))
                }))
    }) {
        let artwork = walk_editable_svg(root, current_color)?;
        fn flatten(layers: Vec<SvgLayer<Node<'_, '_>>>, shapes: &mut Vec<VectorShape>) {
            for layer in layers {
                if let Some(shape) = layer.shape {
                    shapes.push(shape);
                }
                flatten(layer.children, shapes);
            }
        }
        let mut shapes = Vec::new();
        flatten(artwork.layers, &mut shapes);
        return Ok(VectorIcon {
            view_box: SvgViewBox {
                x: 0.0,
                y: 0.0,
                width: artwork.width,
                height: artwork.height,
            },
            shapes,
        });
    }
    let view_box = parse_svg_view_box(root)?;
    let normalize = Matrix::translate(-view_box.x, -view_box.y);
    let mut base = SvgStyle::root(current_color);
    base.stylesheet = stylesheet::collect(root, true)?;
    base.gradients = gradient::collect(root, true)?;
    base.normalize = normalize;
    base.viewport_width = view_box.width;
    base.viewport_height = view_box.height;
    let mut root_style = derive_style(root, &base, true, false, false)?;
    root_style.resources = Some(std::sync::Arc::new(root_style.clone()));
    validate_container_opacity(root, &root_style)?;
    let mut shapes = Vec::new();
    if root_style.hidden || root_style.opacity == 0.0 {
        return Ok(VectorIcon { view_box, shapes });
    }
    for child in root.children().filter(Node::is_element) {
        collect_node_shapes(child, &root_style, normalize, &mut shapes)?;
    }
    Ok(VectorIcon { view_box, shapes })
}

fn collect_node_shapes(
    node: Node<'_, '_>,
    parent_style: &SvgStyle,
    normalize: Matrix,
    shapes: &mut Vec<VectorShape>,
) -> Result<(), SvgToRiveError> {
    let name = node.tag_name().name();
    if matches!(
        name,
        "title" | "desc" | "metadata" | "defs" | "linearGradient" | "radialGradient"
    ) {
        return Ok(());
    }
    if name == "style" {
        return node
            .text()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|_| Err(unsupported(node, "stylesheet")))
            .unwrap_or(Ok(()));
    }

    let style = derive_style(node, parent_style, false, false, false)?;
    if style.hidden || style.opacity == 0.0 {
        return Ok(());
    }

    match name {
        "g" | "a" => {
            validate_container_opacity(node, &style)?;
            for child in node.children().filter(Node::is_element) {
                collect_node_shapes(child, &style, normalize, shapes)?;
            }
        }
        "path" => {
            let d = node.attribute("d").unwrap_or("").trim();
            if !d.is_empty() {
                push_painted_shape(
                    shapes,
                    parse_path_contours(d, normalize.multiply(style.transform))?,
                    &style,
                    node,
                )?;
            }
        }
        "rect" => {
            push_painted_shape(
                shapes,
                rect_contours(node, normalize.multiply(style.transform), &style),
                &style,
                node,
            )?;
        }
        "circle" => {
            push_painted_shape(
                shapes,
                ellipse_contours(node, true, normalize.multiply(style.transform), &style),
                &style,
                node,
            )?;
        }
        "ellipse" => {
            push_painted_shape(
                shapes,
                ellipse_contours(node, false, normalize.multiply(style.transform), &style),
                &style,
                node,
            )?;
        }
        "line" => {
            push_painted_shape(
                shapes,
                line_contours(node, normalize.multiply(style.transform), &style),
                &style,
                node,
            )?;
        }
        "polyline" => {
            push_painted_shape(
                shapes,
                points_contours(node, false, normalize.multiply(style.transform)),
                &style,
                node,
            )?;
        }
        "polygon" => {
            push_painted_shape(
                shapes,
                points_contours(node, true, normalize.multiply(style.transform)),
                &style,
                node,
            )?;
        }
        _ => return Err(unsupported(node, "element")),
    }

    Ok(())
}

fn push_painted_shape(
    shapes: &mut Vec<VectorShape>,
    contours: Vec<VectorContour>,
    style: &SvgStyle,
    node: Node<'_, '_>,
) -> Result<(), SvgToRiveError> {
    Ok(push_painted_shape_with_policy(
        shapes, contours, style, node, true,
    )?)
}

fn push_painted_shape_with_policy<'a, N: SvgElement<'a>>(
    shapes: &mut Vec<VectorShape>,
    contours: Vec<VectorContour>,
    style: &SvgStyle,
    node: N,
    split_open_strokes: bool,
) -> Result<(), SvgRefusal<'a, N>> {
    if contours.is_empty() {
        return Ok(());
    }
    let fill = paint_to_vector_paint(
        style.fill,
        style.color,
        style.color_is_current,
        style.opacity * style.fill_opacity,
    );
    let has_stroke = !matches!(style.stroke, PaintValue::None) && style.stroke_width > 0.0;
    let stroke_width = if has_stroke {
        style.stroke_width
            * style
                .transform
                .stroke_scale()
                .ok_or_else(|| refuse(node, None, SvgUnsupported::NonuniformStroke))?
    } else {
        0.0
    };
    let computed_stroke = ComputedStroke {
        paint: paint_to_vector_paint(
            style.stroke,
            style.color,
            style.color_is_current,
            style.opacity * style.stroke_opacity,
        ),
        width: style
            .transform
            .stroke_scale()
            .map(|scale| style.stroke_width * scale),
    };
    let stroke = computed_stroke
        .paint
        .filter(|_| stroke_width > 0.0)
        .map(|paint| VectorStroke {
            color: paint.color,
            width: stroke_width,
            cap: style.stroke_cap,
            join: style.stroke_join,
            current_color: paint.current_color,
        });
    if fill.is_none() && stroke.is_none() && !node.retains_unpainted() {
        return Ok(());
    }
    if style.opacity < 1.0 && fill.is_some() && stroke.is_some() {
        return Err(refuse(
            node,
            Some("opacity"),
            SvgUnsupported::OpacityWithFillAndStroke,
        ));
    }
    let mut contours =
        if split_open_strokes && style.dash_array.is_none() && fill.is_none() && stroke.is_some() {
            split_stroke_only_open_straight_contours(contours)
        } else {
            contours
        };
    if fill.is_some() && stroke.is_none() {
        close_fill_only_contours(&mut contours);
    }
    let fill_gradient = style
        .fill_server
        .as_ref()
        .filter(|_| fill.is_some())
        .map(|id| {
            style.gradients.resolve(
                id,
                node,
                "fill",
                &contours,
                style,
                style.opacity * style.fill_opacity,
            )
        })
        .transpose()?;
    let stroke_gradient = style
        .stroke_server
        .as_ref()
        .filter(|_| stroke.is_some())
        .map(|id| {
            style.gradients.resolve(
                id,
                node,
                "stroke",
                &contours,
                style,
                style.opacity * style.stroke_opacity,
            )
        })
        .transpose()?;
    let dash_scale = style.transform.stroke_scale().unwrap_or(1.0) * style.normalize.a;
    let dash_viewport =
        (style.viewport_width.powi(2) + style.viewport_height.powi(2)).sqrt() / 2.0_f64.sqrt();
    let stroke_contours = if let (Some(pattern), Some(_)) = (&style.dash_array, stroke) {
        dashing::contours(
            &contours,
            pattern,
            &style.dash_offset,
            dash_scale,
            dash_viewport,
            style.stroke_cap,
            (!style.capped).then_some(&*style.work),
            style.dashes_uncut,
            node,
        )?
    } else {
        None
    };
    let dash = match (&stroke_contours, &style.dash_array) {
        (Some(_), Some(pattern)) => dashing::resolved(
            &contours,
            pattern,
            &style.dash_offset,
            dash_scale,
            dash_viewport,
        ),
        _ => None,
    };
    shapes.push(VectorShape {
        dash,
        stroke_contours,
        fill_gradient,
        stroke_gradient,
        clips: Vec::new(),
        contours,
        fill,
        stroke,
        fill_rule: style.fill_rule,
        computed_stroke,
    });
    Ok(())
}

fn split_stroke_only_open_straight_contours(contours: Vec<VectorContour>) -> Vec<VectorContour> {
    contours
        .into_iter()
        .flat_map(|contour| {
            if contour.closed
                || contour.vertices.len() <= 2
                || contour.vertices.iter().any(vertex_has_cubic_handles)
            {
                return vec![contour];
            }
            contour
                .vertices
                .windows(2)
                .map(|vertices| VectorContour {
                    closed: false,
                    vertices: vertices.to_vec(),
                    ..VectorContour::default()
                })
                .collect()
        })
        .collect()
}

fn close_fill_only_contours(contours: &mut [VectorContour]) {
    for contour in contours {
        if contour.vertices.len() >= 2 {
            contour.closed = true;
        }
    }
}

fn unsupported(node: Node<'_, '_>, feature: &'static str) -> SvgToRiveError {
    let pos = node.document().text_pos_at(node.range().start);
    SvgToRiveError::UnsupportedFeature {
        element: node.tag_name().name().to_owned(),
        feature,
        line: pos.row,
        column: pos.col,
    }
}

fn validate_container_opacity<'a, N: SvgElement<'a>>(
    node: N,
    style: &SvgStyle,
) -> Result<(), SvgRefusal<'a, N>> {
    if style.opacity > 0.0 && style.opacity < 1.0 && !style.hidden {
        return Err(refuse(node, Some("opacity"), SvgUnsupported::GroupOpacity));
    }
    Ok(())
}

/// `root` says `node` is the outer `<svg>`, whose placement the HTML
/// compiler owns; `sizes` says the caller resolved its CSS size too
/// ([`SvgCssSize`]), which is then not the drawing's either; `css_color`
/// says a stylesheet rule of the caller's set the root's `color`, which
/// the parent style already holds. That rule wins over the root's `color`
/// attribute, as in a browser's cascade. The root's own `style` or a rule
/// of the drawing's own stylesheet setting it too is refused, so the color
/// has one owner and no cross-sheet specificity or `inherit` to resolve.
fn derive_style<'a, N: SvgElement<'a>>(
    node: N,
    parent: &SvgStyle,
    root: bool,
    sizes: bool,
    css_color: bool,
) -> Result<SvgStyle, SvgRefusal<'a, N>> {
    let mut style = parent.clone();
    style.clip_path = None;
    style.mask = None;
    let mut inline_style = parent.stylesheet.matching(node);
    let css_color = root && css_color;
    if css_color && inline_style.iter().any(|(name, _)| *name == "color") {
        return Err(refuse(
            node,
            None,
            SvgUnsupported::Paint(
                "the <svg>'s color is set both by the Frame's CSS and by the drawing's own <style>; set it in one of them",
            ),
        ));
    }
    let own_style = parse_inline_style(
        node.attr("style")
            .filter(|value| !(root && canvas::placement_style(value, sizes))),
    );
    if css_color && own_style.iter().any(|(name, _)| *name == "color") {
        return Err(refuse(
            node,
            Some("style"),
            SvgUnsupported::Paint(
                "the <svg>'s color is set both by the Frame's CSS and by its own style; set it in one of them",
            ),
        ));
    }
    inline_style.extend(own_style);
    validate_style_values(node, &inline_style)?;

    if let Some(value) = presentation_value(node, &inline_style, "display") {
        if value.trim() == "none" {
            style.hidden = true;
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "visibility") {
        if matches!(value.trim(), "hidden" | "collapse") {
            style.hidden = true;
        }
    }
    for &feature in UNSUPPORTED_EFFECT_ATTRIBUTES {
        if presentation_value(node, &inline_style, feature).is_some_and(|v| v.trim() != "none") {
            return Err(refuse(node, Some(feature), SvgUnsupported::Effect(feature)));
        }
    }
    for name in ["clip-path", "mask"] {
        if let Some(value) =
            presentation_value(node, &inline_style, name).filter(|v| v.trim() != "none")
        {
            let reference = gradient::local_reference(value)
                .ok_or_else(|| refuse(node, Some(name), SvgUnsupported::Effect(name)))?;
            if name == "clip-path" {
                style.clip_path = Some(reference);
            } else {
                style.mask = Some(reference);
            }
        }
    }
    if let Some(value) =
        presentation_value(node, &inline_style, "clip-rule").filter(|v| !is_inherit(v))
    {
        style.clip_rule = if value == "evenodd" { 1 } else { 0 };
    }
    if let Some(value) = presentation_value(node, &inline_style, "transform") {
        let transform = Transform::from_str(&held_numbers(value).text)
            .map_err(|_| refuse(node, Some("transform"), SvgUnsupported::Transform))?;
        let transform = Matrix::from_svg(transform);
        style.transform = parent.transform.multiply(transform);
    }
    if let Some(value) = presentation_value(node, &inline_style, "color").filter(|_| !css_color) {
        if !is_inherit(value) {
            style.color =
                parse_color_value(value, style.color).map_err(|_| paint(node, "color"))?;
            style.color_is_current &= value.trim() == "currentColor";
        }
    }
    // Object opacity is not inherited; explicit `inherit` requests the parent's value.
    style.opacity = presentation_value(node, &inline_style, "opacity")
        .map(|value| {
            if is_inherit(value) {
                parent.opacity
            } else {
                parse_opacity(value)
            }
        })
        .unwrap_or(1.0);
    if let Some(value) = presentation_value(node, &inline_style, "fill-opacity") {
        if !is_inherit(value) {
            style.fill_opacity = parse_opacity(value);
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "stroke-opacity") {
        if !is_inherit(value) {
            style.stroke_opacity = parse_opacity(value);
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "fill") {
        if !is_inherit(value) {
            (style.fill_server, style.fill) = read_paint(value).map_err(|_| paint(node, "fill"))?;
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "stroke") {
        if !is_inherit(value) {
            (style.stroke_server, style.stroke) =
                read_paint(value).map_err(|_| paint(node, "stroke"))?;
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "stroke-width") {
        if let Some(width) = parse_svg_length(
            value,
            (style.viewport_width.powi(2) + style.viewport_height.powi(2)).sqrt() / 2.0_f64.sqrt(),
        ) {
            style.stroke_width = width.max(0.0);
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "stroke-linecap") {
        if !is_inherit(value) {
            style.stroke_cap = match value.trim() {
                "round" => 1,
                "square" => 2,
                _ => 0,
            };
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "stroke-linejoin") {
        if !is_inherit(value) {
            style.stroke_join = match value.trim() {
                "round" => 1,
                "bevel" => 2,
                _ => 0,
            };
        }
    }
    if let Some(value) = presentation_value(node, &inline_style, "fill-rule") {
        if !is_inherit(value) {
            style.fill_rule = match value.trim() {
                "evenodd" => FILL_RULE_EVEN_ODD,
                _ => DEFAULT_FILL_RULE_NON_ZERO,
            };
        }
    }
    if let Some(value) =
        presentation_value(node, &inline_style, "stroke-dasharray").filter(|v| !is_inherit(v))
    {
        if value.trim() != "none" {
            let lengths = dash_lengths(value);
            if lengths.is_none_or(|count| parent.capped && count > 4096) {
                return Err(refuse(
                    node,
                    Some("stroke-dasharray"),
                    SvgUnsupported::DashArray,
                ));
            }
        }
        style.dash_array = (value.trim() != "none").then(|| std::sync::Arc::from(value));
    }
    if let Some(value) =
        presentation_value(node, &inline_style, "stroke-dashoffset").filter(|v| !is_inherit(v))
    {
        style.dash_offset = std::sync::Arc::from(value);
    }
    if let Some(value) =
        presentation_value(node, &inline_style, "stroke-miterlimit").filter(|v| !is_inherit(v))
    {
        if !miter_limit_reads(value) {
            return Err(refuse(
                node,
                Some("stroke-miterlimit"),
                SvgUnsupported::Paint(
                    "Rive uses a miter limit of 4; set stroke-miterlimit to 4 or outline the stroke before export",
                ),
            ));
        }
    }
    Ok(style)
}

/// A path's points in the order its `d` writes them: one for each command
/// but a close, an arc's end included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathPointOrder {
    /// How many points `d` writes, those of a contour that draws nothing
    /// (a lone move) included.
    pub written: usize,
    /// For each contour the path draws, each of its points' place in that
    /// order. The points an arc adds on its way to its end share its end's.
    pub contours: Vec<Vec<usize>>,
}

/// Where each point of the contours a `<path>`'s `d` draws comes from in
/// what `d` writes, or `None` for a `d` that doesn't parse.
pub fn path_point_order(d: &str) -> Option<PathPointOrder> {
    parse_path_contours_in_order(d, Matrix::identity())
        .ok()
        .map(|(_, order)| order)
}

fn parse_path_contours(d: &str, transform: Matrix) -> Result<Vec<VectorContour>, SvgToRiveError> {
    parse_path_contours_in_order(d, transform).map(|(contours, _)| contours)
}

fn parse_path_contours_in_order(
    d: &str,
    transform: Matrix,
) -> Result<(Vec<VectorContour>, PathPointOrder), SvgToRiveError> {
    let mut contours = Vec::new();
    let mut contour: Option<VectorContour> = None;
    let mut current = Point { x: 0.0, y: 0.0 };
    let mut start = current;
    let mut last_cubic_control: Option<Point> = None;
    let mut last_quad_control: Option<Point> = None;
    let mut order = PathPointOrder::default();
    let mut contour_order: Vec<usize> = Vec::new();

    let held = held_path_numbers(d);
    for segment in PathParser::from(held.text.as_str()) {
        let segment = segment.map_err(|_| SvgToRiveError::InvalidPath)?;
        if matches!(segment, PathSegment::MoveTo { .. }) {
            let drawn = contours.len();
            finish_contour(&mut contours, contour.take());
            if contours.len() > drawn {
                order.contours.push(std::mem::take(&mut contour_order));
            }
            contour_order.clear();
        }
        let before = contour.as_ref().map_or(0, |c| c.vertices.len());
        let closes = matches!(segment, PathSegment::ClosePath { .. });
        match segment {
            PathSegment::MoveTo { abs, x, y } => {
                current = resolve_point(abs, current, x, y);
                start = current;
                contour = Some(VectorContour {
                    closed: false,
                    vertices: vec![vertex_at(transform.apply(current))],
                    ..VectorContour::default()
                });
                last_cubic_control = None;
                last_quad_control = None;
            }
            PathSegment::LineTo { abs, x, y } => {
                let next = resolve_point(abs, current, x, y);
                push_line_vertex(&mut contour, transform.apply(next));
                current = next;
                last_cubic_control = None;
                last_quad_control = None;
            }
            PathSegment::HorizontalLineTo { abs, x } => {
                let next = Point {
                    x: if abs { x } else { current.x + x },
                    y: current.y,
                };
                push_line_vertex(&mut contour, transform.apply(next));
                current = next;
                last_cubic_control = None;
                last_quad_control = None;
            }
            PathSegment::VerticalLineTo { abs, y } => {
                let next = Point {
                    x: current.x,
                    y: if abs { y } else { current.y + y },
                };
                push_line_vertex(&mut contour, transform.apply(next));
                current = next;
                last_cubic_control = None;
                last_quad_control = None;
            }
            PathSegment::CurveTo {
                abs,
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                let control_a = resolve_point(abs, current, x1, y1);
                let control_b = resolve_point(abs, current, x2, y2);
                let next = resolve_point(abs, current, x, y);
                push_cubic_vertex(
                    &mut contour,
                    transform.apply(current),
                    transform.apply(control_a),
                    transform.apply(control_b),
                    transform.apply(next),
                );
                current = next;
                last_cubic_control = Some(control_b);
                last_quad_control = None;
            }
            PathSegment::SmoothCurveTo { abs, x2, y2, x, y } => {
                let control_a = last_cubic_control
                    .map(|control| reflect_point(current, control))
                    .unwrap_or(current);
                let control_b = resolve_point(abs, current, x2, y2);
                let next = resolve_point(abs, current, x, y);
                push_cubic_vertex(
                    &mut contour,
                    transform.apply(current),
                    transform.apply(control_a),
                    transform.apply(control_b),
                    transform.apply(next),
                );
                current = next;
                last_cubic_control = Some(control_b);
                last_quad_control = None;
            }
            PathSegment::Quadratic { abs, x1, y1, x, y } => {
                let control = resolve_point(abs, current, x1, y1);
                let next = resolve_point(abs, current, x, y);
                push_quadratic_vertex(&mut contour, transform, current, control, next);
                current = next;
                last_quad_control = Some(control);
                last_cubic_control = None;
            }
            PathSegment::SmoothQuadratic { abs, x, y } => {
                let control = last_quad_control
                    .map(|control| reflect_point(current, control))
                    .unwrap_or(current);
                let next = resolve_point(abs, current, x, y);
                push_quadratic_vertex(&mut contour, transform, current, control, next);
                current = next;
                last_quad_control = Some(control);
                last_cubic_control = None;
            }
            PathSegment::EllipticalArc {
                abs,
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
            } => {
                let next = resolve_point(abs, current, x, y);
                for cubic in
                    arc_to_cubic_segments(current, next, rx, ry, x_axis_rotation, large_arc, sweep)
                {
                    push_cubic_vertex(
                        &mut contour,
                        transform.apply(cubic.from),
                        transform.apply(cubic.control_a),
                        transform.apply(cubic.control_b),
                        transform.apply(cubic.to),
                    );
                }
                current = next;
                last_cubic_control = None;
                last_quad_control = None;
            }
            PathSegment::ClosePath { .. } => {
                if let Some(open_contour) = contour.as_mut() {
                    open_contour.closed = true;
                }
                current = start;
                last_cubic_control = None;
                last_quad_control = None;
            }
        }
        if !closes {
            // The command's points: an arc's own on its way, then its end.
            let after = contour.as_ref().map_or(0, |c| c.vertices.len());
            contour_order.extend((before..after).map(|_| order.written));
            order.written += 1;
        }
    }
    let drawn = contours.len();
    finish_contour(&mut contours, contour);
    if contours.len() > drawn {
        order.contours.push(contour_order);
    }
    Ok((contours, order))
}

fn rect_contours<'a, N: SvgElement<'a>>(
    node: N,
    transform: Matrix,
    style: &SvgStyle,
) -> Vec<VectorContour> {
    let x = style.length(node, "x").unwrap_or(0.0);
    let y = style.length(node, "y").unwrap_or(0.0);
    let width = style.length(node, "width").unwrap_or(0.0);
    let height = style.length(node, "height").unwrap_or(0.0);
    if width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let rx = style
        .length(node, "rx")
        .or_else(|| style.length(node, "ry"))
        .unwrap_or(0.0)
        .clamp(0.0, width / 2.0);
    let ry = style
        .length(node, "ry")
        .or_else(|| style.length(node, "rx"))
        .unwrap_or(0.0)
        .clamp(0.0, height / 2.0);
    if rx <= 0.0 || ry <= 0.0 {
        return vec![closed_polygon(
            &[
                Point { x, y },
                Point { x: x + width, y },
                Point {
                    x: x + width,
                    y: y + height,
                },
                Point { x, y: y + height },
            ],
            transform,
        )];
    }

    let right = x + width;
    let bottom = y + height;
    let ox = rx * CIRCLE_KAPPA;
    let oy = ry * CIRCLE_KAPPA;
    let mut contour = VectorContour {
        closed: true,
        vertices: vec![vertex_at(transform.apply(Point { x: x + rx, y }))],
        ..VectorContour::default()
    };
    push_line_vertex_to_contour(&mut contour, transform.apply(Point { x: right - rx, y }));
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point { x: right - rx, y }),
        transform.apply(Point {
            x: right - rx + ox,
            y,
        }),
        transform.apply(Point {
            x: right,
            y: y + ry - oy,
        }),
        transform.apply(Point {
            x: right,
            y: y + ry,
        }),
    );
    push_line_vertex_to_contour(
        &mut contour,
        transform.apply(Point {
            x: right,
            y: bottom - ry,
        }),
    );
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point {
            x: right,
            y: bottom - ry,
        }),
        transform.apply(Point {
            x: right,
            y: bottom - ry + oy,
        }),
        transform.apply(Point {
            x: right - rx + ox,
            y: bottom,
        }),
        transform.apply(Point {
            x: right - rx,
            y: bottom,
        }),
    );
    push_line_vertex_to_contour(
        &mut contour,
        transform.apply(Point {
            x: x + rx,
            y: bottom,
        }),
    );
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point {
            x: x + rx,
            y: bottom,
        }),
        transform.apply(Point {
            x: x + rx - ox,
            y: bottom,
        }),
        transform.apply(Point {
            x,
            y: bottom - ry + oy,
        }),
        transform.apply(Point { x, y: bottom - ry }),
    );
    push_line_vertex_to_contour(&mut contour, transform.apply(Point { x, y: y + ry }));
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point { x, y: y + ry }),
        transform.apply(Point { x, y: y + ry - oy }),
        transform.apply(Point { x: x + rx - ox, y }),
        transform.apply(Point { x: x + rx, y }),
    );
    vec![contour]
}

fn ellipse_contours<'a, N: SvgElement<'a>>(
    node: N,
    circle: bool,
    transform: Matrix,
    style: &SvgStyle,
) -> Vec<VectorContour> {
    let cx = style.length(node, "cx").unwrap_or(0.0);
    let cy = style.length(node, "cy").unwrap_or(0.0);
    let rx = if circle {
        style.length(node, "r").unwrap_or(0.0)
    } else {
        style.length(node, "rx").unwrap_or(0.0)
    };
    let ry = if circle {
        rx
    } else {
        style.length(node, "ry").unwrap_or(0.0)
    };
    if rx <= 0.0 || ry <= 0.0 {
        return Vec::new();
    }

    let ox = rx * CIRCLE_KAPPA;
    let oy = ry * CIRCLE_KAPPA;
    let mut contour = VectorContour {
        closed: true,
        vertices: vec![vertex_at(transform.apply(Point { x: cx + rx, y: cy }))],
        ..VectorContour::default()
    };
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point { x: cx + rx, y: cy }),
        transform.apply(Point {
            x: cx + rx,
            y: cy + oy,
        }),
        transform.apply(Point {
            x: cx + ox,
            y: cy + ry,
        }),
        transform.apply(Point { x: cx, y: cy + ry }),
    );
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point { x: cx, y: cy + ry }),
        transform.apply(Point {
            x: cx - ox,
            y: cy + ry,
        }),
        transform.apply(Point {
            x: cx - rx,
            y: cy + oy,
        }),
        transform.apply(Point { x: cx - rx, y: cy }),
    );
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point { x: cx - rx, y: cy }),
        transform.apply(Point {
            x: cx - rx,
            y: cy - oy,
        }),
        transform.apply(Point {
            x: cx - ox,
            y: cy - ry,
        }),
        transform.apply(Point { x: cx, y: cy - ry }),
    );
    push_cubic_vertex_to_contour(
        &mut contour,
        transform.apply(Point { x: cx, y: cy - ry }),
        transform.apply(Point {
            x: cx + ox,
            y: cy - ry,
        }),
        transform.apply(Point {
            x: cx + rx,
            y: cy - oy,
        }),
        transform.apply(Point { x: cx + rx, y: cy }),
    );
    vec![contour]
}

fn line_contours<'a, N: SvgElement<'a>>(
    node: N,
    transform: Matrix,
    style: &SvgStyle,
) -> Vec<VectorContour> {
    let x1 = style.length(node, "x1").unwrap_or(0.0);
    let y1 = style.length(node, "y1").unwrap_or(0.0);
    let x2 = style.length(node, "x2").unwrap_or(0.0);
    let y2 = style.length(node, "y2").unwrap_or(0.0);
    vec![VectorContour {
        closed: false,
        vertices: vec![
            vertex_at(transform.apply(Point { x: x1, y: y1 })),
            vertex_at(transform.apply(Point { x: x2, y: y2 })),
        ],
        ..VectorContour::default()
    }]
}

fn points_contours<'a, N: SvgElement<'a>>(
    node: N,
    closed: bool,
    transform: Matrix,
) -> Vec<VectorContour> {
    let points = node.attr("points").unwrap_or("").trim();
    if points.is_empty() {
        return Vec::new();
    }
    let held = held_numbers(points);
    let vertices = PointsParser::from(held.text.as_str())
        .map(|(x, y)| vertex_at(transform.apply(Point { x, y })))
        .collect::<Vec<_>>();
    if vertices.len() < 2 {
        return Vec::new();
    }
    vec![VectorContour {
        closed,
        vertices,
        ..VectorContour::default()
    }]
}

fn closed_polygon(points: &[Point], transform: Matrix) -> VectorContour {
    VectorContour {
        closed: true,
        vertices: points
            .iter()
            .copied()
            .map(|point| vertex_at(transform.apply(point)))
            .collect(),
        ..VectorContour::default()
    }
}

fn finish_contour(contours: &mut Vec<VectorContour>, contour: Option<VectorContour>) {
    let Some(contour) = contour else {
        return;
    };
    if contour.vertices.len() >= 2 || (contour.closed && !contour.vertices.is_empty()) {
        contours.push(contour);
    }
}

fn push_line_vertex(contour: &mut Option<VectorContour>, point: Point) {
    let Some(contour) = contour.as_mut() else {
        return;
    };
    push_line_vertex_to_contour(contour, point);
}

fn push_line_vertex_to_contour(contour: &mut VectorContour, point: Point) {
    contour.vertices.push(vertex_at(point));
}

fn push_cubic_vertex(
    contour: &mut Option<VectorContour>,
    from: Point,
    control_a: Point,
    control_b: Point,
    to: Point,
) {
    let Some(contour) = contour.as_mut() else {
        return;
    };
    push_cubic_vertex_to_contour(contour, from, control_a, control_b, to);
}

fn push_cubic_vertex_to_contour(
    contour: &mut VectorContour,
    from: Point,
    control_a: Point,
    control_b: Point,
    to: Point,
) {
    if let Some(previous) = contour.vertices.last_mut() {
        let (rotation, distance) = handle_from_points(from, control_a);
        previous.out_rotation = rotation;
        previous.out_distance = distance;
    }
    let (in_rotation, in_distance) = handle_from_points(to, control_b);
    // Held with the shape's other numbers in the walk ([`vertex_at`]).
    contour.vertices.push(VectorVertex {
        x: to.x,
        y: to.y,
        in_rotation,
        in_distance,
        out_rotation: 0.0,
        out_distance: 0.0,
    });
}

fn push_quadratic_vertex(
    contour: &mut Option<VectorContour>,
    transform: Matrix,
    from: Point,
    control: Point,
    to: Point,
) {
    let control_a = Point {
        x: from.x + (control.x - from.x) * 2.0 / 3.0,
        y: from.y + (control.y - from.y) * 2.0 / 3.0,
    };
    let control_b = Point {
        x: to.x + (control.x - to.x) * 2.0 / 3.0,
        y: to.y + (control.y - to.y) * 2.0 / 3.0,
    };
    push_cubic_vertex(
        contour,
        transform.apply(from),
        transform.apply(control_a),
        transform.apply(control_b),
        transform.apply(to),
    );
}

fn arc_to_cubic_segments(
    from: Point,
    to: Point,
    rx: f64,
    ry: f64,
    x_axis_rotation: f64,
    large_arc: bool,
    sweep: bool,
) -> Vec<CubicSegment> {
    if approximately_equal_points(from, to) {
        return Vec::new();
    }

    let mut rx = rx.abs();
    let mut ry = ry.abs();
    if rx <= f64::EPSILON || ry <= f64::EPSILON {
        return vec![line_as_cubic(from, to)];
    }

    let phi = x_axis_rotation.to_radians();
    let cos_phi = phi.portable_cos();
    let sin_phi = phi.portable_sin();
    let dx = (from.x - to.x) / 2.0;
    let dy = (from.y - to.y) / 2.0;
    let x1_prime = cos_phi * dx + sin_phi * dy;
    let y1_prime = -sin_phi * dx + cos_phi * dy;

    let lambda = x1_prime.powi(2) / rx.powi(2) + y1_prime.powi(2) / ry.powi(2);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }

    let rx_sq = rx.powi(2);
    let ry_sq = ry.powi(2);
    let x1_prime_sq = x1_prime.powi(2);
    let y1_prime_sq = y1_prime.powi(2);
    let denominator = rx_sq * y1_prime_sq + ry_sq * x1_prime_sq;
    if denominator <= f64::EPSILON {
        return vec![line_as_cubic(from, to)];
    }

    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let center_scale = sign
        * ((rx_sq * ry_sq - rx_sq * y1_prime_sq - ry_sq * x1_prime_sq) / denominator)
            .max(0.0)
            .sqrt();
    let cx_prime = center_scale * rx * y1_prime / ry;
    let cy_prime = -center_scale * ry * x1_prime / rx;
    let center = Point {
        x: cos_phi * cx_prime - sin_phi * cy_prime + (from.x + to.x) / 2.0,
        y: sin_phi * cx_prime + cos_phi * cy_prime + (from.y + to.y) / 2.0,
    };

    let start_vector = Point {
        x: (x1_prime - cx_prime) / rx,
        y: (y1_prime - cy_prime) / ry,
    };
    let end_vector = Point {
        x: (-x1_prime - cx_prime) / rx,
        y: (-y1_prime - cy_prime) / ry,
    };
    let start_angle = angle_between(Point { x: 1.0, y: 0.0 }, start_vector);
    let mut delta_angle = angle_between(start_vector, end_vector);
    if !sweep && delta_angle > 0.0 {
        delta_angle -= TWO_PI;
    } else if sweep && delta_angle < 0.0 {
        delta_angle += TWO_PI;
    }

    let segment_count = (delta_angle.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
    let segment_delta = delta_angle / segment_count as f64;
    let mut cubics = Vec::with_capacity(segment_count);
    for segment_index in 0..segment_count {
        let theta_a = start_angle + segment_delta * segment_index as f64;
        let theta_b = theta_a + segment_delta;
        cubics.push(arc_segment_to_cubic(
            center, rx, ry, cos_phi, sin_phi, theta_a, theta_b,
        ));
    }
    if let Some(first) = cubics.first_mut() {
        first.from = from;
    }
    if let Some(last) = cubics.last_mut() {
        last.to = to;
    }
    cubics
}

fn arc_segment_to_cubic(
    center: Point,
    rx: f64,
    ry: f64,
    cos_phi: f64,
    sin_phi: f64,
    theta_a: f64,
    theta_b: f64,
) -> CubicSegment {
    let delta = theta_b - theta_a;
    let alpha = 4.0 / 3.0 * (delta / 4.0).portable_tan();
    let point_a = Point {
        x: theta_a.portable_cos(),
        y: theta_a.portable_sin(),
    };
    let point_b = Point {
        x: theta_b.portable_cos(),
        y: theta_b.portable_sin(),
    };
    let control_a = Point {
        x: point_a.x - alpha * point_a.y,
        y: point_a.y + alpha * point_a.x,
    };
    let control_b = Point {
        x: point_b.x + alpha * point_b.y,
        y: point_b.y - alpha * point_b.x,
    };

    CubicSegment {
        from: map_unit_arc_point(center, rx, ry, cos_phi, sin_phi, point_a),
        control_a: map_unit_arc_point(center, rx, ry, cos_phi, sin_phi, control_a),
        control_b: map_unit_arc_point(center, rx, ry, cos_phi, sin_phi, control_b),
        to: map_unit_arc_point(center, rx, ry, cos_phi, sin_phi, point_b),
    }
}

fn map_unit_arc_point(
    center: Point,
    rx: f64,
    ry: f64,
    cos_phi: f64,
    sin_phi: f64,
    point: Point,
) -> Point {
    Point {
        x: center.x + cos_phi * rx * point.x - sin_phi * ry * point.y,
        y: center.y + sin_phi * rx * point.x + cos_phi * ry * point.y,
    }
}

fn angle_between(a: Point, b: Point) -> f64 {
    let dot = a.x * b.x + a.y * b.y;
    let determinant = a.x * b.y - a.y * b.x;
    determinant.portable_atan2(dot)
}

fn line_as_cubic(from: Point, to: Point) -> CubicSegment {
    CubicSegment {
        from,
        control_a: Point {
            x: from.x + (to.x - from.x) / 3.0,
            y: from.y + (to.y - from.y) / 3.0,
        },
        control_b: Point {
            x: from.x + (to.x - from.x) * 2.0 / 3.0,
            y: from.y + (to.y - from.y) * 2.0 / 3.0,
        },
        to,
    }
}

fn approximately_equal_points(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= f64::EPSILON && (a.y - b.y).abs() <= f64::EPSILON
}

/// A vertex at `point`, as worked out: the walk holds each of a shape's
/// numbers once, after every transform (`held_f32` in `editable`), so a
/// point past what the scene stores is held there, never set to 0 here.
fn vertex_at(point: Point) -> VectorVertex {
    VectorVertex {
        x: point.x,
        y: point.y,
        ..VectorVertex::default()
    }
}

/// The handle from `from` to `control`, as a turn and a length, held
/// with the shape's other numbers in the walk: a handle too short to
/// see is none, a length past even what an `f64` holds stays infinite
/// to be held there, and one that is no number stays so to be refused.
fn handle_from_points(from: Point, control: Point) -> (f64, f64) {
    let dx = control.x - from.x;
    let dy = control.y - from.y;
    let distance = (dx * dx + dy * dy).sqrt();
    if distance.is_nan() {
        return (f64::NAN, f64::NAN);
    }
    if distance <= 0.000_1 {
        return (0.0, 0.0);
    }
    (dy.portable_atan2(dx), distance)
}

fn resolve_point(abs: bool, current: Point, x: f64, y: f64) -> Point {
    if abs {
        Point { x, y }
    } else {
        Point {
            x: current.x + x,
            y: current.y + y,
        }
    }
}

fn reflect_point(origin: Point, control: Point) -> Point {
    Point {
        x: origin.x * 2.0 - control.x,
        y: origin.y * 2.0 - control.y,
    }
}

fn parse_svg_view_box<'a, N: SvgElement<'a>>(root: N) -> Result<SvgViewBox, SvgToRiveError> {
    if let Some(view_box) = root.attr("viewBox") {
        let parsed = ViewBox::from_str(&held_numbers(view_box).text)
            .map_err(|_| SvgToRiveError::InvalidViewBox)?;
        return valid_view_box(SvgViewBox {
            x: parsed.x,
            y: parsed.y,
            width: parsed.w,
            height: parsed.h,
        });
    }

    let width = root.attr("width").and_then(parse_length).unwrap_or(24.0);
    let height = root.attr("height").and_then(parse_length).unwrap_or(width);
    valid_view_box(SvgViewBox {
        x: 0.0,
        y: 0.0,
        width,
        height,
    })
}

fn valid_view_box(view_box: SvgViewBox) -> Result<SvgViewBox, SvgToRiveError> {
    if !view_box.x.is_finite()
        || !view_box.y.is_finite()
        || !view_box.width.is_finite()
        || !view_box.height.is_finite()
        || view_box.width <= 0.0
        || view_box.height <= 0.0
    {
        return Err(SvgToRiveError::InvalidViewBox);
    }
    Ok(view_box)
}

fn parse_inline_style(value: Option<&str>) -> Vec<(&str, &str)> {
    value
        .unwrap_or("")
        .split(';')
        .filter_map(|entry| {
            let (key, value) = entry.split_once(':')?;
            let key = key.trim();
            let value = value.trim();
            (!key.is_empty() && !value.is_empty()).then_some((key, value))
        })
        .collect()
}

fn presentation_value<'a, 'b, N: SvgElement<'a>>(
    node: N,
    inline_style: &[(&'b str, &'b str)],
    name: &str,
) -> Option<&'b str>
where
    'a: 'b,
{
    inline_style
        .iter()
        .rev()
        .find_map(|(key, value)| (*key == name).then_some(*value))
        .or_else(|| node.attr(name))
}

const UNSUPPORTED_EFFECT_ATTRIBUTES: &[&str] =
    &["filter", "marker-start", "marker-mid", "marker-end"];

fn is_inherit(value: &str) -> bool {
    value.trim() == "inherit"
}

fn parse_paint_value(value: &str) -> Result<PaintValue, SvgToRiveError> {
    match Paint::from_str(value).map_err(|_| SvgToRiveError::UnsupportedPaint)? {
        Paint::None => Ok(PaintValue::None),
        Paint::CurrentColor => Ok(PaintValue::CurrentColor),
        Paint::Color(color) => Ok(PaintValue::Color(argb_from_svg_color(color))),
        Paint::Inherit => Err(SvgToRiveError::UnsupportedPaint),
        Paint::FuncIRI(_, _) | Paint::ContextFill | Paint::ContextStroke => {
            Err(SvgToRiveError::UnsupportedPaint)
        }
    }
}

/// A paint written as `fill` or `stroke`, not `inherit`, as the walk
/// draws it: a gradient's server, its paint black until the gradient is
/// laid on it, or a paint SVG reads. The one reader of a written paint
/// the walk and [`paint_reads`] share.
fn read_paint(value: &str) -> Result<(Option<String>, PaintValue), SvgToRiveError> {
    let server = gradient::server(value);
    if server.is_some() {
        return Ok((server, PaintValue::Color(0xff000000)));
    }
    parse_paint_value(value).map(|paint| (None, paint))
}

/// Whether the walk reads `value` as a `fill` or a `stroke`.
pub(crate) fn paint_reads(value: &str) -> bool {
    is_inherit(value) || read_paint(value).is_ok()
}

/// Whether the walk reads `value` as a `color`.
pub(crate) fn color_reads(value: &str) -> bool {
    is_inherit(value) || parse_color_value(value, 0).is_ok()
}

/// How many lengths of dash and gap `value` writes, apart at spaces and
/// commas: none when it writes none, or one is not a length of 0 or
/// more. The one reader of a written dash pattern the walk and
/// [`dash_reads`] share.
fn dash_lengths(value: &str) -> Option<usize> {
    let mut count = 0;
    for length in value
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|v| !v.is_empty())
    {
        if !parse_svg_length(length, 1.0).is_some_and(|v| v >= 0.0) {
            return None;
        }
        count += 1;
    }
    (count > 0).then_some(count)
}

/// Whether the walk draws a stroke whose `stroke-miterlimit` is `value`,
/// not `inherit`: the engine's own limit, 4, alone.
pub(crate) fn miter_limit_reads(value: &str) -> bool {
    value.parse::<f64>().ok() == Some(4.0)
}

/// Whether the walk reads `value` as a `stroke-dasharray`: `inherit`,
/// `none`, or lengths of dash and gap.
pub(crate) fn dash_reads(value: &str) -> bool {
    is_inherit(value) || value.trim() == "none" || dash_lengths(value).is_some()
}

fn parse_color_value(value: &str, current_color: u32) -> Result<u32, SvgToRiveError> {
    if value.trim() == "currentColor" {
        return Ok(current_color);
    }
    Color::from_str(value)
        .map(argb_from_svg_color)
        .map_err(|_| SvgToRiveError::UnsupportedPaint)
}

/// `paint` at `opacity`: `currentColor` draws in `current_color`, the
/// element's `color`, and is marked as the parse's current color while
/// `color_is_current` holds ([`VectorPaint::current_color`]).
fn paint_to_vector_paint(
    paint: PaintValue,
    current_color: u32,
    color_is_current: bool,
    opacity: f64,
) -> Option<VectorPaint> {
    match paint {
        PaintValue::None => None,
        PaintValue::CurrentColor => Some(VectorPaint {
            color: apply_argb_opacity(current_color, opacity),
            current_color: color_is_current,
        }),
        PaintValue::Color(color) => Some(VectorPaint {
            color: apply_argb_opacity(color, opacity),
            current_color: false,
        }),
    }
}

fn argb_from_svg_color(color: Color) -> u32 {
    ((color.alpha as u32) << 24)
        | ((color.red as u32) << 16)
        | ((color.green as u32) << 8)
        | color.blue as u32
}

fn apply_argb_opacity(color: u32, opacity: f64) -> u32 {
    let opacity = if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let alpha = ((color >> 24) & 0xff) as f64;
    let next_alpha = (alpha * opacity).round().clamp(0.0, 255.0) as u32;
    (color & 0x00ff_ffff) | (next_alpha << 24)
}

fn parse_opacity(value: &str) -> f64 {
    parse_svg_length(value, 1.0)
        .map(|v| v.clamp(0.0, 1.0))
        .unwrap_or(1.0)
}

fn parse_length_attr<'a, N: SvgElement<'a>>(node: N, name: &str) -> Option<f64> {
    node.attr(name).and_then(parse_length)
}

fn parse_length(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty() || value.ends_with('%') {
        return None;
    }
    let value = value.strip_suffix("px").unwrap_or(value).trim();
    read_number(value)
}

/// `value` as the scene stores it, a 32-bit float: the one place a
/// drawing's worked-out numbers are narrowed, as [`read_number`] is the
/// one place its written numbers are read. A number past what an `f32`
/// holds, infinite ones included, is held to the largest of its sign;
/// one too near 0 for an `f32` is 0, as a browser draws it. Only a value
/// that is no number, `NaN`, has none.
pub fn held_f32(value: f64) -> Option<f32> {
    if value.is_nan() {
        return None;
    }
    // The same clamp as `primer_views::look::narrow`: f32's own range.
    Some(value.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32)
}

fn parent_dependency(target_key: &str) -> RuntimeGraphDependencySpec {
    RuntimeGraphDependencySpec {
        target_key: target_key.to_string(),
        reason: DependencyReason::ParentChild,
    }
}

fn string_property(key: u16, value: impl Into<String>) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::String(value.into()),
    }
}

fn double_property(key: u16, value: f64) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Double(stored_f32(value)),
    }
}

fn uint_property(key: u16, value: u32) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Uint(value),
    }
}

fn bool_property(key: u16, value: bool) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Bool(value),
    }
}

fn color_property(key: u16, value: u32) -> RuntimeGraphPropertySpec {
    RuntimeGraphPropertySpec {
        key,
        value: RuntimeGraphPropertyValueSpec::Color(value),
    }
}

/// `value` as a record stores it, held ([`held_f32`]), where it cannot be
/// `NaN`: every value written so was held by the walk already (a shape's
/// numbers, its stroke's width, a gradient's ends) or is worked out of
/// numbers read held (a `viewBox`, a box's size and its fit), and the
/// walk refuses a shape with a number that is none. Were one `NaN`, the
/// record would hold 0, and a debug build stops.
pub fn stored_f32(value: f64) -> f32 {
    debug_assert!(!value.is_nan(), "a NaN past the walk");
    held_f32(value).unwrap_or(0.0)
}

fn sanitize_artboard_name(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        default_artboard_name()
    } else {
        trimmed.chars().take(128).collect()
    }
}

fn svg_cache_key(source_sha256: &str, options: &SvgToRiveOptions, artboard_name: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(SVG_TO_RIVE_LOWERER_VERSION.as_bytes());
    hasher.update([0]);
    hasher.update(COMPILER_VERSION.as_bytes());
    hasher.update([0]);
    hasher.update(source_sha256.as_bytes());
    hasher.update([0]);
    hasher.update(artboard_name.as_bytes());
    hasher.update([0]);
    hasher.update(options.current_color.to_le_bytes());
    hasher.update(options.max_objects.to_le_bytes());
    hasher.update(options.max_vertices.to_le_bytes());
    format!("riv-icon-{}", hex_lower(&hasher.finalize()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(hex_digit(byte >> 4));
        out.push(hex_digit(byte & 0x0f));
    }
    out
}

fn hex_digit(value: u8) -> char {
    match value {
        0..=9 => (b'0' + value) as char,
        _ => (b'a' + value - 10) as char,
    }
}

fn default_artboard_name() -> String {
    "Icon".to_string()
}

fn default_current_color() -> u32 {
    DEFAULT_CURRENT_COLOR
}

fn default_max_objects() -> usize {
    DEFAULT_MAX_OBJECTS
}

fn default_max_vertices() -> usize {
    DEFAULT_MAX_VERTICES
}

fn default_verify_roundtrip() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use rive_compiler_core::{DecodeFieldType, DecodedRuntimePropertyValue, decode_riv_file};
    use std::collections::BTreeMap;

    #[test]
    fn compiles_simple_current_color_icon_to_riv() {
        let output = compile_svg_to_rive(
            r##"<svg viewBox="0 0 24 24" fill="none" color="#112233">
                <path d="M4 12 L20 12" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("icon should compile");

        assert!(!output.riv_bytes.is_empty());
        assert_eq!(&output.riv_bytes[..6], b"RIVE\x07\x03");
        assert_eq!(PUBLISHED_SCENE_FORMAT_MAJOR, 7);
        assert_eq!(PUBLISHED_SCENE_FORMAT_MINOR, 3);
        assert_eq!(output.report.major_version, PUBLISHED_SCENE_FORMAT_MAJOR);
        assert_eq!(output.report.minor_version, PUBLISHED_SCENE_FORMAT_MINOR);
        assert_eq!(output.metadata.lowerer_version, "svg-to-rive.v11");
        assert_eq!(output.metadata.artboard_name, "Icon");
        assert_eq!(output.metadata.view_box.width, 24.0);
        assert_eq!(output.metadata.shape_count, 1);
        assert_eq!(output.metadata.vertex_count, 2);
    }

    #[test]
    fn lowers_circle_to_cubic_vertices() {
        let graph = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="#ff0000"/></svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("icon should lower");

        assert_eq!(graph.metadata.vertex_count, 5);
        assert!(
            graph
                .spec
                .objects
                .iter()
                .any(|object| object.type_key == TYPE_CUBIC_DETACHED_VERTEX)
        );
    }

    #[test]
    fn lowers_path_arcs_to_cubic_vertices() {
        let graph = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24" fill="none">
                <path d="M12 2 A10 10 0 1 0 12 22" stroke="#000" stroke-width="2"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("arcs should lower to cubic vertices");

        assert_eq!(graph.metadata.shape_count, 1);
        assert_eq!(graph.metadata.vertex_count, 3);
        assert!(
            graph
                .spec
                .objects
                .iter()
                .any(|object| object.type_key == TYPE_CUBIC_DETACHED_VERTEX)
        );
    }

    /// Each drawn point's place among the points `d` writes: a half circle
    /// drawn as one arc adds a point on its way that shares the arc's end's
    /// place, a close writes none, and a lone move writes one that draws
    /// nothing.
    #[test]
    fn path_points_keep_the_order_d_writes_them() {
        let order =
            path_point_order("M12 2 A10 10 0 1 0 12 22 L 20 22 Z M 0 0 M 1 1 L 2 2").unwrap();
        assert_eq!(order.written, 6);
        assert_eq!(order.contours, vec![vec![0, 1, 1, 2], vec![4, 5]]);
        assert_eq!(path_point_order("M 0 0 L nope"), None);
    }

    #[test]
    fn lowers_zero_radius_arc_to_line() {
        let graph = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24" fill="none">
                <path d="M4 4 A0 10 0 0 1 20 20" stroke="#000" stroke-width="2"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("zero radius arcs should lower to line-compatible cubic vertices");

        assert_eq!(graph.metadata.vertex_count, 2);
    }

    #[test]
    fn lowers_inherited_parent_fill_paint() {
        let graph = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24" fill="none">
                <g fill="#ff0000">
                    <path fill="inherit" d="M4 4 H20 V20 H4 Z"/>
                </g>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("inherited fill should lower");

        let fill_colors: Vec<_> = graph
            .spec
            .objects
            .iter()
            .filter(|object| object.type_key == TYPE_SOLID_COLOR)
            .flat_map(|object| object.properties.iter())
            .filter_map(|property| match &property.value {
                RuntimeGraphPropertyValueSpec::Color(color) if property.key == PROP_COLOR_VALUE => {
                    Some(*color)
                }
                _ => None,
            })
            .collect();

        assert_eq!(fill_colors, vec![0xffff_0000]);
    }

    #[test]
    fn lowers_inherited_parent_none_fill() {
        let graph = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24" fill="none" stroke="#123456">
                <path fill="inherit" stroke="inherit" d="M4 12 H20"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("inherited none fill should lower");

        assert!(
            !graph
                .spec
                .objects
                .iter()
                .any(|object| object.type_key == TYPE_FILL)
        );
        assert!(
            graph
                .spec
                .objects
                .iter()
                .any(|object| object.type_key == TYPE_STROKE)
        );
    }

    #[test]
    fn lowers_scaled_stroke_width() {
        let graph = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24" fill="none">
                <g transform="scale(2)">
                    <path d="M4 6 H10" stroke="#000" stroke-width="1"/>
                </g>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("scaled stroke should lower");

        let stroke_width = graph
            .spec
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_STROKE)
            .and_then(|object| {
                object
                    .properties
                    .iter()
                    .find(|property| property.key == PROP_STROKE_THICKNESS)
            })
            .map(|property| &property.value);

        assert_eq!(
            stroke_width,
            Some(&RuntimeGraphPropertyValueSpec::Double(2.0))
        );
    }

    #[test]
    fn rejects_inline_unsupported_effects() {
        let result = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24">
                <path style="clip-path:url(#clip)" d="M4 4 H20 V20 H4 Z" fill="#000"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        );

        assert!(matches!(
            result,
            Err(SvgToRiveError::UnsupportedFeature {
                feature: "clip-path",
                ..
            })
        ));
    }

    #[test]
    fn resolves_paint_servers_before_their_solid_fallbacks() {
        let result = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24">
                <defs>
                    <linearGradient id="grad">
                        <stop offset="0%" stop-color="#000"/>
                        <stop offset="100%" stop-color="#fff"/>
                    </linearGradient>
                </defs>
                <path fill="url(#grad) #000" d="M4 4 H20 V20 H4 Z"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        );

        let graph = result.unwrap();
        assert!(
            graph
                .spec
                .objects
                .iter()
                .any(|object| object.type_key == 22)
        );
        assert!(
            !graph
                .spec
                .objects
                .iter()
                .any(|object| object.type_key == 18)
        );
    }

    #[test]
    fn lowers_even_odd_fill_without_inventing_holes() {
        let graph = lower_svg_to_runtime_graph(
            r##"<svg viewBox="0 0 24 24">
                <path fill="#000" fill-rule="evenodd" d="M2 2 H22 V22 H2 Z M8 8 H16 V16 H8"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("evenodd compound path should lower");

        let fill_rule = graph
            .spec
            .objects
            .iter()
            .find(|object| object.type_key == TYPE_FILL)
            .and_then(|object| {
                object
                    .properties
                    .iter()
                    .find(|property| property.key == PROP_FILL_RULE)
            })
            .map(|property| &property.value);
        assert_eq!(
            fill_rule,
            Some(&RuntimeGraphPropertyValueSpec::Uint(FILL_RULE_EVEN_ODD))
        );

        let hole_paths = graph
            .spec
            .objects
            .iter()
            .filter(|object| object.type_key == TYPE_POINTS_PATH)
            .filter(|object| {
                object.properties.iter().any(|property| {
                    property.key == PROP_PATH_IS_HOLE
                        && property.value == RuntimeGraphPropertyValueSpec::Bool(true)
                })
            })
            .count();
        assert_eq!(hole_paths, 0);
    }

    #[test]
    fn compiles_polyline_as_open_points_path() {
        let output = compile_svg_to_rive(
            r##"<svg viewBox="0 0 24 24" fill="none">
                <polyline points="4,13 9,18 20,6" stroke="#10b981" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
            </svg>"##,
            SvgToRiveOptions::default(),
        )
        .expect("polyline should compile");
        let mut fallback = BTreeMap::new();
        fallback.insert(PROP_POINTS_PATH_IS_CLOSED, DecodeFieldType::Bool);
        let decoded = decode_riv_file(&output.riv_bytes, &fallback).expect("riv should decode");
        let points_paths: Vec<_> = decoded
            .objects
            .iter()
            .filter(|object| object.type_key == TYPE_POINTS_PATH)
            .collect();
        assert_eq!(
            points_paths.len(),
            2,
            "stroke-only open polylines should lower to one path per segment"
        );
        let is_closed = points_paths[0]
            .properties
            .iter()
            .find(|property| property.key == PROP_POINTS_PATH_IS_CLOSED)
            .map(|property| &property.value);

        assert!(
            matches!(
                is_closed,
                None | Some(DecodedRuntimePropertyValue::Bool(false))
            ),
            "polyline points path must not serialize as closed: {is_closed:?}"
        );
    }
}

fn parse_svg_length(value: &str, reference: f64) -> Option<f64> {
    let value = value.trim();
    let number = if let Some(v) = value.strip_suffix('%') {
        read_number(v.trim())? * reference / 100.0
    } else {
        parse_length(value)?
    };
    held_f32(number).map(f64::from)
}
impl SvgStyle {
    /// The length `name` of `node`, held ([`held_f32`]). None only when it
    /// is not written: a written length that is not a number is refused
    /// before any shape is read (`validate_attributes`, the same reader),
    /// so a caller's `unwrap_or(0.0)` is SVG's own default for a length
    /// left out, never a fallback for one written.
    fn length<'a, N: SvgElement<'a>>(&self, node: N, name: &str) -> Option<f64> {
        let reference = match name {
            "y" | "y1" | "y2" | "cy" | "height" | "ry" => self.viewport_height,
            "r" | "stroke-width" => {
                (self.viewport_width.powi(2) + self.viewport_height.powi(2)).sqrt() / 2.0_f64.sqrt()
            }
            _ => self.viewport_width,
        };
        node.attr(name).and_then(|v| parse_svg_length(v, reference))
    }
}
fn validate_style_values<'a, N: SvgElement<'a>>(
    node: N,
    values: &[(&str, &str)],
) -> Result<(), SvgRefusal<'a, N>> {
    for &(name, value) in values {
        if node.name() == "svg"
            && matches!(
                name,
                "position"
                    | "left"
                    | "top"
                    | "right"
                    | "bottom"
                    | "margin"
                    | "margin-left"
                    | "margin-top"
                    | "margin-right"
                    | "margin-bottom"
                    | "align-self"
                    | "flex-shrink"
                    | "z-index"
            )
        {
            continue;
        }
        let invalid = if !matches!(
            name,
            "fill"
                | "stroke"
                | "color"
                | "fill-opacity"
                | "stroke-opacity"
                | "opacity"
                | "fill-rule"
                | "clip-rule"
                | "stroke-width"
                | "stroke-linecap"
                | "stroke-linejoin"
                | "transform"
                | "display"
                | "visibility"
                | "clip-path"
                | "mask"
                | "filter"
                | "stroke-dasharray"
                | "stroke-dashoffset"
                | "stroke-miterlimit"
                | "marker-start"
                | "marker-mid"
                | "marker-end"
                | "mask-type"
        ) {
            Some(SvgUnsupported::Attribute)
        } else if matches!(name, "opacity" | "fill-opacity" | "stroke-opacity")
            && value != "inherit"
            && parse_svg_length(value, 1.0).is_none()
        {
            Some(SvgUnsupported::Opacity)
        } else if name == "stroke-width"
            && value != "inherit"
            && !parse_svg_length(value, 1.0).is_some_and(|v| v >= 0.0)
        {
            Some(SvgUnsupported::Length)
        } else if (matches!(name, "fill-rule" | "clip-rule")
            && !matches!(value, "inherit" | "nonzero" | "evenodd"))
            || (name == "stroke-linecap"
                && !matches!(value, "inherit" | "butt" | "round" | "square"))
            || (name == "stroke-linejoin"
                && !matches!(value, "inherit" | "miter" | "round" | "bevel"))
        {
            Some(SvgUnsupported::PaintRule)
        } else {
            None
        };
        if let Some(what) = invalid {
            return Err(refuse(node, Some("style"), what));
        }
        if name == "stroke-miterlimit"
            && value != "inherit"
            && value.parse::<f64>().ok() != Some(4.0)
        {
            return Err(refuse(
                node,
                Some("style"),
                SvgUnsupported::Paint(
                    "Rive uses a miter limit of 4; set stroke-miterlimit to 4 or outline the stroke before export",
                ),
            ));
        }
    }
    Ok(())
}

fn unsupported_advice(feature: &str) -> &'static str {
    match feature {
        "group opacity (requires compositing)" => {
            "; Rive has no isolated SVG group compositor; use disjoint single paints or an img outside the SVG"
        }
        "object opacity with fill and stroke" => {
            "; Rive paints fill and stroke separately; use fill-opacity and stroke-opacity or an img outside the SVG"
        }
        "filter" => {
            "; SVG filter graphs are not lowered to native paint; remove the filter or use an img outside the SVG"
        }
        "stroke-dasharray" => {
            "; use finite nonnegative dash lengths within the path complexity limit"
        }
        _ => "",
    }
}
