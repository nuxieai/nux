//! What one host has counted of the person's tracks ([`Tally`], [`Told`],
//! [`Track`], [`Folded`]).
//!
//! A tally is not capped: its lists are bounded only by the bytes left,
//! which every length is still checked against before room is made for
//! it. A name is a text value's, bounded by `MAX_VALUE_SIZE`.

use nux_machine::{Folded, FoldedAt, Item, Tally, Told, Track};
use primer_plan::limits::MAX_VALUE_SIZE;

use crate::part::{ID_BYTES, read_id, read_moment, write_id, write_moment};
use crate::{Reader, Table, WireError, Writer};

/// The bound on a tally's lists: none but the bytes.
const UNCAPPED: u32 = u32::MAX;

/// The fewest bytes what was told takes, a track takes (numbered), a
/// folded name takes (empty), and one item number of a folded name takes.
pub(crate) const TOLD_BYTES: usize = 4 + 1 + 8 + 8 + 8;
pub(crate) const TRACK_BYTES: usize = 4 + 8 + 1 + 8;
pub(crate) const FOLDED_BYTES: usize = 4 + 4 + 4;
pub(crate) const FOLDED_AT_BYTES: usize = 8 + 8;

/// The numbers of a track's place in the order.
pub(crate) const NUMBERED: u8 = 1;
pub(crate) const WAITING: u8 = 2;

pub(crate) fn write_tally(w: &mut Writer, tally: &Tally) -> Result<(), WireError> {
    let Tally { told, own, folded } = tally;
    w.list("told", told, UNCAPPED, write_told)?;
    w.list("own", own, UNCAPPED, write_track)?;
    w.list("folded", folded, UNCAPPED, write_folded)
}

pub(crate) fn read_tally(r: &mut Reader<'_>) -> Result<Tally, WireError> {
    let told = r.list("told", UNCAPPED, TOLD_BYTES, read_told)?;
    let own = r.list("own", UNCAPPED, TRACK_BYTES, read_track)?;
    let folded = r.list("folded", UNCAPPED, FOLDED_BYTES, read_folded)?;
    Ok(Tally { told, own, folded })
}

/// What was told for one count: its event, its span, the number, the item
/// number it holds through, and when it was told.
fn write_told(w: &mut Writer, told: &Told) -> Result<(), WireError> {
    let Told { event, within, number, through, at } = told;
    w.text("event", event, MAX_VALUE_SIZE)?;
    if let Some(within) = w.mark(*within) {
        w.i64(within);
    }
    w.u64(*number);
    w.u64(*through);
    write_moment(w, *at);
    Ok(())
}

fn read_told(r: &mut Reader<'_>) -> Result<Told, WireError> {
    let event = r.text("event", MAX_VALUE_SIZE)?;
    let within = r.optional(Reader::i64)?;
    let number = r.u64()?;
    let through = r.u64()?;
    let at = read_moment(r)?;
    Ok(Told { event, within, number, through, at })
}

/// A track: its name, its moment, then its place.
fn write_track(w: &mut Writer, track: &Track) -> Result<(), WireError> {
    let Track { name, at, item } = track;
    w.text("name", name, MAX_VALUE_SIZE)?;
    write_moment(w, *at);
    write_item(w, *item);
    Ok(())
}

fn read_track(r: &mut Reader<'_>) -> Result<Track, WireError> {
    let name = r.text("name", MAX_VALUE_SIZE)?;
    let at = read_moment(r)?;
    let item = read_item(r)?;
    Ok(Track { name, at, item })
}

/// A track's place: its number, then an item number or the id of the told
/// send it waits with.
fn write_item(w: &mut Writer, item: Item) {
    match item {
        Item::Numbered(number) => {
            w.u8(NUMBERED);
            w.u64(number);
        }
        Item::Waiting(id) => {
            w.u8(WAITING);
            write_id(w, &id);
        }
    }
}

fn read_item(r: &mut Reader<'_>) -> Result<Item, WireError> {
    match r.u8()? {
        NUMBERED => Ok(Item::Numbered(r.u64()?)),
        WAITING => Ok(Item::Waiting(read_id(r)?)),
        found => Err(WireError::UnknownTag { table: Table::Item, found }),
    }
}

/// A folded name: the name, its item numbers with how many tracks have
/// each, lowest first, and the ids of its tracks not said yet.
fn write_folded(w: &mut Writer, folded: &Folded) -> Result<(), WireError> {
    let Folded { name, numbered, waiting } = folded;
    w.text("name", name, MAX_VALUE_SIZE)?;
    w.list("numbered", numbered, UNCAPPED, |w, at| {
        let FoldedAt { number, tracks } = at;
        w.u64(*number);
        w.u64(*tracks);
        Ok(())
    })?;
    w.list("waiting", waiting, UNCAPPED, |w, id| {
        write_id(w, id);
        Ok(())
    })
}

fn read_folded(r: &mut Reader<'_>) -> Result<Folded, WireError> {
    let name = r.text("name", MAX_VALUE_SIZE)?;
    let numbered = r.list("numbered", UNCAPPED, FOLDED_AT_BYTES, |r| {
        let number = r.u64()?;
        let tracks = r.u64()?;
        Ok(FoldedAt { number, tracks })
    })?;
    let waiting = r.list("waiting", UNCAPPED, ID_BYTES, read_id)?;
    Ok(Folded { name, numbered, waiting })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn bytes(write: impl FnOnce(&mut Writer) -> Result<(), WireError>) -> usize {
        let mut w = crate::writer(Kind::Value);
        assert_eq!(write(&mut w), Ok(()));
        w.finish().len().saturating_sub(crate::HEADER_LEN)
    }

    /// The fewest bytes of each part are what their emptiest forms write.
    #[test]
    fn the_fewest_bytes_are_the_emptiest_forms() {
        let told = Told { event: String::new(), within: None, number: 0, through: 0, at: nux_machine::Moment(0) };
        assert_eq!(bytes(|w| write_told(w, &told)), TOLD_BYTES);
        let track = Track { name: String::new(), at: nux_machine::Moment(0), item: Item::Numbered(0) };
        assert_eq!(bytes(|w| write_track(w, &track)), TRACK_BYTES);
        let folded = Folded { name: String::new(), numbered: Vec::new(), waiting: Vec::new() };
        assert_eq!(bytes(|w| write_folded(w, &folded)), FOLDED_BYTES);
        let folded = Folded { numbered: vec![FoldedAt { number: 0, tracks: 0 }], ..folded };
        assert_eq!(bytes(|w| write_folded(w, &folded)), FOLDED_BYTES + FOLDED_AT_BYTES);
    }
}
