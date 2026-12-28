//! renderer/src/deferred_cmd.cpp at e949498e.
use super::{
    command_stream::{CommandReader, WirePod},
    image_decode_pool::{
        BatchDecodeDescriptor, BatchImagePredecoder, PredecodeSnapshot, TakePredecoded,
        has_background_decode_workers, is_ktx2_bytes, prepare_inline_decoded_budget,
    },
    render_commands::*,
    render_handle::*,
    render_replay::*,
};
use nux_render_api::*;
use std::{cell::RefCell, rc::Rc};

pub fn sniff_image_size(data: &[u8]) -> Option<(u32, u32)> {
    let n = data.len();
    let be32 = |i| u32::from_be_bytes(data[i..i + 4].try_into().unwrap());
    if n >= 24 && data[..4] == [0x89, b'P', b'N', b'G'] {
        return Some((be32(16), be32(20)));
    }
    if n >= 10 && data[..3] == *b"GIF" {
        return Some((
            u32::from(u16::from_le_bytes([data[6], data[7]])),
            u32::from(u16::from_le_bytes([data[8], data[9]])),
        ));
    }
    if n >= 30 && data[..4] == *b"RIFF" && data[8..12] == *b"WEBP" {
        if data[12..16] == *b"VP8 " {
            return Some((
                (u32::from(data[26]) | (u32::from(data[27]) << 8)) & 0x3fff,
                (u32::from(data[28]) | (u32::from(data[29]) << 8)) & 0x3fff,
            ));
        }
        if data[12..16] == *b"VP8L" {
            let bits = u32::from_le_bytes(data[21..25].try_into().unwrap());
            return Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1));
        }
        if data[12..16] == *b"VP8X" {
            return Some((
                (u32::from(data[24]) | (u32::from(data[25]) << 8) | (u32::from(data[26]) << 16))
                    + 1,
                (u32::from(data[27]) | (u32::from(data[28]) << 8) | (u32::from(data[29]) << 16))
                    + 1,
            ));
        }
    }
    if n >= 4 && data[..2] == [0xff, 0xd8] {
        let mut i = 2;
        while i + 9 < n {
            if data[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
                return Some((
                    (u32::from(data[i + 7]) << 8) | u32::from(data[i + 8]),
                    (u32::from(data[i + 5]) << 8) | u32::from(data[i + 6]),
                ));
            }
            let segment = (usize::from(data[i + 2]) << 8) | usize::from(data[i + 3]);
            i += 2 + segment;
        }
    }
    None
}
fn fill_rule(value: u8) -> FillRule {
    match value {
        0 => FillRule::NonZero,
        1 => FillRule::EvenOdd,
        2 => FillRule::Clockwise,
        _ => panic!("invalid recorded fill rule"),
    }
}
fn style(value: u8) -> RenderPaintStyle {
    match value {
        0 => RenderPaintStyle::Stroke,
        1 => RenderPaintStyle::Fill,
        _ => panic!("invalid recorded paint style"),
    }
}
fn join(value: u8) -> StrokeJoin {
    match value {
        0 => StrokeJoin::Miter,
        1 => StrokeJoin::Round,
        2 => StrokeJoin::Bevel,
        _ => panic!("invalid recorded join"),
    }
}
fn cap(value: u8) -> StrokeCap {
    match value {
        0 => StrokeCap::Butt,
        1 => StrokeCap::Round,
        2 => StrokeCap::Square,
        _ => panic!("invalid recorded cap"),
    }
}
fn stroke_position(value: u8) -> StrokePosition {
    match value {
        0 => StrokePosition::Inside,
        1 => StrokePosition::Center,
        2 => StrokePosition::Outside,
        _ => panic!("invalid recorded stroke position"),
    }
}
fn blend(value: u8) -> BlendMode {
    match value {
        3 => BlendMode::SrcOver,
        12 => BlendMode::Additive,
        14 => BlendMode::Screen,
        15 => BlendMode::Overlay,
        16 => BlendMode::Darken,
        17 => BlendMode::Lighten,
        18 => BlendMode::ColorDodge,
        19 => BlendMode::ColorBurn,
        20 => BlendMode::HardLight,
        21 => BlendMode::SoftLight,
        22 => BlendMode::Difference,
        23 => BlendMode::Exclusion,
        24 => BlendMode::Multiply,
        25 => BlendMode::Hue,
        26 => BlendMode::Saturation,
        27 => BlendMode::Color,
        28 => BlendMode::Luminosity,
        _ => panic!("invalid recorded blend"),
    }
}
fn buffer_type(value: u8) -> RenderBufferType {
    match value {
        0 => RenderBufferType::Index,
        1 => RenderBufferType::Vertex,
        _ => panic!("invalid recorded buffer type"),
    }
}
fn buffer_flags(value: u16) -> RenderBufferFlags {
    match value {
        0 => RenderBufferFlags::None,
        1 => RenderBufferFlags::MappedOnceAtInitialization,
        _ => panic!("invalid recorded buffer flags"),
    }
}
fn sampler(x: u8, y: u8, filter: u8) -> ImageSampler {
    fn wrap(v: u8) -> ImageWrap {
        match v {
            0 => ImageWrap::Clamp,
            1 => ImageWrap::Repeat,
            2 => ImageWrap::Mirror,
            _ => panic!("invalid recorded image wrap"),
        }
    }
    ImageSampler {
        wrap_x: wrap(x),
        wrap_y: wrap(y),
        filter: match filter {
            0 => ImageFilter::Bilinear,
            1 => ImageFilter::Nearest,
            _ => panic!("invalid recorded image filter"),
        },
    }
}
fn resource_kind(value: u8) -> Option<ResourceKind> {
    match value {
        0 => Some(ResourceKind::Path),
        1 => Some(ResourceKind::Paint),
        2 => Some(ResourceKind::Shader),
        3 => Some(ResourceKind::Image),
        4 => Some(ResourceKind::Buffer),
        5 => Some(ResourceKind::ImageMeshInstances),
        _ => None,
    }
}
fn filter_allows(filter: ReplayFilter, command: RenderCmd) -> bool {
    if filter == ReplayFilter::All {
        return true;
    }
    match command {
        RenderCmd::Save
        | RenderCmd::Restore
        | RenderCmd::Transform
        | RenderCmd::DrawPath
        | RenderCmd::ClipPath
        | RenderCmd::ClipStroke
        | RenderCmd::DrawImage
        | RenderCmd::DrawImageMesh
        | RenderCmd::DrawImageMeshInstanced
        | RenderCmd::ApplyLayerMask
        | RenderCmd::ModulateOpacity
        | RenderCmd::ModulateColor
        | RenderCmd::CanvasContentBegin
        | RenderCmd::CanvasContentEnd
        | RenderCmd::CanvasSample => filter == ReplayFilter::Draws,
        RenderCmd::DestroyResource => filter == ReplayFilter::Destroys,
        _ => filter == ReplayFilter::Resources,
    }
}
fn scalars<T: WirePod>(bytes: &[u8]) -> Vec<T> {
    bytes.chunks_exact(T::SIZE).map(T::decode).collect()
}
fn with_renderer(
    screen: &mut Option<&mut dyn Renderer>,
    canvas: &Option<RendererOwner>,
    in_canvas: bool,
    f: impl FnOnce(&mut dyn Renderer),
) -> bool {
    if in_canvas {
        if let Some(canvas) = canvas {
            f(canvas.borrow_mut().as_mut());
            return true;
        }
    } else if let Some(screen) = screen.as_deref_mut() {
        f(screen);
        return true;
    }
    false
}
fn dropped(hooks: &mut ReplayHooks<'_>, kind: u8, a: u32, b: u32) {
    if let Some(stats) = hooks.stats.as_deref_mut() {
        stats.dropped_draws = stats.dropped_draws.wrapping_add(1);
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 == 0 {
            eprintln!(
                "rive replay: dropped draw opcode={kind} handles={a},{b} (unresolved at replay)"
            );
        }
    }
}

pub fn replay_render_commands(
    factory: &mut dyn Factory,
    renderer: Option<&mut dyn Renderer>,
    commands: &[u8],
    blobs: &[u8],
    table: &mut ResourceTable,
    hooks: &mut ReplayHooks<'_>,
) {
    replay_render_commands_with_optional_factory(
        Some(factory),
        renderer,
        commands,
        blobs,
        table,
        hooks,
    );
}

fn collect_remaining_batch_decode_descriptors<'a>(
    commands: &'a [u8],
    start_pos: usize,
    blobs: &'a [u8],
    predecoded: Option<&PredecodeSnapshot>,
    next_ordinal: usize,
) -> Vec<BatchDecodeDescriptor<'a>> {
    let Some(remaining) = commands.get(start_pos..) else {
        return Vec::new();
    };
    let mut reader = CommandReader::new(remaining, blobs);
    let mut descriptors = Vec::new();
    let mut ordinal = next_ordinal;
    while let Some(kind) = reader.next_u8() {
        let Some(command) = RenderCmd::from_byte(kind) else {
            break;
        };
        if command == RenderCmd::DecodeImage {
            let c: DecodeImagePod = reader.read();
            if reader.overrun() {
                break;
            }
            let encoded = reader.blob_at(c.blob_offset, c.byte_count);
            let already_predecoded =
                predecoded.is_some_and(|batch| batch.has_active(c.id, c.generation));
            if !already_predecoded && !encoded.is_empty() && !is_ktx2_bytes(encoded) {
                descriptors.push(BatchDecodeDescriptor {
                    ordinal,
                    width: c.width,
                    height: c.height,
                    encoded,
                });
            }
            ordinal = ordinal.saturating_add(1);
        } else {
            reader.skip(payload_size_of(command));
        }
    }
    descriptors
}

// Upstream accepts a null Factory for walks whose filter never creates
// resources. Keep the same command decoder and side-effect filter for both.
pub(crate) fn replay_render_commands_with_optional_factory(
    mut factory: Option<&mut dyn Factory>,
    mut renderer: Option<&mut dyn Renderer>,
    commands: &[u8],
    blobs: &[u8],
    table: &mut ResourceTable,
    hooks: &mut ReplayHooks<'_>,
) {
    // Rolling-window parallel batch pre-decoding is initialized lazily on the
    // first un-predecoded `RenderCmd::DecodeImage`, so steady-state frames
    // without image decodes incur zero extra command-stream scans.
    let mut batch_predecoder: Option<BatchImagePredecoder<'_>> = None;
    let mut batch_initialized = false;
    let mut decode_image_ordinal = 0usize;
    let mut reader = CommandReader::new(commands, blobs);
    let open_saves = hooks.open_saves.clone().unwrap_or_default();
    let mut current_canvas: Option<RendererOwner> = None;
    let mut in_canvas = false;
    let mut previous_type = 255;
    let mut previous_pos = 0;
    while let Some(kind) = reader.next_u8() {
        let Some(command) = RenderCmd::from_byte(kind) else {
            eprintln!(
                "rive replay ABORT: opcode {kind} at byte {} of {}, last good opcode {previous_type} at byte {previous_pos}",
                reader.position() - 1,
                commands.len()
            );
            debug_assert!(false, "unknown replay opcode");
            break;
        };
        previous_type = kind;
        previous_pos = reader.position() - 1;
        if !filter_allows(hooks.filter, command) {
            reader.skip(payload_size_of(command));
            continue;
        }
        match command {
            RenderCmd::MakePath => {
                let c: MakePathPod = reader.read();
                let raw = rebuild_raw_path(
                    reader.blob_at(c.blob_offset, c.verb_count),
                    reader.blob_at(c.points_offset, c.point_count.wrapping_mul(8)),
                );
                table.paths.set(
                    c.id,
                    Some(Rc::new(RefCell::new(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_render_path(raw, fill_rule(c.fill_rule as u8)),
                    ))),
                    c.generation,
                );
                table
                    .path_fill_rules
                    .resize(table.path_fill_rules.len().max(c.id as usize + 1), 0);
                table.path_fill_rules[c.id as usize] = c.fill_rule as u8;
            }
            RenderCmd::MakeEmptyPath => {
                let c: MakeIdPod = reader.read();
                table.paths.set(
                    c.id,
                    Some(Rc::new(RefCell::new(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_empty_render_path(),
                    ))),
                    c.generation,
                );
                table
                    .path_fill_rules
                    .resize(table.path_fill_rules.len().max(c.id as usize + 1), 0);
                table.path_fill_rules[c.id as usize] = 0;
            }
            RenderCmd::MakePaint => {
                let c: MakeIdPod = reader.read();
                table.paints.set(
                    c.id,
                    Some(Rc::new(RefCell::new(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_render_paint(),
                    ))),
                    c.generation,
                );
                table.paint_shadows.resize(
                    table.paint_shadows.len().max(c.id as usize + 1),
                    PaintShadow::default(),
                );
                table.paint_shadows[c.id as usize] = PaintShadow::default();
            }
            RenderCmd::MakeLinearGradient => {
                let c: LinearGradientPod = reader.read();
                let bytes = c.count.wrapping_mul(4);
                let colors = reader.blob_at(c.blob_offset, bytes);
                let stops = reader.blob_at(c.stops_offset, bytes);
                if colors.len() != bytes as usize || stops.len() != bytes as usize {
                    continue;
                }
                table.shaders.set(
                    c.id,
                    Some(Rc::from(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_linear_gradient(
                                c.sx,
                                c.sy,
                                c.ex,
                                c.ey,
                                &scalars::<u32>(colors),
                                &scalars::<f32>(stops),
                            ),
                    )),
                    c.generation,
                );
            }
            RenderCmd::MakeRadialGradient => {
                let c: RadialGradientPod = reader.read();
                let bytes = c.count.wrapping_mul(4);
                let colors = reader.blob_at(c.blob_offset, bytes);
                let stops = reader.blob_at(c.stops_offset, bytes);
                if colors.len() != bytes as usize || stops.len() != bytes as usize {
                    continue;
                }
                table.shaders.set(
                    c.id,
                    Some(Rc::from(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_radial_gradient(
                                c.cx,
                                c.cy,
                                c.radius,
                                &scalars::<u32>(colors),
                                &scalars::<f32>(stops),
                            ),
                    )),
                    c.generation,
                );
            }
            RenderCmd::MakeAngularGradient => {
                let c: AngularGradientPod = reader.read();
                let bytes = c.count.wrapping_mul(4);
                let colors = reader.blob_at(c.blob_offset, bytes);
                let stops = reader.blob_at(c.stops_offset, bytes);
                if colors.len() != bytes as usize || stops.len() != bytes as usize {
                    continue;
                }
                table.shaders.set(
                    c.id,
                    Some(Rc::from(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_angular_gradient(&scalars::<u32>(colors), &scalars::<f32>(stops)),
                    )),
                    c.generation,
                );
            }
            RenderCmd::DecodeImage => {
                let c: DecodeImagePod = reader.read();
                let ordinal = decode_image_ordinal;
                decode_image_ordinal = decode_image_ordinal.saturating_add(1);
                let encoded = reader.blob_at(c.blob_offset, c.byte_count);
                let replay_factory = factory
                    .as_deref_mut()
                    .expect("resource creation requires a factory");
                let image = if replay_factory.supports_decoded_rgba8_upload()
                    && !is_ktx2_bytes(encoded)
                {
                    let predecoded = match hooks.predecoded_images {
                        Some(batch) => batch.take(c.id, c.generation),
                        None => TakePredecoded::Unavailable,
                    };
                    let mut inline_lease = None;
                    let outcome = match predecoded {
                        TakePredecoded::Unavailable => {
                            if !batch_initialized && has_background_decode_workers() {
                                batch_initialized = true;
                                // Enforce the unified decoded-byte ceiling for
                                // this inline fallback (evicting conflicting
                                // future jobs if needed) BEFORE admitting
                                // remaining batch work.
                                inline_lease = prepare_inline_decoded_budget(
                                    c.width,
                                    c.height,
                                    encoded,
                                    hooks.predecoded_images,
                                    None,
                                );
                                let descriptors = collect_remaining_batch_decode_descriptors(
                                    commands,
                                    reader.position(),
                                    blobs,
                                    hooks.predecoded_images,
                                    decode_image_ordinal,
                                );
                                batch_predecoder = BatchImagePredecoder::start(descriptors);
                            }
                            match batch_predecoder.as_mut() {
                                Some(batch) => batch.take(ordinal),
                                None => TakePredecoded::Unavailable,
                            }
                        }
                        other => other,
                    };
                    let uploaded = match outcome {
                        TakePredecoded::Decoded(taken) => {
                            let uploaded = replay_factory
                                .upload_decoded_rgba8_image(
                                    taken.bitmap.width,
                                    taken.bitmap.height,
                                    &taken.bitmap.pixels,
                                )
                                .ok()
                                .map(Rc::from);
                            drop(taken);
                            uploaded
                        }
                        TakePredecoded::DecodeFailed => None,
                        TakePredecoded::Unavailable => {
                            // Ensure EVERY inline fallback (first or
                            // subsequent) enforces the unified 64 MiB ceiling
                            // against any remaining speculative or rolling jobs.
                            if inline_lease.is_none() {
                                inline_lease = prepare_inline_decoded_budget(
                                    c.width,
                                    c.height,
                                    encoded,
                                    hooks.predecoded_images,
                                    batch_predecoder.as_mut(),
                                );
                            }
                            replay_factory.decode_image(encoded).ok().map(Rc::from)
                        }
                    };
                    drop(inline_lease);
                    // Refill strictly after GPU upload and lease drop so the
                    // unified 64 MiB ceiling is never exceeded across replay.
                    if let Some(batch) = batch_predecoder.as_mut() {
                        batch.refill_window();
                    }
                    uploaded
                } else {
                    replay_factory.decode_image(encoded).ok().map(Rc::from)
                };
                table.images.set(c.id, image, c.generation);
            }
            RenderCmd::MakeBuffer => {
                let c: MakeBufferPod = reader.read();
                table.buffers.set(
                    c.id,
                    Some(Rc::new(RefCell::new(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_render_buffer(
                                buffer_type(c.buffer_type),
                                buffer_flags(c.flags as u16),
                                c.size_in_bytes as usize,
                            ),
                    ))),
                    c.generation,
                );
                table.buffer_shadows.resize(
                    table.buffer_shadows.len().max(c.id as usize + 1),
                    BufferShadow::default(),
                );
                table.buffer_shadows[c.id as usize] = BufferShadow {
                    buffer_type: c.buffer_type,
                    flags: c.flags as u16,
                    size: c.size_in_bytes,
                };
            }
            RenderCmd::MakeImageMeshInstances => {
                let c: MakeImageMeshInstancesPod = reader.read();
                table.image_mesh_instances.set(
                    c.id,
                    Some(
                        factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_image_mesh_instances(c.count as usize),
                    ),
                    c.generation,
                );
            }
            RenderCmd::ImageMeshInstancesData => {
                let c: ImageMeshInstancesDataPod = reader.read();
                let source = reader.blob_at(c.blob_offset, c.count.wrapping_mul(48));
                if let Some(instances) = table.image_mesh_instances.get(c.id) {
                    if source.len() == c.count as usize * 48 {
                        let mut instances = instances.borrow_mut();
                        let dest = instances.edit(Some(c.count as usize));
                        for (dst, bytes) in dest.iter_mut().zip(source.chunks_exact(48)) {
                            let f = |i: usize| f32::decode(&bytes[i * 4..i * 4 + 4]);
                            *dst = ImageMeshInstanceData {
                                transform: Mat2D([f(0), f(1), f(2), f(3), f(4), f(5)]),
                                uv_translate: [f(6), f(7)],
                                uv_scale: [f(8), f(9)],
                                opacity: f(10),
                                additiveness: f(11),
                            };
                        }
                        instances.end_edit();
                    }
                }
            }
            RenderCmd::BufferData => {
                let c: BufferDataPod = reader.read();
                let source = reader.blob_at(c.blob_offset, c.size);
                if let Some(buffer) = table.buffers.get(c.buffer) {
                    if source.len() == c.size as usize {
                        let mut buffer = buffer.borrow_mut();
                        let dest = buffer.map_mut();
                        if !dest.is_empty() {
                            dest[..source.len()].copy_from_slice(source);
                        }
                        buffer.unmap();
                    }
                }
            }
            RenderCmd::DestroyResource => {
                let c: DestroyResourcePod = reader.read();
                if let Some(kind) = resource_kind(c.kind) {
                    table.destroy(kind, c.id, c.generation);
                }
            }
            RenderCmd::ResourceNewVersion => {
                let c: ResourceVersionPod = reader.read();
                match resource_kind(c.kind) {
                    Some(ResourceKind::ImageMeshInstances) => {
                        let fresh = factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_image_mesh_instances(0);
                        table
                            .image_mesh_instances
                            .new_version(c.id, c.version, Some(fresh));
                    }
                    Some(ResourceKind::Paint) => {
                        let mut fresh = factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_render_paint();
                        if let Some(shadow) = table.paint_shadows.get(c.id as usize).cloned() {
                            fresh.style(style(shadow.style));
                            fresh.color(shadow.color);
                            fresh.thickness(shadow.thickness);
                            fresh.join(join(shadow.join));
                            fresh.cap(cap(shadow.cap));
                            fresh.stroke_position(stroke_position(shadow.stroke_position));
                            fresh.feather(shadow.feather);
                            fresh.additiveness(shadow.additiveness);
                            fresh.blend_mode(blend(shadow.blend_mode));
                            fresh.shader_transform(shadow.transform);
                            if shadow.shader != INVALID_RENDER_HANDLE {
                                fresh.shader(table.shaders.get(shadow.shader).as_deref());
                            }
                            if shadow.image != INVALID_RENDER_HANDLE {
                                let mut image = if shadow.image & CANVAS_HANDLE_FLAG != 0 {
                                    shadow.foreign_image.clone().or_else(|| {
                                        hooks.canvas_image.as_mut().and_then(|resolve| {
                                            resolve(shadow.image & CANVAS_HANDLE_MASK)
                                        })
                                    })
                                } else {
                                    table.images.get(shadow.image)
                                };
                                if shadow.image & CANVAS_HANDLE_FLAG == 0 {
                                    if let (Some(resident), Some(prep)) =
                                        (image.as_ref(), hooks.prep_image.as_mut())
                                    {
                                        image = prep(resident.clone());
                                        table.mark_paint_image_pending(c.id, image.is_none());
                                    }
                                }
                                fresh.modulated_image(
                                    image.as_deref(),
                                    shadow.image_sampler,
                                    shadow.image_matrix,
                                );
                            }
                        }
                        table.paints.new_version(
                            c.id,
                            c.version,
                            Some(Rc::new(RefCell::new(fresh))),
                        );
                    }
                    Some(ResourceKind::Path) => {
                        let mut fresh = factory
                            .as_deref_mut()
                            .expect("resource creation requires a factory")
                            .make_empty_render_path();
                        if let Some(outgoing) = table.paths.get(c.id) {
                            fresh.add_render_path(outgoing.borrow().as_ref(), Mat2D::IDENTITY);
                        }
                        if let Some(&rule) = table.path_fill_rules.get(c.id as usize) {
                            fresh.fill_rule(fill_rule(rule));
                        }
                        table.paths.new_version(
                            c.id,
                            c.version,
                            Some(Rc::new(RefCell::new(fresh))),
                        );
                    }
                    Some(ResourceKind::Buffer) => {
                        let fresh = table.buffer_shadows.get(c.id as usize).map(|shadow| {
                            Rc::new(RefCell::new(
                                factory
                                    .as_deref_mut()
                                    .expect("resource creation requires a factory")
                                    .make_render_buffer(
                                        buffer_type(shadow.buffer_type),
                                        buffer_flags(shadow.flags),
                                        shadow.size as usize,
                                    ),
                            ))
                        });
                        table.buffers.new_version(c.id, c.version, fresh);
                    }
                    _ => {}
                }
            }
            RenderCmd::PathRewind => {
                let c: ResIdPod = reader.read();
                if let Some(path) = table.paths.get(c.id) {
                    path.borrow_mut().rewind();
                }
            }
            RenderCmd::PathFillRule => {
                let c: PathFillRulePod = reader.read();
                if let Some(path) = table.paths.get(c.path) {
                    path.borrow_mut().fill_rule(fill_rule(c.fill_rule));
                    table.path_fill_rules[c.path as usize] = c.fill_rule;
                }
            }
            RenderCmd::PathAddRawPath => {
                let c: PathRawPod = reader.read();
                let raw = rebuild_raw_path(
                    reader.blob_at(c.blob_offset, c.verb_count),
                    reader.blob_at(c.points_offset, c.point_count.wrapping_mul(8)),
                );
                if let Some(path) = table.paths.get(c.path) {
                    path.borrow_mut().add_raw_path(raw.as_ref());
                }
            }
            RenderCmd::PathAddRenderPath => {
                let c: PathAddPathPod = reader.read();
                if let (Some(path), Some(source)) =
                    (table.paths.get(c.path), table.paths.get(c.src))
                {
                    let transform = Mat2D([c.xx, c.xy, c.yx, c.yy, c.tx, c.ty]);
                    if Rc::ptr_eq(&path, &source) {
                        path.borrow_mut().add_render_path_self(transform);
                    } else {
                        let mut destination = path.borrow_mut();
                        let source = source.borrow();
                        destination.add_render_path(source.as_ref(), transform);
                    }
                }
            }
            RenderCmd::PaintStyle
            | RenderCmd::PaintJoin
            | RenderCmd::PaintCap
            | RenderCmd::PaintStrokePosition
            | RenderCmd::PaintBlendMode => {
                let c: PaintU8Pod = reader.read();
                if let Some(paint) = table.paints.get(c.paint) {
                    let mut paint = paint.borrow_mut();
                    let shadow = &mut table.paint_shadows[c.paint as usize];
                    match command {
                        RenderCmd::PaintStyle => {
                            paint.style(style(c.value));
                            shadow.style = c.value;
                        }
                        RenderCmd::PaintJoin => {
                            paint.join(join(c.value));
                            shadow.join = c.value;
                        }
                        RenderCmd::PaintCap => {
                            paint.cap(cap(c.value));
                            shadow.cap = c.value;
                        }
                        RenderCmd::PaintStrokePosition => {
                            paint.stroke_position(stroke_position(c.value));
                            shadow.stroke_position = c.value;
                        }
                        _ => {
                            paint.blend_mode(blend(c.value));
                            shadow.blend_mode = c.value;
                        }
                    }
                }
            }
            RenderCmd::PaintColor => {
                let c: PaintColorPod = reader.read();
                if let Some(paint) = table.paints.get(c.paint) {
                    paint.borrow_mut().color(c.color);
                    table.paint_shadows[c.paint as usize].color = c.color;
                }
            }
            RenderCmd::PaintThickness | RenderCmd::PaintFeather => {
                let c: PaintFloatPod = reader.read();
                if let Some(paint) = table.paints.get(c.paint) {
                    if command == RenderCmd::PaintThickness {
                        paint.borrow_mut().thickness(c.value);
                        table.paint_shadows[c.paint as usize].thickness = c.value;
                    } else {
                        paint.borrow_mut().feather(c.value);
                        table.paint_shadows[c.paint as usize].feather = c.value;
                    }
                }
            }
            RenderCmd::PaintAdditiveness => {
                let c: PaintFloatPod = reader.read();
                if let Some(paint) = table.paints.get(c.paint) {
                    paint.borrow_mut().additiveness(c.value);
                    table.paint_shadows[c.paint as usize].additiveness = c.value;
                }
            }
            RenderCmd::PaintShader => {
                let c: PaintShaderPod = reader.read();
                if let Some(paint) = table.paints.get(c.paint) {
                    paint
                        .borrow_mut()
                        .shader(table.shaders.get(c.shader).as_deref());
                    table.paint_shadows[c.paint as usize].shader = c.shader;
                }
            }
            RenderCmd::PaintShaderTransform => {
                let c: PaintMat2DPod = reader.read();
                if let Some(paint) = table.paints.get(c.paint) {
                    let transform = Mat2D([c.xx, c.xy, c.yx, c.yy, c.tx, c.ty]);
                    paint.borrow_mut().shader_transform(transform);
                    table.paint_shadows[c.paint as usize].transform = transform;
                }
            }
            RenderCmd::PaintModulatedImage => {
                let c: PaintModulatedImagePod = reader.read();
                if let Some(paint) = table.paints.get(c.paint) {
                    let mut image = if c.image == INVALID_RENDER_HANDLE {
                        None
                    } else if c.image & CANVAS_HANDLE_FLAG != 0 {
                        hooks
                            .canvas_image
                            .as_mut()
                            .and_then(|resolve| resolve(c.image & CANVAS_HANDLE_MASK))
                    } else {
                        table.images.get(c.image)
                    };
                    let mut pending_image = false;
                    if c.image & CANVAS_HANDLE_FLAG == 0 {
                        if let (Some(resident), Some(prep)) =
                            (image.as_ref(), hooks.prep_image.as_mut())
                        {
                            image = prep(resident.clone());
                            pending_image = image.is_none();
                        }
                    }
                    table.mark_paint_image_pending(c.paint, pending_image);
                    let image_sampler = sampler(c.wrap_x, c.wrap_y, c.filter);
                    let image_matrix = Mat2D([c.xx, c.xy, c.yx, c.yy, c.tx, c.ty]);
                    paint.borrow_mut().modulated_image(
                        image.as_deref(),
                        image_sampler,
                        image_matrix,
                    );
                    let shadow = &mut table.paint_shadows[c.paint as usize];
                    shadow.image = c.image;
                    shadow.foreign_image = if c.image != INVALID_RENDER_HANDLE
                        && c.image & CANVAS_HANDLE_FLAG != 0
                    {
                        image.clone()
                    } else {
                        None
                    };
                    shadow.image_sampler = image_sampler;
                    shadow.image_matrix = image_matrix;
                }
            }
            RenderCmd::PaintInvalidateStroke => {
                let c: ResIdPod = reader.read();
                if let Some(paint) = table.paints.get(c.id) {
                    paint.borrow_mut().invalidate_stroke();
                }
            }
            RenderCmd::Save => {
                with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    r.save();
                    let id = r as *mut dyn Renderer as *mut () as usize;
                    *open_saves.borrow_mut().entry(id).or_default() += 1;
                });
            }
            RenderCmd::Restore => {
                with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    let id = r as *mut dyn Renderer as *mut () as usize;
                    let restore = {
                        let mut depths = open_saves.borrow_mut();
                        let depth = depths.entry(id).or_default();
                        if *depth == 0 {
                            false
                        } else {
                            *depth -= 1;
                            true
                        }
                    };
                    if restore {
                        r.restore();
                    }
                });
            }
            RenderCmd::Transform => {
                let c: TransformPod = reader.read();
                with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    r.transform(Mat2D([c.xx, c.xy, c.yx, c.yy, c.tx, c.ty]))
                });
            }
            RenderCmd::DrawPath => {
                let c: DrawPathPod = reader.read();
                let path = table.paths.get_version(c.path, c.path_version);
                let paint = table.paints.get_version(c.paint, c.paint_version);
                let present = with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    if let (Some(path), Some(paint)) = (&path, &paint) {
                        r.draw_path(path.borrow().as_ref(), paint.borrow().as_ref());
                    }
                });
                if present && (path.is_none() || paint.is_none()) {
                    dropped(hooks, kind, c.path, c.paint);
                }
            }
            RenderCmd::ClipPath => {
                let c: ClipPathPod = reader.read();
                let path = table.paths.get_version(c.path, c.version);
                let present = with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    if let Some(path) = &path {
                        r.clip_path(path.borrow().as_ref());
                    }
                });
                if present && path.is_none() {
                    dropped(hooks, kind, c.path, c.version);
                }
            }
            RenderCmd::ClipStroke => {
                let c: ClipStrokePod = reader.read();
                let path = table.paths.get_version(c.path, c.version);
                let present = with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    if let Some(path) = &path {
                        r.clip_stroke(
                            path.borrow().as_ref(),
                            &StrokeParams {
                                thickness: c.thickness,
                                join: join(c.join),
                                cap: cap(c.cap),
                                position: stroke_position(c.position),
                            },
                        );
                    }
                });
                if present && path.is_none() {
                    dropped(hooks, kind, c.path, c.version);
                }
            }
            RenderCmd::DrawImage => {
                let c: DrawImagePod = reader.read();
                let image = if c.image & CANVAS_HANDLE_FLAG != 0 {
                    hooks
                        .canvas_image
                        .as_mut()
                        .and_then(|resolve| resolve(c.image & CANVAS_HANDLE_MASK))
                } else {
                    table.images.get(c.image)
                };
                let present = with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    if let Some(image) = &image {
                        r.draw_image_with_additiveness(
                            Some(image.as_ref()),
                            sampler(c.wrap_x, c.wrap_y, c.filter),
                            blend(c.blend_mode),
                            c.opacity,
                            c.additiveness,
                        );
                    }
                });
                if present && image.is_none() {
                    dropped(hooks, kind, c.image, 0);
                }
            }
            RenderCmd::ApplyLayerMask => {
                let c: ApplyLayerMaskPod = reader.read();
                let image = if c.mask & CANVAS_HANDLE_FLAG != 0 {
                    hooks
                        .canvas_image
                        .as_mut()
                        .and_then(|resolve| resolve(c.mask & CANVAS_HANDLE_MASK))
                } else {
                    table.images.get(c.mask)
                };
                let present = with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    if let Some(image) = &image {
                        r.apply_layer_mask(
                            Some(image.as_ref()),
                            sampler(c.wrap_x, c.wrap_y, c.filter),
                            LayerMaskMode::from_value(c.mode as u32)
                                .expect("invalid recorded layer mask mode"),
                        );
                    }
                });
                if present && image.is_none() {
                    dropped(hooks, kind, c.mask, 0);
                }
            }
            RenderCmd::DrawImageMesh => {
                let c: DrawImageMeshPod = reader.read();
                let image = if c.image & CANVAS_HANDLE_FLAG != 0 {
                    hooks
                        .canvas_image
                        .as_mut()
                        .and_then(|resolve| resolve(c.image & CANVAS_HANDLE_MASK))
                } else {
                    table.images.get(c.image)
                };
                let vertices = table.buffers.get_version(c.vertices, c.vertex_version);
                let uv = table.buffers.get_version(c.uv_coords, c.uv_version);
                let indices = table.buffers.get_version(c.indices, c.index_version);
                let present = with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    if let (Some(image), Some(vertices), Some(uv), Some(indices)) =
                        (&image, &vertices, &uv, &indices)
                    {
                        r.draw_image_mesh_with_additiveness(
                            Some(image.as_ref()),
                            sampler(c.wrap_x, c.wrap_y, c.filter),
                            Some(vertices.borrow().as_ref()),
                            Some(uv.borrow().as_ref()),
                            Some(indices.borrow().as_ref()),
                            c.vertex_count,
                            c.index_count,
                            blend(c.blend_mode),
                            c.opacity,
                            c.additiveness,
                        );
                    }
                });
                if present
                    && (image.is_none() || vertices.is_none() || uv.is_none() || indices.is_none())
                {
                    dropped(hooks, kind, c.image, 0);
                }
            }
            RenderCmd::DrawImageMeshInstanced => {
                let c: DrawImageMeshInstancedPod = reader.read();
                let image = if c.image & CANVAS_HANDLE_FLAG != 0 {
                    hooks
                        .canvas_image
                        .as_mut()
                        .and_then(|resolve| resolve(c.image & CANVAS_HANDLE_MASK))
                } else {
                    table.images.get(c.image)
                };
                let vertices = table.buffers.get_version(c.vertices, c.vertex_version);
                let uv = table.buffers.get_version(c.uv_coords, c.uv_version);
                let indices = table.buffers.get_version(c.indices, c.index_version);
                let instances = table
                    .image_mesh_instances
                    .get_version(c.instances, c.instances_version);
                let present = with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    if let (Some(image), Some(vertices), Some(uv), Some(indices), Some(instances)) =
                        (&image, &vertices, &uv, &indices, &instances)
                    {
                        r.draw_image_mesh_instanced(
                            Some(image.as_ref()),
                            sampler(c.wrap_x, c.wrap_y, c.filter),
                            Some(vertices.borrow().as_ref()),
                            Some(uv.borrow().as_ref()),
                            Some(indices.borrow().as_ref()),
                            c.vertex_count,
                            c.index_count,
                            Some(instances),
                        );
                    }
                });
                if present
                    && (image.is_none()
                        || vertices.is_none()
                        || uv.is_none()
                        || indices.is_none()
                        || instances.is_none())
                {
                    dropped(hooks, kind, c.image, 0);
                }
            }
            RenderCmd::ModulateOpacity => {
                let c: OpacityPod = reader.read();
                with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    r.modulate_opacity(c.opacity)
                });
            }
            RenderCmd::ModulateColor => {
                let c: ModulateColorPod = reader.read();
                with_renderer(&mut renderer, &current_canvas, in_canvas, |r| {
                    r.modulate_color(c.color, c.replace != 0)
                });
            }
            RenderCmd::CanvasContentBegin => {
                let c: CanvasContentPod = reader.read();
                current_canvas = hooks
                    .begin_canvas_content
                    .as_mut()
                    .and_then(|begin| begin(c.canvas_id & CANVAS_HANDLE_MASK, c.clear_color));
                in_canvas = true;
            }
            RenderCmd::CanvasContentEnd => {
                let _: ResIdPod = reader.read();
                current_canvas = None;
                in_canvas = false;
            }
            RenderCmd::CanvasSample => {
                let _: ResIdPod = reader.read(); // Read by the canvas schedule only.
            }
        }
    }
    if reader.overrun() {
        eprintln!(
            "rive replay ABORT: payload overrun at byte {} of {}",
            reader.position(),
            commands.len()
        );
        debug_assert!(false, "replay payload overrun");
    }
}

/// Retry once before a replay's resource pass can move live paints into aliases.
pub fn retry_pending_paint_images(table: &mut ResourceTable, hooks: &mut ReplayHooks<'_>) {
    if table.pending_paint_images.is_empty() {
        return;
    }
    let Some(prep) = hooks.prep_image.as_mut() else {
        return;
    };
    let mut index = 0;
    while index < table.pending_paint_images.len() {
        let id = table.pending_paint_images[index];
        let paint = table.paints.get(id);
        let shadow = table.paint_shadows.get(id as usize);
        let image = if paint.is_some() {
            shadow
                .filter(|shadow| {
                    shadow.image != INVALID_RENDER_HANDLE && shadow.image & CANVAS_HANDLE_FLAG == 0
                })
                .and_then(|shadow| table.images.get(shadow.image))
        } else {
            None
        };
        let Some(image) = image else {
            table.pending_paint_images.remove(index);
            continue;
        };
        let Some(ready) = prep(image) else {
            index += 1;
            continue;
        };
        let shadow = shadow.expect("resident image has a paint shadow");
        paint
            .expect("resident image has a live paint")
            .borrow_mut()
            .modulated_image(
                Some(ready.as_ref()),
                shadow.image_sampler,
                shadow.image_matrix,
            );
        table.pending_paint_images.remove(index);
    }
}
