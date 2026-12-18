#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 400;

pub const TRANSITION_CHOSEN: Kind = Kind {
    id: "transition.chosen",
    unit: Unit::Place,
    rule: "An element eases its changes one way, whatever its state: its `transition` is the same in each style `class=` chooses and in a style's `:disabled` and `:checked` parts.",
    fix: "Write the `transition` once: on the element, or in a style both choices start from with `from`.",
    wrong: wrong(
        main!(eased_home!(
            "
style Plan
  padding=16 border-width=1 border-color=#d1d5db transition=\"border-color 200ms ease-out\"

style Chosen
  padding=16 border-width=1 border-color=#2f7d63
",
            "      button press=choose class=(chosen ? Chosen : Plan)"
        )),
        "class=(chosen ? Chosen : Plan)",
        0,
        Stage::Checking
    ),
    right: main!(eased_home!(
        "
style Plan
  padding=16 border-width=1 border-color=#d1d5db transition=\"border-color 200ms ease-out\"

style Chosen from Plan
  border-color=#2f7d63
",
        "      button press=choose class=(chosen ? Chosen : Plan)"
    )),
};
