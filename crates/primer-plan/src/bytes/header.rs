//! The start of a plan's bytes: the magic, the format version, then the
//! plan's [`Header`].

use super::{
    BytesError, MIN_READ_PLAN_FORMAT_VERSION, PLAN_FORMAT_VERSION, PLAN_MAGIC, PREFIX_LEN, R, W, codes, read_id,
    write_id,
};
use crate::tables::Header;

pub(super) fn write_header(w: &mut W, header: &Header, format_version: u16) {
    w.raw(&PLAN_MAGIC);
    w.u16(format_version);
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let Header {
        level,
        app,
        experience,
        version,
        needs_server,
        kind,
    } = header;
    w.u32(*level);
    write_id(w, *app);
    write_id(w, *experience);
    w.u32(*version);
    w.flag(*needs_server);
    w.u8(codes::plan_kind(*kind));
}

/// The header, past a magic and a supported format version: it
/// reads no further when either is not.
pub(super) fn read_header(r: &mut R<'_>) -> Result<(Header, u16), BytesError> {
    let left = r.left();
    if left < PREFIX_LEN {
        return Err(BytesError::Truncated {
            needed: PREFIX_LEN,
            left,
        });
    }
    if r.array::<4>()? != PLAN_MAGIC {
        return Err(BytesError::NotPlan);
    }
    let found = r.u16()?;
    if !(MIN_READ_PLAN_FORMAT_VERSION..=PLAN_FORMAT_VERSION).contains(&found) {
        return Err(BytesError::UnknownVersion {
            found,
            known: PLAN_FORMAT_VERSION,
        });
    }
    let level = r.u32()?;
    let app = read_id(r)?;
    let experience = read_id(r)?;
    let version = r.u32()?;
    let needs_server = r.flag()?;
    let kind = codes::plan_kind_of(r.u8()?)?;
    Ok((
        Header {
            level,
            app,
            experience,
            version,
            needs_server,
            kind,
        },
        found,
    ))
}
