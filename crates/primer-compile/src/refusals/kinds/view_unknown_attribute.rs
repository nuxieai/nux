#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 26;
pub(crate) const WRITTEN: &[&str] = &["SymbolFit", "AppearanceNotControl", "LineClampAttribute", "LineClampOnRun", "VideoLoopBounds", "VideoLoading", "VideoReentry", "VideoCaptions", "VideoCrop"];

pub const VIEW_UNKNOWN_ATTRIBUTE: Kind = Kind {
    id: "view.unknown_attribute",
    unit: Unit::Place,
    rule: "A tag takes `id`, `class`, `press`, `label`, `role`, `text`, look properties, `disabled`/`appearance` on controls, `fit` on `image`/`video`, `checked` on `toggle` or radio `button`, `min`/`max`/`step` on `slider`, playback attributes on `video`, and `value`, `change`, `submit`, `placeholder`, `maxlength`, `type` on controls.",
    fix: "Use an attribute the tag takes, and choose its look with `class=`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text \"Welcome\" size=24
"), "size", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text \"Welcome\" font-size=24
"),
};
