#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 243;
pub(crate) const AT_EACH_PLACE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["PendingAlone", "SinceAlone", "WordNotValue", "ActionRead", "TaskRead", "ExternRead", "SendRead", "SourceReadShape", "SourceReadNamed", "SourceReadHeld", "ComponentRead", "StyleRead", "EventRead", "RequestAsValue", "RunsCalled", "NotCallable", "LineWord", "LineNotAction", "PropNotAction", "RunnableTask", "RunnableFill", "RunnablePress", "TagRead", "RunnableUse", "SendNotAnswered", "NotMutation", "MutationThenRole", "MutationElseRole", "ReadNotSource", "NotAsked", "CountCalled", "CountGiven", "StepNotExtern", "ExpectOwedRole", "ExpectStateRole", "ExpectStateRoute", "ExpectSentRole", "ExpectSentCall", "ExpectSentAnswered", "ExpectCalledRole", "ExpectCalledSend"];

/// PROPOSED: a name written where another kind of thing goes: an action
/// read as a value, a component written as a line, a value run as a line.
pub const NAME_WRONG_ROLE: Kind = Kind {
    id: "name.wrong_role",
    unit: Unit::Place,
    rule: "Each name is one kind of thing and is written only where that kind goes: a value where a value is read, a function or a shape where one is called for a value, an action or a send on a line that runs it, a mutation after `send`, a route in `path`, and a component on a row of the stack.",
    fix: "Use a name of the kind this place takes.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    Home
  view
    for e in stack(nav) key=e.id
      Home

component Home
"), "Home", 0, Stage::Checking),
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
"),
};
