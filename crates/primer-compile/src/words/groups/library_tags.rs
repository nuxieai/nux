#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 3;

/// `tag text-range  engine="TextModifierRange"  inside="text-motion"`:
/// in a library Nuxie ships, a tag of the view that is an engine object,
/// the attributes it takes beneath it as fields.
pub const TAG: &str = "tag";

/// After a `tag`'s name: the kind of engine object the tag makes.
pub const ENGINE: &str = "engine";

/// After a `tag`'s name: the host that reads the tag instead of an engine object.
pub const TAG_HOST: &str = "host";

/// After a `tag`'s name: how a host-read tag takes a box in layout (`layout="box"`).
pub const LAYOUT: &str = "layout";

/// After a `tag`'s name: the tags it stands directly beneath.
pub const INSIDE: &str = "inside";

/// After the type of a `tag`'s attribute: the property of the engine
/// object it sets.
pub const PROPERTY: &str = "property";

/// After the type of a `tag`'s attribute: marks that a `keyframes` block may
/// key that attribute under a heading naming the tag.
pub const KEYABLE: &str = "keyable";

/// The type of a `tag`'s attribute that names an element of the same
/// view by its `id`, written only in a `tag`.
pub const ID_TYPE: &str = ID;

/// The type of a `tag`'s attribute that names an element of the Experience
/// by its quoted `id` or bare `none`, written only in a `tag`.
pub const ELEMENT_ID_TYPE: &str = "element-id";

/// The type of a `tag`'s attribute that names a file in the Experience's
/// folder by its quoted path, written only in a `tag`.
pub const FILE_TYPE: &str = "file";

/// The type of a `tag`'s attribute that holds a time such as `3.2s` or
/// `600ms`, written only in a `tag`.
pub const TIME_TYPE: &str = "time";

/// The type of a `tag`'s attribute that names a `take` in the Experience,
/// written bare, written only in a `tag`.
pub const TAKE_TYPE: &str = TAKE;

/// The types a `tag`'s attribute is written with, read only inside a
/// `tag`: kept out of [`BUILT_IN_TYPES`], so written anywhere else they
/// are no type.
pub const TAG_TYPES: &[&str] = &[ID_TYPE, ELEMENT_ID_TYPE, FILE_TYPE, TIME_TYPE, TAKE_TYPE];

pub(crate) const WORDS: &[Word] = &[
    word(
        TAG,
        Place::Signature,
        "In a library Nuxie ships, declares a view tag, its attributes beneath: `tag text-range engine=\"TextModifierRange\"`.",
        TEXT_MOTION,
    ),
    word(ENGINE, Place::Signature, "After a `tag`'s name, the kind of engine object the tag makes: `engine=\"TextModifierGroup\"`.", TEXT_MOTION),
    word(TAG_HOST, Place::Signature, "After a `tag`'s name, the host that reads the tag instead of an engine object: `host=\"recording\"`.", RECORDING),
    word(LAYOUT, Place::Signature, "After a `tag`'s name, says the tag has a layout box sized by its placement attributes: `layout=\"box\"`.", RECORDING),
    word(
        INSIDE,
        Place::Signature,
        "After a `tag`'s name, the tags it stands directly beneath; a library tag holds only the tags that name it so: `inside=\"text-motion\"`.",
        TEXT_MOTION,
    ),
    word(PROPERTY, Place::Signature, "After an attribute's type in a `tag`, the property of the engine object it sets: `property=\"offset\"`.", TEXT_MOTION),
    word(KEYABLE, Place::Signature, "After an attribute's type in a `tag`, says a `keyframes` block may move it: `rotate-y: option<number> keyable`.", RECORDING),
    word(CLIENT, Place::Step, "After `expect held`, says an Experience is open on the device the steps act on.", EVENING),
    word(SERVER, Place::Step, "After `expect held`, says no Experience is open on any of the person's devices, and the server has it.", EVENING),
];
