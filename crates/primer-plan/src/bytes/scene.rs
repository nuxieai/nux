//! Scene metadata (`hearings`, `assets`, `transitions`) in a plan's bytes.

use super::{BytesError, MOST_ROWS, R, TEXT_BYTES, TagTable, W, read_id, write_id};
use crate::limits::MAX_VALUE_SIZE;
use crate::scene::{CarriedPair, ComponentTransition, FadeHalves, Hearing, MovePair, MoveSizeMode, MoveStep, SceneAsset};

pub(super) const HEARING_BYTES: usize = TEXT_BYTES + 4;
pub(super) const ASSET_BYTES: usize = 2;
pub(super) const TRANSITION_BYTES: usize = 4 + 1 + 4;
const STEP_BYTES: usize = 8 + 2 * TEXT_BYTES + 4 + 4 + 4;
const CARRIED_BYTES: usize = 8;
const MOVE_PAIR_BYTES: usize = TEXT_BYTES + 4;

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

pub(super) fn write_transition(w: &mut W, row: &ComponentTransition) -> Result<(), BytesError> {
    let ComponentTransition { component, fade, steps } = row;
    write_id(w, *component);
    if let Some(FadeHalves { entering_ms, exiting_ms }) = w.mark(*fade) {
        w.u32(entering_ms);
        w.u32(exiting_ms);
    }
    w.list("steps", steps, MOST_ROWS, write_step)
}

pub(super) fn read_transition(r: &mut R<'_>) -> Result<ComponentTransition, BytesError> {
    let component = read_id(r)?;
    let fade = r.optional(|r| {
        Ok(FadeHalves {
            entering_ms: r.u32()?,
            exiting_ms: r.u32()?,
        })
    })?;
    let steps = r.list("steps", MOST_ROWS, STEP_BYTES, read_step)?;
    Ok(ComponentTransition { component, fade, steps })
}

fn write_step(w: &mut W, step: &MoveStep) -> Result<(), BytesError> {
    let MoveStep {
        beneath,
        number,
        forward,
        back,
        length_ms,
        carried,
        pairs,
    } = step;
    write_id(w, *beneath);
    w.u32(number.to_bits());
    w.text("forward", forward, MAX_VALUE_SIZE)?;
    w.text("back", back, MAX_VALUE_SIZE)?;
    w.u32(*length_ms);
    w.list("carried", carried, MOST_ROWS, |w, pair| {
        let CarriedPair { beneath, upper } = pair;
        write_id(w, *beneath);
        write_id(w, *upper);
        Ok(())
    })?;
    w.list("pairs", pairs, MOST_ROWS, write_move_pair)
}

fn read_step(r: &mut R<'_>) -> Result<MoveStep, BytesError> {
    let beneath = read_id(r)?;
    let number = f32::from_bits(r.u32()?);
    let forward = r.text("forward", MAX_VALUE_SIZE)?;
    let back = r.text("back", MAX_VALUE_SIZE)?;
    let length_ms = r.u32()?;
    let carried = r.list("carried", MOST_ROWS, CARRIED_BYTES, |r| {
        Ok(CarriedPair {
            beneath: read_id(r)?,
            upper: read_id(r)?,
        })
    })?;
    let pairs = r.list("pairs", MOST_ROWS, MOVE_PAIR_BYTES, read_move_pair)?;
    Ok(MoveStep {
        beneath,
        number,
        forward,
        back,
        length_ms,
        carried,
        pairs,
    })
}

fn write_move_pair(w: &mut W, pair: &MovePair) -> Result<(), BytesError> {
    let MovePair { id, lower, upper, holds, outline } = pair;
    w.text("id", id, MAX_VALUE_SIZE)?;
    w.u8(move_size_mode_tag(*lower));
    w.u8(move_size_mode_tag(*upper));
    w.flag(*holds);
    match outline {
        Some([beneath, own]) => {
            w.flag(true);
            for corner in beneath.iter().chain(own.iter()) {
                w.u32(corner.to_bits());
            }
        }
        None => w.flag(false),
    }
    Ok(())
}

fn read_move_pair(r: &mut R<'_>) -> Result<MovePair, BytesError> {
    let id = r.text("id", MAX_VALUE_SIZE)?;
    let lower = read_move_size_mode(r)?;
    let upper = read_move_size_mode(r)?;
    let holds = r.flag()?;
    let outline = if r.flag()? {
        Some([
            [f32::from_bits(r.u32()?), f32::from_bits(r.u32()?), f32::from_bits(r.u32()?), f32::from_bits(r.u32()?)],
            [f32::from_bits(r.u32()?), f32::from_bits(r.u32()?), f32::from_bits(r.u32()?), f32::from_bits(r.u32()?)],
        ])
    } else {
        None
    };
    Ok(MovePair { id, lower, upper, holds, outline })
}

fn move_size_mode_tag(mode: MoveSizeMode) -> u8 {
    match mode {
        MoveSizeMode::Scale => 0,
        MoveSizeMode::Layout => 1,
    }
}

fn read_move_size_mode(r: &mut R<'_>) -> Result<MoveSizeMode, BytesError> {
    match r.u8()? {
        0 => Ok(MoveSizeMode::Scale),
        1 => Ok(MoveSizeMode::Layout),
        found => Err(BytesError::UnknownTag { table: TagTable::MoveSizeMode, found }),
    }
}
