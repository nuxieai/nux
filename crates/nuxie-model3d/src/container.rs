//! The file around the glTF JSON: a GLB's header and chunks, or a `.gltf`
//! whose buffers ride inside it as `data:` URIs.
use std::borrow::Cow;

use super::budget::Budget;
use super::error::ReadError;
use super::schema::{Buffer, Document};

const GLB_MAGIC: &[u8; 4] = b"glTF";
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;

fn decode_standard_base64(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let mut buf = 0u32;
    let mut bits = 0u32;
    let mut saw_pad = false;
    for &b in bytes {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return None;
        }
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if bits >= 6 {
        return None;
    }
    Some(out)
}

pub(super) struct Container<'a> {
    pub json: &'a [u8],
    pub bin: Option<&'a [u8]>,
}

/// Splits a GLB into its JSON and binary chunks, or takes the whole input as
/// `.gltf` JSON.
pub(super) fn open(bytes: &[u8]) -> Result<Container<'_>, ReadError> {
    if bytes.starts_with(GLB_MAGIC) {
        return open_glb(bytes);
    }
    let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match json.iter().find(|byte| !byte.is_ascii_whitespace()) {
        Some(b'{') => Ok(Container { json, bin: None }),
        _ => Err(ReadError::NotGltf),
    }
}

fn open_glb(bytes: &[u8]) -> Result<Container<'_>, ReadError> {
    let version = read_u32(bytes, 4).ok_or(ReadError::Truncated)?;
    if version != 2 {
        return Err(ReadError::UnsupportedVersion {
            version: format!("{version}.0"),
        });
    }
    let length = read_u32(bytes, 8).ok_or(ReadError::Truncated)? as usize;
    let bytes = bytes.get(..length).ok_or(ReadError::Truncated)?;
    let mut offset = 12;
    let mut json = None;
    let mut bin = None;
    while offset < bytes.len() {
        let chunk_length = read_u32(bytes, offset).ok_or(ReadError::Truncated)? as usize;
        let chunk_type = read_u32(bytes, offset + 4).ok_or(ReadError::Truncated)?;
        let start = offset + 8;
        let end = start
            .checked_add(chunk_length)
            .filter(|end| *end <= bytes.len())
            .ok_or(ReadError::Truncated)?;
        let data = &bytes[start..end];
        match chunk_type {
            // The JSON chunk comes first, and only once.
            CHUNK_JSON if offset == 12 => json = Some(data),
            _ if offset == 12 => return Err(ReadError::damaged("its first chunk is not JSON")),
            CHUNK_JSON => return Err(ReadError::damaged("it has two JSON chunks")),
            CHUNK_BIN if bin.is_none() => bin = Some(data),
            // Unknown chunks are skipped, as glTF asks.
            _ => {}
        }
        offset = end;
    }
    let json = json.ok_or_else(|| ReadError::damaged("it has no JSON chunk"))?;
    // Writers pad the JSON chunk with spaces; some use zeros.
    let trimmed = json.len() - json.iter().rev().take_while(|byte| **byte == 0).count();
    Ok(Container {
        json: &json[..trimmed],
        bin,
    })
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

/// A buffer's bytes, or why a view that reads it cannot.
pub(super) enum BufferData<'a> {
    Bytes(Cow<'a, [u8]>),
    /// No `uri` and not the GLB's binary chunk: meshopt's fallback buffers
    /// look like this, and so does a damaged file.
    Empty,
    Outside(String),
}

/// Resolves every buffer up front; data URIs are decoded here, once.
pub(super) fn buffers<'a>(
    document: &Document,
    bin: Option<&'a [u8]>,
    budget: &Budget,
) -> Result<Vec<BufferData<'a>>, ReadError> {
    budget.charge_for::<BufferData>(document.buffers.len())?;
    document
        .buffers
        .iter()
        .enumerate()
        .map(|(index, buffer)| buffer_data(index, buffer, bin, budget))
        .collect()
}

fn buffer_data<'a>(
    index: usize,
    buffer: &Buffer,
    bin: Option<&'a [u8]>,
    budget: &Budget,
) -> Result<BufferData<'a>, ReadError> {
    let bytes = match (&buffer.uri, bin) {
        (None, Some(bin)) if index == 0 => Cow::Borrowed(bin),
        (None, _) => return Ok(BufferData::Empty),
        (Some(uri), _) => match decode_data_uri(uri, budget)? {
            Some(bytes) => Cow::Owned(bytes),
            None => return Ok(BufferData::Outside(uri.clone())),
        },
    };
    // A GLB's binary chunk may run up to three bytes of padding past the
    // buffer's declared length; a buffer shorter than declared is damaged.
    if bytes.len() < buffer.byte_length {
        return Err(ReadError::damaged(format!(
            "buffer {index} is shorter than it says"
        )));
    }
    Ok(BufferData::Bytes(match bytes {
        Cow::Borrowed(bytes) => Cow::Borrowed(&bytes[..buffer.byte_length]),
        Cow::Owned(mut bytes) => {
            bytes.truncate(buffer.byte_length);
            Cow::Owned(bytes)
        }
    }))
}

/// Decodes a base64 `data:` URI's bytes, counted against the budget; the
/// bytes, not its media type, decide what they are. Any other URI names an
/// outside file and returns `None`.
pub(super) fn decode_data_uri(uri: &str, budget: &Budget) -> Result<Option<Vec<u8>>, ReadError> {
    let Some(rest) = uri.strip_prefix("data:") else {
        return Ok(None);
    };
    let (header, payload) = rest
        .split_once(',')
        .ok_or_else(|| ReadError::damaged("a data URI has no data"))?;
    if !header.ends_with(";base64") {
        return Err(ReadError::damaged("a data URI is not base64"));
    }
    budget.charge(Some(
        (payload.len() / 4).saturating_mul(3).saturating_add(3),
    ))?;
    decode_standard_base64(payload)
        .map(Some)
        .ok_or_else(|| ReadError::damaged("a data URI holds invalid base64"))
}
