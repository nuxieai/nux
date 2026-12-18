#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 38;
pub(crate) const WRITTEN: &[&str] = &["SvgPaintKeyedTwice"];

/// A paint of a shape in a drawing keyed by two animations: a part's own,
/// and that of a part above it, or of the `svg`, that passes the paint
/// down to it (UNIV-7827).
pub const SVG_PAINT_KEYED_TWICE: Kind = Kind {
    id: "svg.paint_keyed_twice",
    unit: Unit::Place,
    rule: "A paint of a shape in an `svg` is keyed by one animation: the part's own, or the one on a part above it that passes the paint down to it.",
    fix: "Key the paint in one place: on the part or on the one above it. A part that writes its own paint takes nothing from above, so its own animation alone keys it.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes glow\n  from fill=#16a34a\n  to fill=#22c55e\n\nkeyframes flash\n  from fill=#ffffff\n  to fill=#16a34a\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        g fill=#16a34a animation=\"glow 1s infinite alternate\"\n          circle cx=12 cy=12 r=8 animation=\"flash 0.4s\"\n"
        )),
        "\"flash 0.4s\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes glow\n  from fill=#16a34a\n  to fill=#22c55e\n\nkeyframes flash\n  from fill=#ffffff\n  to fill=#16a34a\n",
        "      svg viewBox=\"0 0 24 24\" width=24\n        g fill=#16a34a animation=\"glow 1s infinite alternate\"\n          circle cx=12 cy=12 r=8 fill=#16a34a animation=\"flash 0.4s\"\n"
    )),
};
