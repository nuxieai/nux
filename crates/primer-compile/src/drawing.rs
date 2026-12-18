//! The drawing of an icon a `symbol` names, handed to the compiler by
//! whoever runs it, beside the folder's asset rows: the compiler holds no
//! drawing of its own. A drawing is an icon set's own: its set, its name,
//! the size of its view box, and its SVG body, the shapes inside the
//! `<svg>` element with no element around them. [`Drawing::read`] turns it
//! into shapes as a `symbol` draws them, each paint saying whether it is
//! left to the current color, so it follows the element's `color`.

use rive_compiler_svg::{VectorContour, VectorIcon, VectorShape, parse_vector_icon};

use crate::checked::{SymbolClip, SymbolContour, SymbolPaint, SymbolShape, SymbolStroke, SymbolVertex};

/// One icon's drawing: the set it is of (`lucide`), its name in that set
/// (`x`), the width and height of its view box, which starts at 0, 0, and
/// its SVG body.
#[derive(Debug, Clone, Copy)]
pub struct Drawing<'a> {
    pub set: &'a str,
    pub name: &'a str,
    pub width: f64,
    pub height: f64,
    pub body: &'a str,
}

/// Two drawings are the same when every part is, a side by its bits: so a
/// drawing is equal to itself whatever its sides hold, and a kind's
/// example, which holds drawings, compares as its other parts do.
impl PartialEq for Drawing<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.set == other.set && self.name == other.name && self.width.to_bits() == other.width.to_bits() && self.height.to_bits() == other.height.to_bits() && self.body == other.body
    }
}

impl Eq for Drawing<'_> {}

/// The color a drawing is read in. Each paint left to the current color
/// is marked so, whatever this is, and keeps its own opacity in its color;
/// opaque, so that opacity is the paint's alone.
const READ_IN: u32 = 0xff00_0000;

impl Drawing<'_> {
    /// The drawing's shapes, in its view box: its body inside an `<svg>`
    /// of its width and height, read by the same reader the editor's own
    /// icons are. What the reader cannot draw is said, by the reader's
    /// own words.
    pub fn read(&self) -> Result<VectorIcon, String> {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">{body}</svg>",
            width = self.width,
            height = self.height,
            body = self.body,
        );
        parse_vector_icon(&svg, READ_IN).map_err(|error| error.to_string())
    }

    /// The drawing's shapes as a `symbol` holds them ([`crate::checked::Symbol`]): each
    /// contour, paint, stroke and clip as [`Self::read`] gives it, in the
    /// view box's own units. A gradient is not drawn by a `symbol`, so a
    /// drawing with one is said not to read, never drawn without it; no
    /// drawing of the six sets has one. Nor does a drawing whose view box
    /// is not a size, each side a number above 0.
    pub(crate) fn shapes(&self) -> Result<Vec<SymbolShape>, String> {
        let sized = |side: f64| side.is_finite() && side > 0.0;
        if !sized(self.width) || !sized(self.height) {
            return Err(format!("its view box, {} by {}, is not a size", self.width, self.height));
        }
        let icon = self.read()?;
        let mut shapes = Vec::new();
        for shape in icon.shapes {
            if shape.fill_gradient.is_some() || shape.stroke_gradient.is_some() {
                return Err("it draws a gradient, which a `symbol` does not draw".to_owned());
            }
            shapes.push(symbol_shape(shape));
        }
        Ok(shapes)
    }
}

/// A shape the reader gives, as a `symbol` or a part of an `svg` holds it:
/// its gradients, which neither draws, left out.
pub(crate) fn symbol_shape(shape: VectorShape) -> SymbolShape {
    SymbolShape {
        contours: contours(shape.contours),
        fill: shape.fill.map(|paint| SymbolPaint { color: paint.color, current: paint.current_color }),
        fill_rule: shape.fill_rule,
        stroke: shape.stroke.map(|stroke| SymbolStroke {
            paint: SymbolPaint { color: stroke.color, current: stroke.current_color },
            width: stroke.width,
            cap: stroke.cap,
            join: stroke.join,
        }),
        stroke_contours: shape.stroke_contours.map(contours),
        dash: shape.dash,
        dash_keyed: false,
        trim: None,
        clips: shape.clips.into_iter().map(|clip| SymbolClip { fill_rule: clip.fill_rule, contours: contours(clip.contours) }).collect(), // unmetered: a shape's clips, charged by the caller
    }
}

/// `read`, a reader's contours, as a `symbol` holds them.
fn contours(read: Vec<VectorContour>) -> Vec<SymbolContour> {
    read.into_iter()
        .map(|contour| SymbolContour {
            closed: contour.closed,
            is_hole: contour.is_hole,
            path_flags: contour.path_flags,
            vertices: contour
                .vertices
                .into_iter()
                .map(|vertex| SymbolVertex {
                    x: vertex.x,
                    y: vertex.y,
                    in_rotation: vertex.in_rotation,
                    in_distance: vertex.in_distance,
                    out_rotation: vertex.out_rotation,
                    out_distance: vertex.out_distance,
                })
                .collect(),
        })
        .collect()
}
