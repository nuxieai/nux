#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 326;
pub(crate) const WRITTEN: &[&str] = &["EntryValuePersist", "EntryValueHost", "EntryValueSaved", "EntryValueSavedField"];

pub const ENTRY_VALUE: Kind = Kind {
    id: "entry.value",
    unit: Unit::Place,
    rule: "An entry is read by its `id`, `name` and `params`, and handed on as an `Entry`. It is not joined into text, saved or sent.",
    fix: "Join what identifies it: `e.name`, `e.params.id`.",
    wrong: wrong(main!(router_titled!("`At ${e}`")), "e", 18, Stage::Checking),
    right: main!(router_titled!("`At ${e.name}`")),
};
