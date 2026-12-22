//! `svg.group_opacity`: an `opacity` on a part of a drawing that fades
//! more than one shape, or a shape's fill and its stroke, each on its own
//! where they overlap ([`crate::check`]'s drawing, UNIV-7784). The engine
//! fades each shape under a node by the node's opacity, never the shapes
//! together, so where two overlap the one beneath shows through. The edit
//! writes the fade into the paints, `fill-opacity` and `stroke-opacity`,
//! which draws as the program draws now and says so.

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Checked, ElementDecl, SymbolContour, SymbolShape, SymbolStroke, ViewNode};
use crate::refusals::{Edit, File, Mark};
use crate::words;

/// The program the row's example gets the warning in: a ring filled and
/// stroked, faded by its `opacity`.
const WARNED: &str = concat!(
    "\
routes nav
  done \"/\"

event client finished()

component Finished
  on finished
    show

  action show
    nav = push(nav, path(\"done\"))

  action close
    exit

  view
",
    // On a line of its own, so the emitter's test of its loops
    // reads it as text.
    "    for e in stack(nav) key=e.id\n",
    "      Done(close=close)

component Done
  props
    close: action

  view
    column
      svg viewBox=\"0 0 24 24\" width=48
        circle cx=12 cy=12 r=10 fill=#16a34a stroke=#14532d stroke-width=2 opacity=0.5
      button press=close
        text \"Close\"
",
);

/// The same program with the fade in its paints.
const QUIET: &str = concat!(
    "\
routes nav
  done \"/\"

event client finished()

component Finished
  on finished
    show

  action show
    nav = push(nav, path(\"done\"))

  action close
    exit

  view
",
    // On a line of its own, so the emitter's test of its loops
    // reads it as text.
    "    for e in stack(nav) key=e.id\n",
    "      Done(close=close)

component Done
  props
    close: action

  view
    column
      svg viewBox=\"0 0 24 24\" width=48
        circle cx=12 cy=12 r=10 fill=#16a34a stroke=#14532d stroke-width=2 fill-opacity=0.5 stroke-opacity=0.5
      button press=close
        text \"Close\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "svg.group_opacity",
    rule: "`opacity` on a `g` fades each part under it on its own, and on a shape with both a fill and a stroke it fades each of them on its own, so where they overlap the one beneath shows through.",
    fix: "Put the `opacity` on each part that does not overlap another, or give the parts colors that already hold their fade, such as `fill-opacity=0.5`, where they overlap.",
    warned: Example { files: &[File { path: "main.pr", text: WARNED }], root: "main", at: Mark { file: "main", text: "opacity=0.5", nth: 0 }, assets: &[], targets: &[] },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// The fix of a fade an animation keys (UNIV-7827), given at its
/// `animation=`.
const KEYED_FIX: &str = "Key `opacity` on each part that does not overlap another, or key `fill` and `stroke` with colors that hold the fade.";

/// Each part of a drawing whose `opacity` fades shapes that overlap, or a
/// shape's fill and stroke, warned at its `opacity`, or at its
/// `animation=` when that keys it.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut warned = Vec::new();
    for component in meter.each(&program.components) {
        for node in meter.each(&component.view) {
            nodes(program, node, component.file.0, meter, &mut warned);
        }
    }
    warned
}

/// The drawings of `node` and beneath it, in `file`.
fn nodes(program: &Checked, node: &ViewNode, file: usize, meter: &Meter, warned: &mut Vec<Warned>) {
    match node {
        ViewNode::Element(element) => {
            if let Some(svg) = &element.svg {
                for part in meter.each(&svg.parts) {
                    parts(program, part, file, meter, warned);
                }
            }
            for child in meter.each(&element.children) {
                nodes(program, child, file, meter, warned);
            }
        }
        ViewNode::If { then, otherwise, .. } => {
            nodes(program, then, file, meter, warned);
            if let Some(otherwise) = otherwise {
                nodes(program, otherwise, file, meter, warned);
            }
        }
        ViewNode::Match { cases, .. } => {
            for case in meter.each(cases) {
                nodes(program, &case.shows, file, meter, warned);
            }
        }
        ViewNode::Use(used) => {
            for child in meter.each(&used.children) {
                nodes(program, child, file, meter, warned);
            }
        }
        ViewNode::For(row) => {
            let children = if row.inline { &row.body } else { &row.row.children };
            for child in meter.each(children) {
                nodes(program, child, file, meter, warned);
            }
        }
        ViewNode::Children { .. } => {}
    }
}

/// `element`, a part, and the parts beneath it, each warned when its
/// `opacity`, written or keyed, fades what overlaps.
fn parts(program: &Checked, element: &ElementDecl, file: usize, meter: &Meter, warned: &mut Vec<Warned>) {
    let Some(part) = &element.part else { return };
    let tag = element.tag.text.as_str();
    // Its fade as written, and the block that keys one.
    let written = part.faded.as_ref().filter(|_| part.opacity < 1.0);
    // Its own animation, or one it joins as a heading of that block names
    // it, warned at its player's `animation=`.
    let keyed = meter.each(element.keying()).find_map(|animation| {
        let block = program.keyframes.get(animation.keyframes)?;
        meter.each(animation.keyed(block)).any(|frame| meter.each(&frame.keys).any(|key| key.property == "opacity")).then_some((animation.span, block.name.text.as_str()))
    });
    // What fades: `{fade}` stands for how the message names it.
    let what = (written.is_some() || keyed.is_some()).then(|| {
        if tag == words::SVG_GROUP {
            let mut drawn = Vec::new();
            shapes(element, meter, &mut drawn);
            // Each pair of its shapes compared, and each shape once: when
            // the work left does not hold them, none is compared, and the
            // work is left for the drawings after this one.
            let pairs = drawn.len().saturating_mul(drawn.len().saturating_sub(1)) / 2;
            let compared = meter.room(pairs.saturating_add(drawn.len()));
            let found = if compared { overlap(&drawn, meter) } else { None };
            found
                .map(Faded::Overlap)
                // The work could not compare them: warned all the same, so
                // a fade that shows is never missed, in words that claim no
                // overlap.
                .or_else(|| (!compared || meter.out()).then(|| first_two(element)).flatten().map(Faded::Among))
                .or_else(|| painted_both(element, meter).map(Faded::Both))
        } else {
            meter.each(&part.shapes).any(fill_and_stroke).then_some(Faded::Own)
        }
    });
    if let Some(what) = what.flatten() {
        if let Some(faded) = written {
            let message = what.said("`opacity` on this", tag, "fades");
            meter.charge(message.len());
            let write = faded.alone.then(|| Edit { at: faded.at, text: format!("fill-opacity={value} stroke-opacity={value}", value = faded.value) });
            warned.push(Warned { file, at: faded.at, kind: KIND, message, fix: Cow::Borrowed(KIND.fix), write, also: Vec::new() });
        }
        if let Some((at, block)) = keyed {
            let message = what.said(&format!("`{block}` keys `opacity` on this"), tag, "which fades");
            meter.charge(message.len());
            warned.push(Warned { file, at, kind: KIND, message, fix: Cow::Borrowed(KEYED_FIX), write: None, also: Vec::new() });
        }
    }
    for child in meter.each(&part.parts) {
        parts(program, child, file, meter, warned);
    }
}

/// What a fade fades each on its own, as its warning says it.
enum Faded {
    /// Two parts of a `g` that overlap, the one beneath first.
    Overlap((String, String)),
    /// The first two parts of a `g` that draw, the work having run out
    /// before any were compared.
    Among((String, String)),
    /// The fill and stroke of a part beneath a `g`.
    Both(String),
    /// The shape's own fill and stroke.
    Own,
}

impl Faded {
    /// The warning, its fade said as `{fading} {tag}` followed by `{fades}`:
    /// "`opacity` on this `g` fades" or "`breathe` keys `opacity` on this
    /// `g`, which fades".
    fn said(&self, fading: &str, tag: &str, fades: &str) -> String {
        let comma = if fades.starts_with("which") { "," } else { "" };
        match self {
            Self::Overlap((one, two)) => format!("{fading} `{tag}`{comma} {fades} {one} and {two} each on its own, and they overlap, so {one} shows through {two}"),
            Self::Among((one, two)) => format!("{fading} `{tag}`{comma} {fades} each of its shapes on its own, {one} and {two} among them: where two overlap, the one beneath shows through"),
            Self::Both(name) => format!("{fading} `{tag}`{comma} {fades} the fill and the stroke of {name} each on its own, so the fill shows through the stroke"),
            Self::Own => format!("{fading} `{tag}`{comma} {fades} its fill and its stroke each on its own, so the fill shows through the stroke"),
        }
    }
}

/// Each shape beneath `element`, a part, in the order drawn, with the part
/// it is of, named for a message, and the box it covers in the
/// `viewBox`'s units.
fn shapes(element: &ElementDecl, meter: &Meter, drawn: &mut Vec<(String, [f64; 4])>) {
    let Some(part) = &element.part else { return };
    for shape in meter.each(&part.shapes) {
        if let Some(bounds) = covered(shape, part.frame, meter) {
            drawn.push((named(element), bounds));
        }
    }
    for child in meter.each(&part.parts) {
        shapes(child, meter, drawn);
    }
}

/// `element`, a part, named for a message: by its `id`, or by its tag and
/// line.
fn named(element: &ElementDecl) -> String {
    match &element.id {
        Some(id) => format!("`{}`", id.text),
        None => format!("the `{}` on line {}", element.tag.text, element.span.start.line),
    }
}

/// Whether `shape` paints both a fill and a stroke that show.
fn fill_and_stroke(shape: &SymbolShape) -> bool {
    shape.fill.is_some_and(|paint| paint.color >> 24 != 0) && shape.stroke.is_some_and(|stroke| stroke.paint.color >> 24 != 0)
}

/// The first part beneath `element`, or `element` itself, with a shape
/// that paints both a fill and a stroke, named for a message.
fn painted_both(element: &ElementDecl, meter: &Meter) -> Option<String> {
    let part = element.part.as_ref()?;
    if meter.each(&part.shapes).any(fill_and_stroke) {
        return Some(named(element));
    }
    meter.each(&part.parts).find_map(|child| painted_both(child, meter))
}

/// The box `shape` covers in the `viewBox`'s units, `frame` taking its
/// points there, left, top, right and bottom, each handle in it and its
/// stroke's width around it: none when it paints nothing.
fn covered(shape: &SymbolShape, frame: [f64; 6], meter: &Meter) -> Option<[f64; 4]> {
    let [a, b, c, d, e, f] = frame;
    let bounds = covered_own(shape, meter)?;
    // Its own box's corners in the `viewBox`, and the box around them.
    let [left, top, right, bottom] = bounds;
    let corners = [(left, top), (right, top), (left, bottom), (right, bottom)];
    let mut held: Option<[f64; 4]> = None;
    for (x, y) in corners { // unmetered: four
        let (x, y) = (a * x + c * y + e, b * x + d * y + f);
        let one = held.get_or_insert([x, y, x, y]);
        *one = [one[0].min(x), one[1].min(y), one[2].max(x), one[3].max(y)];
    }
    held
}

/// The box `shape` covers in its own units, each handle in it and its
/// stroke's width around it: none when it paints nothing.
fn covered_own(shape: &SymbolShape, meter: &Meter) -> Option<[f64; 4]> {
    let fill = shape.fill.is_some_and(|paint| paint.color >> 24 != 0);
    let stroke = shape.stroke.filter(|stroke| stroke.paint.color >> 24 != 0);
    if !fill && stroke.is_none() {
        return None;
    }
    let mut bounds: Option<[f64; 4]> = None;
    let contours: &[SymbolContour] = &shape.contours;
    for contour in meter.each(contours.iter().chain(shape.stroke_contours.iter().flatten())) {
        for vertex in meter.each(&contour.vertices) {
            let points = [
                (vertex.x, vertex.y),
                (vertex.x + vertex.in_distance * vertex.in_rotation.cos(), vertex.y + vertex.in_distance * vertex.in_rotation.sin()),
                (vertex.x + vertex.out_distance * vertex.out_rotation.cos(), vertex.y + vertex.out_distance * vertex.out_rotation.sin()),
            ];
            for (x, y) in points { // unmetered: three
                let held = bounds.get_or_insert([x, y, x, y]);
                *held = [held[0].min(x), held[1].min(y), held[2].max(x), held[3].max(y)];
            }
        }
    }
    let pad = stroke.map_or(0.0, |stroke| stroke.width / 2.0 * reach(&stroke));
    bounds.map(|[left, top, right, bottom]| [left - pad, top - pad, right + pad, bottom + pad])
}

/// How far past its line `stroke` can paint, in half its width, so a box
/// padded by it holds all it paints: a miter join reaches out to its
/// miter limit, Rive's 4, the only one a drawing takes (the walk refuses
/// any other `stroke-miterlimit`); a square cap reaches a corner, √2; a
/// round or bevel join and a round or butt cap reach 1.
fn reach(stroke: &SymbolStroke) -> f64 {
    const MITER: u32 = 0;
    const SQUARE: u32 = 2;
    const MITER_LIMIT: f64 = 4.0;
    let join = if stroke.join == MITER { MITER_LIMIT } else { 1.0 };
    let cap = if stroke.cap == SQUARE { std::f64::consts::SQRT_2 } else { 1.0 };
    join.max(cap)
}

/// The first two parts beneath `group` that draw a shape, in the order
/// drawn, named for a message: for the warning given when the work runs
/// out before an overlap is found, so it reads with no meter left. None
/// when fewer than two draw one.
fn first_two(group: &ElementDecl) -> Option<(String, String)> {
    let mut named_parts = Vec::new();
    let mut waiting = vec![group];
    // It stops at the second part that draws a shape.
    // unmetered: each part once, each charged as it was read
    while let Some(element) = waiting.pop() {
        let Some(part) = &element.part else { continue };
        if !part.shapes.is_empty() {
            named_parts.push(named(element));
            if named_parts.len() == 2 {
                let two = named_parts.pop()?;
                return Some((named_parts.pop()?, two));
            }
        }
        waiting.extend(part.parts.iter().rev()); // unmetered: a part's own parts, each charged as it was read
    }
    None
}

/// The first two of `drawn` whose boxes overlap, the one beneath first.
fn overlap(drawn: &[(String, [f64; 4])], meter: &Meter) -> Option<(String, String)> {
    for (index, (one, a)) in meter.each(drawn.iter().enumerate()) {
        for (two, b) in meter.each(drawn.iter().skip(index + 1)) {
            if a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3] {
                return Some((one.clone(), two.clone()));
            }
        }
    }
    None
}
