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

#[test]
fn nested_render_canvas_suspend_and_resume_preserves_pixels_and_clip_on_metal() {
    use nux_render_api::{BlendMode, ImageSampler};

    let size = 64u32;
    let mut factory = NativeMetalFactory::new(size, size).expect("open native Metal factory");

    let mut outer = factory
        .make_render_canvas(size, size)
        .expect("outer RenderCanvas");
    let mut inner = factory
        .make_render_canvas(size, size)
        .expect("inner RenderCanvas");

    let left_rect = factory.make_render_path(make_rect_raw_path(32.0, 64.0), FillRule::NonZero);
    let mut right_clip_raw = RawPath::new();
    right_clip_raw.move_to(32.0, 0.0);
    right_clip_raw.line_to(64.0, 0.0);
    right_clip_raw.line_to(64.0, 64.0);
    right_clip_raw.line_to(32.0, 64.0);
    right_clip_raw.close();
    let right_clip = factory.make_render_path(right_clip_raw, FillRule::NonZero);

    let mut red = factory.make_render_paint();
    red.style(RenderPaintStyle::Fill);
    red.color(0xffff_0000);

    // 1. Begin outer canvas, paint left half red, push save + right-half clip, then suspend.
    let mut outer_frame = outer.begin_frame(0xff00_0000).expect("begin outer canvas");
    outer_frame
        .renderer()
        .draw_path(left_rect.as_ref(), red.as_ref());
    outer_frame.renderer().save();
    outer_frame.renderer().clip_path(right_clip.as_ref());
    outer_frame.suspend_pass().expect("suspend outer canvas");

    // 2. While outer is suspended, render solid blue into inner canvas and finish it.
    let inner_frame = inner.begin_frame(0xff00_00ff).expect("begin inner canvas");
    inner_frame.finish().expect("finish inner canvas");

    // 3. Resume outer canvas preserving the red left half and active right-half clip,
    //    then draw the full-size blue inner image through the still-active clip.
    outer_frame.resume_pass().expect("resume outer canvas");
    let inner_image = inner.render_image();
    outer_frame.renderer().draw_image(
        Some(inner_image.as_ref()),
        ImageSampler::default(),
        BlendMode::SrcOver,
        1.0,
    );
    outer_frame.renderer().restore();
    outer_frame.finish().expect("finish outer canvas");

    // 4. Composite outer onto Metal screen target and read back pixels.
    let outer_image = outer.render_image();
    let mut screen = factory.begin_frame(0xff00_0000).expect("begin Metal frame");
    screen.draw_image(
        Some(outer_image.as_ref()),
        ImageSampler::default(),
        BlendMode::SrcOver,
        1.0,
    );
    let pixels = screen.finish().expect("finish Metal frame");

    // Left half preserved red (protected by resumed right-half clip and preserve load action).
    let left = pixel_at(&pixels, size, 16, 32);
    assert!(
        left[0] > 240 && left[1] < 15 && left[2] < 15 && left[3] == 255,
        "expected preserved red on left half, got {left:?}"
    );
    // Right half received blue from inner canvas composited onto resumed outer canvas.
    let right = pixel_at(&pixels, size, 48, 32);
    assert!(
        right[2] > 240 && right[0] < 15 && right[1] < 15 && right[3] == 255,
        "expected composited blue on right half, got {right:?}"
    );
}
