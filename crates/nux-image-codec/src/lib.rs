//! Canonical encoded-image decoding shared by every runtime consumer.
//!
//! This crate deliberately excludes renderer backends. A consumer that only
//! needs to prove PNG, JPEG, or WebP bytes can be decoded must not pull WebGPU,
//! WebGL, or their JavaScript host ABI into a raw `wasm32-unknown-unknown`
//! module. Platform decoder mechanics that are part of Rive parity still live
//! here: on Apple platforms (macOS and iOS), PNG, JPEG, and WebP use
//! ImageIO/CoreGraphics just like the C++ runtime.
//!
//! The baseline entry points enforce the resource ceilings below. Product and
//! platform admission may add stricter limits with [`ImageAdmissionPolicy`],
//! but cannot relax those baseline ceilings. The explicitly named
//! [`decode_image_rgba_unbounded`] entry point exists only for pinned low-level
//! runtime compatibility and must not be used for untrusted product admission.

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

#[cfg(target_vendor = "apple")]
use std::ffi::c_void;
use std::io::Cursor;

/// Largest encoded payload accepted by the built-in image decoders.
///
/// The caller already owns the input slice, but bounding it also bounds codec
/// metadata tables and profile copies whose size is controlled by the input.
pub const MAX_ENCODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// Largest supported width or height for an imported image.
pub const MAX_IMAGE_DIMENSION: u32 = 8_192;

/// Largest canonical RGBA allocation accepted for one imported image.
pub const MAX_DECODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// Additional caller-owned limits applied after the baseline decoder accepts
/// an image.
///
/// These limits are admission policy, not decoder configuration: they can
/// reject an otherwise baseline-safe image, but cannot make the canonical
/// decoder accept an image above its built-in safety ceilings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageAdmissionPolicy {
    pub max_encoded_bytes: usize,
    pub max_dimension: u32,
    pub max_decoded_bytes: usize,
}

impl ImageAdmissionPolicy {
    /// Admission policy that adds no restriction beyond baseline safety.
    pub const BASELINE: Self = Self {
        max_encoded_bytes: MAX_ENCODED_IMAGE_BYTES,
        max_dimension: MAX_IMAGE_DIMENSION,
        max_decoded_bytes: MAX_DECODED_IMAGE_BYTES,
    };

    #[cfg(any(not(target_vendor = "apple"), feature = "admission"))]
    fn admits_dimensions(self, dimensions: DecodedImageDimensions) -> bool {
        dimensions.width <= self.max_dimension
            && dimensions.height <= self.max_dimension
            && decoded_sample_len(dimensions.width, dimensions.height, 4)
                .is_some_and(|len| len <= self.max_decoded_bytes)
    }
}

/// Dimensions read from a supported encoded image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodedImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// Canonical tightly-packed premultiplied RGBA8 pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImageRgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Pixels returned by the native decoder before renderer color conversion.
/// These low-level entry points do not apply product admission limits; callers
/// importing untrusted content must retain the normal admission boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitmapPixelFormat {
    Rgb,
    Rgba,
    RgbaPremul,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBitmap {
    pub width: u32,
    pub height: u32,
    pub pixel_format: BitmapPixelFormat,
    pub pixels: Vec<u8>,
}

/// The PNG host boundary used by the translated DecodePng owner. Preserve
/// native RGB/RGBA channels; ICC conversion and premultiplication belong to
/// other callers, not this source decoder.
pub fn decode_png_bitmap(data: &[u8]) -> Option<DecodedBitmap> {
    let mut reader = png_decoder_with_limit(data, None).read_info().ok()?;
    let mut decoded = zeroed_buffer(reader.output_buffer_size()?)?;
    let info = reader.next_frame(&mut decoded).ok()?;
    decoded.truncate(info.buffer_size());
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let (pixel_format, pixels) = match info.color_type {
        png::ColorType::Rgb => (BitmapPixelFormat::Rgb, decoded),
        png::ColorType::Rgba => (BitmapPixelFormat::Rgba, decoded),
        png::ColorType::Grayscale => {
            let mut pixels = zeroed_buffer(decoded_sample_len(info.width, info.height, 3)?)?;
            for (out, value) in pixels.chunks_exact_mut(3).zip(decoded) {
                out.fill(value);
            }
            (BitmapPixelFormat::Rgb, pixels)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut pixels = zeroed_buffer(decoded_sample_len(info.width, info.height, 4)?)?;
            for (out, value) in pixels.chunks_exact_mut(4).zip(decoded.chunks_exact(2)) {
                if let [gray, alpha] = *value {
                    out.copy_from_slice(&[gray, gray, gray, alpha]);
                }
            }
            (BitmapPixelFormat::Rgba, pixels)
        }
        png::ColorType::Indexed => return None,
    };
    Some(DecodedBitmap {
        width: info.width,
        height: info.height,
        pixel_format,
        pixels,
    })
}

/// The JPEG host boundary used by DecodeJpeg: eight-bit RGB, without the
/// renderer's optional ICC-to-sRGB conversion or added alpha channel.
pub fn decode_jpeg_bitmap(data: &[u8]) -> Option<DecodedBitmap> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    decoder.set_max_decoding_buffer_size(usize::MAX);
    decoder.read_info().ok()?;
    let header = decoder.info()?;
    // Pinned v9f rejects lossless SOFs and cannot convert CMYK/YCCK to the
    // requested JCS_RGB output. Do not inherit the renderer's CMYK conversion.
    if header.coding_process == jpeg_decoder::CodingProcess::Lossless
        || matches!(
            header.pixel_format,
            jpeg_decoder::PixelFormat::CMYK32 | jpeg_decoder::PixelFormat::L16
        )
    {
        return None;
    }
    let decoded = decoder.decode().ok()?;
    let info = decoder.info()?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    let expected_size = decoded_sample_len(width, height, 3)?;
    let pixels = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => decoded,
        jpeg_decoder::PixelFormat::L8 => {
            let mut pixels = zeroed_buffer(expected_size)?;
            for (out, value) in pixels.chunks_exact_mut(3).zip(decoded) {
                out.fill(value);
            }
            pixels
        }
        jpeg_decoder::PixelFormat::L16 | jpeg_decoder::PixelFormat::CMYK32 => return None,
    };
    if pixels.len() != expected_size {
        return None;
    }
    Some(DecodedBitmap {
        width,
        height,
        pixel_format: BitmapPixelFormat::Rgb,
        pixels,
    })
}

/// Decode the first WebP frame into RGBA at the start of the canvas, matching
/// WebPDemuxGetFrame(1) + WebPDecode(fragment) rather than animation composition.
#[cfg(not(target_vendor = "apple"))]
pub fn decode_webp_bitmap(data: &[u8]) -> Option<DecodedBitmap> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(data)).ok()?;
    decoder.set_memory_limit(usize::MAX);
    let (width, height) = decoder.dimensions();
    let fragment;
    if decoder.is_animated() {
        fragment = first_webp_frame_container(data)?;
        decoder = image_webp::WebPDecoder::new(Cursor::new(fragment.as_slice())).ok()?;
        decoder.set_memory_limit(usize::MAX);
    }
    let (frame_width, frame_height) = decoder.dimensions();
    if frame_width > width || frame_height > height {
        return None;
    }
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    let mut frame = zeroed_buffer(decoder.output_buffer_size()?)?;
    decoder.read_image(&mut frame).ok()?;
    let mut pixels = zeroed_buffer(decoded_sample_len(width, height, 4)?)?;
    let source_stride = usize::try_from(frame_width).ok()?.checked_mul(channels)?;
    let target_stride = usize::try_from(width).ok()?.checked_mul(4)?;
    for (source, target) in frame
        .chunks_exact(source_stride)
        .zip(pixels.chunks_exact_mut(target_stride))
    {
        for (source, target) in source
            .chunks_exact(channels)
            .zip(target.chunks_exact_mut(4))
        {
            match *source {
                [r, g, b, a] => target.copy_from_slice(&[r, g, b, a]),
                [r, g, b] => target.copy_from_slice(&[r, g, b, 255]),
                _ => return None,
            }
        }
    }
    Some(DecodedBitmap {
        width,
        height,
        pixel_format: BitmapPixelFormat::Rgba,
        pixels,
    })
}

// image-webp accepts a RIFF container rather than libwebp's bare first-frame
// fragment. Keep its encoded VP8/VP8L/ALPH payload unchanged and add only the
// container metadata needed by that host API; do not composite frame offsets.
#[cfg(not(target_vendor = "apple"))]
fn first_webp_frame_container(data: &[u8]) -> Option<Vec<u8>> {
    let declared = usize::try_from(u32::from_le_bytes(data.get(4..8)?.try_into().ok()?))
        .ok()?
        .checked_add(8)?;
    let data = data.get(..declared)?;
    let mut offset = 12usize;
    while offset.checked_add(8)? <= data.len() {
        let size_start = offset.checked_add(4)?;
        let size_end = offset.checked_add(8)?;
        let size = usize::try_from(u32::from_le_bytes(
            data.get(size_start..size_end)?.try_into().ok()?,
        ))
        .ok()?;
        let start = size_end;
        let end = start.checked_add(size)?;
        let payload = data.get(start..end)?;
        if data.get(offset..size_start)? == b"ANMF" {
            let header = payload.get(..16)?;
            let frame = payload.get(16..)?;
            let alpha = match frame.get(..4)? {
                b"ALPH" => true,
                b"VP8L" => frame.get(12)? & 0x10 != 0,
                b"VP8 " => false,
                _ => return None,
            };
            let total = 30usize.checked_add(frame.len())?;
            let mut result = Vec::new();
            result.try_reserve_exact(total).ok()?;
            result.extend_from_slice(b"RIFF");
            result.extend_from_slice(&u32::try_from(total.checked_sub(8)?).ok()?.to_le_bytes());
            result.extend_from_slice(b"WEBPVP8X");
            result.extend_from_slice(&10u32.to_le_bytes());
            result.extend_from_slice(&[if alpha { 0x10 } else { 0 }, 0, 0, 0]);
            result.extend_from_slice(header.get(6..9)?);
            result.extend_from_slice(header.get(9..12)?);
            result.extend_from_slice(frame);
            return Some(result);
        }
        offset = end.checked_add(size & 1)?;
    }
    None
}

/// Direct ImageIO decode, as selected by Bitmap::decode on Apple. Deliberately
/// no PNG/JPEG/WebP recognizer or portable-header preflight precedes ImageIO.
#[cfg(target_vendor = "apple")]
pub fn decode_apple_bitmap(data: &[u8]) -> Option<DecodedBitmap> {
    let (width, height, pixels) = decode_apple_image_rgba(data, None)?;
    Some(DecodedBitmap {
        width,
        height,
        pixel_format: BitmapPixelFormat::RgbaPremul,
        pixels,
    })
}

/// Inspect the header of an encoded PNG or JPEG image and return its
/// raw dimensions without enforcing dimension ceilings or allocating pixels.
///
/// Useful when a caller enforces its own cumulative decoded-pixel budget
/// across multiple images and wants to distinguish an oversized image from
/// corrupt/unsupported bytes.
#[must_use]
pub fn peek_png_or_jpeg_dimensions(data: &[u8]) -> Option<DecodedImageDimensions> {
    let (width, height) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut decoder = png_decoder_with_limit(data, None);
        let info = decoder.read_header_info().ok()?;
        (info.width, info.height)
    } else if data.starts_with(&[0xff, 0xd8]) {
        let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
        decoder.read_info().ok()?;
        let info = decoder.info()?;
        (u32::from(info.width), u32::from(info.height))
    } else {
        return None;
    };
    Some(DecodedImageDimensions { width, height })
}

/// Decode an encoded PNG or JPEG image into tightly-packed **straight-alpha**
/// RGBA8 pixels while enforcing `max_decoded_bytes` before pixel allocation.
///
/// Unlike [`decode_image_rgba`], RGB channels are never premultiplied by alpha
/// and no ICC-to-sRGB transform is applied so glTF PBR material textures
/// (`baseColorTexture`, `metallicRoughnessTexture`, `normalTexture`,
/// `occlusionTexture`, `emissiveTexture`) retain exact channel values across
/// every platform.
#[must_use]
pub fn decode_straight_rgba_with_limit(
    data: &[u8],
    max_decoded_bytes: usize,
) -> Option<DecodedImageRgba> {
    if data.len() > MAX_ENCODED_IMAGE_BYTES || max_decoded_bytes == 0 {
        return None;
    }
    let effective_limit = max_decoded_bytes.min(MAX_DECODED_IMAGE_BYTES);
    let (width, height, pixels) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_portable_straight_png_rgba(data, effective_limit)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        decode_portable_straight_jpeg_rgba(data, effective_limit)?
    } else {
        return None;
    };
    let expected_len = decoded_rgba_len_with_limit(width, height, Some(effective_limit))?;
    if pixels.len() != expected_len {
        return None;
    }
    Some(DecodedImageRgba {
        width,
        height,
        pixels,
    })
}

fn decode_portable_straight_png_rgba(
    data: &[u8],
    max_decoded_bytes: usize,
) -> Option<(u32, u32, Vec<u8>)> {
    // Allow small bounded overhead for PNG scanline filter bytes / palette expansion
    // while strictly enforcing `max_decoded_bytes` on the decoded RGBA output.
    let codec_limit = max_decoded_bytes.saturating_add(64 * 1024);
    let mut decoder = png_decoder_with_limit(data, Some(codec_limit));
    let header = decoder.read_header_info().ok()?;
    let expected_rgba =
        decoded_rgba_len_with_limit(header.width, header.height, Some(max_decoded_bytes))?;
    let mut reader = decoder.read_info().ok()?;
    let output_buffer_size = reader.output_buffer_size()?;
    if output_buffer_size > expected_rgba {
        return None;
    }
    let mut decoded = zeroed_buffer(output_buffer_size)?;
    let info = reader.next_frame(&mut decoded).ok()?;
    decoded.truncate(info.buffer_size());
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let pixels = match info.color_type {
        png::ColorType::Rgba => decoded,
        png::ColorType::Rgb => {
            let mut pixels = zeroed_buffer(expected_rgba)?;
            for (out, rgb) in pixels.chunks_exact_mut(4).zip(decoded.chunks_exact(3)) {
                if let [r, g, b] = *rgb {
                    out.copy_from_slice(&[r, g, b, 255]);
                }
            }
            pixels
        }
        png::ColorType::Grayscale => {
            let mut pixels = zeroed_buffer(expected_rgba)?;
            for (out, value) in pixels.chunks_exact_mut(4).zip(decoded) {
                out.copy_from_slice(&[value, value, value, 255]);
            }
            pixels
        }
        png::ColorType::GrayscaleAlpha => {
            let mut pixels = zeroed_buffer(expected_rgba)?;
            for (out, ga) in pixels.chunks_exact_mut(4).zip(decoded.chunks_exact(2)) {
                if let [gray, alpha] = *ga {
                    out.copy_from_slice(&[gray, gray, gray, alpha]);
                }
            }
            pixels
        }
        png::ColorType::Indexed => return None,
    };
    Some((info.width, info.height, pixels))
}

fn decode_portable_straight_jpeg_rgba(
    data: &[u8],
    max_decoded_bytes: usize,
) -> Option<(u32, u32, Vec<u8>)> {
    let codec_limit = max_decoded_bytes.saturating_add(64 * 1024);
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    decoder.set_max_decoding_buffer_size(codec_limit);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    let expected_rgba = decoded_rgba_len_with_limit(width, height, Some(max_decoded_bytes))?;
    let decoded = decoder.decode().ok()?;
    let info = decoder.info()?;
    let mut pixels = zeroed_buffer(expected_rgba)?;
    match info.pixel_format {
        jpeg_decoder::PixelFormat::L8 => {
            for (out, value) in pixels.chunks_exact_mut(4).zip(decoded) {
                out.copy_from_slice(&[value, value, value, 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            for (out, value) in pixels.chunks_exact_mut(4).zip(decoded.chunks_exact(2)) {
                if let [hi, _] = *value {
                    out.copy_from_slice(&[hi, hi, hi, 255]);
                }
            }
        }
        jpeg_decoder::PixelFormat::RGB24 => {
            for (out, rgb) in pixels.chunks_exact_mut(4).zip(decoded.chunks_exact(3)) {
                if let [r, g, b] = *rgb {
                    out.copy_from_slice(&[r, g, b, 255]);
                }
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for (out, cmyk) in pixels.chunks_exact_mut(4).zip(decoded.chunks_exact(4)) {
                if let [c, m, y, k] = *cmyk {
                    out.copy_from_slice(&[
                        scale_u8_div_255(c, k),
                        scale_u8_div_255(m, k),
                        scale_u8_div_255(y, k),
                        255,
                    ]);
                }
            }
        }
    }
    Some((width, height, pixels))
}

/// Fully decode a supported encoded image into the same canonical pixel
/// representation used by Rive's `Bitmap::decode` scripting path.
#[must_use]
pub fn decode_image_rgba(data: &[u8]) -> Option<DecodedImageRgba> {
    decode_image_rgba_with_limit(data, Some(MAX_DECODED_IMAGE_BYTES))
}

/// Decode for pinned low-level compatibility surfaces, which do not impose
/// the bounded high-level import policy. Integer overflow and allocation
/// failure remain checked, but there is no product support ceiling.
#[must_use]
pub fn decode_image_rgba_unbounded(data: &[u8]) -> Option<DecodedImageRgba> {
    decode_image_rgba_with_limit(data, None)
}

/// Fully decode using baseline safety ceilings, then apply stricter
/// caller-owned admission policy.
///
/// Admits complete static PNG, JPEG, and WebP images; multi-frame animations
/// (APNG and animated WebP) are explicitly rejected. The policy is checked
/// against baseline-safe header dimensions before the pixel allocation, then
/// acceptance is proven by full stream decoding. On Apple targets this entry
/// point requires the `admission` feature so publisher/editor callers verify
/// full WebP stream completeness alongside ImageIO without linking
/// `image-webp` into mobile runtime binaries.
#[cfg(any(not(target_vendor = "apple"), feature = "admission"))]
#[must_use]
pub fn validate_encoded_image_with_policy(
    data: &[u8],
    policy: ImageAdmissionPolicy,
) -> Option<DecodedImageDimensions> {
    if data.len() > policy.max_encoded_bytes {
        return None;
    }
    let expected = preflight_encoded_image(data)?;
    if !policy.admits_dimensions(expected) {
        return None;
    }
    validate_static_image_admission(data, expected)?;
    let decoded = decode_image_rgba(data)?;
    ((decoded.width, decoded.height) == (expected.width, expected.height)
        && decoded.pixels.len() == decoded_sample_len(decoded.width, decoded.height, 4)?)
    .then_some(expected)
}

#[cfg(any(not(target_vendor = "apple"), feature = "admission"))]
fn validate_static_image_admission(data: &[u8], expected: DecodedImageDimensions) -> Option<()> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let reader = png_decoder(data).read_info().ok()?;
        if reader.info().animation_control().is_some() {
            return None;
        }
        Some(())
    } else if data.starts_with(&[0xff, 0xd8]) {
        Some(())
    } else if is_webp_container(data) {
        let mut decoder = image_webp::WebPDecoder::new(Cursor::new(data)).ok()?;
        decoder.set_memory_limit(MAX_DECODED_IMAGE_BYTES);
        if decoder.is_animated() {
            return None;
        }
        #[cfg(target_vendor = "apple")]
        {
            if decoder.dimensions() != (expected.width, expected.height) {
                return None;
            }
            let _ = decoder.icc_profile().ok()?;
            let output_buffer_size = decoder.output_buffer_size()?;
            if output_buffer_size > MAX_DECODED_IMAGE_BYTES {
                return None;
            }
            let mut decoded = zeroed_buffer(output_buffer_size)?;
            decoder.read_image(&mut decoded).ok()?;
        }
        #[cfg(not(target_vendor = "apple"))]
        let _ = expected;
        Some(())
    } else {
        None
    }
}

fn decode_image_rgba_with_limit(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
) -> Option<DecodedImageRgba> {
    if max_decoded_bytes.is_some() && data.len() > MAX_ENCODED_IMAGE_BYTES {
        return None;
    }
    let expected = preflight_encoded_image_with_limit(data, max_decoded_bytes)?;
    let (width, height, pixels) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_png_rgba(data, max_decoded_bytes)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        decode_jpeg_rgba(data, max_decoded_bytes)?
    } else if is_webp_container(data) {
        decode_webp_rgba(data, max_decoded_bytes)?
    } else {
        return None;
    };
    if (width, height) != (expected.width, expected.height)
        || pixels.len() != decoded_rgba_len_with_limit(width, height, max_decoded_bytes)?
    {
        return None;
    }
    Some(DecodedImageRgba {
        width,
        height,
        pixels,
    })
}

/// Inspect the header of a supported image and enforce the import resource
/// policy without allocating a decoded pixel buffer.
///
/// This does not prove that the complete payload is valid. Call
/// [`validate_encoded_image`] when complete decoding is required.
#[must_use]
pub fn preflight_encoded_image(data: &[u8]) -> Option<DecodedImageDimensions> {
    if data.len() > MAX_ENCODED_IMAGE_BYTES {
        return None;
    }

    let (width, height) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        preflight_png(data)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        preflight_jpeg(data)?
    } else if is_webp_container(data) {
        preflight_webp(data)?
    } else {
        return None;
    };
    decoded_rgba_len(width, height)?;
    Some(DecodedImageDimensions { width, height })
}

fn preflight_encoded_image_with_limit(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
) -> Option<DecodedImageDimensions> {
    let (width, height) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        preflight_png_with_limit(data, max_decoded_bytes)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        preflight_jpeg_with_limit(data, max_decoded_bytes)?
    } else if is_webp_container(data) {
        preflight_webp_with_limit(data, max_decoded_bytes)?
    } else {
        return None;
    };
    Some(DecodedImageDimensions { width, height })
}

/// Return the canonical RGBA byte length when dimensions satisfy the image
/// import resource policy.
#[must_use]
pub fn decoded_rgba_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return None;
    }
    let decoded_len = decoded_sample_len(width, height, 4)?;
    (decoded_len <= MAX_DECODED_IMAGE_BYTES).then_some(decoded_len)
}

fn decoded_rgba_len_with_limit(
    width: u32,
    height: u32,
    max_decoded_bytes: Option<usize>,
) -> Option<usize> {
    if width == 0
        || height == 0
        || max_decoded_bytes
            .is_some_and(|_| width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION)
    {
        return None;
    }
    let decoded_len = decoded_sample_len(width, height, 4)?;
    max_decoded_bytes
        .is_none_or(|limit| decoded_len <= limit)
        .then_some(decoded_len)
}

/// Fully decode a PNG, JPEG, or WebP and validate that its decoded sample
/// buffer is structurally complete before returning its dimensions.
///
/// Header-only inspection is intentionally insufficient here: truncated and
/// corrupt payloads must fail before a publisher emits an artifact.
#[cfg(any(not(target_vendor = "apple"), feature = "admission"))]
#[must_use]
pub fn validate_encoded_image(data: &[u8]) -> Option<DecodedImageDimensions> {
    validate_encoded_image_with_policy(data, ImageAdmissionPolicy::BASELINE)
}

#[cfg(target_vendor = "apple")]
fn decode_png_rgba(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32, Vec<u8>)> {
    // Prove full PNG scanline + SIMD CRC + IEND completeness via `png`
    // (streaming one scanline at a time) before delegating color-managed
    // rendering (`gAMA`, `cHRM`, `sRGB`, ICC) to Apple ImageIO (zero `moxcms`).
    let mut decoder = png_decoder_with_limit(data, max_decoded_bytes);
    let info = decoder.read_header_info().ok()?;
    decoded_rgba_len_with_limit(info.width, info.height, max_decoded_bytes)?;
    let mut reader = decoder.read_info().ok()?;
    let output_buffer_size = reader.output_buffer_size()?;
    if max_decoded_bytes.is_some_and(|limit| output_buffer_size > limit) {
        return None;
    }
    let (height, interlaced) = {
        let info = reader.info();
        (info.height, info.interlaced)
    };
    let mut rows = 0u32;
    while reader.next_interlaced_row().ok()?.is_some() {
        rows = rows.checked_add(1)?;
    }
    if !interlaced && rows != height {
        return None;
    }
    reader.finish().ok()?;
    decode_apple_image_rgba(data, max_decoded_bytes)
}

#[cfg(not(target_vendor = "apple"))]
fn decode_png_rgba(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png_decoder_with_limit(data, max_decoded_bytes);
    let info = decoder.read_header_info().ok()?;
    decoded_rgba_len_with_limit(info.width, info.height, max_decoded_bytes)?;
    let mut reader = decoder.read_info().ok()?;
    let output_buffer_size = reader.output_buffer_size()?;
    if max_decoded_bytes.is_some_and(|limit| output_buffer_size > limit) {
        return None;
    }
    #[cfg(feature = "icc")]
    let icc_profile = reader
        .info()
        .icc_profile
        .as_ref()
        .map(|profile| profile.as_ref().to_vec());
    let mut decoded = zeroed_buffer(output_buffer_size)?;
    let info = reader.next_frame(&mut decoded).ok()?;
    reader.finish().ok()?;
    decoded.truncate(info.buffer_size());
    let mut pixels = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => decoded,
        (png::ColorType::Rgb, png::BitDepth::Eight) => {
            expand_pixels_to_rgba::<3>(&decoded, |[r, g, b]| [r, g, b, 255])?
        }
        (png::ColorType::Grayscale, png::BitDepth::Eight) => {
            expand_pixels_to_rgba::<1>(&decoded, |[value]| [value, value, value, 255])?
        }
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => {
            expand_pixels_to_rgba::<2>(&decoded, |[gray, alpha]| [gray, gray, gray, alpha])?
        }
        _ => return None,
    };
    #[cfg(feature = "icc")]
    if let Some(profile) = icc_profile {
        convert_icc_rgba_to_srgb(&mut pixels, info.width, &profile);
    }
    premultiply_rgba(&mut pixels);
    Some((info.width, info.height, pixels))
}

#[cfg(target_vendor = "apple")]
#[repr(C)]
#[derive(Clone, Copy)]
struct CoreGraphicsPoint {
    x: f64,
    y: f64,
}

#[cfg(target_vendor = "apple")]
#[repr(C)]
#[derive(Clone, Copy)]
struct CoreGraphicsSize {
    width: f64,
    height: f64,
}

#[cfg(target_vendor = "apple")]
#[repr(C)]
#[derive(Clone, Copy)]
struct CoreGraphicsRect {
    origin: CoreGraphicsPoint,
    size: CoreGraphicsSize,
}

#[cfg(target_vendor = "apple")]
#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "CoreGraphics", kind = "framework")]
#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *const c_void;
    fn CFRelease(cf: *const c_void);
    fn CGImageSourceCreateWithData(data: *const c_void, options: *const c_void) -> *const c_void;
    fn CGImageSourceGetStatus(source: *const c_void) -> i32;
    fn CGImageSourceGetStatusAtIndex(source: *const c_void, index: usize) -> i32;
    fn CGImageSourceCreateImageAtIndex(
        source: *const c_void,
        index: usize,
        options: *const c_void,
    ) -> *const c_void;
    fn CGImageGetAlphaInfo(image: *const c_void) -> u32;
    fn CGImageGetWidth(image: *const c_void) -> usize;
    fn CGImageGetHeight(image: *const c_void) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> *const c_void;
    fn CGColorSpaceRelease(space: *const c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextSetBlendMode(context: *mut c_void, mode: i32);
    fn CGContextDrawImage(context: *mut c_void, rect: CoreGraphicsRect, image: *const c_void);
    fn CGContextRelease(context: *mut c_void);
}

#[cfg(target_vendor = "apple")]
fn decode_apple_image_rgba(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
) -> Option<(u32, u32, Vec<u8>)> {
    const IMAGE_STATUS_COMPLETE: i32 = 0;
    const ALPHA_PREMULTIPLIED_LAST: u32 = 1;
    const ALPHA_NONE: u32 = 0;
    const ALPHA_NONE_SKIP_LAST: u32 = 5;
    const ALPHA_NONE_SKIP_FIRST: u32 = 6;
    const BYTE_ORDER_32_BIG: u32 = 4 << 12;
    const BLEND_MODE_COPY: i32 = 17;

    let data_length = isize::try_from(data.len()).ok()?;
    let encoded = unsafe { CFDataCreate(std::ptr::null(), data.as_ptr(), data_length) };
    if encoded.is_null() {
        return None;
    }
    let source = unsafe { CGImageSourceCreateWithData(encoded, std::ptr::null()) };
    unsafe { CFRelease(encoded) };
    if source.is_null() {
        return None;
    }
    let source_status = unsafe { CGImageSourceGetStatus(source) };
    let index_status = unsafe { CGImageSourceGetStatusAtIndex(source, 0) };
    if source_status != IMAGE_STATUS_COMPLETE || index_status != IMAGE_STATUS_COMPLETE {
        unsafe { CFRelease(source) };
        return None;
    }
    let image = unsafe { CGImageSourceCreateImageAtIndex(source, 0, std::ptr::null()) };
    unsafe { CFRelease(source) };
    if image.is_null() {
        return None;
    }

    let image_width = unsafe { CGImageGetWidth(image) };
    let image_height = unsafe { CGImageGetHeight(image) };
    let Some(row_bytes) = image_width.checked_mul(4) else {
        unsafe { CFRelease(image) };
        return None;
    };
    let Some(byte_count) = row_bytes.checked_mul(image_height) else {
        unsafe { CFRelease(image) };
        return None;
    };
    let (Ok(width), Ok(height)) = (u32::try_from(image_width), u32::try_from(image_height)) else {
        unsafe { CFRelease(image) };
        return None;
    };
    let Some(expected_byte_count) = decoded_rgba_len_with_limit(width, height, max_decoded_bytes)
    else {
        unsafe { CFRelease(image) };
        return None;
    };
    if byte_count != expected_byte_count {
        unsafe { CFRelease(image) };
        return None;
    }

    let alpha_info = unsafe { CGImageGetAlphaInfo(image) };
    let opaque = matches!(
        alpha_info,
        ALPHA_NONE | ALPHA_NONE_SKIP_LAST | ALPHA_NONE_SKIP_FIRST
    );
    let color_space = unsafe { CGColorSpaceCreateDeviceRGB() };
    if color_space.is_null() {
        unsafe { CFRelease(image) };
        return None;
    }
    let Some(mut pixels) = zeroed_buffer(byte_count) else {
        unsafe {
            CGColorSpaceRelease(color_space);
            CFRelease(image);
        }
        return None;
    };
    let bitmap_info = BYTE_ORDER_32_BIG
        | if opaque {
            ALPHA_NONE_SKIP_LAST
        } else {
            ALPHA_PREMULTIPLIED_LAST
        };
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            image_width,
            image_height,
            8,
            row_bytes,
            color_space,
            bitmap_info,
        )
    };
    unsafe { CGColorSpaceRelease(color_space) };
    if context.is_null() {
        unsafe { CFRelease(image) };
        return None;
    }
    unsafe {
        CGContextSetBlendMode(context, BLEND_MODE_COPY);
        CGContextDrawImage(
            context,
            CoreGraphicsRect {
                origin: CoreGraphicsPoint { x: 0.0, y: 0.0 },
                size: CoreGraphicsSize {
                    width: f64::from(width),
                    height: f64::from(height),
                },
            },
            image,
        );
        CGContextRelease(context);
        CFRelease(image);
    }
    Some((width, height, pixels))
}

#[cfg(target_vendor = "apple")]
fn decode_jpeg_rgba(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32, Vec<u8>)> {
    // Prove complete JPEG scan decoding in an inner scope so the portable
    // decoder (including progressive JPEG coefficient planes) is dropped
    // before allocating the Apple ImageIO/CoreGraphics bitmap.
    {
        let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
        decoder.set_max_decoding_buffer_size(max_decoded_bytes.unwrap_or(usize::MAX));
        decoder.read_info().ok()?;
        let info = decoder.info()?;
        decoded_rgba_len_with_limit(
            u32::from(info.width),
            u32::from(info.height),
            max_decoded_bytes,
        )?;
        let _decoded = decoder.decode().ok()?;
    }
    decode_apple_image_rgba(data, max_decoded_bytes)
}

#[cfg(not(target_vendor = "apple"))]
fn decode_jpeg_rgba(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32, Vec<u8>)> {
    decode_portable_jpeg_rgba(data, max_decoded_bytes)
}

#[cfg(any(not(target_vendor = "apple"), test))]
fn decode_portable_jpeg_rgba(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    decoder.set_max_decoding_buffer_size(max_decoded_bytes.unwrap_or(usize::MAX));
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    decoded_rgba_len_with_limit(
        u32::from(info.width),
        u32::from(info.height),
        max_decoded_bytes,
    )?;
    let decoded = decoder.decode().ok()?;
    let info = decoder.info()?;
    #[cfg(feature = "icc")]
    let icc_profile = decoder.icc_profile();
    let mut pixels: Vec<u8> = match info.pixel_format {
        jpeg_decoder::PixelFormat::L8 => {
            expand_pixels_to_rgba::<1>(&decoded, |[value]| [value, value, value, 255])?
        }
        jpeg_decoder::PixelFormat::L16 => {
            expand_pixels_to_rgba::<2>(&decoded, |[hi, _]| [hi, hi, hi, 255])?
        }
        jpeg_decoder::PixelFormat::RGB24 => {
            expand_pixels_to_rgba::<3>(&decoded, |[r, g, b]| [r, g, b, 255])?
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            expand_pixels_to_rgba::<4>(&decoded, |[c, m, y, k]| {
                [
                    scale_u8_div_255(c, k),
                    scale_u8_div_255(m, k),
                    scale_u8_div_255(y, k),
                    255,
                ]
            })?
        }
    };
    #[cfg(feature = "icc")]
    if let Some(profile) = icc_profile {
        convert_icc_rgba_to_srgb(&mut pixels, u32::from(info.width), &profile);
    }
    premultiply_rgba(&mut pixels);
    Some((u32::from(info.width), u32::from(info.height), pixels))
}

#[cfg(target_vendor = "apple")]
fn decode_webp_rgba(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32, Vec<u8>)> {
    decode_apple_image_rgba(data, max_decoded_bytes)
}

#[cfg(not(target_vendor = "apple"))]
fn decode_webp_rgba(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(data)).ok()?;
    decoder.set_memory_limit(max_decoded_bytes.unwrap_or(usize::MAX));
    let (width, height) = decoder.dimensions();
    decoded_rgba_len_with_limit(width, height, max_decoded_bytes)?;
    let has_alpha = decoder.has_alpha();
    // Always read/validate the ICCP chunk extent independently of `feature = "icc"`
    // so truncated ICCP chunks are rejected consistently across feature cuts.
    let icc_profile = decoder.icc_profile().ok()?;
    #[cfg(not(feature = "icc"))]
    let _ = icc_profile;
    let output_buffer_size = decoder.output_buffer_size()?;
    if max_decoded_bytes.is_some_and(|limit| output_buffer_size > limit) {
        return None;
    }
    let mut decoded = zeroed_buffer(output_buffer_size)?;
    decoder.read_image(&mut decoded).ok()?;
    let mut pixels = if has_alpha {
        decoded
    } else {
        expand_pixels_to_rgba::<3>(&decoded, |[r, g, b]| [r, g, b, 255])?
    };
    #[cfg(feature = "icc")]
    if let Some(profile) = icc_profile {
        convert_icc_rgba_to_srgb(&mut pixels, width, &profile);
    }
    premultiply_rgba(&mut pixels);
    Some((width, height, pixels))
}

#[cfg(all(feature = "icc", any(not(target_vendor = "apple"), test)))]
fn convert_icc_rgba_to_srgb(pixels: &mut [u8], width: u32, icc_profile: &[u8]) {
    let Ok(source) = moxcms::ColorProfile::new_from_slice(icc_profile) else {
        return;
    };
    let destination = moxcms::ColorProfile::new_srgb();
    let Ok(transform) = source.create_transform_8bit(
        moxcms::Layout::Rgba,
        &destination,
        moxcms::Layout::Rgba,
        moxcms::TransformOptions::default(),
    ) else {
        return;
    };
    let Some(row_bytes) = usize::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(4))
    else {
        return;
    };
    if row_bytes == 0 || !pixels.len().is_multiple_of(row_bytes) {
        return;
    }
    let Some(mut converted) = zeroed_buffer(pixels.len()) else {
        return;
    };
    for (source, destination) in pixels
        .chunks_exact(row_bytes)
        .zip(converted.chunks_exact_mut(row_bytes))
    {
        if transform.transform(source, destination).is_err() {
            return;
        }
    }
    pixels.copy_from_slice(&converted);
}

#[inline]
fn scale_u8_div_255(channel: u8, factor: u8) -> u8 {
    let numerator = u16::from(channel)
        .saturating_mul(u16::from(factor))
        .saturating_add(127);
    numerator.checked_div(255).unwrap_or(0) as u8
}

#[cfg(any(not(target_vendor = "apple"), test))]
fn premultiply_rgba(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        if let [r, g, b, a] = pixel {
            let alpha = *a;
            *r = scale_u8_div_255(*r, alpha);
            *g = scale_u8_div_255(*g, alpha);
            *b = scale_u8_div_255(*b, alpha);
        }
    }
}

fn is_webp_container(data: &[u8]) -> bool {
    data.get(0..4) == Some(b"RIFF".as_slice()) && data.get(8..12) == Some(b"WEBP".as_slice())
}

fn parse_vp8_frame_dimensions(payload: &[u8]) -> Option<(u32, u32)> {
    let vp8: &[u8; 10] = payload.get(..10)?.try_into().ok()?;
    let [ft0, ft1, ft2, sc0, sc1, sc2, w0, w1, h0, h1] = *vp8;
    if (ft0 & 1) != 0 || [sc0, sc1, sc2] != [0x9d, 0x01, 0x2a] {
        return None;
    }
    let first_part_size = usize::try_from(u32::from_le_bytes([ft0, ft1, ft2, 0]) >> 5).ok()?;
    if first_part_size == 0 {
        return None;
    }
    let min_payload = 10usize.checked_add(first_part_size)?;
    // Require at least one byte of coefficient/token partition data beyond the
    // 10-byte header + first partition so truncated frames cannot pass preflight.
    if payload.len() <= min_payload {
        return None;
    }
    let width = u32::from(u16::from_le_bytes([w0, w1]) & 0x3fff);
    let height = u32::from(u16::from_le_bytes([h0, h1]) & 0x3fff);
    (width > 0 && height > 0).then_some((width, height))
}

fn parse_vp8l_frame_dimensions(payload: &[u8]) -> Option<(u32, u32)> {
    // A valid VP8L payload must contain compressed pixel bitstream bytes after
    // the 5-byte signature/dimension header.
    if payload.len() <= 5 {
        return None;
    }
    let vp8l: &[u8; 5] = payload.get(..5)?.try_into().ok()?;
    let [sig, b0, b1, b2, b3] = *vp8l;
    if sig != 0x2f {
        return None;
    }
    let bits = u32::from_le_bytes([b0, b1, b2, b3]);
    if (bits >> 29) != 0 {
        return None;
    }
    let width = (bits & 0x3fff).checked_add(1)?;
    let height = ((bits >> 14) & 0x3fff).checked_add(1)?;
    Some((width, height))
}

fn validate_webp_anmf_frame(anmf_payload: &[u8], canvas_w: u32, canvas_h: u32) -> Option<()> {
    let header: &[u8; 16] = anmf_payload.get(..16)?.try_into().ok()?;
    let [x0, x1, x2, y0, y1, y2, w0, w1, w2, h0, h1, h2, _, _, _, _] = *header;
    let frame_x = u32::from_le_bytes([x0, x1, x2, 0]).checked_mul(2)?;
    let frame_y = u32::from_le_bytes([y0, y1, y2, 0]).checked_mul(2)?;
    let frame_w = u32::from_le_bytes([w0, w1, w2, 0]).checked_add(1)?;
    let frame_h = u32::from_le_bytes([h0, h1, h2, 0]).checked_add(1)?;
    if frame_x.checked_add(frame_w)? > canvas_w || frame_y.checked_add(frame_h)? > canvas_h {
        return None;
    }
    let frame_chunks = anmf_payload.get(16..)?;
    let mut offset = 0usize;
    let mut seen_vp8 = false;
    let mut seen_vp8l = false;
    while offset < frame_chunks.len() {
        let sub_header: &[u8; 8] = frame_chunks.get(offset..)?.get(..8)?.try_into().ok()?;
        let [c0, c1, c2, c3, n0, n1, n2, n3] = *sub_header;
        let size = usize::try_from(u32::from_le_bytes([n0, n1, n2, n3])).ok()?;
        let start = offset.checked_add(8)?;
        let end = start.checked_add(size)?;
        let sub_payload = frame_chunks.get(start..end)?;
        match [c0, c1, c2, c3] {
            [b'V', b'P', b'8', b' '] => {
                if parse_vp8_frame_dimensions(sub_payload)? != (frame_w, frame_h) {
                    return None;
                }
                seen_vp8 = true;
            }
            [b'V', b'P', b'8', b'L'] => {
                if parse_vp8l_frame_dimensions(sub_payload)? != (frame_w, frame_h) {
                    return None;
                }
                seen_vp8l = true;
            }
            _ => {}
        }
        let next = end.checked_add(size & 1)?;
        if next > frame_chunks.len() {
            return None;
        }
        offset = next;
    }
    (seen_vp8 ^ seen_vp8l).then_some(())
}

/// Pure-Rust RFC 9649 WebP header dimension preflight (`VP8X`, `VP8 `, `VP8L`).
///
/// Avoids pulling `image-webp` into Apple builds (which decode WebP natively
/// through ImageIO) and rejects truncated containers, missing declared `VP8X`
/// chunks, mismatched inner frame dimensions, and incomplete frame headers
/// before allocation.
fn parse_webp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let header: &[u8; 12] = data.get(..12)?.try_into().ok()?;
    let [
        b'R',
        b'I',
        b'F',
        b'F',
        s0,
        s1,
        s2,
        s3,
        b'W',
        b'E',
        b'B',
        b'P',
    ] = *header
    else {
        return None;
    };
    let riff_size = usize::try_from(u32::from_le_bytes([s0, s1, s2, s3])).ok()?;
    if riff_size < 4 {
        return None;
    }
    let riff_end = riff_size.checked_add(8)?;
    if riff_end > data.len() {
        return None;
    }
    let chunk_header: &[u8; 8] = data.get(12..20)?.try_into().ok()?;
    let [c0, c1, c2, c3, n0, n1, n2, n3] = *chunk_header;
    let chunk_size = usize::try_from(u32::from_le_bytes([n0, n1, n2, n3])).ok()?;
    let chunk_end = 20usize.checked_add(chunk_size)?;
    if chunk_end > riff_end {
        return None;
    }
    let payload = data.get(20..chunk_end)?;
    match [c0, c1, c2, c3] {
        [b'V', b'P', b'8', b'X'] => {
            if chunk_size != 10 {
                return None;
            }
            let &[flags, r1, r2, r3, w0, w1, w2, h0, h1, h2] = payload else {
                return None;
            };
            if (flags & 0xc1) != 0 || r1 != 0 || r2 != 0 || r3 != 0 {
                return None;
            }
            let width = u32::from_le_bytes([w0, w1, w2, 0]).checked_add(1)?;
            let height = u32::from_le_bytes([h0, h1, h2, 0]).checked_add(1)?;
            let has_exif = (flags & 0x08) != 0;
            let has_xmp = (flags & 0x04) != 0;
            let is_animated = (flags & 0x02) != 0;
            let mut offset = chunk_end;
            let mut seen_vp8 = false;
            let mut seen_vp8l = false;
            let mut seen_anim = false;
            let mut seen_anmf = false;
            let mut seen_exif = false;
            let mut seen_xmp = false;
            while offset < riff_end {
                let sub_header: &[u8; 8] = data.get(offset..)?.get(..8)?.try_into().ok()?;
                let [sc0, sc1, sc2, sc3, sn0, sn1, sn2, sn3] = *sub_header;
                let sub_size = usize::try_from(u32::from_le_bytes([sn0, sn1, sn2, sn3])).ok()?;
                let sub_start = offset.checked_add(8)?;
                let sub_end = sub_start.checked_add(sub_size)?;
                if sub_end > riff_end {
                    return None;
                }
                let sub_payload = data.get(sub_start..sub_end)?;
                match [sc0, sc1, sc2, sc3] {
                    [b'V', b'P', b'8', b' '] if !is_animated => {
                        if parse_vp8_frame_dimensions(sub_payload)? != (width, height) {
                            return None;
                        }
                        seen_vp8 = true;
                    }
                    [b'V', b'P', b'8', b'L'] if !is_animated => {
                        if parse_vp8l_frame_dimensions(sub_payload)? != (width, height) {
                            return None;
                        }
                        seen_vp8l = true;
                    }
                    [b'A', b'N', b'I', b'M'] => {
                        if sub_size != 6 {
                            return None;
                        }
                        seen_anim = true;
                    }
                    [b'A', b'N', b'M', b'F'] if is_animated => {
                        validate_webp_anmf_frame(sub_payload, width, height)?;
                        seen_anmf = true;
                    }
                    [b'E', b'X', b'I', b'F'] => {
                        seen_exif = true;
                    }
                    [b'X', b'M', b'P', b' '] => {
                        seen_xmp = true;
                    }
                    _ => {}
                }
                let next_offset = sub_end.checked_add(sub_size & 1)?;
                if next_offset > riff_end {
                    return None;
                }
                offset = next_offset;
            }
            if offset != riff_end {
                return None;
            }
            if (has_exif && !seen_exif) || (has_xmp && !seen_xmp) {
                return None;
            }
            let image_ok = if is_animated {
                seen_anim && seen_anmf
            } else {
                seen_vp8 ^ seen_vp8l
            };
            image_ok.then_some((width, height))
        }
        [b'V', b'P', b'8', b' '] => parse_vp8_frame_dimensions(payload),
        [b'V', b'P', b'8', b'L'] => parse_vp8l_frame_dimensions(payload),
        _ => None,
    }
}

fn png_decoder(data: &[u8]) -> png::Decoder<Cursor<&[u8]>> {
    png_decoder_with_limit(data, Some(MAX_DECODED_IMAGE_BYTES))
}

fn png_decoder_with_limit(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
) -> png::Decoder<Cursor<&[u8]>> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(data),
        png::Limits {
            bytes: max_decoded_bytes.unwrap_or(usize::MAX),
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    decoder
}

fn preflight_png_with_limit(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32)> {
    let mut decoder = png_decoder_with_limit(data, max_decoded_bytes);
    let info = decoder.read_header_info().ok()?;
    decoded_rgba_len_with_limit(info.width, info.height, max_decoded_bytes)?;
    Some((info.width, info.height))
}

fn preflight_jpeg_with_limit(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32)> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    decoder.set_max_decoding_buffer_size(max_decoded_bytes.unwrap_or(usize::MAX));
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let dimensions = (u32::from(info.width), u32::from(info.height));
    decoded_rgba_len_with_limit(dimensions.0, dimensions.1, max_decoded_bytes)?;
    Some(dimensions)
}

fn preflight_webp_with_limit(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32)> {
    let dimensions = parse_webp_dimensions(data)?;
    decoded_rgba_len_with_limit(dimensions.0, dimensions.1, max_decoded_bytes)?;
    Some(dimensions)
}

fn preflight_png(data: &[u8]) -> Option<(u32, u32)> {
    let mut decoder = png_decoder(data);
    let info = decoder.read_header_info().ok()?;
    decoded_rgba_len(info.width, info.height)?;
    Some((info.width, info.height))
}

fn preflight_jpeg(data: &[u8]) -> Option<(u32, u32)> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    decoder.set_max_decoding_buffer_size(MAX_DECODED_IMAGE_BYTES);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let dimensions = (u32::from(info.width), u32::from(info.height));
    decoded_rgba_len(dimensions.0, dimensions.1)?;
    Some(dimensions)
}

fn preflight_webp(data: &[u8]) -> Option<(u32, u32)> {
    let dimensions = parse_webp_dimensions(data)?;
    decoded_rgba_len(dimensions.0, dimensions.1)?;
    Some(dimensions)
}

#[cfg(any(not(target_vendor = "apple"), test))]
fn expand_pixels_to_rgba<const N: usize>(
    src: &[u8],
    convert: impl Fn([u8; N]) -> [u8; 4],
) -> Option<Vec<u8>> {
    let (chunks, _) = src.as_chunks::<N>();
    let out_len = chunks.len().checked_mul(4)?;
    let mut out = zeroed_buffer(out_len)?;
    let (out_chunks, _) = out.as_chunks_mut::<4>();
    for (input, output) in chunks.iter().zip(out_chunks.iter_mut()) {
        *output = convert(*input);
    }
    Some(out)
}

fn zeroed_buffer(len: usize) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).ok()?;
    buffer.resize(len, 0);
    Some(buffer)
}

fn decoded_sample_len(width: u32, height: u32, samples_per_pixel: usize) -> Option<usize> {
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(samples_per_pixel)
}

#[cfg(test)]
mod tests {
    use super::{
        DecodedImageDimensions, ImageAdmissionPolicy, MAX_IMAGE_DIMENSION, decode_image_rgba,
        decode_image_rgba_unbounded, decoded_rgba_len, preflight_encoded_image,
        validate_encoded_image, validate_encoded_image_with_policy,
    };

    const PIXEL_BOMB_DIMENSION: u32 = 4_097;

    #[test]
    fn validates_fully_decoded_webp_dimensions() {
        let mut encoded = Vec::new();
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(
                &[240, 120, 60, 128, 10, 20, 30, 255],
                2,
                1,
                image_webp::ColorType::Rgba8,
            )
            .expect("fixture encodes");

        assert_eq!(
            validate_encoded_image(&encoded),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        let decoded = decode_image_rgba(&encoded).expect("RGBA decode");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(decoded.pixels, [120, 60, 30, 128, 10, 20, 30, 255]);
    }

    #[test]
    fn rejects_truncated_header_only_png() {
        let mut encoded = vec![0; 24];
        encoded[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        encoded[12..16].copy_from_slice(b"IHDR");
        encoded[16..20].copy_from_slice(&3_u32.to_be_bytes());
        encoded[20..24].copy_from_slice(&5_u32.to_be_bytes());

        assert_eq!(validate_encoded_image(&encoded), None);
    }

    #[test]
    fn rejects_unsupported_and_empty_payloads() {
        assert_eq!(validate_encoded_image(b"not an image"), None);
        assert_eq!(validate_encoded_image(&[]), None);
    }

    #[test]
    fn rejects_oversized_png_during_header_preflight() {
        assert!(PIXEL_BOMB_DIMENSION <= MAX_IMAGE_DIMENSION);
        assert_eq!(
            decoded_rgba_len(PIXEL_BOMB_DIMENSION, PIXEL_BOMB_DIMENSION),
            None
        );
        let mut encoded = Vec::new();
        let writer = png::Encoder::new(&mut encoded, PIXEL_BOMB_DIMENSION, PIXEL_BOMB_DIMENSION)
            .write_header()
            .expect("PNG header encodes");
        drop(writer);
        let mut decoder = png::Decoder::new(std::io::Cursor::new(&encoded));
        let info = decoder.read_header_info().expect("PNG header parses");
        assert_eq!(
            (info.width, info.height),
            (PIXEL_BOMB_DIMENSION, PIXEL_BOMB_DIMENSION)
        );

        assert_eq!(preflight_encoded_image(&encoded), None);
        assert_eq!(validate_encoded_image(&encoded), None);
    }

    #[test]
    fn rejects_oversized_jpeg_during_header_preflight() {
        let dimension = u16::try_from(PIXEL_BOMB_DIMENSION).unwrap();
        let [height_hi, height_lo] = dimension.to_be_bytes();
        let [width_hi, width_lo] = dimension.to_be_bytes();
        let encoded = [
            0xff, 0xd8, // SOI
            0xff, 0xc0, // baseline SOF
            0x00, 0x11, // segment length
            0x08, // precision
            height_hi, height_lo, // height
            width_hi, width_lo, // width
            0x03,     // components
            0x01, 0x11, 0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00,
        ];
        let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(encoded));
        decoder.read_info().expect("JPEG header parses");
        let info = decoder.info().expect("JPEG dimensions");
        assert_eq!(
            (u32::from(info.width), u32::from(info.height)),
            (PIXEL_BOMB_DIMENSION, PIXEL_BOMB_DIMENSION)
        );

        assert_eq!(preflight_encoded_image(&encoded), None);
        assert_eq!(validate_encoded_image(&encoded), None);
    }

    #[test]
    fn rejects_oversized_webp_during_header_preflight() {
        let mut encoded = Vec::new();
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(&[1, 2, 3, 255], 1, 1, image_webp::ColorType::Rgba8)
            .expect("WebP fixture encodes");
        let header_offset = encoded
            .windows(4)
            .position(|window| window == b"VP8L")
            .expect("lossless WebP chunk")
            + 9;
        let encoded_dimension = PIXEL_BOMB_DIMENSION - 1;
        let dimension_bits = (encoded_dimension << 14) | encoded_dimension;
        encoded[header_offset..header_offset + 4].copy_from_slice(&dimension_bits.to_le_bytes());
        let decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(&encoded))
            .expect("mutated WebP header parses");
        assert_eq!(
            decoder.dimensions(),
            (PIXEL_BOMB_DIMENSION, PIXEL_BOMB_DIMENSION)
        );

        assert_eq!(preflight_encoded_image(&encoded), None);
        assert_eq!(validate_encoded_image(&encoded), None);
    }

    #[test]
    fn decodes_png_to_premultiplied_rgba() {
        let mut encoded = Vec::new();
        let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("PNG header")
            .write_image_data(&[240, 120, 60, 128, 10, 20, 30, 255])
            .expect("PNG data");

        let decoded = decode_image_rgba(&encoded).expect("PNG decode");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(decoded.pixels, [120, 60, 30, 128, 10, 20, 30, 255]);
    }

    #[test]
    fn decodes_profiled_corpus_jpeg_to_opaque_rgba() {
        let stream = include_str!(
            "../../../fixtures/renderer/streams/riv/clipping_and_draw_order.rive-stream"
        );
        let encoded = stream
            .lines()
            .find_map(|line| line.strip_prefix("decodeImage "))
            .and_then(|line| line.split_once("data="))
            .map(|(_, hex)| {
                hex.as_bytes()
                    .chunks_exact(2)
                    .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                    .collect::<Vec<_>>()
            })
            .expect("fixture JPEG");
        let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(&encoded));
        decoder.read_info().expect("JPEG header");
        assert!(decoder.icc_profile().is_some());

        let decoded = decode_image_rgba(&encoded).expect("JPEG decode");
        assert_eq!((decoded.width, decoded.height), (278, 278));
        assert_eq!(decoded.pixels.len(), 278 * 278 * 4);
        assert!(decoded.pixels.chunks_exact(4).all(|pixel| pixel[3] == 255));

        let (portable_width, portable_height, portable_rgba) =
            super::decode_portable_jpeg_rgba(&encoded, Some(super::MAX_DECODED_IMAGE_BYTES))
                .expect("portable JPEG decode");
        assert_eq!((portable_width, portable_height), (278, 278));
        assert_eq!(portable_rgba.len(), decoded.pixels.len());
    }

    #[test]
    fn decodes_lossy_and_lossless_webp() {
        let mut lossless = Vec::new();
        image_webp::WebPEncoder::new(&mut lossless)
            .encode(
                &[240, 120, 60, 128, 10, 20, 30, 255],
                2,
                1,
                image_webp::ColorType::Rgba8,
            )
            .expect("lossless WebP");
        let decoded = decode_image_rgba(&lossless).expect("lossless WebP decode");
        assert_eq!(decoded.pixels, [120, 60, 30, 128, 10, 20, 30, 255]);

        let lossy = [
            0x52, 0x49, 0x46, 0x46, 0x3c, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
            0x38, 0x20, 0x30, 0x00, 0x00, 0x00, 0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x02, 0x00,
            0x02, 0x00, 0x02, 0x00, 0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8, 0x00, 0x03,
            0xb0, 0x00, 0xfe, 0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8, 0xd7, 0xff,
            0x20, 0x3f, 0xe4, 0x07, 0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
        ];
        let decoded = decode_image_rgba(&lossy).expect("lossy WebP decode");
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert!(decoded.pixels.chunks_exact(4).all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn corrupt_payloads_fail_every_public_bounded_mode() {
        let mut truncated_webp = Vec::new();
        image_webp::WebPEncoder::new(&mut truncated_webp)
            .encode(&[240, 120, 60, 128], 1, 1, image_webp::ColorType::Rgba8)
            .expect("WebP fixture");
        truncated_webp.truncate(truncated_webp.len() / 2);

        for encoded in [&truncated_webp[..], b"not an image"] {
            assert_eq!(preflight_encoded_image(encoded), None);
            assert_eq!(decode_image_rgba(encoded), None);
            assert_eq!(decode_image_rgba_unbounded(encoded), None);
            assert_eq!(validate_encoded_image(encoded), None);
            assert_eq!(
                validate_encoded_image_with_policy(encoded, ImageAdmissionPolicy::BASELINE),
                None
            );
        }
    }

    #[test]
    fn admission_policy_can_only_tighten_baseline_safety() {
        let mut encoded = Vec::new();
        let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("PNG header")
            .write_image_data(&[255; 8])
            .expect("PNG data");

        assert!(validate_encoded_image(&encoded).is_some());
        assert_eq!(
            validate_encoded_image_with_policy(
                &encoded,
                ImageAdmissionPolicy {
                    max_encoded_bytes: usize::MAX,
                    max_dimension: 1,
                    max_decoded_bytes: usize::MAX,
                },
            ),
            None
        );
        assert_eq!(
            validate_encoded_image_with_policy(
                &encoded,
                ImageAdmissionPolicy {
                    max_encoded_bytes: encoded.len() - 1,
                    max_dimension: u32::MAX,
                    max_decoded_bytes: usize::MAX,
                },
            ),
            None
        );
        assert_eq!(
            validate_encoded_image_with_policy(
                &encoded,
                ImageAdmissionPolicy {
                    max_encoded_bytes: usize::MAX,
                    max_dimension: u32::MAX,
                    max_decoded_bytes: 7,
                },
            ),
            None
        );
    }

    #[test]
    fn unbounded_compatibility_mode_is_distinct_from_baseline_admission() {
        let width = MAX_IMAGE_DIMENSION + 1;
        let mut encoded = Vec::new();
        let mut encoder = png::Encoder::new(&mut encoded, width, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("PNG header")
            .write_image_data(&vec![255; width as usize * 4])
            .expect("PNG data");

        assert_eq!(decode_image_rgba(&encoded), None);
        assert_eq!(
            validate_encoded_image_with_policy(
                &encoded,
                ImageAdmissionPolicy {
                    max_encoded_bytes: usize::MAX,
                    max_dimension: u32::MAX,
                    max_decoded_bytes: usize::MAX,
                },
            ),
            None,
            "caller policy cannot relax baseline safety ceilings"
        );
        let decoded = decode_image_rgba_unbounded(&encoded).expect("compatibility decode");
        assert_eq!((decoded.width, decoded.height), (width, 1));
    }

    #[test]
    fn embedded_png_profile_changes_rgb_and_preserves_premultiplied_alpha() {
        let stream = nux_render_stream::RenderStream::parse(include_str!(
            "../../../fixtures/renderer/streams/gm/image_aa_border.rive-stream"
        ))
        .expect("ICC stream");
        let encoded = stream
            .resources
            .iter()
            .find_map(|resource| match resource {
                nux_render_stream::Resource::Image { data, .. } => Some(data.as_slice()),
                _ => None,
            })
            .expect("ICC PNG");
        #[cfg(feature = "icc")]
        {
            let reader = png::Decoder::new(std::io::Cursor::new(encoded))
                .read_info()
                .expect("PNG header");
            let profile = reader.info().icc_profile.as_ref().expect("ICC profile");
            let mut pixel = [64, 128, 192, 77];
            let original = pixel;
            super::convert_icc_rgba_to_srgb(&mut pixel, 1, profile);
            assert_ne!(pixel[..3], original[..3]);
            assert_eq!(pixel[3], original[3]);
        }

        let decoded = decode_image_rgba(encoded).expect("ICC PNG decode");
        assert_eq!((decoded.width, decoded.height), (319, 320));
        assert_eq!(decoded.pixels.len(), 319 * 320 * 4);
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn apple_jpeg_decode_fails_closed_when_imageio_rejects_input() {
        let encoded = [
            0xff, 0xd8, // SOI
            0xff, 0xc4, 0x00, 0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // DHT
            0xff, 0xc3, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x13,
            0x00, // SOF3, invalid 1x3 sampling for a single grayscale component
            0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x01, 0x00, 0x00, // SOS
            0x7f, 0xff, 0xd9, // zero difference and EOI
        ];
        let mut portable = jpeg_decoder::Decoder::new(std::io::Cursor::new(encoded));
        assert!(portable.decode().is_ok());
        assert!(super::decode_apple_image_rgba(&encoded, None).is_none());
        assert!(decode_image_rgba(&encoded).is_none());
    }

    #[test]
    fn decodes_png_straight_alpha_without_premultiplication_and_enforces_limit() {
        let mut encoded = Vec::new();
        let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("PNG header")
            .write_image_data(&[240, 120, 60, 128, 128, 128, 255, 0])
            .expect("PNG data");

        assert_eq!(
            super::peek_png_or_jpeg_dimensions(&encoded),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        // Tight budget rejects 8-byte decoded image when limit is 7.
        assert_eq!(super::decode_straight_rgba_with_limit(&encoded, 7), None);
        // Exact budget succeeds and preserves straight-alpha RGB channels (even when alpha == 0).
        let decoded =
            super::decode_straight_rgba_with_limit(&encoded, 8).expect("straight-alpha PNG decode");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(decoded.pixels, [240, 120, 60, 128, 128, 128, 255, 0]);
    }

    #[test]
    fn parse_webp_dimensions_handles_vp8x_vp8_vp8l_and_rejects_malformed() {
        // Bare VP8X with no image chunk must fail closed.
        let mut bare_vp8x = Vec::new();
        bare_vp8x.extend_from_slice(b"RIFF");
        bare_vp8x.extend_from_slice(&22u32.to_le_bytes());
        bare_vp8x.extend_from_slice(b"WEBPVP8X");
        bare_vp8x.extend_from_slice(&10u32.to_le_bytes());
        bare_vp8x.extend_from_slice(&[0x10, 0, 0, 0, 0x3f, 0x01, 0x00, 0xef, 0x00, 0x00]);
        assert_eq!(super::parse_webp_dimensions(&bare_vp8x), None);

        // VP8X (extended): 320x240 with a VP8L image chunk carrying bitstream bytes.
        let mut vp8x = Vec::new();
        vp8x.extend_from_slice(b"RIFF");
        vp8x.extend_from_slice(&36u32.to_le_bytes());
        vp8x.extend_from_slice(b"WEBPVP8X");
        vp8x.extend_from_slice(&10u32.to_le_bytes());
        vp8x.extend_from_slice(&[0x10, 0, 0, 0, 0x3f, 0x01, 0x00, 0xef, 0x00, 0x00]);
        vp8x.extend_from_slice(b"VP8L");
        vp8x.extend_from_slice(&6u32.to_le_bytes());
        vp8x.extend_from_slice(&[0x2f, 0x3f, 0xc1, 0x3b, 0x10, 0x00]);
        assert_eq!(super::parse_webp_dimensions(&vp8x), Some((320, 240)));

        // Truncated RIFF length must fail closed.
        let truncated = &vp8x[..vp8x.len() - 1];
        assert_eq!(super::parse_webp_dimensions(truncated), None);

        // Non-zero VP8X reserved bit must fail closed.
        let mut bad_flags = vp8x.clone();
        bad_flags[20] = 0x01;
        assert_eq!(super::parse_webp_dimensions(&bad_flags), None);

        // Invalid VP8 start code must fail closed.
        let mut bad_vp8 = Vec::new();
        bad_vp8.extend_from_slice(b"RIFF");
        bad_vp8.extend_from_slice(&22u32.to_le_bytes());
        bad_vp8.extend_from_slice(b"WEBPVP8 ");
        bad_vp8.extend_from_slice(&10u32.to_le_bytes());
        bad_vp8.extend_from_slice(&[0, 0, 0, 0x00, 0x00, 0x00, 0x02, 0x00, 0x02, 0x00]);
        assert_eq!(super::parse_webp_dimensions(&bad_vp8), None);

        // Truncated VP8 first-partition payload (standalone AND wrapped in VP8X) must fail closed.
        let short_vp8_payload = [
            0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x02, 0x00, 0x02, 0x00, 0x02, 0x00, 0x34, 0x25,
            0xa0, 0x02, 0x74, 0xba,
        ];
        let mut short_vp8_partition = Vec::new();
        short_vp8_partition.extend_from_slice(b"RIFF");
        short_vp8_partition.extend_from_slice(&30u32.to_le_bytes());
        short_vp8_partition.extend_from_slice(b"WEBPVP8 ");
        short_vp8_partition.extend_from_slice(&18u32.to_le_bytes());
        short_vp8_partition.extend_from_slice(&short_vp8_payload);
        assert_eq!(super::parse_webp_dimensions(&short_vp8_partition), None);
        assert_eq!(decode_image_rgba(&short_vp8_partition), None);

        let mut vp8x_short_vp8 = Vec::new();
        vp8x_short_vp8.extend_from_slice(b"RIFF");
        vp8x_short_vp8.extend_from_slice(&48u32.to_le_bytes());
        vp8x_short_vp8.extend_from_slice(b"WEBPVP8X");
        vp8x_short_vp8.extend_from_slice(&10u32.to_le_bytes());
        vp8x_short_vp8.extend_from_slice(&[0x00, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        vp8x_short_vp8.extend_from_slice(b"VP8 ");
        vp8x_short_vp8.extend_from_slice(&18u32.to_le_bytes());
        vp8x_short_vp8.extend_from_slice(&short_vp8_payload);
        assert_eq!(super::parse_webp_dimensions(&vp8x_short_vp8), None);
        assert_eq!(decode_image_rgba(&vp8x_short_vp8), None);

        // VP8 payload ending right after the 10-byte header + 14-byte first
        // partition (zero coefficient partition bytes) must fail closed.
        let mut no_coeff_vp8 = Vec::new();
        no_coeff_vp8.extend_from_slice(b"RIFF");
        no_coeff_vp8.extend_from_slice(&36u32.to_le_bytes());
        no_coeff_vp8.extend_from_slice(b"WEBPVP8 ");
        no_coeff_vp8.extend_from_slice(&24u32.to_le_bytes());
        no_coeff_vp8.extend_from_slice(&[
            0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x02, 0x00, 0x02, 0x00, 0x02, 0x00, 0x34, 0x25,
            0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8, 0x00, 0x03, 0xb0, 0x00,
        ]);
        assert_eq!(super::parse_webp_dimensions(&no_coeff_vp8), None);
        assert_eq!(decode_image_rgba(&no_coeff_vp8), None);

        // Static VP8X declaring a 2x2 canvas wrapping a 4x4 VP8 frame (mismatched
        // inner frame dimensions) must fail closed before allocation.
        let mut mismatched_vp8x = Vec::new();
        mismatched_vp8x.extend_from_slice(b"RIFF");
        mismatched_vp8x.extend_from_slice(&78u32.to_le_bytes());
        mismatched_vp8x.extend_from_slice(b"WEBPVP8X");
        mismatched_vp8x.extend_from_slice(&10u32.to_le_bytes());
        mismatched_vp8x.extend_from_slice(&[0x00, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        mismatched_vp8x.extend_from_slice(b"VP8 ");
        mismatched_vp8x.extend_from_slice(&48u32.to_le_bytes());
        mismatched_vp8x.extend_from_slice(&[
            0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x04, 0x00, 0x04, 0x00, 0x02, 0x00, 0x34, 0x25,
            0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8, 0x00, 0x03, 0xb0, 0x00, 0xfe, 0xf0, 0xc4, 0x0b,
            0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8, 0xd7, 0xff, 0x20, 0x3f, 0xe4, 0x07, 0xfc, 0x80,
            0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
        ]);
        assert_eq!(super::parse_webp_dimensions(&mismatched_vp8x), None);
        assert_eq!(preflight_encoded_image(&mismatched_vp8x), None);
        assert_eq!(decode_image_rgba(&mismatched_vp8x), None);
        assert_eq!(validate_encoded_image(&mismatched_vp8x), None);

        // Invalid VP8L signature byte must fail closed.
        let mut bad_vp8l = Vec::new();
        bad_vp8l.extend_from_slice(b"RIFF");
        bad_vp8l.extend_from_slice(&18u32.to_le_bytes());
        bad_vp8l.extend_from_slice(b"WEBPVP8L");
        bad_vp8l.extend_from_slice(&6u32.to_le_bytes());
        bad_vp8l.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(super::parse_webp_dimensions(&bad_vp8l), None);
    }

    #[test]
    fn rejects_truncated_and_corrupt_png_jpeg_and_webp_payloads() {
        fn extract_stream_image(stream: &str) -> Vec<u8> {
            stream
                .lines()
                .find_map(|line| line.strip_prefix("decodeImage "))
                .and_then(|line| line.split_once("data="))
                .map(|(_, hex)| {
                    hex.as_bytes()
                        .chunks_exact(2)
                        .map(|pair| {
                            u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()
                        })
                        .collect::<Vec<_>>()
                })
                .expect("stream image fixture")
        }

        // Real corpus PNG (image_aa_border): full passes, half / right after first IDAT header /
        // missing IEND / corrupt IDAT all fail in BOTH validate_encoded_image AND decode_image_rgba.
        let png_bytes = extract_stream_image(include_str!(
            "../../../fixtures/renderer/streams/gm/image_aa_border.rive-stream"
        ));
        assert!(validate_encoded_image(&png_bytes).is_some());
        assert_eq!(
            validate_encoded_image(&png_bytes[..png_bytes.len() / 2]),
            None
        );
        assert_eq!(decode_image_rgba(&png_bytes[..png_bytes.len() / 2]), None);
        let idat_pos = png_bytes
            .windows(4)
            .position(|window| window == b"IDAT")
            .expect("IDAT chunk");
        let after_idat_header = idat_pos + 4;
        assert_eq!(decode_image_rgba(&png_bytes[..after_idat_header]), None);
        assert_eq!(
            validate_encoded_image(&png_bytes[..png_bytes.len() - 12]),
            None
        );
        assert_eq!(decode_image_rgba(&png_bytes[..png_bytes.len() - 12]), None);
        let mut corrupt_png = png_bytes.clone();
        let mid = corrupt_png.len() / 2;
        corrupt_png[mid] ^= 0xff;
        assert_eq!(validate_encoded_image(&corrupt_png), None);
        assert_eq!(decode_image_rgba(&corrupt_png), None);

        // Real corpus JPEG (clipping_and_draw_order): full passes, half / missing EOI fail
        // in BOTH validate_encoded_image AND decode_image_rgba.
        let jpg_bytes = extract_stream_image(include_str!(
            "../../../fixtures/renderer/streams/riv/clipping_and_draw_order.rive-stream"
        ));
        assert!(validate_encoded_image(&jpg_bytes).is_some());
        assert_eq!(
            validate_encoded_image(&jpg_bytes[..jpg_bytes.len() / 2]),
            None
        );
        assert_eq!(decode_image_rgba(&jpg_bytes[..jpg_bytes.len() / 2]), None);
        assert_eq!(
            validate_encoded_image(&jpg_bytes[..jpg_bytes.len() - 2]),
            None
        );
        assert_eq!(decode_image_rgba(&jpg_bytes[..jpg_bytes.len() - 2]), None);

        // Complete WebP: full passes, half / minus 1 byte fail.
        let pixels: Vec<u8> = (0..(16 * 16 * 4)).map(|i| (i % 251) as u8).collect();
        let mut webp_bytes = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_bytes)
            .encode(&pixels, 16, 16, image_webp::ColorType::Rgba8)
            .expect("WebP encodes");
        assert!(validate_encoded_image(&webp_bytes).is_some());
        assert_eq!(
            validate_encoded_image(&webp_bytes[..webp_bytes.len() / 2]),
            None
        );
        assert_eq!(
            validate_encoded_image(&webp_bytes[..webp_bytes.len() - 1]),
            None
        );
    }

    #[test]
    fn expand_pixels_to_rgba_preserves_exact_allocation_capacity() {
        let rgb = vec![12u8; 300 * 300 * 3];
        let rgba = super::expand_pixels_to_rgba::<3>(&rgb, |[r, g, b]| [r, g, b, 255])
            .expect("exact RGB->RGBA expansion");
        assert_eq!(rgba.len(), 300 * 300 * 4);
        assert_eq!(rgba.capacity(), 300 * 300 * 4);
        assert_eq!(&rgba[..4], &[12, 12, 12, 255]);
    }

    #[test]
    fn rejects_png_with_incomplete_scanlines_and_valid_crcs() {
        fn png_crc32(chunk_type: &[u8; 4], payload: &[u8]) -> u32 {
            let mut crc = 0xffff_ffff_u32;
            for &byte in chunk_type.iter().chain(payload.iter()) {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    let mask = 0u32.wrapping_sub(crc & 1);
                    crc = (crc >> 1) ^ (0xedb8_8320_u32 & mask);
                }
            }
            !crc
        }

        // Encode a valid 64x32 PNG, then rewrite IHDR height to 64 with a valid CRC
        // so every chunk CRC and IEND is intact while IDAT only holds 32 scanlines.
        let mut png_64x32 = Vec::new();
        let mut encoder = png::Encoder::new(&mut png_64x32, 64, 32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("PNG header")
            .write_image_data(&vec![128u8; 64 * 32 * 4])
            .expect("PNG data");
        assert!(validate_encoded_image(&png_64x32).is_some());

        let mut png_short_rows = png_64x32;
        png_short_rows[20..24].copy_from_slice(&64u32.to_be_bytes());
        let ihdr_crc = png_crc32(b"IHDR", &png_short_rows[16..29]);
        png_short_rows[29..33].copy_from_slice(&ihdr_crc.to_be_bytes());
        assert_eq!(validate_encoded_image(&png_short_rows), None);
    }

    #[test]
    fn rejects_incomplete_webp_frames_missing_metadata_and_truncated_iccp() {
        // 5-byte VP8L header-only WebP (no compressed pixel bitstream) must fail
        // closed in BOTH validate_encoded_image AND decode_image_rgba.
        let mut vp8l_header_only = Vec::new();
        vp8l_header_only.extend_from_slice(b"RIFF");
        vp8l_header_only.extend_from_slice(&18u32.to_le_bytes());
        vp8l_header_only.extend_from_slice(b"WEBPVP8L");
        vp8l_header_only.extend_from_slice(&5u32.to_le_bytes());
        vp8l_header_only.extend_from_slice(&[0x2f, 0x00, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(validate_encoded_image(&vp8l_header_only), None);
        assert_eq!(decode_image_rgba(&vp8l_header_only), None);

        // Valid 2x2 lossy VP8 chunk bytes (FourCC + size + 48-byte payload).
        let vp8_chunk = [
            0x56, 0x50, 0x38, 0x20, 0x30, 0x00, 0x00, 0x00, 0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a,
            0x02, 0x00, 0x02, 0x00, 0x02, 0x00, 0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8,
            0x00, 0x03, 0xb0, 0x00, 0xfe, 0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8,
            0xd7, 0xff, 0x20, 0x3f, 0xe4, 0x07, 0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
        ];

        // VP8X claiming EXIF (flag 0x08) with no EXIF chunk present must fail
        // closed across preflight, canonical decode, and admission.
        let mut vp8x_missing_exif = Vec::new();
        let body_len = u32::try_from(4 + 18 + vp8_chunk.len()).unwrap();
        vp8x_missing_exif.extend_from_slice(b"RIFF");
        vp8x_missing_exif.extend_from_slice(&body_len.to_le_bytes());
        vp8x_missing_exif.extend_from_slice(b"WEBPVP8X");
        vp8x_missing_exif.extend_from_slice(&10u32.to_le_bytes());
        vp8x_missing_exif.extend_from_slice(&[0x08, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        vp8x_missing_exif.extend_from_slice(&vp8_chunk);
        assert_eq!(preflight_encoded_image(&vp8x_missing_exif), None);
        assert_eq!(decode_image_rgba(&vp8x_missing_exif), None);
        assert_eq!(validate_encoded_image(&vp8x_missing_exif), None);

        // VP8X claiming ICCP (flag 0x20) with an ICCP chunk declaring 52 bytes but truncated to 6.
        let mut vp8x_truncated_iccp = Vec::new();
        let truncated_iccp_len = u32::try_from(4 + 18 + vp8_chunk.len() + 8 + 6).unwrap();
        vp8x_truncated_iccp.extend_from_slice(b"RIFF");
        vp8x_truncated_iccp.extend_from_slice(&truncated_iccp_len.to_le_bytes());
        vp8x_truncated_iccp.extend_from_slice(b"WEBPVP8X");
        vp8x_truncated_iccp.extend_from_slice(&10u32.to_le_bytes());
        vp8x_truncated_iccp.extend_from_slice(&[0x20, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        vp8x_truncated_iccp.extend_from_slice(&vp8_chunk);
        vp8x_truncated_iccp.extend_from_slice(b"ICCP");
        vp8x_truncated_iccp.extend_from_slice(&52u32.to_le_bytes());
        vp8x_truncated_iccp.extend_from_slice(&[0u8; 6]);
        assert_eq!(validate_encoded_image(&vp8x_truncated_iccp), None);
        #[cfg(not(target_vendor = "apple"))]
        assert_eq!(decode_image_rgba(&vp8x_truncated_iccp), None);
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn decode_apple_bitmap_still_decodes_non_canonical_imageio_formats_like_gif() {
        // Minimal valid 1x1 GIF89a image.
        const GIF_1X1: &[u8] = &[
            0x47, 0x49, 0x46, 0x38, 0x39, 0x61, // GIF89a
            0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, // 1x1, 2-color GCT
            0xff, 0x00, 0x00, 0x00, 0x00, 0x00, // red, black
            0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, // image descriptor
            0x02, 0x02, 0x44, 0x01, 0x00, // LZW pixel data
            0x3b, // trailer
        ];
        let decoded = super::decode_apple_bitmap(GIF_1X1).expect("GIF decodes via ImageIO");
        assert_eq!((decoded.width, decoded.height), (1, 1));
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn apple_png_decode_preserves_gama_color_management_matching_imageio() {
        let mut encoded = Vec::new();
        let mut encoder = png::Encoder::new(&mut encoded, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_gamma(png::ScaledFloat::new(1.0)); // gAMA = 100000 (linear)
        encoder
            .write_header()
            .expect("PNG header")
            .write_image_data(&[128, 128, 128])
            .expect("PNG pixels");

        let canonical = decode_image_rgba(&encoded).expect("canonical Apple PNG decode");
        let direct = super::decode_apple_bitmap(&encoded).expect("direct Apple PNG decode");
        assert_eq!(canonical.pixels, direct.pixels);
        assert!(
            canonical.pixels[0] > 170,
            "expected gAMA=1.0 linear mid-gray to gamma-encode toward sRGB, got {:?}",
            canonical.pixels
        );
    }

    #[test]
    fn admission_rejects_animated_apng_and_webp_including_mismatched_frame_counts() {
        fn png_chunk(chunk_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut crc = 0xffff_ffff_u32;
            for &byte in chunk_type.iter().chain(payload.iter()) {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    let mask = 0u32.wrapping_sub(crc & 1);
                    crc = (crc >> 1) ^ (0xedb8_8320_u32 & mask);
                }
            }
            let crc = !crc;
            let mut out = Vec::with_capacity(12 + payload.len());
            out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
            out.extend_from_slice(chunk_type);
            out.extend_from_slice(payload);
            out.extend_from_slice(&crc.to_be_bytes());
            out
        }

        // Two-frame APNG (including declaring acTL.num_frames = 1 with a trailing corrupt fdAT):
        // static-image admission explicitly rejects all APNG streams.
        let mut base_png = Vec::new();
        let mut encoder = png::Encoder::new(&mut base_png, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("PNG header")
            .write_image_data(&[255, 0, 0, 255])
            .expect("PNG data");
        let ihdr = &base_png[8..33];
        let idat = &base_png[33..base_png.len() - 12];
        for declared_frames in [1u32, 2u32] {
            let mut apng = Vec::new();
            apng.extend_from_slice(b"\x89PNG\r\n\x1a\n");
            apng.extend_from_slice(ihdr);
            let mut actl = [0u8; 8];
            actl[0..4].copy_from_slice(&declared_frames.to_be_bytes());
            apng.extend_from_slice(&png_chunk(b"acTL", &actl));
            let mut fctl0 = [0u8; 26];
            fctl0[4..8].copy_from_slice(&1u32.to_be_bytes());
            fctl0[8..12].copy_from_slice(&1u32.to_be_bytes());
            apng.extend_from_slice(&png_chunk(b"fcTL", &fctl0));
            apng.extend_from_slice(idat);
            let mut fctl1 = fctl0;
            fctl1[0..4].copy_from_slice(&1u32.to_be_bytes());
            apng.extend_from_slice(&png_chunk(b"fcTL", &fctl1));
            apng.extend_from_slice(&png_chunk(b"fdAT", &[0, 0, 0, 2, 0xde, 0xad, 0xbe, 0xef]));
            apng.extend_from_slice(&png_chunk(b"IEND", &[]));
            assert_eq!(validate_encoded_image(&apng), None);
        }

        // Animated WebP (both with corrupt frame 1 and with interleaved XMP): explicitly rejected.
        let mut single_webp = Vec::new();
        image_webp::WebPEncoder::new(&mut single_webp)
            .encode(&[255, 0, 0, 255], 1, 1, image_webp::ColorType::Rgba8)
            .expect("WebP encodes");
        let valid_vp8l_chunk = &single_webp[12..];
        let mut anmf0 = Vec::new();
        anmf0.extend_from_slice(&[0u8; 16]);
        anmf0.extend_from_slice(valid_vp8l_chunk);
        let mut anmf1 = Vec::new();
        anmf1.extend_from_slice(&[0u8; 16]);
        anmf1.extend_from_slice(valid_vp8l_chunk);

        let mut body = Vec::new();
        body.extend_from_slice(b"WEBP");
        body.extend_from_slice(b"VP8X");
        body.extend_from_slice(&10u32.to_le_bytes());
        body.extend_from_slice(&[0x16, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // alpha + XMP + animation
        body.extend_from_slice(b"ANIM");
        body.extend_from_slice(&6u32.to_le_bytes());
        body.extend_from_slice(&[0u8; 6]);
        body.extend_from_slice(b"ANMF");
        body.extend_from_slice(&u32::try_from(anmf0.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&anmf0);
        if anmf0.len() % 2 == 1 {
            body.push(0);
        }
        body.extend_from_slice(b"XMP ");
        body.extend_from_slice(&4u32.to_le_bytes());
        body.extend_from_slice(b"<x/>");
        body.extend_from_slice(b"ANMF");
        body.extend_from_slice(&u32::try_from(anmf1.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&anmf1);
        if anmf1.len() % 2 == 1 {
            body.push(0);
        }
        let mut anim_webp = Vec::new();
        anim_webp.extend_from_slice(b"RIFF");
        anim_webp.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        anim_webp.extend_from_slice(&body);
        assert_eq!(validate_encoded_image(&anim_webp), None);
    }
}
