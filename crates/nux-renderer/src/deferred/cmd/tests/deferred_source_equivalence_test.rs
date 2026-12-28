//! Regression witnesses for the e949498e command/resource source contracts.
use super::super::{
    command_stream::WirePod,
    deferred_render_factory::DeferredFactory,
    deferred_render_resource::{DeferredRenderPath, DeferredRenderShader},
    render_command_buffer::RenderCommandReader,
    render_commands::*,
    render_replay::{replay_render_commands, ReplayHooks, ResourceTable},
};
use nux_render_api::*;

#[test]
fn shader_identity_survives_retention_and_wrapper_address_reuse() {
    let mut factory = DeferredFactory::new();
    let mut paint = factory.make_render_paint();
    let first = factory.make_linear_gradient(0., 0., 1., 1., &[], &[]);
    let mut wrapper = first
        .as_any()
        .downcast_ref::<DeferredRenderShader>()
        .unwrap()
        .clone();
    let address = &wrapper as *const DeferredRenderShader;
    let first_identity = wrapper.shader_identity();
    paint.shader(Some(&wrapper));
    drop(first);
    factory.reset_frame();

    let retained = wrapper.retain_shader();
    assert_eq!(retained.shader_identity(), first_identity);
    paint.shader(Some(retained.as_ref()));
    assert!(factory.buffer.lock().unwrap().command_bytes().is_empty());
    drop(retained);

    let second = factory.make_radial_gradient(0., 0., 2., &[], &[]);
    wrapper = second
        .as_any()
        .downcast_ref::<DeferredRenderShader>()
        .unwrap()
        .clone();
    assert_eq!(&wrapper as *const DeferredRenderShader, address);
    assert_ne!(wrapper.shader_identity(), first_identity);
    let shader_id = wrapper.base.id;
    drop(second);
    factory.reset_frame();
    paint.shader(Some(&wrapper));

    let buffer = factory.buffer.lock().unwrap();
    let mut reader = RenderCommandReader::new(buffer.command_bytes(), buffer.blob_bytes());
    assert_eq!(reader.next_u8(), Some(RenderCmd::PaintShader as u8));
    assert_eq!(reader.read::<PaintShaderPod>().shader, shader_id);
    assert!(reader.next_u8().is_none());
}

#[test]
fn paint_destroys_its_last_shader_reference_before_its_resource_base() {
    let mut factory = DeferredFactory::new();
    let mut paint = factory.make_render_paint();
    let shader = factory.make_linear_gradient(0., 0., 1., 1., &[], &[]);
    paint.shader(Some(shader.as_ref()));
    drop(shader);
    factory.reset_frame();
    drop(paint);
    factory.buffer.lock().unwrap().drain_destroys();

    let buffer = factory.buffer.lock().unwrap();
    let mut reader = RenderCommandReader::new(buffer.command_bytes(), buffer.blob_bytes());
    for kind in [ResourceKind::Shader, ResourceKind::Paint] {
        assert_eq!(reader.next_u8(), Some(RenderCmd::DestroyResource as u8));
        assert_eq!(reader.read::<DestroyResourcePod>().kind, kind as u8);
    }
    assert!(reader.next_u8().is_none());
}

#[test]
fn transform_recorders_use_cpp_xx_xy_yx_yy_tx_ty_wire_order() {
    let mut factory = DeferredFactory::new();
    let mut renderer = factory.make_renderer(None);
    let mut destination = factory.make_empty_render_path();
    let source = factory.make_empty_render_path();
    factory.reset_frame();
    let matrix = Mat2D([1., 2., 3., 4., 5., 6.]);
    renderer.transform(matrix);
    destination.add_render_path(source.as_ref(), matrix);

    let buffer = factory.buffer.lock().unwrap();
    let bytes = buffer.command_bytes();
    // Source TransformPOD and PathAddPathPOD store six consecutive floats in
    // accessor order, which is also Mat2D's storage order in both runtimes.
    let expected: Vec<_> = matrix.0.iter().flat_map(|v| v.to_ne_bytes()).collect();
    assert_eq!(bytes[0], RenderCmd::Transform as u8);
    assert_eq!(&bytes[1..1 + TransformPod::SIZE], expected.as_slice());
    let path_start = 1 + TransformPod::SIZE;
    assert_eq!(bytes[path_start], RenderCmd::PathAddRenderPath as u8);
    assert_eq!(&bytes[path_start + 1 + 8..], expected.as_slice());
}

#[test]
fn replay_consumes_cpp_transform_fields_without_transposing_off_diagonals() {
    let mut factory = DeferredFactory::new();
    let _destination = factory.make_empty_render_path();
    let mut source = factory.make_empty_render_path();
    source.move_to(7., 11.);
    DeferredRenderPath::flush_scratch_of(source.as_ref());
    let mut buffer = factory.buffer.lock().unwrap();
    buffer.append(
        RenderCmd::Transform,
        &TransformPod {
            xx: 1.,
            xy: 2.,
            yx: 3.,
            yy: 4.,
            tx: 5.,
            ty: 6.,
        },
    );
    buffer.append(
        RenderCmd::PathAddRenderPath,
        &PathAddPathPod {
            path: 0,
            src: 1,
            xx: 1.,
            xy: 2.,
            yx: 3.,
            yy: 4.,
            tx: 5.,
            ty: 6.,
        },
    );

    let mut actual = SerializingFactory::new();
    let mut renderer = actual.make_renderer();
    replay_render_commands(
        &mut actual,
        Some(&mut renderer),
        buffer.command_bytes(),
        buffer.blob_bytes(),
        &mut ResourceTable::default(),
        &mut ReplayHooks::default(),
    );
    let mut expected = SerializingFactory::new();
    let mut destination = expected.make_empty_render_path();
    let mut source = expected.make_empty_render_path();
    source.move_to(7., 11.);
    let matrix = Mat2D([1., 2., 3., 4., 5., 6.]);
    expected.make_renderer().transform(matrix);
    destination.add_render_path(source.as_ref(), matrix);
    assert_eq!(&*actual.bytes(), &*expected.bytes());
}

#[test]
fn replay_self_append_matches_a_frozen_non_deferred_source_copy() {
    let mut source_geometry = RawPath::new();
    source_geometry.move_to(1.0, 2.0);
    source_geometry.line_to(3.0, 4.0);
    let matrix = Mat2D([2.0, 0.5, -0.25, 3.0, 5.0, 6.0]);

    let mut recorded = DeferredFactory::new();
    let mut path = recorded.make_render_path(source_geometry.clone(), FillRule::EvenOdd);
    path.add_render_path_self(matrix);

    let buffer = recorded.buffer.lock().unwrap();
    let mut actual = SerializingFactory::new();
    replay_render_commands(
        &mut actual,
        None,
        buffer.command_bytes(),
        buffer.blob_bytes(),
        &mut ResourceTable::default(),
        &mut ReplayHooks::default(),
    );

    let mut expected = SerializingFactory::new();
    let mut expected_path = expected.make_render_path(source_geometry.clone(), FillRule::EvenOdd);
    let mut transformed_copy = RawPath::new();
    transformed_copy.add_path(&source_geometry, matrix);
    expected_path.add_raw_path(transformed_copy.as_ref());

    assert_eq!(&*actual.bytes(), &*expected.bytes());
}

#[test]
fn serialized_same_shader_rebind_after_color_override_survives_deferred_replay() {
    use nux_render_api::serialized_replay::{SerializedReplayHooks, replay_serialized_commands};
    use std::any::Any;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum ActiveSource {
        Solid(ColorInt),
        Shader(u64),
    }

    #[derive(Clone)]
    struct TrackingShader(u64);
    impl RenderShader for TrackingShader {
        fn retain_shader(&self) -> Rc<dyn RenderShader> {
            Rc::new(self.clone())
        }
        fn shader_identity(&self) -> usize {
            self.0 as usize
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    /// Models `RiveRenderPaint` (`color()` clears gradient, `shader(Some)` installs gradient).
    struct ImmediateLikePaint {
        active: ActiveSource,
    }
    impl RenderPaint for ImmediateLikePaint {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn style(&mut self, _: RenderPaintStyle) {}
        fn color(&mut self, value: ColorInt) {
            self.active = ActiveSource::Solid(value);
        }
        fn thickness(&mut self, _: f32) {}
        fn join(&mut self, _: StrokeJoin) {}
        fn cap(&mut self, _: StrokeCap) {}
        fn feather(&mut self, _: f32) {}
        fn blend_mode(&mut self, _: BlendMode) {}
        fn shader(&mut self, shader: Option<&dyn RenderShader>) {
            self.active = match shader {
                Some(s) => ActiveSource::Shader(
                    s.as_any()
                        .downcast_ref::<TrackingShader>()
                        .expect("TrackingShader")
                        .0,
                ),
                None => ActiveSource::Solid(0xff00_0000),
            };
        }
        fn shader_transform(&mut self, _: Mat2D) {}
        fn invalidate_stroke(&mut self) {}
    }

    struct TrackingFactory {
        inner: NullFactory,
        next_shader: u64,
    }
    impl Factory for TrackingFactory {
        fn make_render_buffer(
            &mut self,
            t: RenderBufferType,
            f: RenderBufferFlags,
            s: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner.make_render_buffer(t, f, s)
        }
        fn make_linear_gradient(
            &mut self,
            _: f32,
            _: f32,
            _: f32,
            _: f32,
            _: &[ColorInt],
            _: &[f32],
        ) -> Box<dyn RenderShader> {
            let id = self.next_shader;
            self.next_shader += 1;
            Box::new(TrackingShader(id))
        }
        fn make_radial_gradient(
            &mut self,
            _: f32,
            _: f32,
            _: f32,
            _: &[ColorInt],
            _: &[f32],
        ) -> Box<dyn RenderShader> {
            let id = self.next_shader;
            self.next_shader += 1;
            Box::new(TrackingShader(id))
        }
        fn make_render_path(&mut self, p: RawPath, r: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(p, r)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            Box::new(ImmediateLikePaint {
                active: ActiveSource::Solid(0xff00_0000),
            })
        }
        fn decode_image(&mut self, b: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.inner.decode_image(b)
        }
    }

    struct TrackingRenderer {
        draws: Rc<RefCell<Vec<ActiveSource>>>,
    }
    impl Renderer for TrackingRenderer {
        fn save(&mut self) {}
        fn restore(&mut self) {}
        fn transform(&mut self, _: Mat2D) {}
        fn draw_path(&mut self, _: &dyn RenderPath, paint: &dyn RenderPaint) {
            let paint = paint
                .as_any()
                .downcast_ref::<ImmediateLikePaint>()
                .expect("ImmediateLikePaint");
            self.draws.borrow_mut().push(paint.active);
        }
        fn clip_path(&mut self, _: &dyn RenderPath) {}
        fn draw_image(
            &mut self,
            _: Option<&dyn RenderImage>,
            _: ImageSampler,
            _: BlendMode,
            _: f32,
        ) {
        }
        fn draw_image_mesh(
            &mut self,
            _: Option<&dyn RenderImage>,
            _: ImageSampler,
            _: Option<&dyn RenderBuffer>,
            _: Option<&dyn RenderBuffer>,
            _: Option<&dyn RenderBuffer>,
            _: u32,
            _: u32,
            _: BlendMode,
            _: f32,
        ) {
        }
        fn modulate_opacity(&mut self, _: f32) {}
    }

    let mut source = SerializingFactory::new();
    let mut source_renderer = source.make_renderer();
    let mut raw = RawPath::new();
    raw.move_to(0.0, 0.0);
    raw.line_to(10.0, 0.0);
    raw.line_to(0.0, 10.0);
    raw.close();
    let path = source.make_render_path(raw, FillRule::NonZero);
    let grad = source.make_linear_gradient(
        0.0,
        0.0,
        10.0,
        0.0,
        &[0xffff_0000, 0xff00_00ff],
        &[0.0, 1.0],
    );

    // Paint A: single draw after `shader(g) -> color(0xff000000) -> shader(g)`
    // (no intermediate draws, directly testing DeferredRenderPaint's dedup).
    let mut paint_a = source.make_render_paint();
    paint_a.shader(Some(grad.as_ref()));
    paint_a.color(0xff00_0000);
    paint_a.shader(Some(grad.as_ref()));
    source_renderer.draw_path(path.as_ref(), paint_a.as_ref());

    // Paint B: draws between each state transition (`shader -> black -> shader -> red -> shader`).
    let mut paint_b = source.make_render_paint();
    paint_b.shader(Some(grad.as_ref()));
    source_renderer.draw_path(path.as_ref(), paint_b.as_ref());
    paint_b.color(0xff00_0000);
    source_renderer.draw_path(path.as_ref(), paint_b.as_ref());
    paint_b.shader(Some(grad.as_ref()));
    source_renderer.draw_path(path.as_ref(), paint_b.as_ref());
    paint_b.color(0xff11_2233);
    source_renderer.draw_path(path.as_ref(), paint_b.as_ref());
    paint_b.shader(Some(grad.as_ref()));
    source_renderer.draw_path(path.as_ref(), paint_b.as_ref());

    // Paint C: explicit `shader(None)` clear after `color(red) -> shader(g0) -> color(black)`
    // must remain solid black through deferred replay instead of reinstalling shader 0 (`g0`).
    let mut paint_c = source.make_render_paint();
    paint_c.color(0xffff_0000);
    paint_c.shader(Some(grad.as_ref()));
    paint_c.color(0xff00_0000);
    paint_c.shader(None);
    source_renderer.draw_path(path.as_ref(), paint_c.as_ref());

    let source_bytes = source.bytes().to_vec();

    // Replay the serialized stream through DeferredFactory, then replay the
    // deferred command stream into an immediate RiveRenderPaint-like backend.
    let mut deferred = DeferredFactory::new();
    let mut deferred_renderer = deferred.make_renderer(None);
    let mut ser_hooks = SerializedReplayHooks::default();
    assert!(replay_serialized_commands(
        &source_bytes,
        &mut deferred,
        &mut deferred_renderer,
        &mut ser_hooks
    ));

    let (cmd_bytes, blob_bytes) = {
        let buffer = deferred.buffer.lock().unwrap();
        (
            buffer.command_bytes().to_vec(),
            buffer.blob_bytes().to_vec(),
        )
    };

    let draws = Rc::new(RefCell::new(Vec::new()));
    let mut target_factory = TrackingFactory {
        inner: NullFactory::new(),
        next_shader: 0,
    };
    let mut target_renderer = TrackingRenderer {
        draws: Rc::clone(&draws),
    };
    replay_render_commands(
        &mut target_factory,
        Some(&mut target_renderer),
        &cmd_bytes,
        &blob_bytes,
        &mut ResourceTable::default(),
        &mut ReplayHooks::default(),
    );

    assert_eq!(
        *draws.borrow(),
        vec![
            ActiveSource::Shader(0),
            ActiveSource::Shader(0),
            ActiveSource::Solid(0xff00_0000),
            ActiveSource::Shader(0),
            ActiveSource::Solid(0xff11_2233),
            ActiveSource::Shader(0),
            ActiveSource::Solid(0xff00_0000),
        ],
        "DeferredFactory replay must preserve COLOR overrides, same-shader rebinds, and explicit shader(None) clears"
    );
}
