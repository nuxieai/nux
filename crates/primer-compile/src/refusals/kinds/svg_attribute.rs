#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 31;
pub(crate) const WRITTEN: &[&str] = &["SvgStyleAttribute", "SvgPartClass", "SvgPlaced", "SvgTransformOnSvg", "SvgPartPress", "SvgPartLabel"];

/// An attribute a part, or an `svg`, does not take (UNIV-7784).
pub const SVG_ATTRIBUTE: Kind = Kind {
    id: "svg.attribute",
    unit: Unit::Place,
    rule: "A part takes its geometry and its paint by SVG's names, `transform`, `rotate`, `scale`, `translate`, `transform-origin`, `transform-box` and `id`, each an attribute of its own. An `svg` takes a box's look, `viewBox`, `preserveAspectRatio` and the paint its parts share.",
    fix: "Write the attribute the part takes; the refusal names the nearest.",
    wrong: wrong(main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316 strokeWidth=2\n")), "strokeWidth", 0, Stage::Checking),
    right: main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316 stroke-width=2\n")),
};
