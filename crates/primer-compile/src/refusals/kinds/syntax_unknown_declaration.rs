#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 182;
pub(crate) const READER: bool = true;

/// The id for a line where a declaration belongs that starts with
/// no declaration's word.
pub const SYNTAX_UNKNOWN_DECLARATION: Kind = Kind {
    id: "syntax.unknown_declaration",
    unit: Unit::Place,
    rule: "A line at the top of a file starts with `use`, `component`, `shape`, `type`, `resource`, `send`, `source`, `event`, `goal`, `fn`, `operation`, `derive`, `style`, `theme`, `font`, `keyframes`, `haptic`, `take`, `preview`, `person` or `routes`, and in a test file with `test`; a line in a component starts with `props`, `state`, `derive`, `mutation`, `action`, `slot`, `view`, `animator`, `on` or `task`.",
    fix: "Start the line with a declaration its place takes, or take the line out; a value worked out from others is a `derive`.",
    wrong: wrong(main!("\
component App
  computed total = 1
"), "computed total = 1", 0, Stage::Checking),
    right: main!("\
component App
  derive total = 1
"),
};
