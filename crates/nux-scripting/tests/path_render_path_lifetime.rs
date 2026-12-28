#![cfg(feature = "luau-host")]

use nux_render_api::{Factory, PersistentFactory, RecordingFactory};
use nux_scripting::{NoopScriptHost, ScriptInstance};
use nux_scripting::vm::ScriptVm;

#[test]
fn dirty_shared_path_rebuild_across_callbacks_in_one_frame_uses_a_fresh_render_path() {
    let vm = ScriptVm::new();
    let mut factory = PersistentFactory::new(RecordingFactory::new());
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();
    let chunk = vm
        .load(
            "same-frame-path-rebuild",
            "local path = Path.new()\n\
               path:moveTo(Vector(0, 0))\n\
               path:lineTo(Vector(10, 0))\n\
               local paint = Paint.new()\n\
               return function(_)\n\
                 return {\n\
                   draw = function(self, renderer)\n\
                     renderer:drawPath(path, paint)\n\
                     path:lineTo(Vector(10, 20))\n\
                     renderer:drawPath(path, paint)\n\
                   end,\n\
                 }\n\
               end",
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let first_table: nux_scripting::luau::Table =
        generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let second_table: nux_scripting::luau::Table =
        generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut first_instance = vm.script_instance_from_table(first_table);
    let mut second_instance = vm.script_instance_from_table(second_table);
    let mut host = NoopScriptHost;
    let mut renderer = factory.borrow().make_renderer();

    first_instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    second_instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();

    let stream = factory.borrow().stream();
    assert!(stream.contains("drawPath path={id=1,"), "{stream}");
    assert!(stream.contains("drawPath path={id=2,"), "{stream}");
    assert!(stream.contains("drawPath path={id=3,"), "{stream}");
}

#[test]
fn same_frame_reset_allocates_fresh_path_and_cross_frame_reset_reuses_backend_path() {
    let vm = ScriptVm::new();
    let mut factory = PersistentFactory::new(RecordingFactory::new());
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();
    let chunk = vm
        .load(
            "path-frame-reuse",
            r#"
            local path = Path.new()
            local paint = Paint.new()
            local step = 0
            return function(_)
                return {
                    draw = function(self, renderer)
                        step += 1
                        if step == 1 then
                            -- Frame 1: draw -> reset -> draw in the SAME frame must allocate two backend paths.
                            path:reset()
                            path:moveTo(Vector(0, 0))
                            path:lineTo(Vector(10, 0))
                            path:lineTo(Vector(10, 10))
                            path:close()
                            renderer:drawPath(path, paint)

                            path:reset()
                            path:moveTo(Vector(20, 20))
                            path:lineTo(Vector(40, 20))
                            path:lineTo(Vector(40, 40))
                            path:close()
                            renderer:drawPath(path, paint)
                        elseif step == 2 then
                            -- Frame 2: reset -> draw on a new frame must reuse id=2 via rewind().
                            path:reset()
                            path:moveTo(Vector(5, 5))
                            path:lineTo(Vector(15, 5))
                            path:lineTo(Vector(15, 25))
                            path:close()
                            renderer:drawPath(path, paint)
                        else
                            -- Frame 3: clean draw first, THEN same-frame reset -> draw must NOT rewind id=2!
                            renderer:drawPath(path, paint)
                            path:reset()
                            path:moveTo(Vector(100, 100))
                            path:lineTo(Vector(120, 100))
                            path:close()
                            renderer:drawPath(path, paint)
                        end
                    end,
                }
            end
            "#,
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let table: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(table);
    let mut host = NoopScriptHost;
    let mut renderer = factory.borrow().make_renderer();

    // Frame 1
    vm.advance_render_frame();
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    // Frame 2
    vm.advance_render_frame();
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    // Frame 3 (clean draw followed by same-frame reset + draw)
    vm.advance_render_frame();
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();

    let stream = factory.borrow().stream();
    let make_empty_count = stream
        .lines()
        .filter(|line| line.starts_with("makeEmptyRenderPath "))
        .count();
    let draws: Vec<&str> = stream
        .lines()
        .filter(|line| line.starts_with("drawPath "))
        .collect();
    assert_eq!(
        make_empty_count, 2,
        "expected exactly 2 backend paths (Frame1 #1 retired into pool, Frame1 #2, Frame3 #2 reuses retired Frame1 #1 without rewinding Frame3 #1), got {make_empty_count}:\n{stream}"
    );
    assert_eq!(draws.len(), 5, "{stream}");
    // Frame 1 draw #1: id=1 (0,0 -> 10,0 -> 10,10)
    assert!(draws[0].contains("path={id=1,"), "{}", draws[0]);
    assert!(draws[0].contains("points=[(0,0),(10,0),(10,10)]"), "{}", draws[0]);
    // Frame 1 draw #2: id=2 (20,20 -> 40,20 -> 40,40)
    assert!(draws[1].contains("path={id=2,"), "{}", draws[1]);
    assert!(draws[1].contains("points=[(20,20),(40,20),(40,40)]"), "{}", draws[1]);
    // Frame 2 draw #1: REUSED id=2 with new geometry (5,5 -> 15,5 -> 15,25)
    assert!(draws[2].contains("path={id=2,"), "{}", draws[2]);
    assert!(draws[2].contains("points=[(5,5),(15,5),(15,25)]"), "{}", draws[2]);
    assert!(!draws[2].contains("(40,40)"), "{}", draws[2]);
    // Frame 3 draw #1 (clean): id=2 (5,5 -> 15,5 -> 15,25)
    assert!(draws[3].contains("path={id=2,"), "{}", draws[3]);
    assert!(draws[3].contains("points=[(5,5),(15,5),(15,25)]"), "{}", draws[3]);
    // Frame 3 draw #2 (same-frame reset after clean draw!): MUST NOT rewind id=2;
    // recycles prior-frame retired id=1 from PathPool with (100,100 -> 120,100)
    assert!(draws[4].contains("path={id=1,"), "{}", draws[4]);
    assert!(draws[4].contains("points=[(100,100),(120,100)]"), "{}", draws[4]);
}

#[test]
fn deferred_session_path_reuse_and_paint_cache_correctness_and_churn() {
    use nux_render_api::{BlendMode, PersistentFactoryContext, StrokeCap, StrokeJoin};
    use nux_renderer::deferred::cmd::{
        command_stream::CommandReader,
        deferred_replayer::{DeferredFrameSink, DeferredReplayer, take_frame},
        deferred_session::{DeferredSession, ReplayCaps},
        render_commands::{RenderCmd, payload_size_of},
        render_replay::RendererOwner,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default, Debug)]
    struct DeferredCmdCounts {
        make_path: usize,
        make_empty_path: usize,
        path_rewind: usize,
        make_paint: usize,
        paint_setters: usize,
        destroy_resource: usize,
        resource_new_version: usize,
        draw_path: usize,
        command_bytes: usize,
        blob_bytes: usize,
    }

    fn count_deferred_commands(commands: &[u8], blobs: &[u8]) -> DeferredCmdCounts {
        let mut counts = DeferredCmdCounts {
            command_bytes: commands.len(),
            blob_bytes: blobs.len(),
            ..DeferredCmdCounts::default()
        };
        let mut reader = CommandReader::new(commands, blobs);
        while let Some(op) = reader.next_u8() {
            let cmd = RenderCmd::from_byte(op).expect("valid RenderCmd opcode");
            match cmd {
                RenderCmd::MakePath => counts.make_path += 1,
                RenderCmd::MakeEmptyPath => counts.make_empty_path += 1,
                RenderCmd::PathRewind => counts.path_rewind += 1,
                RenderCmd::MakePaint => counts.make_paint += 1,
                RenderCmd::PaintStyle
                | RenderCmd::PaintColor
                | RenderCmd::PaintThickness
                | RenderCmd::PaintJoin
                | RenderCmd::PaintCap
                | RenderCmd::PaintStrokePosition
                | RenderCmd::PaintFeather
                | RenderCmd::PaintAdditiveness
                | RenderCmd::PaintBlendMode
                | RenderCmd::PaintShader
                | RenderCmd::PaintShaderTransform => counts.paint_setters += 1,
                RenderCmd::DestroyResource => counts.destroy_resource += 1,
                RenderCmd::ResourceNewVersion => counts.resource_new_version += 1,
                RenderCmd::DrawPath => counts.draw_path += 1,
                _ => {}
            }
            reader.skip(payload_size_of(cmd));
        }
        counts
    }

    struct RecordingSink {
        factory: PersistentFactory<RecordingFactory>,
    }

    impl DeferredFrameSink for RecordingSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory
                .persistent_context()
                .expect("persistent context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            let renderer = self.factory.borrow().make_renderer();
            Some(Rc::new(RefCell::new(Box::new(renderer))))
        }
    }

    // --- 1. Full attribute fidelity + CoW isolation + same-frame eviction safety ---
    let session = DeferredSession::with_caps(ReplayCaps::default());
    let mut factory = PersistentFactory::new(session.clone());
    let vm = ScriptVm::new();
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();
    let chunk = vm
        .load(
            "paint-and-path-fidelity",
            r#"
            local p = Path.new()
            local frame = 0
            return function(_)
                return {
                    draw = function(self, renderer)
                        frame += 1
                        if frame == 1 then
                            -- Same-frame draw -> reset -> draw with distinct cached paints + CoW mutation
                            p:reset()
                            p:moveTo(Vector(0, 0))
                            p:lineTo(Vector(10, 0))
                            p:lineTo(Vector(10, 10))
                            p:close()

                            local a = Paint.with({
                                style = "stroke",
                                color = 0xff112233,
                                thickness = 3.5,
                                join = "round",
                                cap = "square",
                                feather = 2.25,
                                blendMode = "additive",
                            })
                            local b = Paint.with({
                                style = "stroke",
                                color = 0xff112233,
                                thickness = 3.5,
                                join = "round",
                                cap = "square",
                                feather = 2.25,
                                blendMode = "additive",
                            })
                            -- Mutate `a` via CoW: `b` and subsequent `Paint.with` must remain intact!
                            a.color = 0xffff0000
                            a.blendMode = "multiply"
                            a.style = "fill"
                            renderer:drawPath(p, a)

                            p:reset()
                            p:moveTo(Vector(50, 50))
                            p:lineTo(Vector(60, 50))
                            p:close()
                            renderer:drawPath(p, b)
                        elseif frame == 2 then
                            -- Second draw inside the SAME DeferredSession submission (before take_frame):
                            -- must NOT rewind the in-flight path from draw 1!
                            p:reset()
                            p:moveTo(Vector(70, 70))
                            p:lineTo(Vector(80, 70))
                            p:close()
                            local same_sub_hit = Paint.with({
                                style = "stroke",
                                color = 0xff112233,
                                thickness = 3.5,
                                join = "round",
                                cap = "square",
                                feather = 2.25,
                                blendMode = "additive",
                            })
                            renderer:drawPath(p, same_sub_hit)
                        elseif frame == 3 then
                            -- Next submission (after take_frame): cross-frame Path:reset() + resident Paint.with cache HIT!
                            p:reset()
                            p:moveTo(Vector(1, 2))
                            p:lineTo(Vector(3, 4))
                            p:close()
                            local hit = Paint.with({
                                style = "stroke",
                                color = 0xff112233,
                                thickness = 3.5,
                                join = "round",
                                cap = "square",
                                feather = 2.25,
                                blendMode = "additive",
                            })
                            renderer:drawPath(p, hit)
                        else
                            -- Same-frame eviction safety: > 256 unique paints in one frame must all replay exact colors.
                            for i = 1, 300 do
                                local c = 0xff000000 + i
                                renderer:drawPath(p, Paint.with({ style = "fill", color = c }))
                            end
                        end
                    end,
                }
            end
            "#,
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let table: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(table);
    let mut host = NoopScriptHost;

    let mut replayer = DeferredReplayer::default();
    let mut sink = RecordingSink {
        factory: PersistentFactory::new(RecordingFactory::new()),
    };

    // Submission 1: TWO separate call_draw() invocations before take_frame()
    // (no manual advance_render_frame — DeferredSession drives render_frame_id!).
    {
        let mut screen = session.make_screen_renderer(0);
        instance
            .call_draw(&mut factory, screen.as_mut(), &mut host)
            .unwrap();
        instance
            .call_draw(&mut factory, screen.as_mut(), &mut host)
            .unwrap();
    }
    let frame1 = take_frame(&mut factory.borrow_mut());
    let f1_counts = count_deferred_commands(&frame1.commands, &frame1.blobs);
    assert_eq!(f1_counts.make_empty_path, 3, "{f1_counts:?}");
    assert_eq!(f1_counts.path_rewind, 0, "{f1_counts:?}");
    assert_eq!(f1_counts.resource_new_version, 0, "{f1_counts:?}");
    assert_eq!(f1_counts.draw_path, 3, "{f1_counts:?}");
    replayer.replay_frame(&frame1, &mut sink);
    assert_eq!(replayer.dropped_draws(), 0);

    let f1_stream = sink.factory.borrow().stream();
    let f1_draws: Vec<&str> = f1_stream
        .lines()
        .filter(|line| line.starts_with("drawPath "))
        .collect();
    assert_eq!(f1_draws.len(), 3, "{f1_stream}");
    // Draw 0: mutated `a` (CoW detached) with first path (0,0 -> 10,0 -> 10,10)
    assert!(
        f1_draws[0].contains("points=[(0,0),(10,0),(10,10)]")
            && f1_draws[0].contains("style=fill,color=0xffff0000")
            && f1_draws[0].contains(&format!("blendMode={}", BlendMode::Multiply as u8)),
        "{}",
        f1_draws[0]
    );
    // Draw 1: untouched cached `b` with second path (50,50 -> 60,50)
    let expected_cached_paint = format!(
        "style=stroke,color=0xff112233,thickness=3.5,join={},cap={},feather=2.25,blendMode={},shader=0",
        StrokeJoin::Round as u32,
        StrokeCap::Square as u32,
        BlendMode::Additive as u8
    );
    assert!(
        f1_draws[1].contains("points=[(50,50),(60,50)]")
            && f1_draws[1].contains(&expected_cached_paint),
        "expected {expected_cached_paint}, got: {}",
        f1_draws[1]
    );
    // Draw 2: second draw in the same submission (70,70 -> 80,70) without rewinding Draw 1
    assert!(
        f1_draws[2].contains("points=[(70,70),(80,70)]")
            && f1_draws[2].contains(&expected_cached_paint),
        "expected {expected_cached_paint}, got: {}",
        f1_draws[2]
    );

    // Submission 2 (take_frame automatically advanced DeferredSession::render_frame_id):
    // cross-frame Path:reset() must emit PathRewind (0 MakeEmptyPath) and resident Paint.with
    // must hit cache with 0 MakePaint and 0 Paint* setter commands!
    {
        let mut screen = session.make_screen_renderer(0);
        instance
            .call_draw(&mut factory, screen.as_mut(), &mut host)
            .unwrap();
    }
    let frame2 = take_frame(&mut factory.borrow_mut());
    let f2_counts = count_deferred_commands(&frame2.commands, &frame2.blobs);
    assert_eq!(f2_counts.make_empty_path, 0, "{f2_counts:?}");
    assert_eq!(f2_counts.make_path, 0, "{f2_counts:?}");
    assert_eq!(f2_counts.path_rewind, 1, "{f2_counts:?}");
    assert_eq!(f2_counts.make_paint, 0, "{f2_counts:?}");
    assert_eq!(f2_counts.paint_setters, 0, "{f2_counts:?}");
    // The 2 replaced same-frame RenderPaths from Submission 1 were retired into
    // PathCache's cross-frame recycle pool instead of destroyed (0 path & 0 paint destroys).
    assert_eq!(f2_counts.destroy_resource, 0, "{f2_counts:?}");
    assert_eq!(f2_counts.resource_new_version, 0, "{f2_counts:?}");
    assert_eq!(f2_counts.draw_path, 1, "{f2_counts:?}");
    replayer.replay_frame(&frame2, &mut sink);
    assert_eq!(replayer.dropped_draws(), 0);
    let f2_stream = sink.factory.borrow().stream();
    let last_draw = f2_stream
        .lines()
        .rev()
        .find(|line| line.starts_with("drawPath "))
        .expect("frame 2 draw");
    assert!(
        last_draw.contains("points=[(1,2),(3,4)]")
            && last_draw.contains(&expected_cached_paint),
        "frame 2 replay mismatch: {last_draw}"
    );

    // Submission 3: >256 unique paints in one frame (eviction safety — zero same-frame recycle corruption)
    {
        let mut screen = session.make_screen_renderer(0);
        instance
            .call_draw(&mut factory, screen.as_mut(), &mut host)
            .unwrap();
    }
    let frame3 = take_frame(&mut factory.borrow_mut());
    let f3_counts = count_deferred_commands(&frame3.commands, &frame3.blobs);
    assert_eq!(f3_counts.resource_new_version, 0, "{f3_counts:?}");
    assert_eq!(f3_counts.draw_path, 300, "{f3_counts:?}");
    replayer.replay_frame(&frame3, &mut sink);
    assert_eq!(replayer.dropped_draws(), 0);
    let f3_stream = sink.factory.borrow().stream();
    let f3_draws: Vec<&str> = f3_stream
        .lines()
        .filter(|line| line.starts_with("drawPath "))
        .collect();
    assert_eq!(f3_draws.len(), 304, "{f3_stream}");
    for (idx, line) in f3_draws[4..].iter().enumerate() {
        let expected_color = format!("style=fill,color=0x{:08x}", 0xff00_0000u32 + (idx as u32) + 1);
        assert!(
            line.contains(&expected_color),
            "same-frame draw {idx} color corrupted: expected {expected_color}, got {line}"
        );
    }

    // --- 2. Long-running toto-intro R4-style animation loop (60 frames x 54 reset paths + 195 Paint.with) ---
    let session2 = DeferredSession::with_caps(ReplayCaps::default());
    let mut factory2 = PersistentFactory::new(session2.clone());
    let vm2 = ScriptVm::new();
    vm2.install_render_factory(&mut factory2).unwrap();
    vm2.install_rive_globals().unwrap();
    let chunk2 = vm2
        .load(
            "toto-intro-r4-repro",
            r#"
            local paths = {}
            for i = 1, 54 do
                paths[i] = Path.new()
            end
            local frame = 0
            local PALETTE = { 0xffff5a36, 0xffffc857, 0xff4ecdc4, 0xff2b2d42, 0xffffffff, 0x33000000 }
            return function(_)
                return {
                    draw = function(self, renderer)
                        frame += 1
                        -- 54 cross-frame Path:reset() rebuilds
                        for i = 1, 54 do
                            local p = paths[i]
                            p:reset()
                            local x = (frame + i) * 2
                            p:moveTo(Vector(x, 0))
                            p:lineTo(Vector(x + 20, 0))
                            p:lineTo(Vector(x + 20, 20))
                            p:close()
                            -- Repeated palette fill
                            local fill = Paint.with({ style = "fill", color = PALETTE[(i % #PALETTE) + 1] })
                            renderer:drawPath(p, fill)
                            -- Repeated card border stroke
                            local stroke = Paint.with({
                                style = "stroke",
                                thickness = 2,
                                join = "round",
                                cap = "round",
                                color = 0xffffffff,
                            })
                            renderer:drawPath(p, stroke)
                        end
                        -- 48 feathered trails with animating alpha (unique color every frame!)
                        for i = 1, 48 do
                            local alpha = ((frame * 7 + i * 3) % 200) + 20
                            local color = Color.rgba(255, 190, 90, alpha)
                            local trail = Paint.with({ style = "fill", color = color, feather = 12 })
                            renderer:drawPath(paths[(i % 54) + 1], trail)
                        end
                        -- 39 additional animating solid fills (total 54 + 54 + 48 + 39 = 195 Paint.with / frame)
                        for i = 1, 39 do
                            local r = (frame * 5 + i * 4) % 256
                            local g = (frame * 3 + i * 7) % 256
                            local color = Color.rgba(r, g, 200, 255)
                            local pnt = Paint.with({ style = "fill", color = color })
                            renderer:drawPath(paths[(i % 54) + 1], pnt)
                        end
                    end,
                }
            end
            "#,
        )
        .unwrap();
    let generator2: nux_scripting::luau::Function = chunk2.call(()).unwrap();
    let table2: nux_scripting::luau::Table =
        generator2.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance2 = vm2.script_instance_from_table(table2);
    let mut replayer2 = DeferredReplayer::default();
    let mut sink2 = RecordingSink {
        factory: PersistentFactory::new(RecordingFactory::new()),
    };

    let mut steady_make_path = 0usize;
    let mut steady_path_rewind = 0usize;
    let mut steady_make_paint = 0usize;
    let mut steady_paint_setters = 0usize;
    let mut steady_destroy = 0usize;
    let mut steady_cmd_bytes = 0usize;
    let mut steady_blob_bytes = 0usize;
    let mut max_live_paints = 0usize;

    for frame_idx in 0..60usize {
        // No manual vm2.advance_render_frame(): DeferredSession::take_frame() drives it!
        let mut screen = session2.make_screen_renderer(0);
        instance2
            .call_draw(&mut factory2, screen.as_mut(), &mut host)
            .unwrap();
        drop(screen);
        let frame = take_frame(&mut factory2.borrow_mut());
        let counts = count_deferred_commands(&frame.commands, &frame.blobs);
        replayer2.replay_frame(&frame, &mut sink2);
        assert_eq!(replayer2.dropped_draws(), 0);
        let live_paints = replayer2
            .table
            .paints
            .objects
            .iter()
            .filter(|o| o.is_some())
            .count();
        max_live_paints = max_live_paints.max(live_paints);
        if frame_idx >= 10 {
            steady_make_path += counts.make_path + counts.make_empty_path;
            steady_path_rewind += counts.path_rewind;
            steady_make_paint += counts.make_paint;
            steady_paint_setters += counts.paint_setters;
            steady_destroy += counts.destroy_resource;
            steady_cmd_bytes += counts.command_bytes;
            steady_blob_bytes += counts.blob_bytes;
        }
    }

    let steady_frames = 50usize;
    let avg_make_path = steady_make_path as f64 / steady_frames as f64;
    let avg_path_rewind = steady_path_rewind as f64 / steady_frames as f64;
    let avg_make_paint = steady_make_paint as f64 / steady_frames as f64;
    let avg_paint_setters = steady_paint_setters as f64 / steady_frames as f64;
    let avg_destroy = steady_destroy as f64 / steady_frames as f64;
    let avg_cmd_bytes = steady_cmd_bytes as f64 / steady_frames as f64;
    let avg_blob_bytes = steady_blob_bytes as f64 / steady_frames as f64;
    eprintln!(
        "toto-intro R4 repro (50 steady frames): makePath={avg_make_path:.2}/f pathRewind={avg_path_rewind:.2}/f makePaint={avg_make_paint:.2}/f paintSetters={avg_paint_setters:.2}/f destroy={avg_destroy:.2}/f cmdBytes={avg_cmd_bytes:.1}B/f blobBytes={avg_blob_bytes:.1}B/f maxLivePaints={max_live_paints}"
    );

    // Path reuse + repeated-geometry cache: zero MakePath / MakeEmptyPath in
    // steady state, and sliding-window repeated shapes hit PathCache directly
    // (dropping PathRewind from 54/f -> ~1/f and blobBytes by ~96%!).
    assert_eq!(steady_make_path, 0);
    assert!(
        steady_path_rewind <= 54 * steady_frames,
        "expected <= {} steady PathRewind ops, got {steady_path_rewind}",
        54 * steady_frames
    );
    // Paint cache + recycle pool: dramatic reduction in MakePaint & DestroyResource, strictly bounded memory
    assert!(
        avg_make_paint < 1.0,
        "expected steady-state MakePaint < 1/f (was 195/f), got {avg_make_paint:.2}/f"
    );
    assert!(
        avg_destroy < 1.0,
        "expected steady-state DestroyResource < 1/f (was 249/f), got {avg_destroy:.2}/f"
    );
    assert!(
        max_live_paints <= 384,
        "live backend paints must remain strictly bounded (<= 384), got {max_live_paints}"
    );
}

#[test]
fn switching_factory_invalidates_cached_render_path_for_clean_and_reset_draws() {
    use nux_scripting::ScriptingVm as _;
    let mut factory_a = PersistentFactory::new(RecordingFactory::new());
    let mut factory_b = PersistentFactory::new(RecordingFactory::new());
    let vm = ScriptVm::new();
    vm.install_render_factory(&mut factory_a).unwrap();
    vm.install_rive_globals().unwrap();

    let chunk = vm
        .load(
            "factory-switch-path",
            r#"
            local p = Path.new()
            p:moveTo(Vector(0, 0))
            p:lineTo(Vector(10, 0))
            p:close()
            local paint = Paint.with({ style = "fill", color = 0xff112233 })
            local call = 0
            return function(_)
                return {
                    draw = function(self, renderer)
                        call += 1
                        if call == 1 then
                            -- Factory A: initial build
                            renderer:drawPath(p, paint)
                        elseif call == 2 then
                            -- Factory B (clean path!): must allocate fresh path in Factory B
                            renderer:drawPath(p, Paint.with({ style = "fill", color = 0xff112233 }))
                        else
                            -- Factory B (next frame reset): must allocate/rewind in Factory B, never A
                            p:reset()
                            p:moveTo(Vector(5, 5))
                            p:lineTo(Vector(15, 5))
                            p:close()
                            renderer:drawPath(p, Paint.with({ style = "fill", color = 0xff112233 }))
                        end
                    end,
                }
            end
            "#,
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let table: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(table);
    let mut host = NoopScriptHost;

    // Frame 1 on Factory A
    vm.advance_render_frame();
    let mut renderer_a = factory_a.borrow().make_renderer();
    instance
        .call_draw(&mut factory_a, &mut renderer_a, &mut host)
        .unwrap();
    assert_eq!(
        factory_a
            .borrow()
            .stream()
            .lines()
            .filter(|l| l.starts_with("makeEmptyRenderPath "))
            .count(),
        1
    );

    // Switch VM to Factory B (simulating route_to_import_factory across domains)
    vm.route_to_import_factory(&mut factory_b);

    // Frame 2 on Factory B (clean draw): Factory B must create its own RenderPath!
    vm.advance_render_frame();
    let mut renderer_b1 = factory_b.borrow().make_renderer();
    instance
        .call_draw(&mut factory_b, &mut renderer_b1, &mut host)
        .unwrap();
    let b_after_clean = factory_b.borrow().stream();
    assert_eq!(
        b_after_clean
            .lines()
            .filter(|l| l.starts_with("makeEmptyRenderPath "))
            .count(),
        1,
        "Factory B must allocate its own RenderPath on clean redraw after factory switch:\n{b_after_clean}"
    );
    assert!(
        b_after_clean.contains("points=[(0,0),(10,0)]"),
        "{b_after_clean}"
    );

    // Frame 3 on Factory B (cross-frame reset): reuses Factory B's own RenderPath (no new alloc!)
    vm.advance_render_frame();
    let mut renderer_b2 = factory_b.borrow().make_renderer();
    instance
        .call_draw(&mut factory_b, &mut renderer_b2, &mut host)
        .unwrap();
    let b_after_reset = factory_b.borrow().stream();
    assert_eq!(
        b_after_reset
            .lines()
            .filter(|l| l.starts_with("makeEmptyRenderPath "))
            .count(),
        1,
        "Factory B must reuse its own RenderPath across frames:\n{b_after_reset}"
    );
    assert!(
        b_after_reset.contains("points=[(5,5),(15,5)]"),
        "{b_after_reset}"
    );
    // Factory A was untouched after the switch
    assert_eq!(
        factory_a
            .borrow()
            .stream()
            .lines()
            .filter(|l| l.starts_with("drawPath "))
            .count(),
        1
    );
}

#[test]
fn install_render_factory_is_borrow_safe_and_unavailable_frame_id_does_not_rewind() {
    use nux_render_api::{
        ColorInt, FillRule, ImageDecodeError, Mat2D, NullFactory, RawPath, RenderBuffer,
        RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPath, RenderShader,
    };
    use std::any::Any;
    use std::cell::Cell;
    use std::rc::Rc;

    struct CountingRewindPath {
        rewinds: Rc<Cell<usize>>,
    }
    impl RenderPath for CountingRewindPath {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
        fn rewind(&mut self) {
            self.rewinds.set(self.rewinds.get() + 1);
        }
        fn fill_rule(&mut self, _: FillRule) {}
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
        fn add_render_path(&mut self, _: &dyn RenderPath, _: Mat2D) {}
        fn add_render_path_self(&mut self, _: Mat2D) {}
        fn add_raw_path(&mut self, _: nux_render_api::RawPathRef<'_>) {}
    }

    struct FlakyFrameIdFactory {
        inner: NullFactory,
        frame_id: Rc<Cell<Option<u64>>>,
        empty_paths: Rc<Cell<usize>>,
        rewinds: Rc<Cell<usize>>,
    }
    impl Factory for FlakyFrameIdFactory {
        fn render_frame_id(&self) -> Option<u64> {
            self.frame_id.get()
        }
        fn make_render_buffer(
            &mut self,
            kind: RenderBufferType,
            flags: RenderBufferFlags,
            size: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner.make_render_buffer(kind, flags, size)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.empty_paths.set(self.empty_paths.get() + 1);
            Box::new(CountingRewindPath {
                rewinds: Rc::clone(&self.rewinds),
            })
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.inner.decode_image(data)
        }
    }

    let frame_id = Rc::new(Cell::new(Some(5)));
    let empty_paths = Rc::new(Cell::new(0));
    let rewinds = Rc::new(Cell::new(0));
    let mut factory = PersistentFactory::new(FlakyFrameIdFactory {
        inner: NullFactory::new(),
        frame_id: Rc::clone(&frame_id),
        empty_paths: Rc::clone(&empty_paths),
        rewinds: Rc::clone(&rewinds),
    });
    let mut factory_clone = factory.clone();
    let vm = ScriptVm::new();

    // 1. Installing a PersistentFactory while another clone holds `borrow_mut()`
    // must NOT panic on an eager `render_frame_id()` probe.
    {
        let _held = factory.borrow_mut();
        assert_eq!(factory_clone.render_frame_id(), None);
        vm.install_render_factory(&mut factory_clone).unwrap();
    }
    vm.install_rive_globals().unwrap();

    let chunk = vm
        .load(
            "flaky-frame-id",
            r#"
            local p = Path.new()
            local paint = Paint.new()
            local step = 0
            return function(_)
                return {
                    draw = function(self, renderer)
                        step += 1
                        if step == 1 then
                            p:reset()
                            p:moveTo(Vector(1, 0))
                            p:lineTo(Vector(11, 0))
                            p:close()
                            renderer:drawPath(p, paint)
                        elseif step == 2 then
                            -- Clean draw while frame ID is unavailable (e.g. advanced from 5 -> 6 while borrowed)
                            renderer:drawPath(p, paint)
                        else
                            -- Dirty reset + draw: must NOT rewind when recovering from uncertain clean draw
                            p:reset()
                            p:moveTo(Vector(step, 0))
                            p:lineTo(Vector(step + 10, 0))
                            p:close()
                            renderer:drawPath(p, paint)
                        end
                    end,
                }
            end
            "#,
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let table: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(table);
    let mut host = NoopScriptHost;
    let mut renderer = nux_render_api::NullRenderer;

    // Draw 1 at factory frame 5
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    assert_eq!(empty_paths.get(), 1);
    assert_eq!(rewinds.get(), 0);

    // Draw 2 (clean draw!) while factory frame ID is temporarily unavailable (`None`):
    // e.g. submission actually advanced 5 -> 6 while the frame ID was unavailable.
    // Records uncertain (`None`) on the path instead of stale frame 5!
    frame_id.set(None);
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    assert_eq!(empty_paths.get(), 1);
    assert_eq!(rewinds.get(), 0);

    // Draw 3 after frame ID recovers at frame 6:
    // Because Draw 2 drew the clean path during an uncertain observation (`None`),
    // resetting in frame 6 MUST allocate a fresh path instead of rewinding the
    // path drawn in Draw 2!
    frame_id.set(Some(6));
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    assert_eq!(empty_paths.get(), 2);
    assert_eq!(rewinds.get(), 0);

    // Draw 4 once submission cleanly advances 6 -> 7: confirmed cross-frame rewind!
    frame_id.set(Some(7));
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    assert_eq!(empty_paths.get(), 2);
    assert_eq!(rewinds.get(), 1);
}

#[test]
fn deferred_session_borrowed_factory_keeps_paint_constructors_inside_script_error_boundary() {
    use nux_renderer::deferred::cmd::deferred_session::{DeferredSession, ReplayCaps};

    let session = DeferredSession::with_caps(ReplayCaps::default());
    let mut factory = PersistentFactory::new(session.clone());
    let vm = ScriptVm::new();
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();
    vm.eval::<()>("existing = Paint.with({ color = 0xff112233 })")
        .unwrap();

    // Mutably borrow DeferredSession's internal factory RefCell so
    // `DeferredSession::render_frame_id()` and `make_render_paint()` see a
    // borrow conflict — `pcall` must catch cleanly and never corrupt Lua results.
    {
        let _held = session.factory.borrow_mut();
        let (ok_new, ty_new, ok_with_hit, ok_with_miss, ok_copy): (
            bool,
            String,
            bool,
            bool,
            bool,
        ) = vm
            .eval(
                r#"
                local ok1, r1 = pcall(Paint.new)
                local ok2 = pcall(Paint.with, { color = 0xff112233 })
                local ok3 = pcall(Paint.with, { color = 0xff445566 })
                local ok4 = pcall(function() return existing:copy() end)
                return ok1, type(r1), ok2, ok3, ok4
                "#,
            )
            .unwrap();
        assert!(!ok_new, "Paint.new must fail cleanly under factory RefCell borrow");
        assert_eq!(ty_new, "string");
        assert!(ok_with_hit, "cached Paint.with hit stays safe when frame ID is uncertain");
        assert!(!ok_with_miss, "uncached Paint.with miss must fail cleanly under factory borrow");
        assert!(!ok_copy, "paint:copy must fail cleanly under factory borrow");
    }

    // VM remains healthy after borrow clears.
    let color: u32 = vm
        .eval("local p = Paint.with({ color = 0xff778899 }); return p.color")
        .unwrap();
    assert_eq!(color, 0xff77_8899);
}

#[test]
fn failed_factory_switch_rebuild_preserves_path_geometry_on_retry() {
    use nux_scripting::ScriptingVm as _;

    let mut factory_a = PersistentFactory::new(RecordingFactory::new());
    let mut factory_b = PersistentFactory::new(RecordingFactory::new());
    let vm = ScriptVm::new();
    vm.install_render_factory(&mut factory_a).unwrap();
    vm.install_rive_globals().unwrap();

    let chunk = vm
        .load(
            "failed-factory-switch-retry",
            r#"
            local p = Path.new()
            p:moveTo(Vector(0, 0))
            p:lineTo(Vector(10, 0))
            p:lineTo(Vector(10, 10))
            p:close()
            last_clip_ok = nil
            return function(_)
                return {
                    draw = function(self, renderer)
                        last_clip_ok = pcall(function()
                            renderer:clipPath(p)
                        end)
                    end,
                }
            end
            "#,
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let table: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(table);
    let mut host = NoopScriptHost;

    // Draw 1 on Factory A: builds clean path with triangle geometry.
    let mut renderer_a = factory_a.borrow().make_renderer();
    instance
        .call_draw(&mut factory_a, &mut renderer_a, &mut host)
        .unwrap();
    assert!(vm.eval::<bool>("return last_clip_ok").unwrap());

    // Switch to Factory B, then simulate a temporary borrow conflict on Factory B
    // so `make_empty_render_path()` unwinds during the clean path's factory-switch rebuild.
    vm.route_to_import_factory(&mut factory_b);
    let mut renderer_b = factory_b.borrow().make_renderer();
    {
        let _held = factory_b.borrow_mut();
        let mut factory_b_clone = factory_b.clone();
        instance
            .call_draw(&mut factory_b_clone, &mut renderer_b, &mut host)
            .unwrap();
        assert!(
            !vm.eval::<bool>("return last_clip_ok").unwrap(),
            "expected borrow conflict error during factory switch"
        );
    }

    // Retry on Factory B after borrow clears: MUST restore full triangle geometry + clockwise fill rule!
    instance
        .call_draw(&mut factory_b, &mut renderer_b, &mut host)
        .unwrap();
    assert!(vm.eval::<bool>("return last_clip_ok").unwrap());
    let b_stream = factory_b.borrow().stream();
    assert!(
        b_stream.contains("points=[(0,0),(10,0),(10,10)]"),
        "retry after failed factory-switch rebuild lost path geometry:\n{b_stream}"
    );
    assert!(
        b_stream.contains(&format!("fillRule={}", nux_render_api::FillRule::Clockwise as u32)),
        "retry after failed factory-switch rebuild lost clockwise fill rule:\n{b_stream}"
    );
}

#[test]
fn same_frame_reset_burst_per_frame_path_new_and_uncached_paint_recycling_stay_bounded_and_exact() {
    use nux_render_api::{FillRule, PersistentFactoryContext};
    use nux_renderer::deferred::cmd::{
        command_stream::CommandReader,
        deferred_replayer::{DeferredFrameSink, DeferredReplayer, take_frame},
        deferred_session::{DeferredSession, ReplayCaps},
        render_commands::{RenderCmd, payload_size_of},
        render_replay::RendererOwner,
    };
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Instant;

    #[derive(Default, Debug)]
    struct Counts {
        make_empty_path: usize,
        path_rewind: usize,
        path_add_raw: usize,
        make_paint: usize,
        destroy_resource: usize,
        draw_path: usize,
    }

    fn count_cmds(commands: &[u8], blobs: &[u8]) -> Counts {
        let mut counts = Counts::default();
        let mut reader = CommandReader::new(commands, blobs);
        while let Some(op) = reader.next_u8() {
            let cmd = RenderCmd::from_byte(op).expect("valid RenderCmd opcode");
            match cmd {
                RenderCmd::MakeEmptyPath => counts.make_empty_path += 1,
                RenderCmd::PathRewind => counts.path_rewind += 1,
                RenderCmd::PathAddRawPath => counts.path_add_raw += 1,
                RenderCmd::MakePaint => counts.make_paint += 1,
                RenderCmd::DestroyResource => counts.destroy_resource += 1,
                RenderCmd::DrawPath => counts.draw_path += 1,
                _ => {}
            }
            reader.skip(payload_size_of(cmd));
        }
        counts
    }

    struct RecordingSink {
        factory: PersistentFactory<RecordingFactory>,
    }
    impl DeferredFrameSink for RecordingSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().expect("persistent context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            let renderer = self.factory.borrow().make_renderer();
            Some(Rc::new(RefCell::new(Box::new(renderer))))
        }
    }

    // --- Part A: Same-frame Path:reset() burst (100 distinct shapes/frame on 1 scratch Path) ---
    let session_a = DeferredSession::with_caps(ReplayCaps::default());
    let mut factory_a = PersistentFactory::new(session_a.clone());
    let mut replayer_a = DeferredReplayer::default();
    let mut sink_a = RecordingSink {
        factory: PersistentFactory::new(RecordingFactory::new()),
    };
    {
        let vm = ScriptVm::new();
        vm.install_render_factory(&mut factory_a).unwrap();
        vm.install_rive_globals().unwrap();
        let chunk = vm
            .load(
                "same-frame-reset-burst",
                r#"
                local scratch = Path.new()
                local paint = Paint.with({ style = "fill", color = 0xff336699 })
                local frame = 0
                return function(_)
                    return {
                        draw = function(self, renderer)
                            frame += 1
                            for i = 1, 100 do
                                scratch:reset()
                                local x = frame * 1000 + i
                                scratch:moveTo(Vector(x, 0))
                                scratch:lineTo(Vector(x + 10, 0))
                                scratch:lineTo(Vector(x + 10, 10))
                                scratch:close()
                                renderer:drawPath(scratch, paint)
                            end
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
        let tbl: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
        let mut instance = vm.script_instance_from_table(tbl);
        let mut host = NoopScriptHost;

        let t0 = Instant::now();
        let mut steady_make_path = 0usize;
        let mut steady_destroy = 0usize;
        for f in 0..20usize {
            let mut screen = session_a.make_screen_renderer(0);
            instance
                .call_draw(&mut factory_a, screen.as_mut(), &mut host)
                .unwrap();
            drop(screen);
            let frame = take_frame(&mut factory_a.borrow_mut());
            let counts = count_cmds(&frame.commands, &frame.blobs);
            replayer_a.replay_frame(&frame, &mut sink_a);
            assert_eq!(replayer_a.dropped_draws(), 0);
            assert_eq!(counts.draw_path, 100);
            if f == 0 {
                assert_eq!(counts.make_empty_path, 100);
            } else {
                steady_make_path += counts.make_empty_path;
                steady_destroy += counts.destroy_resource;
            }
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "same-frame reset burst (100/f x 20f): steady makeEmptyPath={steady_make_path}, steady destroy={steady_destroy}, wall={elapsed_ms:.2}ms"
        );
        assert_eq!(steady_make_path, 0, "same-frame reset burst must allocate 0 paths in steady state");
        assert_eq!(steady_destroy, 0, "same-frame reset burst must destroy 0 paths in steady state");

        // Verify exact last-frame geometry + Clockwise fill rule for all 100 draws (no same-frame corruption!)
        let stream = sink_a.factory.borrow().stream();
        let draws: Vec<&str> = stream
            .lines()
            .filter(|l| l.starts_with("drawPath "))
            .collect();
        assert_eq!(draws.len(), 2000);
        let cw = format!("fillRule={}", FillRule::Clockwise as u32);
        for i in 1..=100usize {
            let line = draws[1900 + (i - 1)];
            let x = 20 * 1000 + i;
            let expected_pt = format!("points=[({x},0),({},0),({},10)]", x + 10, x + 10);
            assert!(
                line.contains(&expected_pt) && line.contains(&cw),
                "draw {i} geometry/winding mismatch: expected {expected_pt} + {cw}, got {line}"
            );
        }
    }
    // Drop ScriptVm + drain pending destroys -> 0 live paths & 0 live paints in DeferredReplayer!
    let pending_a = factory_a.borrow_mut().take_pending_destroys();
    replayer_a.replay_destroys(&pending_a.commands, &pending_a.ore_commands);
    assert_eq!(
        replayer_a.table.paths.objects.iter().filter(|o| o.is_some()).count(),
        0,
        "all pooled RenderPaths must be released on VM drop"
    );
    assert_eq!(
        replayer_a.table.paints.objects.iter().filter(|o| o.is_some()).count(),
        0,
        "all cached RenderPaints must be released on VM drop"
    );

    // --- Part B: Per-frame Path.new() + repeated static Path.new() + Paint.new() / gradient Paint.with() / Paint:copy() ---
    let session_b = DeferredSession::with_caps(ReplayCaps::default());
    let mut factory_b = PersistentFactory::new(session_b.clone());
    let mut replayer_b = DeferredReplayer::default();
    let mut sink_b = RecordingSink {
        factory: PersistentFactory::new(RecordingFactory::new()),
    };
    {
        let vm = ScriptVm::new();
        vm.install_render_factory(&mut factory_b).unwrap();
        vm.install_rive_globals().unwrap();
        let chunk = vm
            .load(
                "per-frame-path-new-and-paint-recycle",
                r#"
                local grad = Gradient.linear(Vector(0, 0), Vector(40, 0), {
                    { position = 0, color = 0xffff5500 },
                    { position = 1, color = 0xff0055ff },
                })
                local base_stroke = Paint.with({ style = "stroke", thickness = 2.5, color = 0xff00ff88 })
                local frame = 0
                return function(_)
                    return {
                        draw = function(self, renderer)
                            frame += 1
                            -- 20 repeated static shapes built via Path.new() every frame:
                            -- admitted to PathCache after 2nd frame -> 0 MakeEmptyPath, 0 PathRewind, 0 PathAddRawPath!
                            for s = 1, 20 do
                                local sp = Path.new()
                                sp:moveTo(Vector(0, s))
                                sp:lineTo(Vector(25, s))
                                sp:lineTo(Vector(25, s + 12))
                                sp:close()
                                local p_grad = Paint.with({ style = "fill", gradient = grad })
                                renderer:drawPath(sp, p_grad)
                            end
                            -- 150 animating Path.new() shapes + Paint.new() / Paint:copy() every frame:
                            for i = 1, 150 do
                                local p = Path.new()
                                local x = frame * 500 + i
                                p:moveTo(Vector(x, 0))
                                p:lineTo(Vector(x + 8, 4))
                                p:lineTo(Vector(x, 8))
                                p:close()
                                if i <= 20 then
                                    local pn = Paint.new()
                                    pn.color = 0xff110000 + i
                                    renderer:drawPath(p, pn)
                                elseif i <= 40 then
                                    local pc = base_stroke:copy({ color = 0xff220000 + i })
                                    renderer:drawPath(p, pc)
                                else
                                    local pf = Paint.with({ style = "fill", color = 0xff334455 })
                                    renderer:drawPath(p, pf)
                                end
                            end
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
        let tbl: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
        let mut instance = vm.script_instance_from_table(tbl);
        let mut host = NoopScriptHost;

        let t0 = Instant::now();
        let mut steady_make_path = 0usize;
        let mut steady_path_rewind = 0usize;
        let mut steady_path_add_raw = 0usize;
        let mut steady_make_paint = 0usize;
        let mut steady_destroy = 0usize;
        let mut max_live_paths = 0usize;
        let mut max_live_paints = 0usize;

        for f in 0..25usize {
            let mut screen = session_b.make_screen_renderer(0);
            instance
                .call_draw(&mut factory_b, screen.as_mut(), &mut host)
                .unwrap();
            drop(screen);
            let frame = take_frame(&mut factory_b.borrow_mut());
            let counts = count_cmds(&frame.commands, &frame.blobs);
            replayer_b.replay_frame(&frame, &mut sink_b);
            assert_eq!(replayer_b.dropped_draws(), 0);
            assert_eq!(counts.draw_path, 170);
            // Collect dead temporary Path/Paint userdata between frames (simulating incremental GC).
            vm.lua().gc_collect().unwrap();

            let live_paths = replayer_b.table.paths.objects.iter().filter(|o| o.is_some()).count();
            let live_paints = replayer_b.table.paints.objects.iter().filter(|o| o.is_some()).count();
            max_live_paths = max_live_paths.max(live_paths);
            max_live_paints = max_live_paints.max(live_paints);

            if f >= 5 {
                steady_make_path += counts.make_empty_path;
                steady_path_rewind += counts.path_rewind;
                steady_path_add_raw += counts.path_add_raw;
                steady_make_paint += counts.make_paint;
                steady_destroy += counts.destroy_resource;
            }
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let steady_frames = 20usize;
        eprintln!(
            "per-frame Path.new()+Paint.new()/grad/copy (170 draws/f x 20 steady f): makeEmptyPath={:.2}/f pathRewind={:.2}/f pathAddRaw={:.2}/f makePaint={:.2}/f destroy={:.2}/f maxLivePaths={max_live_paths} maxLivePaints={max_live_paints} wall={elapsed_ms:.2}ms",
            steady_make_path as f64 / steady_frames as f64,
            steady_path_rewind as f64 / steady_frames as f64,
            steady_path_add_raw as f64 / steady_frames as f64,
            steady_make_paint as f64 / steady_frames as f64,
            steady_destroy as f64 / steady_frames as f64,
        );

        assert_eq!(steady_make_path, 0, "per-frame Path.new() must hit pool/cache with 0 steady MakeEmptyPath");
        // Static 20 paths hit PathCache directly -> ONLY the 150 animating paths emit PathRewind / PathAddRawPath!
        assert_eq!(
            steady_path_rewind,
            150 * steady_frames,
            "static 20 Path.new() shapes must hit PathCache with 0 PathRewind"
        );
        assert_eq!(
            steady_path_add_raw,
            150 * steady_frames,
            "static 20 Path.new() shapes must hit PathCache with 0 PathAddRawPath"
        );
        assert_eq!(
            steady_make_paint, 0,
            "per-frame Paint.new(), gradient Paint.with(), and Paint:copy() must recycle with 0 steady MakePaint"
        );
        assert_eq!(steady_destroy, 0, "steady state must emit 0 DestroyResource");
        assert!(max_live_paths <= 640, "live paths must stay bounded, got {max_live_paths}");
        assert!(max_live_paints <= 384, "live paints must stay bounded, got {max_live_paints}");

        // Verify exact gradient, solid Paint.new(), and stroked Paint:copy() replay fidelity on final frame!
        let stream = sink_b.factory.borrow().stream();
        let draws: Vec<&str> = stream
            .lines()
            .filter(|l| l.starts_with("drawPath "))
            .collect();
        let last_frame_draws = &draws[draws.len() - 170..];
        // Draw 0: static shape s=1 with gradient shader (shader != 0)
        assert!(
            last_frame_draws[0].contains("points=[(0,1),(25,1),(25,13)]")
                && last_frame_draws[0].contains("style=fill")
                && !last_frame_draws[0].contains("shader=0"),
            "gradient paint replay mismatch: {}",
            last_frame_draws[0]
        );
        // Draw 20: Paint.new() mutated to solid color 0xff110001 with shader=0 (gradient cleared!)
        assert!(
            last_frame_draws[20].contains("style=fill,color=0xff110001")
                && last_frame_draws[20].contains("shader=0"),
            "recycled Paint.new() replay mismatch: {}",
            last_frame_draws[20]
        );
        // Draw 40: base_stroke:copy({ color = 0xff220015 }) preserves stroke + thickness=2.5 + shader=0
        assert!(
            last_frame_draws[40].contains("style=stroke,color=0xff220015,thickness=2.5")
                && last_frame_draws[40].contains("shader=0"),
            "recycled Paint:copy() replay mismatch: {}",
            last_frame_draws[40]
        );
    }

    // Drop ScriptVm + drain pending destroys -> 0 live paths & 0 live paints!
    let pending_b = factory_b.borrow_mut().take_pending_destroys();
    replayer_b.replay_destroys(&pending_b.commands, &pending_b.ore_commands);
    assert_eq!(
        replayer_b.table.paths.objects.iter().filter(|o| o.is_some()).count(),
        0,
        "0 live paths must remain after ScriptVm drop"
    );
    assert_eq!(
        replayer_b.table.paints.objects.iter().filter(|o| o.is_some()).count(),
        0,
        "0 live paints must remain after ScriptVm drop"
    );
}

#[test]
fn recycled_gradient_paint_and_solid_copy_preserve_native_shader_and_color_semantics() {
    use nux_render_api::{
        BlendMode, ColorInt, Factory as RenderFactory, FillRule, ImageDecodeError, ImageSampler,
        Mat2D, PersistentFactoryContext, RawPath as RenderRawPath, RawPathRef, RenderBuffer,
        RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPaintStyle,
        RenderPath, RenderShader, Renderer as RenderRenderer, StrokeCap, StrokeJoin,
    };
    use nux_renderer::deferred::cmd::{
        deferred_replayer::{DeferredFrameSink, DeferredReplayer, take_frame},
        deferred_session::{DeferredSession, ReplayCaps},
        render_replay::RendererOwner,
    };
    use std::any::Any;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct NativeDrawSnapshot {
        color: ColorInt,
        shader_id: Option<u64>,
    }

    struct NativeShader(u64);
    impl RenderShader for NativeShader {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn shader_identity(&self) -> usize {
            self.0 as usize
        }
        fn retain_shader(&self) -> Rc<dyn RenderShader> {
            Rc::new(NativeShader(self.0))
        }
    }

    /// Simulates native `RiveRenderPaint` semantics where `color(c)` clears
    /// any active shader and `shader(...)` resets simple color to opaque black.
    struct NativePaint {
        color: ColorInt,
        shader_id: Option<u64>,
    }
    impl RenderPaint for NativePaint {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn style(&mut self, _v: RenderPaintStyle) {}
        fn color(&mut self, v: ColorInt) {
            self.color = v;
            self.shader_id = None;
        }
        fn thickness(&mut self, _v: f32) {}
        fn join(&mut self, _v: StrokeJoin) {}
        fn cap(&mut self, _v: StrokeCap) {}
        fn feather(&mut self, _v: f32) {}
        fn additiveness(&mut self, _v: f32) {}
        fn blend_mode(&mut self, _v: BlendMode) {}
        fn shader(&mut self, shader: Option<&dyn RenderShader>) {
            self.shader_id = shader
                .and_then(|s| s.as_any().downcast_ref::<NativeShader>())
                .map(|s| s.0);
            self.color = 0xff00_0000;
        }
        fn shader_transform(&mut self, _t: Mat2D) {}
        fn invalidate_stroke(&mut self) {}
    }

    struct NativePath;
    impl RenderPath for NativePath {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
        fn rewind(&mut self) {}
        fn fill_rule(&mut self, _v: FillRule) {}
        fn add_render_path(&mut self, _p: &dyn RenderPath, _t: Mat2D) {}
        fn add_render_path_self(&mut self, _t: Mat2D) {}
        fn add_raw_path(&mut self, _p: RawPathRef<'_>) {}
        fn move_to(&mut self, _x: f32, _y: f32) {}
        fn line_to(&mut self, _x: f32, _y: f32) {}
        fn cubic_to(&mut self, _ox: f32, _oy: f32, _ix: f32, _iy: f32, _x: f32, _y: f32) {}
        fn close(&mut self) {}
    }

    struct NativeFactory {
        next_shader_id: u64,
        inner: nux_render_api::NullFactory,
    }
    impl RenderFactory for NativeFactory {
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
            _sx: f32,
            _sy: f32,
            _ex: f32,
            _ey: f32,
            _c: &[ColorInt],
            _st: &[f32],
        ) -> Box<dyn RenderShader> {
            self.next_shader_id += 1;
            Box::new(NativeShader(self.next_shader_id))
        }
        fn make_radial_gradient(
            &mut self,
            _cx: f32,
            _cy: f32,
            _r: f32,
            _c: &[ColorInt],
            _st: &[f32],
        ) -> Box<dyn RenderShader> {
            self.next_shader_id += 1;
            Box::new(NativeShader(self.next_shader_id))
        }
        fn make_render_path(&mut self, _p: RenderRawPath, _fr: FillRule) -> Box<dyn RenderPath> {
            Box::new(NativePath)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            Box::new(NativePath)
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            Box::new(NativePaint {
                color: 0xff00_0000,
                shader_id: None,
            })
        }
        fn decode_image(&mut self, b: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.inner.decode_image(b)
        }
    }

    struct NativeRenderer {
        draws: Rc<RefCell<Vec<NativeDrawSnapshot>>>,
    }
    impl RenderRenderer for NativeRenderer {
        fn save(&mut self) {}
        fn restore(&mut self) {}
        fn transform(&mut self, _t: Mat2D) {}
        fn draw_path(&mut self, _p: &dyn RenderPath, paint: &dyn RenderPaint) {
            let np = paint
                .as_any()
                .downcast_ref::<NativePaint>()
                .expect("NativePaint");
            self.draws.borrow_mut().push(NativeDrawSnapshot {
                color: np.color,
                shader_id: np.shader_id,
            });
        }
        fn clip_path(&mut self, _p: &dyn RenderPath) {}
        fn modulate_opacity(&mut self, _o: f32) {}
        fn draw_image(
            &mut self,
            _i: Option<&dyn RenderImage>,
            _s: ImageSampler,
            _b: BlendMode,
            _o: f32,
        ) {
        }
        fn draw_image_mesh(
            &mut self,
            _i: Option<&dyn RenderImage>,
            _s: ImageSampler,
            _v: Option<&dyn RenderBuffer>,
            _u: Option<&dyn RenderBuffer>,
            _idx: Option<&dyn RenderBuffer>,
            _vc: u32,
            _ic: u32,
            _b: BlendMode,
            _o: f32,
        ) {
        }
    }

    struct NativeSink {
        factory: PersistentFactory<NativeFactory>,
        draws: Rc<RefCell<Vec<NativeDrawSnapshot>>>,
    }
    impl DeferredFrameSink for NativeSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().expect("persistent context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NativeRenderer {
                draws: Rc::clone(&self.draws),
            }))))
        }
    }

    let session = DeferredSession::with_caps(ReplayCaps::default());
    let mut factory = PersistentFactory::new(session.clone());
    let mut replayer = DeferredReplayer::default();
    let draws = Rc::new(RefCell::new(Vec::new()));
    let mut sink = NativeSink {
        factory: PersistentFactory::new(NativeFactory {
            next_shader_id: 0,
            inner: nux_render_api::NullFactory::new(),
        }),
        draws: Rc::clone(&draws),
    };

    let vm = ScriptVm::new();
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();
    let chunk = vm
        .load(
            "native-paint-recycle-parity",
            r#"
            local grad = Gradient.linear(Vector(0, 0), Vector(10, 0), {
                { position = 0, color = 0xffff0000 },
                { position = 1, color = 0xff0000ff },
            })
            local red_solid = Paint.with({ color = 0xffff1122 })
            local grad_base = Paint.with({ color = 0xff223344, gradient = grad })
            local tri = Path.new()
            tri:moveTo(Vector(0, 0))
            tri:lineTo(Vector(10, 0))
            tri:lineTo(Vector(0, 10))
            tri:close()
            local frame = 0
            return function(_)
                return {
                    draw = function(self, renderer)
                        frame += 1
                        -- 1. Recycled Paint.with with SAME shader + changing color before gradient:
                        --    DeferredRenderPaint must NOT elide shader(Some(grad)) after color()!
                        local p_grad_same = Paint.with({
                            color = 0xff100000 + frame,
                            gradient = grad,
                        })
                        renderer:drawPath(tri, p_grad_same)

                        -- 2. Recycled Paint.with where prior frame set p.color = ... AFTER gradient:
                        local p_shadowed = Paint.with({ gradient = grad })
                        if frame == 1 then
                            p_shadowed.color = 0xffaa00bb
                        end
                        renderer:drawPath(tri, p_shadowed)

                        -- 3. Recycled grad_base:copy() with same gradient:
                        local p_grad_copy = grad_base:copy()
                        renderer:drawPath(tri, p_grad_copy)

                        -- 4. Fresh (frame 1) vs recycled (frames 2..5) unmodified solid copy:
                        --    BOTH must preserve 0xffff1122 with shader == None!
                        local p_solid_copy = red_solid:copy()
                        renderer:drawPath(tri, p_solid_copy)

                        -- 5. Reassigning the SAME gradient after setting `p.color` (frame 1),
                        --    then recycling into `Paint.with({ gradient = grad })` (frames 2..5):
                        --    BOTH direct reassignment and recycled draw must keep shader active!
                        local p_reassigned = Paint.with({ gradient = grad })
                        if frame == 1 then
                            p_reassigned.color = 0xff000000
                            p_reassigned.gradient = grad
                        end
                        renderer:drawPath(tri, p_reassigned)
                    end,
                }
            end
            "#,
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let tbl: nux_scripting::luau::Table = generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(tbl);
    let mut host = NoopScriptHost;

    for f in 0..5usize {
        let mut screen = session.make_screen_renderer(0);
        instance
            .call_draw(&mut factory, screen.as_mut(), &mut host)
            .unwrap();
        drop(screen);
        let frame = take_frame(&mut factory.borrow_mut());
        replayer.replay_frame(&frame, &mut sink);
        factory.borrow_mut().reset_frame();
        vm.lua().gc_collect().unwrap();

        let all = draws.borrow();
        let slice = &all[f * 5..(f + 1) * 5];
        assert_eq!(
            slice[0].shader_id,
            Some(1),
            "frame {f}: recycled Paint.with with same gradient must keep shader active"
        );
        if f == 0 {
            assert_eq!(
                slice[1],
                NativeDrawSnapshot {
                    color: 0xffaa_00bb,
                    shader_id: None,
                },
                "frame 0: p.color after gradient overrides to solid color"
            );
        } else {
            assert_eq!(
                slice[1].shader_id,
                Some(1),
                "frame {f}: recycling a color-shadowed gradient paint must reinstall shader"
            );
        }
        assert_eq!(
            slice[2].shader_id,
            Some(1),
            "frame {f}: recycled gradient Paint:copy() must keep shader active"
        );
        assert_eq!(
            slice[3],
            NativeDrawSnapshot {
                color: 0xffff_1122,
                shader_id: None,
            },
            "frame {f}: fresh and recycled unmodified solid Paint:copy() must preserve 0xffff1122 identically"
        );
        assert_eq!(
            slice[4].shader_id,
            Some(1),
            "frame {f}: reassigning same gradient after color write (and later recycling) must keep shader active"
        );
    }
}
mod support;
use support::ScriptVmSourceTestExt as _;
