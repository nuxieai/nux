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
#[cfg(feature = "software-decoders")]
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

/// Whether this build includes a built-in encoded-image decoder for
/// `decode_image_rgba` and `decode_straight_rgba_with_limit` (Apple ImageIO on
/// Apple targets, or the pure-Rust `software-decoders` feature elsewhere).
pub const HAS_BUILT_IN_IMAGE_DECODER: bool =
    cfg!(any(target_vendor = "apple", feature = "software-decoders"));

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

    #[cfg(feature = "software-decoders")]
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
///
/// Requires the `software-decoders` feature; returns `None` when disabled.
pub fn decode_png_bitmap(data: &[u8]) -> Option<DecodedBitmap> {
    #[cfg(not(feature = "software-decoders"))]
    {
        let _ = data;
        None
    }
    #[cfg(feature = "software-decoders")]
    {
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
}

/// The JPEG host boundary used by DecodeJpeg: eight-bit RGB, without the
/// renderer's optional ICC-to-sRGB conversion or added alpha channel.
///
/// Requires the `software-decoders` feature; returns `None` when disabled.
pub fn decode_jpeg_bitmap(data: &[u8]) -> Option<DecodedBitmap> {
    #[cfg(not(feature = "software-decoders"))]
    {
        let _ = data;
        None
    }
    #[cfg(feature = "software-decoders")]
    {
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
        let pixels = if info.pixel_format == jpeg_decoder::PixelFormat::RGB24 {
            decoded
        } else {
            let mut pixels = zeroed_buffer(expected_size)?;
            match info.pixel_format {
                jpeg_decoder::PixelFormat::L8 => {
                    for (out, value) in pixels.chunks_exact_mut(3).zip(decoded) {
                        out.fill(value);
                    }
                }
                jpeg_decoder::PixelFormat::L16
                | jpeg_decoder::PixelFormat::CMYK32
                | jpeg_decoder::PixelFormat::RGB24 => return None,
            }
            pixels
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
}

/// Decode the first WebP frame into RGBA at the start of the canvas, matching
/// WebPDemuxGetFrame(1) + WebPDecode(fragment) rather than animation composition.
///
/// Requires the `software-decoders` feature; returns `None` when disabled.
pub fn decode_webp_bitmap(data: &[u8]) -> Option<DecodedBitmap> {
    #[cfg(not(feature = "software-decoders"))]
    {
        let _ = data;
        None
    }
    #[cfg(feature = "software-decoders")]
    {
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
}

// image-webp accepts a RIFF container rather than libwebp's bare first-frame
// fragment. Keep its encoded VP8/VP8L/ALPH payload unchanged and add only the
// container metadata needed by that host API; do not composite frame offsets.
#[cfg(feature = "software-decoders")]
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
    let (width, height, pixels) = decode_apple_image_rgba(data, None, false)?;
    Some(DecodedBitmap {
        width,
        height,
        pixel_format: BitmapPixelFormat::RgbaPremul,
        pixels,
    })
}

/// Inspect the header of an encoded PNG, JPEG, or WebP image and return its
/// raw dimensions without enforcing dimension ceilings or allocating pixels.
///
/// Useful when a caller enforces its own cumulative decoded-pixel budget
/// across multiple images and wants to distinguish an oversized image from
/// corrupt/unsupported bytes.
#[must_use]
pub fn peek_encoded_image_dimensions(data: &[u8]) -> Option<DecodedImageDimensions> {
    let (width, height) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        parse_png_ihdr_dimensions(data)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        parse_jpeg_sof_dimensions(data)?
    } else if is_webp_container(data) {
        parse_webp_header_dimensions(data)?
    } else {
        return None;
    };
    Some(DecodedImageDimensions { width, height })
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
        parse_png_ihdr_dimensions(data)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        parse_jpeg_sof_dimensions(data)?
    } else {
        return None;
    };
    Some(DecodedImageDimensions { width, height })
}

/// Decode an encoded PNG, JPEG, or WebP image into tightly-packed **straight-alpha**
/// RGBA8 pixels while enforcing `max_decoded_bytes` before pixel allocation.
///
/// Unlike [`decode_image_rgba`], RGB channels are returned in straight alpha
/// and no ICC-to-sRGB transform is applied so glTF PBR material textures
/// (`baseColorTexture`, `metallicRoughnessTexture`, `normalTexture`,
/// `occlusionTexture`, `emissiveTexture`) retain straight channel values across
/// every platform. When Apple ImageIO exposes premultiplied pixels (such as
/// iOS PNG decoding with `kCGImageAlphaPremultipliedLast`), RGB channels are
/// unpremultiplied back to straight RGBA8 (lossless for opaque `alpha == 255`,
/// rounded for `0 < alpha < 255`, and zeroed when `alpha == 0`).
#[must_use]
pub fn decode_straight_rgba_with_limit(
    data: &[u8],
    max_decoded_bytes: usize,
) -> Option<DecodedImageRgba> {
    if data.len() > MAX_ENCODED_IMAGE_BYTES || max_decoded_bytes == 0 {
        return None;
    }
    let effective_limit = max_decoded_bytes.min(MAX_DECODED_IMAGE_BYTES);
    #[cfg(target_vendor = "apple")]
    let (width, height, pixels) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (expected_w, expected_h) = parse_png_ihdr_dimensions(data)?;
        decoded_rgba_len_with_limit(expected_w, expected_h, Some(effective_limit))?;
        let static_png = validate_png_chunks_and_extract_static(data)?;
        let png_bytes = static_png.as_deref().unwrap_or(data);
        decode_apple_straight_image_rgba(png_bytes, expected_w, expected_h, effective_limit)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        let (expected_w, expected_h) = parse_jpeg_sof_dimensions(data)?;
        decoded_rgba_len_with_limit(expected_w, expected_h, Some(effective_limit))?;
        if !is_complete_jpeg_container(data) {
            return None;
        }
        decode_apple_straight_image_rgba(data, expected_w, expected_h, effective_limit)?
    } else if is_webp_container(data) {
        let bounded = webp_riff_slice(data)?;
        let (expected_w, expected_h) = parse_webp_header_dimensions(bounded)?;
        decoded_rgba_len_with_limit(expected_w, expected_h, Some(effective_limit))?;
        if !is_complete_webp_container(bounded) {
            return None;
        }
        let patches = webp_preserve_alpha_patches(bounded);
        let patched = if patches.count == 0 {
            None
        } else {
            let mut buf = Vec::new();
            buf.try_reserve_exact(bounded.len()).ok()?;
            buf.extend_from_slice(bounded);
            for (offset, byte) in patches.as_slice() {
                if let Some(slot) = buf.get_mut(*offset) {
                    *slot = *byte;
                }
            }
            Some(buf)
        };
        let webp_bytes = patched.as_deref().unwrap_or(bounded);
        decode_apple_straight_image_rgba(webp_bytes, expected_w, expected_h, effective_limit)?
    } else {
        return None;
    };
    #[cfg(all(not(target_vendor = "apple"), feature = "software-decoders"))]
    let (width, height, pixels) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_portable_straight_png_rgba(data, effective_limit)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        decode_portable_straight_jpeg_rgba(data, effective_limit)?
    } else if is_webp_container(data) {
        decode_portable_straight_webp_rgba(data, effective_limit)?
    } else {
        return None;
    };
    #[cfg(all(not(target_vendor = "apple"), not(feature = "software-decoders")))]
    {
        let _ = effective_limit;
        None
    }
    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    {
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
}

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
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

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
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

#[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
#[derive(Clone, Copy)]
struct WebpBytePatches {
    entries: [(usize, u8); 2],
    count: usize,
}

#[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
impl WebpBytePatches {
    const EMPTY: Self = Self {
        entries: [(usize::MAX, 0); 2],
        count: 0,
    };

    fn push(&mut self, offset: usize, byte: u8) {
        if let Some(slot) = self.entries.get_mut(self.count) {
            *slot = (offset, byte);
            self.count = self.count.saturating_add(1);
        }
    }

    #[cfg(target_vendor = "apple")]
    fn as_slice(&self) -> &[(usize, u8)] {
        self.entries.get(..self.count).unwrap_or(&[])
    }
}

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
struct PatchedByteReader<'a> {
    data: &'a [u8],
    pos: usize,
    patches: WebpBytePatches,
}

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
impl<'a> PatchedByteReader<'a> {
    fn new(data: &'a [u8], patches: WebpBytePatches) -> Self {
        Self {
            data,
            pos: 0,
            patches,
        }
    }
}

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
impl std::io::Read for PatchedByteReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let avail = std::io::BufRead::fill_buf(self)?;
        let n = avail.len().min(buf.len());
        if let (Some(dst), Some(src)) = (buf.get_mut(..n), avail.get(..n)) {
            dst.copy_from_slice(src);
        }
        std::io::BufRead::consume(self, n);
        Ok(n)
    }
}

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
impl std::io::BufRead for PatchedByteReader<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.pos >= self.data.len() {
            return Ok(&[]);
        }
        let mut next_patch = self.data.len();
        let active = self.patches.entries.get(..self.patches.count).unwrap_or(&[]);
        for (idx, &(offset, _)) in active.iter().enumerate() {
            if offset == self.pos {
                if let Some((_, byte)) = self.patches.entries.get(idx) {
                    return Ok(std::slice::from_ref(byte));
                }
            } else if offset > self.pos && offset < next_patch {
                next_patch = offset;
            }
        }
        Ok(self.data.get(self.pos..next_patch).unwrap_or(&[]))
    }

    fn consume(&mut self, amt: usize) {
        self.pos = self.pos.saturating_add(amt).min(self.data.len());
    }
}

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
impl std::io::Seek for PatchedByteReader<'_> {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        let len_i64 = i64::try_from(self.data.len()).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "slice exceeds i64")
        })?;
        let target: i64 = match pos {
            std::io::SeekFrom::Start(offset) => i64::try_from(offset).map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek overflow")
            })?,
            std::io::SeekFrom::End(delta) => len_i64.checked_add(delta).ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek overflow")
            })?,
            std::io::SeekFrom::Current(delta) => {
                let cur = i64::try_from(self.pos).map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek overflow")
                })?;
                cur.checked_add(delta).ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek overflow")
                })?
            }
        };
        if target < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid seek to a negative position",
            ));
        }
        let target_usize = usize::try_from(target).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek overflow")
        })?;
        self.pos = target_usize;
        Ok(u64::try_from(target_usize).unwrap_or(u64::MAX))
    }
}

/// Returns the payload start offset of the first top-level `VP8L` chunk inside
/// a validated `VP8X` RIFF slice, if present.
#[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
fn webp_vp8x_vp8l_payload_offset(bounded: &[u8]) -> Option<usize> {
    let mut offset = 12usize;
    while let Some(header) = bounded.get(offset..).and_then(|rest| rest.get(..8)) {
        let header: &[u8; 8] = header.try_into().ok()?;
        let [c0, c1, c2, c3, n0, n1, n2, n3] = *header;
        let payload_start = offset.checked_add(8)?;
        if &[c0, c1, c2, c3] == b"VP8L" {
            return Some(payload_start);
        }
        let size = usize::try_from(u32::from_le_bytes([n0, n1, n2, n3])).ok()?;
        let end = payload_start.checked_add(size)?;
        offset = end.checked_add(size & 1)?;
    }
    None
}

/// RFC 9649 §3 defines the VP8L `alpha_is_used` header bit as a non-normative
/// hint, yet both `image-webp` 0.2.4 and Apple ImageIO drop the decoded alpha
/// channel when that bit (or the `VP8X` alpha flag) is clear. Force the
/// lossless/animated alpha flag on so straight RGBA samples are always
/// retained without discarding real transparency.
#[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
fn webp_preserve_alpha_patches(bounded: &[u8]) -> WebpBytePatches {
    let mut patches = WebpBytePatches::EMPTY;
    match bounded.get(12..16) {
        Some(b"VP8L") => {
            if let Some(&byte) = bounded.get(24)
                && (byte & 0x10) == 0
            {
                patches.push(24, byte | 0x10);
            }
        }
        Some(b"VP8X") => {
            let Some(&flags) = bounded.get(20) else {
                return patches;
            };
            let is_animated = (flags & 0x02) != 0;
            let has_alpha_flag = (flags & 0x10) != 0;
            if is_animated {
                if !has_alpha_flag {
                    patches.push(20, flags | 0x10);
                }
            } else if let Some(vp8l_payload) = webp_vp8x_vp8l_payload_offset(bounded) {
                if !has_alpha_flag {
                    patches.push(20, flags | 0x10);
                }
                if let Some(hint_off) = vp8l_payload.checked_add(4)
                    && let Some(&hint_byte) = bounded.get(hint_off)
                    && (hint_byte & 0x10) == 0
                {
                    patches.push(hint_off, hint_byte | 0x10);
                }
            }
        }
        _ => {}
    }
    patches
}

#[cfg(all(feature = "software-decoders", any(not(target_vendor = "apple"), test)))]
fn decode_portable_straight_webp_rgba(
    data: &[u8],
    max_decoded_bytes: usize,
) -> Option<(u32, u32, Vec<u8>)> {
    let bounded = webp_riff_slice(data)?;
    let (expected_w, expected_h) = parse_webp_header_dimensions(bounded)?;
    let expected_rgba =
        decoded_rgba_len_with_limit(expected_w, expected_h, Some(max_decoded_bytes))?;
    if !is_complete_webp_container(bounded) {
        return None;
    }
    let reader = PatchedByteReader::new(bounded, webp_preserve_alpha_patches(bounded));
    let mut decoder = image_webp::WebPDecoder::new(reader).ok()?;
    let codec_limit = max_decoded_bytes.saturating_add(64 * 1024);
    decoder.set_memory_limit(codec_limit);
    let (width, height) = decoder.dimensions();
    if (width, height) != (expected_w, expected_h) {
        return None;
    }
    let has_alpha = decoder.has_alpha();
    let output_buffer_size = decoder.output_buffer_size()?;
    if output_buffer_size > expected_rgba {
        return None;
    }
    let mut decoded = zeroed_buffer(output_buffer_size)?;
    decoder.read_image(&mut decoded).ok()?;
    let pixels = if has_alpha {
        decoded
    } else {
        expand_pixels_to_rgba::<3>(&decoded, |[r, g, b]| [r, g, b, 255])?
    };
    Some((width, height, pixels))
}

/// Fully decode a supported encoded image into the same canonical pixel
/// representation used by Rive's `Bitmap::decode` scripting path.
///
/// On Apple platforms (macOS and iOS) this uses hardware-accelerated
/// ImageIO/CoreGraphics matching upstream `rive-runtime`, guarded by baseline
/// header preflight and container completeness checks. Call
/// [`validate_encoded_image`] or [`validate_encoded_image_with_policy`] when
/// strict cross-platform admission validation of compressed streams is required.
#[must_use]
pub fn decode_image_rgba(data: &[u8]) -> Option<DecodedImageRgba> {
    decode_image_rgba_internal(data, Some(MAX_DECODED_IMAGE_BYTES))
}

/// Decode for pinned low-level compatibility surfaces, which do not impose
/// the bounded high-level import policy. Integer overflow and allocation
/// failure remain checked, but there is no product support ceiling.
#[must_use]
pub fn decode_image_rgba_unbounded(data: &[u8]) -> Option<DecodedImageRgba> {
    decode_image_rgba_internal(data, None)
}

/// Validate an encoded image against baseline safety ceilings and a stricter
/// caller-owned admission policy.
///
/// The policy is checked against baseline-safe header dimensions before pixel
/// allocation, then acceptance is proven by single-pass structural validation
/// (streaming PNG validation with bounded metadata/window limits and portable
/// JPEG/WebP decoding) plus Apple ImageIO dimension/materialization agreement
/// on Apple hosts.
/// Requires the `software-decoders` feature; fails closed (`None`) when
/// disabled so callers never confuse header preflight with full structural
/// payload validation.
#[must_use]
pub fn validate_encoded_image_with_policy(
    data: &[u8],
    policy: ImageAdmissionPolicy,
) -> Option<DecodedImageDimensions> {
    #[cfg(not(feature = "software-decoders"))]
    {
        let _ = (data, policy);
        None
    }
    #[cfg(feature = "software-decoders")]
    {
        if data.len() > MAX_ENCODED_IMAGE_BYTES || data.len() > policy.max_encoded_bytes {
            return None;
        }
        let dimensions = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            validate_portable_png(data, Some(MAX_DECODED_IMAGE_BYTES), policy)?
        } else {
            let decoded =
                decode_image_rgba_portable(data, Some(MAX_DECODED_IMAGE_BYTES), Some(policy))?;
            DecodedImageDimensions {
                width: decoded.width,
                height: decoded.height,
            }
        };
        #[cfg(target_vendor = "apple")]
        if !apple_imageio_admits_dimensions(data, dimensions) {
            return None;
        }
        Some(dimensions)
    }
}

fn decode_image_rgba_internal(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
) -> Option<DecodedImageRgba> {
    if max_decoded_bytes.is_some() && data.len() > MAX_ENCODED_IMAGE_BYTES {
        return None;
    }
    #[cfg(target_vendor = "apple")]
    {
        let expected = preflight_encoded_image_with_limit(data, max_decoded_bytes)?;
        if !is_complete_image_container(data) {
            return None;
        }
        let (width, height, pixels) = decode_apple_image_rgba(data, max_decoded_bytes, true)?;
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
    #[cfg(all(not(target_vendor = "apple"), feature = "software-decoders"))]
    {
        decode_image_rgba_portable(data, max_decoded_bytes, None)
    }
    #[cfg(all(not(target_vendor = "apple"), not(feature = "software-decoders")))]
    {
        None
    }
}

#[cfg(feature = "software-decoders")]
fn decode_image_rgba_portable(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
    policy: Option<ImageAdmissionPolicy>,
) -> Option<DecodedImageRgba> {
    if max_decoded_bytes.is_some() && data.len() > MAX_ENCODED_IMAGE_BYTES {
        return None;
    }
    if let Some(policy) = policy
        && data.len() > policy.max_encoded_bytes
    {
        return None;
    }
    let (width, height, pixels) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_portable_png_rgba(data, max_decoded_bytes, policy)?
    } else if data.starts_with(&[0xff, 0xd8]) {
        decode_portable_jpeg_rgba(data, max_decoded_bytes, policy)?
    } else if is_webp_container(data) {
        decode_portable_webp_rgba(data, max_decoded_bytes, policy)?
    } else {
        return None;
    };
    if pixels.len() != decoded_rgba_len_with_limit(width, height, max_decoded_bytes)? {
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
/// [`validate_encoded_container_complete`] for feature-independent container
/// framing validation, or [`validate_encoded_image`] when complete software
/// decoding is required.
#[must_use]
pub fn preflight_encoded_image(data: &[u8]) -> Option<DecodedImageDimensions> {
    if data.len() > MAX_ENCODED_IMAGE_BYTES {
        return None;
    }
    preflight_encoded_image_with_limit(data, Some(MAX_DECODED_IMAGE_BYTES))
}

/// Validate that `data` is a supported PNG, JPEG, or WebP whose header
/// satisfies baseline resource ceilings (`1..=8192` per side, `<= 64 MiB`
/// encoded and decoded RGBA) and whose container framing is structurally
/// complete without running any software pixel decoder.
///
/// Specifically verifies:
/// - PNG: signature, valid `IHDR` CRC and fields, at least one non-empty
///   `IDAT` chunk, and a zero-length `IEND` chunk with valid CRC.
/// - JPEG: `SOI`, marker-aware segment traversal skipping length-delimited
///   metadata segments (so an embedded EXIF thumbnail's `FF D9` cannot satisfy
///   the outer image's `EOI`), outer `SOF`, non-empty `SOS` entropy scan, and
///   outer `EOI` (`FF D9`).
/// - WebP: bounded `RIFF....WEBP` container with valid `VP8 `, `VP8L`, or
///   `VP8X` inner frame dimensions and complete chunk traversal to `riff_end`.
///
/// Works identically with or without the `software-decoders` feature. Unlike
/// [`validate_encoded_image`], this does not decompress pixel streams; browser
/// WASM hosts pair it with native `createImageBitmap` decoding.
#[must_use]
pub fn validate_encoded_container_complete(data: &[u8]) -> Option<DecodedImageDimensions> {
    let dimensions = preflight_encoded_image(data)?;
    is_complete_image_container(data).then_some(dimensions)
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
#[must_use]
pub fn validate_encoded_image(data: &[u8]) -> Option<DecodedImageDimensions> {
    validate_encoded_image_with_policy(data, ImageAdmissionPolicy::BASELINE)
}

#[cfg(feature = "software-decoders")]
fn decode_portable_png_rgba(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
    policy: Option<ImageAdmissionPolicy>,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png_decoder_with_limit(data, max_decoded_bytes);
    decoder.ignore_checksums(false);
    let header = decoder.read_header_info().ok()?;
    let expected = DecodedImageDimensions {
        width: header.width,
        height: header.height,
    };
    decoded_rgba_len_with_limit(expected.width, expected.height, max_decoded_bytes)?;
    if let Some(policy) = policy
        && !policy.admits_dimensions(expected)
    {
        return None;
    }
    let mut reader = decoder.read_info().ok()?;
    #[cfg(feature = "icc")]
    let icc_profile = reader
        .info()
        .icc_profile
        .as_ref()
        .map(|profile| profile.as_ref().to_vec());
    let output_buffer_size = reader.output_buffer_size()?;
    if max_decoded_bytes.is_some_and(|limit| output_buffer_size > limit) {
        return None;
    }
    if !is_complete_png_container(data) {
        return None;
    }
    let mut decoded = zeroed_buffer(output_buffer_size)?;
    let info = reader.next_frame(&mut decoded).ok()?;
    if (info.width, info.height) != (expected.width, expected.height) {
        return None;
    }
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
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFDataGetLength(data: *const c_void) -> isize;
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
    fn CGImageGetBitmapInfo(image: *const c_void) -> u32;
    fn CGImageGetBitsPerComponent(image: *const c_void) -> usize;
    fn CGImageGetBitsPerPixel(image: *const c_void) -> usize;
    fn CGImageGetBytesPerRow(image: *const c_void) -> usize;
    fn CGImageGetColorSpace(image: *const c_void) -> *const c_void;
    fn CGImageGetDataProvider(image: *const c_void) -> *const c_void;
    fn CGDataProviderCopyData(provider: *const c_void) -> *const c_void;
    fn CGColorSpaceGetModel(space: *const c_void) -> i32;
    fn CGColorSpaceGetColorTableCount(space: *const c_void) -> usize;
    fn CGColorSpaceGetColorTable(space: *const c_void, table: *mut u8);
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

fn is_complete_png_container(data: &[u8]) -> bool {
    const IEND_CRC: [u8; 4] = [0xae, 0x42, 0x60, 0x82];
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return false;
    }
    let mut offset = 8usize;
    let mut chunk_index = 0usize;
    let mut seen_idat = false;
    while let Some(header) = data.get(offset..).and_then(|rest| rest.get(..8)) {
        let Ok(header): Result<&[u8; 8], _> = header.try_into() else {
            return false;
        };
        let [l0, l1, l2, l3, t0, t1, t2, t3] = *header;
        let Ok(chunk_len) = usize::try_from(u32::from_be_bytes([l0, l1, l2, l3])) else {
            return false;
        };
        let Some(payload_start) = offset.checked_add(8) else {
            return false;
        };
        let Some(payload_end) = payload_start.checked_add(chunk_len) else {
            return false;
        };
        let Some(crc_end) = payload_end.checked_add(4) else {
            return false;
        };
        let Some(crc_bytes) = data.get(payload_end..crc_end) else {
            return false;
        };
        let chunk_type = [t0, t1, t2, t3];
        if chunk_index == 0 && (chunk_type != *b"IHDR" || chunk_len != 13) {
            return false;
        }
        if chunk_type == *b"IDAT" && chunk_len > 0 {
            seen_idat = true;
        }
        if chunk_type == *b"IEND" {
            return seen_idat && chunk_len == 0 && crc_bytes == IEND_CRC;
        }
        offset = crc_end;
        chunk_index = chunk_index.saturating_add(1);
    }
    false
}

#[cfg(feature = "software-decoders")]
struct PngScanlineValidator {
    passes: [(usize, u32); 7],
    pass_count: usize,
    pass_idx: usize,
    row_offset: usize,
    expected_total_bytes: usize,
}

#[cfg(feature = "software-decoders")]
impl PngScanlineValidator {
    fn from_dimensions(width: u32, height: u32, info: &png::Info<'_>) -> Option<Self> {
        let mut passes = [(0usize, 0u32); 7];
        let mut pass_count = 0usize;
        let mut expected_total_bytes = 0usize;
        if !info.interlaced {
            let row_len = info.raw_row_length_from_width(width);
            if row_len == 0 {
                return None;
            }
            let h = usize::try_from(height).ok()?;
            expected_total_bytes = row_len.checked_mul(h)?;
            passes[0] = (row_len, height);
            pass_count = 1;
        } else {
            const ADAM7: [(u32, u32, u32, u32); 7] = [
                (0, 0, 8, 8),
                (4, 0, 8, 8),
                (0, 4, 4, 8),
                (2, 0, 4, 4),
                (0, 2, 2, 4),
                (1, 0, 2, 2),
                (0, 1, 1, 2),
            ];
            for (x_off, y_off, x_step, y_step) in ADAM7 {
                let w = if width > x_off {
                    width
                        .checked_sub(x_off)?
                        .checked_sub(1)?
                        .checked_div(x_step)?
                        .checked_add(1)?
                } else {
                    0
                };
                let h = if height > y_off {
                    height
                        .checked_sub(y_off)?
                        .checked_sub(1)?
                        .checked_div(y_step)?
                        .checked_add(1)?
                } else {
                    0
                };
                if w > 0 && h > 0 {
                    let row_len = info.raw_row_length_from_width(w);
                    if row_len == 0 {
                        return None;
                    }
                    let pass_bytes = row_len.checked_mul(usize::try_from(h).ok()?)?;
                    expected_total_bytes = expected_total_bytes.checked_add(pass_bytes)?;
                    let slot = passes.get_mut(pass_count)?;
                    *slot = (row_len, h);
                    pass_count = pass_count.checked_add(1)?;
                }
            }
        }
        Some(Self {
            passes,
            pass_count,
            pass_idx: 0,
            row_offset: 0,
            expected_total_bytes,
        })
    }

    fn feed(&mut self, bytes: &[u8]) -> bool {
        let mut off = 0usize;
        while off < bytes.len() && self.pass_idx < self.pass_count {
            let Some((row_len, remaining_lines)) = self.passes.get_mut(self.pass_idx) else {
                return false;
            };
            if *remaining_lines == 0 {
                self.pass_idx = self.pass_idx.saturating_add(1);
                self.row_offset = 0;
                continue;
            }
            let cur_row_len = *row_len;
            if self.row_offset == 0 {
                let Some(&filter_byte) = bytes.get(off) else {
                    return false;
                };
                if filter_byte > 4 {
                    return false;
                }
                off = off.saturating_add(1);
                self.row_offset = 1;
                if self.row_offset == cur_row_len {
                    *remaining_lines = remaining_lines.saturating_sub(1);
                    self.row_offset = 0;
                }
            } else {
                let need = cur_row_len.saturating_sub(self.row_offset);
                let avail = bytes.len().saturating_sub(off);
                let step = need.min(avail);
                off = off.saturating_add(step);
                self.row_offset = self.row_offset.saturating_add(step);
                if self.row_offset == cur_row_len {
                    *remaining_lines = remaining_lines.saturating_sub(1);
                    self.row_offset = 0;
                }
            }
        }
        true
    }

    fn is_complete(&self) -> bool {
        self.passes
            .get(..self.pass_count)
            .is_some_and(|active| active.iter().all(|&(_, rem)| rem == 0))
    }
}

/// Single-pass strict PNG admission validator using a fixed 96 KiB sliding
/// window (zero full-frame pixel allocation): verifies header dimensions and
/// policy, metadata limits matching `png::Decoder::new_with_limits`,
/// palette/transparency consistency, every critical and ancillary chunk CRC
/// through `IEND`, complete `IDAT` and APNG `fdAT` zlib streams + Adler-32
/// checksums across arbitrary chunk boundaries, scanline filter types, and
/// exact frame byte counts (including Adam7 interlaced PNGs and APNG frames).
#[cfg(feature = "software-decoders")]
fn validate_portable_png(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
    policy: ImageAdmissionPolicy,
) -> Option<DecodedImageDimensions> {
    const WINDOW_BYTES: usize = 32 * 1024;
    const COMPACT_THRESHOLD: usize = 64 * 1024;
    const SCRATCH_BYTES: usize = 96 * 1024;
    // Matches `png::decoder::stream::CHUNK_BUFFER_SIZE` so `raw_bytes` growth
    // charges the exact same metadata budget as `png_decoder_with_limit`.
    const PNG_CHUNK_BUFFER_INITIAL_CAP: usize = 128;
    if !is_complete_png_container(data) {
        return None;
    }
    let mut options = png::DecodeOptions::default();
    options.set_ignore_adler32(false);
    options.set_ignore_crc(false);
    options.set_skip_ancillary_crc_failures(false);
    let mut decoder = png::StreamingDecoder::new_with_options(options);
    decoder.set_ignore_text_chunk(true);
    // Skip ICC profile inflation during structural validation (the `StreamingDecoder`
    // uses `Limits { bytes: usize::MAX }` internally); chunk CRC and raw chunk
    // buffer budget under `feature = "icc"` are still verified below.
    decoder.set_ignore_iccp_chunk(true);
    let mut scratch = zeroed_buffer(SCRATCH_BYTES)?;
    let mut region = png::UnfilterRegion::default();
    let mut remaining = data;
    let mut expected: Option<DecodedImageDimensions> = None;
    let mut current_scanlines: Option<PngScanlineValidator> = None;
    let mut remaining_limit = max_decoded_bytes.unwrap_or(usize::MAX);
    let mut raw_bytes_cap = PNG_CHUNK_BUFFER_INITIAL_CAP;
    let max_all_frames_decompressed = max_decoded_bytes
        .unwrap_or(MAX_DECODED_IMAGE_BYTES)
        .saturating_mul(8);
    let mut total_all_frames_decompressed = 0usize;
    let mut frame_decompressed = 0usize;
    let mut zero_progress_steps = 0usize;
    let mut saw_idat_chunk = false;
    let mut saw_idat_flushed = false;
    let mut fctl_before_idat = false;
    let mut flushed_frames = 0usize;
    let mut saw_iend = false;

    while !remaining.is_empty() {
        // Compact only when approaching `SCRATCH_BYTES`, keeping a 32 KiB LZ77
        // lookback window and at least 32 KiB of free headroom so `png`'s
        // `ZlibStream::finish()` never hits its full-buffer early return.
        if region.filled >= COMPACT_THRESHOLD {
            let start = region.filled.saturating_sub(WINDOW_BYTES);
            scratch.copy_within(start..region.filled, 0);
            region.available = 0;
            region.filled = WINDOW_BYTES;
        }
        let prev_filled = region.filled;
        let step = {
            let mut buf = region.as_buf(&mut scratch);
            decoder.update(remaining, Some(&mut buf))
        };
        let (consumed, decoded) = step.ok()?;
        let produced = region.filled.saturating_sub(prev_filled);
        if produced > 0 {
            frame_decompressed = frame_decompressed.saturating_add(produced);
            total_all_frames_decompressed = total_all_frames_decompressed.saturating_add(produced);
            let validator = current_scanlines.as_mut()?;
            if frame_decompressed > validator.expected_total_bytes
                || total_all_frames_decompressed > max_all_frames_decompressed
            {
                return None;
            }
            let new_bytes = scratch.get(prev_filled..region.filled)?;
            if !validator.feed(new_bytes) {
                return None;
            }
        }
        match decoded {
            png::Decoded::ChunkBegin(chunk_len, png::chunk::IDAT) if !saw_idat_chunk => {
                let _ = chunk_len;
                saw_idat_chunk = true;
                let info = decoder.info()?;
                if info.color_type == png::ColorType::Indexed {
                    let palette = info.palette.as_ref()?;
                    if palette.is_empty() || palette.len().checked_rem(3)? != 0 {
                        return None;
                    }
                    if let Some(trns) = info.trns.as_ref()
                        && trns.len() > palette.len().checked_div(3)?
                    {
                        return None;
                    }
                }
                let output_channels: usize = match (info.color_type, info.trns.is_some()) {
                    (png::ColorType::Grayscale, false) => 1,
                    (png::ColorType::Grayscale, true) | (png::ColorType::GrayscaleAlpha, _) => 2,
                    (png::ColorType::Rgb | png::ColorType::Indexed, false) => 3,
                    (png::ColorType::Rgb | png::ColorType::Indexed, true)
                    | (png::ColorType::Rgba, _) => 4,
                };
                let output_line_bytes = usize::try_from(info.width)
                    .ok()?
                    .checked_mul(output_channels)?;
                let output_buffer_bytes =
                    output_line_bytes.checked_mul(usize::try_from(info.height).ok()?)?;
                if max_decoded_bytes.is_some_and(|limit| output_buffer_bytes > limit) {
                    return None;
                }
                remaining_limit = remaining_limit.checked_sub(output_line_bytes)?;
            }
            png::Decoded::ChunkBegin(chunk_len, chunk_type) => {
                let processed_metadata = matches!(
                    chunk_type,
                    png::chunk::IHDR
                        | png::chunk::PLTE
                        | png::chunk::IEND
                        | png::chunk::sBIT
                        | png::chunk::tRNS
                        | png::chunk::pHYs
                        | png::chunk::gAMA
                        | png::chunk::acTL
                        | png::chunk::fcTL
                        | png::chunk::cHRM
                        | png::chunk::sRGB
                        | png::chunk::cICP
                        | png::chunk::mDCV
                        | png::chunk::cLLI
                        | png::chunk::bKGD
                        | png::chunk::eXIf
                ) || (cfg!(feature = "icc")
                    && chunk_type == png::chunk::iCCP);
                if processed_metadata {
                    let needed = usize::try_from(chunk_len).ok()?;
                    while raw_bytes_cap < needed {
                        if remaining_limit == 0 {
                            return None;
                        }
                        let reserve = raw_bytes_cap.min(remaining_limit);
                        remaining_limit = remaining_limit.checked_sub(reserve)?;
                        raw_bytes_cap = raw_bytes_cap.checked_add(reserve)?;
                    }
                }
            }
            png::Decoded::ChunkComplete(png::chunk::IHDR) => {
                let info = decoder.info()?;
                let dims = DecodedImageDimensions {
                    width: info.width,
                    height: info.height,
                };
                decoded_rgba_len_with_limit(dims.width, dims.height, max_decoded_bytes)?;
                if !policy.admits_dimensions(dims) {
                    return None;
                }
                let validator =
                    PngScanlineValidator::from_dimensions(dims.width, dims.height, info)?;
                expected = Some(dims);
                current_scanlines = Some(validator);
                frame_decompressed = 0;
            }
            png::Decoded::ChunkComplete(png::chunk::fcTL) => {
                let info = decoder.info()?;
                let fc = info.frame_control?;
                if !saw_idat_chunk {
                    fctl_before_idat = true;
                } else if current_scanlines.is_some() {
                    // Consecutive `fcTL` after `IDAT` with no intervening `fdAT`.
                    return None;
                }
                current_scanlines = Some(PngScanlineValidator::from_dimensions(
                    fc.width, fc.height, info,
                )?);
                region = png::UnfilterRegion::default();
                frame_decompressed = 0;
            }
            png::Decoded::ImageData => {}
            png::Decoded::ImageDataFlushed => {
                let validator = current_scanlines.take()?;
                if frame_decompressed != validator.expected_total_bytes || !validator.is_complete()
                {
                    return None;
                }
                flushed_frames = flushed_frames.checked_add(1)?;
                saw_idat_flushed = true;
                region = png::UnfilterRegion::default();
                frame_decompressed = 0;
            }
            png::Decoded::BadAncillaryChunk(_) => return None,
            png::Decoded::ChunkComplete(png::chunk::IEND) => {
                if current_scanlines.is_some() {
                    return None;
                }
                if let Some(actl) = decoder.info().and_then(|info| info.animation_control) {
                    let expected_frames = if fctl_before_idat {
                        usize::try_from(actl.num_frames).ok()?
                    } else {
                        usize::try_from(actl.num_frames).ok()?.checked_add(1)?
                    };
                    if flushed_frames != expected_frames {
                        return None;
                    }
                }
                saw_iend = true;
                break;
            }
            _ => {}
        }
        if consumed == 0 && produced == 0 {
            zero_progress_steps = zero_progress_steps.saturating_add(1);
            // Zero-length `IDAT` chunks and `ImageDataFlushed` transitions can
            // validly advance internal decoder state with zero bytes consumed,
            // followed immediately by a byte-consuming CRC or chunk header step.
            if zero_progress_steps > 2 {
                return None;
            }
        } else {
            zero_progress_steps = 0;
        }
        remaining = remaining.get(consumed..)?;
    }
    (saw_idat_chunk && saw_idat_flushed && saw_iend).then_some(expected?)
}

fn is_complete_jpeg_container(data: &[u8]) -> bool {
    if !data.starts_with(&[0xff, 0xd8]) {
        return false;
    }
    let mut offset = 2usize;
    let mut seen_sof = false;
    let mut seen_sos = false;
    let mut pending_marker: Option<u8> = None;
    loop {
        let marker = if let Some(marker) = pending_marker.take() {
            marker
        } else {
            // Match vendored `jpeg-decoder` and Apple ImageIO by skipping
            // non-marker padding bytes between segments until the next `0xFF`.
            while let Some(&byte) = data.get(offset) {
                if byte == 0xff {
                    break;
                }
                let Some(next) = offset.checked_add(1) else {
                    return false;
                };
                offset = next;
            }
            if data.get(offset) != Some(&0xff) {
                return false;
            }
            while data.get(offset) == Some(&0xff) {
                let Some(next) = offset.checked_add(1) else {
                    return false;
                };
                offset = next;
            }
            let Some(&marker) = data.get(offset) else {
                return false;
            };
            let Some(next) = offset.checked_add(1) else {
                return false;
            };
            offset = next;
            marker
        };
        match marker {
            0xd9 => return seen_sof && seen_sos,
            // Match vendored `jpeg-decoder::Decoder::read_marker`, which skips
            // `0xFF 0x00` inter-segment padding and continues scanning for the
            // next marker.
            0x00 => continue,
            0xd8 => return false,
            0x01 | 0xd0..=0xd7 => {}
            _ => {
                let Some(len_bytes) = data.get(offset..).and_then(|rest| rest.get(..2)) else {
                    return false;
                };
                let Ok(len_bytes): Result<&[u8; 2], _> = len_bytes.try_into() else {
                    return false;
                };
                let seg_len = usize::from(u16::from_be_bytes(*len_bytes));
                if seg_len < 2 {
                    return false;
                }
                let Some(next_offset) = offset.checked_add(seg_len) else {
                    return false;
                };
                if next_offset > data.len() {
                    return false;
                }
                offset = next_offset;
                if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                    seen_sof = true;
                }
                if marker == 0xda {
                    seen_sos = true;
                    let mut saw_entropy_byte = false;
                    // Scan entropy-coded bytes until the next non-stuffed, non-RST marker.
                    loop {
                        let Some(&byte) = data.get(offset) else {
                            return false;
                        };
                        let Some(next) = offset.checked_add(1) else {
                            return false;
                        };
                        offset = next;
                        if byte != 0xff {
                            saw_entropy_byte = true;
                            continue;
                        }
                        while data.get(offset) == Some(&0xff) {
                            let Some(next) = offset.checked_add(1) else {
                                return false;
                            };
                            offset = next;
                        }
                        let Some(&next_byte) = data.get(offset) else {
                            return false;
                        };
                        let Some(next) = offset.checked_add(1) else {
                            return false;
                        };
                        offset = next;
                        if next_byte == 0x00 {
                            saw_entropy_byte = true;
                            continue;
                        }
                        if matches!(next_byte, 0xd0..=0xd7) {
                            continue;
                        }
                        if !saw_entropy_byte {
                            return false;
                        }
                        pending_marker = Some(next_byte);
                        break;
                    }
                }
            }
        }
    }
}

fn parse_vp8_keyframe_dimensions(payload: &[u8]) -> Option<(u32, u32)> {
    let header: &[u8; 10] = payload.get(..10)?.try_into().ok()?;
    let [ft0, _, _, sc0, sc1, sc2, w0, w1, h0, h1] = *header;
    if (ft0 & 1) != 0 || [sc0, sc1, sc2] != [0x9d, 0x01, 0x2a] {
        return None;
    }
    let width = u32::from(u16::from_le_bytes([w0, w1]) & 0x3fff);
    let height = u32::from(u16::from_le_bytes([h0, h1]) & 0x3fff);
    (width > 0 && height > 0).then_some((width, height))
}

fn parse_vp8l_header_dimensions(payload: &[u8]) -> Option<(u32, u32)> {
    let header: &[u8; 5] = payload.get(..5)?.try_into().ok()?;
    let [sig, b0, b1, b2, b3] = *header;
    if sig != 0x2f {
        return None;
    }
    let bits = u32::from_le_bytes([b0, b1, b2, b3]);
    let width = (bits & 0x3fff).checked_add(1)?;
    let height = ((bits >> 14) & 0x3fff).checked_add(1)?;
    Some((width, height))
}

fn webp_riff_slice(data: &[u8]) -> Option<&[u8]> {
    let riff_header: &[u8; 12] = data.get(..12)?.try_into().ok()?;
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
    ] = *riff_header
    else {
        return None;
    };
    let riff_size = usize::try_from(u32::from_le_bytes([s0, s1, s2, s3])).ok()?;
    if riff_size < 4 {
        return None;
    }
    let riff_end = riff_size.checked_add(8)?;
    data.get(..riff_end)
}

/// Verify that inner `VP8 ` / `VP8L` frame headers inside a `VP8X` container
/// match their declared canvas or `ANMF` frame dimensions before calling
/// `image_webp::WebPDecoder::read_image` (whose `Vp8Decoder` allocates YUV
/// planes from the inner frame header before checking canvas bounds).
fn verify_webp_inner_frame_dimensions(
    data: &[u8],
    canvas_width: u32,
    canvas_height: u32,
) -> Option<()> {
    let data = webp_riff_slice(data)?;
    let riff_end = data.len();
    let first_chunk: &[u8; 8] = data.get(12..20)?.try_into().ok()?;
    let [c0, c1, c2, c3, n0, n1, n2, n3] = *first_chunk;
    let first_size = usize::try_from(u32::from_le_bytes([n0, n1, n2, n3])).ok()?;
    let first_end = 20usize.checked_add(first_size)?;
    if first_end > riff_end {
        return None;
    }
    if &[c0, c1, c2, c3] != b"VP8X" {
        return Some(());
    }
    if first_size < 10 {
        return None;
    }
    let is_animated = (*data.get(20)? & 0x02) != 0;
    let mut offset = if first_end == riff_end {
        riff_end
    } else {
        let next = first_end.checked_add(first_size & 1)?;
        if next > riff_end {
            return None;
        }
        next
    };
    let mut expect_vp8_after_alph = false;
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
        // For static `VP8X`, RFC 9649 §2.7 permits metadata chunks (`EXIF`,
        // `XMP `, `ICCP`, unknown chunks) between `ALPH` and `VP8 `, and
        // `image-webp` only decodes chunks whose FourCC is `VP8 ` or `VP8L`.
        match &[sc0, sc1, sc2, sc3] {
            b"ALPH" if !is_animated => {
                if expect_vp8_after_alph {
                    return None;
                }
                expect_vp8_after_alph = true;
            }
            b"VP8 " if !is_animated => {
                if parse_vp8_keyframe_dimensions(sub_payload)? != (canvas_width, canvas_height) {
                    return None;
                }
                expect_vp8_after_alph = false;
            }
            b"VP8L" if !is_animated => {
                if expect_vp8_after_alph {
                    return None;
                }
                if parse_vp8l_header_dimensions(sub_payload)? != (canvas_width, canvas_height) {
                    return None;
                }
            }
            b"ANMF" if is_animated => {
                let anmf_header: &[u8; 16] = sub_payload.get(..16)?.try_into().ok()?;
                let [x0, x1, x2, y0, y1, y2, w0, w1, w2, h0, h1, h2, _, _, _, _] = *anmf_header;
                let frame_x = u32::from_le_bytes([x0, x1, x2, 0]).checked_mul(2)?;
                let frame_y = u32::from_le_bytes([y0, y1, y2, 0]).checked_mul(2)?;
                let frame_w = u32::from_le_bytes([w0, w1, w2, 0]).checked_add(1)?;
                let frame_h = u32::from_le_bytes([h0, h1, h2, 0]).checked_add(1)?;
                if frame_x.checked_add(frame_w)? > canvas_width
                    || frame_y.checked_add(frame_h)? > canvas_height
                {
                    return None;
                }
                let frame_chunks = sub_payload.get(16..)?;
                let mut f_off = 0usize;
                let mut frame_expect_vp8 = false;
                let mut frame_seen_image = false;
                while f_off < frame_chunks.len() {
                    let fh: &[u8; 8] = frame_chunks.get(f_off..)?.get(..8)?.try_into().ok()?;
                    let [fc0, fc1, fc2, fc3, fn0, fn1, fn2, fn3] = *fh;
                    let f_size = usize::try_from(u32::from_le_bytes([fn0, fn1, fn2, fn3])).ok()?;
                    let f_start = f_off.checked_add(8)?;
                    let f_end = f_start.checked_add(f_size)?;
                    let f_payload = frame_chunks.get(f_start..f_end)?;
                    if frame_expect_vp8 {
                        // Inside `ANMF`, `image-webp` 0.2.4 unconditionally passes
                        // the chunk immediately after `ALPH` to `Vp8Decoder`.
                        if &[fc0, fc1, fc2, fc3] != b"VP8 " {
                            return None;
                        }
                        if parse_vp8_keyframe_dimensions(f_payload)? != (frame_w, frame_h) {
                            return None;
                        }
                        frame_expect_vp8 = false;
                        frame_seen_image = true;
                    } else {
                        match &[fc0, fc1, fc2, fc3] {
                            b"ALPH" => {
                                frame_expect_vp8 = true;
                            }
                            b"VP8 " => {
                                if parse_vp8_keyframe_dimensions(f_payload)? != (frame_w, frame_h) {
                                    return None;
                                }
                                frame_seen_image = true;
                            }
                            b"VP8L" => {
                                if parse_vp8l_header_dimensions(f_payload)? != (frame_w, frame_h) {
                                    return None;
                                }
                                frame_seen_image = true;
                            }
                            _ => {}
                        }
                    }
                    f_off = if f_end == frame_chunks.len() {
                        frame_chunks.len()
                    } else {
                        let next = f_end.checked_add(f_size & 1)?;
                        if next > frame_chunks.len() {
                            return None;
                        }
                        next
                    };
                }
                if frame_expect_vp8 || !frame_seen_image {
                    return None;
                }
            }
            _ => {}
        }
        offset = if sub_end == riff_end {
            riff_end
        } else {
            let next = sub_end.checked_add(sub_size & 1)?;
            if next > riff_end {
                return None;
            }
            next
        };
    }
    if expect_vp8_after_alph {
        return None;
    }
    Some(())
}

fn is_complete_vp8_payload(payload: &[u8]) -> bool {
    let Some(vp8_head) = payload.get(..10) else {
        return false;
    };
    let Ok(vp8_head): Result<&[u8; 10], _> = vp8_head.try_into() else {
        return false;
    };
    let [ft0, ft1, ft2, sc0, sc1, sc2, _, _, _, _] = *vp8_head;
    if (ft0 & 1) != 0 || [sc0, sc1, sc2] != [0x9d, 0x01, 0x2a] {
        return false;
    }
    let Ok(first_part_size) = usize::try_from(u32::from_le_bytes([ft0, ft1, ft2, 0]) >> 5) else {
        return false;
    };
    if first_part_size == 0 {
        return false;
    }
    let Some(min_payload) = 10usize.checked_add(first_part_size) else {
        return false;
    };
    payload.len() >= min_payload
}

fn is_complete_vp8l_payload(payload: &[u8]) -> bool {
    payload.len() > 5 && payload.first() == Some(&0x2f)
}

fn is_complete_anmf_payload(payload: &[u8]) -> bool {
    let Some(frame_chunks) = payload.get(16..) else {
        return false;
    };
    let mut f_off = 0usize;
    let mut seen_frame_image = false;
    while f_off < frame_chunks.len() {
        let Some(fh) = frame_chunks.get(f_off..).and_then(|rest| rest.get(..8)) else {
            return false;
        };
        let Ok(fh): Result<&[u8; 8], _> = fh.try_into() else {
            return false;
        };
        let [fc0, fc1, fc2, fc3, fn0, fn1, fn2, fn3] = *fh;
        let Ok(f_size) = usize::try_from(u32::from_le_bytes([fn0, fn1, fn2, fn3])) else {
            return false;
        };
        let Some(f_start) = f_off.checked_add(8) else {
            return false;
        };
        let Some(f_end) = f_start.checked_add(f_size) else {
            return false;
        };
        let Some(f_payload) = frame_chunks.get(f_start..f_end) else {
            return false;
        };
        match [fc0, fc1, fc2, fc3] {
            [b'V', b'P', b'8', b' '] => {
                if !is_complete_vp8_payload(f_payload) {
                    return false;
                }
                seen_frame_image = true;
            }
            [b'V', b'P', b'8', b'L'] => {
                if !is_complete_vp8l_payload(f_payload) {
                    return false;
                }
                seen_frame_image = true;
            }
            _ => {}
        }
        f_off = if f_end == frame_chunks.len() {
            frame_chunks.len()
        } else {
            let Some(next) = f_end.checked_add(f_size & 1) else {
                return false;
            };
            if next > frame_chunks.len() {
                return false;
            }
            next
        };
    }
    seen_frame_image
}

fn is_complete_webp_container(data: &[u8]) -> bool {
    let Some(header) = data.get(..12) else {
        return false;
    };
    let Ok(header): Result<&[u8; 12], _> = header.try_into() else {
        return false;
    };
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
        return false;
    };
    let Ok(riff_size) = usize::try_from(u32::from_le_bytes([s0, s1, s2, s3])) else {
        return false;
    };
    if riff_size < 4 {
        return false;
    }
    let Some(riff_end) = riff_size.checked_add(8) else {
        return false;
    };
    if riff_end > data.len() {
        return false;
    }
    let mut offset = 12usize;
    let mut seen_image_chunk = false;
    let mut vp8x_animated: Option<bool> = None;
    while offset < riff_end {
        let Some(chunk_header) = data.get(offset..).and_then(|rest| rest.get(..8)) else {
            return false;
        };
        let Ok(chunk_header): Result<&[u8; 8], _> = chunk_header.try_into() else {
            return false;
        };
        let [c0, c1, c2, c3, n0, n1, n2, n3] = *chunk_header;
        let Ok(chunk_size) = usize::try_from(u32::from_le_bytes([n0, n1, n2, n3])) else {
            return false;
        };
        let Some(payload_start) = offset.checked_add(8) else {
            return false;
        };
        let Some(chunk_end) = payload_start.checked_add(chunk_size) else {
            return false;
        };
        if chunk_end > riff_end {
            return false;
        }
        let Some(payload) = data.get(payload_start..chunk_end) else {
            return false;
        };
        match [c0, c1, c2, c3] {
            [b'V', b'P', b'8', b'X'] if offset == 12 => {
                let Some(&flags) = payload.first() else {
                    return false;
                };
                if payload.len() < 10 {
                    return false;
                }
                vp8x_animated = Some((flags & 0x02) != 0);
            }
            [b'V', b'P', b'8', b' '] => {
                if !is_complete_vp8_payload(payload) {
                    return false;
                }
                if vp8x_animated != Some(true) {
                    seen_image_chunk = true;
                }
            }
            [b'V', b'P', b'8', b'L'] => {
                if !is_complete_vp8l_payload(payload) {
                    return false;
                }
                if vp8x_animated != Some(true) {
                    seen_image_chunk = true;
                }
            }
            [b'A', b'N', b'M', b'F'] => {
                if !is_complete_anmf_payload(payload) {
                    return false;
                }
                if vp8x_animated == Some(true) {
                    seen_image_chunk = true;
                }
            }
            _ => {}
        }
        let pad = chunk_size & 1;
        let Some(next_offset) = chunk_end.checked_add(pad) else {
            return false;
        };
        if next_offset > riff_end {
            return false;
        }
        offset = next_offset;
    }
    seen_image_chunk && offset == riff_end
}

fn is_complete_image_container(data: &[u8]) -> bool {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        is_complete_png_container(data)
    } else if data.starts_with(&[0xff, 0xd8]) {
        is_complete_jpeg_container(data)
    } else if is_webp_container(data) {
        is_complete_webp_container(data)
    } else {
        false
    }
}

#[cfg(all(target_vendor = "apple", feature = "software-decoders"))]
fn apple_imageio_admits_dimensions(data: &[u8], expected: DecodedImageDimensions) -> bool {
    const IMAGE_STATUS_COMPLETE: i32 = 0;
    const ALPHA_PREMULTIPLIED_LAST: u32 = 1;
    const BYTE_ORDER_32_BIG: u32 = 4 << 12;
    const BLEND_MODE_COPY: i32 = 17;
    const UNDRAWN_PREMUL_SENTINEL: [u8; 4] = [0xff, 0xff, 0xff, 0x00];

    let Ok(data_length) = isize::try_from(data.len()) else {
        return false;
    };
    let encoded = unsafe { CFDataCreate(std::ptr::null(), data.as_ptr(), data_length) };
    if encoded.is_null() {
        return false;
    }
    let source = unsafe { CGImageSourceCreateWithData(encoded, std::ptr::null()) };
    unsafe { CFRelease(encoded) };
    if source.is_null() {
        return false;
    }
    let source_status = unsafe { CGImageSourceGetStatus(source) };
    let index_status = unsafe { CGImageSourceGetStatusAtIndex(source, 0) };
    if source_status != IMAGE_STATUS_COMPLETE || index_status != IMAGE_STATUS_COMPLETE {
        unsafe { CFRelease(source) };
        return false;
    }
    let image = unsafe { CGImageSourceCreateImageAtIndex(source, 0, std::ptr::null()) };
    unsafe { CFRelease(source) };
    if image.is_null() {
        return false;
    }
    let image_width = unsafe { CGImageGetWidth(image) };
    let image_height = unsafe { CGImageGetHeight(image) };
    if u32::try_from(image_width).ok() != Some(expected.width)
        || u32::try_from(image_height).ok() != Some(expected.height)
    {
        unsafe { CFRelease(image) };
        return false;
    }
    // Verify Apple ImageIO pixel materialization (matching runtime
    // `decode_apple_image_rgba`) using a 1x1 (4-byte stack) premultiplied RGBA
    // probe buffer so lazy decode failures (such as a JPEG with EOI right after
    // SOS) are rejected consistently with zero full-frame memory overhead.
    let color_space = unsafe { CGColorSpaceCreateDeviceRGB() };
    if color_space.is_null() {
        unsafe { CFRelease(image) };
        return false;
    }
    let mut probe = UNDRAWN_PREMUL_SENTINEL;
    let context = unsafe {
        CGBitmapContextCreate(
            probe.as_mut_ptr().cast(),
            1,
            1,
            8,
            4,
            color_space,
            BYTE_ORDER_32_BIG | ALPHA_PREMULTIPLIED_LAST,
        )
    };
    unsafe { CGColorSpaceRelease(color_space) };
    if context.is_null() {
        unsafe { CFRelease(image) };
        return false;
    }
    unsafe {
        CGContextSetBlendMode(context, BLEND_MODE_COPY);
        CGContextDrawImage(
            context,
            CoreGraphicsRect {
                origin: CoreGraphicsPoint { x: 0.0, y: 0.0 },
                size: CoreGraphicsSize {
                    width: 1.0,
                    height: 1.0,
                },
            },
            image,
        );
        CGContextRelease(context);
        CFRelease(image);
    }
    probe != UNDRAWN_PREMUL_SENTINEL
}

#[cfg(target_vendor = "apple")]
fn decode_apple_image_rgba(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
    require_complete: bool,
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
    if require_complete {
        let source_status = unsafe { CGImageSourceGetStatus(source) };
        let index_status = unsafe { CGImageSourceGetStatusAtIndex(source, 0) };
        if source_status != IMAGE_STATUS_COMPLETE || index_status != IMAGE_STATUS_COMPLETE {
            unsafe { CFRelease(source) };
            return None;
        }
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
    const UNDRAWN_PREMUL_SENTINEL: [u8; 4] = [0xff, 0xff, 0xff, 0x00];
    let Some(mut pixels) = zeroed_buffer(byte_count) else {
        unsafe {
            CGColorSpaceRelease(color_space);
            CFRelease(image);
        }
        return None;
    };
    if require_complete {
        // Seed impossible premultiplied RGBA sentinel pixels (`R=G=B=255, A=0`)
        // at the first and last pixels. When `CGContextDrawImage` with
        // `BLEND_MODE_COPY` into `ALPHA_PREMULTIPLIED_LAST` succeeds, every
        // pixel is overwritten with valid premultiplied output (opaque sources
        // write `A=255`, transparent pixels write `R=G=B=0` when `A=0`). If
        // Apple ImageIO fails silently during lazy pixel materialization (e.g.
        // corrupt/truncated `IDAT` or JPEG scan inside a complete container),
        // the sentinel stays untouched and we fail closed with zero extra RAM.
        if let Some(first) = pixels.get_mut(..4) {
            first.copy_from_slice(&UNDRAWN_PREMUL_SENTINEL);
        }
        let last_start = pixels.len().saturating_sub(4);
        if let Some(last) = pixels.get_mut(last_start..) {
            last.copy_from_slice(&UNDRAWN_PREMUL_SENTINEL);
        }
    }
    let bitmap_info = BYTE_ORDER_32_BIG
        | if !require_complete && opaque {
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
    if require_complete {
        let last_start = pixels.len().saturating_sub(4);
        if pixels.get(..4) == Some(&UNDRAWN_PREMUL_SENTINEL[..])
            || pixels.get(last_start..) == Some(&UNDRAWN_PREMUL_SENTINEL[..])
        {
            return None;
        }
    }
    Some((width, height, pixels))
}

#[cfg(feature = "software-decoders")]
fn decode_portable_jpeg_rgba(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
    policy: Option<ImageAdmissionPolicy>,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    decoder.set_max_decoding_buffer_size(max_decoded_bytes.unwrap_or(usize::MAX));
    decoder.read_info().ok()?;
    let header = decoder.info()?;
    let expected = DecodedImageDimensions {
        width: u32::from(header.width),
        height: u32::from(header.height),
    };
    decoded_rgba_len_with_limit(expected.width, expected.height, max_decoded_bytes)?;
    if let Some(policy) = policy
        && !policy.admits_dimensions(expected)
    {
        return None;
    }
    if !is_complete_jpeg_container(data) {
        return None;
    }
    let decoded = decoder.decode().ok()?;
    let info = decoder.info()?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    if (width, height) != (expected.width, expected.height) {
        return None;
    }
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
        convert_icc_rgba_to_srgb(&mut pixels, width, &profile);
    }
    premultiply_rgba(&mut pixels);
    Some((width, height, pixels))
}

#[cfg(feature = "software-decoders")]
fn decode_portable_webp_rgba(
    data: &[u8],
    max_decoded_bytes: Option<usize>,
    policy: Option<ImageAdmissionPolicy>,
) -> Option<(u32, u32, Vec<u8>)> {
    let bounded = webp_riff_slice(data)?;
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bounded)).ok()?;
    decoder.set_memory_limit(max_decoded_bytes.unwrap_or(usize::MAX));
    let (width, height) = decoder.dimensions();
    let expected = DecodedImageDimensions { width, height };
    decoded_rgba_len_with_limit(width, height, max_decoded_bytes)?;
    if let Some(policy) = policy
        && !policy.admits_dimensions(expected)
    {
        return None;
    }
    if !is_complete_webp_container(bounded) {
        return None;
    }
    verify_webp_inner_frame_dimensions(bounded, width, height)?;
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

#[cfg(feature = "icc")]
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

#[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
#[inline]
fn scale_u8_div_255(channel: u8, factor: u8) -> u8 {
    let numerator = u16::from(channel)
        .saturating_mul(u16::from(factor))
        .saturating_add(127);
    numerator.checked_div(255).unwrap_or(0) as u8
}

#[cfg(feature = "software-decoders")]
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

#[cfg(feature = "software-decoders")]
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
    decoder.set_ignore_text_chunk(true);
    #[cfg(not(feature = "icc"))]
    decoder.set_ignore_iccp_chunk(true);
    decoder
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320u32 & mask);
        }
    }
    !crc
}

fn parse_png_ihdr_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let header: &[u8; 25] = data.get(8..33)?.try_into().ok()?;
    let chunk_len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
    if chunk_len != 13 || &header[4..8] != b"IHDR" {
        return None;
    }
    let expected_crc = u32::from_be_bytes([header[21], header[22], header[23], header[24]]);
    if crc32_ieee(&header[4..21]) != expected_crc {
        return None;
    }
    let width = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
    let height = u32::from_be_bytes([header[12], header[13], header[14], header[15]]);
    let bit_depth = header[16];
    let color_type = header[17];
    let compression = header[18];
    let filter = header[19];
    let interlace = header[20];
    if width == 0 || height == 0 || compression != 0 || filter != 0 || interlace > 1 {
        return None;
    }
    let valid_depth = match color_type {
        0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(bit_depth, 8 | 16),
        3 => matches!(bit_depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    valid_depth.then_some((width, height))
}

fn parse_jpeg_sof_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if !data.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut pos = 2usize;
    while pos < data.len() {
        // Match vendored `jpeg-decoder` and Apple ImageIO by skipping
        // non-marker padding bytes between segments until the next `0xFF`.
        while let Some(&byte) = data.get(pos) {
            if byte == 0xff {
                break;
            }
            pos = pos.checked_add(1)?;
        }
        if data.get(pos) != Some(&0xff) {
            return None;
        }
        while pos < data.len() && *data.get(pos)? == 0xff {
            pos = pos.checked_add(1)?;
        }
        let marker = *data.get(pos)?;
        pos = pos.checked_add(1)?;
        if marker == 0x00 || marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            continue;
        }
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        let len_bytes: &[u8; 2] = data.get(pos..)?.get(..2)?.try_into().ok()?;
        let seg_len = usize::from(u16::from_be_bytes(*len_bytes));
        if seg_len < 2 {
            return None;
        }
        let seg_end = pos.checked_add(seg_len)?;
        if seg_end > data.len() {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
        );
        if is_sof {
            if seg_len < 8 {
                return None;
            }
            let payload: &[u8; 6] = data.get(pos.checked_add(2)?..)?.get(..6)?.try_into().ok()?;
            let precision = payload[0];
            let height = u32::from(u16::from_be_bytes([payload[1], payload[2]]));
            let width = u32::from(u16::from_be_bytes([payload[3], payload[4]]));
            let components = usize::from(payload[5]);
            let expected_len = components.checked_mul(3)?.checked_add(8)?;
            let valid_precision = match marker {
                0xc0 => precision == 8,
                0xc3 | 0xc7 | 0xcb | 0xcf => (2..=16).contains(&precision),
                _ => matches!(precision, 8 | 12),
            };
            if !valid_precision
                || width == 0
                || height == 0
                || components == 0
                || seg_len != expected_len
            {
                return None;
            }
            return Some((width, height));
        }
        pos = seg_end;
    }
    None
}

fn parse_webp_header_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let bounded = webp_riff_slice(data)?;
    let first_header: &[u8; 8] = bounded.get(12..20)?.try_into().ok()?;
    let [c0, c1, c2, c3, n0, n1, n2, n3] = *first_header;
    let first_size = usize::try_from(u32::from_le_bytes([n0, n1, n2, n3])).ok()?;
    let first_end = 20usize.checked_add(first_size)?;
    if first_end > bounded.len() {
        return None;
    }
    let payload = bounded.get(20..first_end)?;
    match &[c0, c1, c2, c3] {
        b"VP8 " => parse_vp8_keyframe_dimensions(payload),
        b"VP8L" => parse_vp8l_header_dimensions(payload),
        b"VP8X" => {
            if first_size < 10 {
                return None;
            }
            let hdr: &[u8; 10] = payload.get(..10)?.try_into().ok()?;
            let width = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], 0]).checked_add(1)?;
            let height = u32::from_le_bytes([hdr[7], hdr[8], hdr[9], 0]).checked_add(1)?;
            verify_webp_inner_frame_dimensions(bounded, width, height)?;
            Some((width, height))
        }
        _ => None,
    }
}

/// Verify PNG chunk structure and CRC32 integrity on all critical chunks plus
/// `tRNS`. Returns `Ok`-like `Some(None)` for ordinary static PNGs, or
/// `Some(Some(static_bytes))` with `acTL`/`fcTL`/`fdAT` animation chunks
/// stripped when an APNG is supplied so Apple ImageIO decodes the static
/// default image matching portable decoders.
#[cfg(target_vendor = "apple")]
fn validate_png_chunks_and_extract_static(data: &[u8]) -> Option<Option<Vec<u8>>> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut offset = 8usize;
    let mut saw_ihdr = false;
    let mut saw_idat = false;
    let mut saw_iend = false;
    let mut has_apng = false;

    while offset < data.len() {
        let header: &[u8; 8] = data.get(offset..)?.get(..8)?.try_into().ok()?;
        let chunk_len = usize::try_from(u32::from_be_bytes([
            header[0], header[1], header[2], header[3],
        ]))
        .ok()?;
        let chunk_type = [header[4], header[5], header[6], header[7]];
        let type_start = offset.checked_add(4)?;
        let data_start = offset.checked_add(8)?;
        let data_end = data_start.checked_add(chunk_len)?;
        let crc_end = data_end.checked_add(4)?;
        let crc_bytes: &[u8; 4] = data.get(data_end..crc_end)?.try_into().ok()?;
        let expected_crc = u32::from_be_bytes(*crc_bytes);

        let is_critical = (chunk_type[0] & 0x20) == 0;
        if is_critical || &chunk_type == b"tRNS" {
            let crc_slice = data.get(type_start..data_end)?;
            if crc32_ieee(crc_slice) != expected_crc {
                return None;
            }
        }
        match &chunk_type {
            b"IHDR" => {
                if saw_ihdr || offset != 8 || chunk_len != 13 {
                    return None;
                }
                saw_ihdr = true;
            }
            b"IDAT" => {
                if !saw_ihdr {
                    return None;
                }
                saw_idat = true;
            }
            b"acTL" | b"fcTL" | b"fdAT" => {
                has_apng = true;
            }
            b"IEND" => {
                if !saw_ihdr || !saw_idat || chunk_len != 0 {
                    return None;
                }
                saw_iend = true;
                offset = crc_end;
                break;
            }
            _ => {}
        }
        offset = crc_end;
    }

    if !saw_iend {
        return None;
    }
    if !has_apng {
        return Some(None);
    }

    // Strip APNG animation chunks (`acTL`, `fcTL`, `fdAT`) so ImageIO decodes
    // the PNG default image (`IDAT`), matching portable `png::Decoder`.
    let mut static_png = Vec::new();
    static_png.try_reserve_exact(offset).ok()?;
    static_png.extend_from_slice(data.get(..8)?);
    let mut pos = 8usize;
    while pos < offset {
        let header: &[u8; 8] = data.get(pos..)?.get(..8)?.try_into().ok()?;
        let chunk_len = usize::try_from(u32::from_be_bytes([
            header[0], header[1], header[2], header[3],
        ]))
        .ok()?;
        let chunk_type = [header[4], header[5], header[6], header[7]];
        let chunk_end = pos.checked_add(8)?.checked_add(chunk_len)?.checked_add(4)?;
        if !matches!(&chunk_type, b"acTL" | b"fcTL" | b"fdAT") {
            static_png.extend_from_slice(data.get(pos..chunk_end)?);
        }
        pos = chunk_end;
    }
    Some(Some(static_png))
}

#[cfg(target_vendor = "apple")]
const APPLE_ALPHA_NONE: u32 = 0;
#[cfg(target_vendor = "apple")]
const APPLE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
#[cfg(target_vendor = "apple")]
const APPLE_ALPHA_PREMULTIPLIED_FIRST: u32 = 2;
#[cfg(target_vendor = "apple")]
const APPLE_ALPHA_LAST: u32 = 3;
#[cfg(target_vendor = "apple")]
const APPLE_ALPHA_FIRST: u32 = 4;
#[cfg(target_vendor = "apple")]
const APPLE_ALPHA_NONE_SKIP_LAST: u32 = 5;
#[cfg(target_vendor = "apple")]
const APPLE_ALPHA_NONE_SKIP_FIRST: u32 = 6;

#[cfg(target_vendor = "apple")]
#[inline]
fn unpremultiply_u8(channel: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    if alpha == u8::MAX {
        return channel;
    }
    if channel >= alpha {
        return u8::MAX;
    }
    let half = u32::from(alpha >> 1);
    let numerator = u32::from(channel).saturating_mul(255).saturating_add(half);
    let straight = numerator.checked_div(u32::from(alpha)).unwrap_or(0);
    u8::try_from(straight.min(u32::from(u8::MAX))).unwrap_or(u8::MAX)
}

#[cfg(target_vendor = "apple")]
#[inline]
fn unpremultiply_u16_to_u8(channel: u16, alpha: u16) -> u8 {
    if alpha == 0 {
        return 0;
    }
    if alpha == u16::MAX {
        return u8::try_from(channel >> 8).unwrap_or(u8::MAX);
    }
    if channel >= alpha {
        return u8::MAX;
    }
    let half = u64::from(alpha >> 1);
    let numerator = u64::from(channel)
        .saturating_mul(u64::from(u16::MAX))
        .saturating_add(half);
    let straight16 = numerator
        .checked_div(u64::from(alpha))
        .unwrap_or(0)
        .min(u64::from(u16::MAX));
    u8::try_from(straight16 >> 8).unwrap_or(u8::MAX)
}

#[cfg(target_vendor = "apple")]
#[inline]
fn unpack_apple_straight_pixel(
    px: &[u8],
    bpc: usize,
    channels: usize,
    alpha_info: u32,
    is_cmyk: bool,
    little_16: bool,
    little_32: bool,
) -> Option<[u8; 4]> {
    let comp_bytes = match bpc {
        8 => 1usize,
        16 => 2usize,
        _ => return None,
    };
    if px.len() != channels.checked_mul(comp_bytes)? {
        return None;
    }
    let little_32 = bpc == 8 && channels == 4 && little_32;
    let msb_offset = usize::from(bpc == 16 && little_16);
    let c8 = |i: usize| -> Option<u8> {
        let off = i.checked_mul(comp_bytes)?.checked_add(msb_offset)?;
        px.get(off).copied()
    };
    let c16 = |i: usize| -> Option<u16> {
        let off = i.checked_mul(2)?;
        let pair: &[u8; 2] = px.get(off..off.checked_add(2)?)?.try_into().ok()?;
        Some(if little_16 {
            u16::from_le_bytes(*pair)
        } else {
            u16::from_be_bytes(*pair)
        })
    };
    let unpremul_rgba = |ri: usize, gi: usize, bi: usize, ai: usize| -> Option<[u8; 4]> {
        if bpc == 16 {
            let a = c16(ai)?;
            if a == 0 {
                return Some([0, 0, 0, 0]);
            }
            let a8 = u8::try_from(a >> 8).unwrap_or(u8::MAX);
            Some([
                unpremultiply_u16_to_u8(c16(ri)?, a),
                unpremultiply_u16_to_u8(c16(gi)?, a),
                unpremultiply_u16_to_u8(c16(bi)?, a),
                a8,
            ])
        } else {
            let a = c8(ai)?;
            if a == 0 {
                return Some([0, 0, 0, 0]);
            }
            Some([
                unpremultiply_u8(c8(ri)?, a),
                unpremultiply_u8(c8(gi)?, a),
                unpremultiply_u8(c8(bi)?, a),
                a,
            ])
        }
    };
    let unpremul_gray = |gi: usize, ai: usize| -> Option<[u8; 4]> {
        if bpc == 16 {
            let a = c16(ai)?;
            if a == 0 {
                return Some([0, 0, 0, 0]);
            }
            let g = unpremultiply_u16_to_u8(c16(gi)?, a);
            let a8 = u8::try_from(a >> 8).unwrap_or(u8::MAX);
            Some([g, g, g, a8])
        } else {
            let a = c8(ai)?;
            if a == 0 {
                return Some([0, 0, 0, 0]);
            }
            let g = unpremultiply_u8(c8(gi)?, a);
            Some([g, g, g, a])
        }
    };

    if is_cmyk {
        if channels != 4 || alpha_info != APPLE_ALPHA_NONE {
            return None;
        }
        let (cv, mv, yv, kv) = if little_32 {
            (c8(3)?, c8(2)?, c8(1)?, c8(0)?)
        } else {
            (c8(0)?, c8(1)?, c8(2)?, c8(3)?)
        };
        return Some([
            scale_u8_div_255(cv, kv),
            scale_u8_div_255(mv, kv),
            scale_u8_div_255(yv, kv),
            255,
        ]);
    }

    match (channels, alpha_info, little_32) {
        (1, APPLE_ALPHA_NONE, _) => {
            let g = c8(0)?;
            Some([g, g, g, 255])
        }
        (2, APPLE_ALPHA_LAST, _) => {
            let g = c8(0)?;
            Some([g, g, g, c8(1)?])
        }
        (2, APPLE_ALPHA_FIRST, _) => {
            let a = c8(0)?;
            let g = c8(1)?;
            Some([g, g, g, a])
        }
        (2, APPLE_ALPHA_PREMULTIPLIED_LAST, _) => unpremul_gray(0, 1),
        (2, APPLE_ALPHA_PREMULTIPLIED_FIRST, _) => unpremul_gray(1, 0),
        (3, APPLE_ALPHA_NONE, _) => Some([c8(0)?, c8(1)?, c8(2)?, 255]),
        (4, APPLE_ALPHA_LAST, false) => Some([c8(0)?, c8(1)?, c8(2)?, c8(3)?]),
        (4, APPLE_ALPHA_LAST, true) => Some([c8(3)?, c8(2)?, c8(1)?, c8(0)?]),
        (4, APPLE_ALPHA_FIRST, false) => Some([c8(1)?, c8(2)?, c8(3)?, c8(0)?]),
        (4, APPLE_ALPHA_FIRST, true) => Some([c8(2)?, c8(1)?, c8(0)?, c8(3)?]),
        (4, APPLE_ALPHA_PREMULTIPLIED_LAST, false) => unpremul_rgba(0, 1, 2, 3),
        (4, APPLE_ALPHA_PREMULTIPLIED_LAST, true) => unpremul_rgba(3, 2, 1, 0),
        (4, APPLE_ALPHA_PREMULTIPLIED_FIRST, false) => unpremul_rgba(1, 2, 3, 0),
        (4, APPLE_ALPHA_PREMULTIPLIED_FIRST, true) => unpremul_rgba(2, 1, 0, 3),
        (4, APPLE_ALPHA_NONE_SKIP_LAST, false) => Some([c8(0)?, c8(1)?, c8(2)?, 255]),
        (4, APPLE_ALPHA_NONE_SKIP_LAST, true) => Some([c8(3)?, c8(2)?, c8(1)?, 255]),
        (4, APPLE_ALPHA_NONE_SKIP_FIRST, false) => Some([c8(1)?, c8(2)?, c8(3)?, 255]),
        (4, APPLE_ALPHA_NONE_SKIP_FIRST, true) => Some([c8(2)?, c8(1)?, c8(0)?, 255]),
        _ => None,
    }
}

#[cfg(target_vendor = "apple")]
fn decode_apple_straight_image_rgba(
    data: &[u8],
    expected_w: u32,
    expected_h: u32,
    max_decoded_bytes: usize,
) -> Option<(u32, u32, Vec<u8>)> {
    const IMAGE_STATUS_COMPLETE: i32 = 0;
    const BITMAP_FLOAT_COMPONENTS: u32 = 1 << 8;
    const BITMAP_BYTE_ORDER_MASK: u32 = 7 << 12;
    const BITMAP_BYTE_ORDER_16_LITTLE: u32 = 1 << 12;
    const BITMAP_BYTE_ORDER_32_LITTLE: u32 = 2 << 12;
    const COLOR_SPACE_MODEL_CMYK: i32 = 2;
    const COLOR_SPACE_MODEL_INDEXED: i32 = 5;

    let expected_rgba =
        decoded_rgba_len_with_limit(expected_w, expected_h, Some(max_decoded_bytes))?;
    let max_native_bytes = max_decoded_bytes.saturating_add(64 * 1024);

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

    let result = (|| -> Option<(u32, u32, Vec<u8>)> {
        let width = u32::try_from(unsafe { CGImageGetWidth(image) }).ok()?;
        let height = u32::try_from(unsafe { CGImageGetHeight(image) }).ok()?;
        if (width, height) != (expected_w, expected_h) {
            return None;
        }
        let w_usize = usize::try_from(width).ok()?;
        let h_usize = usize::try_from(height).ok()?;
        let bpc = unsafe { CGImageGetBitsPerComponent(image) };
        let bpp = unsafe { CGImageGetBitsPerPixel(image) };
        let bytes_per_row = unsafe { CGImageGetBytesPerRow(image) };
        let alpha_info = unsafe { CGImageGetAlphaInfo(image) };
        let bitmap_info = unsafe { CGImageGetBitmapInfo(image) };
        if (bitmap_info & BITMAP_FLOAT_COMPONENTS) != 0 {
            return None;
        }
        let byte_order = bitmap_info & BITMAP_BYTE_ORDER_MASK;

        let total_rows_bytes = h_usize.checked_mul(bytes_per_row)?;
        if total_rows_bytes > max_native_bytes {
            return None;
        }

        let color_space = unsafe { CGImageGetColorSpace(image) };
        let color_model = if color_space.is_null() {
            -1
        } else {
            unsafe { CGColorSpaceGetModel(color_space) }
        };
        let is_indexed = color_model == COLOR_SPACE_MODEL_INDEXED;
        let is_cmyk = color_model == COLOR_SPACE_MODEL_CMYK;

        if !is_indexed {
            if !matches!(bpc, 8 | 16) || bpp.checked_rem(bpc)? != 0 {
                return None;
            }
        } else if bpc != 8 || bpp != 8 || alpha_info != APPLE_ALPHA_NONE {
            return None;
        }

        let provider = unsafe { CGImageGetDataProvider(image) };
        if provider.is_null() {
            return None;
        }
        let raw_cf = unsafe { CGDataProviderCopyData(provider) };
        if raw_cf.is_null() {
            return None;
        }
        let decode_result = (|| -> Option<Vec<u8>> {
            let raw_len = usize::try_from(unsafe { CFDataGetLength(raw_cf) }).ok()?;
            let raw_ptr = unsafe { CFDataGetBytePtr(raw_cf) };
            if raw_ptr.is_null() && raw_len > 0 {
                return None;
            }
            let raw = if raw_len == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(raw_ptr, raw_len) }
            };
            if total_rows_bytes > raw.len() {
                return None;
            }

            if is_indexed {
                let count = unsafe { CGColorSpaceGetColorTableCount(color_space) };
                if count == 0 {
                    return None;
                }
                let table_len = count.checked_mul(3)?;
                let mut table = zeroed_buffer(table_len)?;
                unsafe { CGColorSpaceGetColorTable(color_space, table.as_mut_ptr()) };
                let mut pixels = zeroed_buffer(expected_rgba)?;
                for y in 0..h_usize {
                    let row_start = y.checked_mul(bytes_per_row)?;
                    let row = raw.get(row_start..row_start.checked_add(w_usize)?)?;
                    let out_start = y.checked_mul(w_usize)?.checked_mul(4)?;
                    let out_row = pixels
                        .get_mut(out_start..out_start.checked_add(w_usize.checked_mul(4)?)?)?;
                    for (idx, dst) in row.iter().zip(out_row.chunks_exact_mut(4)) {
                        let base = usize::from(*idx).checked_mul(3)?;
                        let rgb = table.get(base..base.checked_add(3)?)?;
                        if let [r, g, b] = *rgb {
                            dst.copy_from_slice(&[r, g, b, 255]);
                        }
                    }
                }
                return Some(pixels);
            }

            let comp_bytes = bpc.checked_div(8)?;
            let channels = bpp.checked_div(bpc)?;
            let pixel_bytes = channels.checked_mul(comp_bytes)?;
            let row_pixel_bytes = w_usize.checked_mul(pixel_bytes)?;
            if row_pixel_bytes > bytes_per_row {
                return None;
            }
            let little_16 = bpc == 16 && byte_order == BITMAP_BYTE_ORDER_16_LITTLE;
            let little_32 = bpc == 8 && channels == 4 && byte_order == BITMAP_BYTE_ORDER_32_LITTLE;

            let mut pixels = zeroed_buffer(expected_rgba)?;
            for y in 0..h_usize {
                let row_start = y.checked_mul(bytes_per_row)?;
                let row = raw.get(row_start..row_start.checked_add(row_pixel_bytes)?)?;
                let out_start = y.checked_mul(w_usize)?.checked_mul(4)?;
                let out_row =
                    pixels.get_mut(out_start..out_start.checked_add(w_usize.checked_mul(4)?)?)?;
                for x in 0..w_usize {
                    let px_off = x.checked_mul(pixel_bytes)?;
                    let px = row.get(px_off..px_off.checked_add(pixel_bytes)?)?;
                    let rgba = unpack_apple_straight_pixel(
                        px, bpc, channels, alpha_info, is_cmyk, little_16, little_32,
                    )?;
                    let dst_off = x.checked_mul(4)?;
                    out_row
                        .get_mut(dst_off..dst_off.checked_add(4)?)?
                        .copy_from_slice(&rgba);
                }
            }
            Some(pixels)
        })();
        unsafe { CFRelease(raw_cf) };
        let pixels = decode_result?;
        Some((width, height, pixels))
    })();

    unsafe { CFRelease(image) };
    result
}

fn preflight_png_with_limit(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32)> {
    let (width, height) = parse_png_ihdr_dimensions(data)?;
    decoded_rgba_len_with_limit(width, height, max_decoded_bytes)?;
    Some((width, height))
}

fn preflight_jpeg_with_limit(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32)> {
    let dimensions = parse_jpeg_sof_dimensions(data)?;
    decoded_rgba_len_with_limit(dimensions.0, dimensions.1, max_decoded_bytes)?;
    Some(dimensions)
}

fn preflight_webp_with_limit(data: &[u8], max_decoded_bytes: Option<usize>) -> Option<(u32, u32)> {
    let dimensions = parse_webp_header_dimensions(data)?;
    decoded_rgba_len_with_limit(dimensions.0, dimensions.1, max_decoded_bytes)?;
    Some(dimensions)
}

#[cfg(feature = "software-decoders")]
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

#[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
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
mod preflight_tests {
    use super::{
        DecodedImageDimensions, MAX_IMAGE_DIMENSION, crc32_ieee, decoded_rgba_len,
        peek_png_or_jpeg_dimensions, preflight_encoded_image, validate_encoded_container_complete,
    };

    // Valid 1x1 straight-alpha RGBA PNG `[240, 120, 60, 128]` with valid chunk CRCs and zlib stream.
    const VALID_1X1_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, // PNG signature
        0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, // IHDR len=13
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1x1
        0x08, 0x06, 0x00, 0x00, 0x00, // 8-bit RGBA
        0x1f, 0x15, 0xc4, 0x89, // IHDR CRC
        0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, // IDAT len=16
        0x78, 0x01, 0x01, 0x05, 0x00, 0xfa, 0xff, 0x00, // zlib stored block: filter=0
        0xf0, 0x78, 0x3c, 0x80, // RGBA pixel (240, 120, 60, 128)
        0x06, 0x25, 0x02, 0x25, // Adler-32
        0x95, 0xd9, 0xf7, 0x15, // IDAT CRC
        0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, // IEND len=0
        0xae, 0x42, 0x60, 0x82, // IEND CRC
    ];

    // Valid 2x2 lossy VP8 WebP fixture (no external encoder crate required).
    const VALID_2X2_LOSSY_WEBP: &[u8] = &[
        0x52, 0x49, 0x46, 0x46, 0x3c, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x20, 0x30, 0x00, 0x00, 0x00, 0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x02, 0x00, 0x02, 0x00,
        0x02, 0x00, 0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8, 0x00, 0x03, 0xb0, 0x00, 0xfe,
        0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8, 0xd7, 0xff, 0x20, 0x3f, 0xe4, 0x07,
        0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
    ];

    #[test]
    fn preflight_and_header_inspection_work_without_software_decoders() {
        assert_eq!(
            preflight_encoded_image(VALID_1X1_PNG),
            Some(DecodedImageDimensions {
                width: 1,
                height: 1,
            })
        );
        assert_eq!(
            peek_png_or_jpeg_dimensions(VALID_1X1_PNG),
            Some(DecodedImageDimensions {
                width: 1,
                height: 1,
            })
        );
        assert_eq!(
            preflight_encoded_image(VALID_2X2_LOSSY_WEBP),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        assert_eq!(decoded_rgba_len(2, 2), Some(16));
        assert_eq!(decoded_rgba_len(MAX_IMAGE_DIMENSION + 1, 1), None);
        assert_eq!(preflight_encoded_image(b"not an image"), None);
        assert_eq!(preflight_encoded_image(&[]), None);
    }

    fn make_png_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + payload.len());
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let mut crc_in = Vec::with_capacity(4 + payload.len());
        crc_in.extend_from_slice(tag);
        crc_in.extend_from_slice(payload);
        out.extend_from_slice(&crc32_ieee(&crc_in).to_be_bytes());
        out
    }

    fn make_minimal_png_container(
        width: u32,
        height: u32,
        idat: &[u8],
        with_iend: bool,
    ) -> Vec<u8> {
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = Vec::new();
        out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        out.extend_from_slice(&make_png_chunk(b"IHDR", &ihdr));
        if !idat.is_empty() {
            out.extend_from_slice(&make_png_chunk(b"IDAT", idat));
        }
        if with_iend {
            out.extend_from_slice(&make_png_chunk(b"IEND", &[]));
        }
        out
    }

    fn make_minimal_jpeg_container(
        width: u16,
        height: u16,
        app1_payload: Option<&[u8]>,
        scan_bytes: &[u8],
        with_eoi: bool,
    ) -> Vec<u8> {
        let mut out = vec![0xff, 0xd8];
        if let Some(payload) = app1_payload {
            let seg_len = u16::try_from(payload.len() + 2).expect("APP1 length fits u16");
            out.extend_from_slice(&[0xff, 0xe1]);
            out.extend_from_slice(&seg_len.to_be_bytes());
            out.extend_from_slice(payload);
        }
        // SOF0: length=11 (8-bit, height, width, 1 component)
        out.extend_from_slice(&[0xff, 0xc0, 0x00, 0x0b, 0x08]);
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
        // SOS: length=8 (1 component)
        out.extend_from_slice(&[0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00]);
        out.extend_from_slice(scan_bytes);
        if with_eoi {
            out.extend_from_slice(&[0xff, 0xd9]);
        }
        out
    }

    #[test]
    fn validate_encoded_container_complete_works_without_software_decoders() {
        // Valid PNG
        assert_eq!(
            validate_encoded_container_complete(VALID_1X1_PNG),
            Some(DecodedImageDimensions {
                width: 1,
                height: 1,
            })
        );
        // Truncated PNG (missing final IEND CRC byte, missing IEND, missing IDAT, empty IDAT, bad IHDR CRC)
        assert_eq!(
            validate_encoded_container_complete(&VALID_1X1_PNG[..VALID_1X1_PNG.len() - 1]),
            None
        );
        assert_eq!(
            validate_encoded_container_complete(&make_minimal_png_container(
                2,
                2,
                &[0x78, 0x01],
                false
            )),
            None
        );
        assert_eq!(
            validate_encoded_container_complete(&make_minimal_png_container(2, 2, &[], true)),
            None
        );
        let mut empty_idat_png = make_minimal_png_container(1, 1, &[], false);
        empty_idat_png.extend_from_slice(&make_png_chunk(b"IDAT", &[]));
        empty_idat_png.extend_from_slice(&make_png_chunk(b"IEND", &[]));
        assert_eq!(validate_encoded_container_complete(&empty_idat_png), None);
        let mut bad_ihdr_crc_png = VALID_1X1_PNG.to_vec();
        bad_ihdr_crc_png[32] ^= 0x01;
        assert_eq!(validate_encoded_container_complete(&bad_ihdr_crc_png), None);

        // Valid JPEG
        let valid_jpeg = make_minimal_jpeg_container(3, 2, None, &[0x7f, 0x00], true);
        assert_eq!(
            validate_encoded_container_complete(&valid_jpeg),
            Some(DecodedImageDimensions {
                width: 3,
                height: 2,
            })
        );
        // Truncated JPEG (missing EOI) & empty SOS immediately followed by EOI
        assert_eq!(
            validate_encoded_container_complete(&make_minimal_jpeg_container(
                3,
                2,
                None,
                &[0x7f, 0x00],
                false
            )),
            None
        );
        assert_eq!(
            validate_encoded_container_complete(&make_minimal_jpeg_container(
                3,
                2,
                None,
                &[],
                true
            )),
            None
        );

        // JPEG with an embedded EXIF thumbnail carrying its own SOI + SOF0 (160x120) + SOS + EOI:
        // - must be rejected when outer EOI is missing (thumbnail EOI cannot satisfy outer EOI),
        // - must return outer dimensions (3x2, not thumbnail 160x120) once outer EOI is appended.
        let mut exif_with_thumb = b"Exif\0\0".to_vec();
        exif_with_thumb.extend_from_slice(&make_minimal_jpeg_container(
            160,
            120,
            None,
            &[0x55],
            true,
        ));
        let mut jpeg_with_thumb =
            make_minimal_jpeg_container(3, 2, Some(&exif_with_thumb), &[0x7f, 0x00], false);
        assert_eq!(validate_encoded_container_complete(&jpeg_with_thumb), None);
        jpeg_with_thumb.extend_from_slice(&[0xff, 0xd9]);
        assert_eq!(
            validate_encoded_container_complete(&jpeg_with_thumb),
            Some(DecodedImageDimensions {
                width: 3,
                height: 2,
            })
        );

        // Valid WebP & truncated WebP
        assert_eq!(
            validate_encoded_container_complete(VALID_2X2_LOSSY_WEBP),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        assert_eq!(
            validate_encoded_container_complete(
                &VALID_2X2_LOSSY_WEBP[..VALID_2X2_LOSSY_WEBP.len() - 1]
            ),
            None
        );
        // VP8X WebP with no image chunk must be rejected.
        let vp8x_no_image: &[u8] = &[
            b'R', b'I', b'F', b'F', 22, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'X',
            10, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0,
        ];
        assert_eq!(validate_encoded_container_complete(vp8x_no_image), None);

        // Animated VP8X WebP with a header-only 16-byte ANMF frame (no inner VP8/VP8L
        // image subchunk) must be rejected; embedding a complete 2x2 VP8 subchunk passes,
        // and truncating that inner VP8 subchunk fails.
        let make_anim_webp = |anmf_subchunks: &[u8]| -> Vec<u8> {
            let anmf_payload_len = 16 + anmf_subchunks.len();
            let anmf_pad = anmf_payload_len & 1;
            let riff_size = u32::try_from(4 + 18 + 8 + anmf_payload_len + anmf_pad)
                .expect("anim webp fits u32");
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&riff_size.to_le_bytes());
            out.extend_from_slice(b"WEBPVP8X");
            out.extend_from_slice(&10u32.to_le_bytes());
            // flags=0x02 (animation), canvas=2x2 (stored as width-1=1, height-1=1)
            out.extend_from_slice(&[0x02, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
            out.extend_from_slice(b"ANMF");
            out.extend_from_slice(
                &u32::try_from(anmf_payload_len)
                    .expect("anmf len")
                    .to_le_bytes(),
            );
            // x=0, y=0, w-1=1, h-1=1, duration=10ms, flags=0
            out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 10, 0, 0, 0]);
            out.extend_from_slice(anmf_subchunks);
            if anmf_pad == 1 {
                out.push(0);
            }
            out
        };
        let header_only_anmf = make_anim_webp(&[]);
        assert_eq!(validate_encoded_container_complete(&header_only_anmf), None);
        let valid_vp8_chunk = &VALID_2X2_LOSSY_WEBP[12..];
        let valid_anim_webp = make_anim_webp(valid_vp8_chunk);
        assert_eq!(
            validate_encoded_container_complete(&valid_anim_webp),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        // Truncated inner VP8 payload inside ANMF (keeps 10-byte keyframe header,
        // drops partition bytes so `payload.len() < 10 + first_part_size`).
        let mut short_vp8_chunk = Vec::new();
        short_vp8_chunk.extend_from_slice(b"VP8 ");
        short_vp8_chunk.extend_from_slice(&10u32.to_le_bytes());
        short_vp8_chunk.extend_from_slice(&valid_vp8_chunk[8..18]);
        let truncated_anmf = make_anim_webp(&short_vp8_chunk);
        assert_eq!(validate_encoded_container_complete(&truncated_anmf), None);
        // Header-only 10-byte VP8 chunk with zeroed first_part_size bits must also be rejected.
        let mut zero_part_vp8_chunk = Vec::new();
        zero_part_vp8_chunk.extend_from_slice(b"VP8 ");
        zero_part_vp8_chunk.extend_from_slice(&10u32.to_le_bytes());
        zero_part_vp8_chunk.extend_from_slice(&[0x10, 0x00, 0x00]); // keyframe, show=1, first_part_size=0
        zero_part_vp8_chunk.extend_from_slice(&[0x9d, 0x01, 0x2a, 0x02, 0x00, 0x02, 0x00]);
        let zero_part_anmf = make_anim_webp(&zero_part_vp8_chunk);
        assert_eq!(validate_encoded_container_complete(&zero_part_anmf), None);

        // Oversized dimensions with complete container framing must still be rejected:
        // - > MAX_IMAGE_DIMENSION (8193x1)
        // - > MAX_DECODED_IMAGE_BYTES (4097x4097 = ~67.1 MiB > 64 MiB)
        let wide_png = make_minimal_png_container(MAX_IMAGE_DIMENSION + 1, 1, &[0x78, 0x01], true);
        assert_eq!(validate_encoded_container_complete(&wide_png), None);
        let bomb_png = make_minimal_png_container(4097, 4097, &[0x78, 0x01], true);
        assert_eq!(validate_encoded_container_complete(&bomb_png), None);
        let wide_jpeg = make_minimal_jpeg_container(
            u16::try_from(MAX_IMAGE_DIMENSION + 1).expect("8193 fits u16"),
            1,
            None,
            &[0x7f, 0x00],
            true,
        );
        assert_eq!(validate_encoded_container_complete(&wide_jpeg), None);
        let bomb_jpeg = make_minimal_jpeg_container(4097, 4097, None, &[0x7f, 0x00], true);
        assert_eq!(validate_encoded_container_complete(&bomb_jpeg), None);

        // Unknown / empty bytes
        assert_eq!(validate_encoded_container_complete(b"not an image"), None);
        assert_eq!(validate_encoded_container_complete(&[]), None);
    }

    #[cfg(not(feature = "software-decoders"))]
    #[test]
    fn disabled_software_decoders_fail_closed_and_retain_apple_native_decode() {
        use super::{
            ImageAdmissionPolicy, decode_image_rgba, decode_image_rgba_unbounded,
            decode_jpeg_bitmap, decode_png_bitmap, decode_straight_rgba_with_limit,
            decode_webp_bitmap, validate_encoded_image, validate_encoded_image_with_policy,
        };

        assert_eq!(decode_png_bitmap(VALID_1X1_PNG), None);
        assert_eq!(decode_jpeg_bitmap(&[0xff, 0xd8, 0xff, 0xd9]), None);
        assert_eq!(decode_webp_bitmap(VALID_2X2_LOSSY_WEBP), None);
        assert_eq!(validate_encoded_image(VALID_1X1_PNG), None);
        assert_eq!(
            validate_encoded_image_with_policy(VALID_1X1_PNG, ImageAdmissionPolicy::BASELINE),
            None
        );

        #[cfg(target_vendor = "apple")]
        {
            assert!(super::HAS_BUILT_IN_IMAGE_DECODER);
            let premul = decode_image_rgba(VALID_1X1_PNG).expect("Apple ImageIO premul PNG decode");
            assert_eq!((premul.width, premul.height), (1, 1));
            assert_eq!(premul.pixels, [120, 60, 30, 128]);
            let unbounded =
                decode_image_rgba_unbounded(VALID_1X1_PNG).expect("Apple ImageIO unbounded decode");
            assert_eq!(unbounded.pixels, [120, 60, 30, 128]);
            let straight = decode_straight_rgba_with_limit(VALID_1X1_PNG, 4)
                .expect("Apple ImageIO straight PNG decode");
            // macOS ImageIO preserves straight alpha (`kCGImageAlphaLast`), whereas
            // iOS ImageIO premultiplies PNGs (`240 * 128 / 255 = 120`), which
            // unpremultiplies back to `239` (within 1 LSB of `240`).
            #[cfg(not(target_os = "ios"))]
            assert_eq!(straight.pixels, [240, 120, 60, 128]);
            #[cfg(target_os = "ios")]
            assert_eq!(straight.pixels, [239, 120, 60, 128]);

            // 2x1 RGBA8 PNG with an opaque pixel and a semi-transparent pixel:
            // opaque RGB must decode losslessly on both macOS and iOS.
            let rgba_2x1 = make_minimal_png_container(
                2,
                1,
                &[
                    0x78, 0x01, 0x01, 0x09, 0x00, 0xf6, 0xff, // zlib stored block (len=9)
                    0x00, // filter=None
                    200, 100, 50, 255, // opaque pixel
                    200, 100, 50, 128, // semi-transparent pixel
                    0x14, 0x5c, 0x04, 0x3c, // Adler-32
                ],
                true,
            );
            let straight_2x1 = decode_straight_rgba_with_limit(&rgba_2x1, 8)
                .expect("Apple ImageIO 2x1 RGBA8 straight PNG decode");
            assert_eq!((straight_2x1.width, straight_2x1.height), (2, 1));
            assert_eq!(&straight_2x1.pixels[..4], &[200, 100, 50, 255]);
            assert_eq!(straight_2x1.pixels[7], 128);
            #[cfg(not(target_os = "ios"))]
            assert_eq!(&straight_2x1.pixels[4..8], &[200, 100, 50, 128]);
            #[cfg(target_os = "ios")]
            assert_eq!(&straight_2x1.pixels[4..8], &[199, 100, 50, 128]);
            let straight_webp = decode_straight_rgba_with_limit(VALID_2X2_LOSSY_WEBP, 16)
                .expect("Apple ImageIO straight WebP decode");
            assert_eq!((straight_webp.width, straight_webp.height), (2, 2));
            assert!(straight_webp.pixels.chunks_exact(4).all(|px| px[3] == 255));
            let webp = decode_image_rgba(VALID_2X2_LOSSY_WEBP).expect("Apple ImageIO WebP decode");
            assert_eq!((webp.width, webp.height), (2, 2));
        }

        #[cfg(not(target_vendor = "apple"))]
        {
            assert!(!super::HAS_BUILT_IN_IMAGE_DECODER);
            assert_eq!(decode_image_rgba(VALID_1X1_PNG), None);
            assert_eq!(decode_image_rgba_unbounded(VALID_1X1_PNG), None);
            assert_eq!(decode_straight_rgba_with_limit(VALID_1X1_PNG, 4), None);
            assert_eq!(decode_straight_rgba_with_limit(VALID_2X2_LOSSY_WEBP, 16), None);
            assert_eq!(decode_image_rgba(VALID_2X2_LOSSY_WEBP), None);
        }
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn apple_straight_pixel_unpack_handles_premultiplied_layouts() {
        use super::{
            APPLE_ALPHA_FIRST, APPLE_ALPHA_LAST, APPLE_ALPHA_NONE, APPLE_ALPHA_NONE_SKIP_FIRST,
            APPLE_ALPHA_NONE_SKIP_LAST, APPLE_ALPHA_PREMULTIPLIED_FIRST,
            APPLE_ALPHA_PREMULTIPLIED_LAST, unpack_apple_straight_pixel, unpremultiply_u8,
            unpremultiply_u16_to_u8,
        };

        // Direct 8-bit unpremultiplication edge cases.
        assert_eq!(unpremultiply_u8(0, 0), 0);
        assert_eq!(unpremultiply_u8(200, 0), 0);
        for c in 0..=255u8 {
            assert_eq!(unpremultiply_u8(c, 255), c);
        }
        assert_eq!(unpremultiply_u8(100, 128), 199);
        assert_eq!(unpremultiply_u8(50, 128), 100);
        assert_eq!(unpremultiply_u8(25, 128), 50);
        assert_eq!(unpremultiply_u8(120, 128), 239);
        assert_eq!(unpremultiply_u8(128, 128), 255);
        assert_eq!(unpremultiply_u8(250, 128), 255); // clamped over-range c > a
        assert_eq!(unpremultiply_u8(1, 1), 255);
        assert_eq!(unpremultiply_u8(255, 1), 255);

        // Direct 16-bit unpremultiplication edge cases.
        assert_eq!(unpremultiply_u16_to_u8(0, 0), 0);
        assert_eq!(unpremultiply_u16_to_u8(0xabcd, 0), 0);
        assert_eq!(unpremultiply_u16_to_u8(0xab12, u16::MAX), 0xab);
        assert_eq!(unpremultiply_u16_to_u8(0x00ff, u16::MAX), 0x00);
        assert_eq!(unpremultiply_u16_to_u8(u16::MAX, u16::MAX), 0xff);
        assert_eq!(unpremultiply_u16_to_u8(21897, 0x8000), 0xab);
        assert_eq!(unpremultiply_u16_to_u8(26266, 0x8000), 0xcd);
        assert_eq!(unpremultiply_u16_to_u8(30635, 0x8000), 0xef);
        assert_eq!(unpremultiply_u16_to_u8(0x8000, 0x8000), 255);
        assert_eq!(unpremultiply_u16_to_u8(0xf000, 0x8000), 255); // clamped over-range
        assert_eq!(unpremultiply_u16_to_u8(64, 128), 128); // small non-zero 16-bit alpha

        // 2-channel 8-bit grayscale + premultiplied alpha (last & first).
        assert_eq!(
            unpack_apple_straight_pixel(
                &[90, 128],
                8,
                2,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([179, 179, 179, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[200, 255],
                8,
                2,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([200, 200, 200, 255])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[50, 0],
                8,
                2,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([0, 0, 0, 0])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[200, 128],
                8,
                2,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([255, 255, 255, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[128, 90],
                8,
                2,
                APPLE_ALPHA_PREMULTIPLIED_FIRST,
                false,
                false,
                false,
            ),
            Some([179, 179, 179, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[255, 200],
                8,
                2,
                APPLE_ALPHA_PREMULTIPLIED_FIRST,
                false,
                false,
                false,
            ),
            Some([200, 200, 200, 255])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[0, 50],
                8,
                2,
                APPLE_ALPHA_PREMULTIPLIED_FIRST,
                false,
                false,
                false,
            ),
            Some([0, 0, 0, 0])
        );

        // 4-channel 8-bit premultiplied alpha across all 4 (first/last x big/little32) layouts.
        // Logical straight ~(199, 100, 50, 128) from premul (100, 50, 25, 128).
        assert_eq!(
            unpack_apple_straight_pixel(
                &[100, 50, 25, 128],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([199, 100, 50, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[128, 25, 50, 100],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                true,
            ),
            Some([199, 100, 50, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[128, 100, 50, 25],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_FIRST,
                false,
                false,
                false,
            ),
            Some([199, 100, 50, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[25, 50, 100, 128],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_FIRST,
                false,
                false,
                true,
            ),
            Some([199, 100, 50, 128])
        );
        // Opaque (a=255), transparent (a=0), and clamped over-range (c > a) on 4-channel premul.
        assert_eq!(
            unpack_apple_straight_pixel(
                &[200, 100, 50, 255],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([200, 100, 50, 255])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[50, 25, 10, 0],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([0, 0, 0, 0])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[250, 150, 128, 128],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            Some([255, 255, 255, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[0, 200, 100, 50],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_FIRST,
                false,
                false,
                false,
            ),
            Some([0, 0, 0, 0])
        );

        // 16-bit big-endian & little-endian premultiplied layouts (2-channel and 4-channel).
        let pack16 = |vals: &[u16], little: bool| -> Vec<u8> {
            vals.iter()
                .flat_map(|v| {
                    if little {
                        v.to_le_bytes()
                    } else {
                        v.to_be_bytes()
                    }
                })
                .collect()
        };
        for little_16 in [false, true] {
            let ga_last = pack16(&[21897, 0x8000], little_16);
            assert_eq!(
                unpack_apple_straight_pixel(
                    &ga_last,
                    16,
                    2,
                    APPLE_ALPHA_PREMULTIPLIED_LAST,
                    false,
                    little_16,
                    false,
                ),
                Some([0xab, 0xab, 0xab, 0x80])
            );
            let ga_first = pack16(&[0x8000, 21897], little_16);
            assert_eq!(
                unpack_apple_straight_pixel(
                    &ga_first,
                    16,
                    2,
                    APPLE_ALPHA_PREMULTIPLIED_FIRST,
                    false,
                    little_16,
                    false,
                ),
                Some([0xab, 0xab, 0xab, 0x80])
            );
            let ga_zero = pack16(&[0x1234, 0], little_16);
            assert_eq!(
                unpack_apple_straight_pixel(
                    &ga_zero,
                    16,
                    2,
                    APPLE_ALPHA_PREMULTIPLIED_LAST,
                    false,
                    little_16,
                    false,
                ),
                Some([0, 0, 0, 0])
            );
            let rgba_last = pack16(&[21897, 26266, 30635, 0x8000], little_16);
            assert_eq!(
                unpack_apple_straight_pixel(
                    &rgba_last,
                    16,
                    4,
                    APPLE_ALPHA_PREMULTIPLIED_LAST,
                    false,
                    little_16,
                    false,
                ),
                Some([0xab, 0xcd, 0xef, 0x80])
            );
            let rgba_first = pack16(&[0x8000, 21897, 26266, 30635], little_16);
            assert_eq!(
                unpack_apple_straight_pixel(
                    &rgba_first,
                    16,
                    4,
                    APPLE_ALPHA_PREMULTIPLIED_FIRST,
                    false,
                    little_16,
                    false,
                ),
                Some([0xab, 0xcd, 0xef, 0x80])
            );
            let rgba_opaque = pack16(&[0xab12, 0xcd34, 0xef56, 0xffff], little_16);
            assert_eq!(
                unpack_apple_straight_pixel(
                    &rgba_opaque,
                    16,
                    4,
                    APPLE_ALPHA_PREMULTIPLIED_LAST,
                    false,
                    little_16,
                    false,
                ),
                Some([0xab, 0xcd, 0xef, 0xff])
            );
            let rgba_clamped = pack16(&[0xffff, 0x8000, 0x4000, 0x8000], little_16);
            assert_eq!(
                unpack_apple_straight_pixel(
                    &rgba_clamped,
                    16,
                    4,
                    APPLE_ALPHA_PREMULTIPLIED_LAST,
                    false,
                    little_16,
                    false,
                ),
                Some([0xff, 0xff, 0x80, 0x80])
            );
        }

        // Straight and opaque layouts continue to work unchanged.
        assert_eq!(
            unpack_apple_straight_pixel(
                &[240, 120, 60, 128],
                8,
                4,
                APPLE_ALPHA_LAST,
                false,
                false,
                false,
            ),
            Some([240, 120, 60, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[60, 120, 240, 128],
                8,
                4,
                APPLE_ALPHA_FIRST,
                false,
                false,
                true,
            ),
            Some([240, 120, 60, 128])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[10, 20, 30, 0],
                8,
                4,
                APPLE_ALPHA_NONE_SKIP_LAST,
                false,
                false,
                false,
            ),
            Some([10, 20, 30, 255])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[0, 10, 20, 30],
                8,
                4,
                APPLE_ALPHA_NONE_SKIP_FIRST,
                false,
                false,
                false,
            ),
            Some([10, 20, 30, 255])
        );

        // CMYK rejects alpha != ALPHA_NONE, accepts ALPHA_NONE; unsupported layouts return None.
        assert_eq!(
            unpack_apple_straight_pixel(
                &[255, 128, 0, 255],
                8,
                4,
                APPLE_ALPHA_NONE,
                true,
                false,
                false,
            ),
            Some([255, 128, 0, 255])
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[255, 128, 0, 255],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                true,
                false,
                false,
            ),
            None
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[255, 128, 0, 255],
                8,
                4,
                APPLE_ALPHA_LAST,
                true,
                false,
                false,
            ),
            None
        );
        assert_eq!(
            unpack_apple_straight_pixel(&[128], 8, 1, 7, false, false, false), // ALPHA_ONLY
            None
        );
        assert_eq!(
            unpack_apple_straight_pixel(
                &[10, 20, 30],
                8,
                4,
                APPLE_ALPHA_PREMULTIPLIED_LAST,
                false,
                false,
                false,
            ),
            None
        );
    }
}

#[cfg(all(test, feature = "software-decoders"))]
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
            super::decode_portable_jpeg_rgba(&encoded, Some(super::MAX_DECODED_IMAGE_BYTES), None)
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
        let reader = png::Decoder::new(std::io::Cursor::new(encoded))
            .read_info()
            .expect("PNG header");
        let profile = reader.info().icc_profile.as_ref().expect("ICC profile");
        assert!(!profile.is_empty());
        #[cfg(feature = "icc")]
        {
            let mut pixel = [64, 128, 192, 77];
            let original = pixel;
            super::convert_icc_rgba_to_srgb(&mut pixel, 1, profile);
            assert_ne!(pixel[..3], original[..3]);
            assert_eq!(pixel[3], original[3]);
        }

        let decoded = decode_image_rgba(encoded).expect("ICC PNG decode");
        assert_eq!((decoded.width, decoded.height), (319, 320));
        assert_eq!(decoded.pixels.len(), 319 * 320 * 4);

        #[cfg(all(not(target_vendor = "apple"), not(feature = "icc")))]
        {
            // Without `feature = "icc"`, portable builds skip moxcms and emit
            // premultiplied raw PNG channels directly.
            let mut raw = super::decode_png_bitmap(encoded).expect("raw PNG decode");
            assert_eq!(raw.pixel_format, super::BitmapPixelFormat::Rgba);
            super::premultiply_rgba(&mut raw.pixels);
            assert_eq!(decoded.pixels, raw.pixels);
        }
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

    #[cfg(not(target_vendor = "apple"))]
    #[test]
    fn rejects_truncated_iccp_webp_with_and_without_icc_feature() {
        let vp8_chunk = [
            0x56, 0x50, 0x38, 0x20, 0x30, 0x00, 0x00, 0x00, 0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a,
            0x02, 0x00, 0x02, 0x00, 0x02, 0x00, 0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8,
            0x00, 0x03, 0xb0, 0x00, 0xfe, 0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8,
            0xd7, 0xff, 0x20, 0x3f, 0xe4, 0x07, 0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
        ];
        let mut vp8x_truncated_iccp = Vec::new();
        let body_len = u32::try_from(4 + 18 + vp8_chunk.len() + 8 + 6).unwrap();
        vp8x_truncated_iccp.extend_from_slice(b"RIFF");
        vp8x_truncated_iccp.extend_from_slice(&body_len.to_le_bytes());
        vp8x_truncated_iccp.extend_from_slice(b"WEBPVP8X");
        vp8x_truncated_iccp.extend_from_slice(&10u32.to_le_bytes());
        vp8x_truncated_iccp.extend_from_slice(&[0x20, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        vp8x_truncated_iccp.extend_from_slice(&vp8_chunk);
        vp8x_truncated_iccp.extend_from_slice(b"ICCP");
        vp8x_truncated_iccp.extend_from_slice(&52u32.to_le_bytes());
        vp8x_truncated_iccp.extend_from_slice(&[0u8; 6]);
        assert_eq!(decode_image_rgba(&vp8x_truncated_iccp), None);
        assert_eq!(validate_encoded_image(&vp8x_truncated_iccp), None);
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
        assert!(super::decode_apple_image_rgba(&encoded, None, true).is_none());
        assert!(decode_image_rgba(&encoded).is_none());
        assert!(validate_encoded_image(&encoded).is_none());
        assert!(
            validate_encoded_image_with_policy(&encoded, ImageAdmissionPolicy::BASELINE).is_none()
        );
    }

    #[test]
    fn rejects_truncated_png_jpeg_and_webp_that_pass_header_preflight() {
        // 1. Truncated PNG that has complete IHDR + partial IDAT (passes header preflight, lacks IEND).
        let mut png_fixture = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_fixture, 4, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("PNG header")
                .write_image_data(&[
                    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 255, 0, 255,
                    255, 0, 255, 255, 255, 128, 64, 32, 200, 10, 20, 30, 255,
                ])
                .expect("PNG data");
        }
        let truncated_png = &png_fixture[..55];
        assert!(preflight_encoded_image(truncated_png).is_some());
        assert_eq!(decode_image_rgba(truncated_png), None);
        assert_eq!(decode_image_rgba_unbounded(truncated_png), None);
        assert_eq!(validate_encoded_image(truncated_png), None);

        // 2. Truncated JPEG that passes SOF header preflight but ends mid-scan before EOI.
        let stream = include_str!(
            "../../../fixtures/renderer/streams/riv/clipping_and_draw_order.rive-stream"
        );
        let jpeg_fixture = stream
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
        let truncated_jpeg = &jpeg_fixture[..jpeg_fixture.len() / 2];
        assert!(preflight_encoded_image(truncated_jpeg).is_some());
        assert_eq!(decode_image_rgba(truncated_jpeg), None);
        assert_eq!(decode_image_rgba_unbounded(truncated_jpeg), None);
        assert_eq!(validate_encoded_image(truncated_jpeg), None);

        // 3. Truncated WebP that preserves VP8L header (passes header preflight) but cuts payload short.
        let mut webp_fixture = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_fixture)
            .encode(
                &[
                    240, 120, 60, 128, 10, 20, 30, 255, 40, 50, 60, 200, 70, 80, 90, 255,
                ],
                2,
                2,
                image_webp::ColorType::Rgba8,
            )
            .expect("WebP encodes");
        let truncated_webp = &webp_fixture[..webp_fixture.len() - 2];
        assert_eq!(preflight_encoded_image(truncated_webp), None);
        assert_eq!(decode_image_rgba(truncated_webp), None);
        assert_eq!(decode_image_rgba_unbounded(truncated_webp), None);
        assert_eq!(validate_encoded_image(truncated_webp), None);
    }

    #[test]
    fn rejects_corrupt_payload_inside_complete_container() {
        let mut png_fixture = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_fixture, 4, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("PNG header")
                .write_image_data(&[
                    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 255, 0, 255,
                    255, 0, 255, 255, 255, 128, 64, 32, 200, 10, 20, 30, 255,
                ])
                .expect("PNG data");
        }
        assert!(decode_image_rgba(&png_fixture).is_some());

        let idat_type_pos = png_fixture
            .windows(4)
            .position(|window| window == b"IDAT")
            .expect("IDAT chunk");
        let idat_len = u32::from_be_bytes(
            png_fixture[idat_type_pos - 4..idat_type_pos]
                .try_into()
                .expect("IDAT length"),
        ) as usize;
        let idat_payload_start = idat_type_pos + 4;
        let idat_crc_start = idat_payload_start + idat_len;

        // 1. Corrupt first IDAT zlib header byte without fixing CRC.
        let mut corrupt_header_bad_crc = png_fixture.clone();
        corrupt_header_bad_crc[idat_payload_start] ^= 0x01;
        assert!(preflight_encoded_image(&corrupt_header_bad_crc).is_some());
        assert_eq!(validate_encoded_image(&corrupt_header_bad_crc), None);

        // 2. Corrupt first IDAT zlib header byte AND recompute a valid chunk CRC so
        //    only compressed-payload decoding catches the corruption.
        let mut corrupt_header_valid_crc = corrupt_header_bad_crc;
        let recomputed_crc =
            test_png_crc32(&corrupt_header_valid_crc[idat_type_pos..idat_crc_start]);
        corrupt_header_valid_crc[idat_crc_start..idat_crc_start + 4]
            .copy_from_slice(&recomputed_crc.to_be_bytes());
        assert!(preflight_encoded_image(&corrupt_header_valid_crc).is_some());
        assert_eq!(validate_encoded_image(&corrupt_header_valid_crc), None);

        // 3. Corrupt a mid-IDAT deflate byte without fixing CRC.
        let mut corrupt_body_bad_crc = png_fixture.clone();
        corrupt_body_bad_crc[idat_payload_start + idat_len / 2] ^= 0x01;
        assert_eq!(validate_encoded_image(&corrupt_body_bad_crc), None);

        // 4. Corrupt deflate block type (reserved BTYPE=11) with valid chunk CRC.
        let mut corrupt_btype_valid_crc = png_fixture;
        corrupt_btype_valid_crc[idat_payload_start + 2] |= 0x06;
        let recomputed_btype_crc =
            test_png_crc32(&corrupt_btype_valid_crc[idat_type_pos..idat_crc_start]);
        corrupt_btype_valid_crc[idat_crc_start..idat_crc_start + 4]
            .copy_from_slice(&recomputed_btype_crc.to_be_bytes());
        assert_eq!(validate_encoded_image(&corrupt_btype_valid_crc), None);

        // 5. 2x2 PNG containing only ONE compressed scanline with valid chunk CRCs.
        let mut one_row_png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut one_row_png, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("1-row PNG header")
                .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 255])
                .expect("1-row PNG data");
        }
        let mut two_row_png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut two_row_png, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("2-row PNG header")
                .write_image_data(&[
                    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
                ])
                .expect("2-row PNG data");
        }
        let src_idat = one_row_png
            .windows(4)
            .position(|window| window == b"IDAT")
            .expect("1-row IDAT")
            - 4;
        let src_idat_len =
            u32::from_be_bytes(one_row_png[src_idat..src_idat + 4].try_into().unwrap()) as usize;
        let src_idat_chunk = &one_row_png[src_idat..src_idat + 12 + src_idat_len];

        let dst_idat = two_row_png
            .windows(4)
            .position(|window| window == b"IDAT")
            .expect("2-row IDAT")
            - 4;
        let dst_idat_len =
            u32::from_be_bytes(two_row_png[dst_idat..dst_idat + 4].try_into().unwrap()) as usize;
        let mut short_scanline_png = Vec::new();
        short_scanline_png.extend_from_slice(&two_row_png[..dst_idat]);
        short_scanline_png.extend_from_slice(src_idat_chunk);
        short_scanline_png.extend_from_slice(&two_row_png[dst_idat + 12 + dst_idat_len..]);
        assert_eq!(
            preflight_encoded_image(&short_scanline_png),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        assert_eq!(validate_encoded_image(&short_scanline_png), None);

        // 6. WebP truncated by 2 bytes with RIFF and VP8L chunk lengths adjusted to match.
        let mut webp_short = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_short)
            .encode(
                &[
                    240, 120, 60, 128, 10, 20, 30, 255, 40, 50, 60, 200, 70, 80, 90, 255,
                ],
                2,
                2,
                image_webp::ColorType::Rgba8,
            )
            .expect("WebP encodes");
        let vp8l_pos = webp_short
            .windows(4)
            .position(|window| window == b"VP8L")
            .expect("VP8L chunk");
        let orig_vp8l_len =
            u32::from_le_bytes(webp_short[vp8l_pos + 4..vp8l_pos + 8].try_into().unwrap()) as usize;
        let new_vp8l_len = orig_vp8l_len - 2;
        let mut adjusted_webp = Vec::new();
        adjusted_webp.extend_from_slice(&webp_short[..vp8l_pos + 8]);
        adjusted_webp.extend_from_slice(&webp_short[vp8l_pos + 8..vp8l_pos + 8 + new_vp8l_len]);
        if new_vp8l_len % 2 == 1 {
            adjusted_webp.push(0);
        }
        let new_riff_len = u32::try_from(adjusted_webp.len() - 8).unwrap();
        adjusted_webp[4..8].copy_from_slice(&new_riff_len.to_le_bytes());
        adjusted_webp[vp8l_pos + 4..vp8l_pos + 8]
            .copy_from_slice(&u32::try_from(new_vp8l_len).unwrap().to_le_bytes());
        assert_eq!(
            preflight_encoded_image(&adjusted_webp),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        assert_eq!(validate_encoded_image(&adjusted_webp), None);

        // 7. Header-only VP8L WebP container (valid 5-byte VP8L header, zero bitstream bytes).
        let vp8l_header_only = [0x2f, 0x00, 0x00, 0x00, 0x10];
        let mut empty_vp8l = Vec::new();
        empty_vp8l.extend_from_slice(b"RIFF");
        empty_vp8l.extend_from_slice(&(4u32 + 8 + 6).to_le_bytes());
        empty_vp8l.extend_from_slice(b"WEBP");
        empty_vp8l.extend_from_slice(b"VP8L");
        empty_vp8l.extend_from_slice(&(vp8l_header_only.len() as u32).to_le_bytes());
        empty_vp8l.extend_from_slice(&vp8l_header_only);
        empty_vp8l.push(0);
        assert!(preflight_encoded_image(&empty_vp8l).is_some());
        assert_eq!(decode_image_rgba(&empty_vp8l), None);
        assert_eq!(validate_encoded_image(&empty_vp8l), None);

        // 8. Valid 1x1 WebP whose declared RIFF size exceeds the actual buffer by 4 bytes.
        let mut oversized_riff_webp = Vec::new();
        image_webp::WebPEncoder::new(&mut oversized_riff_webp)
            .encode(&[10, 20, 30, 255], 1, 1, image_webp::ColorType::Rgba8)
            .expect("1x1 WebP encodes");
        let declared_riff = u32::from_le_bytes(oversized_riff_webp[4..8].try_into().unwrap());
        oversized_riff_webp[4..8].copy_from_slice(&(declared_riff + 4).to_le_bytes());
        assert_eq!(decode_image_rgba(&oversized_riff_webp), None);
        assert_eq!(validate_encoded_image(&oversized_riff_webp), None);

        // 9. Static VP8X declaring a 2x2 canvas wrapping a 16383x16383 VP8 frame must
        //    fail closed before `image_webp::WebPDecoder::read_image` allocates YUV planes.
        let mut vp8x_mismatched = Vec::new();
        let mut bad_vp8_payload = vec![0u8; 48];
        bad_vp8_payload[0..3].copy_from_slice(&[0xd0, 0x01, 0x00]); // keyframe, first_part=14
        bad_vp8_payload[3..6].copy_from_slice(&[0x9d, 0x01, 0x2a]); // VP8 start code
        bad_vp8_payload[6..8].copy_from_slice(&16_383u16.to_le_bytes());
        bad_vp8_payload[8..10].copy_from_slice(&16_383u16.to_le_bytes());
        let riff_len = u32::try_from(4 + 18 + 8 + bad_vp8_payload.len()).unwrap();
        vp8x_mismatched.extend_from_slice(b"RIFF");
        vp8x_mismatched.extend_from_slice(&riff_len.to_le_bytes());
        vp8x_mismatched.extend_from_slice(b"WEBPVP8X");
        vp8x_mismatched.extend_from_slice(&10u32.to_le_bytes());
        vp8x_mismatched.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 1, 0, 0]); // 2x2 canvas
        vp8x_mismatched.extend_from_slice(b"VP8 ");
        vp8x_mismatched.extend_from_slice(&(bad_vp8_payload.len() as u32).to_le_bytes());
        vp8x_mismatched.extend_from_slice(&bad_vp8_payload);
        assert_eq!(preflight_encoded_image(&vp8x_mismatched), None);
        assert_eq!(decode_image_rgba(&vp8x_mismatched), None);
        assert_eq!(validate_encoded_image(&vp8x_mismatched), None);

        // 10. PNG missing the final IEND CRC byte and 2-frame APNG truncated inside
        //     its second `fcTL` chunk must both be rejected by admission and decode.
        let missing_iend_crc_byte = &one_row_png[..one_row_png.len() - 1];
        assert!(preflight_encoded_image(missing_iend_crc_byte).is_some());
        assert_eq!(decode_image_rgba(missing_iend_crc_byte), None);
        assert_eq!(validate_encoded_image(missing_iend_crc_byte), None);

        let mut apng = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut apng, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_animated(2, 0).expect("animated");
            let mut writer = encoder.write_header().expect("APNG header");
            writer
                .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 255])
                .expect("frame 1");
            writer
                .write_image_data(&[0, 0, 255, 255, 255, 255, 0, 255])
                .expect("frame 2");
        }
        // Intact 2-frame APNG must pass strict admission and runtime decode.
        assert_eq!(
            validate_encoded_image(&apng),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        let decoded_apng = decode_image_rgba(&apng).expect("intact APNG decodes");
        assert_eq!((decoded_apng.width, decoded_apng.height), (2, 1));
        let second_fctl = apng
            .windows(4)
            .enumerate()
            .filter_map(|(pos, window)| (window == b"fcTL").then_some(pos))
            .nth(1)
            .expect("second fcTL chunk");
        let truncated_apng = &apng[..second_fctl + 8];
        assert!(preflight_encoded_image(truncated_apng).is_some());
        assert_eq!(decode_image_rgba(truncated_apng), None);
        assert_eq!(validate_encoded_image(truncated_apng), None);

        // 11. PNG with wrong or truncated zlib Adler-32 checksum (valid IDAT chunk CRC)
        //     must be rejected by strict admission both in a single IDAT and when the
        //     4-byte zlib trailer sits in a separate trailing IDAT chunk.
        let one_idat_type = one_row_png
            .windows(4)
            .position(|window| window == b"IDAT")
            .expect("1-row IDAT");
        let one_idat_len = u32::from_be_bytes(
            one_row_png[one_idat_type - 4..one_idat_type]
                .try_into()
                .unwrap(),
        ) as usize;
        let one_idat_payload_start = one_idat_type + 4;
        let one_idat_crc = one_idat_payload_start + one_idat_len;
        let one_idat_payload = &one_row_png[one_idat_payload_start..one_idat_crc];
        let png_prefix = &one_row_png[..one_idat_type - 4];
        let png_suffix = &one_row_png[one_idat_crc + 4..];

        let mut bad_adler_png = one_row_png.clone();
        bad_adler_png[one_idat_crc - 1] ^= 0x01; // flip last Adler-32 byte
        let fixed_crc = test_png_crc32(&bad_adler_png[one_idat_type..one_idat_crc]);
        bad_adler_png[one_idat_crc..one_idat_crc + 4].copy_from_slice(&fixed_crc.to_be_bytes());
        assert_eq!(validate_encoded_image(&bad_adler_png), None);

        let build_split_idat_png = |idat_parts: &[&[u8]]| {
            let mut out = png_prefix.to_vec();
            for part in idat_parts {
                out.extend_from_slice(&(part.len() as u32).to_be_bytes());
                let crc_start = out.len();
                out.extend_from_slice(b"IDAT");
                out.extend_from_slice(part);
                let crc = test_png_crc32(&out[crc_start..]);
                out.extend_from_slice(&crc.to_be_bytes());
            }
            out.extend_from_slice(png_suffix);
            out
        };
        let (zlib_body, adler_trailer) = one_idat_payload.split_at(one_idat_payload.len() - 4);
        // Valid split IDAT (4-byte Adler-32 in separate trailing IDAT) must pass.
        let valid_split_png = build_split_idat_png(&[zlib_body, adler_trailer]);
        assert_eq!(
            validate_encoded_image(&valid_split_png),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        // Corrupted Adler-32 in a separate trailing IDAT chunk must fail admission.
        let mut bad_adler_trailer = adler_trailer.to_vec();
        bad_adler_trailer[3] ^= 0x01;
        let bad_split_png = build_split_idat_png(&[zlib_body, &bad_adler_trailer]);
        assert_eq!(validate_encoded_image(&bad_split_png), None);
        // Missing/truncated Adler-32 trailer right after the last pixel byte must fail admission.
        let missing_adler_png = build_split_idat_png(&[zlib_body]);
        assert_eq!(validate_encoded_image(&missing_adler_png), None);

        // Zero-length IDAT chunks before and after valid IDAT data are legal PNG and must pass.
        let empty_idat_wrapped = build_split_idat_png(&[&[], one_idat_payload, &[]]);
        assert_eq!(
            validate_encoded_image(&empty_idat_wrapped),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        let decoded_empty_idat =
            decode_image_rgba(&empty_idat_wrapped).expect("zero-length IDAT PNG decodes");
        assert_eq!(
            (decoded_empty_idat.width, decoded_empty_idat.height),
            (2, 1)
        );

        // Ancillary chunk (`tRNS`) with corrupted CRC must be rejected by strict admission.
        let mut bad_trns_crc_png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bad_trns_crc_png, 2, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(vec![200, 100, 50, 10, 20, 30]);
            encoder.set_trns(vec![0, 255]);
            encoder
                .write_header()
                .expect("indexed tRNS header")
                .write_image_data(&[0, 1])
                .expect("indexed tRNS data");
        }
        assert_eq!(
            validate_encoded_image(&bad_trns_crc_png),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        let trns_type = bad_trns_crc_png
            .windows(4)
            .position(|window| window == b"tRNS")
            .expect("tRNS chunk");
        let trns_len = u32::from_be_bytes(
            bad_trns_crc_png[trns_type - 4..trns_type]
                .try_into()
                .unwrap(),
        ) as usize;
        bad_trns_crc_png[trns_type + 4 + trns_len] ^= 0x01; // corrupt tRNS CRC
        assert_eq!(validate_encoded_image(&bad_trns_crc_png), None);

        // 11b. 2x1 PNG with truncated IDAT stream inside valid chunk CRCs and IEND
        //      must fail BOTH `validate_encoded_image` AND runtime `decode_image_rgba`
        //      (including on Apple ImageIO, where `CGContextDrawImage` fails silently).
        let truncated_idat_png = build_split_idat_png(&[&one_idat_payload[..4]]);
        assert_eq!(validate_encoded_image(&truncated_idat_png), None);
        assert_eq!(decode_image_rgba(&truncated_idat_png), None);

        // 11c. Valid Adam7 interlaced PNG must pass single-pass admission and decode;
        //      valid transparent `[255, 255, 255, 0]` straight-alpha pixels must NOT
        //      trip the premultiplied sentinel on Apple ImageIO; short-row and bad-filter
        //      PNGs must fail strict admission.
        let test_zlib_stored = |raw: &[u8]| -> Vec<u8> {
            let mut z = Vec::with_capacity(raw.len() + 32);
            z.extend_from_slice(&[0x78, 0x01]); // zlib header (no compression)
            if raw.is_empty() {
                z.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
            } else {
                let mut offset = 0usize;
                while offset < raw.len() {
                    let block_len = (raw.len() - offset).min(usize::from(u16::MAX));
                    let is_final = offset + block_len == raw.len();
                    let len = block_len as u16;
                    z.push(u8::from(is_final)); // BFINAL, BTYPE=00 (stored)
                    z.extend_from_slice(&len.to_le_bytes());
                    z.extend_from_slice(&(!len).to_le_bytes());
                    z.extend_from_slice(&raw[offset..offset + block_len]);
                    offset += block_len;
                }
            }
            let mut s1 = 1u32;
            let mut s2 = 0u32;
            for &b in raw {
                s1 = (s1 + u32::from(b)) % 65521;
                s2 = (s2 + s1) % 65521;
            }
            let adler = (s2 << 16) | s1;
            z.extend_from_slice(&adler.to_be_bytes());
            z
        };
        let make_raw_png = |w: u32, h: u32, interlaced: bool, raw_scanlines: &[u8]| -> Vec<u8> {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            let mut push_chunk = |tag: &[u8; 4], payload: &[u8]| {
                out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                let crc_start = out.len();
                out.extend_from_slice(tag);
                out.extend_from_slice(payload);
                let crc = test_png_crc32(&out[crc_start..]);
                out.extend_from_slice(&crc.to_be_bytes());
            };
            let mut ihdr = Vec::with_capacity(13);
            ihdr.extend_from_slice(&w.to_be_bytes());
            ihdr.extend_from_slice(&h.to_be_bytes());
            ihdr.extend_from_slice(&[8, 6, 0, 0, u8::from(interlaced)]); // 8-bit RGBA
            push_chunk(b"IHDR", &ihdr);
            let z = test_zlib_stored(raw_scanlines);
            push_chunk(b"IDAT", &z);
            push_chunk(b"IEND", &[]);
            out
        };

        // 5x3 Adam7 RGBA: passes with non-empty dims are
        //   P0 (1x1), P1 (1x1), P3 (1x1), P4 (3x1), P5 (2x2), P6 (5x1).
        // Seed first pixel (P0 at (0,0)) and last pixel (P4 at (4,2)) with straight [255,255,255,0].
        let mut adam7_raw = Vec::new();
        adam7_raw.extend_from_slice(&[0, 255, 255, 255, 0]); // P0 (0,0)
        adam7_raw.extend_from_slice(&[0, 10, 20, 30, 255]); // P1 (4,0)
        adam7_raw.extend_from_slice(&[0, 40, 50, 60, 255]); // P3 (2,0)
        adam7_raw.extend_from_slice(&[0, 1, 2, 3, 255, 4, 5, 6, 255, 255, 255, 255, 0]); // P4 (0,2),(2,2),(4,2)
        adam7_raw.extend_from_slice(&[0, 7, 8, 9, 255, 10, 11, 12, 255]); // P5 row 0
        adam7_raw.extend_from_slice(&[0, 13, 14, 15, 255, 16, 17, 18, 255]); // P5 row 1
        adam7_raw.extend_from_slice(&[
            0, 1, 1, 1, 255, 2, 2, 2, 255, 3, 3, 3, 255, 4, 4, 4, 255, 5, 5, 5, 255,
        ]); // P6 row 0 (y=1)
        let adam7_png = make_raw_png(5, 3, true, &adam7_raw);
        assert_eq!(
            validate_encoded_image(&adam7_png),
            Some(DecodedImageDimensions {
                width: 5,
                height: 3,
            })
        );
        let decoded_adam7 = decode_image_rgba(&adam7_png).expect("adam7 PNG decodes");
        assert_eq!((decoded_adam7.width, decoded_adam7.height), (5, 3));
        assert_eq!(&decoded_adam7.pixels[..4], &[0, 0, 0, 0]);
        assert_eq!(
            &decoded_adam7.pixels[decoded_adam7.pixels.len() - 4..],
            &[0, 0, 0, 0]
        );

        // Valid zlib stream containing only 1 row for a 2x2 PNG must fail strict admission.
        let short_rows_png = make_raw_png(2, 2, false, &[0, 255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(validate_encoded_image(&short_rows_png), None);

        // Valid zlib stream with an invalid scanline filter byte (99) must fail strict admission.
        let bad_filter_png = make_raw_png(2, 1, false, &[99, 255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(validate_encoded_image(&bad_filter_png), None);

        // Valid zlib stream containing EXTRA scanline bytes (2 rows for a 2x1 PNG) must fail strict admission.
        let extra_row_png = make_raw_png(
            2,
            1,
            false,
            &[
                0, 255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 0, 255, 0, 255, 0, 255,
            ],
        );
        assert_eq!(validate_encoded_image(&extra_row_png), None);

        // 2-frame APNG with a corrupted Adler-32 in its second frame (`fdAT`, valid chunk CRC)
        // must fail strict admission.
        let mut bad_fdat_apng = apng.clone();
        let fdat_type = bad_fdat_apng
            .windows(4)
            .position(|window| window == b"fdAT")
            .expect("APNG fdAT chunk");
        let fdat_len =
            u32::from_be_bytes(bad_fdat_apng[fdat_type - 4..fdat_type].try_into().unwrap())
                as usize;
        let fdat_crc = fdat_type + 4 + fdat_len;
        bad_fdat_apng[fdat_crc - 1] ^= 0x01; // flip last Adler-32 byte of frame 2
        let fixed_fdat_crc = test_png_crc32(&bad_fdat_apng[fdat_type..fdat_crc]);
        bad_fdat_apng[fdat_crc..fdat_crc + 4].copy_from_slice(&fixed_fdat_crc.to_be_bytes());
        assert_eq!(validate_encoded_image(&bad_fdat_apng), None);

        // Valid PNG with trailing `tEXt` metadata chunk stays consistent between admission
        // and portable decoding (both ignore unused text metadata while still verifying CRCs).
        let mut with_text_png = png_prefix.to_vec();
        with_text_png.extend_from_slice(&one_row_png[one_idat_type - 4..one_idat_crc + 4]);
        let text_payload = b"Comment\0ok";
        with_text_png.extend_from_slice(&(text_payload.len() as u32).to_be_bytes());
        let text_crc_start = with_text_png.len();
        with_text_png.extend_from_slice(b"tEXt");
        with_text_png.extend_from_slice(text_payload);
        let text_crc = test_png_crc32(&with_text_png[text_crc_start..]);
        with_text_png.extend_from_slice(&text_crc.to_be_bytes());
        with_text_png.extend_from_slice(png_suffix);
        assert_eq!(
            validate_encoded_image(&with_text_png),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        assert!(
            super::decode_portable_png_rgba(
                &with_text_png,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                None,
            )
            .is_some()
        );

        // 12. Animated WebP `ANMF` whose `ALPH` chunk is followed by a non-`VP8 ` chunk
        //     wrapping an oversized VP8 payload must be rejected by inner-frame verification
        //     even when `image_webp::WebPDecoder::new` accepts the container header.
        let mut anmf_payload = vec![0u8; 16];
        anmf_payload[6..9].copy_from_slice(&[1, 0, 0]); // frame_w = 2
        anmf_payload[9..12].copy_from_slice(&[1, 0, 0]); // frame_h = 2
        anmf_payload.extend_from_slice(b"ALPH");
        anmf_payload.extend_from_slice(&2u32.to_le_bytes());
        anmf_payload.extend_from_slice(&[0, 0]);
        anmf_payload.extend_from_slice(b"FAKE"); // unrecognized tag following ALPH
        anmf_payload.extend_from_slice(&(bad_vp8_payload.len() as u32).to_le_bytes());
        anmf_payload.extend_from_slice(&bad_vp8_payload);
        let mut bad_anim_webp = Vec::new();
        let anim_riff_len = u32::try_from(4 + 18 + 14 + 8 + anmf_payload.len()).unwrap();
        bad_anim_webp.extend_from_slice(b"RIFF");
        bad_anim_webp.extend_from_slice(&anim_riff_len.to_le_bytes());
        bad_anim_webp.extend_from_slice(b"WEBPVP8X");
        bad_anim_webp.extend_from_slice(&10u32.to_le_bytes());
        bad_anim_webp.extend_from_slice(&[0x12, 0, 0, 0, 1, 0, 0, 1, 0, 0]); // alpha + anim, 2x2
        bad_anim_webp.extend_from_slice(b"ANIM");
        bad_anim_webp.extend_from_slice(&6u32.to_le_bytes());
        bad_anim_webp.extend_from_slice(&[0u8; 6]);
        bad_anim_webp.extend_from_slice(b"ANMF");
        bad_anim_webp.extend_from_slice(&(anmf_payload.len() as u32).to_le_bytes());
        bad_anim_webp.extend_from_slice(&anmf_payload);
        assert!(
            image_webp::WebPDecoder::new(std::io::Cursor::new(&bad_anim_webp)).is_ok(),
            "fixture must reach verify_webp_inner_frame_dimensions rather than failing header parse"
        );
        assert_eq!(preflight_encoded_image(&bad_anim_webp), None);
        assert_eq!(decode_image_rgba(&bad_anim_webp), None);
        assert_eq!(validate_encoded_image(&bad_anim_webp), None);

        // 12b. Static `VP8X` WebP with metadata (`EXIF`) between `ALPH` and `VP8 `
        //      is accepted by `image-webp` (non-Apple) and must not be spuriously
        //      rejected by `verify_webp_inner_frame_dimensions`, while Apple admission
        //      and runtime decode stay consistent with Apple ImageIO (`libwebp`).
        let lossy_vp8_chunk = [
            0x56, 0x50, 0x38, 0x20, 0x30, 0x00, 0x00, 0x00, 0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a,
            0x02, 0x00, 0x02, 0x00, 0x02, 0x00, 0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8,
            0x00, 0x03, 0xb0, 0x00, 0xfe, 0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8,
            0xd7, 0xff, 0x20, 0x3f, 0xe4, 0x07, 0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
        ];
        let mut static_alph_exif_vp8 = Vec::new();
        // RIFF payload = "WEBP" (4) + VP8X (18) + ALPH (8 + 5 + 1 pad = 14) + EXIF (12) + VP8 (56)
        let static_riff_len = u32::try_from(4 + 18 + 14 + 12 + lossy_vp8_chunk.len()).unwrap();
        static_alph_exif_vp8.extend_from_slice(b"RIFF");
        static_alph_exif_vp8.extend_from_slice(&static_riff_len.to_le_bytes());
        static_alph_exif_vp8.extend_from_slice(b"WEBPVP8X");
        static_alph_exif_vp8.extend_from_slice(&10u32.to_le_bytes());
        static_alph_exif_vp8.extend_from_slice(&[0x18, 0, 0, 0, 1, 0, 0, 1, 0, 0]); // alpha + exif, 2x2
        static_alph_exif_vp8.extend_from_slice(b"ALPH");
        static_alph_exif_vp8.extend_from_slice(&5u32.to_le_bytes());
        static_alph_exif_vp8.extend_from_slice(&[0x00, 255, 128, 64, 0, 0]); // raw alpha + RIFF pad
        static_alph_exif_vp8.extend_from_slice(b"EXIF");
        static_alph_exif_vp8.extend_from_slice(&4u32.to_le_bytes());
        static_alph_exif_vp8.extend_from_slice(b"Exif");
        static_alph_exif_vp8.extend_from_slice(&lossy_vp8_chunk);
        assert_eq!(
            preflight_encoded_image(&static_alph_exif_vp8),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        let portable_alph_exif = super::decode_portable_webp_rgba(
            &static_alph_exif_vp8,
            Some(super::MAX_DECODED_IMAGE_BYTES),
            None,
        )
        .expect("portable WebP decoder accepts static ALPH + EXIF + VP8");
        assert_eq!((portable_alph_exif.0, portable_alph_exif.1), (2, 2));
        assert_eq!(
            validate_encoded_image(&static_alph_exif_vp8).is_some(),
            decode_image_rgba(&static_alph_exif_vp8).is_some(),
            "admission and runtime decode must agree on static ALPH + EXIF + VP8 WebP"
        );
        #[cfg(not(target_vendor = "apple"))]
        {
            assert_eq!(
                validate_encoded_image(&static_alph_exif_vp8),
                Some(DecodedImageDimensions {
                    width: 2,
                    height: 2,
                })
            );
            let decoded_alph_exif = decode_image_rgba(&static_alph_exif_vp8)
                .expect("non-Apple static ALPH+EXIF+VP8 WebP decodes");
            assert_eq!((decoded_alph_exif.width, decoded_alph_exif.height), (2, 2));
        }

        // Canonical RFC 9649 static `VP8X` (`ALPH` -> `VP8 ` -> `EXIF`) succeeds everywhere.
        let mut static_alph_vp8_exif = Vec::new();
        static_alph_vp8_exif.extend_from_slice(b"RIFF");
        static_alph_vp8_exif.extend_from_slice(&static_riff_len.to_le_bytes());
        static_alph_vp8_exif.extend_from_slice(b"WEBPVP8X");
        static_alph_vp8_exif.extend_from_slice(&10u32.to_le_bytes());
        static_alph_vp8_exif.extend_from_slice(&[0x18, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        static_alph_vp8_exif.extend_from_slice(b"ALPH");
        static_alph_vp8_exif.extend_from_slice(&5u32.to_le_bytes());
        static_alph_vp8_exif.extend_from_slice(&[0x00, 255, 128, 64, 0, 0]);
        static_alph_vp8_exif.extend_from_slice(&lossy_vp8_chunk);
        static_alph_vp8_exif.extend_from_slice(b"EXIF");
        static_alph_vp8_exif.extend_from_slice(&4u32.to_le_bytes());
        static_alph_vp8_exif.extend_from_slice(b"Exif");
        assert_eq!(
            validate_encoded_image(&static_alph_vp8_exif),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        let decoded_alph_vp8_exif =
            decode_image_rgba(&static_alph_vp8_exif).expect("canonical ALPH+VP8+EXIF WebP decodes");
        assert_eq!(
            (decoded_alph_vp8_exif.width, decoded_alph_vp8_exif.height),
            (2, 2)
        );

        // Forward-compatible static `VP8X` with a 12-byte header (2 extra RFC 9649 extension
        // bytes) must pass preflight and portable decode, and stay consistent with runtime decode.
        let mut extended_vp8x = Vec::new();
        let ext_riff_len = u32::try_from(4 + 20 + lossy_vp8_chunk.len()).unwrap();
        extended_vp8x.extend_from_slice(b"RIFF");
        extended_vp8x.extend_from_slice(&ext_riff_len.to_le_bytes());
        extended_vp8x.extend_from_slice(b"WEBPVP8X");
        extended_vp8x.extend_from_slice(&12u32.to_le_bytes());
        extended_vp8x.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0]);
        extended_vp8x.extend_from_slice(&lossy_vp8_chunk);
        assert_eq!(
            preflight_encoded_image(&extended_vp8x),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        assert!(
            super::decode_portable_webp_rgba(
                &extended_vp8x,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                None,
            )
            .is_some()
        );
        assert_eq!(
            validate_encoded_image(&extended_vp8x).is_some(),
            decode_image_rgba(&extended_vp8x).is_some()
        );

        // 13. JPEG with inter-segment padding (`0x00` or `0xFF 0x00`) before marker
        //     segments remains consistent between strict admission and runtime decode.
        let stream = include_str!(
            "../../../fixtures/renderer/streams/riv/clipping_and_draw_order.rive-stream"
        );
        let base_jpeg = stream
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
        let find_jpeg_segment_marker = |jpeg: &[u8], target: u8| -> Option<usize> {
            let mut off = 2usize;
            while off + 4 <= jpeg.len() {
                assert_eq!(jpeg[off], 0xff);
                let marker = jpeg[off + 1];
                if marker == target {
                    return Some(off);
                }
                let seg_len = u16::from_be_bytes([jpeg[off + 2], jpeg[off + 3]]) as usize;
                off += 2 + seg_len;
            }
            None
        };
        for (marker, padding) in [
            (0xdbu8, &[0x00][..]), // bare 0x00 before DQT
            (0xdau8, &[0xff][..]), // 0xFF fill byte before SOS
        ] {
            let mut padded_jpeg = base_jpeg.clone();
            let pos = find_jpeg_segment_marker(&padded_jpeg, marker).expect("target marker");
            padded_jpeg.splice(pos..pos, padding.iter().copied());
            assert_eq!(
                validate_encoded_image(&padded_jpeg),
                Some(DecodedImageDimensions {
                    width: 278,
                    height: 278,
                })
            );
            let decoded_padded = decode_image_rgba(&padded_jpeg).expect("padded JPEG decodes");
            assert_eq!((decoded_padded.width, decoded_padded.height), (278, 278));
        }
        // `0xFF 0x00` inter-segment padding is skipped by `is_complete_jpeg_container`
        // (matching `jpeg-decoder::read_marker`) so admission and runtime decode always agree
        // across both portable and Apple ImageIO backends.
        let mut ff00_padded_jpeg = base_jpeg.clone();
        let sos_pos = find_jpeg_segment_marker(&ff00_padded_jpeg, 0xda).expect("SOS marker");
        ff00_padded_jpeg.splice(sos_pos..sos_pos, [0xff, 0x00]);
        #[cfg(target_vendor = "apple")]
        assert!(
            super::is_complete_jpeg_container(&ff00_padded_jpeg),
            "JPEG container scanner must skip 0xFF 0x00 padding between marker segments"
        );
        assert_eq!(
            validate_encoded_image(&ff00_padded_jpeg).is_some(),
            decode_image_rgba(&ff00_padded_jpeg).is_some(),
            "admission and runtime decode must agree on 0xFF 0x00 inter-segment padding"
        );
        #[cfg(not(target_vendor = "apple"))]
        {
            assert_eq!(
                validate_encoded_image(&ff00_padded_jpeg),
                Some(DecodedImageDimensions {
                    width: 278,
                    height: 278,
                })
            );
            let decoded_ff00 =
                decode_image_rgba(&ff00_padded_jpeg).expect("non-Apple 0xFF 0x00 JPEG decodes");
            assert_eq!((decoded_ff00.width, decoded_ff00.height), (278, 278));
        }

        // JPEG with EOI immediately after the SOS header (zero entropy scan bytes)
        // must be rejected on every platform in both strict admission and runtime decode.
        let mut empty_sos_jpeg = base_jpeg;
        let sos_pos = find_jpeg_segment_marker(&empty_sos_jpeg, 0xda).expect("SOS");
        let sos_len =
            u16::from_be_bytes([empty_sos_jpeg[sos_pos + 2], empty_sos_jpeg[sos_pos + 3]]) as usize;
        empty_sos_jpeg.truncate(sos_pos + 2 + sos_len);
        empty_sos_jpeg.extend_from_slice(&[0xff, 0xd9]);
        assert_eq!(validate_encoded_image(&empty_sos_jpeg), None);
        assert_eq!(decode_image_rgba(&empty_sos_jpeg), None);

        // PNG with a 32 MiB + 8 byte `eXIf` chunk exceeds `png::Decoder`'s 64 MiB
        // metadata+row budget when `raw_bytes` doubles to 64 MiB; strict admission
        // must reject it so admitted PNGs always remain decodable by the portable
        // runtime decoder.
        let mut big_exif_ihdr = Vec::new();
        big_exif_ihdr.extend_from_slice(&256u32.to_be_bytes());
        big_exif_ihdr.extend_from_slice(&100u32.to_be_bytes());
        big_exif_ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut big_exif_raw = Vec::with_capacity(100 * (1 + 256 * 4));
        for _ in 0..100 {
            big_exif_raw.push(0);
            big_exif_raw.extend(std::iter::repeat_n(0x80u8, 256 * 4));
        }
        let big_exif_idat = test_zlib_stored(&big_exif_raw);
        let big_exif_payload = vec![0u8; 32 * 1024 * 1024 + 8];
        let mut big_exif_png =
            Vec::with_capacity(big_exif_payload.len() + big_exif_idat.len() + 64);
        big_exif_png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let push_chunk = |out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]| {
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            out.extend_from_slice(tag);
            out.extend_from_slice(payload);
            let mut crc_in = Vec::with_capacity(4 + payload.len());
            crc_in.extend_from_slice(tag);
            crc_in.extend_from_slice(payload);
            out.extend_from_slice(&test_png_crc32(&crc_in).to_be_bytes());
        };
        push_chunk(&mut big_exif_png, b"IHDR", &big_exif_ihdr);
        push_chunk(&mut big_exif_png, b"eXIf", &big_exif_payload);
        push_chunk(&mut big_exif_png, b"IDAT", &big_exif_idat);
        push_chunk(&mut big_exif_png, b"IEND", &[]);
        assert_eq!(validate_encoded_image(&big_exif_png), None);
        assert_eq!(
            super::decode_portable_png_rgba(
                &big_exif_png,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                None,
            ),
            None
        );

        // PNG with only 50 of 100 compressed rows and valid chunk CRCs through IEND
        // must always be rejected by strict admission on all platforms.
        let mut half_rows_raw = Vec::with_capacity(50 * (1 + 256 * 4));
        for _ in 0..50 {
            half_rows_raw.push(0);
            half_rows_raw.extend(std::iter::repeat_n(0xffu8, 256 * 4));
        }
        let half_rows_png = make_raw_png(256, 100, false, &half_rows_raw);
        assert_eq!(validate_encoded_image(&half_rows_png), None);

        // Valid PNG split across many 64-byte IDAT chunks spanning >64 KiB decompressed
        // exercises the sliding-window compaction path without regression.
        let mut small_idat_png = Vec::new();
        small_idat_png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        push_chunk(&mut small_idat_png, b"IHDR", &big_exif_ihdr);
        for chunk in big_exif_idat.chunks(64) {
            push_chunk(&mut small_idat_png, b"IDAT", chunk);
        }
        push_chunk(&mut small_idat_png, b"IEND", &[]);
        assert_eq!(
            validate_encoded_image(&small_idat_png),
            Some(DecodedImageDimensions {
                width: 256,
                height: 100,
            })
        );
        let decoded_small_idat =
            decode_image_rgba(&small_idat_png).expect("small-IDAT PNG decodes");
        assert_eq!(
            (decoded_small_idat.width, decoded_small_idat.height),
            (256, 100)
        );

        // Valid VP8X WebP with trailing bytes outside the RIFF extent (e.g. an
        // incomplete ICCP header after `riff_end`) must be inspected identically
        // across preflight, strict admission, and runtime decode on all platforms.
        let mut vp8x_trailing_garbage = static_alph_vp8_exif.clone();
        vp8x_trailing_garbage.extend_from_slice(b"ICCP\x34\x00\x00\x00\x00\x00");
        assert_eq!(
            preflight_encoded_image(&vp8x_trailing_garbage),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        assert_eq!(
            validate_encoded_image(&vp8x_trailing_garbage),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        let decoded_trailing =
            decode_image_rgba(&vp8x_trailing_garbage).expect("VP8X with trailing bytes decodes");
        assert_eq!((decoded_trailing.width, decoded_trailing.height), (2, 2));
    }

    fn test_png_crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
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
        // Exact budget succeeds; straight-alpha RGB channels are preserved verbatim
        // on macOS / portable decoders, while iOS ImageIO premultiplies PNGs and
        // `decode_apple_straight_image_rgba` unpremultiplies back to straight RGBA8
        // (zeroing `alpha == 0` RGB and rounding `0 < alpha < 255` within 1 LSB).
        let decoded =
            super::decode_straight_rgba_with_limit(&encoded, 8).expect("straight-alpha PNG decode");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        #[cfg(not(target_os = "ios"))]
        assert_eq!(decoded.pixels, [240, 120, 60, 128, 128, 128, 255, 0]);
        #[cfg(target_os = "ios")]
        assert_eq!(decoded.pixels, [239, 120, 60, 128, 0, 0, 0, 0]);

        // Verify straight-alpha parity across RGB, Grayscale, GrayscaleAlpha, Indexed+tRNS,
        // opaque Indexed, and 16-bit RGBA PNGs.
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("rgb8", {
                let mut buf = Vec::new();
                let mut enc = png::Encoder::new(&mut buf, 2, 1);
                enc.set_color(png::ColorType::Rgb);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&[10, 20, 30, 200, 150, 100])
                    .unwrap();
                buf
            }),
            ("gray8", {
                let mut buf = Vec::new();
                let mut enc = png::Encoder::new(&mut buf, 2, 1);
                enc.set_color(png::ColorType::Grayscale);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&[42, 210])
                    .unwrap();
                buf
            }),
            ("gray_alpha8", {
                let mut buf = Vec::new();
                let mut enc = png::Encoder::new(&mut buf, 2, 1);
                enc.set_color(png::ColorType::GrayscaleAlpha);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&[90, 0, 180, 128])
                    .unwrap();
                buf
            }),
            ("indexed_trns", {
                let mut buf = Vec::new();
                let mut enc = png::Encoder::new(&mut buf, 2, 1);
                enc.set_color(png::ColorType::Indexed);
                enc.set_depth(png::BitDepth::Eight);
                enc.set_palette(vec![200, 100, 50, 10, 20, 30]);
                enc.set_trns(vec![0, 128]);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&[0, 1])
                    .unwrap();
                buf
            }),
            ("indexed_opaque", {
                let mut buf = Vec::new();
                let mut enc = png::Encoder::new(&mut buf, 2, 1);
                enc.set_color(png::ColorType::Indexed);
                enc.set_depth(png::BitDepth::Eight);
                enc.set_palette(vec![12, 34, 56, 200, 150, 100]);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&[0, 1])
                    .unwrap();
                buf
            }),
            ("rgba16", {
                let mut buf = Vec::new();
                let mut enc = png::Encoder::new(&mut buf, 1, 1);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Sixteen);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&[0xab, 0x12, 0xcd, 0x34, 0xef, 0x56, 0x80, 0x00])
                    .unwrap();
                buf
            }),
        ];
        for (name, bytes) in cases {
            let expected = super::decode_portable_straight_png_rgba(&bytes, 1024)
                .unwrap_or_else(|| panic!("portable straight decode failed for {name}"));
            let actual = super::decode_straight_rgba_with_limit(&bytes, 1024)
                .unwrap_or_else(|| panic!("straight decode failed for {name}"));
            #[cfg(not(target_os = "ios"))]
            assert_eq!(
                (actual.width, actual.height, actual.pixels),
                expected,
                "straight-alpha PNG mismatch for {name}"
            );
            #[cfg(target_os = "ios")]
            {
                assert_eq!((actual.width, actual.height), (expected.0, expected.1));
                assert_eq!(actual.pixels.len(), expected.2.len());
                for (px_idx, (act, exp)) in actual
                    .pixels
                    .chunks_exact(4)
                    .zip(expected.2.chunks_exact(4))
                    .enumerate()
                {
                    assert_eq!(
                        act[3], exp[3],
                        "alpha mismatch for {name} pixel {px_idx}: actual={act:?} expected={exp:?}"
                    );
                    if exp[3] == 255 {
                        assert_eq!(
                            act, exp,
                            "opaque RGB must match losslessly on iOS for {name} pixel {px_idx}"
                        );
                    } else if exp[3] == 0 {
                        // Depending on PNG color type (e.g. GrayscaleAlpha vs RGBA8 / Indexed+tRNS),
                        // iOS ImageIO either preserves straight RGB or premultiplies it to zero.
                        assert!(
                            act == exp || act == [0, 0, 0, 0],
                            "iOS alpha=0 pixel must preserve straight RGB or decode to transparent black for {name} pixel {px_idx}: actual={act:?} expected={exp:?}"
                        );
                    } else {
                        for c in 0..3 {
                            assert!(
                                act[c].abs_diff(exp[c]) <= 1,
                                "unpremultiplied channel {c} out of 1-LSB bound for {name} pixel {px_idx}: actual={act:?} expected={exp:?}"
                            );
                        }
                    }
                }
            }
        }

        // Corrupt IDAT payload byte must be rejected rather than returning corrupted pixels.
        let mut corrupt_idat = encoded.clone();
        if let Some(idat_pos) = corrupt_idat.windows(4).position(|w| w == b"IDAT") {
            let payload_idx = idat_pos + 6;
            corrupt_idat[payload_idx] ^= 0x55;
            assert_eq!(
                super::decode_straight_rgba_with_limit(&corrupt_idat, 1024),
                None
            );
        }

        // APNG with a separate default image must decode the static default image.
        let mut apng = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut apng, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_animated(1, 0).expect("apng animation");
            enc.set_sep_def_img(true).expect("separate default image");
            let mut writer = enc.write_header().expect("apng header");
            writer
                .write_image_data(&[42, 77, 93, 127])
                .expect("default image");
            writer
                .write_image_data(&[22, 120, 100, 30])
                .expect("frame 0");
        }
        let apng_decoded =
            super::decode_straight_rgba_with_limit(&apng, 1024).expect("apng straight decode");
        #[cfg(not(target_os = "ios"))]
        assert_eq!(apng_decoded.pixels, [42, 77, 93, 127]);
        #[cfg(target_os = "ios")]
        {
            assert_eq!(apng_decoded.pixels[3], 127);
            for (c, expected_c) in [42u8, 77, 93].into_iter().enumerate() {
                assert!(
                    apng_decoded.pixels[c].abs_diff(expected_c) <= 1,
                    "iOS APNG unpremultiplied channel {c} mismatch: actual={:?}",
                    apng_decoded.pixels
                );
            }
        }

        // Lossless SOF3 JPEG with 10-bit precision must pass header preflight.
        let sof3_10bit_jpeg = [
            0xff, 0xd8, // SOI
            0xff, 0xc3, // SOF3 (lossless)
            0x00, 0x0b, // length = 11 (8 + 3 * 1)
            0x0a, // 10-bit precision
            0x00, 0x04, // height = 4
            0x00, 0x08, // width = 8
            0x01, // 1 component
            0x01, 0x11, 0x00, // component descriptor
            0xff, 0xd9, // EOI
        ];
        assert_eq!(
            preflight_encoded_image(&sof3_10bit_jpeg),
            Some(DecodedImageDimensions {
                width: 8,
                height: 4,
            })
        );

        // Profiled JPEG (embedded ICC profile) must preserve untransformed raw channels in
        // `decode_straight_rgba_with_limit` — identical bit-for-bit to the same JPEG with its
        // APP2 ICC_PROFILE segment removed (unlike color-managed `decode_image_rgba`).
        let stream = include_str!(
            "../../../fixtures/renderer/streams/riv/clipping_and_draw_order.rive-stream"
        );
        let corpus_jpeg = stream
            .lines()
            .find_map(|line| line.strip_prefix("decodeImage "))
            .and_then(|line| line.split_once("data="))
            .map(|(_, hex)| {
                hex.as_bytes()
                    .chunks_exact(2)
                    .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                    .collect::<Vec<_>>()
            })
            .expect("profiled corpus JPEG");
        let mut stripped_jpeg = Vec::with_capacity(corpus_jpeg.len());
        stripped_jpeg.extend_from_slice(&corpus_jpeg[..2]);
        let mut jpos = 2usize;
        let mut removed_icc = false;
        while jpos < corpus_jpeg.len() {
            assert_eq!(corpus_jpeg[jpos], 0xff);
            let marker = corpus_jpeg[jpos + 1];
            if marker == 0xda {
                stripped_jpeg.extend_from_slice(&corpus_jpeg[jpos..]);
                break;
            }
            let seg_len =
                u16::from_be_bytes([corpus_jpeg[jpos + 2], corpus_jpeg[jpos + 3]]) as usize;
            let seg_end = jpos + 2 + seg_len;
            if marker == 0xe2 && corpus_jpeg[jpos + 4..seg_end].starts_with(b"ICC_PROFILE\0") {
                removed_icc = true;
            } else {
                stripped_jpeg.extend_from_slice(&corpus_jpeg[jpos..seg_end]);
            }
            jpos = seg_end;
        }
        assert!(
            removed_icc,
            "corpus JPEG fixture must carry an ICC_PROFILE segment"
        );

        let profiled_straight = super::decode_straight_rgba_with_limit(&corpus_jpeg, 1024 * 1024)
            .expect("straight profiled JPEG decode");
        let stripped_straight = super::decode_straight_rgba_with_limit(&stripped_jpeg, 1024 * 1024)
            .expect("straight unprofiled JPEG decode");
        assert_eq!(
            profiled_straight, stripped_straight,
            "straight JPEG decode must ignore embedded ICC profiles and match unprofiled samples bit-for-bit"
        );
    }

    #[test]
    fn decodes_webp_straight_alpha_without_premultiplication_and_enforces_limit() {
        // 2x1 straight-alpha lossless WebP: pixel 0 has alpha=128, pixel 1 has alpha=0 with non-zero RGB.
        let straight_pixels = [240u8, 120, 60, 128, 128, 128, 255, 0];
        let mut lossless_rgba = Vec::new();
        image_webp::WebPEncoder::new(&mut lossless_rgba)
            .encode(&straight_pixels, 2, 1, image_webp::ColorType::Rgba8)
            .expect("lossless RGBA WebP encodes");

        assert_eq!(
            super::peek_encoded_image_dimensions(&lossless_rgba),
            Some(DecodedImageDimensions {
                width: 2,
                height: 1,
            })
        );
        // Tight budget rejects 8-byte decoded image when limit is 7.
        assert_eq!(
            super::decode_straight_rgba_with_limit(&lossless_rgba, 7),
            None
        );
        assert_eq!(
            super::decode_portable_straight_webp_rgba(&lossless_rgba, 7),
            None
        );

        let portable = super::decode_portable_straight_webp_rgba(&lossless_rgba, 8)
            .expect("portable straight-alpha WebP decode");
        assert_eq!((portable.0, portable.1), (2, 1));
        assert_eq!(portable.2, straight_pixels);

        let decoded = super::decode_straight_rgba_with_limit(&lossless_rgba, 8)
            .expect("platform straight-alpha WebP decode");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(decoded.pixels, straight_pixels);

        // RFC 9649 §3: VP8L `alpha_is_used` (bit 4 of byte 24) is only a hint;
        // clearing it on a transparent VP8L must still preserve exact RGBA pixels!
        let mut lossless_rgba_hint_cleared = lossless_rgba.clone();
        lossless_rgba_hint_cleared[24] &= !0x10;
        let portable_hint_cleared =
            super::decode_portable_straight_webp_rgba(&lossless_rgba_hint_cleared, 8)
                .expect("portable VP8L decode with alpha_is_used cleared");
        assert_eq!(portable_hint_cleared.2, straight_pixels);
        let platform_hint_cleared =
            super::decode_straight_rgba_with_limit(&lossless_rgba_hint_cleared, 8)
                .expect("platform VP8L decode with alpha_is_used cleared");
        assert_eq!(platform_hint_cleared.pixels, straight_pixels);

        // Static VP8X + transparent VP8L with VP8X alpha flag cleared must also preserve alpha.
        let vp8l_hint_cleared_chunk = &lossless_rgba_hint_cleared[12..];
        let vp8l_hc_pad = vp8l_hint_cleared_chunk.len() & 1;
        let vp8x_hc_body =
            u32::try_from(4 + 18 + vp8l_hint_cleared_chunk.len() + vp8l_hc_pad).unwrap();
        let mut vp8x_hint_cleared = Vec::new();
        vp8x_hint_cleared.extend_from_slice(b"RIFF");
        vp8x_hint_cleared.extend_from_slice(&vp8x_hc_body.to_le_bytes());
        vp8x_hint_cleared.extend_from_slice(b"WEBPVP8X");
        vp8x_hint_cleared.extend_from_slice(&10u32.to_le_bytes());
        vp8x_hint_cleared.extend_from_slice(&[0x00, 0, 0, 0, 1, 0, 0, 0, 0, 0]); // alpha flag clear, 2x1
        vp8x_hint_cleared.extend_from_slice(vp8l_hint_cleared_chunk);
        if vp8l_hc_pad == 1 {
            vp8x_hint_cleared.push(0);
        }
        let vp8x_hc_portable = super::decode_portable_straight_webp_rgba(&vp8x_hint_cleared, 8)
            .expect("portable VP8X+VP8L decode with alpha flags cleared");
        assert_eq!(vp8x_hc_portable.2, straight_pixels);
        let vp8x_hc_platform = super::decode_straight_rgba_with_limit(&vp8x_hint_cleared, 8)
            .expect("platform VP8X+VP8L decode with alpha flags cleared");
        assert_eq!(vp8x_hc_platform.pixels, straight_pixels);

        // Opaque RGB lossless WebP expands alpha to 255.
        let mut lossless_rgb = Vec::new();
        image_webp::WebPEncoder::new(&mut lossless_rgb)
            .encode(&[10, 20, 30, 200, 150, 100], 2, 1, image_webp::ColorType::Rgb8)
            .expect("lossless RGB WebP encodes");
        let expected_rgb = [10, 20, 30, 255, 200, 150, 100, 255];
        let portable_rgb = super::decode_portable_straight_webp_rgba(&lossless_rgb, 8)
            .expect("portable RGB WebP decode");
        assert_eq!(portable_rgb.2, expected_rgb);
        let platform_rgb = super::decode_straight_rgba_with_limit(&lossless_rgb, 8)
            .expect("platform RGB WebP decode");
        assert_eq!(platform_rgb.pixels, expected_rgb);

        // Lossy 2x2 VP8 WebP decodes cleanly with opaque alpha = 255.
        let lossy = [
            0x52, 0x49, 0x46, 0x46, 0x3c, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
            0x38, 0x20, 0x30, 0x00, 0x00, 0x00, 0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x02, 0x00,
            0x02, 0x00, 0x02, 0x00, 0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8, 0x00, 0x03,
            0xb0, 0x00, 0xfe, 0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8, 0xd7, 0xff,
            0x20, 0x3f, 0xe4, 0x07, 0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
        ];
        assert_eq!(
            super::peek_encoded_image_dimensions(&lossy),
            Some(DecodedImageDimensions {
                width: 2,
                height: 2,
            })
        );
        assert_eq!(super::decode_straight_rgba_with_limit(&lossy, 15), None);
        let lossy_decoded =
            super::decode_straight_rgba_with_limit(&lossy, 16).expect("lossy WebP straight decode");
        assert_eq!((lossy_decoded.width, lossy_decoded.height), (2, 2));
        assert!(lossy_decoded.pixels.chunks_exact(4).all(|px| px[3] == 255));
        let lossy_portable = super::decode_portable_straight_webp_rgba(&lossy, 16)
            .expect("portable lossy WebP straight decode");
        assert_eq!((lossy_portable.0, lossy_portable.1), (2, 2));
        assert!(lossy_portable.2.chunks_exact(4).all(|px| px[3] == 255));

        // Extended VP8X + ALPH (uncompressed straight alpha) + lossy VP8 decodes straight RGBA
        // with exact alpha values (including alpha=0 and alpha=128) on both portable and Apple.
        let vp8_chunk = &lossy[12..];
        let alph_payload = [0x00u8, 0, 128, 200, 255]; // flags=0 (uncompressed, no filter), 4 alpha bytes
        let mut vp8x_alph = Vec::new();
        let vp8x_alph_body_len = u32::try_from(4 + 18 + 8 + alph_payload.len() + 1 + vp8_chunk.len()).unwrap();
        vp8x_alph.extend_from_slice(b"RIFF");
        vp8x_alph.extend_from_slice(&vp8x_alph_body_len.to_le_bytes());
        vp8x_alph.extend_from_slice(b"WEBPVP8X");
        vp8x_alph.extend_from_slice(&10u32.to_le_bytes());
        vp8x_alph.extend_from_slice(&[0x10, 0, 0, 0, 1, 0, 0, 1, 0, 0]); // alpha flag, 2x2
        vp8x_alph.extend_from_slice(b"ALPH");
        vp8x_alph.extend_from_slice(&(alph_payload.len() as u32).to_le_bytes());
        vp8x_alph.extend_from_slice(&alph_payload);
        vp8x_alph.push(0); // odd-size RIFF chunk pad byte
        vp8x_alph.extend_from_slice(vp8_chunk);
        let vp8x_alph_portable = super::decode_portable_straight_webp_rgba(&vp8x_alph, 16)
            .expect("portable VP8X+ALPH+VP8 straight decode");
        let vp8x_alph_platform = super::decode_straight_rgba_with_limit(&vp8x_alph, 16)
            .expect("platform VP8X+ALPH+VP8 straight decode");
        assert_eq!((vp8x_alph_platform.width, vp8x_alph_platform.height), (2, 2));
        let portable_alphas: Vec<u8> = vp8x_alph_portable.2.chunks_exact(4).map(|p| p[3]).collect();
        let platform_alphas: Vec<u8> = vp8x_alph_platform.pixels.chunks_exact(4).map(|p| p[3]).collect();
        assert_eq!(portable_alphas, vec![0, 128, 200, 255]);
        assert_eq!(platform_alphas, vec![0, 128, 200, 255]);
        // Non-zero RGB on the alpha=0 pixel must NOT be zeroed by premultiplication.
        assert_eq!(
            &vp8x_alph_platform.pixels[0..3],
            &lossy_decoded.pixels[0..3],
            "VP8X+ALPH straight decode must not premultiply alpha=0 pixel RGB"
        );

        // Extended VP8X + ICCP + VP8L preserves raw untransformed straight RGBA samples.
        let vp8l_chunk = &lossless_rgba[12..];
        let stream = nux_render_stream::RenderStream::parse(include_str!(
            "../../../fixtures/renderer/streams/gm/image_aa_border.rive-stream"
        ))
        .expect("ICC stream");
        let icc_png = stream
            .resources
            .iter()
            .find_map(|resource| match resource {
                nux_render_stream::Resource::Image { data, .. } => Some(data.as_slice()),
                _ => None,
            })
            .expect("ICC PNG");
        let icc_profile = png::Decoder::new(std::io::Cursor::new(icc_png))
            .read_info()
            .expect("ICC PNG header")
            .info()
            .icc_profile
            .as_ref()
            .expect("ICC profile")
            .as_ref()
            .to_vec();
        let iccp_pad = icc_profile.len() & 1;
        let vp8l_pad = vp8l_chunk.len() & 1;
        let mut vp8x_iccp = Vec::new();
        let vp8x_iccp_body_len = u32::try_from(
            4 + 18 + 8 + icc_profile.len() + iccp_pad + vp8l_chunk.len() + vp8l_pad,
        )
        .unwrap();
        vp8x_iccp.extend_from_slice(b"RIFF");
        vp8x_iccp.extend_from_slice(&vp8x_iccp_body_len.to_le_bytes());
        vp8x_iccp.extend_from_slice(b"WEBPVP8X");
        vp8x_iccp.extend_from_slice(&10u32.to_le_bytes());
        vp8x_iccp.extend_from_slice(&[0x30, 0, 0, 0, 1, 0, 0, 0, 0, 0]); // ICC + alpha, 2x1
        vp8x_iccp.extend_from_slice(b"ICCP");
        vp8x_iccp.extend_from_slice(&(icc_profile.len() as u32).to_le_bytes());
        vp8x_iccp.extend_from_slice(&icc_profile);
        if iccp_pad == 1 {
            vp8x_iccp.push(0);
        }
        vp8x_iccp.extend_from_slice(vp8l_chunk);
        if vp8l_pad == 1 {
            vp8x_iccp.push(0);
        }
        let profiled_platform = super::decode_straight_rgba_with_limit(&vp8x_iccp, 8)
            .expect("profiled VP8X+ICCP straight decode");
        assert_eq!(
            profiled_platform.pixels, straight_pixels,
            "straight WebP decode must ignore embedded ICC profiles and preserve raw channels"
        );
        let profiled_portable = super::decode_portable_straight_webp_rgba(&vp8x_iccp, 8)
            .expect("portable profiled VP8X+ICCP straight decode");
        assert_eq!(profiled_portable.2, straight_pixels);

        // Trailing GLB 4-byte alignment padding after RIFF extent is ignored cleanly.
        let mut padded_webp = lossless_rgba.clone();
        padded_webp.extend_from_slice(&[0, 0, 0]);
        let padded_decoded = super::decode_straight_rgba_with_limit(&padded_webp, 8)
            .expect("padded WebP straight decode");
        assert_eq!(padded_decoded.pixels, straight_pixels);

        // Corrupt/truncated WebP fails closed without panic.
        let mut truncated = lossless_rgba.clone();
        truncated.truncate(truncated.len() / 2);
        assert_eq!(super::decode_straight_rgba_with_limit(&truncated, 1024), None);
        assert_eq!(
            super::decode_portable_straight_webp_rgba(&truncated, 1024),
            None
        );

        // Valid RIFF+VP8L header with corrupt bitstream bytes fails closed in portable decode
        // and strict admission validation (and never panics on Apple ImageIO).
        let mut corrupt_vp8l = Vec::new();
        corrupt_vp8l.extend_from_slice(b"RIFF");
        corrupt_vp8l.extend_from_slice(&20u32.to_le_bytes()); // 4 + 8 + 8
        corrupt_vp8l.extend_from_slice(b"WEBPVP8L");
        corrupt_vp8l.extend_from_slice(&8u32.to_le_bytes());
        corrupt_vp8l.extend_from_slice(&[0x2f, 0x01, 0x00, 0x00, 0x10]); // 2x1 with alpha flag
        corrupt_vp8l.extend_from_slice(&[0xff, 0xff, 0xff]); // invalid bitstream
        assert_eq!(
            super::decode_portable_straight_webp_rgba(&corrupt_vp8l, 1024),
            None
        );
        assert_eq!(validate_encoded_image(&corrupt_vp8l), None);
        if let Some(apple_res) = super::decode_straight_rgba_with_limit(&corrupt_vp8l, 1024) {
            assert_eq!((apple_res.width, apple_res.height), (2, 1));
            assert_eq!(apple_res.pixels.len(), 8);
        }

        // Header-only 5-byte VP8L (no bitstream), VP8X without image chunk, and VP8X with
        // mismatched inner frame dimensions fail closed on BOTH portable and Apple paths.
        let header_only_vp8l: &[u8] = &[
            b'R', b'I', b'F', b'F', 18, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L',
            5, 0, 0, 0, 0x2f, 0x01, 0x00, 0x00, 0x10, 0x00,
        ];
        let vp8x_no_image: &[u8] = &[
            b'R', b'I', b'F', b'F', 22, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'X',
            10, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0,
        ];
        // VP8X claims 1x1 canvas, inner VP8 claims 2x2.
        let mut vp8x_mismatch = Vec::new();
        let mismatch_body = u32::try_from(4 + 18 + vp8_chunk.len()).unwrap();
        vp8x_mismatch.extend_from_slice(b"RIFF");
        vp8x_mismatch.extend_from_slice(&mismatch_body.to_le_bytes());
        vp8x_mismatch.extend_from_slice(b"WEBPVP8X");
        vp8x_mismatch.extend_from_slice(&10u32.to_le_bytes());
        vp8x_mismatch.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // 1x1 canvas
        vp8x_mismatch.extend_from_slice(vp8_chunk); // 2x2 inner VP8
        for bad in [header_only_vp8l, vp8x_no_image, vp8x_mismatch.as_slice()] {
            assert_eq!(super::decode_straight_rgba_with_limit(bad, 1024), None);
            assert_eq!(
                super::decode_portable_straight_webp_rgba(bad, 1024),
                None
            );
        }

        // Animated VP8X WebP (with required ANIM + ANMF chunks) decodes first frame
        // cleanly on both portable and platform paths.
        let anmf_payload_len = 16 + vp8_chunk.len();
        let anmf_pad = anmf_payload_len & 1;
        let anim_body = u32::try_from(4 + 18 + 14 + 8 + anmf_payload_len + anmf_pad).unwrap();
        let mut anim_webp = Vec::new();
        anim_webp.extend_from_slice(b"RIFF");
        anim_webp.extend_from_slice(&anim_body.to_le_bytes());
        anim_webp.extend_from_slice(b"WEBPVP8X");
        anim_webp.extend_from_slice(&10u32.to_le_bytes());
        anim_webp.extend_from_slice(&[0x02, 0, 0, 0, 1, 0, 0, 1, 0, 0]); // anim, 2x2
        anim_webp.extend_from_slice(b"ANIM");
        anim_webp.extend_from_slice(&6u32.to_le_bytes());
        anim_webp.extend_from_slice(&[0, 0, 0, 0, 0, 0]); // bg_color=0, loop_count=0
        anim_webp.extend_from_slice(b"ANMF");
        anim_webp.extend_from_slice(&(anmf_payload_len as u32).to_le_bytes());
        anim_webp.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 10, 0, 0, 0]);
        anim_webp.extend_from_slice(vp8_chunk);
        if anmf_pad == 1 {
            anim_webp.push(0);
        }
        let anim_platform = super::decode_straight_rgba_with_limit(&anim_webp, 16)
            .expect("animated WebP platform straight decode");
        assert_eq!((anim_platform.width, anim_platform.height), (2, 2));
        let anim_portable = super::decode_portable_straight_webp_rgba(&anim_webp, 16)
            .expect("animated WebP portable straight decode");
        assert_eq!((anim_portable.0, anim_portable.1), (2, 2));

        // Oversized WebP header peeks dimensions cleanly and rejects decoding.
        let mut bomb = lossless_rgba.clone();
        let vp8l_hdr = bomb
            .windows(4)
            .position(|w| w == b"VP8L")
            .expect("VP8L chunk")
            + 9;
        let dim = PIXEL_BOMB_DIMENSION - 1;
        bomb[vp8l_hdr..vp8l_hdr + 4].copy_from_slice(&((dim << 14) | dim).to_le_bytes());
        assert_eq!(
            super::peek_encoded_image_dimensions(&bomb),
            Some(DecodedImageDimensions {
                width: PIXEL_BOMB_DIMENSION,
                height: PIXEL_BOMB_DIMENSION,
            })
        );
        assert_eq!(
            super::decode_straight_rgba_with_limit(&bomb, super::MAX_DECODED_IMAGE_BYTES),
            None
        );
        assert_eq!(
            super::decode_portable_straight_webp_rgba(&bomb, super::MAX_DECODED_IMAGE_BYTES),
            None
        );
    }

    #[test]
    fn decodes_indexed_png_with_and_without_trns_alpha_matching_portable_decoder() {
        // Indexed PNG with tRNS palette transparency: transparent, semi-transparent, opaque.
        let mut with_trns = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut with_trns, 3, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(vec![
                200, 100, 50, // index 0 -> alpha 0
                240, 120, 60, // index 1 -> alpha 128
                10, 20, 30, // index 2 -> alpha 255
            ]);
            encoder.set_trns(vec![0, 128, 255]);
            encoder
                .write_header()
                .expect("indexed PNG header")
                .write_image_data(&[0, 1, 2])
                .expect("indexed PNG data");
        }
        let decoded = decode_image_rgba(&with_trns).expect("indexed tRNS PNG decode");
        assert_eq!((decoded.width, decoded.height), (3, 1));
        let portable =
            super::decode_portable_png_rgba(&with_trns, Some(super::MAX_DECODED_IMAGE_BYTES), None)
                .expect("portable indexed tRNS PNG decode");
        assert_eq!((portable.0, portable.1), (3, 1));
        assert_eq!(
            decoded.pixels,
            [0, 0, 0, 0, 120, 60, 30, 128, 10, 20, 30, 255]
        );
        assert_eq!(decoded.pixels, portable.2);

        // Opaque indexed PNG without tRNS chunk.
        let mut opaque_indexed = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut opaque_indexed, 2, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(vec![12, 34, 56, 200, 150, 100]);
            encoder
                .write_header()
                .expect("opaque indexed PNG header")
                .write_image_data(&[0, 1])
                .expect("opaque indexed PNG data");
        }
        let decoded = decode_image_rgba(&opaque_indexed).expect("opaque indexed PNG decode");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        let portable = super::decode_portable_png_rgba(
            &opaque_indexed,
            Some(super::MAX_DECODED_IMAGE_BYTES),
            None,
        )
        .expect("portable opaque indexed PNG decode");
        assert_eq!(decoded.pixels, [12, 34, 56, 255, 200, 150, 100, 255]);
        assert_eq!(decoded.pixels, portable.2);
    }

    #[test]
    fn portable_single_pass_decoders_enforce_policy_and_match_canonical_output() {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("PNG header")
                .write_image_data(&[240, 120, 60, 128, 10, 20, 30, 255])
                .expect("PNG data");
        }
        let mut webp_bytes = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_bytes)
            .encode(
                &[240, 120, 60, 128, 10, 20, 30, 255],
                2,
                1,
                image_webp::ColorType::Rgba8,
            )
            .expect("WebP encodes");

        let tight_dim_policy = ImageAdmissionPolicy {
            max_encoded_bytes: usize::MAX,
            max_dimension: 1,
            max_decoded_bytes: usize::MAX,
        };
        let tight_bytes_policy = ImageAdmissionPolicy {
            max_encoded_bytes: usize::MAX,
            max_dimension: u32::MAX,
            max_decoded_bytes: 7,
        };

        // PNG portable single-pass policy enforcement + output parity.
        assert_eq!(
            super::decode_portable_png_rgba(
                &png_bytes,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                Some(tight_dim_policy),
            ),
            None
        );
        assert_eq!(
            super::decode_portable_png_rgba(
                &png_bytes,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                Some(tight_bytes_policy),
            ),
            None
        );
        let portable_png = super::decode_portable_png_rgba(
            &png_bytes,
            Some(super::MAX_DECODED_IMAGE_BYTES),
            Some(ImageAdmissionPolicy::BASELINE),
        )
        .expect("portable PNG");
        assert_eq!(
            portable_png,
            (2, 1, vec![120, 60, 30, 128, 10, 20, 30, 255])
        );

        // WebP portable single-pass policy enforcement + output parity.
        assert_eq!(
            super::decode_portable_webp_rgba(
                &webp_bytes,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                Some(tight_dim_policy),
            ),
            None
        );
        assert_eq!(
            super::decode_portable_webp_rgba(
                &webp_bytes,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                Some(tight_bytes_policy),
            ),
            None
        );
        let portable_webp = super::decode_portable_webp_rgba(
            &webp_bytes,
            Some(super::MAX_DECODED_IMAGE_BYTES),
            Some(ImageAdmissionPolicy::BASELINE),
        )
        .expect("portable WebP");
        assert_eq!(
            portable_webp,
            (2, 1, vec![120, 60, 30, 128, 10, 20, 30, 255])
        );

        // JPEG portable single-pass policy enforcement against baseline JPEG header.
        let stream = include_str!(
            "../../../fixtures/renderer/streams/riv/clipping_and_draw_order.rive-stream"
        );
        let jpeg_bytes = stream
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
        assert_eq!(
            super::decode_portable_jpeg_rgba(
                &jpeg_bytes,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                Some(ImageAdmissionPolicy {
                    max_encoded_bytes: usize::MAX,
                    max_dimension: 277,
                    max_decoded_bytes: usize::MAX,
                }),
            ),
            None
        );
        assert!(
            super::decode_portable_jpeg_rgba(
                &jpeg_bytes,
                Some(super::MAX_DECODED_IMAGE_BYTES),
                Some(ImageAdmissionPolicy::BASELINE),
            )
            .is_some()
        );
    }
}
