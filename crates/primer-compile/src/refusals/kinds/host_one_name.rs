#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 160;

/// PROPOSED: one name the host knows, given two meanings: two
/// declarations in different files (resources or sends) the host would
/// know by the same name. The plan has
/// one row for each name the host knows, and never renames one.
pub const HOST_ONE_NAME: Kind = Kind {
    id: "host.one_name",
    unit: Unit::Place,
    rule: "A name the host knows has one meaning: each `resource` and `send` has a name no other declaration of them has.",
    fix: "Give each declaration the host knows a name of its own.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
use first from \"a\"
use second from \"b\"

event client started()

component App
  derive one = first
  derive two = second
  on started
    leave
  action leave
    exit
" }, File { path: "a.pr", text: "\
resource value: number  needs client
derive first = value
" }, File { path: "b.pr", text: "\
resource value: number  needs server
derive second = value
" }], "b", "value", 1, Stage::Writing),
    right: &[File { path: "main.pr", text: "\
use first from \"a\"
use second from \"b\"

event client started()

component App
  derive one = first
  derive two = second
  on started
    leave
  action leave
    exit
" }, File { path: "a.pr", text: "\
resource value: number  needs client
derive first = value
" }, File { path: "b.pr", text: "\
resource total: number  needs server
derive second = total
" }],
};
