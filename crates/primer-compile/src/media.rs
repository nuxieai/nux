//! Publish-time media generation steps, their descriptions, and the
//! compile-time values they resolve to (`nuxie/media`).
//!
//! A step with fixed inputs is evaluated at compile time into a [`MediaStep`],
//! carrying its canonical `recipe` SHA-256 and `revision` SHA-256 (matching the
//! rule that a step is remade only when its own description or an upstream
//! step's chosen result changes). When the host hands a chosen result beside
//! the folder's files ([`ResolvedMedia`]), the step resolves to that asset's
//! path and pixel dimensions; otherwise it resolves to a deterministic
//! stand-in address under [`MEDIA_STANDIN_PREFIX`] with dimensions 0.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::checked::{EnumId, ShapeId};
use crate::render::json_string;

/// The prefix for a stand-in media asset path when no generated result was
/// handed to the compiler (as in `nux check` or tests before generation).
pub const MEDIA_STANDIN_PREFIX: &str = "media/";

/// The refusal id for a media maker step beneath a `source server` line or in
/// a `resource` whose inputs are not known at publish time.
pub const MEDIA_RUNTIME_INPUT_ID: &str = "media.runtime_input";

/// The refusal id for treating a publish-time media resource as a runtime read
/// (`refresh`, `refreshes`, `when`, or a test's `given`).
pub const MEDIA_ASSET_FIXED_ID: &str = "media.asset_fixed";

/// Verified poster picture details for a resolved publish-time video clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedPoster<'a> {
    /// Content-addressed asset path for this clip's retained poster picture
    /// (for example `".nuxie/media/<poster_hash>.jpg"`).
    pub path: &'a str,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// A chosen generated picture handed to the compiler beside the folder's
/// files, keyed by the step's recipe hash ([`MediaStep::recipe`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedMedia<'a> {
    /// The step's canonical recipe hash (64-character lowercase hex).
    pub recipe: &'a str,
    /// The chosen result digest as `"sha256:<64 hex>"`.
    pub chosen: &'a str,
    /// Asset path the compiled scene and manifest name this picture or video by
    /// (for example `".nuxie/media/<hash>.png"`).
    pub path: &'a str,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// Verified clip duration in milliseconds for resolved audio or video clips
    /// (`0` for pictures, 3D models, or when unavailable).
    pub duration_ms: u64,
    /// Verified poster picture path and metadata for a resolved video clip when
    /// a retained poster exists; `None` for pictures or posterless clips.
    pub poster: Option<ResolvedPoster<'a>>,
}

/// One JSON-compatible setting value from a `picture(..., settings=...)` call.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaSetting {
    Text(String),
    Number(f64),
    Bool(bool),
    Null,
    List(Vec<MediaSetting>),
    Object(BTreeMap<String, MediaSetting>),
}

impl MediaSetting {
    /// Writes this setting as canonical JSON (sorted keys for objects).
    pub fn write_json(&self, out: &mut String) {
        match self {
            MediaSetting::Text(text) => out.push_str(&json_string(text)),
            MediaSetting::Number(number) => write_number(out, *number),
            MediaSetting::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            MediaSetting::Null => out.push_str("null"),
            MediaSetting::List(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write_json(out);
                }
                out.push(']');
            }
            MediaSetting::Object(fields) => {
                out.push('{');
                for (index, (key, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_string(key));
                    out.push(':');
                    value.write_json(out);
                }
                out.push('}');
            }
        }
    }
}

/// One upstream reference from a `picture(..., references=...)` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaReference {
    /// Input field name from the author's `references=` shape.
    pub field: String,
    /// Upstream step key this reference reads from.
    pub from_step: String,
    /// Upstream step revision (`hash([upstream.recipe, upstream.chosen])`).
    pub from_revision: String,
}

/// Whether a publish-time [`MediaStep`] generates a still picture, a video clip,
/// a binary glTF 3D model, or an audio clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaKind {
    #[default]
    Picture,
    Video,
    Model3d,
    Audio,
}

/// One publish-time media generation step discovered by compiling the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaStep {
    /// Whether this step makes a still `Picture` or a `Video`.
    pub kind: MediaKind,
    /// Stable key within the Experience: `<resource>` for a direct
    /// `resource lake = picture(...)`, or `<resource>/<let>` inside a chain.
    pub key: String,
    /// Root resource name that reads this step.
    pub resource: String,
    /// Local `let` name inside the chain, or `None` for a direct resource read.
    pub step: Option<String>,
    /// Human-readable call text for `nux check` (for example `hero("a still lake at dawn")`).
    pub call: String,
    /// File path (without `.pr`, matching refusal file names) and 1-based line
    /// where the `picture(...)` call is written.
    pub file: String,
    pub line: u32,
    /// Model id from `model=`.
    pub model: String,
    /// Optional prompt text from `prompt=`.
    pub prompt: Option<String>,
    /// Evaluated `settings=` fields, sorted by field name.
    pub settings: BTreeMap<String, MediaSetting>,
    /// Upstream references from `references=`, in field order.
    pub references: Vec<MediaReference>,
    /// Canonical SHA-256 hex of what this step asks for.
    pub recipe: String,
    /// Canonical SHA-256 hex of `[recipe, chosen]`.
    pub revision: String,
    /// Asset path used by `image` or `video`: the resolved path when supplied,
    /// or a stand-in under [`MEDIA_STANDIN_PREFIX`] otherwise.
    pub address: String,
    /// Poster image path for a [`MediaKind::Video`] step, or `None` for pictures.
    pub poster: Option<String>,
    /// Verified poster dimensions and byte count when a resolved video step
    /// has a retained poster picture; `0` when standing in or unavailable.
    pub poster_width: u32,
    pub poster_height: u32,
    pub poster_bytes: u64,
    pub width: u32,
    pub height: u32,
    /// Duration in seconds for a [`MediaKind::Video`] or [`MediaKind::Audio`]
    /// step (`0.0` for pictures, 3D models, or stand-ins).
    pub seconds: f64,
    /// Chosen result `"sha256:<64 hex>"` when resolved, `None` when standing in.
    pub chosen: Option<String>,
    /// Byte length when resolved, `0` when standing in.
    pub bytes: u64,
}

/// When a media entry is made, as `nux check` lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaWhen {
    Asset,
    Request,
}

impl MediaWhen {
    pub fn word(self) -> &'static str {
        match self {
            MediaWhen::Asset => "asset",
            MediaWhen::Request => "request",
        }
    }
}

/// One row of `nux check`'s media summary table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSummaryRow {
    /// Root resource name or `send server` name.
    pub owner: String,
    /// Call description (for a root resource) or `let` step name (for a send).
    pub subject: String,
    pub when: MediaWhen,
    pub pictures: usize,
}

/// One publish-time `nuxie/media` step that is declared in the Experience but
/// never referenced by any reachable production view, shader, canvas, or 3D
/// scene (nor transitively referenced via `references=` by one that is).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedMediaResource {
    pub kind: MediaKind,
    /// Stable key within the Experience (`<resource>` or `<resource>/<let>`).
    pub key: String,
    /// Root resource name or `send server` name that owns this step.
    pub resource: String,
    /// Local `let` name inside a chain, or `None` for a direct resource read.
    pub step: Option<String>,
    /// File path (without `.pr`, matching `MediaStep::file`) and 1-based line.
    pub file: String,
    pub line: u32,
}

/// A compile-time evaluated Nux value produced by publish-time media evaluation.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaValue {
    Text { value: String, media_step: Option<usize> },
    Number(f64),
    Bool(bool),
    None,
    Some(Box<MediaValue>),
    List(Vec<MediaValue>),
    Enum { of: EnumId, value: usize, word: String },
    Record { shape: ShapeId, fields: Vec<MediaValue> },
}

/// The finite domain of a Level-2 runtime selector (`boolean` or `enum<...>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaFiniteTy {
    Boolean,
    Enum(EnumId),
}

impl MediaFiniteTy {
    pub fn as_ty(self) -> crate::checked::Ty {
        match self {
            MediaFiniteTy::Boolean => crate::checked::Ty::Boolean,
            MediaFiniteTy::Enum(enum_id) => crate::checked::Ty::Enum(enum_id),
        }
    }
}

/// A runtime finite-domain input (`boolean` or `enum<...>`) that a Level-2
/// publish-time media asset expands over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaSelector {
    /// A root `state` slot.
    State { index: usize, ty: MediaFiniteTy },
    /// A root `derive` (used only when its own body reads a non-finite value).
    Derive { index: usize, ty: MediaFiniteTy },
    /// A root non-media `resource`.
    Asked { index: usize, ty: MediaFiniteTy },
    /// A `send server` parameter or runtime `let` local.
    Local { index: usize, ty: MediaFiniteTy },
    /// The root's `here` boolean.
    Here,
}

impl MediaSelector {
    pub fn finite_ty(self) -> MediaFiniteTy {
        match self {
            MediaSelector::State { ty, .. }
            | MediaSelector::Derive { ty, .. }
            | MediaSelector::Asked { ty, .. }
            | MediaSelector::Local { ty, .. } => ty,
            MediaSelector::Here => MediaFiniteTy::Boolean,
        }
    }
}

/// One concrete combination of selector values and its evaluated [`MediaValue`]
/// in a Level-2 publish-time media lookup table.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaCase {
    pub values: Vec<MediaValue>,
    pub result: MediaValue,
}

/// The compile-time resolved value of a publish-time media `resource` or
/// `send server` `let` step: either a single Level-1 constant, or a Level-2
/// lookup table over one or more finite-domain runtime selectors.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaAsset {
    Constant(MediaValue),
    Table {
        selectors: Vec<MediaSelector>,
        cases: Vec<MediaCase>,
    },
}

impl MediaValue {
    /// Formats a scalar value as Nux interpolates it in a template string.
    pub fn as_template_text(&self) -> Option<String> {
        match self {
            MediaValue::Text { value, .. } => Some(value.clone()),
            MediaValue::Number(number) => {
                let mut out = String::new();
                write_number(&mut out, *number);
                Some(out)
            }
            MediaValue::Bool(value) => Some(if *value { "true".to_owned() } else { "false".to_owned() }),
            MediaValue::Enum { word, .. } => Some(word.clone()),
            _ => None,
        }
    }
}

/// Canonical recipe hash for a still picture step: SHA-256 of
/// `["image", model, settings, prompt, [[field, from_revision], ...]]`.
pub fn picture_recipe(model: &str, settings: &BTreeMap<String, MediaSetting>, prompt: Option<&str>, references: &[MediaReference]) -> String {
    media_recipe("image", model, settings, prompt, references)
}

/// Canonical recipe hash for a video step: SHA-256 of
/// `["video", model, settings, prompt, [[field, from_revision], ...]]`.
pub fn video_recipe(model: &str, settings: &BTreeMap<String, MediaSetting>, prompt: Option<&str>, references: &[MediaReference]) -> String {
    media_recipe("video", model, settings, prompt, references)
}

/// Canonical recipe hash for a 3D model step: SHA-256 of
/// `["model3d", model, settings, prompt, [[field, from_revision], ...]]`.
pub fn model3d_recipe(model: &str, settings: &BTreeMap<String, MediaSetting>, prompt: Option<&str>, references: &[MediaReference]) -> String {
    media_recipe("model3d", model, settings, prompt, references)
}

/// Canonical recipe hash for an audio step: SHA-256 of
/// `["audio", model, settings, prompt, [[field, from_revision], ...]]`.
pub fn audio_recipe(model: &str, settings: &BTreeMap<String, MediaSetting>, prompt: Option<&str>, references: &[MediaReference]) -> String {
    media_recipe("audio", model, settings, prompt, references)
}

fn media_recipe(kind: &str, model: &str, settings: &BTreeMap<String, MediaSetting>, prompt: Option<&str>, references: &[MediaReference]) -> String {
    let mut out = String::from("[");
    out.push_str(&json_string(kind));
    out.push(',');
    out.push_str(&json_string(model));
    out.push(',');
    MediaSetting::Object(settings.clone()).write_json(&mut out);
    out.push(',');
    match prompt {
        Some(text) => out.push_str(&json_string(text)),
        None => out.push_str("null"),
    }
    out.push_str(",[");
    for (index, reference) in references.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('[');
        out.push_str(&json_string(&reference.field));
        out.push(',');
        out.push_str(&json_string(&reference.from_revision));
        out.push(']');
    }
    out.push_str("]]");
    sha256_hex(out.as_bytes())
}

/// Canonical revision hash: SHA-256 of `[recipe, chosen]` (where `chosen` is
/// `"sha256:<hash>"` or `null`).
pub fn picture_revision(recipe: &str, chosen: Option<&str>) -> String {
    let mut out = String::from("[");
    out.push_str(&json_string(recipe));
    out.push(',');
    match chosen {
        Some(hash) => out.push_str(&json_string(hash)),
        None => out.push_str("null"),
    }
    out.push(']');
    sha256_hex(out.as_bytes())
}

/// Formats `number` as JSON / Nux text without scientific notation for whole
/// numbers and with `-0.0` normalized to `0`.
pub(crate) fn write_number(out: &mut String, number: f64) {
    if !number.is_finite() {
        out.push_str("null");
        return;
    }
    let normalized = if number == 0.0 { 0.0 } else { number };
    if normalized.fract() == 0.0 && normalized.abs() < 9_007_199_254_740_992.0 {
        let _ = write!(out, "{normalized:.0}");
    } else {
        let _ = write!(out, "{normalized}");
    }
}

/// Standard FIPS 180-4 SHA-256 digest as 64 lowercase hex characters.
pub fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len().saturating_add(72));
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() & 63) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut offset = 0usize;
    while let Some(chunk) = padded.get(offset..offset.saturating_add(64)) {
        offset = offset.saturating_add(64);
        let mut w = [0u32; 64];
        for i in 0..16usize {
            let at = i.saturating_mul(4);
            let bytes = [
                chunk.get(at).copied().unwrap_or(0),
                chunk.get(at.saturating_add(1)).copied().unwrap_or(0),
                chunk.get(at.saturating_add(2)).copied().unwrap_or(0),
                chunk.get(at.saturating_add(3)).copied().unwrap_or(0),
            ];
            if let Some(slot) = w.get_mut(i) {
                *slot = u32::from_be_bytes(bytes);
            }
        }
        for i in 16..64usize {
            let w15 = w.get(i.saturating_sub(15)).copied().unwrap_or(0);
            let w2 = w.get(i.saturating_sub(2)).copied().unwrap_or(0);
            let w16 = w.get(i.saturating_sub(16)).copied().unwrap_or(0);
            let w7 = w.get(i.saturating_sub(7)).copied().unwrap_or(0);
            let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
            let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
            if let Some(slot) = w.get_mut(i) {
                *slot = w16.wrapping_add(s0).wrapping_add(w7).wrapping_add(s1);
            }
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64usize {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let ki = K.get(i).copied().unwrap_or(0);
            let wi = w.get(i).copied().unwrap_or(0);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(ki).wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        let deltas = [a, b, c, d, e, f, g, hh];
        for (slot, delta) in h.iter_mut().zip(deltas) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut hex = String::with_capacity(64);
    for word in h {
        let _ = write!(hex, "{word:08x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
