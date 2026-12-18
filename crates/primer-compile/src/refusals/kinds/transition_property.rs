#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 396;

pub const TRANSITION_PROPERTY: Kind = Kind {
    id: "transition.property",
    unit: Unit::Place,
    rule: "A transition names a property of the look with values between two: `opacity`, a size, a padding or margin, a color, `border-radius`, `border-width`, `font-size`, `line-height`, `letter-spacing`, `translate`, `scale` or `rotate`; or `all`.",
    fix: "Name a property that eases, or `all`; for CSS's `transform`, name `translate`, `scale` or `rotate`, each on its own.",
    wrong: wrong(main!(eased_home!("", "      button press=choose scale=(chosen ? 1.04 : 1) transition=\"transform 200ms ease-out\"")), "transform", 0, Stage::Checking),
    right: main!(eased_home!("", "      button press=choose scale=(chosen ? 1.04 : 1) transition=\"scale 200ms ease-out\"")),
};
