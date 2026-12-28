//! renderer/cmd/deferred_render_factory.hpp at e949498e.
use super::{
    command_stream::WirePod,
    deferred_cmd::sniff_image_size,
    deferred_render_resource::*,
    foreign_image_registry::ForeignImageRegistry,
    id_allocator::IdAllocator,
    image_decode_pool::{PredecodeBatch, PredecodeSnapshot},
    render_command_buffer::{RenderCommandBuffer, SharedIdAllocator},
    render_commands::*,
    render_handle::INVALID_RENDER_HANDLE,
};
use nux_render_api::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ImageDigestKey {
    sha256: [u8; 32],
    len: usize,
}

impl ImageDigestKey {
    fn of(data: &[u8]) -> Self {
        Self {
            sha256: Sha256::digest(data).into(),
            len: data.len(),
        }
    }
}

pub struct DeferredFactory {
    pub buffer: SharedRenderCommandBuffer,
    path_ids: SharedIdAllocator,
    paint_ids: SharedIdAllocator,
    shader_ids: SharedIdAllocator,
    image_ids: SharedIdAllocator,
    buffer_ids: SharedIdAllocator,
    instances_ids: SharedIdAllocator,
    images: HashMap<ImageDigestKey, LiveImage>,
    predecode_enabled: bool,
    predecode_budget_saturated: bool,
    predecoded_batches: Vec<Arc<PredecodeBatch>>,
    pub(super) canvas_registry: Option<Rc<RefCell<ForeignImageRegistry>>>,
}

struct LiveImage {
    resource: Weak<DeferredResourceBase>,
    size_state: RenderImageSizeState,
    width: u32,
    height: u32,
}
impl Default for DeferredFactory {
    fn default() -> Self {
        Self::new()
    }
}
impl DeferredFactory {
    pub fn new() -> Self {
        Self {
            buffer: Arc::new(Mutex::new(RenderCommandBuffer::default())),
            path_ids: Arc::new(Mutex::new(IdAllocator::default())),
            paint_ids: Arc::new(Mutex::new(IdAllocator::default())),
            shader_ids: Arc::new(Mutex::new(IdAllocator::default())),
            image_ids: Arc::new(Mutex::new(IdAllocator::default())),
            buffer_ids: Arc::new(Mutex::new(IdAllocator::default())),
            instances_ids: Arc::new(Mutex::new(IdAllocator::default())),
            images: HashMap::new(),
            predecode_enabled: false,
            predecode_budget_saturated: false,
            predecoded_batches: Vec::new(),
            canvas_registry: None,
        }
    }
    pub fn make_renderer(
        &self,
        canvases: Option<Rc<RefCell<ForeignImageRegistry>>>,
    ) -> DeferredRenderer {
        DeferredRenderer::new(self.buffer.clone(), canvases, None, SCREEN_TARGET)
    }
    pub fn prune_dead_images(&mut self) {
        self.images
            .retain(|_, image| image.resource.strong_count() > 0);
        if self.images.is_empty() && self.images.capacity() > 0 {
            self.images.shrink_to_fit();
        }
    }
    pub fn live_image_cache_len(&self) -> usize {
        self.images.len()
    }
    pub fn set_predecode_enabled(&mut self, enabled: bool) {
        self.predecode_enabled = enabled;
        if !enabled {
            self.predecode_budget_saturated = false;
            self.predecoded_batches.clear();
        }
    }
    pub fn snapshot_predecoded_images(&self) -> Option<PredecodeSnapshot> {
        for batch in &self.predecoded_batches {
            batch.freeze();
        }
        PredecodeSnapshot::from_batches(self.predecoded_batches.clone())
    }
    pub fn pending_predecode_len(&self) -> usize {
        self.predecoded_batches
            .iter()
            .fold(0usize, |acc, batch| acc.saturating_add(batch.len()))
    }
    pub fn reset_frame(&mut self) {
        self.predecode_budget_saturated = false;
        self.predecoded_batches.clear();
        self.prune_dead_images();
        let mut buffer = self.buffer.lock().unwrap();
        buffer.reset();
        buffer.drain_destroys_at_reset();
    }
    fn allocate(&self, kind: ResourceKind, allocator: &SharedIdAllocator) -> DeferredResourceBase {
        let allocation = allocator.lock().unwrap().alloc();
        DeferredResourceBase::new(
            kind,
            allocation.id,
            allocation.generation,
            &self.buffer,
            allocator.clone(),
        )
    }
    fn gradient_blobs(&self, colors: &[ColorInt], stops: &[f32]) -> (u64, u64) {
        let mut color_bytes = Vec::with_capacity(colors.len() * 4);
        for color in colors {
            color.encode(&mut color_bytes);
        }
        let mut stop_bytes = Vec::with_capacity(stops.len() * 4);
        for stop in stops {
            stop.encode(&mut stop_bytes);
        }
        let mut buffer = self.buffer.lock().unwrap();
        (
            buffer.append_blob(&color_bytes),
            buffer.append_blob(&stop_bytes),
        )
    }
}
impl Drop for DeferredFactory {
    fn drop(&mut self) {
        self.predecoded_batches.clear();
        let mut buffer = self.buffer.lock().unwrap();
        buffer.unregister_recorder();
        buffer.drain_destroys();
    }
}
impl Factory for DeferredFactory {
    fn render_frame_id(&self) -> Option<u64> {
        self.buffer
            .try_lock()
            .ok()
            .map(|buffer| u64::from(buffer.frame_id()))
    }
    fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        let base = self.allocate(ResourceKind::Path, &self.path_ids);
        let (verbs, points) = raw_path_bytes(path.as_ref());
        let mut buffer = self.buffer.lock().unwrap();
        let blob_offset = buffer.append_blob(&verbs);
        let points_offset = buffer.append_blob(&points);
        buffer.append(
            RenderCmd::MakePath,
            &MakePathPod {
                id: base.id,
                generation: base.generation(),
                blob_offset,
                points_offset,
                verb_count: path.verbs().len() as u32,
                point_count: path.points().len() as u32,
                fill_rule: fill_rule as u32,
                pad: 0,
            },
        );
        drop(buffer);
        Box::new(DeferredRenderPath::new(base))
    }
    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        let base = self.allocate(ResourceKind::Path, &self.path_ids);
        base.append(
            RenderCmd::MakeEmptyPath,
            &MakeIdPod {
                id: base.id,
                generation: base.generation(),
            },
        );
        Box::new(DeferredRenderPath::new(base))
    }
    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        let base = self.allocate(ResourceKind::Paint, &self.paint_ids);
        base.append(
            RenderCmd::MakePaint,
            &MakeIdPod {
                id: base.id,
                generation: base.generation(),
            },
        );
        Box::new(DeferredRenderPaint::with_canvases(
            base,
            self.canvas_registry.clone(),
        ))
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
        let base = self.allocate(ResourceKind::Shader, &self.shader_ids);
        let (blob_offset, stops_offset) = self.gradient_blobs(colors, stops);
        base.append(
            RenderCmd::MakeLinearGradient,
            &LinearGradientPod {
                id: base.id,
                generation: base.generation(),
                sx,
                sy,
                ex,
                ey,
                blob_offset,
                stops_offset,
                count: colors.len() as u32,
                pad: 0,
            },
        );
        Box::new(DeferredRenderShader {
            base: Rc::new(base),
        })
    }
    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        let base = self.allocate(ResourceKind::Shader, &self.shader_ids);
        let (blob_offset, stops_offset) = self.gradient_blobs(colors, stops);
        base.append(
            RenderCmd::MakeRadialGradient,
            &RadialGradientPod {
                id: base.id,
                generation: base.generation(),
                cx,
                cy,
                radius,
                count: colors.len() as u32,
                blob_offset,
                stops_offset,
            },
        );
        Box::new(DeferredRenderShader {
            base: Rc::new(base),
        })
    }
    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        let base = self.allocate(ResourceKind::Shader, &self.shader_ids);
        let (blob_offset, stops_offset) = self.gradient_blobs(colors, stops);
        base.append(
            RenderCmd::MakeAngularGradient,
            &AngularGradientPod {
                id: base.id,
                generation: base.generation(),
                pad: 0,
                count: colors.len() as u32,
                blob_offset,
                stops_offset,
            },
        );
        Box::new(DeferredRenderShader {
            base: Rc::new(base),
        })
    }

    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        let base = self.allocate(ResourceKind::Buffer, &self.buffer_ids);
        base.append(
            RenderCmd::MakeBuffer,
            &MakeBufferPod {
                id: base.id,
                generation: base.generation(),
                buffer_type: buffer_type as u8,
                flags: flags as u8,
                size_in_bytes: size_in_bytes as u32,
            },
        );
        Box::new(DeferredRenderBuffer::new(
            base,
            buffer_type,
            flags,
            size_in_bytes,
        ))
    }
    fn make_image_mesh_instances(&mut self, count: usize) -> ImageMeshInstancesHandle {
        let base = self.allocate(ResourceKind::ImageMeshInstances, &self.instances_ids);
        base.append(
            RenderCmd::MakeImageMeshInstances,
            &MakeImageMeshInstancesPod {
                id: base.id,
                generation: base.generation(),
                count: count as u32,
            },
        );
        Rc::new(RefCell::new(DeferredImageMeshInstances::new(base, count)))
    }
    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        let key = ImageDigestKey::of(data);
        if let Some(image) = self.images.get(&key) {
            if let Some(base) = image.resource.upgrade() {
                return Ok(Box::new(DeferredRenderImage {
                    size_state: image.size_state.clone(),
                    base,
                    width: image.width,
                    height: image.height,
                }));
            }
        }
        // Retain only lookup metadata, not ownership of decoded/GPU resources.
        self.prune_dead_images();
        let mut width = 0;
        let mut height = 0;
        #[cfg(feature = "rive-decoders")]
        if let Some(dimensions) = nux_image_codec::preflight_encoded_image(data).or_else(|| {
            // Only dimensions are needed to record the deferred command. Pixel
            // decoding belongs to replay; retain it here solely for formats
            // whose dimensions cannot be read by the header inspector.
            nux_image_codec::decode_image_rgba_unbounded(data).map(|bitmap| {
                nux_image_codec::DecodedImageDimensions {
                    width: bitmap.width,
                    height: bitmap.height,
                }
            })
        }) {
            width = dimensions.width;
            height = dimensions.height;
        }
        if width == 0 || height == 0 {
            if let Some((w, h)) = sniff_image_size(data) {
                width = w;
                height = h;
            }
        }
        #[cfg(feature = "rive-decoders")]
        if width == 0 || height == 0 {
            return Err(ImageDecodeError);
        }
        #[cfg(all(debug_assertions, not(feature = "rive-decoders")))]
        if width == 0 || height == 0 {
            static WARNED: AtomicUsize = AtomicUsize::new(0);
            if WARNED.fetch_add(1, Ordering::Relaxed) == 0 {
                eprintln!(
                    "DeferredFactory::decodeImage: image dims unknown at record time (decode failed, or built without RIVE_DECODERS); size-dependent layout will be wrong"
                );
            }
        }
        let base = self.allocate(ResourceKind::Image, &self.image_ids);
        let mut buffer = self.buffer.lock().unwrap();
        let blob_offset = buffer.append_blob(data);
        buffer.append(
            RenderCmd::DecodeImage,
            &DecodeImagePod {
                id: base.id,
                generation: base.generation(),
                blob_offset,
                byte_count: data.len() as u32,
                width,
                height,
                pad: 0,
            },
        );
        drop(buffer);
        if self.predecode_enabled && !self.predecode_budget_saturated {
            let needs_fresh = self
                .predecoded_batches
                .last()
                .is_none_or(|batch| batch.is_frozen());
            if needs_fresh {
                self.predecoded_batches.push(Arc::new(PredecodeBatch::new()));
            }
            if let Some(batch) = self.predecoded_batches.last() {
                if !batch.enqueue(base.id, base.generation(), width, height, data) {
                    if batch.is_budget_saturated() {
                        self.predecode_budget_saturated = true;
                    }
                    if batch.is_empty() {
                        let _ = self.predecoded_batches.pop();
                    }
                }
            }
        }
        let base = Rc::new(base);
        let size_state = RenderImageSizeState::default();
        self.images.insert(
            key,
            LiveImage {
                resource: Rc::downgrade(&base),
                size_state: size_state.clone(),
                width,
                height,
            },
        );
        Ok(Box::new(DeferredRenderImage {
            size_state,
            base,
            width,
            height,
        }))
    }
}

pub trait DeferredRouteHost {
    fn route_to(&mut self, target: u64);
}
pub const SCREEN_TARGET_FLAG: u64 = 1 << 63;
pub const SCREEN_TARGET: u64 = SCREEN_TARGET_FLAG;
pub const fn screen_target(id: u64) -> u64 {
    SCREEN_TARGET_FLAG | id
}
pub const fn is_screen_target(target: u64) -> bool {
    target & SCREEN_TARGET_FLAG != 0
}
pub const fn screen_target_id(target: u64) -> u64 {
    target & !SCREEN_TARGET_FLAG
}

/// One save level of the state the replaying renderer will build.
#[derive(Clone, Copy)]
pub struct ShadowState {
    transform: Mat2D,
    modulated_opacity: f32,
    has_clip: bool,
}
impl ShadowState {
    const REPLAY_START: Self = Self {
        transform: Mat2D::IDENTITY,
        modulated_opacity: 1.0,
        has_clip: false,
    };
}

/// Shadow of the CTM and the opacity scope the replaying renderer will build.
/// The bottom entry is what the replay starts from, so this is never empty.
pub type RecorderShadow = Rc<RefCell<Vec<ShadowState>>>;

/// Screen recorders outlive a frame (FFI hosts hold them across frames), so
/// the shadow has to drop back to the replay's start at the frame boundary or
/// a top level transform or scope accumulates into the next frame.
pub fn reset_shadow(shadow: &RecorderShadow) {
    let mut stack = shadow.borrow_mut();
    stack.clear();
    stack.push(ShadowState::REPLAY_START);
}

fn concat_transform(a: Mat2D, b: Mat2D) -> Mat2D {
    let [a0, a1, a2, a3, a4, a5] = a.0;
    let [b0, b1, b2, b3, b4, b5] = b.0;
    Mat2D([
        a0.mul_add(b0, a2 * b1),
        a1.mul_add(b0, a3 * b1),
        a0.mul_add(b2, a2 * b3),
        a1.mul_add(b2, a3 * b3),
        a0.mul_add(b4, a2 * b5) + a4,
        a1.mul_add(b4, a3 * b5) + a5,
    ])
}

#[derive(Clone)]
pub struct DeferredRenderer {
    pub buffer: SharedRenderCommandBuffer,
    canvases: Option<Rc<RefCell<ForeignImageRegistry>>>,
    route_host: Option<Rc<RefCell<dyn DeferredRouteHost>>>,
    route_target: u64,
    shadow: RecorderShadow,
    content_ended: Rc<std::cell::Cell<bool>>,
}
impl DeferredRenderer {
    pub fn new(
        buffer: SharedRenderCommandBuffer,
        canvases: Option<Rc<RefCell<ForeignImageRegistry>>>,
        route_host: Option<Rc<RefCell<dyn DeferredRouteHost>>>,
        route_target: u64,
    ) -> Self {
        Self {
            buffer,
            canvases,
            route_host,
            route_target,
            shadow: Rc::new(RefCell::new(vec![ShadowState::REPLAY_START])),
            content_ended: Rc::new(std::cell::Cell::new(false)),
        }
    }
    pub fn shadow(&self) -> RecorderShadow {
        self.shadow.clone()
    }
    pub fn reset_shadow(&mut self) {
        reset_shadow(&self.shadow);
    }
    pub fn end_content(&mut self) {
        while self.shadow.borrow().len() > 1 {
            self.restore();
        }
        self.content_ended.set(true);
    }
    pub fn begin_content(&self) {
        self.content_ended.set(false);
    }
    fn route(&self) -> bool {
        if self.content_ended.get() {
            return false;
        }
        if let Some(host) = &self.route_host {
            host.borrow_mut().route_to(self.route_target);
        }
        true
    }
    fn image_id(&self, image: Option<&dyn RenderImage>) -> u32 {
        let Some(image) = image else {
            return INVALID_RENDER_HANDLE;
        };
        if let Some(image) = image.as_any().downcast_ref::<DeferredRenderImage>() {
            return image.base.id;
        }
        self.canvases
            .as_ref()
            .map_or(INVALID_RENDER_HANDLE, |registry| {
                registry.borrow_mut().image_draw_id(image)
            })
    }
    fn warn_foreign(what: &str) {
        static WARNED: AtomicUsize = AtomicUsize::new(0);
        if WARNED.fetch_add(1, Ordering::Relaxed) < 16 {
            eprintln!(
                "rive deferred: {what} with a foreign resource (made by a different factory), draw will be dropped"
            );
        }
    }
}
impl Renderer for DeferredRenderer {
    fn save(&mut self) {
        if !self.route() {
            return;
        }
        {
            let mut stack = self.shadow.borrow_mut();
            let top = *stack.last().unwrap();
            stack.push(top);
        }
        self.buffer.lock().unwrap().append_type(RenderCmd::Save);
    }
    fn restore(&mut self) {
        if self.shadow.borrow().len() <= 1 {
            return;
        }
        if !self.route() {
            return;
        }
        self.shadow.borrow_mut().pop();
        self.buffer.lock().unwrap().append_type(RenderCmd::Restore);
    }
    // Recording is otherwise write only, but a draw that has to pick a raster
    // size needs to know the scale it will land at -- Artboard's bitmap cache
    // sizes its offscreen from this. Mirroring the transform ops costs one
    // Mat2D multiply per transform() and keeps the answer available at record
    // time, where the decision has to be made.
    fn current_transform(&self) -> Option<Mat2D> {
        self.shadow.borrow().last().map(|state| state.transform)
    }
    // The scope has the same reason: a CSS element fading under one picks its
    // picture here. Replay reads the scope again, so this only mirrors it.
    fn current_modulated_opacity(&self) -> Option<f32> {
        self.shadow
            .borrow()
            .last()
            .map(|state| state.modulated_opacity)
    }
    fn has_active_clip(&self) -> Option<bool> {
        self.shadow.borrow().last().map(|state| state.has_clip)
    }
    fn transform(&mut self, transform: Mat2D) {
        if !self.route() {
            return;
        }
        {
            let mut stack = self.shadow.borrow_mut();
            let top = stack.last_mut().unwrap();
            top.transform = concat_transform(top.transform, transform);
        }
        let [xx, xy, yx, yy, tx, ty] = transform.0;
        self.buffer.lock().unwrap().append(
            RenderCmd::Transform,
            &TransformPod {
                xx,
                xy,
                yx,
                yy,
                tx,
                ty,
            },
        );
    }
    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        DeferredRenderPath::flush_scratch_of(path);
        let (Some(path), Some(paint)) = (
            path.as_any().downcast_ref::<DeferredRenderPath>(),
            paint.as_any().downcast_ref::<DeferredRenderPaint>(),
        ) else {
            Self::warn_foreign("drawPath");
            return;
        };
        path.resource.mark_drawn();
        paint.mark_drawn();
        if !self.route() {
            return;
        }
        self.buffer.lock().unwrap().append(
            RenderCmd::DrawPath,
            &DrawPathPod {
                path: path.resource.base.id,
                paint: paint.resource.base.id,
                path_version: path.resource.version(),
                paint_version: paint.resource.version(),
            },
        );
        // Read the paint's image now, not after subsequent paint mutations.
        if !is_screen_target(self.route_target) {
            let sampled = paint.foreign_image_id();
            if sampled != INVALID_RENDER_HANDLE {
                self.buffer
                    .lock()
                    .unwrap()
                    .append(RenderCmd::CanvasSample, &ResIdPod { id: sampled });
            }
        }
    }
    fn clip_path(&mut self, path: &dyn RenderPath) {
        DeferredRenderPath::flush_scratch_of(path);
        let deferred = path.as_any().downcast_ref::<DeferredRenderPath>();
        if let Some(path) = deferred {
            path.resource.mark_drawn();
        }
        if !self.route() {
            return;
        }
        if let Some(top) = self.shadow.borrow_mut().last_mut() {
            top.has_clip = true;
        }
        self.buffer.lock().unwrap().append(
            RenderCmd::ClipPath,
            &ClipPathPod {
                path: DeferredRenderPath::id_of_path(path),
                version: deferred.map_or(0, |p| p.resource.version()),
            },
        );
    }
    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &StrokeParams) {
        DeferredRenderPath::flush_scratch_of(path);
        let deferred = path.as_any().downcast_ref::<DeferredRenderPath>();
        if let Some(path) = deferred {
            path.resource.mark_drawn();
        }
        if !self.route() {
            return;
        }
        if let Some(top) = self.shadow.borrow_mut().last_mut() {
            top.has_clip = true;
        }
        self.buffer.lock().unwrap().append(
            RenderCmd::ClipStroke,
            &ClipStrokePod {
                path: DeferredRenderPath::id_of_path(path),
                version: deferred.map_or(0, |p| p.resource.version()),
                thickness: params.thickness,
                join: params.join as u8,
                cap: params.cap as u8,
                position: params.position as u8,
            },
        );
    }
    fn modulate_opacity(&mut self, opacity: f32) {
        if !self.route() {
            return;
        }
        {
            let mut stack = self.shadow.borrow_mut();
            let top = stack.last_mut().unwrap();
            top.modulated_opacity = (top.modulated_opacity * opacity).max(0.0);
        }
        self.buffer
            .lock()
            .unwrap()
            .append(RenderCmd::ModulateOpacity, &OpacityPod { opacity });
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        if !self.route() {
            return;
        }
        self.buffer.lock().unwrap().append(
            RenderCmd::ModulateColor,
            &ModulateColorPod {
                color,
                replace: u32::from(replace),
            },
        );
    }
    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        self.draw_image_with_additiveness(image, sampler, blend_mode, opacity, 0.0);
    }
    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        let image = self.image_id(image);
        if image == INVALID_RENDER_HANDLE {
            Self::warn_foreign("drawImage");
            return;
        }
        if !self.route() {
            return;
        }
        self.buffer.lock().unwrap().append(
            RenderCmd::DrawImage,
            &DrawImagePod {
                image,
                wrap_x: sampler.wrap_x as u8,
                wrap_y: sampler.wrap_y as u8,
                filter: sampler.filter as u8,
                blend_mode: blend_mode as u8,
                opacity,
                additiveness,
            },
        );
    }
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: LayerMaskMode,
    ) {
        let mask = self.image_id(mask);
        if mask == INVALID_RENDER_HANDLE {
            Self::warn_foreign("applyLayerMask");
            return;
        }
        if !self.route() {
            return;
        }
        self.buffer.lock().unwrap().append(
            RenderCmd::ApplyLayerMask,
            &ApplyLayerMaskPod {
                mask,
                wrap_x: sampler.wrap_x as u8,
                wrap_y: sampler.wrap_y as u8,
                filter: sampler.filter as u8,
                mode: mode as u8,
            },
        );
    }
    fn draw_image_mesh(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        self.draw_image_mesh_with_additiveness(
            image,
            sampler,
            vertices,
            uv_coords,
            indices,
            vertex_count,
            index_count,
            blend_mode,
            opacity,
            0.0,
        );
    }
    fn draw_image_mesh_instanced(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        instances: Option<&ImageMeshInstancesHandle>,
    ) {
        let Some(instances) = instances else {
            return;
        };
        let instances = instances.borrow();
        if instances.count() == 0 {
            return;
        }
        let image = self.image_id(image);
        fn downcast(buffer: Option<&dyn RenderBuffer>) -> Option<&DeferredRenderBuffer> {
            buffer.and_then(|b| b.as_any().downcast_ref::<DeferredRenderBuffer>())
        }
        let (Some(vertices), Some(uv_coords), Some(indices)) =
            (downcast(vertices), downcast(uv_coords), downcast(indices))
        else {
            Self::warn_foreign("drawImageMeshInstanced");
            return;
        };
        if image == INVALID_RENDER_HANDLE {
            Self::warn_foreign("drawImageMeshInstanced");
            return;
        }
        vertices.resource.mark_drawn();
        uv_coords.resource.mark_drawn();
        indices.resource.mark_drawn();
        let Some(instances) = instances
            .as_any()
            .downcast_ref::<DeferredImageMeshInstances>()
        else {
            Self::warn_foreign("drawImageMeshInstanced");
            return;
        };
        if !self.route() {
            return;
        }
        instances.resource.mark_drawn();
        self.buffer.lock().unwrap().append(
            RenderCmd::DrawImageMeshInstanced,
            &DrawImageMeshInstancedPod {
                image,
                vertices: vertices.resource.base.id,
                uv_coords: uv_coords.resource.base.id,
                indices: indices.resource.base.id,
                vertex_version: vertices.resource.version(),
                uv_version: uv_coords.resource.version(),
                index_version: indices.resource.version(),
                vertex_count,
                index_count,
                instances: instances.resource.base.id,
                instances_version: instances.resource.version(),
                wrap_x: sampler.wrap_x as u8,
                wrap_y: sampler.wrap_y as u8,
                filter: sampler.filter as u8,
            },
        );
    }
    fn draw_image_mesh_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        let image = self.image_id(image);
        fn downcast(buffer: Option<&dyn RenderBuffer>) -> Option<&DeferredRenderBuffer> {
            buffer.and_then(|b| b.as_any().downcast_ref::<DeferredRenderBuffer>())
        }
        let (Some(vertices), Some(uv_coords), Some(indices)) =
            (downcast(vertices), downcast(uv_coords), downcast(indices))
        else {
            Self::warn_foreign("drawImageMesh");
            return;
        };
        if image == INVALID_RENDER_HANDLE {
            Self::warn_foreign("drawImageMesh");
            return;
        }
        vertices.resource.mark_drawn();
        uv_coords.resource.mark_drawn();
        indices.resource.mark_drawn();
        if !self.route() {
            return;
        }
        self.buffer.lock().unwrap().append(
            RenderCmd::DrawImageMesh,
            &DrawImageMeshPod {
                image,
                vertices: vertices.resource.base.id,
                uv_coords: uv_coords.resource.base.id,
                indices: indices.resource.base.id,
                vertex_version: vertices.resource.version(),
                uv_version: uv_coords.resource.version(),
                index_version: indices.resource.version(),
                vertex_count,
                index_count,
                wrap_x: sampler.wrap_x as u8,
                wrap_y: sampler.wrap_y as u8,
                filter: sampler.filter as u8,
                blend_mode: blend_mode as u8,
                opacity,
                additiveness,
            },
        );
    }
}
