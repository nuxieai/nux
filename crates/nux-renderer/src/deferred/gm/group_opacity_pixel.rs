//! A CSS element fades as one picture, read from live Metal pixels: a hosted
//! element, a box that clips both axes, and a Screen with its flights drawn
//! outside it.
//!
//! Each frame is recorded into a `DeferredSession` and replayed through
//! `GmHost`, as `bitmap_cache_pixel` does. The oracle is CSS's group opacity:
//! at fade f a pixel reads f·V + (1 - f)·K, for V the same frame at full
//! opacity and K the backdrop. At a partly covered pixel both sides are
//! K + f·(c - a·K), for the stack's premultiplied color c and alpha a, so the
//! read needs no interior mask.
//!
//! "Design" names the tests of `design-2`, "night" the earlier design's. The
//! two number their tests apart, and both sets apply to this picture.
use super::ore_gm_helper::*;
use crate::deferred::cmd::{
    command_stream::CommandReader,
    deferred_replayer::{snapshot_frame, DeferredFrame, DeferredReplayer},
    deferred_session::{DeferredSession, SegmentTarget},
    render_commands::{payload_size_of, DrawImagePod, RenderCmd},
    render_handle::{CANVAS_HANDLE_FLAG, CANVAS_HANDLE_MASK},
};
use crate::RenderMode;
use nux_runtime::css_layout::keys::{ABOVE_RANK, DISPLAY, FADE_OUTSIDE, OVERFLOW_X, OVERFLOW_Y};
use nux_runtime::group_opacity_fixture::{
    artboard_record, bind_page, box_record, row_opacity, screen_row, set_row_opacity, Block,
    BoxShadow, Host, Item, Overflow, Page, Scene, StyledTitle, Unit, KEYED_SCREEN, MARKS,
};
use nux_runtime::live_move::{records::LiveFlight, LiveMoves};
use nux_runtime::live_move_fixture::{
    css_flight_over_backing_fixture, css_flight_over_cached_backing_fixture,
    css_flight_under_fading_box_fixture, css_paint_fixture_in_place, flight_animation_fixture,
    FlightWindow, PaintCase, ZoomCase, ABOVE_BADGE, ABOVE_BAR, FADING_BOX_UNIT, MARK_BACKING,
    MARK_CHILD, MARK_FLIGHT, MARK_PANEL, SCREEN_B_BACKING,
};
use nux_runtime::mechanical_port::source::{
    artboard::{Artboard, RuntimeDrawVisitor},
    artboard_component_list::ArtboardComponentList,
    drawable::Drawable,
    generated::{
        bitmap_cache_base::BitmapCacheBase, core_registry::CoreRegistry,
        layout_component_base::LayoutComponentBase,
    },
    layout_component::LayoutComponent,
    math::vec2d::Vec2D,
    viewmodel::viewmodel_instance_list_item::ViewModelInstanceListItem,
};
use nux_runtime::{
    CoreHandle, File, RuntimeArtboardInstanceHandle, RuntimeFactoryHandle, RuntimeFileHandle,
    RuntimeStateMachineInstanceHandle,
};
use std::rc::Rc;

const WHITE: u32 = 0xffff_ffff;
const BLACK: u32 = 0xff00_0000;
const RED: u32 = 0xffff_0000;
const GREEN: u32 = 0xff00_ff00;
const BLUE: u32 = 0xff00_00ff;
/// The backdrop of night's scenes, a gray nothing here draws.
const K: u32 = 0xff80_8080;
/// The design's colors: T1, T2 and U.
const T1: u32 = 0xfff0_f0f0;
const T2: u32 = 0xffc8_c8c8;
const U: u32 = 0xff78_7878;

const AT: (f32, f32) = (40.0, 40.0);
const FRAME: (u32, u32) = (300, 300);
/// Left, top, right and bottom, the last two exclusive.
type Area = (usize, usize, usize, usize);
const ALL: Area = (0, 0, FRAME.0 as usize, FRAME.1 as usize);
/// The base unit's box inset one pixel.
const INTERIOR: Area = (41, 41, 199, 199);
/// The base unit's photo and title, inset one pixel.
const PHOTO: Area = (41, 41, 199, 119);
const TITLE: Area = (41, 121, 199, 199);

fn each(channel: impl Fn(usize) -> f32) -> [f32; 3] {
    [channel(0), channel(1), channel(2)]
}

fn channels(color: u32) -> [f32; 3] {
    [
        ((color >> 16) & 0xff) as f32,
        ((color >> 8) & 0xff) as f32,
        (color & 0xff) as f32,
    ]
}

#[derive(Clone, Copy)]
struct View {
    transform: Mat2D,
    scope: Option<f32>,
    /// Replays on an atomics frame, whose images draw as `ImageRectDraw`.
    atomics: bool,
    /// The mode the frame replays in.
    mode: RenderMode,
}
const PLAIN: View = View {
    transform: Mat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    scope: None,
    atomics: false,
    mode: RenderMode::RasterOrdering,
};
fn under_scope(opacity: f32) -> View {
    View {
        scope: Some(opacity),
        ..PLAIN
    }
}

struct Drawn {
    pixels: Vec<u8>,
    width: usize,
    /// The recorded frame's content canvases, in device pixels.
    canvases: Vec<(u32, u32)>,
    /// `DrawImage`s in screen segments that name a content canvas.
    composites: usize,
}
impl Drawn {
    fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.width + x) * 4;
        [
            f32::from(self.pixels[i]),
            f32::from(self.pixels[i + 1]),
            f32::from(self.pixels[i + 2]),
        ]
    }
}

/// `DrawImage`s in screen segments that name one of the frame's canvases. A
/// count of every `DrawImage` would also find the photo's.
fn composites(frame: &DeferredFrame) -> usize {
    let mut named = 0;
    for segment in &frame.segments {
        if segment.target != SegmentTarget::Screen {
            continue;
        }
        let commands = &frame.commands[segment.begin as usize..segment.end as usize];
        let mut reader = CommandReader::new(commands, &frame.blobs);
        while let Some(command) = reader.next_u8().and_then(RenderCmd::from_byte) {
            if matches!(command, RenderCmd::DrawImage) {
                let draw: DrawImagePod = reader.read();
                let image = draw.image;
                if image & CANVAS_HANDLE_FLAG != 0
                    && frame
                        .content_canvases
                        .contains_key(&(image & CANVAS_HANDLE_MASK))
                {
                    named += 1;
                }
            } else {
                reader.skip(payload_size_of(command));
            }
        }
    }
    named
}

fn settle(artboard: &RuntimeArtboardInstanceHandle) {
    for _ in 0..3 {
        artboard.advance_default(1.0 / 60.0);
    }
}

/// A file imported once and drawn frame by frame, so a test can write to it
/// between frames. One replayer keeps the resources each frame names across
/// frames. Fields drop in order: the replayer, the host, then the root, the
/// file and the session.
struct Live {
    replayer: DeferredReplayer,
    host: GmHost,
    root: RuntimeArtboardInstanceHandle,
    file: RuntimeFileHandle,
    session: PersistentFactory<DeferredSession>,
    size: (u32, u32),
}
impl Live {
    /// `root` names the artboard to draw, the file's default when none. A mode
    /// other than raster ordering is also the mode of a picture's canvas, as
    /// Android's are.
    fn new(
        bytes: &[u8],
        clear: u32,
        size: (u32, u32),
        atomics: bool,
        mode: RenderMode,
        root: Option<&str>,
    ) -> Self {
        let mut host = GmHost::with_mode(clear, false, size.0, size.1, mode);
        if atomics {
            host.set_frame_mode(RenderCanvasFrameMode {
                disable_raster_ordering: true,
                ..Default::default()
            });
        } else if mode != RenderMode::RasterOrdering {
            host.set_frame_mode(mode.canvas_frame_mode());
        }
        let mut session = PersistentFactory::new(DeferredSession::with_caps(Default::default()));
        session
            .borrow_mut()
            .bind_render_context(host.factory.persistent_context());
        let file = File::import(
            bytes,
            RuntimeFactoryHandle::from_factory(&mut session).unwrap(),
            None,
            None,
            None,
        )
        .expect("the scene imports");
        let root = match root {
            Some(name) => file.with_file(|file| file.artboard_named(name)),
            None => file.with_file(File::artboard_default),
        }
        .expect("root");
        host.factory.borrow_mut().resize(size.0, size.1).unwrap();
        Self {
            replayer: DeferredReplayer::default(),
            host,
            root,
            file,
            session,
            size,
        }
    }
    /// Records one frame of the root as it stands, and replays it.
    fn draw(&mut self, view: View) -> Drawn {
        self.record(view, None)
    }
    /// One frame drawn through a draw visitor that draws each drawable it
    /// meets as usual, so no draw takes a picture.
    fn draw_visited(&mut self, view: View) -> Drawn {
        self.record(
            view,
            Some(Rc::new(|drawable, renderer| {
                Drawable::draw_handle(drawable, renderer)
            })),
        )
    }
    fn record(&mut self, view: View, visitor: Option<RuntimeDrawVisitor>) -> Drawn {
        let screen = self.session.borrow().screen_renderer(0);
        {
            let mut screen = screen.borrow_mut();
            screen.save();
            screen.transform(view.transform);
            if let Some(opacity) = view.scope {
                screen.modulate_opacity(opacity);
            }
            match visitor {
                Some(visitor) => Artboard::draw_internal_with_visitor_handle(
                    &self.root.core_handle(),
                    screen.as_mut(),
                    Some(visitor),
                    None,
                ),
                None => self.root.draw(screen.as_mut()),
            }
            screen.restore();
        }
        let frame = snapshot_frame(&mut self.session.borrow_mut());
        self.session.borrow_mut().reset_frame();
        let canvases = frame
            .content_canvases
            .values()
            .map(|canvas| (canvas.borrow().width(), canvas.borrow().height()))
            .collect();
        let composites = composites(&frame);
        self.replayer.replay_frame(&frame, &mut self.host);
        assert_eq!(self.replayer.dropped_draws(), 0, "no draw is dropped");
        Drawn {
            pixels: self.host.finish_frame(),
            width: self.size.0 as usize,
            canvases,
            composites,
        }
    }
    /// Settles the root, then draws it.
    fn settled(&mut self, view: View) -> Drawn {
        settle(&self.root);
        self.draw(view)
    }
}

impl Live {
    /// A page of `FRAME`'s size, its model bound so its rows mount, settled.
    fn page(bytes: &[u8], clear: u32) -> Self {
        let live = Self::new(bytes, clear, FRAME, false, RenderMode::RasterOrdering, None);
        bind_page(&live.file, &live.root);
        settle(&live.root);
        live
    }
}

fn render(bytes: &[u8], clear: u32, size: (u32, u32), view: View) -> Drawn {
    Live::new(bytes, clear, size, view.atomics, view.mode, None).settled(view)
}

/// The same frame through `GmHost`'s immediate factory, which has no canvas
/// host, so nothing can take a picture.
fn render_immediate(bytes: &[u8], clear: u32, size: (u32, u32)) -> Drawn {
    let mut host = GmHost::with_size(clear, true, size.0, size.1);
    let file = File::import(
        bytes,
        RuntimeFactoryHandle::from_factory(&mut host.factory).unwrap(),
        None,
        None,
        None,
    )
    .expect("the scene imports");
    let artboard = file.with_file(File::artboard_default).expect("root");
    settle(&artboard);
    let screen = host.screen();
    artboard.draw(screen.borrow_mut().as_mut());
    drop(screen);
    Drawn {
        pixels: host.finish(),
        width: size.0 as usize,
        canvases: Vec::new(),
        composites: 0,
    }
}

fn assert_reads(actual: [f32; 3], expected: [f32; 3], levels: f32, what: &str) {
    assert!(
        (0..3).all(|c| (actual[c] - expected[c]).abs() <= levels),
        "{what}: reads {actual:?}, expected {expected:?} within {levels}"
    );
}

/// Every pixel of `area` reads `want(x, y)` within `levels`.
fn assert_area(
    drawn: &Drawn,
    area: Area,
    levels: f32,
    what: &str,
    want: impl Fn(usize, usize) -> Option<[f32; 3]>,
) {
    let (mut wrong, mut read, mut first) = (0, 0, None);
    for y in area.1..area.3 {
        for x in area.0..area.2 {
            let Some(want) = want(x, y) else {
                continue;
            };
            read += 1;
            let actual = drawn.at(x, y);
            if (0..3).any(|c| (actual[c] - want[c]).abs() > levels) {
                wrong += 1;
                first.get_or_insert((x, y, actual, want));
            }
        }
    }
    assert!(read > 0, "{what}: nothing to read");
    assert!(
        first.is_none(),
        "{what}: {wrong} of {read} pixels off by more than {levels}. First at {first:?} (x, y, reads, expected)"
    );
}

/// Night's sum: `fading` is one source-over of `full` at 0.5 over `backdrop`.
fn assert_half(fading: &Drawn, full: &Drawn, backdrop: u32, area: Area, what: &str) {
    let k = channels(backdrop);
    assert_area(fading, area, 2.0, what, |x, y| {
        let v = full.at(x, y);
        Some(each(|c| 0.5 * v[c] + 0.5 * k[c]))
    });
}

/// Night's T3 arithmetic: one white paint at 0.5 over `under`, then the photo
/// or the title at 0.5 over that. An edge of a title is left out, since its
/// coverage is not read from `full`.
fn assert_per_paint(
    half: &Drawn,
    full: &Drawn,
    under: impl Fn(usize, usize) -> [f32; 3],
    photo: Option<Area>,
    title: Area,
    what: &str,
) {
    let over_white = |v: f32, under: f32| 0.5 * v + 0.25 * 255.0 + 0.25 * under;
    if let Some(photo) = photo {
        assert_area(half, photo, 2.0, &format!("{what}, photo"), |x, y| {
            let (v, u) = (full.at(x, y), under(x, y));
            Some(each(|c| over_white(v[c], u[c])))
        });
    }
    assert_area(half, title, 2.0, &format!("{what}, title"), |x, y| {
        let v = full.at(x, y);
        v.iter().all(|c| *c <= 2.0).then(|| {
            let u = under(x, y);
            each(|c| over_white(0.0, u[c]))
        })
    });
    assert_area(half, title, 2.0, &format!("{what}, white"), |x, y| {
        let v = full.at(x, y);
        v.iter().all(|c| *c >= 253.0).then(|| {
            let u = under(x, y);
            each(|c| 0.5 * 255.0 + 0.5 * u[c])
        })
    });
}

fn no_picture(drawn: &Drawn, what: &str) {
    assert!(drawn.canvases.is_empty(), "{what}: {:?}", drawn.canvases);
    assert_eq!(drawn.composites, 0, "{what}");
}

fn one_picture(drawn: &Drawn, what: &str) {
    assert_eq!(drawn.canvases.len(), 1, "{what}: {:?}", drawn.canvases);
    assert_eq!(drawn.composites, 1, "{what}");
}

pub(super) fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.extend(pixel(x, y));
            data.push(255);
        }
    }
    writer.write_image_data(&data).unwrap();
    drop(writer);
    bytes
}

/// The opaque photo that fills the top of night's base unit.
fn photo() -> Vec<u8> {
    png(160, 80, |x, y| {
        [(x * 255 / 159) as u8, (y * 255 / 79) as u8, 96]
    })
}

fn photo_item() -> Item {
    Item::Photo { at: (0.0, 0.0) }
}
fn title_item(at: (f32, f32), width: f32) -> Item {
    Item::Title {
        at,
        size: (width, 40.0),
        text: "Title",
        color: BLACK,
    }
}
fn block(at: (f32, f32), size: (f32, f32), color: u32) -> Item {
    Item::Block(Block {
        at,
        size,
        color: Some(color),
        ..Block::default()
    })
}

/// Night's base unit in the compiled shape: `clip: false`, a record that clips
/// both axes, a white background as an own paint, and directly in its draw
/// list a photo over its top and a black title on the white below it.
fn base_unit() -> Unit {
    Unit {
        background: Some(WHITE),
        items: vec![photo_item(), title_item((8.0, 96.0), 144.0)],
        ..Unit::compiled(160.0, 160.0)
    }
}

fn scene_of(unit: Unit, opacity: f32) -> Vec<u8> {
    Scene {
        photo: Some(photo()),
        ..Scene::hosted((300.0, 300.0), unit, AT, opacity)
    }
    .bytes()
}

/// Two hosts of `unit` at the same place, the top at `top`.
fn two_copies(unit: Unit, top: f32, root: Unit) -> Vec<u8> {
    Scene {
        root: Unit {
            items: vec![
                Item::Host(Host::plain("bottom", 0, AT, 1.0)),
                Item::Host(Host::plain("top", 0, AT, top)),
            ],
            ..root
        },
        units: vec![unit],
        photo: Some(photo()),
    }
    .bytes()
}

/// Two opaque boxes that overlap, in a unit that clips by its record. Red is
/// on top of blue.
fn red_over_blue() -> Unit {
    Unit {
        items: vec![
            block((20.0, 20.0), (90.0, 90.0), BLUE),
            block((60.0, 60.0), (90.0, 90.0), RED),
        ],
        ..Unit::compiled(160.0, 160.0)
    }
}
/// Device pixels of `red_over_blue` at `AT`.
const OVERLAP: (usize, usize) = (125, 125);
const RED_ALONE: (usize, usize) = (170, 170);
const BLUE_ALONE: (usize, usize) = (80, 80);

fn assert_one_picture_over_green(drawn: &Drawn, f: f32, what: &str) {
    let green = (1.0 - f) * 255.0;
    let (red, blue) = (f * 255.0, f * 255.0);
    assert_reads(
        drawn.at(OVERLAP.0, OVERLAP.1),
        [red, green, 0.0],
        1.0,
        &format!("{what}, the overlap, where a fade by paints lets blue show"),
    );
    assert_reads(
        drawn.at(RED_ALONE.0, RED_ALONE.1),
        [red, green, 0.0],
        1.0,
        &format!("{what}, red alone"),
    );
    assert_reads(
        drawn.at(BLUE_ALONE.0, BLUE_ALONE.1),
        [0.0, green, blue],
        1.0,
        &format!("{what}, blue alone"),
    );
    assert_reads(
        drawn.at(10, 10),
        [0.0, 255.0, 0.0],
        1.0,
        &format!("{what}, outside"),
    );
}

/// Design T2.
#[test]
fn a_hosted_element_at_half_reads_as_one_picture() {
    let full = render(&scene_of(red_over_blue(), 1.0), GREEN, FRAME, PLAIN);
    assert_reads(
        full.at(OVERLAP.0, OVERLAP.1),
        [255.0, 0.0, 0.0],
        1.0,
        "red is on top at rest",
    );
    let half = render(&scene_of(red_over_blue(), 0.5), GREEN, FRAME, PLAIN);
    assert_one_picture_over_green(&half, 0.5, "own fade 0.5");
    one_picture(&half, "own fade 0.5");
}

/// A depth-stencil frame, the kind every Android frame is.
const DEPTH_STENCIL: View = View {
    mode: RenderMode::ClockwiseMsaa1,
    ..PLAIN
};

/// The control beside the depth-stencil tests below: a picture is an image, and
/// an image paint is never flagged opaque, so it is safe on this frame.
#[test]
fn a_hosted_element_at_half_reads_as_one_picture_on_a_depth_stencil_frame() {
    let half = render(&scene_of(red_over_blue(), 0.5), GREEN, FRAME, DEPTH_STENCIL);
    assert_one_picture_over_green(&half, 0.5, "own fade 0.5");
    one_picture(&half, "own fade 0.5");
}

/// Rule 2: the fade that counts is own fade times the renderer's scope, so an
/// element at own 1 under a scope takes a picture too.
#[test]
fn a_hosted_element_at_own_one_under_a_scope_reads_as_one_picture() {
    let drawn = render(
        &scene_of(red_over_blue(), 1.0),
        GREEN,
        FRAME,
        under_scope(0.5),
    );
    assert_one_picture_over_green(&drawn, 0.5, "own 1 under a scope at 0.5");
    one_picture(&drawn, "own 1 under a scope at 0.5");
}

/// Rule 2 again: own fade and scope multiply, once each.
#[test]
fn own_fade_and_scope_multiply_into_one_composite() {
    let drawn = render(
        &scene_of(red_over_blue(), 0.5),
        GREEN,
        FRAME,
        under_scope(0.5),
    );
    assert_one_picture_over_green(&drawn, 0.25, "own 0.5 under a scope at 0.5");
    one_picture(&drawn, "own 0.5 under a scope at 0.5");
}

/// Design section 6, PR 2: an enabled bitmap cache keeps its raster, drawn at
/// full opacity and composited under the fade's scope, so it needs no second
/// canvas and still reads as one picture.
#[test]
fn a_cached_unit_fades_its_raster_under_the_scope() {
    let unit = Unit {
        cached: true,
        ..red_over_blue()
    };
    let drawn = render(&scene_of(unit, 0.5), GREEN, FRAME, PLAIN);
    assert_one_picture_over_green(&drawn, 0.5, "a cached unit");
    assert_eq!(drawn.canvases.len(), 1, "the cache's raster, and no other");
}

/// Design T10 at 0, with an enabled bitmap cache on the Screen (ruling U11):
/// a Screen at 0 draws only its flights, straight onto the renderer, so it
/// makes no canvas, its cache's included. With no flight nothing draws, and
/// the row reads the page's blue 40. A draw through the cache at 0 makes the
/// cache's canvas and composites it, empty.
#[test]
fn a_cached_screen_at_zero_makes_no_canvas() {
    let mut live = Live::page(
        &page_of(Unit {
            cached: true,
            ..t10_screen()
        }),
        BLUE_40,
    );
    set_row_opacity(&screen_row(&live.root, "Screen"), 0.0);
    let drawn = live.settled(PLAIN);
    no_picture(&drawn, "a cached Screen at 0");
    assert_reads(
        drawn.at(IN_CHILD.0, IN_CHILD.1),
        channels(BLUE_40),
        1.0,
        "a cached Screen at 0, the row",
    );
}

/// Design T16 with an enabled bitmap cache on Screen B (ruling U11): at 0 its
/// flight still reads its own color, drawn straight onto the renderer, and
/// the Screen makes no canvas, its cache's included. A draw through the cache
/// at 0 makes the cache's canvas and draws the flight into it.
#[test]
fn a_cached_screen_at_zero_makes_no_canvas_and_its_flight_draws() {
    assert_screen_at_zero_makes_no_canvas_and_its_flight_draws(
        &css_flight_over_cached_backing_fixture(),
        "cached Screen B at 0",
    );
}

/// The resolution a Screen's bitmap cache draws its raster at in the tests
/// of ruling U13: twice the device pixels of the Screen's picture at
/// `PLAIN`, so a frame's canvases tell the cache's raster from the picture
/// by size. At 1 the two are the same size, and a count of canvases can't
/// tell a build that draws through the cache from one that doesn't.
const CACHE_RESOLUTION: f32 = 2.0;

/// Sets `row`'s bitmap cache to draw at `CACHE_RESOLUTION`.
fn cache_at_resolution(row: &RuntimeArtboardInstanceHandle) {
    let cache = row
        .with_artboard(|artboard| artboard.bitmap_cache())
        .expect("the Screen's bitmap cache");
    assert!(CoreRegistry::set_double_handle(
        &cache,
        i32::from(BitmapCacheBase::RESOLUTION_PROPERTY_KEY),
        CACHE_RESOLUTION
    ));
}

/// How many of `drawn`'s canvases are `row`'s cache raster: its bounds at
/// `CACHE_RESOLUTION`, drawn at `PLAIN`.
fn rasters(drawn: &Drawn, row: &RuntimeArtboardInstanceHandle) -> usize {
    let bounds = row.with_artboard(|artboard| artboard.bounds());
    let raster = (
        (bounds.width() * CACHE_RESOLUTION).ceil() as u32,
        (bounds.height() * CACHE_RESOLUTION).ceil() as u32,
    );
    drawn
        .canvases
        .iter()
        .filter(|&&canvas| canvas == raster)
        .count()
}

/// `drawn`'s canvases in a fixed order, to compare two frames'.
fn sorted_canvases(drawn: &Drawn) -> Vec<(u32, u32)> {
    let mut canvases = drawn.canvases.clone();
    canvases.sort_unstable();
    canvases
}

/// Rule 7's page for a cached Screen: a Screen painting B 60, holding a box
/// of T2 200 at own 1 named "marked", at `AT` and 160 points square, over U
/// 120. With `cached` the Screen carries an enabled bitmap cache, drawing at
/// `CACHE_RESOLUTION`. The Screen is at 1.
fn box_on_backing(cached: bool) -> (Live, RuntimeArtboardInstanceHandle) {
    let live = Live::page(
        &page_of(Unit {
            background: Some(B),
            cached,
            items: vec![Item::Block(Block {
                name: Some("marked"),
                at: AT,
                size: (160.0, 160.0),
                color: Some(T2),
                ..Block::default()
            })],
            ..Unit::css(300.0, 300.0)
        }),
        U,
    );
    let row = screen_row(&live.root, "Screen");
    if cached {
        cache_at_resolution(&row);
    }
    (live, row)
}

/// Rule 7 with an enabled bitmap cache on the Screen (ruling U13): while it
/// fades, a cached Screen fades as one picture drawn fresh, exactly as an
/// uncached one does, and its cache sits out. With the Screen at 0.5 the box
/// reads 0.5·200 + 0.5·120, 160, cached or not, from the same canvases and
/// composites: the Screen's picture, and no raster. A build whose cached
/// Screen takes no picture draws it into its cache's raster, each paint
/// under a scope at the Screen's fade, and reads 0.5·200 + 0.5·(0.5·60 +
/// 0.5·120), 145.
#[test]
fn a_cached_screen_fades_as_one_picture() {
    let at_half = |cached: bool| {
        let (mut live, row) = box_on_backing(cached);
        set_row_opacity(&row, 0.5);
        let drawn = live.settled(PLAIN);
        let raster_count = rasters(&drawn, &row);
        (drawn, raster_count)
    };
    let (uncached, _) = at_half(false);
    assert_reads(
        uncached.at(IN_CHILD.0, IN_CHILD.1),
        gray(160.0),
        1.0,
        "uncached, the box",
    );
    one_picture(&uncached, "uncached");
    let (cached, raster_count) = at_half(true);
    assert_reads(
        cached.at(IN_CHILD.0, IN_CHILD.1),
        gray(160.0),
        1.0,
        "cached, the box",
    );
    assert_eq!(
        raster_count, 0,
        "cached: no raster while the Screen fades, {:?}",
        cached.canvases
    );
    assert_eq!(
        sorted_canvases(&cached),
        sorted_canvases(&uncached),
        "cached: the uncached Screen's canvases"
    );
    assert_eq!(
        cached.composites, uncached.composites,
        "cached: the uncached Screen's composites"
    );
}

/// Ruling U13: a mark written alone shows on a cached Screen's next draw.
/// `a_cached_screen_fades_as_one_picture`'s cached page, its Screen at 0.5,
/// draws twice. Then the box's mark is written to 2 alone, with no other key
/// and no advance, and the next draw reads the box at its own strength,
/// 200. While the Screen fades its cache makes no raster. A build whose
/// cached Screen draws into its cache's raster makes one on the first draw,
/// and after the write reads 145: nothing tells the cache its raster is
/// stale, so it composites the kept raster again.
#[test]
fn a_mark_written_alone_on_a_cached_screen_reads_on_the_next_draw() {
    let (mut live, row) = box_on_backing(true);
    set_row_opacity(&row, 0.5);
    let first = live.settled(PLAIN);
    let second = live.draw(PLAIN);
    assert!(CoreRegistry::set_double_handle(
        &box_record(&row, "marked"),
        i32::from(FADE_OUTSIDE),
        2.0
    ));
    let marked = live.draw(PLAIN);
    assert_reads(
        marked.at(IN_CHILD.0, IN_CHILD.1),
        gray(200.0),
        1.0,
        "marked 2 alone, at its own strength",
    );
    for (drawn, what) in [
        (&first, "the first draw"),
        (&second, "the second draw"),
        (&marked, "the draw after the mark"),
    ] {
        assert_eq!(
            rasters(drawn, &row),
            0,
            "{what}: no raster while the Screen fades, {:?}",
            drawn.canvases
        );
    }
}

/// Ruling U13 with a flight: Screen B, with an enabled bitmap cache, fades
/// while unit c flies over its backing, mid-step. B has a flight in place, so
/// it draws past its cache for the step: no raster at full opacity either,
/// and the uncached twin's pixels. While B fades, at 0.5 and then 0.25, the
/// cache makes no raster, and the frame is the uncached twin's: the same
/// canvases, the flight at its own color, and every pixel within a level. A
/// build whose cached Screen draws through its cache while it fades makes
/// the raster again with the flight drawn into it: one where B takes no
/// picture, and one where B takes its picture but draws what is outside it
/// through `draw`, which enters the cache.
#[test]
fn a_cached_screen_with_a_flight_makes_no_cache_raster() {
    let mut cached = Journey::new(&css_flight_over_cached_backing_fixture());
    let mut uncached = Journey::new(&css_flight_over_backing_fixture());
    let row = screen_row(&cached.live.root, "B");
    cache_at_resolution(&row);
    cached.follow(0.5, "cached, B at full opacity");
    uncached.follow(0.5, "uncached, B at full opacity");
    let (full, _) = cached.draw();
    let (twin, _) = uncached.draw();
    assert_eq!(
        rasters(&full, &row),
        0,
        "B at full opacity mid-step draws past its cache: {:?}",
        full.canvases
    );
    assert_area(
        &full,
        (0, 0, twin.width, twin.pixels.len() / 4 / twin.width),
        1.0,
        "B at full opacity mid-step, against the uncached twin",
        |x, y| Some(twin.at(x, y)),
    );
    for f in [0.5, 0.25] {
        let what = format!("Screen B at {f}, mid-step");
        for journey in [&mut cached, &mut uncached] {
            journey.set_screen("B", f);
            journey.follow(0.5, &what);
        }
        let (drawn, read) = cached.draw();
        let (twin, _) = uncached.draw();
        assert_eq!(
            rasters(&drawn, &row),
            0,
            "{what}: no raster while B fades, {:?}",
            drawn.canvases
        );
        assert_eq!(
            sorted_canvases(&drawn),
            sorted_canvases(&twin),
            "{what}: the uncached twin's canvases"
        );
        assert_eq!(
            drawn.composites, twin.composites,
            "{what}: the uncached twin's composites"
        );
        assert_reads(
            read,
            channels(FADING_BOX_UNIT),
            1.0,
            &format!("{what}, the flight"),
        );
        let whole = (0, 0, twin.width, twin.pixels.len() / 4 / twin.width);
        assert_area(
            &drawn,
            whole,
            1.0,
            &format!("{what}, against the uncached twin"),
            |x, y| Some(twin.at(x, y)),
        );
    }
}

/// Ruling U13, a guard on a cached Screen at rest, driven by its own
/// opacity. At rest the cache draws its raster on the first frame and
/// composites it after, so a second frame with nothing changed makes no
/// canvas, as upstream's cache does. While the Screen fades, at 0.5, the
/// cache sits out on both frames: no raster, and the Screen's picture. Back
/// at 1 the first frame draws the raster again, since the opacity writes
/// changed what the Screen draws, and the next makes no canvas. The box
/// reads 200 at rest and 160 at 0.5. A build whose cached Screen draws
/// through its cache while it fades makes a raster at 0.5. One that turns a
/// Screen's cache off at every fade makes none at rest.
#[test]
fn a_cached_screen_at_rest_keeps_its_raster() {
    let (mut live, row) = box_on_backing(true);
    let box_reads = |drawn: &Drawn, want: f32, what: &str| {
        assert_reads(
            drawn.at(IN_CHILD.0, IN_CHILD.1),
            gray(want),
            1.0,
            &format!("{what}, the box"),
        );
    };
    let rest = live.settled(PLAIN);
    assert_eq!(
        rasters(&rest, &row),
        1,
        "at rest, the first frame: {:?}",
        rest.canvases
    );
    box_reads(&rest, 200.0, "at rest, the first frame");
    let kept = live.draw(PLAIN);
    assert!(
        kept.canvases.is_empty(),
        "at rest, nothing changed: {:?}",
        kept.canvases
    );
    box_reads(&kept, 200.0, "at rest, nothing changed");
    set_row_opacity(&row, 0.5);
    for frame in ["first", "second"] {
        let what = format!("at 0.5, the {frame} frame");
        let drawn = if frame == "first" {
            live.settled(PLAIN)
        } else {
            live.draw(PLAIN)
        };
        assert_eq!(
            rasters(&drawn, &row),
            0,
            "{what}: no raster, {:?}",
            drawn.canvases
        );
        one_picture(&drawn, &what);
        box_reads(&drawn, 160.0, &what);
    }
    set_row_opacity(&row, 1.0);
    let back = live.settled(PLAIN);
    assert_eq!(
        rasters(&back, &row),
        1,
        "back at 1, the first frame: {:?}",
        back.canvases
    );
    box_reads(&back, 200.0, "back at 1, the first frame");
    let after = live.draw(PLAIN);
    assert!(
        after.canvases.is_empty(),
        "back at 1, nothing changed: {:?}",
        after.canvases
    );
    box_reads(&after, 200.0, "back at 1, nothing changed");
}

/// Design T5, a guard: an unclipped component whose children have no box of
/// their own draws today's pixels. 240 at 0.5 over 120 reads 180, then 200 at
/// 0.5 over that reads 190.
#[test]
fn an_unclipped_component_with_no_box_keeps_its_paints() {
    let unit = Unit {
        items: vec![
            block((20.0, 20.0), (90.0, 90.0), T1),
            block((60.0, 60.0), (90.0, 90.0), T2),
        ],
        ..Unit::css(160.0, 160.0)
    };
    let drawn = render(&scene_of(unit, 0.5), U, FRAME, PLAIN);
    assert_reads(
        drawn.at(OVERLAP.0, OVERLAP.1),
        [190.0; 3],
        1.0,
        "overlap, paint by paint",
    );
    assert_reads(
        drawn.at(BLUE_ALONE.0, BLUE_ALONE.1),
        [180.0; 3],
        1.0,
        "the 240 box alone",
    );
    assert_reads(
        drawn.at(RED_ALONE.0, RED_ALONE.1),
        [160.0; 3],
        1.0,
        "the 200 box alone",
    );
    no_picture(&drawn, "no box");
}

/// `unit` hosted at `AT` at `opacity` in a root whose gray background is a draw:
/// the frame clears to black, and the prepass can hide a draw but not the clear.
fn over_a_drawn_backdrop(unit: Unit, opacity: f32) -> Vec<u8> {
    let scene = Scene::hosted((300.0, 300.0), unit, AT, opacity);
    Scene {
        root: Unit {
            background: Some(K),
            ..scene.root
        },
        photo: Some(photo()),
        ..scene
    }
    .bytes()
}

/// A held fade through the scope fallback, on the boxes' side: the paints stay
/// opaque under the scope and must each blend over what is beneath them. 240 at
/// 0.5 over 128 reads 184, 200 at 0.5 over 128 reads 164, and 200 at 0.5 over
/// the 184 reads 192. Raster ordering reads the same, which checks the arithmetic
/// on today's code.
#[test]
fn a_held_fade_with_no_box_blends_over_its_backdrop_on_a_depth_stencil_frame_the_boxes() {
    let unit = Unit {
        items: vec![
            block((20.0, 20.0), (90.0, 90.0), T1),
            block((60.0, 60.0), (90.0, 90.0), T2),
        ],
        ..Unit::css(160.0, 160.0)
    };
    let bytes = over_a_drawn_backdrop(unit, 0.5);
    let reads = [
        ("the 240 box alone", BLUE_ALONE, 184.0),
        ("the 200 box alone", RED_ALONE, 164.0),
        ("the overlap", OVERLAP, 192.0),
        ("outside the unit", (10, 10), 128.0),
    ];
    for (frame, view) in [("raster ordering", PLAIN), ("depth-stencil", DEPTH_STENCIL)] {
        let drawn = render(&bytes, BLACK, FRAME, view);
        no_picture(&drawn, frame);
        for (what, (x, y), expected) in reads {
            eprintln!(
                "{frame}: {what} reads {:?}, expected {expected}",
                drawn.at(x, y)
            );
        }
        for (what, (x, y), expected) in reads {
            assert_reads(
                drawn.at(x, y),
                [expected; 3],
                1.0,
                &format!("{frame}: {what}"),
            );
        }
    }
}

/// The same fade on the label's side: a white background, the photo and a title,
/// the unit of `an_unclipped_unit_that_ends_in_text_falls_back`. A glyph that
/// fades over black is Basic's black label.
#[test]
fn a_held_fade_with_no_box_blends_over_its_backdrop_on_a_depth_stencil_frame_the_label() {
    let unit = || Unit {
        background: Some(WHITE),
        items: vec![photo_item(), title_item((8.0, 96.0), 144.0)],
        ..Unit::css(160.0, 160.0)
    };
    let full = render(
        &over_a_drawn_backdrop(unit(), 1.0),
        BLACK,
        FRAME,
        DEPTH_STENCIL,
    );
    let half = render(
        &over_a_drawn_backdrop(unit(), 0.5),
        BLACK,
        FRAME,
        DEPTH_STENCIL,
    );
    no_picture(&half, "no box");
    let first_in_title = |matches: fn(&[f32; 3]) -> bool| {
        (TITLE.1..TITLE.3)
            .flat_map(|y| (TITLE.0..TITLE.2).map(move |x| (x, y)))
            .find(|(x, y)| matches(&full.at(*x, *y)))
            .expect("the title's area holds this color at full opacity")
    };
    let white = first_in_title(|v| v.iter().all(|c| *c >= 253.0));
    let glyph = first_in_title(|v| v.iter().all(|c| *c <= 2.0));
    eprintln!(
        "the white reads {:?}, expected 191.5; a glyph reads {:?}, expected 95.75",
        half.at(white.0, white.1),
        half.at(glyph.0, glyph.1),
    );
    // The title first: it reads the design's numbers, where the photo reads the
    // white beneath it.
    assert_per_paint(&half, &full, |_, _| channels(K), None, TITLE, "no box");
    assert_per_paint(
        &half,
        &full,
        |_, _| channels(K),
        Some(PHOTO),
        TITLE,
        "no box",
    );
}

/// Design T6, a guard: with no CSS record each paint fades on its own,
/// `transform_component.cpp:115`, hosted in a Rive artboard and in a CSS
/// Screen. The frame clip gives it a box, so only rule 1 keeps it from one.
#[test]
fn a_rive_made_unit_draws_paint_by_paint_at_half() {
    let unit = || Unit {
        items: vec![
            Item::Shape {
                at: (20.0, 20.0),
                size: (90.0, 90.0),
                color: T2,
            },
            Item::Shape {
                at: (60.0, 60.0),
                size: (90.0, 90.0),
                color: T1,
            },
        ],
        ..Unit::rive(160.0, 160.0)
    };
    let hosted_in = |root: Unit, opacity: f32| {
        Scene {
            root: Unit {
                items: vec![Item::Host(Host::plain("host", 0, AT, opacity))],
                ..root
            },
            units: vec![unit()],
            photo: None,
        }
        .bytes()
    };
    for (what, root) in [
        ("in a Rive artboard", Unit::rive(300.0, 300.0)),
        ("in a CSS Screen", Unit::css(300.0, 300.0)),
    ] {
        let full = render(&hosted_in(root.clone(), 1.0), U, FRAME, PLAIN);
        assert_reads(
            full.at(OVERLAP.0, OVERLAP.1),
            [200.0; 3],
            1.0,
            &format!("{what}: 200 is on top at rest"),
        );
        let half = render(&hosted_in(root, 0.5), U, FRAME, PLAIN);
        assert_reads(
            half.at(OVERLAP.0, OVERLAP.1),
            [190.0; 3],
            1.0,
            &format!("{what}: upstream's formula"),
        );
        no_picture(&half, what);
    }
}

/// A hosted red box holding `items`, over 120.
fn host_holding(opacity: f32, items: Vec<Item>) -> Vec<u8> {
    let unit = Unit {
        background: Some(0xfff0_0000),
        items,
        ..Unit::compiled(160.0, 160.0)
    };
    Scene {
        photo: Some(png(80, 80, |_, _| [80, 0, 0])),
        ..Scene::hosted((300.0, 300.0), unit, AT, opacity)
    }
    .bytes()
}

/// A picture's one image, 80, at (40, 40) in its box.
fn lone_image() -> Item {
    Item::Photo { at: (40.0, 40.0) }
}

/// The paintless Shape a file's picture draws before its image, at the middle
/// of its box.
fn picture_view() -> Item {
    Item::PaintlessShape { at: (80.0, 80.0) }
}

/// A red box with one image, over 120. A build that groups it reads 100.
fn lone_picture(opacity: f32) -> Vec<u8> {
    host_holding(opacity, vec![lone_image()])
}

/// A file's lone picture: the same box with its Shape before the image.
fn compiled_lone_picture(opacity: f32) -> Vec<u8> {
    host_holding(opacity, vec![picture_view(), lone_image()])
}

/// The effective fades T7 reads a lone picture at, each with the own fade that
/// makes it. An image draws as a path on most frames and as `ImageRectDraw` on
/// an atomics frame.
fn t7_fades() -> [(&'static str, f32, View); 3] {
    [
        ("own fade 0.5", 0.5, PLAIN),
        ("own 1 under a scope at 0.5", 1.0, under_scope(0.5)),
        (
            "own 1 under a scope at 0.5, on an atomics frame",
            1.0,
            View {
                atomics: true,
                ..under_scope(0.5)
            },
        ),
    ]
}

/// T7's reads: 130 on the image and 180 on its background, paint by paint, and
/// no canvas.
fn assert_lone(drawn: &Drawn, what: &str) {
    assert_image_red(drawn, 130.0, what);
    let red = drawn.at(50, 50);
    assert!(
        (red[0] - 180.0).abs() <= 1.0,
        "{what}: the background reads {red:?}, expected red 180"
    );
    no_picture(drawn, what);
}

/// Design T7: a lone picture stays per-paint at any effective fade, so red
/// shows through by f(1 - f), as Hero's own fade of a picture does. A scope
/// reaches the image once on both of its draws.
#[test]
fn a_lone_picture_keeps_its_paints_at_half_and_under_a_scope() {
    for (what, opacity, view) in t7_fades() {
        assert_lone(&render(&lone_picture(opacity), U, FRAME, view), what);
    }
}

/// Design T7b: T7 as a file compiles a picture. A Shape with no paints draws
/// nothing, so it leaves the picture lone. A build that counts it groups the
/// box and reads 100.
#[test]
fn a_compiled_lone_picture_keeps_its_paints_at_half_and_under_a_scope() {
    for (what, opacity, view) in t7_fades() {
        assert_lone(
            &render(&compiled_lone_picture(opacity), U, FRAME, view),
            what,
        );
    }
}

/// Night T1. The photo reads 0.75·P + 0.25·255 paint by paint, and the title
/// about 63 against 0.
#[test]
fn over_a_held_copy_the_fading_copy_adds_nothing_to_the_identical_pixels() {
    let held = render(
        &two_copies(base_unit(), 0.0, Unit::css(300.0, 300.0)),
        K,
        FRAME,
        PLAIN,
    );
    let fading = render(
        &two_copies(base_unit(), 0.5, Unit::css(300.0, 300.0)),
        K,
        FRAME,
        PLAIN,
    );
    assert_area(
        &fading,
        PHOTO,
        2.0,
        "the photo over its held copy",
        |x, y| Some(held.at(x, y)),
    );
    assert_area(
        &fading,
        TITLE,
        2.0,
        "the title over its held copy",
        |x, y| Some(held.at(x, y)),
    );
    assert_area(&fading, INTERIOR, 2.0, "the interior", |x, y| {
        Some(held.at(x, y))
    });
    one_picture(&fading, "the fading copy, and none for the held one");
}

/// Night T2.
#[test]
fn alone_over_the_backdrop_the_unit_is_one_source_over() {
    let full = render(&scene_of(base_unit(), 1.0), K, FRAME, PLAIN);
    let half = render(&scene_of(base_unit(), 0.5), K, FRAME, PLAIN);
    assert_half(&half, &full, K, INTERIOR, "the unit at 0.5");
    one_picture(&half, "the unit at 0.5");
}

/// Rive's photo, title and white rectangle, in draw order bottom last.
fn rive_unit() -> Unit {
    Unit {
        items: vec![
            title_item((8.0, 96.0), 144.0),
            photo_item(),
            Item::Shape {
                at: (0.0, 0.0),
                size: (160.0, 160.0),
                color: WHITE,
            },
        ],
        ..Unit::rive(160.0, 160.0)
    }
}

/// Night T3, a guard.
#[test]
fn a_rive_made_copy_over_a_held_copy_fades_paint_by_paint() {
    let held = render(
        &two_copies(rive_unit(), 0.0, Unit::css(300.0, 300.0)),
        K,
        FRAME,
        PLAIN,
    );
    let fading = render(
        &two_copies(rive_unit(), 0.5, Unit::css(300.0, 300.0)),
        K,
        FRAME,
        PLAIN,
    );
    assert_per_paint(
        &fading,
        &held,
        |x, y| held.at(x, y),
        Some(PHOTO),
        TITLE,
        "Rive-made",
    );
    no_picture(&fading, "Rive-made");
}

/// Night T4, a guard: the CSS scene through a factory with no canvas host.
#[test]
fn with_no_canvas_host_the_fade_stays_paint_by_paint() {
    let held = render_immediate(
        &two_copies(base_unit(), 0.0, Unit::css(300.0, 300.0)),
        K,
        FRAME,
    );
    let fading = render_immediate(
        &two_copies(base_unit(), 0.5, Unit::css(300.0, 300.0)),
        K,
        FRAME,
    );
    assert_per_paint(
        &fading,
        &held,
        |x, y| held.at(x, y),
        Some(PHOTO),
        TITLE,
        "no canvas host",
    );
}

fn turned(radians: f32, tx: f32, ty: f32) -> Mat2D {
    let (sin, cos) = radians.sin_cos();
    Mat2D([cos, sin, -sin, cos, tx, ty])
}

/// Night T5. Upstream's corner rounding fails the quarter-pixel offsets, and a
/// bilinear composite fails the turn at the edges.
#[test]
fn the_picture_lands_on_the_pixels_the_vectors_would_at_every_transform() {
    const SIZE: (u32, u32) = (680, 680);
    let mut transforms = vec![
        ("scale 3", Mat2D([3.0, 0.0, 0.0, 3.0, 0.0, 0.0])),
        ("scale 3, offset", Mat2D([3.0, 0.0, 0.0, 3.0, 10.3, 7.6])),
        ("turned 30 degrees", turned(0.5235988, 150.0, 20.0)),
    ];
    for (name, scale) in [("1.1 by 1.1", (1.1, 1.1)), ("1.1 by 0.9", (1.1, 0.9))] {
        for offset in [0.0, 0.25, 0.5, 0.75] {
            transforms.push((name, Mat2D([scale.0, 0.0, 0.0, scale.1, offset, offset])));
        }
    }
    for (what, transform) in transforms {
        let view = View { transform, ..PLAIN };
        let full = render(&scene_of(base_unit(), 1.0), K, SIZE, view);
        let half = render(&scene_of(base_unit(), 0.5), K, SIZE, view);
        assert_half(
            &half,
            &full,
            K,
            (0, 0, SIZE.0 as usize, SIZE.1 as usize),
            &format!("{what} {:?}", transform.0),
        );
        one_picture(&half, what);
    }
}

fn differs_from(pixel: [f32; 3], backdrop: u32) -> bool {
    let k = channels(backdrop);
    (0..3).any(|c| (pixel[c] - k[c]).abs() > 2.0)
}

/// Night T6 (a).
#[test]
fn a_rounded_record_clip_cuts_the_picture_as_it_cuts_the_vectors() {
    let unit = || Unit {
        radius: 16.0,
        background: Some(WHITE),
        items: vec![block((100.0, 40.0), (120.0, 60.0), BLUE)],
        ..Unit::compiled(160.0, 160.0)
    };
    let full = render(&scene_of(unit(), 1.0), K, FRAME, PLAIN);
    assert!(!differs_from(full.at(41, 41), K), "the rounded-off corner");
    assert!(!differs_from(full.at(220, 90), K), "the overflow");
    let half = render(&scene_of(unit(), 0.5), K, FRAME, PLAIN);
    assert_half(&half, &full, K, ALL, "a rounded clip with overflow");
    one_picture(&half, "a rounded clip with overflow");
}

/// Night T6 (b).
#[test]
fn a_host_clip_cuts_the_picture() {
    let scene = |opacity: f32| {
        Scene {
            root: Unit {
                items: vec![Item::Block(Block {
                    at: AT,
                    size: (80.0, 160.0),
                    overflow: Overflow::Hidden,
                    items: vec![Item::Host(Host::plain("host", 0, (0.0, 0.0), opacity))],
                    ..Block::default()
                })],
                ..Unit::css(300.0, 300.0)
            },
            units: vec![base_unit()],
            photo: Some(photo()),
        }
        .bytes()
    };
    let full = render(&scene(1.0), K, FRAME, PLAIN);
    assert!(differs_from(full.at(100, 60), K), "left of the host's clip");
    assert!(
        !differs_from(full.at(160, 60), K),
        "right of the host's clip"
    );
    let half = render(&scene(0.5), K, FRAME, PLAIN);
    assert_half(&half, &full, K, ALL, "under a host's clip");
    one_picture(&half, "under a host's clip");
}

/// Night T6 (c). The overflow does not size the canvas: 160 points and 2 guard
/// pixels a side, rounded up by 64.
#[test]
fn overflow_past_the_record_clip_neither_shows_nor_sizes_the_picture() {
    let unit = || Unit {
        background: Some(WHITE),
        items: vec![block((40.0, 40.0), (320.0, 320.0), BLUE)],
        ..Unit::compiled(160.0, 160.0)
    };
    let scene = |opacity: f32| Scene::hosted((600.0, 600.0), unit(), AT, opacity).bytes();
    const SIZE: (u32, u32) = (600, 600);
    let full = render(&scene(1.0), K, SIZE, PLAIN);
    assert!(differs_from(full.at(150, 150), K), "inside the clip");
    assert!(!differs_from(full.at(260, 260), K), "past the clip");
    let half = render(&scene(0.5), K, SIZE, PLAIN);
    assert_half(&half, &full, K, (0, 0, 600, 600), "overflow past the clip");
    one_picture(&half, "overflow past the clip");
    assert_eq!(half.canvases, [(192, 192)]);
}

const SHADOW: BoxShadow = BoxShadow {
    color: BLACK,
    blur: 8.0,
    spread: 4.0,
};

/// Night T6 (d), case 1: the shadow and the clip are both the unit's own. A box
/// cut by the CSS clip would leave K over the shadow's pixels.
#[test]
fn a_units_own_shadow_stays_in_the_picture() {
    let unit = || Unit {
        background: Some(WHITE),
        shadow: Some(SHADOW),
        items: vec![block((40.0, 40.0), (80.0, 80.0), BLUE)],
        ..Unit::compiled(160.0, 160.0)
    };
    let full = render(&scene_of(unit(), 1.0), K, FRAME, PLAIN);
    assert!(differs_from(full.at(203, 120), K), "the shadow outside");
    let half = render(&scene_of(unit(), 0.5), K, FRAME, PLAIN);
    assert_half(&half, &full, K, ALL, "a unit's own shadow");
    one_picture(&half, "a unit's own shadow");
}

/// Night T6 (d), case 2: an empty record, no frame clip, and one root box that
/// carries the shadow and clips.
#[test]
fn a_root_boxs_shadow_stays_in_the_picture() {
    let unit = || Unit {
        items: vec![Item::Block(Block {
            size: (160.0, 160.0),
            color: Some(WHITE),
            overflow: Overflow::Hidden,
            shadow: Some(SHADOW),
            items: vec![block((40.0, 40.0), (80.0, 80.0), BLUE)],
            ..Block::default()
        })],
        ..Unit::css(160.0, 160.0)
    };
    let full = render(&scene_of(unit(), 1.0), K, FRAME, PLAIN);
    assert!(differs_from(full.at(203, 120), K), "the shadow outside");
    let half = render(&scene_of(unit(), 0.5), K, FRAME, PLAIN);
    assert_half(&half, &full, K, ALL, "a root box's shadow");
    one_picture(&half, "a root box's shadow");
}

/// A unit whose root hosts component `inner`, in the compiled shape: an empty
/// record, `clip: false`, and one layout-sized host whose item record says
/// `overflow: hidden`.
fn hosted_root(inner: Unit, opacity: f32) -> Vec<u8> {
    Scene {
        root: Unit {
            items: vec![Item::Host(Host::plain("host", 0, AT, opacity))],
            ..Unit::css(300.0, 300.0)
        },
        units: vec![
            Unit {
                items: vec![Item::Host(Host {
                    layout: Some((160.0, 160.0)),
                    overflow: Overflow::Hidden,
                    ..Host::plain("root", 1, (0.0, 0.0), 1.0)
                })],
                ..Unit::css(160.0, 160.0)
            },
            inner,
        ],
        photo: None,
    }
    .bytes()
}

/// Night T6 (e), case 3.
#[test]
fn a_hosted_root_takes_its_components_box() {
    let inner = || Unit {
        frame_clip: true,
        background: Some(WHITE),
        items: vec![block((100.0, 40.0), (120.0, 60.0), BLUE)],
        ..Unit::css(160.0, 160.0)
    };
    let full = render(&hosted_root(inner(), 1.0), K, FRAME, PLAIN);
    assert!(differs_from(full.at(160, 90), K), "inside the frame");
    assert!(!differs_from(full.at(220, 90), K), "over the overflow");
    let half = render(&hosted_root(inner(), 0.5), K, FRAME, PLAIN);
    assert_half(&half, &full, K, ALL, "a hosted root");
    one_picture(&half, "a hosted root, at the unit");
}

/// Night T6 (f), a guard: `overflow: visible` holding the photo and the title
/// directly, so its draw list ends with a text. No case gives it a box.
#[test]
fn an_unclipped_unit_that_ends_in_text_falls_back() {
    let unit = || Unit {
        background: Some(WHITE),
        items: vec![photo_item(), title_item((8.0, 96.0), 144.0)],
        ..Unit::css(160.0, 160.0)
    };
    let full = render(&scene_of(unit(), 1.0), K, FRAME, PLAIN);
    let half = render(&scene_of(unit(), 0.5), K, FRAME, PLAIN);
    no_picture(&half, "no box");
    assert_per_paint(
        &half,
        &full,
        |_, _| channels(K),
        Some(PHOTO),
        TITLE,
        "no box",
    );
}

/// Night T6 (f) and design rule 5: a clipping root box beside a title at the
/// top level, so the draw list is not one root box and the unit falls back to
/// a scope at 0.5. The box, at own 1 under that scope, takes its own picture:
/// a canvas of its 160 × 100 plus guards, not the unit's 160 × 160. Blue over
/// its white reads 0.5·blue + 0.5·K, where paint by paint reads
/// 0.5·blue + 0.25·255 + 0.25·K. The title stays paint by paint.
#[test]
fn a_clipping_box_beside_a_title_takes_its_picture_under_the_fallback() {
    let unit = || Unit {
        items: vec![
            Item::Block(Block {
                size: (160.0, 100.0),
                color: Some(WHITE),
                overflow: Overflow::Hidden,
                items: vec![block((20.0, 20.0), (60.0, 60.0), BLUE)],
                ..Block::default()
            }),
            title_item((8.0, 110.0), 144.0),
        ],
        ..Unit::css(160.0, 160.0)
    };
    let full = render(&scene_of(unit(), 1.0), K, FRAME, PLAIN);
    let half = render(&scene_of(unit(), 0.5), K, FRAME, PLAIN);
    one_picture(&half, "the box's picture");
    assert_eq!(
        half.canvases,
        [(192, 128)],
        "the box's canvas, not the unit's"
    );
    let k = channels(K);
    assert_reads(
        half.at(90, 90),
        each(|c| 0.5 * channels(BLUE)[c] + 0.5 * k[c]),
        2.0,
        "blue over the box's white, as one picture",
    );
    assert_reads(
        half.at(50, 50),
        each(|c| 0.5 * 255.0 + 0.5 * k[c]),
        2.0,
        "the box's white",
    );
    assert_area(
        &half,
        (41, 150, 199, 199),
        2.0,
        "the title over K",
        |x, y| {
            full.at(x, y)
                .iter()
                .all(|c| *c <= 2.0)
                .then(|| each(|c| 0.5 * k[c]))
        },
    );
}

/// Night T6 (f), a guard: a hosted root whose component neither clips nor
/// holds one box, so its box is unknown and the unit's case 3 has none.
#[test]
fn a_hosted_root_whose_component_has_no_box_falls_back() {
    let inner = || Unit {
        background: Some(WHITE),
        items: vec![Item::Title {
            at: (8.0, 60.0),
            size: (480.0, 40.0),
            text: "A title much wider than its frame",
            color: BLACK,
        }],
        ..Unit::css(160.0, 160.0)
    };
    let full = render(&hosted_root(inner(), 1.0), K, FRAME, PLAIN);
    let half = render(&hosted_root(inner(), 0.5), K, FRAME, PLAIN);
    no_picture(&half, "no box");
    assert_per_paint(&half, &full, |_, _| channels(K), None, INTERIOR, "no box");
}

/// Night T10, case 4. Paint by paint the border reads
/// 0.5·B + 0.25·255 + 0.25·K, the background showing through it.
#[test]
fn a_top_that_holds_nothing_fades_its_border_and_background_as_one() {
    let unit = || Unit {
        background: Some(WHITE),
        border: Some((4.0, BLUE)),
        ..Unit::css(160.0, 160.0)
    };
    let full = render(&scene_of(unit(), 1.0), K, FRAME, PLAIN);
    assert_reads(full.at(42, 120), channels(BLUE), 2.0, "the border at rest");
    let half = render(&scene_of(unit(), 0.5), K, FRAME, PLAIN);
    assert_half(&half, &full, K, ALL, "a border over its background");
    one_picture(&half, "a border over its background");
}

/// A plain box's tile: ListToGrid's shape, a background of 50 with its text,
/// 255, on top. The text is a second box, so the read sits wholly inside it.
const TILE: u32 = 0xff32_3232;
/// The design's B, the Screen's backing.
const B: u32 = 0xff3c_3c3c;
/// Inside the tile's text, and inside T23's T2.
const IN_CHILD: (usize, usize) = (100, 100);

/// A box named "fading" at `AT`, 160 points square, painting `background`
/// with `child` on top of it at (20, 20), 90 points square.
fn fading_box(opacity: f32, overflow: Overflow, background: u32, child: u32) -> Item {
    Item::Block(Block {
        name: Some("fading"),
        at: AT,
        size: (160.0, 160.0),
        color: Some(background),
        opacity: Some(opacity),
        overflow,
        items: vec![block((20.0, 20.0), (90.0, 90.0), child)],
        ..Block::default()
    })
}

/// A CSS root of `FRAME`'s size, painting `backing` under `items`.
fn root_of(items: Vec<Item>, backing: Option<u32>, photo: Option<Vec<u8>>) -> Vec<u8> {
    Scene {
        root: Unit {
            background: backing,
            items,
            ..Unit::css(300.0, 300.0)
        },
        units: Vec::new(),
        photo,
    }
    .bytes()
}

fn tile(opacity: f32, backing: Option<u32>) -> Vec<u8> {
    root_of(
        vec![fading_box(opacity, Overflow::Hidden, TILE, WHITE)],
        backing,
        None,
    )
}

fn gray(level: f32) -> [f32; 3] {
    [level; 3]
}

/// Design T8: a box that clips both axes fades as one picture, so over 120
/// the text reads o·255 + (1 - o)·120 and over white 255. Paint by paint, as
/// main draws it, it reads 140.6, 170 and 208.1 over 120, and 217, 204 and
/// 217 over white. A canvas whose paints keep o, composited at o, reads
/// 125.2, 145 and 186.1.
#[test]
fn a_clipping_box_fades_as_one_picture() {
    for o in [0.25, 0.5, 0.75] {
        for (under, clear) in [(120.0, U), (255.0, WHITE)] {
            let what = format!("own fade {o} over {under}");
            let drawn = render(&tile(o, None), clear, FRAME, PLAIN);
            assert_reads(
                drawn.at(IN_CHILD.0, IN_CHILD.1),
                gray(o * 255.0 + (1.0 - o) * under),
                1.0,
                &format!("{what}, the text"),
            );
            one_picture(&drawn, &what);
        }
    }
}

/// Design T8b: a box at own fade 1 under a scope takes its picture too, so it
/// doesn't step when its own fade reaches 1 while the fade around it runs. The
/// scope, 0.5, stands in for the Screen's fade, and the root's backing, B 60,
/// draws under it, so below the box reads f·B + (1 - f)·U, 90. The text reads
/// 0.5·255 + 0.5·90, 172.5, and 255 over white. A build that reads the own
/// fade alone draws paint by paint: 162.5, or 203.75 over white.
#[test]
fn a_clipping_box_at_own_one_under_a_scope_reads_as_one_picture() {
    for (backing, clear, want) in [(B, U, 172.5), (WHITE, WHITE, 255.0)] {
        let what = format!("own 1 under a scope at 0.5, backing {backing:#010x}");
        let drawn = render(&tile(1.0, Some(backing)), clear, FRAME, under_scope(0.5));
        assert_reads(
            drawn.at(IN_CHILD.0, IN_CHILD.1),
            gray(want),
            1.0,
            &format!("{what}, the text"),
        );
        one_picture(&drawn, &what);
    }
    let near = render(&tile(0.999, Some(B)), U, FRAME, under_scope(0.5));
    let at_one = render(&tile(1.0, Some(B)), U, FRAME, under_scope(0.5));
    // Tests read to within a level, and a build that reads the own fade alone
    // steps by 10.
    assert_reads(
        near.at(IN_CHILD.0, IN_CHILD.1),
        at_one.at(IN_CHILD.0, IN_CHILD.1),
        1.0,
        "the text at own 0.999 against own 1",
    );
}

/// A flight record's progress and fade (docs/live-moves.md).
const RECORD_PROGRESS: i32 = 62033;
const RECORD_FADE: i32 = 62036;

fn paint_page(case: PaintCase) -> Vec<u8> {
    css_paint_fixture_in_place(case).unwrap_or_else(|why| panic!("{case:?} has no page: {why}"))
}

/// A step of a page with one flight: on a versions page, unit c flying alone
/// from A to B by "t2", driven as the page player drives a frame, the page's
/// own machine bound to its model. Fields drop in order, the page last.
struct Journey {
    /// Each copy's flight record.
    controls: Vec<CoreHandle>,
    /// Where `follow` last put the flight.
    progress: f32,
    moves: LiveMoves,
    machine: RuntimeStateMachineInstanceHandle,
    live: Live,
}
impl Journey {
    fn new(bytes: &[u8]) -> Self {
        Self::on(bytes, (400, 600), "B", "t2")
    }
    /// The page `bytes`, drawn at `size` over U, taking off for `to` by
    /// `step`, which flies one unit.
    fn on(bytes: &[u8], size: (u32, u32), to: &str, step: &str) -> Self {
        let live = Live::new(
            bytes,
            U,
            size,
            false,
            RenderMode::RasterOrdering,
            Some("Page"),
        );
        let model = live
            .file
            .with_file(|file| {
                file.create_default_view_model_instance_for_artboard(live.root.core_handle())
            })
            .expect("the page's model");
        let machine = live.root.default_state_machine_handle().expect("a machine");
        machine.with_instance_mut(|machine| machine.bind_view_model_instance(model));
        machine.advance_and_apply(0.0);
        let mut moves = LiveMoves::default();
        moves.prepare(&live.root).unwrap();
        moves.step_begin(&live.root, to, Some(step)).unwrap();
        let controls = moves.flight_controls(&live.root);
        assert!(!controls.is_empty(), "copies fly");
        Self {
            progress: 0.0,
            controls,
            moves,
            machine,
            live,
        }
    }
    /// Writes `value` to the own opacity of the Screen `name`'s row.
    fn set_screen(&self, name: &str, value: f32) {
        set_row_opacity(&screen_row(&self.live.root, name), value);
    }
    /// Moves the flight to `progress` and runs a frame's advance and its
    /// follower, which must report no error.
    fn follow(&mut self, progress: f32, what: &str) {
        self.progress = progress;
        for controls in &self.controls {
            assert!(CoreRegistry::set_double_handle(
                controls,
                RECORD_PROGRESS,
                progress
            ));
        }
        self.machine.advance_and_apply(0.0);
        if let Err(error) = self.moves.after_advance(&self.live.root) {
            panic!("{what}: the follower reports {error:#}");
        }
    }
    /// Draws the frame, and reads it at the center of unit c's flight, whose
    /// box on A is 50 by 40 and on B 100 by 80.
    fn draw(&mut self) -> (Drawn, [f32; 3]) {
        let home = screen_row(&self.live.root, "A")
            .with_artboard(|a| a.find_handle::<LayoutComponent>("c"))
            .expect("unit c's box on A");
        let matrix = self.moves.drawn_now(&self.live.root, &home).unwrap();
        let half = (1.0 + self.progress) / 2.0;
        let center = matrix * Vec2D::new(50.0 * half, 40.0 * half);
        let drawn = self.live.draw(PLAIN);
        let read = drawn.at(center.x as usize, center.y as usize);
        (drawn, read)
    }
}

/// Design T9: unit c, gray 200, flies alone from a home in a box that clips
/// both axes at 0.5, on Screen A at `screen_a`, over 120. At progress 0 it
/// reads 0.5·200 + 0.5·120, 160.
fn assert_flight_takes_its_boxs_fade(screen_a: f32) {
    let mut journey = Journey::new(&css_flight_under_fading_box_fixture(0.5));
    if screen_a != 1.0 {
        journey.set_screen("A", screen_a);
    }
    let what = format!("Screen A at {screen_a}, the flight at progress 0");
    journey.follow(0.0, &what);
    let (_, read) = journey.draw();
    let unit = channels(FADING_BOX_UNIT);
    let k = channels(U);
    assert_reads(read, each(|c| 0.5 * unit[c] + 0.5 * k[c]), 1.0, &what);
}

/// Design T9, a guard: a flight carries the fade of the box its home
/// sits in (decisions 68 and 69), with its Screen at 1. A build that holds the
/// box's fade out of the flight's and doesn't read it back reads 200.
#[test]
fn a_flight_takes_the_fade_of_the_box_its_home_sits_in() {
    assert_flight_takes_its_boxs_fade(1.0);
}

/// Design T9: with its Screen at 0.5 the flight still reads 160. The
/// Screen's fade is its picture's, which the flight draws outside. A read that
/// runs past the Screen takes its 0.5 too, reading 140.
#[test]
fn a_flight_takes_its_boxs_fade_and_not_its_screens() {
    assert_flight_takes_its_boxs_fade(0.5);
}

/// Design T11: a flight draws outside its Screen's picture, at its own
/// strength. Unit c, gray 200, flies from A to B over B's backing, B 60, over
/// U 120, with Screen B at `screen_b`, and reads 200 at each progress. In the
/// Screen's picture it reads 160 at 0.5 and 120 at 0. Under pass two's scope
/// it reads 145 at 0.5. The follower divides by its parent's opacity, so on a
/// Screen whose number it reads it errors at 0.
fn assert_flight_reads_its_own_color(screen_b: f32) {
    assert_eq!(SCREEN_B_BACKING, B, "B's backing is the design's B");
    let mut journey = Journey::new(&css_flight_over_backing_fixture());
    journey.set_screen("B", screen_b);
    for progress in [0.0, 0.5, 1.0] {
        let what = format!("Screen B at {screen_b}, the flight at progress {progress}");
        journey.follow(progress, &what);
        let (_, read) = journey.draw();
        assert_reads(read, channels(FADING_BOX_UNIT), 1.0, &what);
    }
}

/// Design T11 at 0.5. Main's follower divides the flight's strength by B's
/// 0.5, so it reads 200 at take-off and 172.5 at progress 0.5.
#[test]
fn a_flight_draws_outside_its_fading_screen() {
    assert_flight_reads_its_own_color(0.5);
}

/// Design T11 at 0: the flight reads 200 and the follower reports no error.
/// Main's follower errors on B's 0.
#[test]
fn a_flight_draws_outside_its_screen_at_zero() {
    assert_flight_reads_its_own_color(0.0);
}

/// Design T16: a Screen at 0 makes no canvas of its plain content, while the
/// flight on it still draws, at its landing pose here. Main draws the flight
/// at B's 0, so only U shows, 120.
#[test]
fn a_screen_at_zero_makes_no_canvas_and_its_flight_draws() {
    assert_screen_at_zero_makes_no_canvas_and_its_flight_draws(
        &css_flight_over_backing_fixture(),
        "Screen B at 0",
    );
}

fn assert_screen_at_zero_makes_no_canvas_and_its_flight_draws(bytes: &[u8], what: &str) {
    let mut journey = Journey::new(bytes);
    journey.set_screen("B", 0.0);
    let what = format!("{what}, the flight at progress 1");
    journey.follow(1.0, &what);
    let (drawn, read) = journey.draw();
    no_picture(&drawn, &what);
    assert_reads(read, channels(FADING_BOX_UNIT), 1.0, &what);
}

/// Design T16, a guard: at an effective fade of 1 a box takes no picture.
#[test]
fn a_clipping_box_at_own_one_takes_no_picture() {
    let drawn = render(&tile(1.0, None), U, FRAME, PLAIN);
    assert_reads(
        drawn.at(IN_CHILD.0, IN_CHILD.1),
        gray(255.0),
        1.0,
        "the text",
    );
    no_picture(&drawn, "own 1, no scope");
}

/// T23's box: T1 with T2 on top, at its own 1, drawn under a scope at 0.5
/// (`T23_VIEW`), over U 120. Paint by paint the overlap reads 190. As one
/// picture it reads 160. At its own 1 only a box that clips both axes takes
/// a picture, so its overflow decides. Below its own 1 every box takes one
/// (UNIV-7958), whatever its overflow, so T23 reads the rule at its own 1.
fn t23_box(overflow: Overflow) -> Live {
    Live::new(
        &root_of(vec![fading_box(1.0, overflow, T1, T2)], None, None),
        U,
        FRAME,
        false,
        RenderMode::RasterOrdering,
        None,
    )
}

/// Writes `value` to `key` of the record of the box named `name`.
fn write_style(live: &Live, name: &str, key: u16, value: u32) {
    assert!(CoreRegistry::set_uint_handle(
        &box_record(&live.root, name),
        i32::from(key),
        value
    ));
}

fn assert_paint_by_paint(drawn: &Drawn, what: &str) {
    assert_reads(drawn.at(IN_CHILD.0, IN_CHILD.1), gray(190.0), 1.0, what);
    no_picture(drawn, what);
}

fn assert_t23_picture(drawn: &Drawn, what: &str) {
    assert_reads(drawn.at(IN_CHILD.0, IN_CHILD.1), gray(160.0), 1.0, what);
    one_picture(drawn, what);
}

/// Design T23, read at a box's own 1 under a scope at 0.5: whether a box
/// takes its picture there follows its overflow, with no opacity write.
#[test]
fn a_box_that_starts_to_clip_takes_its_picture() {
    let mut live = t23_box(Overflow::Visible);
    assert_paint_by_paint(&live.settled(under_scope(0.5)), "visible");
    write_style(&live, "fading", OVERFLOW_X, 2);
    write_style(&live, "fading", OVERFLOW_Y, 2);
    assert_t23_picture(
        &live.settled(under_scope(0.5)),
        "overflow visible to hidden",
    );
}

/// Design T23, a guard, at a box's own 1 under a scope at 0.5: a box that
/// stops clipping fades paint by paint.
#[test]
fn a_box_that_stops_clipping_fades_paint_by_paint() {
    let mut live = t23_box(Overflow::Hidden);
    live.settled(under_scope(0.5));
    write_style(&live, "fading", OVERFLOW_X, 0);
    write_style(&live, "fading", OVERFLOW_Y, 0);
    assert_paint_by_paint(
        &live.settled(under_scope(0.5)),
        "overflow hidden to visible",
    );
}

/// Design T23, at a box's own 1 under a scope at 0.5: `overflow-x: hidden`
/// alone computes to clipping both axes, so the box takes its picture. A
/// build that reads the keys as written reads 190.
#[test]
fn overflow_x_hidden_alone_clips_both_axes() {
    let mut live = t23_box(Overflow::Visible);
    assert_paint_by_paint(&live.settled(under_scope(0.5)), "visible");
    write_style(&live, "fading", OVERFLOW_X, 2);
    assert_t23_picture(&live.settled(under_scope(0.5)), "overflow-x: hidden alone");
}

/// Design T23, a guard, at a box's own 1 under a scope at 0.5:
/// `overflow-x: clip` alone clips one axis, so the box has no box and fades
/// paint by paint. A build that reads one axis as clipping reads 160.
#[test]
fn overflow_x_clip_alone_clips_one_axis() {
    let mut live = t23_box(Overflow::Visible);
    live.settled(under_scope(0.5));
    write_style(&live, "fading", OVERFLOW_X, 1);
    assert_paint_by_paint(&live.settled(under_scope(0.5)), "overflow-x: clip alone");
}

/// UNIV-7958: at its own 0.5 a box holds its fade and takes its picture
/// whatever its overflow, so its overflow changing moves nothing: visible,
/// hidden, visible again and clipping one axis, it reads 160 as one picture.
/// A split that followed the overflow and was never refreshed would draw its
/// paints at 0.5 into the canvas and composite at 0.5 again, 155, or lose the
/// fade, 200.
#[test]
fn a_fading_box_keeps_its_picture_as_its_overflow_changes() {
    let mut live = Live::new(
        &root_of(vec![fading_box(0.5, Overflow::Visible, T1, T2)], None, None),
        U,
        FRAME,
        false,
        RenderMode::RasterOrdering,
        None,
    );
    assert_t23_picture(&live.settled(PLAIN), "visible");
    write_style(&live, "fading", OVERFLOW_X, 2);
    write_style(&live, "fading", OVERFLOW_Y, 2);
    assert_t23_picture(&live.settled(PLAIN), "overflow visible to hidden");
    write_style(&live, "fading", OVERFLOW_X, 0);
    write_style(&live, "fading", OVERFLOW_Y, 0);
    assert_t23_picture(&live.settled(PLAIN), "overflow hidden to visible");
    write_style(&live, "fading", OVERFLOW_X, 1);
    assert_t23_picture(&live.settled(PLAIN), "overflow-x: clip alone");
}

/// A box named "fading" at `AT`, `size` points square, painting nothing of
/// its own, at `opacity`, holding `items`, in a CSS root over the backdrop.
fn box_of(opacity: f32, overflow: Overflow, size: f32, items: Vec<Item>) -> Vec<u8> {
    root_of(
        vec![Item::Block(Block {
            name: Some("fading"),
            at: AT,
            size: (size, size),
            opacity: Some(opacity),
            overflow,
            items,
            ..Block::default()
        })],
        None,
        None,
    )
}

/// `red_over_blue`'s two boxes, which fit in a box 160 points square.
fn red_over_blue_items() -> Vec<Item> {
    vec![
        block((20.0, 20.0), (90.0, 90.0), BLUE),
        block((60.0, 60.0), (90.0, 90.0), RED),
    ]
}

/// UNIV-7958: any CSS box below opacity 1 fades as one picture, as Chrome's
/// does, whether or not it clips. A box that doesn't clip, at 0.5 over green,
/// with red over blue inside it, reads one source-over of its full frame at
/// 0.5: in the overlap red at 0.5, not blue showing through red, and the same
/// pixels as the box that clips both axes. Paint by paint, as main draws a box
/// that doesn't clip, the overlap reads 127.5 red, 63.75 green, 63.75 blue.
#[test]
fn a_box_that_does_not_clip_fades_as_one_picture() {
    let full = render(
        &box_of(1.0, Overflow::Visible, 160.0, red_over_blue_items()),
        GREEN,
        FRAME,
        PLAIN,
    );
    let half = render(
        &box_of(0.5, Overflow::Visible, 160.0, red_over_blue_items()),
        GREEN,
        FRAME,
        PLAIN,
    );
    let clipping = render(
        &box_of(0.5, Overflow::Hidden, 160.0, red_over_blue_items()),
        GREEN,
        FRAME,
        PLAIN,
    );
    assert_one_picture_over_green(&half, 0.5, "a box that doesn't clip at 0.5");
    assert_half(&half, &full, GREEN, ALL, "a box that doesn't clip at 0.5");
    assert_area(&half, ALL, 1.0, "against the box that clips", |x, y| {
        Some(clipping.at(x, y))
    });
    one_picture(&half, "a box that doesn't clip at 0.5");
}

/// UNIV-7958: what a box that doesn't clip draws past its edge still draws,
/// faded once with the rest. The box is 100 points square at `AT`, blue at
/// (0, 0) is 80 square, and red at (60, 60), 120 square, runs 80 points past
/// the box's right and bottom. Every pixel reads one source-over of the full
/// frame at 0.5, the overflow included. A picture sized to the box would cut
/// the overflow off, and paint by paint the overlap lets blue show.
#[test]
fn overflow_past_a_box_that_does_not_clip_draws_faded_once() {
    let items = || {
        vec![
            block((0.0, 0.0), (80.0, 80.0), BLUE),
            block((60.0, 60.0), (120.0, 120.0), RED),
        ]
    };
    let full = render(
        &box_of(1.0, Overflow::Visible, 100.0, items()),
        GREEN,
        FRAME,
        PLAIN,
    );
    let half = render(
        &box_of(0.5, Overflow::Visible, 100.0, items()),
        GREEN,
        FRAME,
        PLAIN,
    );
    assert_reads(
        full.at(200, 200),
        [255.0, 0.0, 0.0],
        1.0,
        "the overflow, at full strength",
    );
    assert_half(&half, &full, GREEN, ALL, "overflow past a box at 0.5");
    one_picture(&half, "overflow past a box at 0.5");
}

/// UNIV-7958: a child's shadow that reaches past a box that doesn't clip is
/// in the box's picture, faded once. The box is 100 points square at `AT`,
/// and its white child at (20, 20), 60 square, casts a black shadow spread 40
/// points, which reaches 20 points past the box on every side, over a blue
/// child that sticks out of the box's left edge. Every pixel reads one
/// source-over of the full frame at 0.5. Paint by paint the shadow over blue,
/// past the box, reads 0, 63.75, 63.75, and a picture sized to the box would
/// cut the shadow and the blue off at its edge.
#[test]
fn a_childs_shadow_past_a_box_that_does_not_clip_fades_once() {
    let items = || {
        vec![
            block((-30.0, 30.0), (40.0, 40.0), BLUE),
            Item::Block(Block {
                at: (20.0, 20.0),
                size: (60.0, 60.0),
                color: Some(WHITE),
                shadow: Some(BoxShadow {
                    color: BLACK,
                    blur: 4.0,
                    spread: 40.0,
                }),
                ..Block::default()
            }),
        ]
    };
    let full = render(
        &box_of(1.0, Overflow::Visible, 100.0, items()),
        GREEN,
        FRAME,
        PLAIN,
    );
    let half = render(
        &box_of(0.5, Overflow::Visible, 100.0, items()),
        GREEN,
        FRAME,
        PLAIN,
    );
    assert_reads(
        full.at(30, 90),
        [0.0, 0.0, 0.0],
        1.0,
        "the shadow past the box, at full strength",
    );
    assert_half(
        &half,
        &full,
        GREEN,
        ALL,
        "a child's shadow past a box at 0.5",
    );
    one_picture(&half, "a child's shadow past a box at 0.5");
}

/// UNIV-7958: a fading box inside a fading box multiplies once each. Two
/// boxes that don't clip, each at 0.5, hold red over blue: every pixel reads
/// one source-over of the full frame at 0.25, each box one picture
/// composited once. Paint by paint the overlap lets blue show.
#[test]
fn nested_fading_boxes_multiply_once_each() {
    let nested = |outer: f32, inner: f32| {
        box_of(
            outer,
            Overflow::Visible,
            160.0,
            vec![Item::Block(Block {
                name: Some("inner"),
                size: (160.0, 160.0),
                opacity: Some(inner),
                items: red_over_blue_items(),
                ..Block::default()
            })],
        )
    };
    let full = render(&nested(1.0, 1.0), GREEN, FRAME, PLAIN);
    let faded = render(&nested(0.5, 0.5), GREEN, FRAME, PLAIN);
    let k = channels(GREEN);
    assert_area(&faded, ALL, 2.0, "two boxes at 0.5", |x, y| {
        let v = full.at(x, y);
        Some(each(|c| 0.25 * v[c] + 0.75 * k[c]))
    });
    assert_eq!(faded.canvases.len(), 2, "{:?}", faded.canvases);
    assert_eq!(faded.composites, 1, "the inner composites in the outer's");
}

/// UNIV-7958, round 1 finding 2: a zero-sized paintless child CSS box inside a
/// fading non-clipping box with no outer clip does not drop the picture back
/// to paint-by-paint fading.
#[test]
fn a_zero_sized_child_box_still_fades_as_one_picture() {
    let mut items = red_over_blue_items();
    items.push(Item::Block(Block {
        at: (10.0, 10.0),
        size: (80.0, 0.0),
        ..Block::default()
    }));
    let full = render(
        &box_of(1.0, Overflow::Visible, 160.0, items.clone()),
        GREEN,
        FRAME,
        PLAIN,
    );
    let half = render(
        &box_of(0.5, Overflow::Visible, 160.0, items),
        GREEN,
        FRAME,
        PLAIN,
    );
    assert_one_picture_over_green(&half, 0.5, "with a 0-height child box");
    assert_half(&half, &full, GREEN, ALL, "with a 0-height child box");
    one_picture(&half, "with a 0-height child box");
}

/// UNIV-7958, round 2 finding 3: a child CSS box at `visibility: hidden`
/// with a background fill draws no own paints, so a fading non-clipping parent
/// holding an oversized hidden child (past Metal's canvas limit) or an 80x0
/// hidden child (with no outer clip) still fades as one tight picture.
#[test]
fn a_visibility_hidden_child_box_with_fill_keeps_the_parents_picture() {
    let cases = [
        (
            "oversized hidden child with background fill",
            Item::Block(Block {
                at: (0.0, 0.0),
                size: (20000.0, 20000.0),
                color: Some(WHITE),
                visibility_hidden: Some(true),
                ..Block::default()
            }),
        ),
        (
            "80x0 hidden child with background fill",
            Item::Block(Block {
                at: (10.0, 10.0),
                size: (80.0, 0.0),
                color: Some(WHITE),
                visibility_hidden: Some(true),
                ..Block::default()
            }),
        ),
    ];
    for (label, hidden_child) in cases {
        let mut items = red_over_blue_items();
        items.push(hidden_child);
        let full = render(
            &box_of(1.0, Overflow::Visible, 160.0, items.clone()),
            GREEN,
            FRAME,
            PLAIN,
        );
        let half = render(
            &box_of(0.5, Overflow::Visible, 160.0, items),
            GREEN,
            FRAME,
            PLAIN,
        );
        assert_one_picture_over_green(&half, 0.5, label);
        assert_half(&half, &full, GREEN, ALL, label);
        one_picture(&half, label);
    }
}

/// UNIV-7958, round 2 cause A: a fading non-clipping box holding a LayerMask
/// over two overlapping shapes (and no outer clip) bounds the masked group
/// and fades it as one picture.
#[test]
fn a_fading_box_holding_a_layer_mask_fades_as_one_picture() {
    let scene = |opacity: f32| {
        Scene {
            root: Unit {
                items: vec![Item::Block(Block {
                    at: AT,
                    size: (160.0, 160.0),
                    opacity: Some(opacity),
                    items: vec![Item::Masked {
                        at: AT,
                        size: (160.0, 160.0),
                        items: vec![Item::Block(Block {
                            at: (0.0, 0.0),
                            size: (160.0, 160.0),
                            items: red_over_blue_items(),
                            ..Block::default()
                        })],
                    }],
                    ..Block::default()
                })],
                ..Unit::css(300.0, 300.0)
            },
            units: Vec::new(),
            photo: None,
        }
        .bytes()
    };
    let full = render(&scene(1.0), GREEN, FRAME, PLAIN);
    let half = render(&scene(0.5), GREEN, FRAME, PLAIN);
    assert_one_picture_over_green(&half, 0.5, "fading box holding a layer mask");
    assert_half(&half, &full, GREEN, ALL, "fading box holding a layer mask");
}

/// UNIV-7958, round 1 finding 3: a clipping hosted artboard with a non-identity
/// self_transform (scale, rotation, or CSS slot offset) inside a fading
/// non-clipping CSS box must not be cut off by the parent box's picture.
#[test]
fn a_transformed_clipping_hosted_artboard_is_not_cut_by_its_fading_parent() {
    let cases = [
        (
            "scaled hosted artboard",
            Unit {
                frame_clip: true,
                background: Some(BLUE),
                scale: (2.0, 1.5),
                items: vec![block((40.0, 40.0), (50.0, 50.0), RED)],
                ..Unit::css(100.0, 100.0)
            },
            (190, 130),
        ),
        (
            "rotated hosted artboard",
            Unit {
                frame_clip: true,
                background: Some(BLUE),
                rotation: 0.6,
                items: vec![block((10.0, 10.0), (80.0, 80.0), RED)],
                ..Unit::css(100.0, 100.0)
            },
            (70, 140),
        ),
    ];
    for (label, hosted, sample) in cases {
        let scene = |opacity: f32| {
            clipped_root_of(
                vec![Item::Block(Block {
                    at: (40.0, 40.0),
                    size: (100.0, 100.0),
                    opacity: Some(opacity),
                    items: vec![Item::Host(Host::plain("host", 0, (40.0, 20.0), 1.0))],
                    ..Block::default()
                })],
                vec![hosted.clone()],
            )
        };
        let full = render(&scene(1.0), GREEN, FRAME, PLAIN);
        assert!(
            differs_from(full.at(sample.0, sample.1), GREEN),
            "{label}: transformed hosted artboard draws at {sample:?}"
        );
        let half = render(&scene(0.5), GREEN, FRAME, PLAIN);
        assert_half(&half, &full, GREEN, ALL, label);
        one_picture(&half, label);
    }

    // CSS slot frame translated by x=60, y=0 (Artboard::self_transform).
    let slot_scene = |opacity: f32| {
        clipped_root_of(
            vec![Item::Block(Block {
                at: (20.0, 20.0),
                size: (100.0, 100.0),
                opacity: Some(opacity),
                items: vec![Item::Host(Host {
                    layout: Some((100.0, 100.0)),
                    ..Host::plain("slot", 0, (0.0, 0.0), 1.0)
                })],
                ..Block::default()
            })],
            vec![Unit {
                frame_clip: true,
                background: Some(BLUE),
                items: vec![block((40.0, 20.0), (50.0, 60.0), RED)],
                ..Unit::css(100.0, 100.0)
            }],
        )
    };
    let draw_slot = |opacity: f32| {
        let mut live = Live::new(
            &slot_scene(opacity),
            GREEN,
            FRAME,
            false,
            RenderMode::RasterOrdering,
            None,
        );
        let hosted = live
            .root
            .with_artboard(|root| {
                root.find_handle::<nux_runtime::source::nested_artboard_layout::NestedArtboardLayout>("slot")
                    .and_then(|slot| {
                        slot.with(|object| {
                            object
                                .as_nested_artboard()?
                                .artboard_instance_default()
                                .map(|instance| instance.core_handle())
                        })
                        .flatten()
                    })
            })
            .expect("hosted slot artboard");
        assert!(CoreRegistry::set_double_handle(
            &hosted,
            i32::from(nux_runtime::source::generated::node_base::NodeBase::X_PROPERTY_KEY),
            60.0,
        ));
        live.settled(PLAIN)
    };
    let full = draw_slot(1.0);
    assert!(
        differs_from(full.at(150, 70), GREEN),
        "slot offset reaches x=150"
    );
    let half = draw_slot(0.5);
    assert_half(&half, &full, GREEN, ALL, "CSS slot offset x=60");
    one_picture(&half, "CSS slot offset x=60");
}

/// UNIV-7958, round 1 cause A: every Exact kind (shape, box paint with shadow
/// and stroke, image) under a non-identity transform (rotation and scale)
/// between the entry and the fading non-clipping box must never be cut by the
/// picture.
#[test]
fn transformed_exact_entries_are_not_cut_by_their_fading_parent() {
    // 1. Shape inside a rotated and scaled wrapper box.
    let shape_scene = |opacity: f32| {
        root_of(
            vec![Item::Block(Block {
                at: (80.0, 80.0),
                size: (100.0, 100.0),
                opacity: Some(opacity),
                items: vec![Item::Block(Block {
                    at: (10.0, 10.0),
                    size: (60.0, 60.0),
                    rotation: 0.5,
                    scale: Some((1.8, 1.4)),
                    items: vec![
                        Item::Shape {
                            at: (0.0, 0.0),
                            size: (50.0, 50.0),
                            color: BLUE,
                        },
                        Item::Shape {
                            at: (20.0, 20.0),
                            size: (50.0, 50.0),
                            color: RED,
                        },
                    ],
                    ..Block::default()
                })],
                ..Block::default()
            })],
            None,
            None,
        )
    };
    let full = render(&shape_scene(1.0), GREEN, FRAME, PLAIN);
    let half = render(&shape_scene(0.5), GREEN, FRAME, PLAIN);
    assert_half(&half, &full, GREEN, ALL, "rotated and scaled shapes");
    one_picture(&half, "rotated and scaled shapes");

    // 2. Box paint with shadow and stroke under rotation and non-uniform scale.
    let box_paint_scene = |opacity: f32| {
        root_of(
            vec![Item::Block(Block {
                at: (80.0, 80.0),
                size: (100.0, 100.0),
                opacity: Some(opacity),
                items: vec![Item::Block(Block {
                    at: (20.0, 20.0),
                    size: (60.0, 60.0),
                    rotation: 0.45,
                    scale: Some((1.6, 1.3)),
                    color: Some(WHITE),
                    stroke: Some((10.0, BLUE)),
                    shadow: Some(BoxShadow {
                        color: BLACK,
                        blur: 6.0,
                        spread: 12.0,
                    }),
                    items: vec![block((15.0, 15.0), (30.0, 30.0), RED)],
                    ..Block::default()
                })],
                ..Block::default()
            })],
            None,
            None,
        )
    };
    let full = render(&box_paint_scene(1.0), GREEN, FRAME, PLAIN);
    let half = render(&box_paint_scene(0.5), GREEN, FRAME, PLAIN);
    assert_half(
        &half,
        &full,
        GREEN,
        ALL,
        "rotated and scaled box paint with shadow and stroke",
    );
    one_picture(&half, "rotated and scaled box paint with shadow and stroke");

    // 3. Image under rotation and scale (with a second painted box so it is not
    //    a lone picture and takes a canvas).
    let image_scene = |opacity: f32| {
        root_of(
            vec![Item::Block(Block {
                at: (70.0, 70.0),
                size: (100.0, 100.0),
                opacity: Some(opacity),
                items: vec![
                    block((0.0, 0.0), (50.0, 50.0), BLUE),
                    Item::Block(Block {
                        at: (20.0, 20.0),
                        size: (64.0, 64.0),
                        rotation: 0.4,
                        scale: Some((1.5, 1.5)),
                        items: vec![Item::Photo { at: (0.0, 0.0) }],
                        ..Block::default()
                    }),
                ],
                ..Block::default()
            })],
            None,
            Some(photo()),
        )
    };
    let full = render(&image_scene(1.0), GREEN, FRAME, PLAIN);
    let half = render(&image_scene(0.5), GREEN, FRAME, PLAIN);
    assert_half(&half, &full, GREEN, ALL, "rotated and scaled image");
    one_picture(&half, "rotated and scaled image");
}

/// UNIV-7958, round 1 finding 1: a visible Rive ClippingShape covering a
/// non-clipping fading CSS box that falls back to a fade-only scope (under a
/// draw visitor) and contains a translated (non-CSS) LayoutComponent must keep
/// ClippingShapeEnd outside the box's bracket so the box's 0.5 opacity save is
/// not popped early.
#[test]
fn a_fading_box_under_a_clipping_shape_keeps_its_fallback_scope_balanced() {
    let scene = |opacity: f32| {
        root_of(
            vec![Item::Clipped {
                at: (0.0, 0.0),
                size: (250.0, 250.0),
                items: vec![Item::Block(Block {
                    name: Some("fading"),
                    at: (20.0, 20.0),
                    size: (180.0, 180.0),
                    opacity: Some(opacity),
                    items: vec![Item::TranslatedBox {
                        at: (20.0, 20.0),
                        size: (80.0, 80.0),
                        clip: true,
                        items: vec![Item::Shape {
                            at: (0.0, 0.0),
                            size: (80.0, 80.0),
                            color: RED,
                        }],
                    }],
                    ..Block::default()
                })],
            }],
            None,
            None,
        )
    };
    let mut live_full = Live::new(
        &scene(1.0),
        GREEN,
        FRAME,
        false,
        RenderMode::RasterOrdering,
        None,
    );
    settle(&live_full.root);
    let full = live_full.draw_visited(PLAIN);
    assert_reads(full.at(80, 80), [255.0, 0.0, 0.0], 1.0, "red at full");

    let mut live_half = Live::new(
        &scene(0.5),
        GREEN,
        FRAME,
        false,
        RenderMode::RasterOrdering,
        None,
    );
    settle(&live_half.root);
    let half = live_half.draw_visited(PLAIN);
    no_picture(&half, "draw visitor uses fallback scope");
    assert_reads(
        half.at(80, 80),
        [127.5, 127.5, 0.0],
        1.0,
        "red inside translated child stays faded at 0.5, not popped to 1.0",
    );
}

/// UNIV-7958, round 1 finding 4 (scroll): a hosted artboard with BitmapCache
/// enabled sits inside a parent scroll viewport clipping [0, 0, 200, 200].
/// On frame 1, the artboard sits at y=150 so the viewport clips y>50. On
/// frame 2, the viewport scrolls the artboard to y=0 (fully visible), reusing
/// its cached bitmap. The fading box inside the cached artboard must not have
/// had the frame-1 scroll clip baked into the cached bitmap.
#[test]
fn a_cached_hosted_artboard_under_a_moving_scroll_does_not_bake_the_scroll_clip() {
    use nux_runtime::mechanical_port::source::constraints::scrolling::scroll_constraint::ScrollConstraint;
    use nux_runtime::mechanical_port::source::generated::constraints::scrolling::scroll_constraint_base::ScrollConstraintBase;

    let cached_unit = Unit {
        cached: true,
        items: vec![Item::Block(Block {
            name: Some("fading"),
            at: (0.0, 0.0),
            size: (200.0, 200.0),
            opacity: Some(0.5),
            items: vec![
                block((0.0, 0.0), (200.0, 200.0), BLUE),
                block((20.0, 20.0), (160.0, 160.0), RED),
            ],
            ..Block::default()
        })],
        ..Unit::css(200.0, 200.0)
    };
    let scene = Scene {
        root: Unit {
            items: vec![Item::Block(Block {
                name: Some("viewport"),
                at: (0.0, 0.0),
                size: (200.0, 200.0),
                overflow: Overflow::Hidden,
                items: vec![Item::Block(Block {
                    name: Some("content"),
                    at: (0.0, 0.0),
                    size: (200.0, 350.0),
                    scroll: true,
                    items: vec![Item::Block(Block {
                        name: Some("row"),
                        at: (0.0, 150.0),
                        size: (200.0, 200.0),
                        items: vec![Item::Host(Host::plain("host", 0, (0.0, 0.0), 1.0))],
                        ..Block::default()
                    })],
                    ..Block::default()
                })],
                ..Block::default()
            })],
            ..Unit::css(200.0, 200.0)
        },
        units: vec![cached_unit],
        photo: None,
    }
    .bytes();

    let mut live = Live::new(
        &scene,
        GREEN,
        (200, 200),
        false,
        RenderMode::RasterOrdering,
        None,
    );
    // Frame 1: host is at y=150 in viewport, so only top 50px are visible.
    let frame1 = live.settled(PLAIN);
    assert_reads(
        frame1.at(100, 180),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 1 top visible band of faded red",
    );
    assert_reads(
        frame1.at(100, 20),
        [0.0, 255.0, 0.0],
        1.0,
        "frame 1 above scrolled host",
    );

    // Frame 2: scroll viewport down 150px so the hosted artboard moves to y=0.
    let scroller = live
        .root
        .with_artboard(|root| {
            root.find_all_handles::<ScrollConstraint>()
                .into_iter()
                .next()
        })
        .expect("scroll constraint");
    assert!(CoreRegistry::set_double_handle(
        &scroller,
        i32::from(ScrollConstraintBase::SCROLL_OFFSET_Y_PROPERTY_KEY),
        -150.0,
    ));
    let frame2 = live.settled(PLAIN);
    assert_reads(
        frame2.at(100, 30),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 2 top band after scrolling into view",
    );
    assert_reads(
        frame2.at(100, 120),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 2 bottom band must not be baked away by frame 1 scroll clip",
    );
}

/// UNIV-7958, round 1 finding 4 (content transform): a hosted artboard with
/// BitmapCache enabled and a non-identity self_transform (scale 2x) inside a
/// clipping parent must not project the parent's clip into the cached raster
/// through self_transform. When the host later pans so the rest of the scaled
/// artboard enters the parent clip, the cached bitmap is reused and must still
/// contain the full fading box.
#[test]
fn a_cached_hosted_artboard_with_a_content_transform_is_not_clipped_in_cached_raster() {
    use nux_runtime::mechanical_port::source::nested_artboard::NestedArtboard;

    let cached_unit = Unit {
        cached: true,
        scale: (2.0, 2.0),
        items: vec![Item::Block(Block {
            name: Some("fading"),
            at: (0.0, 0.0),
            size: (200.0, 200.0),
            opacity: Some(0.5),
            items: vec![
                block((0.0, 0.0), (200.0, 200.0), BLUE),
                block((20.0, 20.0), (160.0, 160.0), RED),
            ],
            ..Block::default()
        })],
        ..Unit::css(200.0, 200.0)
    };
    let scene = Scene {
        root: Unit {
            frame_clip: true,
            items: vec![Item::Host(Host::plain("host", 0, (0.0, 0.0), 1.0))],
            ..Unit::css(200.0, 200.0)
        },
        units: vec![cached_unit],
        photo: None,
    }
    .bytes();

    let mut live = Live::new(
        &scene,
        GREEN,
        (200, 200),
        false,
        RenderMode::RasterOrdering,
        None,
    );
    // Frame 1: host at (0, 0), hosted artboard scaled 2x -> root clips x>100
    // in hosted artboard space. BitmapCache rasterizes the untransformed
    // artboard.
    let frame1 = live.settled(PLAIN);
    assert_reads(
        frame1.at(100, 100),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 1 visible left quadrant of scaled cached artboard",
    );
    // Frame 2: pan host to x=-200 (no change to hosted content_revision or
    // raster dimensions), bringing hosted x=100..200 into view.
    let host = live
        .root
        .with_artboard(|root| root.find_handle::<NestedArtboard>("host"))
        .expect("host");
    assert!(CoreRegistry::set_double_handle(
        &host,
        i32::from(nux_runtime::source::generated::node_base::NodeBase::X_PROPERTY_KEY),
        -200.0,
    ));
    let frame2 = live.settled(PLAIN);
    assert_reads(
        frame2.at(100, 100),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 2 right quadrant must not be baked away by frame 1 self_transform clip",
    );
}

/// UNIV-7958, round 2 finding 2 (hosted artboard): an uncached hosted artboard
/// (frame_clip off) sits under a parent scroll viewport and contains a
/// LayerMask around a 200x200 non-clipping fading CSS box. Frame 1 rasterizes
/// the box into the LayerMask's cached content_canvas while only y=0..50 sits
/// inside the parent scroll viewport. On frame 2 the parent scrolls to y=0 and
/// LayerMask reuses its cached content_canvas; y=50..200 must not be baked
/// away by the frame 1 scroll clip.
#[test]
fn a_layer_mask_in_a_hosted_artboard_under_a_moving_scroll_does_not_bake_the_scroll_clip() {
    use nux_runtime::mechanical_port::source::constraints::scrolling::scroll_constraint::ScrollConstraint;
    use nux_runtime::mechanical_port::source::generated::constraints::scrolling::scroll_constraint_base::ScrollConstraintBase;

    let masked_unit = Unit {
        cached: false,
        frame_clip: false,
        items: vec![Item::Masked {
            at: (0.0, 0.0),
            size: (200.0, 200.0),
            items: vec![Item::Block(Block {
                name: Some("fading"),
                at: (0.0, 0.0),
                size: (200.0, 200.0),
                opacity: Some(0.5),
                items: vec![
                    block((0.0, 0.0), (200.0, 200.0), BLUE),
                    block((20.0, 20.0), (160.0, 160.0), RED),
                ],
                ..Block::default()
            })],
        }],
        ..Unit::css(200.0, 200.0)
    };
    let scene = Scene {
        root: Unit {
            items: vec![Item::Block(Block {
                name: Some("viewport"),
                at: (0.0, 0.0),
                size: (200.0, 200.0),
                overflow: Overflow::Hidden,
                items: vec![Item::Block(Block {
                    name: Some("content"),
                    at: (0.0, 0.0),
                    size: (200.0, 350.0),
                    scroll: true,
                    items: vec![Item::Block(Block {
                        name: Some("row"),
                        at: (0.0, 150.0),
                        size: (200.0, 200.0),
                        items: vec![Item::Host(Host::plain("host", 0, (0.0, 0.0), 1.0))],
                        ..Block::default()
                    })],
                    ..Block::default()
                })],
                ..Block::default()
            })],
            ..Unit::css(200.0, 200.0)
        },
        units: vec![masked_unit],
        photo: None,
    }
    .bytes();

    let mut live = Live::new(
        &scene,
        GREEN,
        (200, 200),
        false,
        RenderMode::RasterOrdering,
        None,
    );
    let frame1 = live.settled(PLAIN);
    assert_reads(
        frame1.at(100, 180),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 1 visible top band of masked fading box",
    );
    assert_reads(
        frame1.at(100, 20),
        [0.0, 255.0, 0.0],
        1.0,
        "frame 1 above scrolled host",
    );

    let scroller = live
        .root
        .with_artboard(|root| {
            root.find_all_handles::<ScrollConstraint>()
                .into_iter()
                .next()
        })
        .expect("scroll constraint");
    assert!(CoreRegistry::set_double_handle(
        &scroller,
        i32::from(ScrollConstraintBase::SCROLL_OFFSET_Y_PROPERTY_KEY),
        -150.0,
    ));
    let frame2 = live.settled(PLAIN);
    assert_reads(
        frame2.at(100, 30),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 2 top band after scrolling into view",
    );
    assert_reads(
        frame2.at(100, 120),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 2 bottom band must not be baked away by frame 1 scroll clip in LayerMask canvas",
    );
}

/// UNIV-7958, round 2 finding 2 (single artboard): an ancestor clip outside a
/// LayerMask (both a CSS overflow clip that opens to visible and a Rive
/// ClippingShape whose source rectangle grows from height 50 to height 200)
/// changes on frame 2 without dirtying the masked subtree. The fading
/// non-clipping box inside the LayerMask must not bake the frame-1 outer clip
/// into the LayerMask's cached content_canvas.
#[test]
fn a_layer_mask_under_a_growing_ancestor_clip_does_not_bake_the_old_clip() {
    use nux_runtime::mechanical_port::source::generated::shapes::parametric_path_base::ParametricPathBase;
    use nux_runtime::mechanical_port::source::shapes::rectangle::Rectangle;

    // Case 1: CSS overflow clip on `outer` (height 50) switches to visible on
    // frame 2 without changing layout or dirtying the masked subtree.
    let css_scene = Scene {
        root: Unit {
            items: vec![Item::Block(Block {
                name: Some("outer"),
                at: (0.0, 0.0),
                size: (200.0, 50.0),
                overflow: Overflow::Hidden,
                items: vec![Item::Masked {
                    at: (0.0, 0.0),
                    size: (200.0, 200.0),
                    items: vec![Item::Block(Block {
                        name: Some("fading"),
                        at: (0.0, 0.0),
                        size: (200.0, 200.0),
                        opacity: Some(0.5),
                        items: vec![
                            block((0.0, 0.0), (200.0, 200.0), BLUE),
                            block((20.0, 20.0), (160.0, 160.0), RED),
                        ],
                        ..Block::default()
                    })],
                }],
                ..Block::default()
            })],
            ..Unit::css(200.0, 200.0)
        },
        units: Vec::new(),
        photo: None,
    }
    .bytes();

    let mut live = Live::new(
        &css_scene,
        GREEN,
        (200, 200),
        false,
        RenderMode::RasterOrdering,
        None,
    );
    let frame1 = live.settled(PLAIN);
    assert_reads(
        frame1.at(100, 30),
        [127.5, 127.5, 0.0],
        1.0,
        "css outer clip: frame 1 inside 50px clip",
    );
    assert_reads(
        frame1.at(100, 120),
        [0.0, 255.0, 0.0],
        1.0,
        "css outer clip: frame 1 outside 50px clip",
    );

    let outer = box_record(&live.root, "outer");
    assert!(CoreRegistry::set_double_handle(
        &outer,
        i32::from(OVERFLOW_X),
        0.0,
    ));
    assert!(CoreRegistry::set_double_handle(
        &outer,
        i32::from(OVERFLOW_Y),
        0.0,
    ));
    let frame2 = live.settled(PLAIN);
    assert_reads(
        frame2.at(100, 120),
        [127.5, 127.5, 0.0],
        1.0,
        "css outer clip: frame 2 bottom band must not be baked away by frame 1 overflow clip",
    );

    // Case 2: Rive ClippingShape outside the LayerMask grows from height 50 to
    // height 200 on frame 2 without dirtying the masked subtree.
    let clip_scene = Scene {
        root: Unit {
            items: vec![Item::Clipped {
                at: (0.0, 0.0),
                size: (200.0, 50.0),
                items: vec![Item::Masked {
                    at: (0.0, 0.0),
                    size: (200.0, 200.0),
                    items: vec![Item::Block(Block {
                        name: Some("fading"),
                        at: (0.0, 0.0),
                        size: (200.0, 200.0),
                        opacity: Some(0.5),
                        items: vec![
                            block((0.0, 0.0), (200.0, 200.0), BLUE),
                            block((20.0, 20.0), (160.0, 160.0), RED),
                        ],
                        ..Block::default()
                    })],
                }],
            }],
            ..Unit::css(200.0, 200.0)
        },
        units: Vec::new(),
        photo: None,
    }
    .bytes();

    let mut live = Live::new(
        &clip_scene,
        GREEN,
        (200, 200),
        false,
        RenderMode::RasterOrdering,
        None,
    );
    let frame1 = live.settled(PLAIN);
    assert_reads(
        frame1.at(100, 30),
        [127.5, 127.5, 0.0],
        1.0,
        "clipping shape: frame 1 inside 50px clip",
    );
    assert_reads(
        frame1.at(100, 120),
        [0.0, 255.0, 0.0],
        1.0,
        "clipping shape: frame 1 outside 50px clip",
    );

    // Grow the ClippingShape's source rectangle from 50 to 400 (centered at
    // y=25 so it covers y=0..200).
    let clip_rect = live
        .root
        .with_artboard(|root| {
            root.find_all_handles::<Rectangle>().into_iter().find(|h| {
                CoreRegistry::get_double_handle(
                    h,
                    i32::from(ParametricPathBase::HEIGHT_PROPERTY_KEY),
                ) == Some(50.0)
            })
        })
        .expect("clipping shape source rectangle");
    assert!(CoreRegistry::set_double_handle(
        &clip_rect,
        i32::from(ParametricPathBase::HEIGHT_PROPERTY_KEY),
        400.0,
    ));
    let frame2 = live.settled(PLAIN);
    assert_reads(
        frame2.at(100, 120),
        [127.5, 127.5, 0.0],
        1.0,
        "clipping shape: frame 2 bottom band must not be baked away by frame 1 clipping shape",
    );
}

/// UNIV-7958, round 3 finding 1 (case 1, mask source): a ClippingShape on the
/// LayerMask's source node sits outside SourceStart..SourceEnd, so it is not
/// in force on the mask_canvas renderer. A fading 200x200 box at opacity 0.5
/// under that source node must not be cropped to the 200x50 ClippingShape and
/// must mask the same 200x200 region as at opacity 1.0.
#[test]
fn a_clip_on_a_layer_mask_source_node_does_not_crop_its_fading_box() {
    let scene = |opacity: f32| {
        Scene {
            root: Unit {
                items: vec![Item::MaskedClipped {
                    clip_at: (0.0, 0.0),
                    clip_size: (200.0, 50.0),
                    clip_on_source: true,
                    source_items: vec![
                        Item::Block(Block {
                            name: Some("fading_mask"),
                            at: (0.0, 0.0),
                            size: (200.0, 200.0),
                            color: Some(WHITE),
                            opacity: Some(opacity),
                            items: vec![block((0.0, 0.0), (200.0, 200.0), WHITE)],
                            ..Block::default()
                        }),
                        // Drawn first under the source Node so SourceStart
                        // precedes fading_mask's LayoutProxy in draw order.
                        Item::Shape {
                            at: (0.0, 0.0),
                            size: (10.0, 10.0),
                            color: WHITE,
                        },
                    ],
                    items: vec![Item::Shape {
                        at: (0.0, 0.0),
                        size: (200.0, 200.0),
                        color: RED,
                    }],
                }],
                ..Unit::css(200.0, 200.0)
            },
            units: Vec::new(),
            photo: None,
        }
        .bytes()
    };

    let full = render(&scene(1.0), GREEN, (200, 200), PLAIN);
    assert_reads(
        full.at(100, 25),
        [255.0, 0.0, 0.0],
        1.0,
        "opacity 1.0 mask source top band",
    );
    assert_reads(
        full.at(100, 120),
        [255.0, 0.0, 0.0],
        1.0,
        "opacity 1.0 mask source bottom band (outside ClippingShape)",
    );

    let half = render(&scene(0.5), GREEN, (200, 200), PLAIN);
    assert_reads(
        half.at(100, 25),
        [127.5, 127.5, 0.0],
        1.0,
        "opacity 0.5 mask source top band",
    );
    assert_reads(
        half.at(100, 120),
        [127.5, 127.5, 0.0],
        1.0,
        "opacity 0.5 mask source bottom band must not be cropped by ClippingShape outside SourceStart..SourceEnd",
    );
}

/// UNIV-7958, round 3 finding 1 (case 2, mask content): a LayerMask and a
/// visible 200x50 ClippingShape on the same parent node place ClipStart..End
/// outside MaskStart..MaskEnd. On frame 1 the fading box's picture inside
/// content_canvas must not bake that ClippingShape's crop; on frame 2 after
/// the ClippingShape is hidden, the cached content_canvas shows the whole box.
#[test]
fn a_clip_on_the_same_node_as_a_layer_mask_does_not_bake_into_content_canvas() {
    use nux_runtime::mechanical_port::source::generated::shapes::clipping_shape_base::ClippingShapeBase;
    use nux_runtime::mechanical_port::source::shapes::clipping_shape::ClippingShape;

    let scene = Scene {
        root: Unit {
            items: vec![Item::MaskedClipped {
                clip_at: (0.0, 0.0),
                clip_size: (200.0, 50.0),
                clip_on_source: false,
                source_items: vec![Item::Shape {
                    at: (0.0, 0.0),
                    size: (200.0, 200.0),
                    color: WHITE,
                }],
                items: vec![Item::Block(Block {
                    name: Some("fading"),
                    at: (0.0, 0.0),
                    size: (200.0, 200.0),
                    opacity: Some(0.5),
                    items: vec![
                        block((0.0, 0.0), (200.0, 200.0), BLUE),
                        block((20.0, 20.0), (160.0, 160.0), RED),
                    ],
                    ..Block::default()
                })],
            }],
            ..Unit::css(200.0, 200.0)
        },
        units: Vec::new(),
        photo: None,
    }
    .bytes();

    let mut live = Live::new(
        &scene,
        GREEN,
        (200, 200),
        false,
        RenderMode::RasterOrdering,
        None,
    );
    let frame1 = live.settled(PLAIN);
    assert_reads(
        frame1.at(100, 25),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 1 inside 50px ClippingShape on same node as LayerMask",
    );
    assert_reads(
        frame1.at(100, 120),
        [0.0, 255.0, 0.0],
        1.0,
        "frame 1 outside 50px ClippingShape on same node as LayerMask",
    );

    // Hide the ClippingShape without dirtying the LayerMask.
    let clip = live
        .root
        .with_artboard(|root| root.find_all_handles::<ClippingShape>().into_iter().next())
        .expect("clipping shape");
    assert!(CoreRegistry::set_bool_handle(
        &clip,
        i32::from(ClippingShapeBase::IS_VISIBLE_PROPERTY_KEY),
        false,
    ));
    let frame2 = live.settled(PLAIN);
    assert_reads(
        frame2.at(100, 25),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 2 top band after hiding ClippingShape",
    );
    assert_reads(
        frame2.at(100, 120),
        [127.5, 127.5, 0.0],
        1.0,
        "frame 2 bottom band must not be baked away by ClippingShape on same node as LayerMask",
    );
}

/// UNIV-7958, a guard: a Rive-made node, with no CSS record, keeps upstream's
/// per-paint fade at 0.5 (transform_component.cpp:110-116 multiplies a node's
/// opacity down to each paint): in the overlap red at 0.5 over blue at 0.5
/// over green, and no picture.
#[test]
fn a_rive_made_node_at_half_fades_paint_by_paint() {
    let scene = Scene {
        root: Unit {
            items: vec![Item::Group {
                opacity: 0.5,
                items: vec![
                    Item::Shape {
                        at: (60.0, 60.0),
                        size: (90.0, 90.0),
                        color: RED,
                    },
                    Item::Shape {
                        at: (100.0, 100.0),
                        size: (90.0, 90.0),
                        color: BLUE,
                    },
                ],
            }],
            ..Unit::rive(300.0, 300.0)
        },
        units: Vec::new(),
        photo: None,
    }
    .bytes();
    let drawn = render(&scene, GREEN, FRAME, PLAIN);
    // In a Rive artboard the first item written draws on top.
    assert_reads(
        drawn.at(OVERLAP.0, OVERLAP.1),
        [127.5, 63.75, 63.75],
        1.0,
        "the overlap, red over blue paint by paint",
    );
    no_picture(&drawn, "a Rive-made node at 0.5");
}

/// A CSS root of `FRAME`'s size that clips by its frame, holding `items`
/// over the backdrop, with `units` for its hosts.
fn clipped_root_of(items: Vec<Item>, units: Vec<Unit>) -> Vec<u8> {
    Scene {
        root: Unit {
            frame_clip: true,
            items,
            ..Unit::css(300.0, 300.0)
        },
        units,
        photo: None,
    }
    .bytes()
}

/// The canvas of a picture that takes the clip in force at a root that clips
/// by its 300 point frame: 300 points and two guard pixels each side, rounded
/// up to 64.
const ROOT_CLIP_CANVAS: (u32, u32) = (320, 320);

/// A box named "fading" at `AT`, 160 points square, that doesn't clip, at
/// `opacity`, holding a white box of its size and `over` on top of it.
fn labeled(opacity: f32, over: Item) -> Item {
    Item::Block(Block {
        name: Some("fading"),
        at: AT,
        size: (160.0, 160.0),
        opacity: Some(opacity),
        items: vec![block((0.0, 0.0), (160.0, 160.0), WHITE), over],
        ..Block::default()
    })
}

/// UNIV-7958 + UNIV-7977: a box that doesn't clip and holds text over an
/// opaque background fades as one picture sized to what it draws (the 160x160
/// box plus exact text ink, 192x192 with guard and 64-pixel alignment), and
/// every pixel reads one source-over of its full frame at 0.5. Paint by paint
/// the text's ink lets the white show through: inside a glyph it reads
/// 0.5·0 + 0.5·(0.5·255 + 0.5·K) where one picture reads 0.5·K.
#[test]
fn a_box_holding_text_fades_as_one_picture() {
    let title = || title_item((10.0, 60.0), 140.0);
    let full = render(
        &clipped_root_of(vec![labeled(1.0, title())], Vec::new()),
        GREEN,
        FRAME,
        PLAIN,
    );
    let half = render(
        &clipped_root_of(vec![labeled(0.5, title())], Vec::new()),
        GREEN,
        FRAME,
        PLAIN,
    );
    assert_half(&half, &full, GREEN, ALL, "a box holding text at 0.5");
    one_picture(&half, "a box holding text at 0.5");
    assert_eq!(half.canvases, [(192, 192)], "tight to the box and text ink");
}

/// UNIV-7958: a box that doesn't clip and holds a CSS artboard hosted with no
/// clip, red over blue over the box's white, fades as one picture. A hosted
/// artboard that doesn't clip has no exact bound, so the box takes the clip
/// in force, the root's frame. Paint by paint the overlap lets blue show.
#[test]
fn a_box_holding_a_host_that_does_not_clip_fades_as_one_picture() {
    let unit = || Unit {
        items: red_over_blue_items(),
        ..Unit::css(160.0, 160.0)
    };
    let scene = |opacity: f32| {
        clipped_root_of(
            vec![labeled(
                opacity,
                Item::Host(Host::plain("host", 0, (0.0, 0.0), 1.0)),
            )],
            vec![unit()],
        )
    };
    let full = render(&scene(1.0), GREEN, FRAME, PLAIN);
    let half = render(&scene(0.5), GREEN, FRAME, PLAIN);
    assert_half(&half, &full, GREEN, ALL, "a box holding a host at 0.5");
    one_picture(&half, "a box holding a host at 0.5");
    assert_eq!(half.canvases, [ROOT_CLIP_CANVAS], "the clip in force");
}

/// UNIV-7958: a box that doesn't clip and holds a list fades as one picture,
/// and keeps what a row draws past the list's own box. The page, 400 square,
/// holds "Fade", 300 square, red, at 0.5 with overflow visible, around the
/// list of one Screen: T10's, 300 square and not clipping, with one more gray
/// block at (250, 250), 100 square, that reaches past the Screen and the
/// list. A list has no exact bound, so the box takes the clip in force, the
/// page's frame. Inside T10's row the Screen covers the red, so it reads
/// 0.5·85 + 0.5·40, 62.5. Paint by paint the red shows through the row:
/// [116.25, 52.5, 52.5]. Past the list the block reads 62.5 too; a picture
/// cut at the list's box would lose it there: 40.
#[test]
fn a_box_holding_a_list_fades_as_one_picture() {
    let mut screen = t10_screen();
    screen
        .items
        .push(block((250.0, 250.0), (100.0, 100.0), ROW_GRAY));
    let page = Page {
        fade: Some(0.5),
        fade_overflow: Overflow::Visible,
        fade_size: (300.0, 300.0),
        fade_color: Some(0xffff_0000),
        ..Page::one((400.0, 400.0), screen)
    };
    let mut live = Live::new(
        &page.bytes(),
        BLUE_40,
        (400, 400),
        false,
        RenderMode::RasterOrdering,
        None,
    );
    bind_page(&live.file, &live.root);
    settle(&live.root);
    let drawn = live.settled(PLAIN);
    assert_reads(
        drawn.at(IN_CHILD.0, IN_CHILD.1),
        gray(0.5 * 85.0 + 0.5 * 40.0),
        1.0,
        "the row, in Fade at 0.5",
    );
    assert_reads(
        drawn.at(330, 330),
        gray(0.5 * 85.0 + 0.5 * 40.0),
        1.0,
        "the block past the list, in Fade at 0.5",
    );
    one_picture(&drawn, "Fade at 0.5 holding the list");
    assert_eq!(drawn.canvases, [(448, 448)], "the clip in force");
}

/// UNIV-7958: nested fading boxes multiply once each when the inner holds
/// text. Two boxes that don't clip, each at 0.5, the inner holding a black
/// title over white: every pixel reads one source-over of the full frame at
/// 0.25, from two canvases, the inner composited in the outer's.
#[test]
fn nested_fading_boxes_holding_text_multiply_once_each() {
    let nested = |outer: f32, inner: f32| {
        clipped_root_of(
            vec![Item::Block(Block {
                name: Some("outer"),
                at: AT,
                size: (160.0, 160.0),
                opacity: Some(outer),
                items: vec![Item::Block(Block {
                    name: Some("inner"),
                    size: (160.0, 160.0),
                    opacity: Some(inner),
                    items: vec![
                        block((0.0, 0.0), (160.0, 160.0), WHITE),
                        title_item((10.0, 60.0), 140.0),
                    ],
                    ..Block::default()
                })],
                ..Block::default()
            })],
            Vec::new(),
        )
    };
    let full = render(&nested(1.0, 1.0), GREEN, FRAME, PLAIN);
    let faded = render(&nested(0.5, 0.5), GREEN, FRAME, PLAIN);
    let k = channels(GREEN);
    assert_area(&faded, ALL, 2.0, "two boxes at 0.5 holding text", |x, y| {
        let v = full.at(x, y);
        Some(each(|c| 0.25 * v[c] + 0.75 * k[c]))
    });
    assert_eq!(faded.canvases.len(), 2, "{:?}", faded.canvases);
    assert_eq!(faded.composites, 1, "the inner composites in the outer's");
}

/// A box that clips both axes, painting red 240 with one image, 80, at
/// (40, 40), then `more`.
fn lone_box(opacity: f32, more: Vec<Item>) -> Vec<u8> {
    let mut items = vec![lone_image()];
    items.extend(more);
    box_holding(opacity, items)
}

/// A box that clips both axes, painting red 240, holding `items`, over 120.
fn box_holding(opacity: f32, items: Vec<Item>) -> Vec<u8> {
    root_of(
        vec![Item::Block(Block {
            name: Some("fading"),
            at: AT,
            size: (160.0, 160.0),
            color: Some(0xfff0_0000),
            opacity: Some(opacity),
            overflow: Overflow::Hidden,
            items,
            ..Block::default()
        })],
        None,
        Some(png(80, 80, |_, _| [80, 0, 0])),
    )
}

/// The image's red over 120: 130 paint by paint, 100 as one picture.
fn assert_image_red(drawn: &Drawn, want: f32, what: &str) {
    let image = drawn.at(120, 120);
    assert!(
        (image[0] - want).abs() <= 1.0,
        "{what}: the image reads {image:?}, expected red {want}"
    );
}

/// Design T7, a guard, on a box: a lone picture keeps its per-paint fade at
/// any effective fade, so red shows through its image by f(1 - f). A build
/// that groups it reads 100.
#[test]
fn a_lone_picture_box_keeps_its_paints_at_half_and_under_a_scope() {
    for (what, opacity, view) in t7_fades() {
        assert_lone(
            &render(&lone_box(opacity, Vec::new()), U, FRAME, view),
            what,
        );
    }
}

/// Design T7c: the same on a box's run. A clipping box whose run is a paintless
/// Shape and one image is lone, so it has no picture.
#[test]
fn a_box_holding_a_compiled_picture_is_lone_and_has_no_picture() {
    for (what, opacity, view) in t7_fades() {
        let drawn = render(
            &box_holding(opacity, vec![picture_view(), lone_image()]),
            U,
            FRAME,
            view,
        );
        no_picture(&drawn, what);
        assert_lone(&drawn, what);
    }
}

/// Design T7d, a guard: only a Shape with no paints draws nothing. A Shape with
/// a paint counts whatever the paint's strength, a second image counts beside
/// the paintless Shape, and a video isn't an image. So none of these is lone,
/// hosted or in a box: each is one picture, whose image reads 100, where paint
/// by paint it reads 130.
#[test]
fn what_else_draws_beside_a_picture_keeps_it_from_being_lone() {
    let no_strength = Item::Shape {
        at: (0.0, 0.0),
        size: (160.0, 160.0),
        color: 0x00ff_0000,
    };
    for (what, items) in [
        (
            "a Shape with a paint at strength 0 and an image",
            vec![no_strength, lone_image()],
        ),
        (
            "a paintless Shape and two images",
            vec![picture_view(), lone_image(), Item::Photo { at: (0.0, 0.0) }],
        ),
        (
            "a paintless Shape and a video",
            vec![picture_view(), Item::Video { at: (40.0, 40.0) }],
        ),
    ] {
        for (place, bytes) in [
            ("hosted", host_holding(0.5, items.clone())),
            ("in a box", box_holding(0.5, items)),
        ] {
            let what = format!("{what}, {place}");
            let drawn = render(&bytes, U, FRAME, PLAIN);
            assert_image_red(&drawn, 100.0, &what);
            one_picture(&drawn, &what);
        }
    }
}

/// Design T23: a lone picture that gains a second child, with no opacity
/// write, takes its picture. The child shows by its display, below the read.
/// A build that left the box's fade in its paints while it was lone, and never
/// refreshed it, reads 125.
#[test]
fn a_lone_picture_box_that_gains_a_child_takes_its_picture() {
    let second = Item::Block(Block {
        name: Some("second"),
        at: (0.0, 140.0),
        size: (40.0, 20.0),
        color: Some(T2),
        display_none: true,
        ..Block::default()
    });
    let mut live = Live::new(
        &lone_box(0.5, vec![second]),
        U,
        FRAME,
        false,
        RenderMode::RasterOrdering,
        None,
    );
    let lone = live.settled(PLAIN);
    assert_image_red(&lone, 130.0, "lone");
    no_picture(&lone, "lone");
    write_style(&live, "second", DISPLAY, 0);
    let grouped = live.settled(PLAIN);
    assert_image_red(&grouped, 100.0, "with a second child");
    one_picture(&grouped, "with a second child");
}

/// T10's colors: a gray row of 85 on a white Screen, over blue 40, a level of
/// 40 on each channel here, since the oracle reads one level.
const ROW_GRAY: u32 = 0xff55_5555;
const BLUE_40: u32 = 0xff28_2828;

/// T10's Screen: white, holding the gray row at `AT`, 160 points square.
fn t10_screen() -> Unit {
    Unit {
        background: Some(WHITE),
        items: vec![block(AT, (160.0, 160.0), ROW_GRAY)],
        ..Unit::css(300.0, 300.0)
    }
}

/// A page of `FRAME`'s size whose root clips, as the compiler writes one,
/// holding `screen` as its one Screen.
fn page_of(screen: Unit) -> Vec<u8> {
    Page::one((300.0, 300.0), screen).bytes()
}

/// `page` with its Screen at `p`, settled.
fn page_at(page: Page, p: f32) -> (Live, RuntimeArtboardInstanceHandle) {
    let mut live = Live::page(&page.bytes(), BLUE_40);
    let row = screen_row(&live.root, "Screen");
    set_row_opacity(&row, p);
    live.settled(PLAIN);
    (live, row)
}

/// T10's page with its Screen at `p`, settled.
fn t10_page(p: f32) -> (Live, RuntimeArtboardInstanceHandle) {
    page_at(Page::one((300.0, 300.0), t10_screen()), p)
}

/// T10's page with its Screen keyed and at `p`, settled.
fn t23_page(p: f32) -> (Live, RuntimeArtboardInstanceHandle) {
    page_at(
        Page {
            keyed: true,
            ..Page::one((300.0, 300.0), t10_screen())
        },
        p,
    )
}

/// Design T10: a Screen fades as one picture, so inside the row it reads
/// exactly p·85 + (1 - p)·40, from one canvas: 51.25, 62.5 and 73.75. Main
/// fades it paint by paint: 91.6, 116.3 and 114.1. A canvas whose paints keep
/// p, composited at p, reads 52.9, 78.1 and 95.6.
#[test]
fn a_screen_fades_as_one_picture() {
    for p in [0.25, 0.5, 0.75] {
        let what = format!("the Screen at {p}");
        let (mut live, row) = t10_page(p);
        let drawn = live.draw(PLAIN);
        assert_eq!(
            row_opacity(&row),
            p,
            "{what}: the row keeps its own opacity"
        );
        assert_reads(
            drawn.at(IN_CHILD.0, IN_CHILD.1),
            gray(p * 85.0 + (1.0 - p) * 40.0),
            1.0,
            &format!("{what}, the row"),
        );
        one_picture(&drawn, &what);
    }
}

/// A black Screen of `points` at 3x fades as one picture over a white
/// backdrop on an atomics frame, the iOS Simulator's, at 0.999 and at 0.5.
/// CSS group opacity puts one fade on every pixel, f·V + (1 - f)·K, so
/// inside it reads (1 - f)·255, and its top and bottom rows and its first
/// and last columns each read as the pixel just inside them: an edge pixel
/// has the same V and K. The picture's canvas has no guard pixels and starts
/// at the screen's corner, so its first row and column are the screen's.
fn assert_screen_edges_read_as_inside(points: (f32, f32)) {
    let size = (
        (points.0 * 3.0).round() as u32,
        (points.1 * 3.0).round() as u32,
    );
    let view = View {
        transform: Mat2D([3.0, 0.0, 0.0, 3.0, 0.0, 0.0]),
        scope: None,
        atomics: true,
        mode: RenderMode::RasterOrdering,
    };
    let bytes = Page::one(
        points,
        Unit {
            background: Some(BLACK),
            ..Unit::css(points.0, points.1)
        },
    )
    .bytes();
    let (w, h) = (size.0 as usize, size.1 as usize);
    let edges: [(&str, Area, fn(usize, usize) -> (usize, usize)); 4] = [
        ("top row", (0, 0, w, 1), |x, y| (x, y + 1)),
        ("bottom row", (0, h - 1, w, h), |x, y| (x, y - 1)),
        ("first column", (0, 0, 1, h), |x, y| (x + 1, y)),
        ("last column", (w - 1, 0, w, h), |x, y| (x - 1, y)),
    ];
    for p in [0.999, 0.5] {
        let what = format!("the {} by {} Screen at {p}", points.0, points.1);
        let mut live = Live::new(&bytes, WHITE, size, true, RenderMode::RasterOrdering, None);
        bind_page(&live.file, &live.root);
        settle(&live.root);
        set_row_opacity(&screen_row(&live.root, "Screen"), p);
        let drawn = live.settled(view);
        one_picture(&drawn, &what);
        assert_reads(
            drawn.at(w / 2, h / 2),
            gray((1.0 - p) * 255.0),
            1.0,
            &format!("{what}, inside"),
        );
        for (edge, area, inside) in edges {
            assert_area(
                &drawn,
                area,
                1.0,
                &format!("{what}, its {edge} against the pixel just inside"),
                |x, y| {
                    let (x, y) = inside(x, y);
                    Some(drawn.at(x, y))
                },
            );
        }
    }
}

/// A phone's Screen, 402 by 874 points, whose canvas is 1216 by 2624.
/// Upstream's atomic image shader insets each axis's edge by the other axis's
/// radius, which covers the tall canvas's first row 63%: at 0.999 it reads 94
/// where the row under it reads 0.
#[test]
fn a_tall_screen_that_fades_as_one_picture_reads_one_fade_at_its_edges() {
    assert_screen_edges_read_as_inside((402.0, 874.0));
}

/// The same Screen turned wide, 874 by 402 points, whose canvas is 2624 by
/// 1216. Upstream's shader leaves its first column reading 94 against 0 at
/// 0.999.
#[test]
fn a_wide_screen_that_fades_as_one_picture_reads_one_fade_at_its_edges() {
    assert_screen_edges_read_as_inside((874.0, 402.0));
}

/// Design T13: a box that clips both axes at o, with no own motion, in a
/// Screen at f is a picture in the Screen's picture. Over the Screen's backing
/// B 60 and U 120, at o = f = 0.5, its child reads f·(o·T2 + (1 - o)·B) +
/// (1 - f)·U, 125, from two canvases and one composite on the screen. One
/// group with no nested picture reads 147.5, each paint at o·f 145.6, f twice
/// in the composite 107.5, and o lost 160.
#[test]
fn a_fading_box_in_a_fading_screen_is_a_picture_in_its_picture() {
    let mut live = Live::page(
        &page_of(Unit {
            background: Some(B),
            items: vec![fading_box(0.5, Overflow::Hidden, T1, T2)],
            ..Unit::css(300.0, 300.0)
        }),
        U,
    );
    set_row_opacity(&screen_row(&live.root, "Screen"), 0.5);
    let drawn = live.settled(PLAIN);
    assert_reads(
        drawn.at(IN_CHILD.0, IN_CHILD.1),
        gray(125.0),
        1.0,
        "the box's child",
    );
    assert_eq!(drawn.canvases.len(), 2, "{:?}", drawn.canvases);
    assert_eq!(drawn.composites, 1, "on the screen");
}

/// How a test writes a Screen row's property: by a keyframe, which the
/// Screen's own animation applies to the row as a playing animation does, or
/// by a binding, which writes through the handle as a native binding does.
#[derive(Clone, Copy, Debug)]
enum Route {
    Keyframe,
    Binding,
}

/// Applies the keyed Screen's animation `name` to `row`, at its one key.
fn play(row: &RuntimeArtboardInstanceHandle, name: &str) {
    row.animation_named(name)
        .unwrap_or_else(|| panic!("the Screen's animation {name}"))
        .apply(1.0);
}

/// Writes the row's `clip` by `route`.
fn write_clip(row: &RuntimeArtboardInstanceHandle, on: bool, route: Route) {
    let [clip_on, clip_off, _, _] = KEYED_SCREEN;
    match route {
        Route::Keyframe => play(row, if on { clip_on } else { clip_off }),
        Route::Binding => assert!(CoreRegistry::set_bool_handle(
            &row.core_handle(),
            i32::from(LayoutComponentBase::CLIP_PROPERTY_KEY),
            on
        )),
    }
}

/// Writes the overflow of the row's record on both axes by `route`: hidden,
/// or visible.
fn write_overflow(row: &RuntimeArtboardInstanceHandle, hidden: bool, route: Route) {
    let [_, _, overflow_hidden, overflow_visible] = KEYED_SCREEN;
    match route {
        Route::Keyframe => play(
            row,
            if hidden {
                overflow_hidden
            } else {
                overflow_visible
            },
        ),
        Route::Binding => {
            let record = artboard_record(row);
            for key in [OVERFLOW_X, OVERFLOW_Y] {
                assert!(CoreRegistry::set_uint_handle(
                    &record,
                    i32::from(key),
                    if hidden { 2 } else { 0 }
                ));
            }
        }
    }
}

/// T23's row paint by paint, as today: 0.5·85 + 0.5·(0.5·255 + 0.5·40).
fn assert_row_paint_by_paint(drawn: &Drawn, what: &str) {
    assert_reads(drawn.at(IN_CHILD.0, IN_CHILD.1), gray(116.25), 1.0, what);
    no_picture(drawn, what);
}

/// T23's row as one picture: 0.5·85 + 0.5·40.
fn assert_row_picture(drawn: &Drawn, what: &str) {
    assert_reads(drawn.at(IN_CHILD.0, IN_CHILD.1), gray(62.5), 1.0, what);
    one_picture(drawn, what);
}

/// Design T23: a Screen row has the page's frame for its box while it has no
/// clip of its own, so its `clip` decides whether it fades as one picture,
/// with no opacity write. T10's row at 0.5: `clip` written on, it fades as
/// today, 116.25, and off again as one picture, 62.5. A build that marks the
/// row only from the typed setter reads 85 and then 78.1 through the binding.
fn assert_row_clip_decides_its_picture(route: Route) {
    let (mut live, row) = t23_page(0.5);
    write_clip(&row, true, route);
    assert_row_paint_by_paint(&live.settled(PLAIN), &format!("clip on by {route:?}"));
    write_clip(&row, false, route);
    assert_row_picture(&live.settled(PLAIN), &format!("clip off by {route:?}"));
}

/// Design T23, the row's `clip` written by a keyframe.
#[test]
fn a_screen_rows_clip_by_a_keyframe_decides_its_picture() {
    assert_row_clip_decides_its_picture(Route::Keyframe);
}

/// Design T23, the row's `clip` written by a binding.
#[test]
fn a_screen_rows_clip_by_a_binding_decides_its_picture() {
    assert_row_clip_decides_its_picture(Route::Binding);
}

/// Design T23: the same with the row's record clipping both axes, and then
/// neither.
fn assert_row_overflow_decides_its_picture(route: Route) {
    let (mut live, row) = t23_page(0.5);
    write_overflow(&row, true, route);
    assert_row_paint_by_paint(
        &live.settled(PLAIN),
        &format!("overflow hidden by {route:?}"),
    );
    write_overflow(&row, false, route);
    assert_row_picture(
        &live.settled(PLAIN),
        &format!("overflow visible by {route:?}"),
    );
}

/// Design T23, the row's overflow written by a keyframe.
#[test]
fn a_screen_rows_overflow_by_a_keyframe_decides_its_picture() {
    assert_row_overflow_decides_its_picture(Route::Keyframe);
}

/// Design T23, the row's overflow written by a binding.
#[test]
fn a_screen_rows_overflow_by_a_binding_decides_its_picture() {
    assert_row_overflow_decides_its_picture(Route::Binding);
}

/// Design T23: a row at 0.5 that has updated with no host, and is then
/// attached to the page's list, takes its picture once attached. A build that
/// marks nothing at attach keeps the split it worked out with no host: paints
/// at 0.5 in a canvas composited at 0.5 again, 78.1.
#[test]
fn a_screen_row_attached_after_it_updates_takes_its_picture() {
    let page = Page {
        bound: false,
        ..Page::one((300.0, 300.0), t10_screen())
    };
    let mut live = Live::page(&page.bytes(), BLUE_40);
    let list = live
        .root
        .with_artboard(|root| root.find_handle::<ArtboardComponentList>("screens"))
        .expect("the page's list");
    let arena = list.retain_arena().expect("the list's arena");
    let item = arena.insert(ViewModelInstanceListItem::default());
    ArtboardComponentList::update_list_occurrence(&list, &[item]);
    let source = live
        .file
        .with_file(|file| file.artboard_at_source(1))
        .expect("the Screen");
    let row = Artboard::nested_instance_from_handle(&source).expect("a row");
    set_row_opacity(&row, 0.5);
    settle(&row);
    ArtboardComponentList::add_artboard_at_occurrence(&list, row.clone(), 0, true);
    let drawn = live.settled(PLAIN);
    assert_eq!(row_opacity(&row), 0.5, "the row keeps its own opacity");
    assert_row_picture(&drawn, "attached after it updated");
}

/// A box's mark, its `fadeOutside`, which its Screen's `MARKS` keys.
fn marked(item: Item, mark: f32) -> Item {
    let Item::Block(block) = item else {
        panic!("a mark is a box's");
    };
    Item::Block(Block {
        mark: Some(mark),
        ..block
    })
}

/// A page whose one Screen paints `backing` under `items`, over `clear`,
/// with the Screen at `f` and its marks applied, as a step's timeline
/// writes them.
fn marked_screen(items: Vec<Item>, backing: u32, clear: u32, f: f32) -> Live {
    let live = Live::page(
        &page_of(Unit {
            background: Some(backing),
            items,
            ..Unit::css(300.0, 300.0)
        }),
        clear,
    );
    let row = screen_row(&live.root, "Screen");
    set_row_opacity(&row, f);
    play(&row, MARKS);
    live
}

/// A box at own fade 1, marked 1 on a Screen with no flight, so below its
/// first flight, stays in the Screen's picture, as an unmarked box does
/// (UNIV-7025). With the Screen at 0.5 over B 60 and U 120, the tile's text,
/// 255 on 50, reads 0.5·255 + 0.5·120, 187.5, and 255 over white, and the
/// draw makes the canvases and composites a box marked 0 does. A build
/// that draws the box outside the picture under a scope at the Screen's
/// fade reads 172.5 and makes a second canvas.
#[test]
fn a_marked_box_at_own_one_stays_in_its_screens_picture() {
    let tile_at = |mark: f32, backing: u32, clear: u32| {
        marked_screen(
            vec![marked(fading_box(1.0, Overflow::Hidden, TILE, WHITE), mark)],
            backing,
            clear,
            0.5,
        )
        .settled(PLAIN)
    };
    for (backing, clear, want) in [(B, U, 187.5), (WHITE, WHITE, 255.0)] {
        let what = format!("marked 1 at own 1, Screen at 0.5, backing {backing:#010x}");
        let drawn = tile_at(1.0, backing, clear);
        let plain = tile_at(0.0, backing, clear);
        assert_reads(
            drawn.at(IN_CHILD.0, IN_CHILD.1),
            gray(want),
            1.0,
            &format!("{what}, the text"),
        );
        assert_eq!(
            (drawn.canvases.len(), drawn.composites),
            (plain.canvases.len(), plain.composites),
            "{what}: the canvases and composites of a box marked 0, {:?}",
            drawn.canvases
        );
    }
}

/// Design T12's element on a Screen at `f` over B 60 and U 120: a box of T1
/// with T2 on top, at own 0.5, marked `mark`, clipping both axes or not.
/// Read in the overlap.
fn own_motion(mark: f32, overflow: Overflow, f: f32) -> [f32; 3] {
    marked_screen(
        vec![marked(fading_box(0.5, overflow, T1, T2), mark)],
        B,
        U,
        f,
    )
    .settled(PLAIN)
    .at(IN_CHILD.0, IN_CHILD.1)
}

/// Design T12, forward: a clipping box with own motion, marked 1, below the
/// first flight, stays in the Screen's picture as one group, so its own fade
/// multiplies the Screen's as CSS group opacity does: f·(o·T2 + (1 - o)·B) +
/// (1 - f)·U, 125 at o = f = 0.5 (UNIV-7025). Outside the picture under a
/// scope at f it reads 117.5, paint by paint 145.6, the scope lost 145, and
/// the fade twice 103.75.
#[test]
fn own_motion_forward_draws_in_the_screens_picture() {
    assert_reads(
        own_motion(1.0, Overflow::Hidden, 0.5),
        gray(125.0),
        1.0,
        "marked 1 at own 0.5, Screen at 0.5",
    );
}

/// Design T12, Back: marked 2, the box draws outside the Screen's picture
/// at its own strength, over the leaving Screen's picture: o·T2 + (1 -
/// o)·(f·B + (1 - f)·U), 145 at f = 0.5, and 160 at f = 0. In the picture,
/// as mark 1 reads, it is 125 and, at f = 0, 120, gone with the Screen.
/// Paint by paint it reads 182.5.
#[test]
fn own_motion_back_draws_at_its_own_strength() {
    for (f, want) in [(0.5, 145.0), (0.0, 160.0)] {
        assert_reads(
            own_motion(2.0, Overflow::Hidden, f),
            gray(want),
            1.0,
            &format!("marked 2 at own 0.5, Screen at {f}"),
        );
    }
}

/// Design T12 with no clip: a box that doesn't clip, marked 1, stays in the
/// Screen's picture as one group too (UNIV-7958), as the clipping box does:
/// f·(o·T2 + (1 - o)·B) + (1 - f)·U, 125 at o = f = 0.5. Before UNIV-7958 it
/// faded paint by paint inside the picture, each paint at o: T1 at 0.5 over
/// 60 is 150, T2 at 0.5 over that 175, and the picture at f over 120 read
/// 147.5.
#[test]
fn own_motion_with_no_clip_draws_in_the_screens_picture() {
    assert_reads(
        own_motion(1.0, Overflow::Visible, 0.5),
        gray(125.0),
        1.0,
        "marked 1 at own 0.5 with no clip, Screen at 0.5",
    );
}

/// Design T16 at an effective fade of 0: a marked box under a Screen at 0,
/// a clipping box of T1 and T2 at own 0.5 marked 1, draws nothing and makes
/// no canvas. A build that asks for the box's canvas before reading the
/// scope's 0 makes one.
#[test]
fn a_marked_box_under_a_screen_at_zero_makes_no_canvas() {
    let drawn = marked_screen(
        vec![marked(fading_box(0.5, Overflow::Hidden, T1, T2), 1.0)],
        B,
        U,
        0.0,
    )
    .settled(PLAIN);
    no_picture(&drawn, "marked 1 under a Screen at 0");
    assert_reads(
        drawn.at(IN_CHILD.0, IN_CHILD.1),
        gray(120.0),
        1.0,
        "marked 1 under a Screen at 0",
    );
}

/// Design T14: a child of T2 at own 1, marked 1, in a parent of 240 that
/// clips both axes and doesn't fade, on a Screen at 0.5 over B 60 and U 120.
/// The parent sits at `AT`, 160 square, and the child at (80, 80) in it, 120
/// square, so it passes the parent's edge. Past that edge the Screen's
/// picture reads alone, 90. On the parent alone, 180. The child stays in the
/// Screen's picture, inside the clip: 0.5·200 + 0.5·120, 160 (UNIV-7025).
/// Outside the picture under a scope it reads 190, and with the clip lost
/// 160 past the edge.
#[test]
fn a_marked_child_stays_in_the_picture_inside_its_parents_clip() {
    let drawn = marked_screen(
        vec![Item::Block(Block {
            name: Some("parent"),
            at: AT,
            size: (160.0, 160.0),
            color: Some(T1),
            overflow: Overflow::Hidden,
            items: vec![marked(block((80.0, 80.0), (120.0, 120.0), T2), 1.0)],
            ..Block::default()
        })],
        B,
        U,
        0.5,
    )
    .settled(PLAIN);
    assert_reads(
        drawn.at(220, 220),
        gray(90.0),
        1.0,
        "past the parent's edge",
    );
    assert_reads(drawn.at(60, 60), gray(180.0), 1.0, "on the parent alone");
    assert_reads(
        drawn.at(150, 150),
        gray(160.0),
        1.0,
        "on the child, inside the clip",
    );
}

/// An element marked 1 keeps its place in paint order while its Screen
/// fades (UNIV-7025): "under", T1, marked 1, is written before "over", T2,
/// unmarked, which covers its lower right. On a Screen at 0.5 over B 60 and
/// U 120 the overlap reads "over" alone, 0.5·200 + 0.5·120, 160, as the same
/// page with "under" marked 0 reads, and "under" alone 0.5·240 + 0.5·120, 180.
/// A build that draws what is marked after the Screen's picture reads the
/// overlap as "under" over the picture, 0.5·240 + 0.5·160, 200.
#[test]
fn a_marked_element_keeps_its_paint_order_under_a_later_one() {
    let page = |mark: f32| {
        marked_screen(
            vec![
                marked(block(AT, (160.0, 160.0), T1), mark),
                block((AT.0 + 80.0, AT.1 + 80.0), (120.0, 120.0), T2),
            ],
            B,
            U,
            0.5,
        )
        .settled(PLAIN)
    };
    let (drawn, plain) = (page(1.0), page(0.0));
    for (at, want, what) in [
        ((150, 150), 160.0, "the overlap, the later element on top"),
        ((60, 60), 180.0, "the marked element alone"),
        ((220, 220), 160.0, "the later element alone"),
    ] {
        assert_reads(drawn.at(at.0, at.1), gray(want), 1.0, what);
        assert_reads(
            drawn.at(at.0, at.1),
            plain.at(at.0, at.1),
            1.0,
            &format!("{what}, against a mark of 0"),
        );
    }
}

/// Design T14b's page: a box at `AT`, 160 square, at own `box_fade`, that
/// clips both axes and paints nothing, holding a child at (40, 40), 160
/// square, at own 1, marked 2, that clips both axes and paints T1, with T2
/// at (20, 20) in it, 140 square. The child's T2 passes the box's edge. On
/// a Screen at 0 over U 120.
fn mark_under_a_fading_box(box_fade: f32) -> Drawn {
    let child = Item::Block(Block {
        name: Some("marked"),
        at: (40.0, 40.0),
        size: (160.0, 160.0),
        color: Some(T1),
        overflow: Overflow::Hidden,
        items: vec![block((20.0, 20.0), (140.0, 140.0), T2)],
        mark: Some(2.0),
        ..Block::default()
    });
    marked_screen(
        vec![Item::Block(Block {
            name: Some("fading"),
            at: AT,
            size: (160.0, 160.0),
            opacity: Some(box_fade),
            overflow: Overflow::Hidden,
            items: vec![child],
            ..Block::default()
        })],
        B,
        U,
        0.0,
    )
    .settled(PLAIN)
}

/// Design T14b: a marked child under a fading box isn't in that box's
/// picture. It draws at its own strength, rule 9, under the box's fade put
/// back once as a scope, so at own 1 its T2 reads 0.5·200 + 0.5·120, 160,
/// and past the box's edge 120. With the box at 0 it reads 120, and nothing
/// is drawn. Swallowed by the box's picture it reads 120, gone with the
/// Screen. The scope lost reads 200, the box's fade twice 140, the own fade
/// read alone paint by paint 190, and the clip lost 160 past the edge.
#[test]
fn a_mark_under_a_fading_box_draws_under_the_boxs_fade() {
    let drawn = mark_under_a_fading_box(0.5);
    assert_reads(
        drawn.at(150, 150),
        gray(160.0),
        1.0,
        "the box at 0.5, on the marked child's T2",
    );
    assert_reads(
        drawn.at(220, 220),
        gray(120.0),
        1.0,
        "the box at 0.5, past its edge",
    );
    let drawn = mark_under_a_fading_box(0.0);
    assert_reads(
        drawn.at(150, 150),
        gray(120.0),
        1.0,
        "the box at 0, on the marked child's T2",
    );
    no_picture(&drawn, "the box at 0");
}

/// Points on Match's page, where every row sits at the page's origin: in the
/// panel's child over the red's landed flight, in it off the flight, past
/// the panel's top edge over the flight, on the panel alone over the
/// flight, and on the flight alone.
const OVER_FLIGHT: (usize, usize) = (200, 175);
const OFF_FLIGHT: (usize, usize) = (200, 225);
const PAST_PANEL: (usize, usize) = (200, 130);
const PANEL_ALONE: (usize, usize) = (50, 175);
const FLIGHT_ALONE: (usize, usize) = (200, 100);

/// `case`, a page of Match's red and panel, with Screen B at `f` and the red
/// landed on B, still in flight, over U 120. B's entrance has applied its
/// marks.
fn match_at(case: PaintCase, f: f32) -> Drawn {
    assert_eq!(
        (MARK_FLIGHT, MARK_PANEL, MARK_CHILD, MARK_BACKING),
        (0xff28_2828, T1, T2, B),
        "the design's 40, T1, T2 and B"
    );
    let mut journey = Journey::on(&paint_page(case), (400, 300), "B", "go");
    journey.set_screen("B", f);
    journey.machine.advance_and_apply(0.5);
    journey.follow(1.0, &format!("{case:?} at {f}, the red landing"));
    journey.live.draw(PLAIN)
}

fn match_marks(
    red_above: bool,
    (panel, panel_mark): (f32, f32),
    (child, child_mark): (f32, f32),
) -> PaintCase {
    PaintCase::MatchMarks {
        red_above,
        panel,
        panel_mark,
        child,
        child_mark,
    }
}

/// Design T15 above a flight, on paint order's Match with the red's flight
/// gray 40 and the panel's paints T1 and T2, at o = f = 0.5. The panel,
/// marked 1 at own 0.5, comes after the red's flight, so it draws at its own
/// strength: 0.5·200 + 0.5·40, 120, and the red stays under it. Its flight
/// alone reads 40. A plain clipping box there, the panel at own 1 and
/// unmarked, takes its picture under the scope at f: 120 too. The panel at
/// o·f reads 80, paint by paint 170, and in the picture under the flight
/// 40. The plain box paint by paint reads 170, at own strength 200, and in
/// the picture 40.
#[test]
fn a_marked_panel_above_a_flight_draws_at_its_own_strength() {
    let drawn = match_at(match_marks(false, (0.5, 1.0), (1.0, 0.0)), 0.5);
    assert_reads(
        drawn.at(OVER_FLIGHT.0, OVER_FLIGHT.1),
        gray(120.0),
        1.0,
        "the panel marked 1, over the red's flight",
    );
    assert_reads(
        drawn.at(FLIGHT_ALONE.0, FLIGHT_ALONE.1),
        gray(40.0),
        1.0,
        "the red's flight alone",
    );
    let drawn = match_at(match_marks(false, (1.0, 0.0), (1.0, 0.0)), 0.5);
    assert_reads(
        drawn.at(OVER_FLIGHT.0, OVER_FLIGHT.1),
        gray(120.0),
        1.0,
        "a plain clipping box at own 1, over the red's flight",
    );
}

/// Design T15 below a flight: the same panel, marked 1, with the red's
/// resting box after it, so the red's flight draws above it. Off the
/// flight the panel reads in the Screen's picture, 0.5·(0.5·200 + 0.5·60) +
/// 0.5·120, 125, and under the flight the red, 40. Outside the picture
/// under a scope it reads 117.5 off the flight, and at its own strength 145.
#[test]
fn a_marked_panel_below_a_flight_draws_in_its_screens_picture() {
    let drawn = match_at(match_marks(true, (0.5, 1.0), (1.0, 0.0)), 0.5);
    assert_reads(
        drawn.at(OFF_FLIGHT.0, OFF_FLIGHT.1),
        gray(125.0),
        1.0,
        "the panel marked 1, off the red's flight",
    );
    assert_reads(
        drawn.at(OVER_FLIGHT.0, OVER_FLIGHT.1),
        gray(40.0),
        1.0,
        "the red's flight over the panel",
    );
}

/// Design T15, nested at f = 0.5: the panel, a plain clipping box of T1 at
/// own 1 above the red's flight, holds a child of T2 at own 0.5, marked 1.
/// The child isn't in the panel's picture: it draws at its own strength
/// over it, 0.5·200 + 0.5·140, 170. The panel alone reads its picture at f
/// over the flight, 140, and past its edge the child is clipped, so the
/// flight reads, 40. Swallowed by the panel's picture the child reads 130,
/// with a scope left open over it 155, with the panel lost 120, and with
/// the clip lost 120 past the edge.
#[test]
fn a_marked_child_above_a_flight_leaves_its_plain_boxs_picture() {
    let drawn = match_at(match_marks(false, (1.0, 0.0), (0.5, 1.0)), 0.5);
    assert_reads(
        drawn.at(OVER_FLIGHT.0, OVER_FLIGHT.1),
        gray(170.0),
        1.0,
        "the child marked 1, over the red's flight",
    );
    assert_reads(
        drawn.at(PANEL_ALONE.0, PANEL_ALONE.1),
        gray(140.0),
        1.0,
        "the panel alone, over the red's flight",
    );
    assert_reads(
        drawn.at(PAST_PANEL.0, PAST_PANEL.1),
        gray(40.0),
        1.0,
        "past the panel's edge",
    );
}

/// Design T15, nested at f = 0: the child marked 2 draws at its own
/// strength with the Screen gone, 0.5·200 + 0.5·40, 120, and past the
/// panel's edge the flight reads, 40. Swallowed by the panel's picture it
/// reads 40, gone with the Screen, and with the clip lost 120 past the edge.
#[test]
fn a_marked_child_above_a_flight_draws_with_its_screen_at_zero() {
    let drawn = match_at(match_marks(false, (1.0, 0.0), (0.5, 2.0)), 0.0);
    assert_reads(
        drawn.at(OVER_FLIGHT.0, OVER_FLIGHT.1),
        gray(120.0),
        1.0,
        "the child marked 2, over the red's flight",
    );
    assert_reads(
        drawn.at(PAST_PANEL.0, PAST_PANEL.1),
        gray(40.0),
        1.0,
        "past the panel's edge",
    );
}

/// Ruling U12: with Screen B at 0 and the red in flight, what draws after
/// the flight draws under a scope at 0, so it paints nothing and makes no
/// canvas, while the flight reads its own color. `mask` names the element
/// after the panel that would make one: a layer mask, or a hosted artboard
/// with an enabled bitmap cache. Main draws it under the scope at 0 and
/// makes its canvas.
fn assert_no_canvas_after_a_flight_at_zero(mask: bool) {
    let what = if mask {
        "a layer mask after the flight"
    } else {
        "a cached host after the flight"
    };
    let drawn = match_at(PaintCase::CanvasAfterFlight { mask }, 0.0);
    no_picture(&drawn, what);
    assert_reads(
        drawn.at(FLIGHT_ALONE.0, FLIGHT_ALONE.1),
        channels(MARK_FLIGHT),
        1.0,
        &format!("{what}, the red's flight"),
    );
}

/// Ruling U12 (a), a hosted artboard with an enabled bitmap cache.
#[test]
fn a_cached_host_after_a_flight_makes_no_canvas_at_zero() {
    assert_no_canvas_after_a_flight_at_zero(false);
}

/// Ruling U12 (b), a layer mask.
#[test]
fn a_layer_mask_after_a_flight_makes_no_canvas_at_zero() {
    assert_no_canvas_after_a_flight_at_zero(true);
}

/// UNIV-7958, round 2 finding 1: a Screen at 0.5 with a LayerMask group in
/// `ScreenLayer::Scope` (after a flight) must apply the Screen's 0.5 fade to
/// the masked pixels, not composite them at 1.0.
#[test]
fn a_layer_mask_in_a_fading_screens_scope_reads_half() {
    // Scope layer: Screen B at 0.5 with `red` in flight (gray 40) and
    // `masked` (gray 200) after the flight. 0.5 * 200 + 0.5 * 40 = 120.
    let scope_drawn = match_at(PaintCase::MaskAfterFlight, 0.5);
    assert_reads(
        scope_drawn.at(50, 50),
        gray(120.0),
        1.0,
        "layer mask in ScreenLayer::Scope reads 0.5 over flight",
    );
}

/// UNIV-7958, round 2 finding 1: a Screen at 0.5 with a LayerMask group in
/// `ScreenPassKind::Fallback` (under a draw visitor) must apply the Screen's
/// 0.5 fade to the masked pixels, not composite them at 1.0.
#[test]
fn a_layer_mask_in_a_fading_screens_fallback_reads_half() {
    // Over BLUE_40 (gray 40): 0.5 * [255, 0, 0] + 0.5 * [40, 40, 40] = [147.5, 20, 20].
    let screen = Unit {
        items: vec![Item::Masked {
            at: (40.0, 40.0),
            size: (120.0, 120.0),
            items: vec![Item::Shape {
                at: (40.0, 40.0),
                size: (120.0, 120.0),
                color: RED,
            }],
        }],
        ..Unit::css(300.0, 300.0)
    };
    let (mut live, _) = page_at(Page::one((300.0, 300.0), screen), 0.5);
    let fallback_drawn = live.draw_visited(PLAIN);
    assert_reads(
        fallback_drawn.at(100, 100),
        [147.5, 20.0, 20.0],
        1.0,
        "layer mask in ScreenPassKind::Fallback reads 0.5 over backdrop",
    );
}

/// Helper for round 4: a 200x200 Screen where a clipping 100x100 `Outer` box
/// holds a non-clipping 0.5 fading box `B` marked `FADE_OUTSIDE = 3` (`Above`)
/// whose overlapping children extend to 180x180 (red under yellow at 110..180).
fn above_outside_clip_screen() -> Unit {
    let b = Block {
        name: Some("B"),
        at: (0.0, 0.0),
        size: (180.0, 180.0),
        opacity: Some(0.5),
        overflow: Overflow::Visible,
        mark: Some(3.0),
        items: vec![
            Item::Block(Block {
                at: (0.0, 0.0),
                size: (180.0, 180.0),
                color: Some(0xff_ff_00_00),
                ..Default::default()
            }),
            Item::Block(Block {
                at: (110.0, 110.0),
                size: (70.0, 70.0),
                color: Some(0xff_ff_ff_00),
                ..Default::default()
            }),
        ],
        ..Default::default()
    };
    let outer = Block {
        name: Some("Outer"),
        at: (0.0, 0.0),
        size: (100.0, 100.0),
        overflow: Overflow::Hidden,
        items: vec![Item::Block(b)],
        ..Default::default()
    };
    Unit {
        items: vec![Item::Block(outer)],
        ..Unit::css(200.0, 200.0)
    }
}

/// UNIV-7958, round 4 control: with no LayerMask on the Page, the `Above` pass
/// skips `Outer`'s 100x100 clip, so `B` fades as one picture at 0.5 across all
/// 180x180 pixels. Must already pass before the round 4 fix.
#[test]
fn an_above_box_with_no_layer_mask_is_not_cropped_by_a_skipped_ancestor() {
    let page = Page::one((200.0, 200.0), above_outside_clip_screen());
    let mut live = Live::page(&page.bytes(), 0xff_00_00_00);
    let row = screen_row(&live.root, "Screen");
    set_row_opacity(&row, 0.5);
    play(&row, MARKS);
    live.settled(PLAIN);
    let drawn = live.draw(PLAIN);
    assert_reads(
        drawn.at(50, 50),
        [127.5, 0.0, 0.0],
        1.0,
        "Above box inside Outer reads red at 0.5",
    );
    assert_reads(
        drawn.at(140, 140),
        [127.5, 127.5, 0.0],
        1.0,
        "Above box outside Outer fades as one picture at 0.5 with no LayerMask",
    );
}

/// UNIV-7958, round 4 finding: wrapping the Page's `screens` in a LayerMask
/// puts `ClipStop::Raster` in force, which must not suppress skipping `Outer`'s
/// clip during `ScreenPassKind::Above`.
#[test]
fn an_above_box_inside_a_pages_layer_mask_is_not_cropped_by_a_skipped_ancestor() {
    let page = Page {
        mask: Some(((0.0, 0.0), (200.0, 200.0))),
        ..Page::one((200.0, 200.0), above_outside_clip_screen())
    };
    let mut live = Live::page(&page.bytes(), 0xff_00_00_00);
    let row = screen_row(&live.root, "Screen");
    set_row_opacity(&row, 0.5);
    play(&row, MARKS);
    live.settled(PLAIN);
    let drawn = live.draw(PLAIN);
    assert_reads(
        drawn.at(50, 50),
        [127.5, 0.0, 0.0],
        1.0,
        "Above box inside Outer reads red at 0.5 inside Page LayerMask",
    );
    assert_reads(
        drawn.at(140, 140),
        [127.5, 127.5, 0.0],
        1.0,
        "Above box outside Outer must not be cropped by skipped ancestor inside Page LayerMask",
    );
}

/// UNIV-7958, round 4 table (`Above` x `none` under outer scope): when the
/// Screen's own opacity is 1.0 and no step is running, an outer renderer scope
/// of 0.5 still causes `draw_screen` to lift `B` into `ScreenPassKind::Above`
/// (skipping `Outer`). Reading the active `Above` pass instead of inferring
/// from `held_screen_fade` keeps `B` uncropped.
#[test]
fn an_above_box_under_an_outer_scope_is_not_cropped_by_a_skipped_ancestor() {
    let page = Page::one((200.0, 200.0), above_outside_clip_screen());
    let mut live = Live::page(&page.bytes(), 0xff_00_00_00);
    let row = screen_row(&live.root, "Screen");
    play(&row, MARKS);
    live.settled(PLAIN);
    let scoped = View {
        scope: Some(0.5),
        ..PLAIN
    };
    let drawn = live.draw(scoped);
    assert_reads(
        drawn.at(50, 50),
        [63.75, 0.0, 0.0],
        1.0,
        "Above box inside Outer reads red at 0.25 under outer 0.5 scope",
    );
    assert_reads(
        drawn.at(140, 140),
        [63.75, 63.75, 0.0],
        1.0,
        "Above box outside Outer must not be cropped by skipped ancestor under outer 0.5 scope",
    );
}

/// Test 11: the runtime's test 10 crossfade drawn to pixels right after the
/// step begins, with no advance. Take-off starts each flight at its
/// timeline's first frame (upstream `keyed_property.cpp:174-177`), so the
/// arriving copy is at 0, as Hero's pair starts (`MatchPreprocessor.swift:
/// 58-71`): only the leaving copy's red shows, never the arriving copy's
/// blue, though an earlier run left the arriving copy's flight at 1.
#[test]
fn a_crossfade_drawn_right_after_begin_shows_only_the_leaving_copy() {
    let size = (800, 600);
    let mut live = Live::new(
        &flight_animation_fixture(FlightWindow::Whole),
        WHITE,
        size,
        false,
        RenderMode::RasterOrdering,
        Some("Page"),
    );
    let model = live
        .file
        .with_file(|file| {
            file.create_default_view_model_instance_for_artboard(live.root.core_handle())
        })
        .expect("the page's model");
    let machine = live.root.default_state_machine_handle().expect("a machine");
    machine.with_instance_mut(|machine| machine.bind_view_model_instance(model));
    machine.advance_and_apply(0.0);
    let mut moves = LiveMoves::default();
    moves.prepare(&live.root).unwrap();
    // What an earlier run of t1 left: both flights landed, the leaving
    // copy's faded out and the arriving copy's in.
    let records = screen_row(&live.root, "B").with_artboard(|b| b.find_all_handles::<LiveFlight>());
    for (key, fade) in [(11, 0.0), (12, 1.0)] {
        let record = records
            .iter()
            .find(|h| {
                h.with_downcast::<LiveFlight, _>(|r| r.values.key == key)
                    .unwrap_or(false)
            })
            .expect("t1's flight record");
        for (property, value) in [(RECORD_PROGRESS, 1.0), (RECORD_FADE, fade)] {
            assert!(CoreRegistry::set_double_handle(record, property, value));
        }
    }
    moves.step_begin(&live.root, "B", Some("t1")).unwrap();
    let drawn = live.draw(PLAIN);
    let (mut red, mut blue) = (0, 0);
    for y in 0..size.1 as usize {
        for x in 0..size.0 as usize {
            let [r, g, b] = drawn.at(x, y);
            if r > b + 100.0 && r > g + 100.0 {
                red += 1;
            }
            if b > r + 8.0 && b > g + 8.0 {
                blue += 1;
            }
        }
    }
    assert!(
        red > 0 && blue == 0,
        "only the leaving copy's red shows: {red} red pixels, {blue} blue"
    );
}

/// `PaintCase::AboveBar`'s points: the bar alone, off the red's flight; the
/// bar under the red's flight at take-off; where B's badge covers the bar,
/// under the flight too; and below the bar, where only B's backing reads.
const BAR_ALONE: (usize, usize) = (40, 170);
const BAR_UNDER_FLIGHT: (usize, usize) = (120, 180);
const BADGE_OVER_BAR: (usize, usize) = (200, 160);
const BELOW_BAR: (usize, usize) = (40, 250);

/// `PaintCase::AboveBar` taking off by "go", the red at its take-off place
/// on A, with Screen A at `a` and B at `b`.
fn above_bar(badge: bool, a: f32, b: f32) -> Journey {
    let mut journey = Journey::on(
        &paint_page(PaintCase::AboveBar { badge }),
        (400, 300),
        "B",
        "go",
    );
    journey.set_screen("A", a);
    journey.set_screen("B", b);
    journey.follow(0.0, &format!("A at {a}, B at {b}, the red at take-off"));
    journey
}

/// Writes the mark and rank of the box `name` on the Screen `screen`, as a
/// step's timeline keys them.
fn write_above(journey: &Journey, screen: &str, name: &str, mark: f32, rank: f32) {
    let record = box_record(&screen_row(&journey.live.root, screen), name);
    assert!(CoreRegistry::set_double_handle(
        &record,
        i32::from(FADE_OUTSIDE),
        mark
    ));
    assert!(CoreRegistry::set_double_handle(
        &record,
        i32::from(ABOVE_RANK),
        rank
    ));
}

fn color(value: u32) -> [f32; 3] {
    channels(value)
}

/// UNIV-6210, the tab bar: A's bar, marked 3, draws above B, the Screen on
/// top, and above the red's flight, at full strength, while the step runs
/// with both Screens at 1. Unmarked it is under B's backing, and under the
/// red's flight where the flight crosses it; and so it is marked 2, in its
/// row. Below it B's backing reads either way.
#[test]
fn an_above_mark_draws_over_the_screen_on_top_at_full_strength() {
    let mut journey = above_bar(false, 1.0, 1.0);
    let unmarked = journey.live.draw(PLAIN);
    assert_reads(
        unmarked.at(BAR_ALONE.0, BAR_ALONE.1),
        color(MARK_BACKING),
        1.0,
        "unmarked, the bar under B's backing",
    );
    assert_reads(
        unmarked.at(BAR_UNDER_FLIGHT.0, BAR_UNDER_FLIGHT.1),
        color(MARK_FLIGHT),
        1.0,
        "unmarked, the bar under the red's flight",
    );
    write_above(&journey, "A", "bar", 3.0, 10.0);
    let lifted = journey.live.draw(PLAIN);
    for (at, what) in [
        (BAR_ALONE, "the bar off the flight"),
        (
            BAR_UNDER_FLIGHT,
            "the bar where the red's flight crosses it",
        ),
    ] {
        assert_reads(
            lifted.at(at.0, at.1),
            color(ABOVE_BAR),
            1.0,
            &format!("marked 3, {what}"),
        );
    }
    assert_reads(
        lifted.at(BELOW_BAR.0, BELOW_BAR.1),
        color(MARK_BACKING),
        1.0,
        "marked 3, below the bar",
    );
}

/// UNIV-6210 in a fade: the bar marked 3 keeps its full strength whichever
/// Screen fades. B fading in at 0.5 over A at 1; A keeping its fade at 0.5
/// under B at 1; A gone at 0 under B at 0.5. Each reads the bar's own
/// color, where the Screen's fade would mix it with B's backing or the
/// backdrop, or hide it.
#[test]
fn an_above_mark_keeps_full_strength_in_a_fade() {
    for (a, b) in [(1.0, 0.5), (0.5, 1.0), (0.0, 0.5)] {
        let mut journey = above_bar(false, a, b);
        write_above(&journey, "A", "bar", 3.0, 10.0);
        let drawn = journey.live.draw(PLAIN);
        for (at, what) in [
            (BAR_ALONE, "off the flight"),
            (BAR_UNDER_FLIGHT, "under the red's flight"),
        ] {
            assert_reads(
                drawn.at(at.0, at.1),
                color(ABOVE_BAR),
                1.0,
                &format!("A at {a}, B at {b}: the bar marked 3, {what}"),
            );
        }
    }
}

/// UNIV-6210, the order of two Above marks where B's badge covers A's bar:
/// the higher rank draws above, and equal ranks keep row order, so B's,
/// the later row, draws above. Both draw above the red's flight. Today both
/// read as mark 2 in their rows, under the flight.
#[test]
fn above_marks_draw_by_rank_then_row() {
    for (bar, badge, want, what) in [
        (10.0, 5.0, ABOVE_BAR, "the bar ranked above the badge"),
        (5.0, 10.0, ABOVE_BADGE, "the badge ranked above the bar"),
        (10.0, 10.0, ABOVE_BADGE, "equal ranks, B's row later"),
    ] {
        let mut journey = above_bar(true, 1.0, 1.0);
        write_above(&journey, "A", "bar", 3.0, bar);
        write_above(&journey, "B", "badge", 3.0, badge);
        let drawn = journey.live.draw(PLAIN);
        assert_reads(
            drawn.at(BADGE_OVER_BAR.0, BADGE_OVER_BAR.1),
            color(want),
            1.0,
            what,
        );
    }
}

/// UNIV-6210, back in place: a step's timeline keys the mark back to 0
/// where the bar's own motion ends, and from that frame the bar draws in
/// its row again. That frame matches the one drawn before the mark, every
/// pixel and the same canvases and composites. And once the step lands, a
/// mark left at 3 draws in place, at Screen A's 1: under B, where the red
/// has landed over it.
#[test]
fn an_above_mark_back_to_zero_draws_in_place_again() {
    let mut journey = above_bar(false, 1.0, 1.0);
    let before = journey.live.draw(PLAIN);
    write_above(&journey, "A", "bar", 3.0, 10.0);
    let lifted = journey.live.draw(PLAIN);
    assert_reads(
        lifted.at(BAR_ALONE.0, BAR_ALONE.1),
        color(ABOVE_BAR),
        1.0,
        "marked 3",
    );
    write_above(&journey, "A", "bar", 0.0, 0.0);
    let back = journey.live.draw(PLAIN);
    assert!(
        before.pixels == back.pixels,
        "back at 0, every pixel reads as before the mark"
    );
    assert_eq!(before.canvases, back.canvases, "the same canvases");
    assert_eq!(before.composites, back.composites, "the same composites");
    write_above(&journey, "A", "bar", 3.0, 10.0);
    journey.follow(1.0, "the red landed");
    journey
        .moves
        .step_end(&journey.live.root, "B", Some("go"))
        .expect("the step lands");
    let landed = journey.live.draw(PLAIN);
    assert_reads(
        landed.at(BAR_ALONE.0, BAR_ALONE.1),
        color(MARK_FLIGHT),
        1.0,
        "landed with the mark left at 3: the bar in its row, under B's landed red",
    );
}

/// UNIV-6210, round 1 of review: a Screen at 1 during a step that holds a
/// mark of 3 draws everything else as a plain draw at 1 does. Match's panel
/// at its own 0.5 takes its picture, its child marked 2 inside it, and with
/// B at 1 the marks below 3 split nothing: child and panel composite
/// together. Marking B's paintless "catch" 3 lifts nothing that paints, so
/// every pixel reads as before. A pass that splits the panel's picture by
/// those marks draws the child after it, under the panel's fade on its own.
#[test]
fn a_mark_of_3_leaves_the_rest_of_a_screen_at_1_as_a_plain_draw() {
    let mut journey = Journey::on(
        &paint_page(match_marks(false, (0.5, 0.0), (1.0, 2.0))),
        (400, 300),
        "B",
        "go",
    );
    journey.follow(0.0, "both Screens at 1, the red at take-off");
    let before = journey.live.draw(PLAIN);
    write_above(&journey, "B", "catch", 3.0, 0.0);
    let lifted = journey.live.draw(PLAIN);
    assert!(
        before.pixels == lifted.pixels,
        "with B's catch marked 3, every pixel reads as before"
    );
}

/// UNIV-6210, round 1 of review: one Screen drawn plainly and then through
/// a draw visitor, the scene unchanged, reports no change to its split. A
/// mark of 3 reads as 2 under a visitor, at its own strength in place, and
/// the test build's check keys on the marks, not on how a draw reads them.
/// A check that fingerprints the read fails the visitor's draw.
#[test]
fn a_draw_visitor_after_a_plain_draw_reports_no_split_change() {
    let mut journey = above_bar(false, 0.5, 1.0);
    write_above(&journey, "A", "bar", 3.0, 10.0);
    let plain = journey.live.draw(PLAIN);
    assert_reads(
        plain.at(BAR_ALONE.0, BAR_ALONE.1),
        color(ABOVE_BAR),
        1.0,
        "a plain draw lifts the bar",
    );
    let visited = journey.live.draw_visited(PLAIN);
    assert_reads(
        visited.at(BAR_ALONE.0, BAR_ALONE.1),
        color(MARK_BACKING),
        1.0,
        "under a visitor the bar draws in its row, under B's backing",
    );
}

/// `case` flown by "go" to `progress` over U.
fn zoom_at(case: ZoomCase, progress: f32) -> Drawn {
    let bytes = paint_page(PaintCase::Zoom(case));
    let mut journey = Journey::on(&bytes, (400, 300), "B", "go");
    journey.machine.advance_and_apply(progress);
    journey.follow(progress, &format!("{case:?} at {progress}"));
    journey.live.draw(PLAIN)
}

/// What the pages of `what` read when their units flew through slots, every
/// pixel and its pictures, recorded at runtime b67da63a5 before that shape was
/// removed (UNIV-6369). A page's lines: each case it stands for, its pictures,
/// and its rows, as runs of equal pixels, `count*rgba` (the count left out for
/// one), `=` for the row above.
fn recorded(what: &str) -> (String, Vec<u8>) {
    let mut pages = Vec::new();
    let mut cases: Vec<&str> = Vec::new();
    let mut lines = include_str!("recorded_fades.txt").lines().peekable();
    while lines.peek().is_some() {
        cases.clear();
        while let Some(case) = lines.peek().and_then(|line| line.strip_prefix("# ")) {
            cases.push(case);
            lines.next();
        }
        let pictures = lines.next().expect("a page's pictures").to_owned();
        let mut pixels = Vec::new();
        let mut row = Vec::new();
        while let Some(line) = lines.next_if(|line| !line.starts_with('#')) {
            if line != "=" {
                row.clear();
                for run in line.split(' ') {
                    let (count, rgba) = run.split_once('*').unwrap_or(("1", run));
                    let rgba = u32::from_str_radix(rgba, 16).unwrap().to_be_bytes();
                    for _ in 0..count.parse::<usize>().unwrap() {
                        row.extend(rgba);
                    }
                }
            }
            pixels.extend(&row);
        }
        if cases.contains(&what) {
            pages.push((pictures, pixels));
        }
    }
    assert_eq!(pages.len(), 1, "{what} was recorded once");
    pages.remove(0)
}

/// `in_place` reads what was recorded at every pixel, within a level, and
/// composites as many pictures.
fn as_recorded(in_place: &Drawn, what: &str) {
    let (pictures, pixels) = recorded(what);
    assert_eq!(pixels.len(), in_place.pixels.len(), "{what}: size");
    // Where they differ: each pixel, and the box around them.
    let off = pixels
        .chunks_exact(4)
        .zip(in_place.pixels.chunks_exact(4))
        .enumerate()
        .filter(|(_, (a, b))| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 1))
        .map(|(i, (a, b))| ((i % in_place.width, i / in_place.width), a, b))
        .collect::<Vec<_>>();
    let around = off.iter().fold(
        (usize::MAX, usize::MAX, 0, 0),
        |(x0, y0, x1, y1), &((x, y), ..)| (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
    );
    let drawn = format!("{:?} {}", in_place.canvases, in_place.composites);
    assert!(
        off.is_empty(),
        "{what}: {} pixels differ, within {around:?}; pictures (canvases, composites) recorded {pictures}, drawn {drawn}; each (at, recorded, drawn): {off:?}",
        off.len(),
    );
    assert_eq!(pictures, drawn, "{what}: pictures");
}

/// docs/CSS_LAYOUT.md 4.4, group opacity, on a lifted copy: a copy whose
/// flight fades it to 0.5 fades as one picture, as its unit did. Each
/// version holds its fill and a child box over it, so a fade paint by paint
/// would show the fill through the child. The page reads as it did flown in
/// slots, pixel for pixel, with the same pictures, at
/// take-off, half way and landing.
#[test]
fn a_lift_fades_as_one_picture() {
    for progress in [0.0, 0.5, 1.0] {
        let what = format!("FadeHeld at {progress}");
        let in_place = zoom_at(ZoomCase::FadeHeld, progress);
        if progress == 0.5 {
            // Half way both versions draw, each at its fade.
            assert!(
                in_place.composites > 0,
                "{what}: the copies fade as pictures"
            );
        }
        as_recorded(&in_place, &what);
    }
}

/// docs/CSS_LAYOUT.md 4.4 with docs/live-moves.md: an ancestor's fade does
/// not reach a lifted copy as it renders; the lift applies the ends' fades
/// instead. Each
/// version rests in a box filling its Screen, one keyed from 1 to 0.5 and
/// the other at 0.5. Each copy reads as its unit did in a slot, pixel for
/// pixel: an ancestor's fade counted twice, or not at all, would differ.
#[test]
fn a_fading_ancestor_does_not_fade_the_lift() {
    for a_keyed in [false, true] {
        for progress in [0.0, 0.5, 1.0] {
            let case = ZoomCase::AncestorFades { a_keyed };
            let what = format!("{case:?} at {progress}");
            as_recorded(&zoom_at(case, progress), &what);
        }
    }
}

/// UNIV-7977: a non-clipping box at 0.5 holding text and an opaque background
/// takes a canvas sized to what it draws (the 160x160 box plus text ink,
/// 192x192 with guard and 64-pixel alignment), not the 300x300 clip in force
/// (320x320), with every pixel unchanged against the same scene at a
/// clip-sized canvas.
#[test]
fn a_fading_box_holding_text_takes_a_tight_canvas_matching_clip_sized_pixels() {
    let title = || title_item((10.0, 60.0), 140.0);
    let full = render(
        &clipped_root_of(vec![labeled(1.0, title())], Vec::new()),
        GREEN,
        FRAME,
        PLAIN,
    );
    let tight = render(
        &clipped_root_of(vec![labeled(0.5, title())], Vec::new()),
        GREEN,
        FRAME,
        PLAIN,
    );
    // Clip-sized reference: a 300x300 clipping box at 0.5 wrapping the same
    // white box + text at opacity 1.
    let clip_sized = render(
        &clipped_root_of(
            vec![Item::Block(Block {
                name: Some("clip_ref"),
                at: (0.0, 0.0),
                size: (300.0, 300.0),
                opacity: Some(0.5),
                overflow: Overflow::Hidden,
                items: vec![labeled(1.0, title())],
                ..Block::default()
            })],
            Vec::new(),
        ),
        GREEN,
        FRAME,
        PLAIN,
    );
    assert_eq!(
        clip_sized.canvases,
        [ROOT_CLIP_CANVAS],
        "reference uses the clip-sized canvas"
    );
    assert_eq!(
        tight.canvases,
        [(192, 192)],
        "tight canvas sized to what the fading box and its text draw"
    );
    one_picture(&tight, "a fading box holding text");
    assert_half(&tight, &full, GREEN, ALL, "tight canvas vs full at 0.5");
    assert_area(
        &tight,
        ALL,
        1.0,
        "tight canvas matches clip-sized canvas pixel for pixel",
        |x, y| Some(clip_sized.at(x, y)),
    );
}

/// UNIV-7977: glyph ink reaching past the text's line box (large stroke,
/// large outer feather with offset, and tall font overshooting a small
/// Visible line box) stays inside the exact ink bound with zero pixels cut,
/// compared against both the full frame at 0.5 and a full-frame clipping box.
#[test]
fn text_ink_past_line_box_is_not_cut_in_a_fading_box() {
    let frame = (400u32, 400u32);
    let all = (0usize, 0usize, 400usize, 400usize);
    let cases = [
        (
            "large miter stroke",
            StyledTitle {
                at: (10.0, 20.0),
                size: (120.0, 44.0),
                text: "Wjy",
                color: BLACK,
                font_size: 40.0,
                line_height: 44.0,
                stroke: Some((24.0, RED, 0)),
                feather: None,
                stroke_feather: None,
                overflow: 0,
                align: 0,
                sizing: 2,
            },
        ),
        (
            "large outer feather",
            StyledTitle {
                at: (10.0, 20.0),
                size: (120.0, 44.0),
                text: "Wjy",
                color: BLACK,
                font_size: 40.0,
                line_height: 44.0,
                stroke: None,
                feather: Some((20.0, 16.0, 10.0)),
                stroke_feather: None,
                overflow: 0,
                align: 0,
                sizing: 2,
            },
        ),
        (
            "tall glyph overshoot past line box",
            StyledTitle {
                at: (10.0, 20.0),
                size: (40.0, 12.0),
                text: "gjpqyW",
                color: BLACK,
                font_size: 64.0,
                line_height: 12.0,
                stroke: None,
                feather: None,
                stroke_feather: None,
                overflow: 0,
                align: 0,
                sizing: 2,
            },
        ),
    ];
    for (what, spec) in cases {
        let box_item = |opacity: f32| {
            Item::Block(Block {
                name: Some("fading"),
                at: (90.0, 140.0),
                size: (100.0, 70.0),
                opacity: Some(opacity),
                items: vec![
                    block((0.0, 0.0), (100.0, 70.0), WHITE),
                    Item::StyledTitle(spec.clone()),
                ],
                ..Block::default()
            })
        };
        let scene = |items: Vec<Item>| {
            Scene {
                root: Unit {
                    frame_clip: true,
                    items,
                    ..Unit::css(400.0, 400.0)
                },
                units: Vec::new(),
                photo: None,
            }
            .bytes()
        };
        let full = render(&scene(vec![box_item(1.0)]), GREEN, frame, PLAIN);
        let half = render(&scene(vec![box_item(0.5)]), GREEN, frame, PLAIN);
        let clip_ref = render(
            &scene(vec![Item::Block(Block {
                name: Some("clip_ref"),
                at: (0.0, 0.0),
                size: (400.0, 400.0),
                opacity: Some(0.5),
                overflow: Overflow::Hidden,
                items: vec![box_item(1.0)],
                ..Block::default()
            })]),
            GREEN,
            frame,
            PLAIN,
        );
        one_picture(&half, what);
        assert_eq!(half.canvases.len(), 1, "{what}: {:?}", half.canvases);
        let (cw, ch) = half.canvases[0];
        assert!(
            cw < 448 || ch < 448,
            "{what}: expected tight canvas smaller than 400x400 clip (448, 448), got ({cw}, {ch})"
        );
        assert_half(&half, &full, GREEN, all, what);
        assert_area(
            &half,
            all,
            1.0,
            &format!("{what} vs clipping ref"),
            |x, y| Some(clip_ref.at(x, y)),
        );
    }
}

/// UNIV-8027: a stroked horizontal line, vertical line, single-point round-cap
/// path, or zero-scaled box with an unscaled stroke inside a non-clipping
/// fading box is not cropped out of the box's picture.
fn assert_fading_box_keeps_stroked_pixels(what: &str, child: Item) {
    let scene = |opacity: f32| {
        Scene {
            root: Unit {
                frame_clip: true,
                items: vec![Item::Block(Block {
                    name: Some("fading"),
                    at: (10.0, 10.0),
                    size: (50.0, 50.0),
                    color: Some(WHITE),
                    opacity: Some(opacity),
                    items: vec![child.clone()],
                    ..Block::default()
                })],
                ..Unit::css(300.0, 300.0)
            },
            units: Vec::new(),
            photo: None,
        }
        .bytes()
    };
    let full = render(&scene(1.0), GREEN, FRAME, PLAIN);
    let red_pixels = (90..230usize)
        .flat_map(|y| (90..230usize).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let p = full.at(x, y);
            p[0] > 200.0 && p[1] < 50.0 && p[2] < 50.0
        })
        .count();
    assert!(
        red_pixels >= 50,
        "{what}: full-opacity frame must draw visible red stroke pixels past the 50x50 box (got {red_pixels})"
    );

    let half = render(&scene(0.5), GREEN, FRAME, PLAIN);
    one_picture(&half, what);
    assert_half(&half, &full, GREEN, ALL, what);
}

#[test]
fn fading_box_stroked_horizontal_line_keeps_pixels() {
    assert_fading_box_keeps_stroked_pixels(
        "horizontal line",
        Item::StrokedPath {
            points: vec![(100.0, 100.0), (200.0, 100.0)],
            thickness: 10.0,
            color: RED,
            cap: 0,
            transform_affects_stroke: true,
        },
    );
}

#[test]
fn fading_box_stroked_vertical_line_keeps_pixels() {
    assert_fading_box_keeps_stroked_pixels(
        "vertical line",
        Item::StrokedPath {
            points: vec![(100.0, 100.0), (100.0, 200.0)],
            thickness: 10.0,
            color: RED,
            cap: 0,
            transform_affects_stroke: true,
        },
    );
}

#[test]
fn fading_box_stroked_single_point_round_cap_keeps_pixels() {
    assert_fading_box_keeps_stroked_pixels(
        "single-point round cap",
        Item::StrokedPath {
            points: vec![(150.0, 150.0), (150.0, 150.0)],
            thickness: 20.0,
            color: RED,
            cap: 1,
            transform_affects_stroke: true,
        },
    );
}

#[test]
fn fading_box_stroked_zero_scaled_css_box_keeps_pixels() {
    assert_fading_box_keeps_stroked_pixels(
        "zero-scaled CSS box with unscaled stroke",
        Item::Block(Block {
            name: Some("collapsed_css"),
            at: (100.0, 100.0),
            size: (80.0, 40.0),
            scale: Some((1.0, 0.0)),
            stroke: Some((10.0, RED)),
            stroke_transform_affects: Some(false),
            ..Block::default()
        }),
    );
}

#[test]
fn fading_box_stroked_zero_scaled_non_css_layout_box_keeps_pixels() {
    assert_fading_box_keeps_stroked_pixels(
        "zero-scaled non-CSS layout box with unscaled stroke",
        Item::StrokedLayoutBox {
            at: (100.0, 100.0),
            size: (80.0, 40.0),
            scale: (1.0, 0.0),
            thickness: 10.0,
            color: RED,
            transform_affects_stroke: false,
            foreground: false,
        },
    );
}

#[test]
fn fading_box_stroked_zero_scaled_foreground_layout_keeps_pixels() {
    assert_fading_box_keeps_stroked_pixels(
        "zero-scaled layout box with unscaled foreground stroke",
        Item::StrokedLayoutBox {
            at: (100.0, 100.0),
            size: (80.0, 40.0),
            scale: (1.0, 0.0),
            thickness: 10.0,
            color: RED,
            transform_affects_stroke: false,
            foreground: true,
        },
    );
}

/// UNIV-8029: a text Stroke whose Feather has `inner = true` draws as an outer
/// feather because `Feather::is_inner` requires a Fill parent; a non-clipping
/// fading box holding that text must keep its stroke and glow pixels uncropped.
#[test]
fn text_stroke_with_inner_flagged_feather_is_not_cropped_in_fading_box() {
    let frame = (400u32, 400u32);
    let all = (0usize, 0usize, 400usize, 400usize);
    let spec = StyledTitle {
        at: (10.0, 20.0),
        size: (120.0, 44.0),
        text: "Wjy",
        color: BLACK,
        font_size: 40.0,
        line_height: 44.0,
        stroke: Some((16.0, RED, 1)),
        feather: None,
        stroke_feather: Some((20.0, 24.0, 18.0, true)),
        overflow: 0,
        align: 0,
        sizing: 2,
    };
    let box_item = |opacity: f32| {
        Item::Block(Block {
            name: Some("fading"),
            at: (90.0, 140.0),
            size: (100.0, 70.0),
            opacity: Some(opacity),
            items: vec![
                block((0.0, 0.0), (100.0, 70.0), WHITE),
                Item::StyledTitle(spec.clone()),
            ],
            ..Block::default()
        })
    };
    let scene = |items: Vec<Item>| {
        Scene {
            root: Unit {
                frame_clip: true,
                items,
                ..Unit::css(400.0, 400.0)
            },
            units: Vec::new(),
            photo: None,
        }
        .bytes()
    };
    let full = render(&scene(vec![box_item(1.0)]), GREEN, frame, PLAIN);
    let half = render(&scene(vec![box_item(0.5)]), GREEN, frame, PLAIN);
    let clip_ref = render(
        &scene(vec![Item::Block(Block {
            name: Some("clip_ref"),
            at: (0.0, 0.0),
            size: (400.0, 400.0),
            opacity: Some(0.5),
            overflow: Overflow::Hidden,
            items: vec![box_item(1.0)],
            ..Block::default()
        })]),
        GREEN,
        frame,
        PLAIN,
    );
    let what = "text stroke with inner-flagged feather";
    one_picture(&half, what);
    assert_eq!(half.canvases.len(), 1, "{what}: {:?}", half.canvases);
    let (cw, ch) = half.canvases[0];
    assert!(
        cw < 448 || ch < 448,
        "{what}: expected tight canvas smaller than 400x400 clip (448, 448), got ({cw}, {ch})"
    );
    assert_half(&half, &full, GREEN, all, what);
    assert_area(
        &half,
        all,
        1.0,
        "text stroke with inner-flagged feather vs clipping ref",
        |x, y| Some(clip_ref.at(x, y)),
    );
}

/// UNIV-8032: empty and whitespace-only text inside a non-clipping fading box
/// with two overlapping painted siblings and no clip in force still produces
/// one picture so the overlap reads the group fade without the lower sibling
/// showing through.
#[test]
fn empty_and_whitespace_text_in_unclipped_fading_box_keep_one_picture() {
    for (what, text) in [("empty text", ""), ("whitespace-only text", "   ")] {
        let scene = |opacity: f32| {
            Scene {
                root: Unit {
                    frame_clip: false,
                    overflow: Overflow::Visible,
                    items: vec![Item::Block(Block {
                        name: Some("fading"),
                        at: (20.0, 20.0),
                        size: (160.0, 160.0),
                        opacity: Some(opacity),
                        items: vec![
                            block((0.0, 0.0), (100.0, 100.0), RED),
                            block((40.0, 40.0), (100.0, 100.0), BLUE),
                            Item::Title {
                                at: (10.0, 10.0),
                                size: (120.0, 40.0),
                                text,
                                color: BLACK,
                            },
                        ],
                        ..Block::default()
                    })],
                    ..Unit::css(300.0, 300.0)
                },
                units: Vec::new(),
                photo: None,
            }
            .bytes()
        };
        let full = render(&scene(1.0), GREEN, FRAME, PLAIN);
        let half = render(&scene(0.5), GREEN, FRAME, PLAIN);
        assert_half(&half, &full, GREEN, ALL, what);
        one_picture(&half, what);
    }
}
