#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 14;

/// Names an element: `id="title"`.
pub(crate) const ID: &str = "id";

/// The name every component's root object has: `primer_plan::Builder::component`
/// gives it, and an `if` at the top of a view is held by that object.
pub(crate) const ROOT_OBJECT: &str = "root";

/// The scene name of an object made for an element with no `id`: empty
/// text, which names no object, since no `id` may be empty.
pub(crate) const UNNAMED: &str = "";

/// Every name an object takes without an author writing it, which no `id`
/// may take (`name.reserved`): within a component, a scene name denotes
/// exactly one object.
pub(crate) const GIVEN_NAMES: &[&str] = &[ROOT_OBJECT, UNNAMED];

/// The event a tap gives: `press=buy`.
pub(crate) const PRESS: &str = "press";

/// The events an `input` runs an action on: each edit, and Return.
pub(crate) const INPUT_EVENTS: &[&str] = &[CHANGE, SUBMIT];

/// Other spellings of the end of an animation, which no element has: an
/// element runs an action when its animation ends on [`ANIMATIONEND`].
pub(crate) const OTHER_EVENTS: &[&str] = &["ended", "animationEnd", "animation-end", "transitionEnd", "transition-end"];

/// `placeholder="Username"`: the words an `input` shows while its value
/// is empty, and the key its binding writes.
pub(crate) const PLACEHOLDER: &str = "placeholder";

/// The property a `::placeholder` block's `color` is placed on, which
/// colors the placeholder. It is never written: a flat
/// `placeholder-color=` is refused with a hint to the block.
pub(crate) const PLACEHOLDER_COLOR: &str = "placeholder-color";

/// The property of a text's color, the one a `::placeholder` block takes.
pub(crate) const COLOR_PROPERTY: &str = "color";

/// `maxlength=20`: the most UTF-16 code units an `input` takes.
pub(crate) const MAXLENGTH: &str = "maxlength";

/// `autofocus=true`: asks the host to focus this `input` when its view presents.
pub(crate) const AUTOFOCUS: &str = "autofocus";

/// `autocomplete="one-time-code"`: autofill / suggestion hint for an `input`.
pub(crate) const AUTOCOMPLETE: &str = "autocomplete";

/// `return-key="done"`: keyboard action key label / glyph for an `input`.
pub(crate) const RETURN_KEY: &str = "return-key";

/// The most UTF-16 code units an `input` takes when no `maxlength` is written,
/// and the most a `maxlength` may give.
pub(crate) const MAXLENGTH_MOST: u32 = 16383;

/// The engine event a `press` is a handler of.
pub(crate) const TAP_EVENT: &str = "tap";

/// The key a binding of an element's content writes, and the attribute
/// that would give the content again.
///
/// PROVISIONAL, UNIV-6445: `text`, for the content of every tag. The plan
/// (section 5) names it for text.
pub(crate) const CONTENT_KEY: &str = "text";

/// The key a text's face worked out as the view runs is written by: its
/// weight and its slant as one text, the weight first, such as `700
/// italic`, as a font's line names a file ([`crate::checked::FaceDecl::Running`]).
/// No author writes it: the checker gives it from `font-weight` and
/// `font-style`.
pub(crate) const FACE_KEY: &str = "face";

/// The key a runtime `image <string>` element's asset address is written by
/// ([`crate::checked::RuntimePicture`]). No author writes it: the compiler
/// emits a binding under this key targeting `Image.assetId` with
/// `ValueKind::ImageAsset`.
pub(crate) const IMAGE_ASSET_KEY: &str = "image-asset";

/// The key a dynamic `video <expr>` element's video asset address is written by.
/// No author writes it: the compiler emits a binding under this key targeting
/// `Video.assetId` with `ValueKind::VideoAsset`.
pub(crate) const VIDEO_ASSET_KEY: &str = "video-asset";

/// The key a dynamic `video`'s `poster=<expr>` picture asset address is written by.
/// No author writes it: the compiler emits a binding under this key targeting
/// `Video.posterAssetId` with `ValueKind::ImageAsset`.
pub(crate) const VIDEO_POSTER_ASSET_KEY: &str = "video-poster-asset";

/// The tag that shows text, and the word after `expect` that reads the
/// text an element shows.
pub(crate) const TEXT: &str = "text";

/// The attributes a run of a paragraph takes: its `id`, its `class`,
/// its words (`text=`), its `press=`, and the text looks a run carries
/// of its own (`color`, `font-weight`, `font-style`, `font-family`).
pub(crate) const RUN_TAKES: [&str; 8] = [
    ID,
    CLASS,
    CONTENT_KEY,
    PRESS,
    COLOR_PROPERTY,
    FONT_WEIGHT,
    FONT_STYLE,
    FONT_FAMILY,
];

/// The text looks a paragraph hands to each of its runs wherever the
/// run gives none of its own, after `font=` is expanded into size and
/// weight.
pub(crate) const PARAGRAPH_INHERITED: [&str; 8] = [
    FONT_SIZE,
    "line-height",
    "letter-spacing",
    FONT_WEIGHT,
    FONT_STYLE,
    FONT_FAMILY,
    TEXT_DECORATION,
    TEXT_TRANSFORM,
];

/// `class=Card`: the style an element takes, or `(on ? CardOn :
/// Card)`, one of two.
pub(crate) const CLASS: &str = "class";

/// `disabled=busy`: a control that takes no press while it is true, and
/// the part of a style it takes then (`:disabled`).
pub(crate) const DISABLED: &str = "disabled";

/// `label="Close"`: what a screen reader says for an element.
pub(crate) const LABEL: &str = "label";

/// `role="group"`: what an element is to a screen reader.
pub(crate) const ROLE: &str = "role";

/// The role of a choice of one from a few, the one role a `button` takes.
pub(crate) const RADIO: &str = "radio";

/// `checked=on`: whether a radio is the chosen one, and the part of a
/// style it takes then (`:checked`).
pub(crate) const CHECKED: &str = "checked";

/// `poster="assets/intro.jpg"`: a picture shown by a `video` until it plays.
pub(crate) const POSTER: &str = "poster";

/// `autoplay=true`: whether a `video` starts playing when shown.
pub(crate) const AUTOPLAY: &str = "autoplay";

/// `muted=true`: whether a `video`'s sound is off.
pub(crate) const MUTED: &str = "muted";

/// `loop=true`: whether a `video` starts over at the end.
pub(crate) const LOOP: &str = "loop";

/// `paused=paused`: reactive boolean controlling whether a `video` is paused.
pub(crate) const PAUSED: &str = "paused";

/// `volume=0.8`: reactive gain in `0..=1` on a `video`.
pub(crate) const VOLUME: &str = "volume";

/// `audio="ambient" | "duck" | "exclusive"`: fixed audio session policy on a `video`.
pub(crate) const AUDIO: &str = "audio";

/// Allowed fixed values for `audio=` on a `video`.
pub(crate) const AUDIO_POLICIES: &[&str] = &["ambient", "duck", "exclusive"];

/// `playback-rate=1.5`: reactive playback rate in `0.25..=4.0` on a `video`.
pub(crate) const PLAYBACK_RATE: &str = "playback-rate";

/// `current-time=position`: reactive seek position in seconds (`>= 0`) on a `video`.
pub(crate) const CURRENT_TIME: &str = "current-time";

/// `ended=on_done`: 0-arg event on a `video` when playback reaches the end.
pub(crate) const VIDEO_ENDED: &str = primer_plan::property::words::VIDEO_ENDED;

/// `pause=on_pause`: 0-arg event on a `video` when playback pauses.
pub(crate) const VIDEO_PAUSE: &str = primer_plan::property::words::VIDEO_PAUSE;

/// `playing=on_playing`: 0-arg event on a `video` when playback starts or resumes.
pub(crate) const VIDEO_PLAYING: &str = primer_plan::property::words::VIDEO_PLAYING;

/// `timeupdate=on_time`: 1-arg (`number` seconds) event on a `video`.
pub(crate) const VIDEO_TIMEUPDATE: &str = primer_plan::property::words::VIDEO_TIMEUPDATE;

/// `durationchange=on_duration`: 1-arg (`number` seconds) event on a `video`.
pub(crate) const VIDEO_DURATIONCHANGE: &str = primer_plan::property::words::VIDEO_DURATIONCHANGE;

/// All events a `video` element raises.
pub(crate) const VIDEO_EVENTS: &[&str] = primer_plan::property::words::VIDEO_EVENTS;

/// Video attributes that are explicitly OUT of Nux (refused with guidance).
pub(crate) const VIDEO_REFUSED_LOOP_BOUNDS: &[&str] = &["loop-start", "loop-end"];
pub(crate) const VIDEO_REFUSED_LOADING: &[&str] = &["while-loading", "loading-timeout"];
pub(crate) const VIDEO_REFUSED_REENTRY: &str = "on-frame-return";
pub(crate) const VIDEO_REFUSED_CAPTIONS: &str = "captions";
pub(crate) const VIDEO_REFUSED_CROP: &str = "crop";

/// `appearance="platform"` or `appearance="custom"`: whether a control is
/// drawn by the platform as a native island or by our engine.
pub(crate) const APPEARANCE: &str = "appearance";

/// `step=5`: the interval a `slider`'s value snaps to.
pub(crate) const STEP: &str = "step";

/// `surface="web"`: on a row of `routes`, marks a route rendered on hosted web.
pub(crate) const SURFACE: &str = "surface";

/// `anchor="--info"`: declares a component-/row-scoped anchor name on an
/// element, or references that anchor on an `overlay`.
pub(crate) const ANCHOR: &str = "anchor";

/// `placement="bottom-start"`: preferred placement of an `overlay` relative to
/// its anchor.
pub(crate) const PLACEMENT: &str = "placement";

/// `offset=8`: gap in points between anchor edge and `overlay` edge.
pub(crate) const OFFSET: &str = "offset";

/// `flip=true`: whether an `overlay` flips to the opposite side and clamps
/// inside safe viewport bounds when clipped.
pub(crate) const FLIP: &str = "flip";

/// `dismiss=close_tip`: 0-arg action run when an `overlay` is dismissed by
/// outside tap/click, Escape key, or anchor unmount.
pub(crate) const DISMISS_ATTR: &str = "dismiss";

/// `trap-focus=true`: whether an `overlay` traps keyboard focus while open.
pub(crate) const TRAP_FOCUS: &str = "trap-focus";

/// `focus=(focused == some("email"))`: declarative desired focus boolean on a
/// focusable control (`input`, `button`, `toggle`, `slider`, `select`).
pub(crate) const FOCUS: &str = "focus";

/// `blur=clear_focus`: 0-arg action run when focus leaves a focusable control.
pub(crate) const BLUR: &str = "blur";

/// The attributes of a tag that are not style properties, which go
/// on the tag and never in a style.
pub(crate) const TAG_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, SWIPE_MODE, SWIPE_THRESHOLD, DRAG_CROSS_AXIS, DRAG_TIMELINE, SCROLL_AXIS, SCROLL_SNAP, SCROLL_SNAP_ALIGN, SCROLL_INDEX, SCROLL_TO, SCROLL_TIMELINE, ANIMATION_TIMELINE, ANIMATION_RANGE, LABEL, ROLE, DISABLED, CHECKED, COLOR_SCHEME, STATUS_BAR, HOME_BAR, "lines", FIT, POSTER, AUTOPLAY, PAUSED, MUTED, LOOP, VOLUME, AUDIO, PLAYBACK_RATE, CURRENT_TIME, APPEARANCE, VALUE, "type", PLACEHOLDER, MAXLENGTH, AUTOFOCUS, AUTOCOMPLETE, RETURN_KEY, MIN, MAX,
    STEP, ANCHOR, PLACEMENT, OFFSET, FLIP, DISMISS_ATTR, TRAP_FOCUS, FOCUS, BLUR, "script", "test_id",
];

pub(crate) const WORDS: &[Word] = &[
    word(ID, Place::Attribute, "Names an element with quoted text, which a test's steps name; no two elements of a component share one.", HELLO),
    word(PRESS, Place::Attribute, "Names the action the element runs when it is tapped.", HELLO),
    word(CLASS, Place::Attribute, "Gives an element a style's look: `class=Card`, or `class=(on ? CardOn : Card)`; its own attributes win.", PLANS),
    word(DISABLED, Place::Attribute, "On a control (`button`, `input`, `toggle`, `slider`, `select`, `option`), holds back interaction while true and applies `:disabled`.", PLANS),
    word(LABEL, Place::Attribute, "The words a screen reader says for an element, as text; `input`, `toggle`, `slider`, `select` and an unlabeled `button` have one.", PLANS),
    word(ROLE, Place::Attribute, "What a container is to a screen reader, as quoted text: `\"image\"`, `\"group\"`, `\"radiogroup\"` or `\"button\"`; on a `button`, `\"radio\"`.", PLANS),
    word(CHECKED, Place::Attribute, "On a `toggle` or a `button role=\"radio\"`, while true, it is on or chosen: a screen reader says so, and it takes its style's `:checked` look.", PLANS),
    word(APPEARANCE, Place::Attribute, "On an `input`, `button`, `toggle`, `slider` or `select`, whether the platform (`\"platform\"`) or our engine (`\"custom\"`) draws it.", CONTROLS),
    word(MIN, Place::Attribute, "On a `slider`, the least value it takes, a `number` (default `0`).", CONTROLS),
    word(MAX, Place::Attribute, "On a `slider`, the greatest value it takes, a `number` (default `100`).", CONTROLS),
    word(STEP, Place::Attribute, "On a `slider`, the positive `number` interval its value snaps to.", CONTROLS),
    word(FIT, Place::Attribute, "How an `image` or `video` fills its box, as quoted text: `\"cover\"`, `\"contain\"` or `\"fill\"`.", TOUR),
    word(POSTER, Place::Attribute, "On a `video`, a picture shown until playback or a seek begins: a quoted folder path, a generated address (`intro.poster`), or a `string` expression.", VIDEO_CLIP),
    word(AUTOPLAY, Place::Attribute, "On a `video`, whether it starts playing when shown (`true` or `false`, fixed when the plan is made). Cannot be combined with `paused=`.", VIDEO_CLIP),
    word(PAUSED, Place::Attribute, "On a `video`, a reactive `boolean` owning initial and live playback state. Cannot be combined with `autoplay=`.", VIDEO_PLAYBACK),
    word(MUTED, Place::Attribute, "On a `video`, a reactive `boolean` controlling whether its sound is off.", VIDEO_CLIP),
    word(LOOP, Place::Attribute, "On a `video`, a reactive `boolean` controlling whether it starts over at the end.", VIDEO_CLIP),
    word(VOLUME, Place::Attribute, "On a `video`, a reactive `number` from `0` to `1` controlling gain (retained while `muted=true`).", VIDEO_PLAYBACK),
    word(AUDIO, Place::Attribute, "On a `video`, fixed audio session policy: `\"ambient\"` (default), `\"duck\"`, or `\"exclusive\"`.", VIDEO_PLAYBACK),
    word(PLAYBACK_RATE, Place::Attribute, "On a `video`, a reactive `number` from `0.25` to `4.0` controlling playback speed.", VIDEO_PLAYBACK),
    word(CURRENT_TIME, Place::Attribute, "On a `video`, a reactive `number` of seconds to seek to whenever the value changes.", VIDEO_PLAYBACK),
    word(VIDEO_ENDED, Place::Attribute, "On a `video`, the 0-arg action run when playback reaches the end.", VIDEO_PLAYBACK),
    word(VIDEO_PAUSE, Place::Attribute, "On a `video`, the 0-arg action run when playback pauses.", VIDEO_PLAYBACK),
    word(VIDEO_PLAYING, Place::Attribute, "On a `video`, the 0-arg action run when playback starts or resumes.", VIDEO_PLAYBACK),
    word(VIDEO_TIMEUPDATE, Place::Attribute, "On a `video`, the action receiving the current time in seconds (`number`), throttled around 4 Hz.", VIDEO_PLAYBACK),
    word(VIDEO_DURATIONCHANGE, Place::Attribute, "On a `video`, the action receiving the media duration in seconds (`number`).", VIDEO_PLAYBACK),
    word(ANCHOR, Place::Attribute, "Declares a component-/row-scoped dashed anchor (`anchor=\"--info\"`) on an element, or targets that anchor on an `overlay`.", OVERLAY_AND_FOCUS),
    word(PLACEMENT, Place::Attribute, "On an `overlay`, preferred side and alignment relative to its anchor (`\"top\"`, `\"bottom-start\"`, `\"left\"`, `\"right-end\"`, etc.; default `\"bottom\"`).", OVERLAY_AND_FOCUS),
    word(OFFSET, Place::Attribute, "On an `overlay`, fixed gap in points between the anchor edge and overlay edge (default `8`).", OVERLAY_AND_FOCUS),
    word(FLIP, Place::Attribute, "On an `overlay`, fixed boolean controlling auto-flip and safe-area clamping when clipped (default `true`).", OVERLAY_AND_FOCUS),
    word(DISMISS_ATTR, Place::Attribute, "On an `overlay`, 0-arg action run on outside tap/click, Escape key, or anchor unmount.", OVERLAY_AND_FOCUS),
    word(TRAP_FOCUS, Place::Attribute, "On an `overlay`, fixed boolean trapping keyboard focus inside the overlay while open (default `false`).", OVERLAY_AND_FOCUS),
    word(FOCUS, Place::Attribute, "On a focusable control (`input`, `button`, `toggle`, `slider`, `select`), reactive `boolean` controlling desired focus state.", OVERLAY_AND_FOCUS),
    word(BLUR, Place::Attribute, "On a focusable control (`input`, `button`, `toggle`, `slider`, `select`), 0-arg action run when the user or OS moves focus away.", OVERLAY_AND_FOCUS),
    word(
        ANIMATION,
        Place::Attribute,
        "Plays a `keyframes` block on an element from when it is shown, as CSS's shorthand writes it: `animation=\"breathe 1.6s ease-in-out infinite\"`.",
        MOTION,
    ),
    word(
        ANIMATIONEND,
        Place::Attribute,
        "Names the action an element runs when the animation it plays ends, once: `animationend=reveal`. Its animation plays once, never `infinite`.",
        MOTION_ENDS,
    ),
    word(
        ANIMATIONCUE,
        Place::Attribute,
        concat!(
            "Names the action an element runs each time the animation it plays reaches its block's `",
            crate::cue_word!(),
            "=` time: `",
            crate::animation_cue_word!(),
            "=add_ten`."
        ),
        MOTION_CUES,
    ),
    word(
        SURFACE,
        Place::Attribute,
        "On a row of `routes`, marks where that route runs: `surface=\"web\"` runs on hosted web instead of native.",
        WEB_SURFACE,
    ),
];
