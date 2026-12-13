//! Zero-panic decoder and uniform UBO packer for canonical `NXIF` RSTB v4
//! section (`tag = 129`) emitted by Primer's shader hook compiler.

use std::collections::HashMap;

use crate::{ColorInt, ShaderAssetError};

/// Private RSTB v4 section tag carrying canonical `NXIF` shader hook metadata.
pub const NUX_INTERFACE_SECTION: u8 = 129;

const NXIF_MAGIC: [u8; 4] = *b"NXIF";
const NXIF_VERSION: u8 = 1;
const MAX_INPUTS_UBO_BYTES: u32 = 4096;

/// Which Primer shader hook contract a compiled shader targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ShaderHookKind {
    Surface = 0,
    LayerEffect = 1,
    Paint = 2,
}

impl ShaderHookKind {
    pub fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Surface),
            1 => Some(Self::LayerEffect),
            2 => Some(Self::Paint),
            _ => None,
        }
    }
}

/// Geometry source driven by the shader hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ShaderGeometryKind {
    Quad = 0,
    Grid = 1,
    Custom = 2,
}

impl ShaderGeometryKind {
    pub fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Quad),
            1 => Some(Self::Grid),
            2 => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Supported uniform field types in `struct Inputs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum UniformFieldKind {
    F32 = 0,
    Vec2 = 1,
    Vec3 = 2,
    Vec4 = 3,
    Color = 4,
    Bool = 5,
    U32 = 6,
    I32 = 7,
}

impl UniformFieldKind {
    pub fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::F32),
            1 => Some(Self::Vec2),
            2 => Some(Self::Vec3),
            3 => Some(Self::Vec4),
            4 => Some(Self::Color),
            5 => Some(Self::Bool),
            6 => Some(Self::U32),
            7 => Some(Self::I32),
            _ => None,
        }
    }

    pub fn expected_byte_size(self) -> u32 {
        match self {
            Self::F32 | Self::Bool | Self::U32 | Self::I32 => 4,
            Self::Vec2 => 8,
            Self::Vec3 => 12,
            Self::Vec4 | Self::Color => 16,
        }
    }
}

/// Static read-liveness flags proven by interprocedural `naga` IR inspection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShaderReadFlags {
    pub uses_time: bool,
    pub uses_pointer: bool,
    pub uses_layer: bool,
    pub uses_prev: bool,
    pub uses_stroke_uv: bool,
    pub separate_glyphs: bool,
}

impl ShaderReadFlags {
    pub fn from_bits(bits: u8) -> Option<Self> {
        if bits & !0x3F != 0 {
            return None;
        }
        Some(Self {
            uses_time: (bits & (1 << 0)) != 0,
            uses_pointer: (bits & (1 << 1)) != 0,
            uses_layer: (bits & (1 << 2)) != 0,
            uses_prev: (bits & (1 << 3)) != 0,
            uses_stroke_uv: (bits & (1 << 4)) != 0,
            separate_glyphs: (bits & (1 << 5)) != 0,
        })
    }

    pub fn to_bits(self) -> u8 {
        u8::from(self.uses_time)
            | (u8::from(self.uses_pointer) << 1)
            | (u8::from(self.uses_layer) << 2)
            | (u8::from(self.uses_prev) << 3)
            | (u8::from(self.uses_stroke_uv) << 4)
            | (u8::from(self.separate_glyphs) << 5)
    }
}

/// One reflected field of `struct Inputs` at `@group(1) @binding(0)`.
#[derive(Debug, Clone, PartialEq)]
pub struct UniformField {
    pub name: String,
    pub kind: UniformFieldKind,
    pub byte_offset: u32,
    pub byte_size: u32,
    pub default: Option<[f32; 4]>,
    pub range: Option<(f32, f32)>,
}

/// One reflected user texture slot (`@group(1) @binding(1..=7)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureSlot {
    pub name: String,
    pub group: u8,
    pub binding: u8,
    pub sampled: bool,
}

/// Complete reflected interface decoded from the RSTB v4 `NXIF` section.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderInterface {
    pub hook_kind: ShaderHookKind,
    pub geometry: ShaderGeometryKind,
    pub reads: ShaderReadFlags,
    pub ubo_size: u32,
    pub fields: Vec<UniformField>,
    pub textures: Vec<TextureSlot>,
}

/// Typed runtime uniform value supplied from a `ShaderInput*` scene object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShaderUniformValue {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Color(ColorInt),
    Bool(bool),
    Int(i32),
    Uint(u32),
}

/// Canonical Group 0 `NuxFrame` UBO layout (64 bytes, 16-byte aligned), matching
/// `scripted-resource-compiler/src/shader/hooks.rs`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[repr(C)]
pub struct NuxFrameUniforms {
    /// Width and height of the shader surface in logical CSS pixels.
    pub size: [f32; 2],
    /// Elapsed shader clock in seconds (0 when paused or static).
    pub time: f32,
    /// Delta time since previous tick in seconds.
    pub dt: f32,
    /// Pointer position in surface-local logical pixels.
    pub pointer: [f32; 2],
    /// 1.0 when pointer is pressed, 0.0 otherwise.
    pub pointer_down: f32,
    /// Surface DPI scale factor.
    pub dpi: f32,
    /// Current scroll offset in logical pixels.
    pub scroll: [f32; 2],
    /// Safe-area insets (top, right, bottom, left) — packed as `[top, right]`, `[bottom, left]`.
    pub _pad0: [f32; 2],
    pub safe_area: [f32; 4],
}

impl NuxFrameUniforms {
    pub const BYTE_SIZE: usize = 64;

    pub fn to_le_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut out = [0u8; Self::BYTE_SIZE];
        // Layout matches Primer's `struct NuxFrame` (first 8 f32s = 32 bytes):
        //   time, dt, width, height, pixel_ratio, pointer_x, pointer_y, pointer_down
        // followed by 32 bytes of extended frame tail (scroll, pad, safe_area).
        let floats = [
            self.time,
            self.dt,
            self.size[0],
            self.size[1],
            self.dpi,
            self.pointer[0],
            self.pointer[1],
            self.pointer_down,
            self.scroll[0],
            self.scroll[1],
            self._pad0[0],
            self._pad0[1],
            self.safe_area[0],
            self.safe_area[1],
            self.safe_area[2],
            self.safe_area[3],
        ];
        for (i, f) in floats.iter().enumerate() {
            let start = i * 4;
            out[start..start + 4].copy_from_slice(&f.to_le_bytes());
        }
        out
    }
}

fn color_int_to_rgba_f32(color: ColorInt) -> [f32; 4] {
    let a = ((color >> 24) & 0xFF) as f32 / 255.0;
    let r = ((color >> 16) & 0xFF) as f32 / 255.0;
    let g = ((color >> 8) & 0xFF) as f32 / 255.0;
    let b = (color & 0xFF) as f32 / 255.0;
    [r, g, b, a]
}

fn clamp_range(v: f32, range: Option<(f32, f32)>) -> f32 {
    if !v.is_finite() {
        return range.map_or(0.0, |(lo, _)| lo);
    }
    match range {
        Some((lo, hi)) => v.clamp(lo, hi),
        None => v,
    }
}

fn clamp_u32_range(v: u32, range: Option<(f32, f32)>) -> u32 {
    let Some((lo, hi)) = range else {
        return v;
    };
    let lo_f = f64::from(lo);
    let hi_f = f64::from(hi);
    let lo_u = if !lo_f.is_finite() || lo_f <= 0.0 {
        0u32
    } else if lo_f >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        lo_f.ceil() as u32
    };
    let hi_u = if !hi_f.is_finite() || hi_f >= f64::from(u32::MAX) {
        u32::MAX
    } else if hi_f <= 0.0 {
        0u32
    } else {
        hi_f.floor() as u32
    };
    if lo_u <= hi_u { v.clamp(lo_u, hi_u) } else { v }
}

fn clamp_i32_range(v: i32, range: Option<(f32, f32)>) -> i32 {
    let Some((lo, hi)) = range else {
        return v;
    };
    let lo_f = f64::from(lo);
    let hi_f = f64::from(hi);
    let lo_i = if !lo_f.is_finite() || lo_f <= f64::from(i32::MIN) {
        i32::MIN
    } else if lo_f >= f64::from(i32::MAX) {
        i32::MAX
    } else {
        lo_f.ceil() as i32
    };
    let hi_i = if !hi_f.is_finite() || hi_f >= f64::from(i32::MAX) {
        i32::MAX
    } else if hi_f <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        hi_f.floor() as i32
    };
    if lo_i <= hi_i { v.clamp(lo_i, hi_i) } else { v }
}

impl ShaderInterface {
    /// Packs `values` (keyed by `Inputs` field name) into a 16-byte-aligned UBO
    /// buffer sized `self.ubo_size`, applying field defaults and range clamps.
    pub fn pack_inputs_ubo(&self, values: &HashMap<String, ShaderUniformValue>) -> Vec<u8> {
        let mut buf = vec![0u8; self.ubo_size as usize];
        for field in &self.fields {
            let offset = field.byte_offset as usize;
            let size = field.byte_size as usize;
            let Some(slot) = buf.get_mut(offset..offset.saturating_add(size)) else {
                continue;
            };
            let override_val = values.get(&field.name).copied();
            match field.kind {
                UniformFieldKind::F32 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Float(v)) => v,
                        Some(ShaderUniformValue::Int(v)) => v as f32,
                        Some(ShaderUniformValue::Uint(v)) => v as f32,
                        _ => field.default.map_or(0.0, |d| d[0]),
                    };
                    let v = clamp_range(raw, field.range);
                    if let Some(dst) = slot.get_mut(0..4) {
                        dst.copy_from_slice(&v.to_le_bytes());
                    }
                }
                UniformFieldKind::Vec2 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Vec2(v)) => v,
                        _ => field.default.map_or([0.0, 0.0], |d| [d[0], d[1]]),
                    };
                    for (i, comp) in raw.into_iter().enumerate() {
                        let v = clamp_range(comp, field.range);
                        if let Some(dst) = slot.get_mut(i * 4..i * 4 + 4) {
                            dst.copy_from_slice(&v.to_le_bytes());
                        }
                    }
                }
                UniformFieldKind::Vec3 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Vec3(v)) => v,
                        _ => field
                            .default
                            .map_or([0.0, 0.0, 0.0], |d| [d[0], d[1], d[2]]),
                    };
                    for (i, comp) in raw.into_iter().enumerate() {
                        let v = clamp_range(comp, field.range);
                        if let Some(dst) = slot.get_mut(i * 4..i * 4 + 4) {
                            dst.copy_from_slice(&v.to_le_bytes());
                        }
                    }
                }
                UniformFieldKind::Vec4 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Vec4(v)) => v,
                        Some(ShaderUniformValue::Color(c)) => color_int_to_rgba_f32(c),
                        _ => field.default.unwrap_or([0.0, 0.0, 0.0, 0.0]),
                    };
                    for (i, comp) in raw.into_iter().enumerate() {
                        let v = clamp_range(comp, field.range);
                        if let Some(dst) = slot.get_mut(i * 4..i * 4 + 4) {
                            dst.copy_from_slice(&v.to_le_bytes());
                        }
                    }
                }
                UniformFieldKind::Color => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Color(c)) => color_int_to_rgba_f32(c),
                        Some(ShaderUniformValue::Vec4(v)) => v,
                        _ => field.default.unwrap_or([1.0, 1.0, 1.0, 1.0]),
                    };
                    for (i, comp) in raw.into_iter().enumerate() {
                        let v = clamp_range(comp, field.range);
                        if let Some(dst) = slot.get_mut(i * 4..i * 4 + 4) {
                            dst.copy_from_slice(&v.to_le_bytes());
                        }
                    }
                }
                UniformFieldKind::Bool => {
                    let b: u32 = match override_val {
                        Some(ShaderUniformValue::Bool(v)) => u32::from(v),
                        Some(ShaderUniformValue::Float(v)) => u32::from(v != 0.0),
                        Some(ShaderUniformValue::Uint(v)) => u32::from(v != 0),
                        Some(ShaderUniformValue::Int(v)) => u32::from(v != 0),
                        _ => u32::from(field.default.is_some_and(|d| d[0] != 0.0)),
                    };
                    if let Some(dst) = slot.get_mut(0..4) {
                        dst.copy_from_slice(&b.to_le_bytes());
                    }
                }
                UniformFieldKind::U32 => {
                    let raw: u32 = match override_val {
                        Some(ShaderUniformValue::Uint(v)) => v,
                        Some(ShaderUniformValue::Int(v)) => v.max(0) as u32,
                        Some(ShaderUniformValue::Float(v)) => {
                            let f = clamp_range(v, field.range);
                            if f <= 0.0 {
                                0
                            } else if f >= u32::MAX as f32 {
                                u32::MAX
                            } else {
                                f as u32
                            }
                        }
                        _ => field.default.map_or(0, |d| d[0].max(0.0) as u32),
                    };
                    let u = clamp_u32_range(raw, field.range);
                    if let Some(dst) = slot.get_mut(0..4) {
                        dst.copy_from_slice(&u.to_le_bytes());
                    }
                }
                UniformFieldKind::I32 => {
                    let raw: i32 = match override_val {
                        Some(ShaderUniformValue::Int(v)) => v,
                        Some(ShaderUniformValue::Uint(v)) => i32::try_from(v).unwrap_or(i32::MAX),
                        Some(ShaderUniformValue::Float(v)) => clamp_range(v, field.range) as i32,
                        _ => field.default.map_or(0, |d| d[0] as i32),
                    };
                    let iv = clamp_i32_range(raw, field.range);
                    if let Some(dst) = slot.get_mut(0..4) {
                        dst.copy_from_slice(&iv.to_le_bytes());
                    }
                }
            }
        }
        buf
    }
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Option<u8> {
    let val = *bytes.get(*cursor)?;
    *cursor += 1;
    Some(val)
}

fn read_u16(bytes: &[u8], cursor: &mut usize) -> Option<u16> {
    let end = cursor.checked_add(2)?;
    let slice: [u8; 2] = bytes.get(*cursor..end)?.try_into().ok()?;
    *cursor = end;
    Some(u16::from_le_bytes(slice))
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let end = cursor.checked_add(4)?;
    let slice: [u8; 4] = bytes.get(*cursor..end)?.try_into().ok()?;
    *cursor = end;
    Some(u32::from_le_bytes(slice))
}

fn read_f32(bytes: &[u8], cursor: &mut usize) -> Option<f32> {
    let val = f32::from_bits(read_u32(bytes, cursor)?);
    val.is_finite().then_some(val)
}

fn read_string(bytes: &[u8], cursor: &mut usize) -> Option<String> {
    let len = usize::from(read_u16(bytes, cursor)?);
    let end = cursor.checked_add(len)?;
    let raw = bytes.get(*cursor..end)?;
    *cursor = end;
    std::str::from_utf8(raw).ok().map(str::to_owned)
}

/// Strictly decode canonical `NXIF` bytes into a [`ShaderInterface`].
/// Rejects unknown versions, invalid flags, out-of-bounds offsets, non-finite
/// floats, and trailing bytes.
pub fn decode_shader_interface(bytes: &[u8]) -> Result<ShaderInterface, ShaderAssetError> {
    let malformed = |why: &str| ShaderAssetError::new(format!("NXIF section malformed: {why}"));
    if bytes.get(0..4) != Some(&NXIF_MAGIC[..]) {
        return Err(malformed("bad magic"));
    }
    let mut cursor = 4usize;
    let version = read_u8(bytes, &mut cursor).ok_or_else(|| malformed("truncated version"))?;
    if version != NXIF_VERSION {
        return Err(malformed("unsupported version"));
    }
    let hook_kind = read_u8(bytes, &mut cursor)
        .and_then(ShaderHookKind::from_wire)
        .ok_or_else(|| malformed("invalid hook kind"))?;
    let geometry = read_u8(bytes, &mut cursor)
        .and_then(ShaderGeometryKind::from_wire)
        .ok_or_else(|| malformed("invalid geometry kind"))?;
    let reads = read_u8(bytes, &mut cursor)
        .and_then(ShaderReadFlags::from_bits)
        .ok_or_else(|| malformed("invalid read flags"))?;
    let ubo_size = read_u32(bytes, &mut cursor).ok_or_else(|| malformed("truncated ubo size"))?;
    if ubo_size > MAX_INPUTS_UBO_BYTES || ubo_size % 16 != 0 {
        return Err(malformed("invalid ubo size or alignment"));
    }
    let field_count =
        usize::from(read_u8(bytes, &mut cursor).ok_or_else(|| malformed("truncated field count"))?);
    let texture_count = usize::from(
        read_u8(bytes, &mut cursor).ok_or_else(|| malformed("truncated texture count"))?,
    );

    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let name =
            read_string(bytes, &mut cursor).ok_or_else(|| malformed("truncated field name"))?;
        if name.is_empty() {
            return Err(malformed("empty field name"));
        }
        let kind = read_u8(bytes, &mut cursor)
            .and_then(UniformFieldKind::from_wire)
            .ok_or_else(|| malformed("invalid field kind"))?;
        let meta_flags =
            read_u8(bytes, &mut cursor).ok_or_else(|| malformed("truncated field flags"))?;
        if meta_flags & !0x03 != 0 {
            return Err(malformed("unknown field metadata bits"));
        }
        let byte_offset =
            read_u32(bytes, &mut cursor).ok_or_else(|| malformed("truncated byte offset"))?;
        let byte_size =
            read_u32(bytes, &mut cursor).ok_or_else(|| malformed("truncated byte size"))?;
        if byte_size < kind.expected_byte_size()
            || byte_offset
                .checked_add(byte_size)
                .is_none_or(|end| end > ubo_size)
        {
            return Err(malformed("field offset/size exceeds ubo"));
        }
        let default = if (meta_flags & 1) != 0 {
            Some([
                read_f32(bytes, &mut cursor).ok_or_else(|| malformed("invalid default[0]"))?,
                read_f32(bytes, &mut cursor).ok_or_else(|| malformed("invalid default[1]"))?,
                read_f32(bytes, &mut cursor).ok_or_else(|| malformed("invalid default[2]"))?,
                read_f32(bytes, &mut cursor).ok_or_else(|| malformed("invalid default[3]"))?,
            ])
        } else {
            None
        };
        let range = if (meta_flags & 2) != 0 {
            let lo = read_f32(bytes, &mut cursor).ok_or_else(|| malformed("invalid range lo"))?;
            let hi = read_f32(bytes, &mut cursor).ok_or_else(|| malformed("invalid range hi"))?;
            if lo > hi {
                return Err(malformed("range lo > hi"));
            }
            Some((lo, hi))
        } else {
            None
        };
        fields.push(UniformField {
            name,
            kind,
            byte_offset,
            byte_size,
            default,
            range,
        });
    }

    let mut textures = Vec::with_capacity(texture_count);
    for _ in 0..texture_count {
        let name =
            read_string(bytes, &mut cursor).ok_or_else(|| malformed("truncated texture name"))?;
        if name.is_empty() {
            return Err(malformed("empty texture name"));
        }
        let group =
            read_u8(bytes, &mut cursor).ok_or_else(|| malformed("truncated texture group"))?;
        let binding =
            read_u8(bytes, &mut cursor).ok_or_else(|| malformed("truncated texture binding"))?;
        let sampled_byte =
            read_u8(bytes, &mut cursor).ok_or_else(|| malformed("truncated texture sampled"))?;
        if sampled_byte > 1 {
            return Err(malformed("invalid texture sampled flag"));
        }
        textures.push(TextureSlot {
            name,
            group,
            binding,
            sampled: sampled_byte == 1,
        });
    }

    if cursor != bytes.len() {
        return Err(malformed("trailing bytes"));
    }

    Ok(ShaderInterface {
        hook_kind,
        geometry,
        reads,
        ubo_size,
        fields,
        textures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_nxif_bytes() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"NXIF");
        b.push(1); // version
        b.push(ShaderHookKind::Surface as u8);
        b.push(ShaderGeometryKind::Quad as u8);
        b.push(
            ShaderReadFlags {
                uses_time: true,
                uses_pointer: false,
                uses_layer: false,
                uses_prev: false,
                uses_stroke_uv: false,
                separate_glyphs: false,
            }
            .to_bits(),
        );
        b.extend_from_slice(&32u32.to_le_bytes()); // ubo_size
        b.push(2); // field_count
        b.push(1); // texture_count

        // Field 0: speed: f32 @ 0, default=0.5, range=0..2
        b.extend_from_slice(&5u16.to_le_bytes());
        b.extend_from_slice(b"speed");
        b.push(UniformFieldKind::F32 as u8);
        b.push(0x03); // has default + range
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        for v in [0.5f32, 0.0, 0.0, 0.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&0.0f32.to_le_bytes());
        b.extend_from_slice(&2.0f32.to_le_bytes());

        // Field 1: tint: Color @ 16, default=[1, 0, 0, 1]
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(b"tint");
        b.push(UniformFieldKind::Color as u8);
        b.push(0x01); // default only
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&16u32.to_le_bytes());
        for v in [1.0f32, 0.0, 0.0, 1.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }

        // Texture 0: art @ (1, 1)
        b.extend_from_slice(&3u16.to_le_bytes());
        b.extend_from_slice(b"art");
        b.push(1);
        b.push(1);
        b.push(1);
        b
    }

    #[test]
    fn decodes_nxif_and_packs_ubo_with_defaults_and_clamping() {
        let bytes = sample_nxif_bytes();
        let iface = decode_shader_interface(&bytes).expect("valid NXIF");
        assert_eq!(iface.hook_kind, ShaderHookKind::Surface);
        assert_eq!(iface.geometry, ShaderGeometryKind::Quad);
        assert!(iface.reads.uses_time);
        assert!(!iface.reads.uses_pointer);
        assert_eq!(iface.ubo_size, 32);
        assert_eq!(iface.fields.len(), 2);
        assert_eq!(iface.textures.len(), 1);

        // Default packing (no overrides)
        let ubo_default = iface.pack_inputs_ubo(&HashMap::new());
        assert_eq!(ubo_default.len(), 32);
        assert_eq!(
            f32::from_le_bytes(ubo_default[0..4].try_into().unwrap()),
            0.5
        );
        assert_eq!(
            f32::from_le_bytes(ubo_default[16..20].try_into().unwrap()),
            1.0
        );

        // Override packing with clamping + ColorInt conversion (0xFF0080FF -> r=0, g=128/255, b=1, a=1)
        let mut overrides = HashMap::new();
        overrides.insert("speed".to_owned(), ShaderUniformValue::Float(99.0));
        overrides.insert("tint".to_owned(), ShaderUniformValue::Color(0xFF00_80FF));
        let ubo = iface.pack_inputs_ubo(&overrides);
        assert_eq!(f32::from_le_bytes(ubo[0..4].try_into().unwrap()), 2.0);
        assert_eq!(f32::from_le_bytes(ubo[16..20].try_into().unwrap()), 0.0);
        assert!(
            (f32::from_le_bytes(ubo[20..24].try_into().unwrap()) - (128.0 / 255.0)).abs() < 1e-6
        );
        assert_eq!(f32::from_le_bytes(ubo[24..28].try_into().unwrap()), 1.0);
        assert_eq!(f32::from_le_bytes(ubo[28..32].try_into().unwrap()), 1.0);
    }

    #[test]
    fn rejects_malformed_and_trailing_nxif() {
        assert!(decode_shader_interface(b"").is_err());
        assert!(decode_shader_interface(b"NOPE").is_err());
        let mut trailing = sample_nxif_bytes();
        trailing.push(0);
        assert!(decode_shader_interface(&trailing).is_err());
        let truncated = &sample_nxif_bytes()[..12];
        assert!(decode_shader_interface(truncated).is_err());
    }

    #[test]
    fn packs_nux_frame_in_primer_abi_field_order() {
        let frame = NuxFrameUniforms {
            size: [320.0, 240.0],
            time: 1.25,
            dt: 0.016,
            pointer: [42.0, 84.0],
            pointer_down: 1.0,
            dpi: 2.0,
            scroll: [10.0, 20.0],
            _pad0: [0.0, 0.0],
            safe_area: [1.0, 2.0, 3.0, 4.0],
        };
        let bytes = frame.to_le_bytes();
        let read_f32 =
            |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(read_f32(0), 1.25); // time
        assert_eq!(read_f32(4), 0.016); // dt
        assert_eq!(read_f32(8), 320.0); // width
        assert_eq!(read_f32(12), 240.0); // height
        assert_eq!(read_f32(16), 2.0); // pixel_ratio
        assert_eq!(read_f32(20), 42.0); // pointer_x
        assert_eq!(read_f32(24), 84.0); // pointer_y
        assert_eq!(read_f32(28), 1.0); // pointer_down
    }

    #[test]
    fn clamps_typed_integer_uniforms_without_f32_precision_loss() {
        let iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 16,
            fields: vec![
                UniformField {
                    name: "count".to_owned(),
                    kind: UniformFieldKind::I32,
                    byte_offset: 0,
                    byte_size: 4,
                    default: Some([2.0, 0.0, 0.0, 0.0]),
                    range: Some((-5.0, 10.0)),
                },
                UniformField {
                    name: "seed".to_owned(),
                    kind: UniformFieldKind::U32,
                    byte_offset: 4,
                    byte_size: 4,
                    default: Some([0.0, 0.0, 0.0, 0.0]),
                    range: None,
                },
                UniformField {
                    name: "steps".to_owned(),
                    kind: UniformFieldKind::U32,
                    byte_offset: 8,
                    byte_size: 4,
                    default: Some([4.0, 0.0, 0.0, 0.0]),
                    range: Some((1.0, 8.0)),
                },
            ],
            textures: Vec::new(),
        };
        let mut overrides = HashMap::new();
        overrides.insert("count".to_owned(), ShaderUniformValue::Int(99));
        overrides.insert("seed".to_owned(), ShaderUniformValue::Uint(3_000_000_001));
        overrides.insert("steps".to_owned(), ShaderUniformValue::Uint(50));
        let ubo = iface.pack_inputs_ubo(&overrides);
        assert_eq!(i32::from_le_bytes(ubo[0..4].try_into().unwrap()), 10);
        assert_eq!(
            u32::from_le_bytes(ubo[4..8].try_into().unwrap()),
            3_000_000_001
        );
        assert_eq!(u32::from_le_bytes(ubo[8..12].try_into().unwrap()), 8);
    }
}
