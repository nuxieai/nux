//! Exact string/enum mappings from upstream lua_gpu.cpp at e949498e.
use super::*;

#[cold]
#[inline(never)]
fn invalid_enum(kind: &str, value: &str) -> Box<Error> {
    ore_runtime_fmt(format_args!("invalid {kind}: {value}"))
}

#[inline(never)]
pub(super) fn lookup_enum_name(value: &str, kind: &str, names: &[&str]) -> OreResult<usize> {
    names
        .iter()
        .position(|candidate| *candidate == value)
        .ok_or_else(|| invalid_enum(kind, value))
}

#[inline(never)]
pub(super) fn buffer_usage(value: &str) -> OreResult<BufferUsage> {
    match value {
        "vertex" => Ok(BufferUsage::vertex),
        "index" => Ok(BufferUsage::index),
        "uniform" => Ok(BufferUsage::uniform),
        _ => Err(ore_runtime_fmt(format_args!(
            "invalid BufferUsage '{value}' (expected 'vertex', 'index', or 'uniform')"
        ))),
    }
}

pub(super) const TEXTURE_FORMAT_NAMES: &[&str] = &[
    "r8unorm",
    "rg8unorm",
    "rgba8unorm",
    "bgra8unorm",
    "rgba16float",
    "rg16float",
    "r16float",
    "rgba32float",
    "rgb10a2unorm",
    "rg11b10ufloat",
    "depth16unorm",
    "depth24plus-stencil8",
    "depth32float",
    "depth32float-stencil8",
    "bc1-rgba-unorm",
    "bc3-rgba-unorm",
    "bc7-rgba-unorm",
    "etc2-rgb8unorm",
    "etc2-rgba8unorm",
    "astc-4x4-unorm",
    "astc-6x6-unorm",
    "astc-8x8-unorm",
];

const TEXTURE_FORMAT_VALUES: &[TextureFormat] = &[
    TextureFormat::r8unorm,
    TextureFormat::rg8unorm,
    TextureFormat::rgba8unorm,
    TextureFormat::bgra8unorm,
    TextureFormat::rgba16float,
    TextureFormat::rg16float,
    TextureFormat::r16float,
    TextureFormat::rgba32float,
    TextureFormat::rgb10a2unorm,
    TextureFormat::r11g11b10float,
    TextureFormat::depth16unorm,
    TextureFormat::depth24plusStencil8,
    TextureFormat::depth32float,
    TextureFormat::depth32floatStencil8,
    TextureFormat::bc1unorm,
    TextureFormat::bc3unorm,
    TextureFormat::bc7unorm,
    TextureFormat::etc2rgb8,
    TextureFormat::etc2rgba8,
    TextureFormat::astc4x4,
    TextureFormat::astc6x6,
    TextureFormat::astc8x8,
];

#[inline(never)]
pub(super) fn texture_format(value: &str) -> OreResult<TextureFormat> {
    let idx = lookup_enum_name(value, "TextureFormat", TEXTURE_FORMAT_NAMES)?;
    TEXTURE_FORMAT_VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| invalid_enum("TextureFormat", value))
}

#[inline(never)]
pub(super) fn opt_texture_format(
    slot: &mut TextureFormat,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "TextureFormat", TEXTURE_FORMAT_NAMES)?
        && let Some(val) = TEXTURE_FORMAT_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const TEXTURE_TYPE_NAMES: &[&str] = &["2d", "cube", "3d", "2d-array"];
const TEXTURE_TYPE_VALUES: &[TextureType] = &[
    TextureType::texture2D,
    TextureType::cube,
    TextureType::texture3D,
    TextureType::array2D,
];

#[inline(never)]
pub(super) fn texture_type(value: &str) -> OreResult<TextureType> {
    let idx = lookup_enum_name(value, "TextureType", TEXTURE_TYPE_NAMES)?;
    TEXTURE_TYPE_VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| invalid_enum("TextureType", value))
}

#[inline(never)]
pub(super) fn opt_texture_type(
    slot: &mut TextureType,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "TextureType", TEXTURE_TYPE_NAMES)?
        && let Some(val) = TEXTURE_TYPE_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const COMPARE_NAMES: &[&str] = &[
    "never",
    "less",
    "equal",
    "less-equal",
    "greater",
    "not-equal",
    "greater-equal",
    "always",
];
const COMPARE_VALUES: &[CompareFunction] = &[
    CompareFunction::never,
    CompareFunction::less,
    CompareFunction::equal,
    CompareFunction::lessEqual,
    CompareFunction::greater,
    CompareFunction::notEqual,
    CompareFunction::greaterEqual,
    CompareFunction::always,
];

#[inline(never)]
pub(super) fn compare(value: &str) -> OreResult<CompareFunction> {
    let idx = lookup_enum_name(value, "CompareFunction", COMPARE_NAMES)?;
    COMPARE_VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| invalid_enum("CompareFunction", value))
}

#[inline(never)]
pub(super) fn opt_compare(
    slot: &mut CompareFunction,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "CompareFunction", COMPARE_NAMES)?
        && let Some(val) = COMPARE_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const FILTER_NAMES: &[&str] = &["nearest", "linear"];
const FILTER_VALUES: &[Filter] = &[Filter::nearest, Filter::linear];

#[inline(never)]
pub(super) fn opt_filter(
    slot: &mut Filter,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "Filter", FILTER_NAMES)?
        && let Some(val) = FILTER_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const WRAP_MODE_NAMES: &[&str] = &["repeat", "mirror-repeat", "clamp-to-edge"];
const WRAP_MODE_VALUES: &[WrapMode] = &[
    WrapMode::repeat,
    WrapMode::mirrorRepeat,
    WrapMode::clampToEdge,
];

#[inline(never)]
pub(super) fn opt_wrap_mode(
    slot: &mut WrapMode,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "WrapMode", WRAP_MODE_NAMES)?
        && let Some(val) = WRAP_MODE_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const VERTEX_FORMAT_NAMES: &[&str] = &[
    "float32",
    "float32x2",
    "float32x3",
    "float32x4",
    "uint8x4",
    "unorm8x4",
    "snorm8x4",
    "float16x2",
    "float16x4",
];
const VERTEX_FORMAT_VALUES: &[VertexFormat] = &[
    VertexFormat::float1,
    VertexFormat::float2,
    VertexFormat::float3,
    VertexFormat::float4,
    VertexFormat::uint8x4,
    VertexFormat::unorm8x4,
    VertexFormat::snorm8x4,
    VertexFormat::float16x2,
    VertexFormat::float16x4,
];

#[inline(never)]
pub(super) fn opt_vertex_format(
    slot: &mut VertexFormat,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "VertexFormat", VERTEX_FORMAT_NAMES)?
        && let Some(val) = VERTEX_FORMAT_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const CULL_MODE_NAMES: &[&str] = &["none", "front", "back"];
const CULL_MODE_VALUES: &[CullMode] = &[CullMode::none, CullMode::front, CullMode::back];

#[inline(never)]
pub(super) fn opt_cull_mode(
    slot: &mut CullMode,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "CullMode", CULL_MODE_NAMES)?
        && let Some(val) = CULL_MODE_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const TOPOLOGY_NAMES: &[&str] = &[
    "triangle-list",
    "triangle-strip",
    "line-list",
    "line-strip",
    "point-list",
];
const TOPOLOGY_VALUES: &[PrimitiveTopology] = &[
    PrimitiveTopology::triangleList,
    PrimitiveTopology::triangleStrip,
    PrimitiveTopology::lineList,
    PrimitiveTopology::lineStrip,
    PrimitiveTopology::pointList,
];

#[inline(never)]
pub(super) fn opt_topology(
    slot: &mut PrimitiveTopology,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "PrimitiveTopology", TOPOLOGY_NAMES)?
        && let Some(val) = TOPOLOGY_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const BLEND_FACTOR_NAMES: &[&str] = &[
    "zero",
    "one",
    "src",
    "one-minus-src",
    "src-alpha",
    "one-minus-src-alpha",
    "dst",
    "one-minus-dst",
    "dst-alpha",
    "one-minus-dst-alpha",
    "src-alpha-saturated",
    "constant",
    "one-minus-constant",
];
const BLEND_FACTOR_VALUES: &[BlendFactor] = &[
    BlendFactor::zero,
    BlendFactor::one,
    BlendFactor::srcColor,
    BlendFactor::oneMinusSrcColor,
    BlendFactor::srcAlpha,
    BlendFactor::oneMinusSrcAlpha,
    BlendFactor::dstColor,
    BlendFactor::oneMinusDstColor,
    BlendFactor::dstAlpha,
    BlendFactor::oneMinusDstAlpha,
    BlendFactor::srcAlphaSaturated,
    BlendFactor::blendColor,
    BlendFactor::oneMinusBlendColor,
];

#[inline(never)]
pub(super) fn opt_blend_factor(
    slot: &mut BlendFactor,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "BlendFactor", BLEND_FACTOR_NAMES)?
        && let Some(val) = BLEND_FACTOR_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const BLEND_OP_NAMES: &[&str] = &["add", "subtract", "reverse-subtract", "min", "max"];
const BLEND_OP_VALUES: &[BlendOp] = &[
    BlendOp::add,
    BlendOp::subtract,
    BlendOp::reverseSubtract,
    BlendOp::min,
    BlendOp::max,
];

#[inline(never)]
pub(super) fn opt_blend_op(
    slot: &mut BlendOp,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "BlendOp", BLEND_OP_NAMES)?
        && let Some(val) = BLEND_OP_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const WINDING_NAMES: &[&str] = &["cw", "ccw"];
const WINDING_VALUES: &[FaceWinding] = &[FaceWinding::clockwise, FaceWinding::counterClockwise];

#[inline(never)]
pub(super) fn opt_winding(
    slot: &mut FaceWinding,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "FaceWinding", WINDING_NAMES)?
        && let Some(val) = WINDING_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}

const STENCIL_OP_NAMES: &[&str] = &[
    "keep",
    "zero",
    "replace",
    "increment-clamp",
    "decrement-clamp",
    "invert",
    "increment-wrap",
    "decrement-wrap",
];
const STENCIL_OP_VALUES: &[StencilOp] = &[
    StencilOp::keep,
    StencilOp::zero,
    StencilOp::replace,
    StencilOp::incrementClamp,
    StencilOp::decrementClamp,
    StencilOp::invert,
    StencilOp::incrementWrap,
    StencilOp::decrementWrap,
];

#[inline(never)]
pub(super) fn opt_stencil_op(
    slot: &mut StencilOp,
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<()> {
    if let Some(idx) = opt_enum_index(table, loan, key, "StencilOp", STENCIL_OP_NAMES)?
        && let Some(val) = STENCIL_OP_VALUES.get(idx).copied()
    {
        *slot = val;
    }
    Ok(())
}
