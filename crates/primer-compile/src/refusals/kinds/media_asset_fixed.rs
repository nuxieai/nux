#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 258;

/// A publish-time media resource used with `refresh`, `refreshes`, `when`, or
/// a test's `given`.
pub const MEDIA_ASSET_FIXED: Kind = Kind {
    id: crate::media::MEDIA_ASSET_FIXED_ID,
    unit: Unit::Place,
    rule: "A picture made at publish is fixed into the Experience like a file in the folder, so nothing asks it at run time: it takes no `refresh`, `refreshes`, or `when`, and in a test it reads as its stand-in (`media/<resource>/<step>`, size `0` by `0`) with no `given`.",
    fix: "Remove `refresh`, `refreshes`, `when`, or `given` on the publish-time picture; edit and run the step to change it, use `if` in the view to show or hide it, and read its stand-in in tests.",
    wrong: wrong(main!("\
use picture from \"nuxie/media\"

event client started()

component App
  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")

  on started
    redo

  action redo
    refresh lake
"), "refresh lake", 0, Stage::Checking),
    right: main!("\
use picture from \"nuxie/media\"

event client started()

component App
  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")

  on started
    noop

  action noop
"),
};
