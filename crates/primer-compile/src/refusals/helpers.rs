//! Shared example fixtures, macros, and remedy strings used across refusal kinds.

use super::{Example, File, Mark, Stage};

/// An example of one file, `main.pr`, the root.
macro_rules! main {
    ($text:expr) => {
        &[File { path: "main.pr", text: $text }]
    };
}
pub(crate) use main;

/// A program of two files: `main.pr`, the root's file, and the tests
/// beside it in `main.test.pr`.
macro_rules! tested {
    ($main:expr, $tests:expr) => {
        &[File { path: "main.pr", text: $main }, File { path: "main.test.pr", text: $tests }]
    };
}
pub(crate) use tested;

/// A wrong program whose root is `main`, refused at the `nth` `text` of
/// `main`, at `stage`.
pub(crate) const fn wrong(files: &'static [File], text: &'static str, nth: usize, stage: Stage) -> Example {
    wrong_in(files, "main", text, nth, stage)
}

/// A wrong program whose root is `main`, refused at the `nth` `text` of
/// `file`, at `stage`.
pub(crate) const fn wrong_in(files: &'static [File], file: &'static str, text: &'static str, nth: usize, stage: Stage) -> Example {
    Example { files, root: "main", at: Mark { file, text, nth }, stage, padding: 0, assets: &[], drawings: &[], libraries: &[], standalone: false, catalog: None, declared_capabilities: None }
}

/// [`wrong`], in a folder that also holds `assets`, which its right
/// program is handed too.
pub(crate) const fn wrong_with(files: &'static [File], assets: &'static [crate::Asset<'static>], text: &'static str, nth: usize, stage: Stage) -> Example {
    Example { files, root: "main", at: Mark { file: "main", text, nth }, stage, padding: 0, assets, drawings: &[], libraries: &[], standalone: false, catalog: None, declared_capabilities: None }
}

/// [`wrong`], with `drawings` handed in beside it, which its right
/// program is handed too.
pub(crate) const fn wrong_drawn(files: &'static [File], drawings: &'static [crate::Drawing<'static>], text: &'static str, nth: usize, stage: Stage) -> Example {
    Example { files, root: "main", at: Mark { file: "main", text, nth }, stage, padding: 0, assets: &[], drawings, libraries: &[], standalone: false, catalog: None, declared_capabilities: None }
}

/// [`wrong_in`], with external declaration library modules handed in beside it.
pub(crate) const fn wrong_with_libraries(
    files: &'static [File],
    libraries: &'static [File],
    file: &'static str,
    text: &'static str,
    nth: usize,
    stage: Stage,
) -> Example {
    Example { files, root: "main", at: Mark { file, text, nth }, stage, padding: 0, assets: &[], drawings: &[], libraries, standalone: false, catalog: None, declared_capabilities: None }
}

/// [`wrong`], checked under the standalone target platform (`--standalone`).
pub(crate) const fn wrong_standalone(files: &'static [File], text: &'static str, nth: usize, stage: Stage) -> Example {
    Example { files, root: "main", at: Mark { file: "main", text, nth }, stage, padding: 0, assets: &[], drawings: &[], libraries: &[], standalone: true, catalog: None, declared_capabilities: None }
}

/// [`wrong_with_libraries`], checked under an explicit [`crate::CatalogSpec`]
/// and optional `[capabilities].required` allowlist.
pub(crate) const fn wrong_with_catalog(
    files: &'static [File],
    libraries: &'static [File],
    catalog: crate::CatalogSpec<'static>,
    declared_capabilities: Option<&'static [&'static str]>,
    file: &'static str,
    text: &'static str,
    nth: usize,
    stage: Stage,
) -> Example {
    Example {
        files,
        root: "main",
        at: Mark { file, text, nth },
        stage,
        padding: 0,
        assets: &[],
        drawings: &[],
        libraries,
        standalone: catalog.standalone,
        catalog: Some(catalog),
        declared_capabilities,
    }
}

/// What `view.unknown_attribute` says for `appearance=` on a non-control tag.
pub(crate) const APPEARANCE_NOT_CONTROL_FIX: &str = "Write `appearance=` on an `input`, `button`, `toggle`, `slider` or `select`.";

/// What `control.appearance` says for `appearance="none"`.
pub(crate) const CONTROL_APPEARANCE_NONE_FIX: &str = "Write `appearance=\"custom\"` for our engine's control, or `appearance=\"platform\"` for the platform's own.";

/// What `control.appearance` says for `appearance="auto"`.
pub(crate) const CONTROL_APPEARANCE_AUTO_FIX: &str = "Omit `appearance=` to use the control's default (`\"platform\"` on `input`, `\"custom\"` on `button`, `toggle`, `slider` and `select`), or write `appearance=\"platform\"` or `appearance=\"custom\"`.";

/// What `view.unknown_attribute` says for `fit` on a `symbol`.
pub(crate) const SYMBOL_FIT: &str = "An icon is always drawn whole; size it with `width` or `height`.";

/// What `view.unknown_attribute` says for `loop-start=` or `loop-end=` on a `video`.
pub(crate) const VIDEO_LOOP_BOUNDS_FIX: &str = "Leave out loop bounds; trim the clip or loop the whole video with `loop=true`.";

/// What `view.unknown_attribute` says for `while-loading=` or `loading-timeout=` on a `video`.
pub(crate) const VIDEO_LOADING_FIX: &str = "Leave out loading attributes; components reveal immediately, and `poster=` holds a still frame while loading.";

/// What `view.unknown_attribute` says for `on-frame-return=` on a `video`.
pub(crate) const VIDEO_REENTRY_FIX: &str = "Leave out `on-frame-return`; re-entry follows normal Nux stack and component lifetime.";

/// What `view.unknown_attribute` says for `captions=` on a `video`.
pub(crate) const VIDEO_CAPTIONS_FIX: &str = "Leave out `captions` and compose timed text overlays in a `stack` using `timeupdate=` and `text`.";

/// What `view.unknown_attribute` says for `crop=` on a `video`.
pub(crate) const VIDEO_CROP_FIX: &str = "Leave out `crop` and use `fit=\"cover\"`, `\"contain\"` or `\"fill\"` with box clipping (`overflow=\"hidden\"`, `border-radius`).";

// What `svg.tag` says to write for each tag it names.

/// What `svg.tag` says for a `text`, a `tspan` or a `textPath`.
pub(crate) const SVG_TAG_TEXT: &str = "Put a `text` beside the `svg` in a `stack`, pinned where its words go.";

/// What `svg.tag` says for an `image`.
pub(crate) const SVG_TAG_IMAGE: &str = "Put an `image` beside the `svg` in a `stack`.";

/// What `svg.tag` says for a `symbol` or a `use`.
pub(crate) const SVG_TAG_REUSE: &str = "Draw the part where it shows, as a `path` or a `g` of its own.";

/// What `svg.tag` says for `defs`, a gradient, a `stop` or a `pattern`.
pub(crate) const SVG_TAG_PAINT: &str = "Fill the part with one color, as `fill=#f97316` or a token of the theme.";

/// What `svg.tag` says for a `clipPath` or a `mask`.
pub(crate) const SVG_TAG_CUT: &str = "Draw only what shows, as a `path` of its own.";

/// What `svg.tag` says for a `marker`.
pub(crate) const SVG_TAG_MARKER: &str = "Draw the marker as a part of its own at the line's end.";

/// What `svg.tag` says for a `filter` and its `fe` tags.
pub(crate) const SVG_TAG_FILTER: &str = "Leave the filter out; a drawing is its parts' fills and strokes.";

/// What `svg.tag` says for a `style`.
pub(crate) const SVG_TAG_STYLE: &str = "Write each property on the part as an attribute of its own, as `fill=#f97316`.";

/// What `svg.tag` says for a `foreignObject`, a tag of a view or a
/// component.
pub(crate) const SVG_TAG_BESIDE: &str = "Put it beside the `svg` in a `stack`.";

// What `svg.attribute` says to write for each case it names.

/// What `svg.attribute` says for `style=` on a part.
pub(crate) const SVG_STYLE_ATTRIBUTE: &str = "Write each property as an attribute of its own, as `fill=#f97316`.";

/// What `svg.attribute` says for `class=` on a part.
pub(crate) const SVG_PART_CLASS: &str = "Write the attributes on the part, or on a `g` around the parts that share them.";

/// What `svg.attribute` says for `x` or `y` on an `svg`.
pub(crate) const SVG_PLACED: &str = "Place the `svg` with its margins, or pin it in a `stack` with `top=` and `left=`.";

/// What `svg.attribute` says for `transform` on an `svg`.
pub(crate) const SVG_TRANSFORM_ON_SVG: &str = "Write the `transform` on a `g` around the drawing's parts.";

/// What `svg.attribute` says for `press=` on a part.
pub(crate) const SVG_PART_PRESS: &str = "Put `press=` on the `svg`, or on a `button` around it.";

/// What `svg.attribute` says for `label=` on a part.
pub(crate) const SVG_PART_LABEL: &str = "Put `label=` on the `svg`.";

/// What `drag-timeline.not_draggable` says for an `input`, which takes no swipe.
pub(crate) const DRAG_TIMELINE_ON_INPUT: &str = "Move `-primer-drag-timeline=` to a `box` around the `input` and add `swiperight=` or `swipeleft=` there.";

/// What `drag-timeline.not_draggable` says for a part inside an `svg`, which takes no swipe.
pub(crate) const DRAG_TIMELINE_ON_SVG_PART: &str = "Move `-primer-drag-timeline=` to the `svg` or a `box` around it, and add `swiperight=` or `swipeleft=` there.";

// What `svg.not_written_out` says to write for each case it names.

/// What `svg.not_written_out` says for an `if`, a `for` or a `match`
/// inside an `svg`.
pub(crate) const SVG_IF_INSIDE: &str = "Write an `svg` under each side of the `if`, each with the parts it draws.";

/// What `svg.not_written_out` says for a `title` whose words are worked
/// out as the view runs.
pub(crate) const SVG_TITLE_WORDS: &str = "Write the words out, or give the `svg` a `label=` worked out as the view runs.";

/// The view of a `Home` of the examples of a drawing, with `$line`, an
/// `svg` and its parts written as lines of the `column`, and `$state`
/// lines of `Home` above its `props`.
macro_rules! svg_home {
    ($state:literal, $line:literal) => {
        concat!(
            "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
",
            $state,
            "  props
    close: action
  view
    column
",
            $line,
            "      button press=close
        text \"Close\"
"
        )
    };
}
pub(crate) use svg_home;

/// A program of the examples of a keyed drawing: `$block` a `keyframes`
/// block above the components, and `$line` its view's lines as in
/// [`svg_home`].
macro_rules! svg_keyed {
    ($block:literal, $line:literal) => {
        concat!(
            "\
routes nav
  home \"/\"

event client started()

",
            $block,
            "
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
",
            $line,
            "      button press=close
        text \"Close\"
"
        )
    };
}
pub(crate) use svg_keyed;

/// The drawing of the examples, right.
pub(crate) const SVG_RIGHT: &[File] = main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316\n"));

/// The programs of the examples of a `symbol`: one app, its view the one
/// line that differs.
pub(crate) const MAIN_XMARK: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button press=close label=\"Close\"
        symbol \"xmark\"
");

pub(crate) const MAIN_CLOSE: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button press=close label=\"Close\"
        symbol \"close\"
");

pub(crate) const MAIN_SHARE: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button press=close label=\"Close\"
        symbol \"close\" width=\"50%\"
");

pub(crate) const MAIN_SIZED: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button press=close label=\"Close\"
        symbol \"close\" width=32
");

/// An offer on two of the person's devices: the program the refusals of
/// a test's `on` lines are written against.
macro_rules! two_devices {
    () => {
        "use app_opened from \"nux/app\"

routes nav
  offer \"/\"

component Offer
  on app_opened
    once(show)

  action show
    nav = push(nav, path(\"offer\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Deal(close=close)  presentation=\"sheet\" swipe=\"close\"

component Deal
  props
    close: action

  view
    column
      text \"Half off this week.\" id=\"title\"
      button id=\"close\" press=close
        text \"Not now\"
"
    };
}
pub(crate) use two_devices;

// The ids split from the broad ones (UNIV-6505): each names one mistake.

pub(crate) const LONG_PATH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// The view of a `Home` of the examples of a library's tag: "Welcome
/// back" and "to Pro", each a `text` of its own, and `$line` the lines
/// of a `text-motion` beneath them, as lines of the `column`; `$use` the
/// file's `use` line, and `$after` what the file declares after `Home`.
macro_rules! tag_home {
    ($use:literal, $line:literal) => {
        tag_home!($use, $line, "")
    };
    ($use:literal, $line:literal, $after:literal) => {
        concat!(
            $use,
            "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      text \"Welcome back\" id=\"hello\"
      text \"to Pro\" id=\"plan\"
",
            $line,
            "      button press=close
        text \"Close\"
",
            $after
        )
    };
}
pub(crate) use tag_home;

/// [`tag_home`] with the words of "Welcome back" lowered and faded from
/// its second word on.
pub(crate) const TAG_RIGHT: &[File] = main!(tag_home!("use text-motion, text-range from \"nux/text\"\n", "      text-motion target=\"hello\" y=12 opacity=0\n        text-range unit=\"word\" offset=0.5\n"));

/// The folder the examples of a picture are written in: a photograph
/// and a font.
pub(crate) const PICTURES: &[crate::Asset<'static>] = &[
    crate::Asset { path: "assets/brand.ttf", kind: crate::AssetKind::Font, bytes: 2_048 },
    crate::Asset { path: "assets/hero.jpg", kind: crate::AssetKind::Picture { width: 1200, height: 800 }, bytes: 4_096 },
];

/// [`PICTURES`], and a picture wider than the phone reads.
pub(crate) const WIDE_PICTURE: &[crate::Asset<'static>] = &[
    crate::Asset { path: "assets/hero.jpg", kind: crate::AssetKind::Picture { width: 1200, height: 800 }, bytes: 4_096 },
    crate::Asset { path: "assets/panorama.jpg", kind: crate::AssetKind::Picture { width: 9_000, height: 600 }, bytes: 4_096 },
];

/// The folder the examples of a video are written in: a poster picture and
/// a video file.
pub(crate) const VIDEOS: &[crate::Asset<'static>] = &[
    crate::Asset { path: "assets/intro.jpg", kind: crate::AssetKind::Picture { width: 1280, height: 720 }, bytes: 4_096 },
    crate::Asset { path: "assets/intro.mp4", kind: crate::AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
];

/// The folder the examples of a font are written in: a font's regular
/// file and its bold one, in the order of their paths.
pub(crate) const FONTS: &[crate::Asset<'static>] = &[
    crate::Asset { path: "assets/brand-bold.ttf", kind: crate::AssetKind::Font, bytes: 2_048 },
    crate::Asset { path: "assets/brand.ttf", kind: crate::AssetKind::Font, bytes: 2_048 },
];

pub(crate) const MAIN_PARAGRAPH: &[File] = main!("\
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
  view
    column
      text font-size=16
        text \"Then \"
        text \"$4.99\" font-weight=700
        text \" a month.\"
");

pub(crate) const MAIN_PARAGRAPH_HOLDS: &[File] = main!("\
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
  view
    column
      text font-size=16
        text \"Then \"
        box
");

pub(crate) const MAIN_RUN_HOLDS: &[File] = main!("\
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
  view
    column
      text font-size=16
        text \"Then \"
          text \"$4.99\" font-weight=700
");

pub(crate) const MAIN_RUN_PROPERTY: &[File] = main!("\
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
  view
    column
      text
        text \"Then \"
        text \"$4.99\" font-size=20 font-weight=700
");

pub(crate) const MAIN_WORDS_AND_RUNS: &[File] = main!("\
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
  view
    column
      text \"Then \"
        text \"$4.99\" font-weight=700
");

/// The programs of the examples of a picture: one app, its view the one
/// line that differs.
pub(crate) const MAIN_HERO: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      image \"assets/hero.jpg\" width=320
");

pub(crate) const MAIN_PHOTO: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      image \"assets/photo.jpg\" width=320
");

pub(crate) const MAIN_BRAND: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      image \"assets/brand.ttf\" width=320
");

pub(crate) const MAIN_PANORAMA: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      image \"assets/panorama.jpg\" width=320
");

pub(crate) const MAIN_VALUE: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      image hero width=320
");

pub(crate) const MAIN_FIT_READ: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state filled = \"cover\"
  view
    column
      image \"assets/hero.jpg\" width=320 fit=filled
");

pub(crate) const MAIN_COVER: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      image \"assets/hero.jpg\" width=320 fit=\"cover\"
");

pub(crate) const MAIN_HOLDS: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      image \"assets/hero.jpg\" width=320
        text \"Good morning\"
");

pub(crate) const MAIN_STACKED: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      stack
        image \"assets/hero.jpg\" width=320
        text \"Good morning\"
");

// The router of a `routes` table, and the root's view that lists its
// stack. The programs below share their parts.
macro_rules! router_top {
    () => {
        "routes nav\n  paywall \"/paywall\"\n\nevent client started()\n\ncomponent App\n  on started\n    open\n"
    };
}
pub(crate) use router_top;

macro_rules! router_open {
    () => {
        "  action open\n    nav = push(nav, path(\"paywall\"))\n"
    };
}
pub(crate) use router_open;

macro_rules! router_close {
    () => {
        "  action close\n    exit\n"
    };
}
pub(crate) use router_close;

macro_rules! router_view {
    () => {
        "  view\n    for e in stack(nav) key=e.id\n      Paywall(close=close)\n"
    };
}
pub(crate) use router_view;

macro_rules! router_paywall {
    () => {
        "\ncomponent Paywall\n  props\n    close: action\n  view\n    button id=\"close\" press=close\n      text \"Close\"\n"
    };
}
pub(crate) use router_paywall;

macro_rules! router_base {
    () => {
        concat!(router_top!(), router_open!(), router_close!(), router_view!(), router_paywall!())
    };
}
pub(crate) use router_base;

/// A root whose view lists its stack with the row `row`, beneath its `for`.
macro_rules! router_row {
    ($row:expr) => {
        concat!(router_top!(), router_open!(), router_close!(), "  view\n    for e in stack(nav) key=e.id\n      ", $row, "\n", router_paywall!())
    };
}
pub(crate) use router_row;

/// A router whose one route takes a parameter, opened by `open`.
macro_rules! router_detail {
    ($open:expr) => {
        concat!(
            "routes nav\n  detail \"/detail/:id\"\n\nevent client started()\n\ncomponent App\n  on started\n    open\n  action open\n    nav = push(nav, ",
            $open,
            ")\n",
            router_close!(),
            "  view\n    for e in stack(nav) key=e.id\n      Detail(which=e.params.id, close=close)\n\ncomponent Detail\n  props\n    which: string\n    close: action\n  view\n    button id=\"close\" press=close\n      text which\n"
        )
    };
}
pub(crate) use router_detail;

/// A root whose row hands its `Paywall` a `title` worked out by `title`.
macro_rules! router_titled {
    ($title:expr) => {
        concat!(
            router_top!(),
            router_open!(),
            router_close!(),
            "  view\n    for e in stack(nav) key=e.id\n      Paywall(close=close, title=",
            $title,
            ")\n",
            "\ncomponent Paywall\n  props\n    close: action\n    title: string\n  view\n    button id=\"close\" press=close\n      text title\n"
        )
    };
}
pub(crate) use router_titled;

/// A router whose rows are `$rows`, the first `shop`, with `plan` nested
/// under it, both shown by `Paywall`; `show` runs `$show`.
macro_rules! router_nesting {
    ($rows:expr, $show:expr) => {
        concat!(
            "routes nav\n",
            $rows,
            "\nevent client started()\n\ncomponent App\n  on started\n    show\n  action show\n    ",
            $show,
            "\n",
            router_close!(),
            "  view\n    for e in stack(nav) key=e.id\n      if e.name == \"shop\"\n        Paywall(close=close)\n      if e.name == \"plan\"\n        Paywall(close=close)\n",
            router_paywall!()
        )
    };
}
pub(crate) use router_nesting;

/// The line that brings `navigate` from `nux/app`.
macro_rules! navigate_use {
    () => {
        "use navigate from \"nux/app\"\n\n"
    };
}
pub(crate) use navigate_use;

/// A root of a table with `paywall` and `plans`, and `$rows` after them,
/// which shows `paywall` when `started` happens; `$members` are written
/// after its `on started` line, and `$cases` after the two rows of its
/// view, both shown by `Paywall`. `$use` comes first: with the
/// two-argument form, [`navigate_use`] and no other cases.
macro_rules! navigate_root {
    ($use:expr, $rows:expr, $cases:expr, $members:expr) => {
        concat!(
            $use,
            "routes nav\n  paywall \"/paywall\"\n  plans \"/plans\"\n",
            $rows,
            "\nevent client started()\n\ncomponent App\n  on started\n    begin\n",
            $members,
            "  action begin\n    nav = push(nav, path(\"paywall\"))\n",
            router_close!(),
            "  view\n    for e in stack(nav) key=e.id\n      if e.name == \"paywall\"\n        Paywall(close=close)\n      if e.name == \"plans\"\n        Paywall(close=close)\n",
            $cases,
            router_paywall!()
        )
    };
    ($rows:expr, $members:expr) => {
        navigate_root!(navigate_use!(), $rows, "", $members)
    };
}
pub(crate) use navigate_root;

/// The view's row for a `notfound` row of `routes`.
macro_rules! notfound_case {
    () => {
        "      if e.name == \"notfound\"\n        Paywall(close=close)\n"
    };
}
pub(crate) use notfound_case;

/// The root hears an opened link's address with `follow`, which goes to
/// the location it matched.
macro_rules! navigate_hears {
    () => {
        "  on navigate\n    follow\n  action follow(to: Location)\n    nav = go(nav, to)\n"
    };
}
pub(crate) use navigate_hears;

/// A test that opens a link to the plans with the step `$step`.
macro_rules! navigate_test {
    ($step:expr) => {
        concat!("test \"a link opens the plans\"\n  event started\n  ", $step, "\n  expect route plans\n")
    };
}
pub(crate) use navigate_test;

/// A root that shows one page, which the refusals of the lines that set
/// what a test starts with are written against.
macro_rules! settings_base {
    () => {
        "routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    button id=\"close\" press=close
      text \"Close\"
"
    };
}
pub(crate) use settings_base;

/// A program of the examples of `scroll-timeline`, `animation-timeline`
/// and `animation-range`: `$header` and `$body` inside `Home`'s column.
macro_rules! scroll_home {
    ($header:literal, $body:literal) => {
        concat!(
            "\
routes nav
  home \"/\"

event client started()

keyframes shrink
  0% padding-top=40
  100% padding-top=12

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column height=\"100%\"
",
            $header,
            "
",
            $body,
            "
"
        )
    };
}
pub(crate) use scroll_home;

/// A program of the examples of `transition=`: `$styles` above the
/// components, and `$button` the line of a plan a person chooses, its
/// words beneath it.
macro_rules! eased_home {
    ($styles:literal, $button:literal) => {
        concat!(
            "\
routes nav
  home \"/\"

event client started()
",
            $styles,
            "
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state chosen = false
  action choose
    chosen = not chosen
  view
    column padding=24 gap=12
",
            $button,
            "
        text \"Yearly\"
      button press=close
        text \"Close\"
"
        )
    };
}
pub(crate) use eased_home;

/// The one program the three refusals of a block's cue are told in: a
/// coin drops into a jar, and the count goes up as it lands. `$frames`
/// are the block's frames and `$cue` what the coin's box writes after its
/// `animation=`.
macro_rules! coin {
    ($frames:expr, $cue:expr) => {
        main!(concat!(
            "\
routes nav
  home \"/\"

event client started()

keyframes drop
",
            $frames,
            "
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state coins = 0
  action add_ten
    coins = coins + 10
  view
    column
      box width=24 height=24 animation=\"drop 750ms\"",
            $cue,
            "
      text `${coins} coins`
      button press=close
        text \"Close\"
"
        ))
    };
}
pub(crate) use coin;

/// The coin page with the coin under `if show`, its play `infinite` as an
/// element an `if` shows plays it, `$cue` written beside it.
macro_rules! shown_coin {
    ($cue:expr) => {
        main!(concat!(
            "\
routes nav
  home \"/\"

event client started()

keyframes drop
  0ms translate=\"0 -120\"
  450ms translate=\"0 0\" ",
            crate::cue_word!(),
            "=\"landed\"
  750ms translate=\"0 0\"

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state coins = 0
  state show = true
  action add_ten
    coins = coins + 10
  view
    column
      if show
        box width=24 height=24 animation=\"drop 750ms infinite\"",
            $cue,
            "
      text `${coins} coins`
      button press=close
        text \"Close\"
"
        ))
    };
}
pub(crate) use shown_coin;

/// A program whose `Home` has a mascot an `animator` moves: `$blocks` at
/// the top of the file beside its two blocks, and `$animator`, the
/// `animator` and its lines.
macro_rules! animated_home {
    ($blocks:literal, $animator:literal) => {
        concat!(
            "\
routes nav
  home \"/\"

event client started()

keyframes idle
  \"mascot\"
    0ms translate=\"0 0\"
    600ms translate=\"0 -6\"

keyframes cheer
  \"mascot\"
    0ms scale=1
    300ms scale=1.2

",
            $blocks,
            "component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state bought = false
  state cheers = 0
  action buy
    bought = true
  action cheered
    cheers = cheers + 1
",
            $animator,
            "  view
    column
      text \"Pip\" id=\"mascot\"
      text `Cheered ${cheers} times`
      button press=buy
        text \"Buy\"
      button press=close
        text \"Close\"
"
        )
    };
}
pub(crate) use animated_home;

/// The `animator` of the examples, right.
pub(crate) const ANIMATOR_RIGHT: &[File] = main!(animated_home!(
    "",
    "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"cheer\" entered=cheered
"
));
