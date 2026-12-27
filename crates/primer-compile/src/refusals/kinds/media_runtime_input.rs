#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 257;

/// A media maker step beneath a `source server` line or in a `resource` whose
/// inputs are not known at publish time.
pub const MEDIA_RUNTIME_INPUT: Kind = Kind {
    id: crate::media::MEDIA_RUNTIME_INPUT_ID,
    unit: Unit::Place,
    rule: "A `resource` is asked again each time the Experience opens and each time its input changes, so a `picture(…)` beneath a `source` (`needs server`) or in a `resource` takes only inputs known at publish (written-out values, enums, and `boolean`s). A picture made from a value known only while the Experience runs goes beneath a `send` with `needs server`.",
    fix: "Move the `picture(…)` call beneath a `send` with `needs server`, declare a `mutation` in the root, and send it from an action.",
    wrong: wrong(main!("\
use picture from \"nuxie/media\"

component App
  state wish = \"a quiet lake\"
  resource made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=wish)
"), "wish", 1, Stage::Checking),
    right: main!("\
use picture, Picture from \"nuxie/media\"

send make_picture(wish: string): Picture  needs server
  let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=wish)
  made

event client started()

component App
  state wish = \"a quiet lake\"
  mutation made: Picture

  on started
    make

  action make
    send made = make_picture(wish=wish)
"),
};
