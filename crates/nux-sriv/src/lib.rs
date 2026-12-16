// Neutral SRIV decoding/comparison shared by the corpus and native parity tests.
#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

use std::collections::HashMap;
use std::fmt::{Display, Formatter};

pub const SRIV_EPSILON: f32 = 0.001;
const SRIV_RELATIVE_EPSILON: f32 = 1e-5;

fn tolerance_for(magnitude: f32) -> f32 {
    SRIV_EPSILON + SRIV_RELATIVE_EPSILON * magnitude.abs()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sriv {
    pub version: u64,
    pub operations: Vec<Operation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    pub offset: usize,
    pub frame: usize,
    pub kind: OpKind,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum OpKind {
    MakeRenderBuffer = 0,
    MakeLinearGradient = 1,
    MakeRadialGradient = 2,
    MakeRenderPath = 3,
    MakeRenderPaint = 5,
    DecodeImage = 6,
    Save = 7,
    Restore = 8,
    Transform = 9,
    DrawPath = 10,
    ClipPath = 11,
    DrawImage = 12,
    DrawImageMesh = 13,
    SetVertexBufferData = 14,
    SetIndexBufferData = 15,
    AddRawPath = 16,
    Rewind = 17,
    FillRule = 18,
    Style = 20,
    Color = 21,
    Thickness = 22,
    Join = 23,
    Cap = 24,
    Feather = 25,
    BlendMode = 26,
    Shader = 27,
    Frame = 28,
    FrameSize = 29,
    ModulateOpacity = 30,
    PaintModulatedImage = 31,
    MakeRenderCanvas = 32,
    CanvasContentBegin = 33,
    CanvasContentEnd = 34,
    ModulateColor = 35,
    Additiveness = 36,
    DrawImageAdditive = 37,
    DrawImageMeshAdditive = 38,
    MakeImageMeshInstances = 39,
    SetImageMeshInstancesData = 40,
    DrawImageMeshInstanced = 41,
    ApplyLayerMask = 42,
    StrokePosition = 43,
    ShaderTransform = 44,
    MakeAngularGradient = 45,
}

impl OpKind {
    fn parse(value: u64, offset: usize) -> Result<Self, ParseError> {
        Ok(match value {
            0 => Self::MakeRenderBuffer,
            1 => Self::MakeLinearGradient,
            2 => Self::MakeRadialGradient,
            3 => Self::MakeRenderPath,
            5 => Self::MakeRenderPaint,
            6 => Self::DecodeImage,
            7 => Self::Save,
            8 => Self::Restore,
            9 => Self::Transform,
            10 => Self::DrawPath,
            11 => Self::ClipPath,
            12 => Self::DrawImage,
            13 => Self::DrawImageMesh,
            14 => Self::SetVertexBufferData,
            15 => Self::SetIndexBufferData,
            16 => Self::AddRawPath,
            17 => Self::Rewind,
            18 => Self::FillRule,
            20 => Self::Style,
            21 => Self::Color,
            22 => Self::Thickness,
            23 => Self::Join,
            24 => Self::Cap,
            25 => Self::Feather,
            26 => Self::BlendMode,
            27 => Self::Shader,
            28 => Self::Frame,
            29 => Self::FrameSize,
            30 => Self::ModulateOpacity,
            31 => Self::PaintModulatedImage,
            32 => Self::MakeRenderCanvas,
            33 => Self::CanvasContentBegin,
            34 => Self::CanvasContentEnd,
            35 => Self::ModulateColor,
            36 => Self::Additiveness,
            37 => Self::DrawImageAdditive,
            38 => Self::DrawImageMeshAdditive,
            39 => Self::MakeImageMeshInstances,
            40 => Self::SetImageMeshInstancesData,
            41 => Self::DrawImageMeshInstanced,
            42 => Self::ApplyLayerMask,
            43 => Self::StrokePosition,
            44 => Self::ShaderTransform,
            45 => Self::MakeAngularGradient,
            _ => {
                return Err(ParseError::new(
                    offset,
                    format!("unknown SRIV operation {value}"),
                ));
            }
        })
    }
}

impl Display for OpKind {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::MakeRenderBuffer => "makeRenderBuffer",
            Self::MakeLinearGradient => "makeLinearGradient",
            Self::MakeRadialGradient => "makeRadialGradient",
            Self::MakeRenderPath => "makeRenderPath",
            Self::MakeRenderPaint => "makeRenderPaint",
            Self::DecodeImage => "decodeImage",
            Self::Save => "save",
            Self::Restore => "restore",
            Self::Transform => "transform",
            Self::DrawPath => "drawPath",
            Self::ClipPath => "clipPath",
            Self::DrawImage => "drawImage",
            Self::DrawImageMesh => "drawImageMesh",
            Self::SetVertexBufferData => "setVertexBufferData",
            Self::SetIndexBufferData => "setIndexBufferData",
            Self::AddRawPath => "addRawPath",
            Self::Rewind => "rewind",
            Self::FillRule => "fillRule",
            Self::Style => "style",
            Self::Color => "color",
            Self::Thickness => "thickness",
            Self::Join => "join",
            Self::Cap => "cap",
            Self::Feather => "feather",
            Self::BlendMode => "blendMode",
            Self::Shader => "shader",
            Self::Frame => "frame",
            Self::FrameSize => "frameSize",
            Self::ModulateOpacity => "modulateOpacity",
            Self::PaintModulatedImage => "paintModulatedImage",
            Self::MakeRenderCanvas => "makeRenderCanvas",
            Self::CanvasContentBegin => "canvasContentBegin",
            Self::CanvasContentEnd => "canvasContentEnd",
            Self::ModulateColor => "modulateColor",
            Self::Additiveness => "additiveness",
            Self::DrawImageAdditive => "drawImageAdditive",
            Self::DrawImageMeshAdditive => "drawImageMeshAdditive",
            Self::MakeImageMeshInstances => "makeImageMeshInstances",
            Self::SetImageMeshInstancesData => "setImageMeshInstancesData",
            Self::DrawImageMeshInstanced => "drawImageMeshInstanced",
            Self::ApplyLayerMask => "applyLayerMask",
            Self::StrokePosition => "strokePosition",
            Self::ShaderTransform => "shaderTransform",
            Self::MakeAngularGradient => "makeAngularGradient",
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Uint(u64),
    Float(u32),
    Vec2(u32, u32),
    Bytes(Vec<u8>),
}

impl Value {
    fn describe(&self) -> String {
        match self {
            Self::Uint(value) => value.to_string(),
            Self::Float(bits) => describe_float(*bits),
            Self::Vec2(x, y) => format!("({}, {})", describe_float(*x), describe_float(*y)),
            Self::Bytes(bytes) => format!("{} bytes", bytes.len()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub offset: usize,
    pub message: String,
}

impl ParseError {
    fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }
}

impl Display for ParseError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for ParseError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub frame: usize,
    pub operation: usize,
    pub kind: Option<OpKind>,
    pub field: Option<&'static str>,
    pub message: String,
}

impl Display for Difference {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "frame {}, op {}", self.frame, self.operation)?;
        if let Some(kind) = self.kind {
            write!(formatter, " ({kind})")?;
        }
        if let Some(field) = self.field {
            write!(formatter, ", field {field}")?;
        }
        write!(formatter, ": {}", self.message)
    }
}

pub fn parse_sriv(bytes: &[u8]) -> Result<Sriv, ParseError> {
    let mut reader = Reader::new(bytes);
    let header = reader.read_bytes(4, "header")?;
    if header != b"SRIV" {
        return Err(ParseError::new(0, "invalid header; expected SRIV"));
    }
    let version = reader.read_varuint("version")?;
    if version != 1 {
        return Err(ParseError::new(
            4,
            format!("unsupported SRIV version {version}"),
        ));
    }

    let mut operations = Vec::new();
    let mut buffers = HashMap::<u64, BufferInfo>::new();
    let mut frame = 0usize;
    while !reader.is_empty() {
        let offset = reader.position;
        let raw_kind = reader.read_varuint("operation")?;
        let kind = OpKind::parse(raw_kind, offset)?;
        let mut fields = Vec::new();
        parse_fields(kind, &mut reader, &mut fields, &mut buffers)?;
        operations.push(Operation {
            offset,
            frame,
            kind,
            fields,
        });
        if kind == OpKind::Frame {
            frame = frame.saturating_add(1);
        }
    }
    Ok(Sriv {
        version,
        operations,
    })
}

pub fn compare_sriv(expected: &Sriv, actual: &Sriv) -> Result<(), Difference> {
    if expected.version != actual.version {
        return Err(Difference {
            frame: 0,
            operation: 0,
            kind: None,
            field: Some("version"),
            message: format!("expected {}, got {}", expected.version, actual.version),
        });
    }

    for (index, (expected_op, actual_op)) in expected
        .operations
        .iter()
        .zip(&actual.operations)
        .enumerate()
    {
        if expected_op.kind != actual_op.kind {
            return Err(Difference {
                frame: expected_op.frame,
                operation: index,
                kind: Some(expected_op.kind),
                field: None,
                message: format!("expected {}, got {}", expected_op.kind, actual_op.kind),
            });
        }
        if expected_op.fields.len() != actual_op.fields.len() {
            return Err(Difference {
                frame: expected_op.frame,
                operation: index,
                kind: Some(expected_op.kind),
                field: None,
                message: format!(
                    "expected {} fields, got {}",
                    expected_op.fields.len(),
                    actual_op.fields.len()
                ),
            });
        }
        for (expected_field, actual_field) in expected_op.fields.iter().zip(&actual_op.fields) {
            if expected_field.name != actual_field.name {
                return Err(Difference {
                    frame: expected_op.frame,
                    operation: index,
                    kind: Some(expected_op.kind),
                    field: Some(expected_field.name),
                    message: format!(
                        "expected field {}, got {}",
                        expected_field.name, actual_field.name
                    ),
                });
            }
            if !values_match(&expected_field.value, &actual_field.value) {
                return Err(Difference {
                    frame: expected_op.frame,
                    operation: index,
                    kind: Some(expected_op.kind),
                    field: Some(expected_field.name),
                    message: format!(
                        "expected {}, got {}",
                        expected_field.value.describe(),
                        actual_field.value.describe()
                    ),
                });
            }
        }
    }

    if expected.operations.len() != actual.operations.len() {
        let index = expected.operations.len().min(actual.operations.len());
        let operation = expected
            .operations
            .get(index)
            .or_else(|| actual.operations.get(index));
        return Err(Difference {
            frame: operation.map_or(0, |operation| operation.frame),
            operation: index,
            kind: operation.map(|operation| operation.kind),
            field: None,
            message: format!(
                "expected {} operations, got {}",
                expected.operations.len(),
                actual.operations.len()
            ),
        });
    }
    Ok(())
}

fn values_match(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Uint(expected), Value::Uint(actual)) => expected == actual,
        (Value::Bytes(expected), Value::Bytes(actual)) => expected == actual,
        (Value::Float(expected), Value::Float(actual)) => floats_match(*expected, *actual),
        (Value::Vec2(expected_x, expected_y), Value::Vec2(actual_x, actual_y)) => {
            let expected_x = f32::from_bits(*expected_x);
            let expected_y = f32::from_bits(*expected_y);
            let actual_x = f32::from_bits(*actual_x);
            let actual_y = f32::from_bits(*actual_y);
            if !expected_x.is_finite()
                || !expected_y.is_finite()
                || !actual_x.is_finite()
                || !actual_y.is_finite()
            {
                expected_x.to_bits() == actual_x.to_bits()
                    && expected_y.to_bits() == actual_y.to_bits()
            } else if (!ordinary_finite(expected_x, actual_x)
                && expected_x.to_bits() != actual_x.to_bits())
                || (!ordinary_finite(expected_y, actual_y)
                    && expected_y.to_bits() != actual_y.to_bits())
            {
                false
            } else {
                // Preserve signed-zero identity per coordinate without making
                // its finite neighbor bit-exact. Upstream compares finite Vec2D
                // values using one magnitude-scaled vector-distance tolerance.
                let magnitude = expected_x
                    .abs()
                    .max(expected_y.abs())
                    .max(actual_x.abs().max(actual_y.abs()));
                (expected_x - actual_x).hypot(expected_y - actual_y) <= tolerance_for(magnitude)
            }
        }
        _ => false,
    }
}

fn floats_match(expected: u32, actual: u32) -> bool {
    let expected_value = f32::from_bits(expected);
    let actual_value = f32::from_bits(actual);
    if ordinary_finite(expected_value, actual_value) {
        (expected_value - actual_value).abs()
            <= tolerance_for(expected_value.abs().max(actual_value.abs()))
    } else {
        expected == actual
    }
}

fn ordinary_finite(expected: f32, actual: f32) -> bool {
    expected.is_finite()
        && actual.is_finite()
        && !(expected == 0.0 && expected.is_sign_negative())
        && !(actual == 0.0 && actual.is_sign_negative())
}

fn describe_float(bits: u32) -> String {
    let value = f32::from_bits(bits);
    if value.is_nan() || value.is_infinite() || (value == 0.0 && value.is_sign_negative()) {
        format!("{value:?} (0x{bits:08x})")
    } else {
        value.to_string()
    }
}

#[derive(Debug, Clone, Copy)]
struct BufferInfo {
    size: usize,
    buffer_type: u64,
}

fn parse_fields(
    kind: OpKind,
    reader: &mut Reader<'_>,
    fields: &mut Vec<Field>,
    buffers: &mut HashMap<u64, BufferInfo>,
) -> Result<(), ParseError> {
    match kind {
        OpKind::MakeRenderBuffer => {
            let id = push_uint(reader, fields, "id")?;
            let size = push_uint(reader, fields, "size")?;
            let buffer_type = push_uint(reader, fields, "type")?;
            push_uint(reader, fields, "flags")?;
            let size = usize::try_from(size).map_err(|_| {
                ParseError::new(reader.position, "render buffer size exceeds usize")
            })?;
            if buffer_type > 1 {
                return Err(ParseError::new(
                    reader.position,
                    format!("invalid render buffer type {buffer_type}"),
                ));
            }
            if buffers
                .insert(id, BufferInfo { size, buffer_type })
                .is_some()
            {
                return Err(ParseError::new(
                    reader.position,
                    format!("duplicate render buffer id {id}"),
                ));
            }
        }
        OpKind::MakeLinearGradient => {
            parse_gradient(reader, fields)?;
            push_vec2(reader, fields, "start")?;
            push_vec2(reader, fields, "end")?;
        }
        OpKind::MakeRadialGradient => {
            parse_gradient(reader, fields)?;
            push_vec2(reader, fields, "center")?;
            push_float(reader, fields, "radius")?;
        }
        OpKind::MakeAngularGradient => {
            parse_gradient(reader, fields)?;
        }
        OpKind::MakeRenderPath | OpKind::MakeRenderPaint => {
            push_uint(reader, fields, "id")?;
        }
        OpKind::DecodeImage => {
            push_uint(reader, fields, "id")?;
            let size = push_uint(reader, fields, "size")?;
            let size = usize::try_from(size)
                .map_err(|_| ParseError::new(reader.position, "image size exceeds usize"))?;
            let bytes = reader.read_bytes(size, "image bytes")?.to_vec();
            fields.push(Field {
                name: "bytes",
                value: Value::Bytes(bytes),
            });
        }
        OpKind::Save | OpKind::Restore | OpKind::Frame => {}
        OpKind::Transform => {
            for name in ["xx", "yx", "xy", "yy", "tx", "ty"] {
                push_float(reader, fields, name)?;
            }
        }
        OpKind::DrawPath => {
            push_uint(reader, fields, "path_id")?;
            push_uint(reader, fields, "paint_id")?;
        }
        OpKind::ClipPath => {
            push_uint(reader, fields, "path_id")?;
        }
        OpKind::StrokePosition => {
            push_uint(reader, fields, "strokeposition_paint_id")?;
            push_uint(reader, fields, "strokeposition_value")?;
        }
        OpKind::ShaderTransform => {
            push_uint(reader, fields, "shadertransform_paint_id")?;
            for name in [
                "setgradienttransform[0]",
                "setgradienttransform[1]",
                "setgradienttransform[2]",
                "setgradienttransform[3]",
                "setgradienttransform[4]",
                "setgradienttransform[5]",
            ] {
                push_float(reader, fields, name)?;
            }
        }
        OpKind::ApplyLayerMask => {
            push_uint(reader, fields, "layermask_id")?;
            push_uint(reader, fields, "layermask_mode")?;
        }
        OpKind::DrawImage | OpKind::DrawImageAdditive => {
            push_uint(reader, fields, "image_id")?;
            push_uint(reader, fields, "blend_mode")?;
            push_float(reader, fields, "opacity")?;
            if kind == OpKind::DrawImageAdditive {
                push_float(reader, fields, "additiveness")?;
            }
        }
        OpKind::DrawImageMesh | OpKind::DrawImageMeshAdditive => {
            push_uint(reader, fields, "image_id")?;
            push_uint(reader, fields, "blend_mode")?;
            push_float(reader, fields, "opacity")?;
            push_uint(reader, fields, "positions_id")?;
            push_uint(reader, fields, "uvs_id")?;
            push_uint(reader, fields, "indices_id")?;
            if kind == OpKind::DrawImageMeshAdditive {
                push_float(reader, fields, "additiveness")?;
            }
        }
        OpKind::MakeImageMeshInstances => {
            push_uint(reader, fields, "id")?;
            push_uint(reader, fields, "count")?;
        }
        OpKind::SetImageMeshInstancesData => {
            push_uint(reader, fields, "id")?;
            let count = push_uint(reader, fields, "count")?;
            for _ in 0..count {
                // Match advancedMatch's twelve independent float comparisons.
                for name in [
                    "xx",
                    "yx",
                    "xy",
                    "yy",
                    "tx",
                    "ty",
                    "uv_translate_x",
                    "uv_translate_y",
                    "uv_scale_x",
                    "uv_scale_y",
                    "opacity",
                    "additiveness",
                ] {
                    push_float(reader, fields, name)?;
                }
            }
        }
        OpKind::DrawImageMeshInstanced => {
            for name in [
                "image_id",
                "positions_id",
                "uvs_id",
                "indices_id",
                "instances_id",
            ] {
                push_uint(reader, fields, name)?;
            }
        }
        OpKind::SetVertexBufferData | OpKind::SetIndexBufferData => {
            let id = push_uint(reader, fields, "id")?;
            let info = buffers.get(&id).copied().ok_or_else(|| {
                ParseError::new(
                    reader.position,
                    format!("{kind} references unknown render buffer id {id}"),
                )
            })?;
            let is_vertex = matches!(kind, OpKind::SetVertexBufferData);
            let (expected_type, stride) = if is_vertex { (1, 4usize) } else { (0, 2usize) };
            if info.buffer_type != expected_type {
                return Err(ParseError::new(
                    reader.position,
                    format!("{kind} uses buffer {id} with type {}", info.buffer_type),
                ));
            }
            if info.size.checked_rem(stride) != Some(0) {
                return Err(ParseError::new(
                    reader.position,
                    format!(
                        "buffer {id} size {} is not divisible by {stride}",
                        info.size
                    ),
                ));
            }
            let count = info.size.checked_div(stride).unwrap_or(0);
            for _ in 0..count {
                if is_vertex {
                    push_float(reader, fields, "value")?;
                } else {
                    push_uint(reader, fields, "value")?;
                }
            }
        }
        OpKind::AddRawPath => {
            push_uint(reader, fields, "path_id")?;
            let verb_count = push_uint(reader, fields, "verb_count")?;
            let verb_count = usize::try_from(verb_count)
                .map_err(|_| ParseError::new(reader.position, "verb count exceeds usize"))?;
            for _ in 0..verb_count {
                push_uint(reader, fields, "verb")?;
            }
            let point_count = push_uint(reader, fields, "point_count")?;
            let point_count = usize::try_from(point_count)
                .map_err(|_| ParseError::new(reader.position, "point count exceeds usize"))?;
            for _ in 0..point_count {
                push_vec2(reader, fields, "point")?;
            }
        }
        OpKind::Rewind => {
            push_uint(reader, fields, "path_id")?;
        }
        OpKind::FillRule => {
            push_uint(reader, fields, "path_id")?;
            push_uint(reader, fields, "value")?;
        }
        OpKind::Style
        | OpKind::Color
        | OpKind::Join
        | OpKind::Cap
        | OpKind::BlendMode
        | OpKind::Shader => {
            push_uint(reader, fields, "paint_id")?;
            push_uint(reader, fields, "value")?;
        }
        OpKind::Thickness | OpKind::Feather | OpKind::Additiveness => {
            push_uint(reader, fields, "paint_id")?;
            push_float(reader, fields, "value")?;
        }
        OpKind::FrameSize => {
            push_uint(reader, fields, "width")?;
            push_uint(reader, fields, "height")?;
        }
        OpKind::ModulateOpacity => {
            push_float(reader, fields, "opacity")?;
        }
        OpKind::ModulateColor => {
            push_uint(reader, fields, "modulatecolor_value")?;
            push_uint(reader, fields, "modulatecolor_replace")?;
        }
        OpKind::PaintModulatedImage => {
            for name in ["paint_id", "raw_image_id", "filter", "wrap_x", "wrap_y"] {
                push_uint(reader, fields, name)?;
            }
            for name in ["xx", "xy", "yx", "yy", "tx", "ty"] {
                push_float(reader, fields, name)?;
            }
        }
        OpKind::MakeRenderCanvas => {
            for name in ["id", "width", "height"] {
                push_uint(reader, fields, name)?;
            }
        }
        OpKind::CanvasContentBegin => {
            push_uint(reader, fields, "id")?;
            push_uint(reader, fields, "clear_color")?;
        }
        OpKind::CanvasContentEnd => {
            push_uint(reader, fields, "id")?;
        }
    }
    Ok(())
}

fn parse_gradient(reader: &mut Reader<'_>, fields: &mut Vec<Field>) -> Result<(), ParseError> {
    push_uint(reader, fields, "id")?;
    let count = push_uint(reader, fields, "count")?;
    let count = usize::try_from(count)
        .map_err(|_| ParseError::new(reader.position, "gradient stop count exceeds usize"))?;
    for _ in 0..count {
        push_uint(reader, fields, "color")?;
        push_float(reader, fields, "stop")?;
    }
    Ok(())
}

fn push_uint(
    reader: &mut Reader<'_>,
    fields: &mut Vec<Field>,
    name: &'static str,
) -> Result<u64, ParseError> {
    let value = reader.read_varuint(name)?;
    fields.push(Field {
        name,
        value: Value::Uint(value),
    });
    Ok(value)
}

fn push_float(
    reader: &mut Reader<'_>,
    fields: &mut Vec<Field>,
    name: &'static str,
) -> Result<u32, ParseError> {
    let value = reader.read_float_bits(name)?;
    fields.push(Field {
        name,
        value: Value::Float(value),
    });
    Ok(value)
}

fn push_vec2(
    reader: &mut Reader<'_>,
    fields: &mut Vec<Field>,
    name: &'static str,
) -> Result<(), ParseError> {
    let x = reader.read_float_bits(name)?;
    let y = reader.read_float_bits(name)?;
    fields.push(Field {
        name,
        value: Value::Vec2(x, y),
    });
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn is_empty(&self) -> bool {
        self.position == self.bytes.len()
    }

    fn read_bytes(&mut self, count: usize, context: &str) -> Result<&'a [u8], ParseError> {
        let end = self.position.checked_add(count).ok_or_else(|| {
            ParseError::new(self.position, format!("{context} length overflows usize"))
        })?;
        let bytes = self.bytes.get(self.position..end).ok_or_else(|| {
            ParseError::new(
                self.position,
                format!("truncated {context}: need {count} bytes"),
            )
        })?;
        self.position = end;
        Ok(bytes)
    }

    fn read_float_bits(&mut self, context: &str) -> Result<u32, ParseError> {
        let offset = self.position;
        let bytes = self.read_bytes(4, context)?;
        let bytes: [u8; 4] = bytes
            .try_into()
            .map_err(|_| ParseError::new(offset, format!("truncated {context}")))?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_varuint(&mut self, context: &str) -> Result<u64, ParseError> {
        let offset = self.position;
        let mut value = 0u64;
        for index in 0u32..10 {
            let byte = *self.bytes.get(self.position).ok_or_else(|| {
                ParseError::new(offset, format!("truncated varuint for {context}"))
            })?;
            self.position = self.position.saturating_add(1);
            if index == 9 && byte > 1 {
                return Err(ParseError::new(
                    offset,
                    format!("varuint overflow for {context}"),
                ));
            }
            value |= u64::from(byte & 0x7f) << (index.saturating_mul(7));
            if byte & 0x80 == 0 {
                if index > 0 && byte == 0 {
                    return Err(ParseError::new(
                        offset,
                        format!("non-canonical varuint for {context}"),
                    ));
                }
                return Ok(value);
            }
        }
        Err(ParseError::new(
            offset,
            format!("varuint overflow for {context}"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Vec<u8> {
        b"SRIV\x01".to_vec()
    }

    fn varuint(mut value: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            bytes.push(byte);
            if value == 0 {
                return bytes;
            }
        }
    }

    fn float(value: f32) -> [u8; 4] {
        value.to_bits().to_le_bytes()
    }

    #[test]
    fn shader_transform_compares_paint_identity_and_all_six_floats() {
        let mut bytes = header();
        bytes.extend([44, 9]);
        for value in [1.0, 0.0, 0.0, 1.0, 2.0, 3.0] {
            bytes.extend(float(value));
        }
        let expected = parse_sriv(&bytes).unwrap();
        assert_eq!(expected.operations[0].kind, OpKind::ShaderTransform);
        assert_eq!(expected.operations[0].kind.to_string(), "shaderTransform");
        assert_eq!(expected.operations[0].fields.len(), 7);
        assert!(compare_sriv(&expected, &expected).is_ok());
        for index in 0..7 {
            let mut actual = expected.clone();
            actual.operations[0].fields[index].value = if index == 0 {
                Value::Uint(10)
            } else {
                Value::Float(42.0f32.to_bits())
            };
            assert_eq!(
                compare_sriv(&expected, &actual).unwrap_err().field,
                Some(expected.operations[0].fields[index].name)
            );
        }
        bytes.pop();
        assert!(parse_sriv(&bytes).is_err());
    }

    #[test]
    fn stroke_position_comparison_preserves_both_exact_uint_fields() {
        let mut bytes = header();
        bytes.extend([43, 9, 2]);
        let expected = parse_sriv(&bytes).unwrap();
        assert_eq!(expected.operations[0].kind, OpKind::StrokePosition);
        assert_eq!(expected.operations[0].kind.to_string(), "strokePosition");
        assert!(compare_sriv(&expected, &expected).is_ok());
        for (index, name) in ["strokeposition_paint_id", "strokeposition_value"]
            .into_iter()
            .enumerate()
        {
            let mut actual = expected.clone();
            actual.operations[0].fields[index].value = Value::Uint(1);
            assert_eq!(
                compare_sriv(&expected, &actual).unwrap_err().field,
                Some(name)
            );
        }
    }

    #[test]
    fn parses_and_compares_instanced_mesh_operations() {
        let mut bytes = header();
        bytes.extend([39, 7, 1, 40, 7, 1]);
        for value in 0..12 {
            bytes.extend(float(value as f32));
        }
        bytes.extend([41, 1, 2, 3, 4, 7]);
        let parsed = parse_sriv(&bytes).unwrap();
        assert_eq!(parsed.operations.len(), 3);
        assert_eq!(parsed.operations[1].fields.len(), 14);
        assert_eq!(parsed.operations[2].kind, OpKind::DrawImageMeshInstanced);
        assert!(compare_sriv(&parsed, &parsed).is_ok());
        let mut changed = parsed.clone();
        changed.operations[1].fields[13].value = Value::Float(0.0f32.to_bits());
        assert_eq!(
            compare_sriv(&parsed, &changed).unwrap_err().field,
            Some("additiveness")
        );
    }

    #[test]
    fn parses_every_sriv_v1_operation() {
        let mut bytes = header();
        bytes.extend([0, 0, 4, 1, 0]); // buffer 0, 4 bytes, vertex, flags 0
        bytes.extend([14, 0]);
        bytes.extend(float(3.0));
        bytes.extend([1, 0, 1, 0xff, 0x01]); // linear gradient, id 0, 1 stop, color 255
        bytes.extend(float(0.5));
        for value in [0.0, 1.0, 2.0, 3.0] {
            bytes.extend(float(value));
        }
        bytes.extend([2, 1, 0]); // radial gradient, id 1, no stops
        for value in [4.0, 5.0, 6.0] {
            bytes.extend(float(value));
        }
        bytes.extend([3, 0, 5, 0, 6, 0, 2, 0xaa, 0xbb]);
        bytes.extend([7, 8, 9]);
        for value in [1.0, 0.0, 0.0, 1.0, 2.0, 3.0] {
            bytes.extend(float(value));
        }
        bytes.extend([10, 0, 0, 11, 0, 12, 0, 3]);
        bytes.extend(float(0.75));
        bytes.extend([13, 0, 3]);
        bytes.extend(float(0.5));
        bytes.extend([0, 0, 0]);
        bytes.extend([16, 0, 1, 2, 1]);
        bytes.extend(float(7.0));
        bytes.extend(float(8.0));
        bytes.extend([17, 0, 18, 0, 1]);
        for op in [20, 21, 23, 24, 26, 27] {
            bytes.extend([op, 0, 1]);
        }
        for op in [22, 25] {
            bytes.extend([op, 0]);
            bytes.extend(float(2.0));
        }
        bytes.extend([28, 29]);
        bytes.extend(varuint(640));
        bytes.extend(varuint(480));
        bytes.push(30);
        bytes.extend(float(0.25));

        let parsed = parse_sriv(&bytes).unwrap();
        assert_eq!(parsed.version, 1);
        assert_eq!(parsed.operations.len(), 28);
        assert_eq!(parsed.operations.last().unwrap().frame, 1);
    }

    #[test]
    fn rejects_bad_header_version_unknown_op_and_truncation() {
        assert!(
            parse_sriv(b"NOPE\x01")
                .unwrap_err()
                .message
                .contains("header")
        );
        assert!(
            parse_sriv(b"SRIV\x02")
                .unwrap_err()
                .message
                .contains("version")
        );
        assert!(
            parse_sriv(b"SRIV\x01\x04")
                .unwrap_err()
                .message
                .contains("unknown")
        );
        assert!(
            parse_sriv(b"SRIV\x01\x09\0")
                .unwrap_err()
                .message
                .contains("truncated")
        );
    }

    #[test]
    fn rejects_noncanonical_and_overflowing_varuints() {
        assert!(
            parse_sriv(b"SRIV\x81\0")
                .unwrap_err()
                .message
                .contains("non-canonical")
        );
        let mut bytes = b"SRIV".to_vec();
        bytes.extend([0xff; 10]);
        assert!(parse_sriv(&bytes).unwrap_err().message.contains("overflow"));
    }

    #[test]
    fn comparator_uses_epsilon_and_reports_first_field() {
        fn thickness(value: f32) -> Sriv {
            let mut bytes = header();
            bytes.extend([22, 0]);
            bytes.extend(float(value));
            parse_sriv(&bytes).unwrap()
        }
        assert!(compare_sriv(&thickness(1.0), &thickness(1.0009)).is_ok());
        let difference = compare_sriv(&thickness(1.0), &thickness(1.002)).unwrap_err();
        assert_eq!(difference.operation, 0);
        assert_eq!(difference.field, Some("value"));
        assert!(difference.to_string().contains("thickness"));
    }

    #[test]
    fn comparator_scales_finite_scalar_tolerance_with_magnitude() {
        assert!(floats_match(1000.0_f32.to_bits(), 1000.008_f32.to_bits()));
        assert!(!floats_match(100.0_f32.to_bits(), 100.003_f32.to_bits()));
        assert!(floats_match(
            (-1000.0_f32).to_bits(),
            (-1000.008_f32).to_bits()
        ));
    }

    #[test]
    fn comparator_uses_largest_coordinate_and_vector_distance() {
        let expected = Value::Vec2(1000.0_f32.to_bits(), 0.0_f32.to_bits());
        let within = Value::Vec2(1000.007_f32.to_bits(), 0.007_f32.to_bits());
        let outside = Value::Vec2(1000.009_f32.to_bits(), 0.009_f32.to_bits());
        assert!(values_match(&expected, &within));
        assert!(!values_match(&expected, &outside));
    }

    #[test]
    fn comparator_signed_zero_does_not_make_other_coordinate_bit_exact() {
        for swap in [false, true] {
            let vector = |zero: f32, value: f32| {
                if swap {
                    Value::Vec2(value.to_bits(), zero.to_bits())
                } else {
                    Value::Vec2(zero.to_bits(), value.to_bits())
                }
            };
            let expected = vector(-0.0, 1000.0);
            assert!(values_match(&expected, &vector(-0.0, 1000.008)));
            assert!(!values_match(&expected, &vector(-0.0, 1000.012)));
            assert!(!values_match(&expected, &vector(0.0, 1000.0)));
            assert!(!values_match(&expected, &vector(0.0001, 1000.0)));
        }
    }

    #[test]
    fn comparator_nonfinite_vectors_still_require_all_component_bits() {
        for special in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for swap in [false, true] {
                let vector = |special: f32, value: f32| {
                    if swap {
                        Value::Vec2(value.to_bits(), special.to_bits())
                    } else {
                        Value::Vec2(special.to_bits(), value.to_bits())
                    }
                };
                let expected = vector(special, 1000.0);
                assert!(values_match(&expected, &vector(special, 1000.0)));
                assert!(!values_match(&expected, &vector(special, 1000.008)));
                assert!(!values_match(
                    &expected,
                    &vector(f32::from_bits(special.to_bits() ^ 1), 1000.0)
                ));
            }
        }
    }

    #[test]
    fn comparator_compares_special_float_bits() {
        assert!(floats_match(f32::NAN.to_bits(), f32::NAN.to_bits()));
        assert!(!floats_match(
            f32::NAN.to_bits(),
            f32::from_bits(f32::NAN.to_bits() + 1).to_bits()
        ));
        assert!(!floats_match((-0.0f32).to_bits(), 0.0f32.to_bits()));
        assert!(floats_match(
            f32::INFINITY.to_bits(),
            f32::INFINITY.to_bits()
        ));
        assert!(!floats_match(
            f32::INFINITY.to_bits(),
            f32::NEG_INFINITY.to_bits()
        ));
    }
}
