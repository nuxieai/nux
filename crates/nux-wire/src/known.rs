//! What a record knows ([`Known`]): each resource's state and the moment it
//! changed, each fact's value and its moments, then `here` and `clear`.

use nux_machine::{FactKnown, Known, ResourceKnown};
use primer_plan::bytes::value;
use primer_plan::limits::MAX_KNOWN_SIZE;

use crate::part::{read_moment_optional, read_resource_state, write_moment_optional, write_resource_state};
use crate::{Reader, WireError, Writer};

/// The fewest bytes a resource takes (its state's number and an empty
/// moment) and a fact takes (a `none` and two empty moments).
pub(crate) const RESOURCE_BYTES: usize = 1 + 1;
pub(crate) const FACT_BYTES: usize = value::VALUE_BYTES + 1 + 1;

pub(crate) fn write_known(w: &mut Writer, known: &Known) -> Result<(), WireError> {
    let Known {
        resources,
        facts,
        here,
        clear,
    } = known;
    w.list("resources", resources, MAX_KNOWN_SIZE, write_resource)?;
    w.list("facts", facts, MAX_KNOWN_SIZE, write_fact)?;
    write_fact(w, here)?;
    write_fact(w, clear)
}

pub(crate) fn read_known(r: &mut Reader<'_>) -> Result<Known, WireError> {
    let resources = r.list("resources", MAX_KNOWN_SIZE, RESOURCE_BYTES, read_resource)?;
    let facts = r.list("facts", MAX_KNOWN_SIZE, FACT_BYTES, read_fact)?;
    let here = read_fact(r)?;
    let clear = read_fact(r)?;
    Ok(Known {
        resources,
        facts,
        here,
        clear,
    })
}

/// A resource: its state's number, a ready state's value, and the moment
/// it last changed.
fn write_resource(w: &mut Writer, resource: &ResourceKnown) -> Result<(), WireError> {
    let ResourceKnown { state, changed } = resource;
    write_resource_state(w, state)?;
    write_moment_optional(w, *changed);
    Ok(())
}

fn read_resource(r: &mut Reader<'_>) -> Result<ResourceKnown, WireError> {
    let state = read_resource_state(r)?;
    let changed = read_moment_optional(r)?;
    Ok(ResourceKnown { state, changed })
}

/// A fact: its value, the moment it last changed, the moment it last
/// became true.
fn write_fact(w: &mut Writer, fact: &FactKnown) -> Result<(), WireError> {
    let FactKnown {
        value,
        changed,
        became_true,
    } = fact;
    value::write(w, value)?;
    write_moment_optional(w, *changed);
    write_moment_optional(w, *became_true);
    Ok(())
}

fn read_fact(r: &mut Reader<'_>) -> Result<FactKnown, WireError> {
    let value = value::read(r)?;
    let changed = read_moment_optional(r)?;
    let became_true = read_moment_optional(r)?;
    Ok(FactKnown {
        value,
        changed,
        became_true,
    })
}

#[cfg(test)]
mod tests {
    use nux_machine::ResourceState;
    use primer_plan::Value;

    use super::*;
    use crate::Kind;

    fn bytes(write: impl FnOnce(&mut Writer) -> Result<(), WireError>) -> usize {
        let mut w = crate::writer(Kind::Value);
        assert_eq!(write(&mut w), Ok(()));
        w.finish().len().saturating_sub(crate::HEADER_LEN)
    }

    /// The fewest bytes of a resource and a fact are what their emptiest
    /// forms write.
    #[test]
    fn the_fewest_bytes_are_the_emptiest_forms() {
        let resource = ResourceKnown {
            state: ResourceState::Loading,
            changed: None,
        };
        assert_eq!(bytes(|w| write_resource(w, &resource)), RESOURCE_BYTES);
        let fact = FactKnown {
            value: Value::None,
            changed: None,
            became_true: None,
        };
        assert_eq!(bytes(|w| write_fact(w, &fact)), FACT_BYTES);
    }
}
