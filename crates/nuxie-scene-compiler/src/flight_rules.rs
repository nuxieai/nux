//! The rules a Magic Move flight reads of its elements, owned here so every
//! compiler reads the same answers: Hero's pair rule, whether the lower of
//! two copies holds or the two crossfade; each flying version's size mode;
//! and whether a match's two copies share one outline in flight. Each is
//! written over plain facts of an element, never over a project's rows;
//! each compiler reads its own source into these facts.
use crate::image_box::ImageBoxFit;

/// How a flying version takes its size between its two poses (A33). Its
/// value is what a unit's slots carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeMode {
    /// Scales the version as it flies.
    Scale = 0,
    /// Lays the version out at its flight box on every frame.
    LayOut = 1,
}

/// What a flying version's root is, as its size mode reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeKind {
    Text,
    Icon,
    /// A picture, a box, a component's placement, or anything else.
    Other,
}

impl SizeMode {
    /// Text and icons scale. A picture refits its box as it grows, so its
    /// crop and corners hold, and boxes and components lay out so their
    /// corners and children reflow. A unit of two or more roots is a
    /// transferable component's placement, which lays out.
    pub fn of(root: SizeKind) -> Self {
        match root {
            SizeKind::Text | SizeKind::Icon => Self::Scale,
            SizeKind::Other => Self::LayOut,
        }
    }

    /// The value a unit's slots carry.
    pub fn value(self) -> u32 {
        self as u32
    }
}

/// One copy of a match flown as two copies, as Hero's pair rule reads it
/// (`MatchPreprocessor.swift:45-71`, `forceNonFade` and `isNonOpaque`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairCopy<'a> {
    /// Its own opacity, `None` when unset.
    pub opacity: Option<f32>,
    /// Whether anything binds its opacity.
    pub opacity_bound: bool,
    pub kind: CopyKind<'a>,
}

/// What kind of element a copy is, as the pair rule reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CopyKind<'a> {
    /// A placement of a component, with its Opaque setting: false only
    /// when its `frame.json` says `"opaque": false` (UNIV-7084).
    Placement { opaque: bool },
    /// A box: a `div` or `button` with no text, vector, video or picture of
    /// its own.
    Box(BoxPaint<'a>),
    /// Text, a picture, a video, an icon, or anything else. Never solid on
    /// its own.
    Other,
}

/// What a box keeps inside itself and paints.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxPaint<'a> {
    /// Its `overflow` shorthand and each axis value, as written.
    pub overflow: Option<&'a str>,
    pub overflow_x: Option<&'a str>,
    pub overflow_y: Option<&'a str>,
    pub has_children: bool,
    /// Its own background color, ARGB.
    pub background_color: Option<u32>,
    pub background_gradient: bool,
    /// Whether one of its children is a picture that fills it
    /// ([`fills`]).
    pub filled_by_picture: bool,
}

/// A child of a box, as [`fills`] reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxChild<'a> {
    /// An `img`, not a video.
    pub picture: bool,
    pub position: Option<&'a str>,
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub width: Option<&'a str>,
    pub height: Option<&'a str>,
    /// No corner radius of its own on any corner.
    pub square: bool,
    pub fit: Option<ImageBoxFit>,
}

/// Hero's pair rule, read with the least paint that gives Hero's answers
/// (decision 314): of a match flown as two copies, the lower copy holds at
/// full strength under the upper when both copies are solid; otherwise the
/// two crossfade. Each copy is read on its own, so the answer is the same
/// whichever is on top, and corners and shadows never refuse a hold.
pub fn holds(a: &PairCopy, b: &PairCopy) -> bool {
    solid(a) && solid(b)
}

/// One copy is solid: at full strength by its own opacity, with no opacity
/// binding (Hero's `alpha < 1`), and either a placement of a component that
/// is opaque, or a box that keeps what it draws inside itself (it clips both
/// ways or has no children) and paints its whole box: an opaque background
/// color of its own, or a picture child that fills it edge to edge. Hero
/// reads each view's own opaque flag and alpha; our files carry that flag
/// for a component as its Opaque setting and for a box only through paint.
/// Nothing else is read: no ancestor, timeline, other binding, theme color,
/// border, see-through pixel, drawn fill, corner or shadow.
pub fn solid(copy: &PairCopy) -> bool {
    if copy.opacity_bound || copy.opacity.is_some_and(|opacity| opacity != 1.0) {
        return false;
    }
    match copy.kind {
        CopyKind::Placement { opaque } => opaque,
        CopyKind::Box(paint) => {
            (clips(&paint) || !paint.has_children) && (opaque_background(&paint) || paint.filled_by_picture)
        }
        CopyKind::Other => false,
    }
}

/// Each axis has a value and every value set is `hidden`, so the box clips
/// both ways whichever of the shorthand and an axis value wins.
fn clips(paint: &BoxPaint) -> bool {
    [paint.overflow, paint.overflow_x, paint.overflow_y]
        .iter()
        .all(|value| value.is_none_or(|value| value == "hidden"))
        && (paint.overflow.is_some() || (paint.overflow_x.is_some() && paint.overflow_y.is_some()))
}

/// An opaque background color with no gradient.
fn opaque_background(paint: &BoxPaint) -> bool {
    paint.background_color.is_some_and(|argb| argb >> 24 == 0xff) && !paint.background_gradient
}

/// A picture child fills its box edge to edge, as AppStoreCard's card photo
/// does: an `img`, not a video, absolute at the box's top left, 100% by
/// 100%, cover or fill, with no corner of its own. CityGuide's photo rounds
/// its own corners by 4 pt inside a square card, so it leaves the card's
/// corners clear.
pub fn fills(child: &BoxChild) -> bool {
    child.picture
        && child.position == Some("absolute")
        && child.left == Some(0.0)
        && child.top == Some(0.0)
        && child.width == Some("100%")
        && child.height == Some("100%")
        && child.square
        && matches!(child.fit, Some(ImageBoxFit::Cover | ImageBoxFit::Fill))
}

/// One copy of a match, as the outline rule reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineCopy {
    /// Its version's size mode.
    pub size_mode: SizeMode,
    /// Every radius it has is written as a plain value: none is animated,
    /// bound or set two ways.
    pub plain: bool,
    /// Its corner radii in points, top left, top right, bottom right and
    /// bottom left, 0 where a corner has none in points.
    pub radii: [f32; 4],
}

/// Whether a match's two copies share one outline in flight: all their
/// versions draw one rounded box whose corners run from the outgoing
/// copy's to the incoming one's. They share when both copies can and their
/// corners differ; the answer is the two sets of corners, the outgoing
/// copy's first. A match that doesn't share keeps each version's own
/// corners.
pub fn shared_outline(outgoing: &OutlineCopy, incoming: &OutlineCopy) -> Option<[[f32; 4]; 2]> {
    let (from, to) = (outline(outgoing)?, outline(incoming)?);
    (from != to).then_some([from, to])
}

/// A copy's corners, when it can share an outline: it lays out, since
/// under Scale mode the box would be drawn stretched; its radii are plain;
/// and each corner is finite and not below 0, since a corner below 0 would
/// turn the shared box off for its frame. Anything this can't be sure of
/// doesn't share.
pub fn outline(copy: &OutlineCopy) -> Option<[f32; 4]> {
    (copy.size_mode == SizeMode::LayOut
        && copy.plain
        && copy.radii.iter().all(|corner| corner.is_finite() && *corner >= 0.0))
        .then_some(copy.radii)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plans' card: a childless box with an opaque background.
    fn card() -> PairCopy<'static> {
        PairCopy {
            opacity: None,
            opacity_bound: false,
            kind: CopyKind::Box(BoxPaint { background_color: Some(0xff3a_4f7a), ..BoxPaint::default() }),
        }
    }

    fn with_paint(paint: impl FnOnce(&mut BoxPaint<'static>)) -> PairCopy<'static> {
        let mut copy = card();
        let CopyKind::Box(ref mut box_paint) = copy.kind else { unreachable!() };
        paint(box_paint);
        copy
    }

    /// AppStoreCard's photo, filling its card.
    fn photo() -> BoxChild<'static> {
        BoxChild {
            picture: true,
            position: Some("absolute"),
            left: Some(0.0),
            top: Some(0.0),
            width: Some("100%"),
            height: Some("100%"),
            square: true,
            fit: Some(ImageBoxFit::Cover),
        }
    }

    #[test]
    fn two_solid_copies_hold_and_one_that_is_not_crossfades() {
        assert!(holds(&card(), &card()));
        let faded = PairCopy { opacity: Some(0.5), ..card() };
        assert!(!holds(&card(), &faded) && !holds(&faded, &card()), "read on each copy, whichever is on top");
        assert!(!holds(&card(), &PairCopy { opacity_bound: true, ..card() }), "a bound opacity");
        assert!(holds(&card(), &PairCopy { opacity: Some(1.0), ..card() }), "an opacity written as 1 is full strength");
        assert!(!holds(&card(), &with_paint(|paint| paint.background_color = Some(0x803a_4f7a))), "a see-through card");
        assert!(!holds(&card(), &with_paint(|paint| paint.background_gradient = true)), "a gradient");
    }

    #[test]
    fn a_placement_reads_its_opaque_setting_and_other_kinds_are_never_solid() {
        let placement = |opaque| PairCopy { kind: CopyKind::Placement { opaque }, ..card() };
        assert!(solid(&placement(true)));
        assert!(!solid(&placement(false)));
        assert!(!solid(&PairCopy { opacity: Some(0.9), ..placement(true) }));
        assert!(!solid(&PairCopy { kind: CopyKind::Other, ..card() }));
    }

    #[test]
    fn a_box_keeps_its_drawing_inside_when_it_clips_both_ways_or_has_no_children() {
        assert!(!solid(&with_paint(|paint| paint.has_children = true)), "an unclipped child can draw past it");
        let clipped = |overflow, x, y| {
            with_paint(|paint| {
                paint.has_children = true;
                (paint.overflow, paint.overflow_x, paint.overflow_y) = (overflow, x, y);
            })
        };
        assert!(solid(&clipped(Some("hidden"), None, None)));
        assert!(solid(&clipped(None, Some("hidden"), Some("hidden"))));
        assert!(!solid(&clipped(Some("hidden"), Some("visible"), None)), "clipped on one axis only");
        assert!(!solid(&clipped(None, Some("hidden"), None)), "an axis with no value");
    }

    #[test]
    fn a_picture_that_fills_the_box_with_square_corners_paints_it() {
        assert!(fills(&photo()));
        assert!(fills(&BoxChild { fit: Some(ImageBoxFit::Fill), ..photo() }));
        assert!(!fills(&BoxChild { square: false, ..photo() }), "CityGuide's rounded photo");
        assert!(!fills(&BoxChild { height: Some("90%"), ..photo() }), "short of the box");
        assert!(!fills(&BoxChild { fit: Some(ImageBoxFit::Contain), ..photo() }), "contained");
        assert!(!fills(&BoxChild { picture: false, ..photo() }), "a video");
        assert!(!fills(&BoxChild { position: None, ..photo() }), "in flow");
        let painted = with_paint(|paint| {
            paint.background_color = None;
            paint.has_children = true;
            paint.overflow = Some("hidden");
            paint.filled_by_picture = true;
        });
        assert!(solid(&painted));
    }

    #[test]
    fn text_and_icons_scale_and_everything_else_lays_out() {
        assert_eq!(SizeMode::of(SizeKind::Text).value(), 0);
        assert_eq!(SizeMode::of(SizeKind::Icon).value(), 0);
        assert_eq!(SizeMode::of(SizeKind::Other), SizeMode::LayOut);
        assert_eq!(SizeMode::LayOut.value(), 1);
    }

    /// A card rounded by 16 points.
    fn rounded() -> OutlineCopy {
        OutlineCopy { size_mode: SizeMode::LayOut, plain: true, radii: [16.0; 4] }
    }

    #[test]
    fn a_rounded_copy_and_a_square_one_share_an_outline_from_the_outgoing_corners() {
        let square = OutlineCopy { radii: [0.0; 4], ..rounded() };
        assert_eq!(shared_outline(&rounded(), &square), Some([[16.0; 4], [0.0; 4]]));
        assert_eq!(shared_outline(&square, &rounded()), Some([[0.0; 4], [16.0; 4]]));
        let one_corner = OutlineCopy { radii: [16.0, 16.0, 16.0, 4.0], ..rounded() };
        assert_eq!(shared_outline(&rounded(), &one_corner), Some([[16.0; 4], [16.0, 16.0, 16.0, 4.0]]));
        assert_eq!(shared_outline(&rounded(), &rounded()), None, "equal corners keep their own");
    }

    #[test]
    fn a_copy_that_scales_is_not_plain_or_has_a_corner_it_cannot_draw_shares_none() {
        let square = OutlineCopy { radii: [0.0; 4], ..rounded() };
        assert_eq!(outline(&rounded()), Some([16.0; 4]));
        assert_eq!(shared_outline(&OutlineCopy { size_mode: SizeMode::Scale, ..rounded() }, &square), None, "scaled");
        assert_eq!(shared_outline(&rounded(), &OutlineCopy { plain: false, ..square }), None, "a bound radius");
        assert_eq!(outline(&OutlineCopy { radii: [16.0, 16.0, -1.0, 16.0], ..rounded() }), None, "below 0");
        assert_eq!(outline(&OutlineCopy { radii: [f32::NAN, 16.0, 16.0, 16.0], ..rounded() }), None, "not finite");
    }
}
