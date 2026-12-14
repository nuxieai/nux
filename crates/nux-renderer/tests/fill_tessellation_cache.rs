#![cfg(all(
    any(target_os = "ios", target_os = "macos"),
    feature = "renderer-metal"
))]

use nux_render_api::{Factory, FillRule, Mat2D, RawPath, RenderPaintStyle, Renderer, Vec2D};
use nux_renderer::NativeMetalFactory;

fn pixel_at(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [
        pixels[idx],
        pixels[idx + 1],
        pixels[idx + 2],
        pixels[idx + 3],
    ]
}

fn make_rect_raw_path(w: f32, h: f32) -> RawPath {
    let mut raw = RawPath::new();
    raw.move_to(0.0, 0.0);
    raw.line_to(w, 0.0);
    raw.line_to(w, h);
    raw.line_to(0.0, h);
    raw.close();
    raw
}

fn make_cubic_raw_path() -> RawPath {
    let mut raw = RawPath::new();
    raw.move_to(0.0, 0.0);
    raw.cubic(
        Vec2D::new(24.0, 0.0),
        Vec2D::new(40.0, 16.0),
        Vec2D::new(40.0, 40.0),
    );
    raw.line_to(0.0, 40.0);
    raw.close();
    raw
}

#[test]
fn cached_fill_tessellation_tracks_live_pan_and_zoom_transforms_on_metal() {
    let width = 128u32;
    let height = 128u32;
    let mut factory = NativeMetalFactory::new(width, height).expect("open native Metal factory");

    let rect_path = factory.make_render_path(make_rect_raw_path(20.0, 20.0), FillRule::NonZero);
    let cubic_path = factory.make_render_path(make_cubic_raw_path(), FillRule::NonZero);
    let mut red = factory.make_render_paint();
    red.style(RenderPaintStyle::Fill);
    red.color(0xffff_0000);
    let mut blue = factory.make_render_paint();
    blue.style(RenderPaintStyle::Fill);
    blue.color(0xff00_00ff);

    // Frame 1 (sighting 1), Frame 2 (sighting 2 populates cache), Frame 3 (pan hit),
    // Frame 4 (zoom hit within octave 1), Frame 5 (zoom rebuild into octave 2).
    let transforms: &[(f32, f32, f32)] = &[
        (1.0, 10.0, 10.0),
        (1.0, 30.0, 10.0),
        (1.0, 60.0, 40.0),
        (1.5, 20.0, 20.0),
        (2.5, 10.0, 10.0),
    ];

    for &(scale, tx, ty) in transforms {
        let mut frame = factory.begin_frame(0xff00_0000).expect("begin Metal frame");
        frame.save();
        frame.transform(Mat2D([scale, 0.0, 0.0, scale, tx, ty]));
        frame.draw_path(rect_path.as_ref(), red.as_ref());
        frame.restore();
        let pixels = frame.finish().expect("finish Metal frame");

        // Center of the transformed 20x20 red rect must be solid red.
        let cx = (tx + 10.0 * scale) as u32;
        let cy = (ty + 10.0 * scale) as u32;
        let center = pixel_at(&pixels, width, cx, cy);
        assert!(
            center[0] > 240 && center[1] < 15 && center[2] < 15 && center[3] == 255,
            "expected red at ({cx}, {cy}) for scale={scale} translate=({tx}, {ty}), got {center:?}"
        );

        // Origin (0, 0) stays black (no stale un-translated rect left behind).
        let bg = pixel_at(&pixels, width, 1, 1);
        assert_eq!(bg, [0, 0, 0, 255], "background leaked at (1, 1)");
    }

    // Same verification for cubic curve path across sighting 1 -> 2 -> pan -> octave zoom.
    for &(scale, tx, ty) in transforms {
        let mut frame = factory.begin_frame(0xff00_0000).expect("begin Metal frame");
        frame.save();
        frame.transform(Mat2D([scale, 0.0, 0.0, scale, tx, ty]));
        frame.draw_path(cubic_path.as_ref(), blue.as_ref());
        frame.restore();
        let pixels = frame.finish().expect("finish Metal frame");

        // Interior point (8, 30) in local cubic path space must be solid blue.
        let px = (tx + 8.0 * scale) as u32;
        let py = (ty + 30.0 * scale) as u32;
        let sample = pixel_at(&pixels, width, px, py);
        assert!(
            sample[2] > 240 && sample[0] < 15 && sample[1] < 15 && sample[3] == 255,
            "expected blue at ({px}, {py}) for scale={scale} translate=({tx}, {ty}), got {sample:?}"
        );
    }
}

#[test]
fn reused_stroke_preparation_scratch_isolates_consecutive_strokes_on_metal() {
    let width = 128u32;
    let height = 128u32;
    let mut factory = NativeMetalFactory::new(width, height).expect("open native Metal factory");

    let stroke_a = factory.make_render_path(make_rect_raw_path(30.0, 30.0), FillRule::NonZero);
    let stroke_b = factory.make_render_path(make_cubic_raw_path(), FillRule::NonZero);

    let mut green_stroke = factory.make_render_paint();
    green_stroke.style(RenderPaintStyle::Stroke);
    green_stroke.thickness(4.0);
    green_stroke.color(0xff00_ff00);

    let mut frame = factory.begin_frame(0xff00_0000).expect("begin Metal frame");
    frame.save();
    frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 10.0, 10.0]));
    frame.draw_path(stroke_a.as_ref(), green_stroke.as_ref());
    frame.restore();

    frame.save();
    frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 70.0, 70.0]));
    frame.draw_path(stroke_b.as_ref(), green_stroke.as_ref());
    frame.restore();

    let pixels = frame.finish().expect("finish Metal frame");

    // Top edge of stroke_a at (25, 10) is green; interior (25, 25) stays black.
    assert!(pixel_at(&pixels, width, 25, 10)[1] > 200);
    assert_eq!(pixel_at(&pixels, width, 25, 25), [0, 0, 0, 255]);
    // Left vertical edge of stroke_b at (70, 90) is green; gap (55, 55) stays black.
    assert!(pixel_at(&pixels, width, 70, 90)[1] > 200);
    assert_eq!(pixel_at(&pixels, width, 55, 55), [0, 0, 0, 255]);
}
