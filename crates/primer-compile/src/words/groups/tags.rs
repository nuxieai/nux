#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 13;

pub(crate) const TAGS: &[&str] = &[
    "column", "row", "box", "stack", SCROLL, SPACER, "text", IMAGE, SYMBOL, SVG, VIDEO, "button", INPUT, TOGGLE, SLIDER, SELECT, OPTION,
    PROGRESS, OVERLAY,
];

/// The language's tags a view is not drawn with: each is read, and refused by
/// its name (`view.tag_draws`), and the words page does not offer it. A
/// view draws none of them until the emitter and the engine do; each then
/// leaves this list.
pub(crate) const UNDRAWN_TAGS: &[&str] = &[];

/// The tags a message offers an author: [`TAGS`] but [`UNDRAWN_TAGS`].
pub(crate) fn offered_tags() -> impl Iterator<Item = &'static str> {
    TAGS.iter().copied().filter(|tag| !UNDRAWN_TAGS.contains(tag)) // unmetered: a fixed list of words
}

/// The tag for a scrollable container.
pub(crate) const SCROLL: &str = "scroll";

/// The tag for the space left over in a row or column: a `box`
/// whose look starts with `flex-grow` 1.
pub(crate) const SPACER: &str = "spacer";

/// The tag for a picture: `image "assets/hero.jpg"`, a file of the
/// Experience's folder by its path.
pub(crate) const IMAGE: &str = "image";

/// `fit="cover"`: how an `image`'s picture fills its box.
pub(crate) const FIT: &str = "fit";

/// The words `fit` takes, as CSS's `object-fit` spells them.
pub(crate) const COVER: &str = "cover";

pub(crate) const CONTAIN: &str = "contain";

pub(crate) const FILL: &str = "fill";

/// The tag for an icon.
pub(crate) const SYMBOL: &str = "symbol";

/// The tag for a video: `video "assets/intro.mp4"`, a file of the
/// Experience's folder by its path.
pub(crate) const VIDEO: &str = "video";

/// The tag for a field of typed text.
pub(crate) const INPUT: &str = "input";

/// The tag for a switch.
pub(crate) const TOGGLE: &str = "toggle";

/// The tag for a track with a handle.
pub(crate) const SLIDER: &str = "slider";

/// The tag for a choice of the `option`s beneath it.
pub(crate) const SELECT: &str = "select";

/// The tag for one choice of a `select`.
pub(crate) const OPTION: &str = "option";

/// The tag for a bar that shows how far along something is.
pub(crate) const PROGRESS: &str = "progress";

/// The tag a person presses, which a screen reader names.
pub(crate) const BUTTON: &str = "button";

/// The tag that lays one child over another; only its children are pinned
/// ([`PINS`]).
pub(crate) const STACK: &str = "stack";

/// The tag for a top-layer popover or tooltip anchored to an element in the
/// same component or `for` row (`overlay anchor="--info"`).
pub(crate) const OVERLAY: &str = "overlay";

/// The tags a role other than [`RADIO`] goes on: those that hold
/// elements and draw nothing of their own.
pub(crate) const CONTAINERS: &[&str] = &["box", "column", "row", "stack"];

pub(crate) const WORDS: &[Word] = &[
    word("column", Place::Tag, "Lays out the elements beneath it from top to bottom.", HELLO),
    word("row", Place::Tag, "Lays out the elements beneath it side by side.", TOUR),
    word("box", Place::Tag, "Holds the elements beneath it as one area, laid out from top to bottom.", TOUR),
    word("stack", Place::Tag, "Lays the elements beneath it one over another: the first element or use straight under it with no pin sizes it, and the rest float over it.", TOUR),
    word(SCROLL, Place::Tag, "Holds elements that scroll when they are longer than the space it is given.", TOUR),
    word("spacer", Place::Tag, "Takes the space left over in its row or column.", TOUR),
    word("text", Place::Tag, "Shows text: quoted after it, a value, or bare with `text` runs beneath it as one paragraph.", HELLO),
    word(IMAGE, Place::Tag, "Shows a picture from the folder, named in quotes by its path: `image \"assets/hero.jpg\"`.", TOUR),
    word(SYMBOL, Place::Tag, "An icon by name, such as `symbol \"close\"`.", ICON),
    word(
        SVG,
        Place::Tag,
        "A drawing written in the view: its parts on the lines beneath it, by SVG's tags and attributes, such as `circle cx=12 cy=12 r=10`.",
        DRAWING,
    ),
    word(VIDEO, Place::Tag, "Plays a video from the folder, named in quotes by its path: `video \"assets/intro.mp4\"`.", VIDEO_CLIP),
    word("button", Place::Tag, "Shows the elements beneath it as one control, which runs its `press=` action when it is tapped.", HELLO),
    word(INPUT, Place::Tag, "A field the person types into. It shows its `value=` and runs its `change=` action on every edit.", FIELD),
    word(TOGGLE, Place::Tag, "A switch control that shows `checked=` (`boolean`) and runs its `change=` action with the new boolean when tapped.", CONTROLS),
    word(SLIDER, Place::Tag, "A track with a handle that shows `value=` (`number`) between `min=` and `max=`, running `change=` as it moves.", CONTROLS),
    word(SELECT, Place::Tag, "A choice picker that shows the matching `option` for `value=` (`string`) and runs `change=` with the chosen value.", CONTROLS),
    word(OPTION, Place::Tag, "One choice inside a `select`, with its `value=` (`string`) and the label shown for it.", CONTROLS),
    word(PROGRESS, Place::Tag, "A bar that shows progress for `value=` (`number`) out of `max=` (default `100`).", CONTROLS),
    word(OVERLAY, Place::Tag, "A top-layer popover or tooltip positioned relative to a matching `anchor=\"--name\"` in the same component or `for` row.", OVERLAY_AND_FOCUS),
];
