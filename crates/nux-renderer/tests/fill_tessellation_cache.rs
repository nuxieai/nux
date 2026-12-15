#[cfg(all(
    any(target_os = "ios", target_os = "macos"),
    feature = "renderer-metal"
))]
mod metal_tests {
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
        let mut factory =
            NativeMetalFactory::new(width, height).expect("open native Metal factory");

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
        let mut factory =
            NativeMetalFactory::new(width, height).expect("open native Metal factory");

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

    fn make_multi_row_star_raw_path(lobes: usize, r_outer: f32, r_inner: f32) -> RawPath {
        let mut raw = RawPath::new();
        let total = lobes * 2;
        for i in 0..total {
            let a0 = (i as f32) * std::f32::consts::TAU / (total as f32);
            let a1 = ((i + 1) as f32) * std::f32::consts::TAU / (total as f32);
            let r0 = if i % 2 == 0 { r_outer } else { r_inner };
            let r1 = if i % 2 == 0 { r_inner } else { r_outer };
            let p0 = Vec2D::new(r0 * a0.cos(), r0 * a0.sin());
            let p3 = Vec2D::new(r1 * a1.cos(), r1 * a1.sin());
            let mid_a = 0.5 * (a0 + a1);
            let ctrl_r = 0.5 * (r0 + r1) * 1.25;
            let c1 = Vec2D::new(
                ctrl_r * (a0 * 0.6 + mid_a * 0.4).cos(),
                ctrl_r * (a0 * 0.6 + mid_a * 0.4).sin(),
            );
            let c2 = Vec2D::new(
                ctrl_r * (a1 * 0.6 + mid_a * 0.4).cos(),
                ctrl_r * (a1 * 0.6 + mid_a * 0.4).sin(),
            );
            if i == 0 {
                raw.move_to(p0.x, p0.y);
            }
            raw.cubic(c1, c2, p3);
        }
        raw.close();
        raw
    }

    #[test]
    fn streaming_relocation_and_cached_fill_match_across_supported_metal_modes_and_row_wraps() {
        use nux_renderer::{RenderMode, RendererError};

        let size = 128u32;
        // 140 cubic lobes push total tessellation vertices well past one 2048-texel row so
        // both source and relocated spans exercise multi-row wrapping.
        let star_raw = make_multi_row_star_raw_path(140, 44.0, 22.0);
        let mut tested_modes = 0usize;

        for mode in [
            RenderMode::RasterOrdering,
            RenderMode::ClockwiseMsaa1,
            RenderMode::ClockwiseAtomic,
        ] {
            let mut factory = match NativeMetalFactory::new_with_mode(size, size, mode) {
                Ok(factory) => factory,
                Err(RendererError::Unsupported(_)) => continue,
                Err(other) => panic!("unexpected Metal init error for {mode:?}: {other:?}"),
            };
            tested_modes += 1;

            let mut paint = factory.make_render_paint();
            paint.style(RenderPaintStyle::Fill);
            paint.color(0xffff_4020);

            let shared_path = factory.make_render_path(star_raw.clone(), FillRule::NonZero);
            let flipped_fresh = factory.make_render_path(star_raw.clone(), FillRule::NonZero);

            // Sighting 1 (uncached), Sighting 2 (cache build at octave scale), Sighting 3 (cached hit),
            // and mirrored draws exercising reversed contour directions.
            let center_tx = Mat2D([1.0, 0.0, 0.0, 1.0, 64.0, 64.0]);
            let flipped_tx = Mat2D([-1.0, 0.0, 0.0, 1.0, 64.0, 64.0]);

            let render_once = |path: &dyn nux_render_api::RenderPath, tx: Mat2D| -> Vec<u8> {
                let mut frame = factory.begin_frame(0xff00_0000).expect("begin frame");
                frame.save();
                frame.transform(tx);
                frame.draw_path(path, paint.as_ref());
                frame.restore();
                frame.finish().expect("finish frame")
            };

            let frame1 = render_once(shared_path.as_ref(), center_tx);
            let frame2 = render_once(shared_path.as_ref(), center_tx);
            let frame3 = render_once(shared_path.as_ref(), center_tx);

            // Sighting 2 (cache build) and Sighting 3 (zero-copy Rc hit) must be bit-identical.
            assert_eq!(
                frame2, frame3,
                "mode={mode:?}: Sighting 3 cached hit diverged from Sighting 2"
            );
            // Center of the star must be solidly filled; outer corner remains background.
            let center = pixel_at(&frame3, size, 64, 64);
            assert!(
                center[0] > 240 && center[1] > 40 && center[3] == 255,
                "mode={mode:?}: expected filled star center, got {center:?}"
            );
            assert_eq!(pixel_at(&frame3, size, 2, 2), [0, 0, 0, 255]);
            // Frame 1 (uncached) and Frame 3 (cached) should closely agree across the entire image.
            let max_channel_diff = frame1
                .iter()
                .zip(frame3.iter())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(
                max_channel_diff <= 2,
                "mode={mode:?}: cached fill differed from uncached by {max_channel_diff}"
            );

            // Multiple draws of the SAME cached path in one flush (different offsets + contour IDs)
            // plus a flipped draw.
            let mut multi_frame = factory.begin_frame(0xff00_0000).expect("begin multi frame");
            for tx in [
                Mat2D([0.45, 0.0, 0.0, 0.45, 30.0, 30.0]),
                Mat2D([0.45, 0.0, 0.0, 0.45, 96.0, 30.0]),
                Mat2D([-0.45, 0.0, 0.0, 0.45, 64.0, 96.0]),
            ] {
                multi_frame.save();
                multi_frame.transform(tx);
                multi_frame.draw_path(shared_path.as_ref(), paint.as_ref());
                multi_frame.restore();
            }
            let multi_pixels = multi_frame.finish().expect("finish multi frame");
            for (x, y) in [(30, 30), (96, 30), (64, 96)] {
                let sample = pixel_at(&multi_pixels, size, x, y);
                assert!(
                    sample[0] > 240 && sample[3] == 255,
                    "mode={mode:?}: expected filled star instance at ({x}, {y}), got {sample:?}"
                );
            }

            // Mirrored sighting 2 + 3 on a fresh path exercises cached reversed contour directions.
            let flip1 = render_once(flipped_fresh.as_ref(), flipped_tx);
            let flip2 = render_once(flipped_fresh.as_ref(), flipped_tx);
            let flip3 = render_once(flipped_fresh.as_ref(), flipped_tx);
            assert_eq!(
                flip2, flip3,
                "mode={mode:?}: mirrored Sighting 3 diverged from Sighting 2"
            );
            let flip_diff = flip1
                .iter()
                .zip(flip3.iter())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(
                flip_diff <= 2,
                "mode={mode:?}: mirrored cached fill differed from uncached by {flip_diff}"
            );
        }
        assert!(
            tested_modes > 0,
            "expected at least one supported Metal render mode on this host"
        );
    }

    #[test]
    fn per_frame_arena_and_draw_batch_slabs_roll_over_and_reuse_across_heavy_clipped_frames() {
        use nux_renderer::{RenderMode, RendererError};

        let size = 128u32;
        let mut factory =
            match NativeMetalFactory::new_with_mode(size, size, RenderMode::ClockwiseMsaa1) {
                Ok(factory) => factory,
                Err(RendererError::Unsupported(_)) => {
                    NativeMetalFactory::new(size, size).expect("open default Metal factory")
                }
                Err(other) => panic!("unexpected Metal init error: {other:?}"),
            };

        let cell = factory.make_render_path(make_rect_raw_path(6.0, 6.0), FillRule::NonZero);
        let clip_outer =
            factory.make_render_path(make_rect_raw_path(96.0, 96.0), FillRule::NonZero);
        let clip_inner =
            factory.make_render_path(make_rect_raw_path(80.0, 80.0), FillRule::NonZero);

        let mut fill_paint = factory.make_render_paint();
        fill_paint.style(RenderPaintStyle::Fill);
        fill_paint.color(0xff20_c0ff);

        let mut stroke_paint = factory.make_render_paint();
        stroke_paint.style(RenderPaintStyle::Stroke);
        stroke_paint.thickness(1.5);
        stroke_paint.color(0xffff_d020);

        // 3 frames x 2,400 visible draws (> 1 MiB > 512 KiB initial slab) with nested clips so
        // `TrivialBlockAllocator` exercises multi-slab rollover and subsequent slab reuse on Metal.
        for frame_idx in 0..3u32 {
            let mut frame = factory
                .begin_frame(0xff00_0000)
                .expect("begin stress frame");
            frame.save();
            frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 16.0, 16.0]));
            frame.clip_path(clip_outer.as_ref());
            frame.save();
            frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 8.0, 8.0]));
            frame.clip_path(clip_inner.as_ref());
            for i in 0..1200u32 {
                let x = (((i % 120) % 12) * 7) as f32;
                let y = (((i % 120) / 12) * 7) as f32;
                frame.save();
                frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, x, y]));
                frame.draw_path(cell.as_ref(), fill_paint.as_ref());
                frame.draw_path(cell.as_ref(), stroke_paint.as_ref());
                frame.restore();
            }
            frame.restore();
            frame.restore();
            let pixels = frame.finish().expect("finish stress frame");
            assert_eq!(
                pixel_at(&pixels, size, 4, 4),
                [0, 0, 0, 255],
                "frame {frame_idx}: outside clip leaked"
            );
            let inside = pixel_at(&pixels, size, 27, 27);
            assert!(
                inside[2] > 180 && inside[3] == 255,
                "frame {frame_idx}: expected clipped cell inside region, got {inside:?}"
            );
        }
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn unwind_during_nested_clip_preparation_releases_arena_batch_cleanly_on_metal() {
        let size = 64u32;
        let mut factory = NativeMetalFactory::new(size, size).expect("open native Metal factory");
        // Use non-AABB triangle clip paths so both install onto `m_clipStack` (rather than
        // the AABB clip-rect fast path) and run through `applyClipSource`.
        let make_triangle_raw = |w: f32, h: f32| {
            let mut raw = RawPath::new();
            raw.move_to(0.0, 0.0);
            raw.line_to(w, 0.0);
            raw.line_to(w * 0.5, h);
            raw.close();
            raw
        };
        let outer_clip = factory.make_render_path(make_triangle_raw(56.0, 56.0), FillRule::NonZero);
        let mut inner_clip =
            factory.make_render_path(make_triangle_raw(44.0, 44.0), FillRule::NonZero);
        let draw_rect = factory.make_render_path(make_rect_raw_path(16.0, 16.0), FillRule::NonZero);
        let mut paint = factory.make_render_paint();
        paint.style(RenderPaintStyle::Fill);
        paint.color(0xff00_ff00);

        // Reproducing a panic mid-`applyClipSource`: install two non-AABB clips, then rewind the inner
        // clip path before drawing so debug assertion triggers after the outer clip was pushed
        // into `m_internalDrawBatch`. Frame abort must NOT double-panic on `allocator.reset()`.
        let unwind_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut frame = factory.begin_frame(0xff00_0000).expect("begin Metal frame");
            frame.clip_path(outer_clip.as_ref());
            frame.clip_path(inner_clip.as_ref());
            inner_clip.rewind();
            frame.draw_path(draw_rect.as_ref(), paint.as_ref());
            let _ = frame.finish();
        }));
        #[cfg(debug_assertions)]
        assert!(
            unwind_result.is_err(),
            "expected debug assertion panic on rewound nested clip path"
        );
        #[cfg(not(debug_assertions))]
        let _ = unwind_result;

        // A subsequent normal frame on the same factory must render cleanly.
        let mut frame = factory
            .begin_frame(0xff00_0000)
            .expect("begin recovery frame");
        frame.draw_path(draw_rect.as_ref(), paint.as_ref());
        let pixels = frame.finish().expect("finish recovery frame");
        let center = pixel_at(&pixels, size, 8, 8);
        assert!(
            center[1] > 240 && center[3] == 255,
            "expected green after unwind recovery, got {center:?}"
        );
    }

    #[test]
    fn fully_clipped_draws_stay_bounded_on_metal() {
        let size = 128u32;
        let mut factory = NativeMetalFactory::new(size, size).expect("open native Metal factory");
        let clip_rect = factory.make_render_path(make_rect_raw_path(16.0, 16.0), FillRule::NonZero);
        let off_clip = factory.make_render_path(make_rect_raw_path(20.0, 20.0), FillRule::NonZero);
        let mut paint = factory.make_render_paint();
        paint.style(RenderPaintStyle::Fill);
        paint.color(0xffff_0000);

        for _ in 0..2 {
            let mut frame = factory
                .begin_frame(0xff00_0000)
                .expect("begin clipped cull frame");
            frame.save();
            frame.clip_path(clip_rect.as_ref());
            frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 64.0, 64.0]));
            for _ in 0..20_000 {
                frame.draw_path(off_clip.as_ref(), paint.as_ref());
            }
            frame.restore();
            let pixels = frame.finish().expect("finish clipped cull frame");
            assert_eq!(pixel_at(&pixels, size, 8, 8), [0, 0, 0, 255]);
            assert_eq!(pixel_at(&pixels, size, 72, 72), [0, 0, 0, 255]);
        }
    }
}

/// On native (non-WASM) builds with `native-webgpu-experimental`, `nux-renderer`
/// links against the browser/WASM WebGPU C ABI symbols (`wgpu*`) whose test-only
/// stubs in `fake_device_test.rs` are `#[cfg(test)]`-gated and unavailable to
/// external integration test crates. Provide the same never-called linker stubs
/// here so `clockwise_atomic_split_relocation_and_allocator_invariants_hold`
/// links and executes under `--features renderer-webgpu,with-rive-tools` on
/// native hosts without requiring a Dawn C++ library.
#[cfg(all(feature = "native-webgpu-experimental", not(target_family = "wasm")))]
mod native_webgpu_link_stubs {
    use core::ffi::c_void;

    macro_rules! never_called_wgpu {
        ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
            $(#[no_mangle]
            unsafe extern "C" fn $name($(_: $arg),*) $(-> $ret)? {
                unreachable!(concat!(stringify!($name), " is a native WebGPU test-only linker stub"))
            })*
        };
    }

    never_called_wgpu! {
        wgpuAdapterGetInfo(*mut c_void, *mut c_void) -> u32;
        wgpuAdapterInfoFreeMembers(*mut c_void);
        wgpuAdapterRelease(*mut c_void);
        wgpuBindGroupLayoutAddRef(*mut c_void);
        wgpuBindGroupLayoutRelease(*mut c_void);
        wgpuBindGroupRelease(*mut c_void);
        wgpuBufferAddRef(*mut c_void);
        wgpuBufferRelease(*mut c_void);
        wgpuCommandBufferRelease(*mut c_void);
        wgpuCommandEncoderBeginRenderPass(*mut c_void, *const c_void) -> *mut c_void;
        wgpuCommandEncoderFinish(*mut c_void, *const c_void) -> *mut c_void;
        wgpuCommandEncoderRelease(*mut c_void);
        wgpuDeviceAddRef(*mut c_void);
        wgpuDeviceCreateBindGroup(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreateBindGroupLayout(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreateBuffer(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreateCommandEncoder(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreatePipelineLayout(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreateRenderPipeline(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreateSampler(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreateShaderModule(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceCreateTexture(*mut c_void, *const c_void) -> *mut c_void;
        wgpuDeviceDestroy(*mut c_void);
        wgpuDeviceGetLimits(*mut c_void, *mut c_void) -> u32;
        wgpuDeviceHasFeature(*mut c_void, u32) -> u32;
        wgpuDeviceRelease(*mut c_void);
        wgpuInstanceRelease(*mut c_void);
        wgpuPipelineLayoutRelease(*mut c_void);
        wgpuQueueAddRef(*mut c_void);
        wgpuQueueRelease(*mut c_void);
        wgpuQueueSubmit(*mut c_void, usize, *const *mut c_void);
        wgpuQueueWriteBuffer(*mut c_void, *mut c_void, u64, *const c_void, usize);
        wgpuQueueWriteTexture(*mut c_void, *const c_void, *const c_void, usize, *const c_void, *const c_void);
        wgpuRenderPassEncoderDraw(*mut c_void, u32, u32, u32, u32);
        wgpuRenderPassEncoderDrawIndexed(*mut c_void, u32, u32, u32, i32, u32);
        wgpuRenderPassEncoderEnd(*mut c_void);
        wgpuRenderPassEncoderRelease(*mut c_void);
        wgpuRenderPassEncoderSetBindGroup(*mut c_void, u32, *mut c_void, usize, *const u32);
        wgpuRenderPassEncoderSetBlendConstant(*mut c_void, *const c_void);
        wgpuRenderPassEncoderSetIndexBuffer(*mut c_void, *mut c_void, u32, u64, u64);
        wgpuRenderPassEncoderSetPipeline(*mut c_void, *mut c_void);
        wgpuRenderPassEncoderSetScissorRect(*mut c_void, u32, u32, u32, u32);
        wgpuRenderPassEncoderSetStencilReference(*mut c_void, u32);
        wgpuRenderPassEncoderSetVertexBuffer(*mut c_void, u32, *mut c_void, u64, u64);
        wgpuRenderPassEncoderSetViewport(*mut c_void, f32, f32, f32, f32, f32, f32);
        wgpuRenderPipelineRelease(*mut c_void);
        wgpuSamplerAddRef(*mut c_void);
        wgpuSamplerRelease(*mut c_void);
        wgpuShaderModuleRelease(*mut c_void);
        wgpuTextureAddRef(*mut c_void);
        wgpuTextureCreateView(*mut c_void, *const c_void) -> *mut c_void;
        wgpuTextureRelease(*mut c_void);
        wgpuTextureViewAddRef(*mut c_void);
        wgpuTextureViewRelease(*mut c_void);
    }
}

#[cfg(all(
    feature = "with-rive-tools",
    any(
        feature = "native-vulkan-experimental",
        feature = "native-webgpu-experimental",
        feature = "native-webgl2-experimental",
        all(
            feature = "native-metal-experimental",
            any(
                target_os = "ios",
                target_os = "macos",
                target_os = "tvos",
                target_os = "visionos"
            )
        )
    )
))]
#[test]
fn clockwise_atomic_split_relocation_and_allocator_invariants_hold() {
    nux_renderer::verify_streaming_relocation_and_arena_invariants();
}
