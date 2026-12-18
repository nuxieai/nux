//! Scene metadata (`hearings`, `assets`, `transitions`, `shared_elements`) in a plan's bytes.

use super::{BytesError, MOST_ROWS, R, TEXT_BYTES, TagTable, W, read_id, write_id};
use crate::limits::MAX_VALUE_SIZE;
use crate::scene::{
    ComponentTransition, FlightSizeMode, Hearing, PresentationTiming, SceneAsset, SharedElementKey, SharedElementRow,
    SharedElementTarget, TimingCurve, TimingHalf,
};

pub(super) const HEARING_BYTES: usize = TEXT_BYTES + 4;
pub(super) const ASSET_BYTES: usize = 2;
pub(super) const TRANSITION_BYTES: usize = 4 + 2 * (4 + 1 + 8);
pub(super) const SHARED_ELEMENT_BYTES: usize = 4 + 5 + 5 + 1 + 1 + 1 + 1 + 1;

pub(super) fn write_hearing(w: &mut W, hearing: &Hearing) -> Result<(), BytesError> {
    let Hearing { event, values } = hearing;
    w.text("event", event, MAX_VALUE_SIZE)?;
    w.list("values", values, MOST_ROWS, |w, value| w.text("value", value, MAX_VALUE_SIZE))
}

pub(super) fn read_hearing(r: &mut R<'_>) -> Result<Hearing, BytesError> {
    let event = r.text("event", MAX_VALUE_SIZE)?;
    let values = r.list("values", MOST_ROWS, TEXT_BYTES, |r| r.text("value", MAX_VALUE_SIZE))?;
    Ok(Hearing { event, values })
}

pub(super) fn write_asset(w: &mut W, asset: &SceneAsset) -> Result<(), BytesError> {
    match asset {
        SceneAsset::PlatformFont { italic } => {
            w.u8(1);
            w.flag(*italic);
        }
        SceneAsset::Font { path } => {
            w.u8(2);
            w.text("path", path, MAX_VALUE_SIZE)?;
        }
        SceneAsset::Picture { path, width, height } => {
            w.u8(3);
            w.text("path", path, MAX_VALUE_SIZE)?;
            w.u32(*width);
            w.u32(*height);
        }
        SceneAsset::Video { path, width, height } => {
            w.u8(4);
            w.text("path", path, MAX_VALUE_SIZE)?;
            w.u32(*width);
            w.u32(*height);
        }
        SceneAsset::Script { path } => {
            w.u8(5);
            w.text("path", path, MAX_VALUE_SIZE)?;
        }
        SceneAsset::Shader { path } => {
            w.u8(6);
            w.text("path", path, MAX_VALUE_SIZE)?;
        }
        SceneAsset::Model3d { path } => {
            w.u8(7);
            w.text("path", path, MAX_VALUE_SIZE)?;
        }
        SceneAsset::Audio { path } => {
            w.u8(8);
            w.text("path", path, MAX_VALUE_SIZE)?;
        }
    }
    Ok(())
}

pub(super) fn read_asset(r: &mut R<'_>) -> Result<SceneAsset, BytesError> {
    Ok(match r.u8()? {
        1 => SceneAsset::PlatformFont { italic: r.flag()? },
        2 => SceneAsset::Font { path: r.text("path", MAX_VALUE_SIZE)? },
        3 => SceneAsset::Picture {
            path: r.text("path", MAX_VALUE_SIZE)?,
            width: r.u32()?,
            height: r.u32()?,
        },
        4 => SceneAsset::Video {
            path: r.text("path", MAX_VALUE_SIZE)?,
            width: r.u32()?,
            height: r.u32()?,
        },
        5 => SceneAsset::Script { path: r.text("path", MAX_VALUE_SIZE)? },
        6 => SceneAsset::Shader { path: r.text("path", MAX_VALUE_SIZE)? },
        7 => SceneAsset::Model3d { path: r.text("path", MAX_VALUE_SIZE)? },
        8 => SceneAsset::Audio { path: r.text("path", MAX_VALUE_SIZE)? },
        found => return Err(BytesError::UnknownTag { table: TagTable::SceneAsset, found }),
    })
}

fn write_timing_half(w: &mut W, half: TimingHalf) {
    let TimingHalf { duration_ms, curve } = half;
    w.u32(duration_ms);
    match curve {
        TimingCurve::CubicBezier([x1, y1, x2, y2]) => {
            w.u8(1);
            w.u32(x1.to_bits());
            w.u32(y1.to_bits());
            w.u32(x2.to_bits());
            w.u32(y2.to_bits());
        }
        TimingCurve::SpringBounce { duration_ms, bounce } => {
            w.u8(2);
            w.u32(duration_ms);
            w.u32(bounce.to_bits());
        }
        TimingCurve::SpringPhysics { stiffness, damping, mass } => {
            w.u8(3);
            w.u32(stiffness.to_bits());
            w.u32(damping.to_bits());
            w.u32(mass.to_bits());
        }
    }
}

fn read_timing_half(r: &mut R<'_>) -> Result<TimingHalf, BytesError> {
    let duration_ms = r.u32()?;
    let curve = match r.u8()? {
        1 => TimingCurve::CubicBezier([
            f32::from_bits(r.u32()?),
            f32::from_bits(r.u32()?),
            f32::from_bits(r.u32()?),
            f32::from_bits(r.u32()?),
        ]),
        2 => TimingCurve::SpringBounce {
            duration_ms: r.u32()?,
            bounce: f32::from_bits(r.u32()?),
        },
        3 => TimingCurve::SpringPhysics {
            stiffness: f32::from_bits(r.u32()?),
            damping: f32::from_bits(r.u32()?),
            mass: f32::from_bits(r.u32()?),
        },
        found => return Err(BytesError::UnknownTag { table: TagTable::TimingCurve, found }),
    };
    Ok(TimingHalf { duration_ms, curve })
}

pub(super) fn write_presentation_timing(w: &mut W, timing: PresentationTiming) {
    let PresentationTiming { enter, exit } = timing;
    write_timing_half(w, enter);
    write_timing_half(w, exit);
}

pub(super) fn read_presentation_timing(r: &mut R<'_>) -> Result<PresentationTiming, BytesError> {
    let enter = read_timing_half(r)?;
    let exit = read_timing_half(r)?;
    Ok(PresentationTiming { enter, exit })
}

pub(super) fn write_transition(w: &mut W, row: &ComponentTransition) -> Result<(), BytesError> {
    let ComponentTransition { component, timing } = row;
    write_id(w, *component);
    write_presentation_timing(w, *timing);
    Ok(())
}

pub(super) fn read_transition(r: &mut R<'_>) -> Result<ComponentTransition, BytesError> {
    let component = read_id(r)?;
    let timing = read_presentation_timing(r)?;
    Ok(ComponentTransition { component, timing })
}

pub(super) fn write_shared_element(w: &mut W, row: &SharedElementRow) -> Result<(), BytesError> {
    let SharedElementRow {
        component,
        target,
        key,
        size_mode,
        solid,
        plain_corners,
        rest_pose,
        transferable,
    } = row;
    write_id(w, *component);
    match *target {
        SharedElementTarget::Element(element) => {
            w.u8(1);
            write_id(w, element);
        }
        SharedElementTarget::Use(region) => {
            w.u8(2);
            write_id(w, region);
        }
    }
    match *key {
        SharedElementKey::Static(s) => {
            w.u8(1);
            write_id(w, s);
        }
        SharedElementKey::Binding(b) => {
            w.u8(2);
            write_id(w, b);
        }
    }
    w.u8(flight_size_mode_tag(*size_mode));
    w.flag(*solid);
    if let Some(corners) = w.mark(*plain_corners) {
        for c in corners {
            w.u32(c.to_bits());
        }
    }
    if let Some(pose) = w.mark(*rest_pose) {
        for pair in pose {
            w.u32(pair[0].to_bits());
            w.u32(pair[1].to_bits());
        }
    }
    if let Some(comp) = w.mark(*transferable) {
        write_id(w, comp);
    }
    Ok(())
}

pub(super) fn read_shared_element(r: &mut R<'_>) -> Result<SharedElementRow, BytesError> {
    let component = read_id(r)?;
    let target = match r.u8()? {
        1 => SharedElementTarget::Element(read_id(r)?),
        2 => SharedElementTarget::Use(read_id(r)?),
        found => return Err(BytesError::UnknownTag { table: TagTable::SharedElementTarget, found }),
    };
    let key = match r.u8()? {
        1 => SharedElementKey::Static(read_id(r)?),
        2 => SharedElementKey::Binding(read_id(r)?),
        found => return Err(BytesError::UnknownTag { table: TagTable::SharedElementKey, found }),
    };
    let size_mode = read_flight_size_mode(r)?;
    let solid = r.flag()?;
    let plain_corners = r.optional(|r| {
        Ok([
            f32::from_bits(r.u32()?),
            f32::from_bits(r.u32()?),
            f32::from_bits(r.u32()?),
            f32::from_bits(r.u32()?),
        ])
    })?;
    let rest_pose = r.optional(|r| {
        Ok([
            [f32::from_bits(r.u32()?), f32::from_bits(r.u32()?)],
            [f32::from_bits(r.u32()?), f32::from_bits(r.u32()?)],
            [f32::from_bits(r.u32()?), f32::from_bits(r.u32()?)],
        ])
    })?;
    let transferable = r.optional(read_id)?;
    Ok(SharedElementRow {
        component,
        target,
        key,
        size_mode,
        solid,
        plain_corners,
        rest_pose,
        transferable,
    })
}

fn flight_size_mode_tag(mode: FlightSizeMode) -> u8 {
    match mode {
        FlightSizeMode::Scale => 0,
        FlightSizeMode::Layout => 1,
    }
}

fn read_flight_size_mode(r: &mut R<'_>) -> Result<FlightSizeMode, BytesError> {
    match r.u8()? {
        0 => Ok(FlightSizeMode::Scale),
        1 => Ok(FlightSizeMode::Layout),
        found => Err(BytesError::UnknownTag { table: TagTable::FlightSizeMode, found }),
    }
}
