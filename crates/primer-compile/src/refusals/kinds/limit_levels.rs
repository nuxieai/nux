#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 220;
pub(crate) const READER: bool = true;

/// PROPOSED: a line nested deeper than [`crate::limits::MAX_LEVELS`].
pub const LIMIT_LEVELS: Kind = Kind {
    id: "limit.levels",
    unit: Unit::Place,
    rule: "Lines nest at most 32 levels deep.",
    fix: "Nest it less deeply: move part of it into a component of its own.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      column
        column
          column
            column
              column
                column
                  column
                    column
                      column
                        column
                          column
                            column
                              column
                                column
                                  column
                                    column
                                      column
                                        column
                                          column
                                            column
                                              column
                                                column
                                                  column
                                                    column
                                                      column
                                                        column
                                                          column
                                                            column
                                                              column
                                                                text \"deep\"
"), "text \"deep\"", 0, Stage::Reading),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      column
        column
          column
            column
              column
                column
                  column
                    column
                      column
                        column
                          column
                            column
                              column
                                column
                                  column
                                    column
                                      column
                                        column
                                          column
                                            column
                                              column
                                                column
                                                  column
                                                    column
                                                      column
                                                        column
                                                          column
                                                            column
                                                              text \"deep\"
"),
};
