//! Direct owner for pinned `src/lua/renderer/lua_image.cpp`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, with_lent_lua_result, with_lent_vm_result};
use nux_render_api::{ImageFilter, ImageSampler, ImageWrap, RenderCanvasHandle, RenderImage};
use nux_runtime::{RuntimeImageAssetOwners, ScriptImage, ScriptImageAssets};

use super::logging_scripting_context::LoggingScriptingContext;
use super::userdata_tags::{
    self, HostFn, borrow_tagged, check_tagged_userdata, create_tagged_userdata_vm, get_string_arg,
    install_marker_tag, install_methods_and_meta_tag, push_cached_method, push_tagged_userdata,
};

struct ImageTagInstalled;

const IMAGE_METHODS_KEY: &str = "nuxie.image.methods";

fn ensure_image_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<ImageTagInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag(
        vm,
        userdata_tags::IMAGE,
        IMAGE_METHODS_KEY,
        &[("view", image_view as HostFn)],
        &[
            ("__index", image_index as HostFn),
            ("__namecall", image_namecall),
        ],
    )?;
    vm.set_app_data(ImageTagInstalled);
    Ok(())
}

struct ImageSamplerTagInstalled;

fn ensure_image_sampler_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<ImageSamplerTagInstalled>().is_some() {
        return Ok(());
    }
    install_marker_tag(vm, userdata_tags::IMAGE_SAMPLER)?;
    vm.set_app_data(ImageSamplerTagInstalled);
    Ok(())
}

pub(crate) fn create_scripted_image(lua: &Lua, image: ScriptedImage) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_image_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(image, userdata_tags::IMAGE)
}

pub(crate) fn create_scripted_image_vm(
    vm: &mut vm::Vm,
    image: ScriptedImage,
) -> std::result::Result<vm::AnyUserData, HostError> {
    if let Err(error) = ensure_image_tag(vm) {
        let _ = with_lent_vm_result(vm, || {
            drop(image);
            Ok(())
        });
        return Err(error.into());
    }
    create_tagged_userdata_vm(vm, image, userdata_tags::IMAGE)
}

#[derive(Clone, Default)]
struct ScriptedImageAssetOwners(Option<Arc<RuntimeImageAssetOwners>>);

#[derive(Clone, Default)]
struct ScriptedImageAssets(ScriptImageAssets);

impl ScriptedImageAssetOwners {
    fn install(lua: &Lua) {
        if lua.app_data_ref::<Self>().is_none() {
            lua.set_app_data(Self::default());
        }
    }

    fn set(lua: &Lua, owners: Arc<RuntimeImageAssetOwners>) {
        lua.set_app_data(Self(Some(owners)));
    }

    fn for_lua(lua: &Lua) -> Option<Arc<RuntimeImageAssetOwners>> {
        lua.app_data_ref::<Self>()
            .and_then(|owners| owners.0.clone())
    }
}

/// One Lua Image wrapper, whether sourced from a File ImageAsset identity,
/// an already-created render-factory image, or a video's current frame.
pub(crate) struct ScriptedImage {
    source: ImageSource,
    // Set when this image is a canvas's backing, so Image:view() imports
    // through the backend's canvas sampling wrap rather than the raw texture.
    source_canvas: Option<RenderCanvasHandle>,
    /// A canvas backing's GPU memory charge: the image keeps the backing.
    canvas_charge: Option<crate::gpu_canvas::ore::GpuCharge>,
    cached_gpu_view: RefCell<Option<nux_ore_metal::gpu_resource::AnyResourceHandle>>,
    // The frame the cached view was made from, for a video's picture.
    cached_frame: Cell<Option<usize>>,
}

enum ImageSource {
    Fixed(Rc<dyn RenderImage>),
    /// Always the frame an engine-agnostic video controller shows now, or its poster.
    VideoController(Rc<dyn nux_runtime::ScriptVideoController>),
}

impl ScriptedImage {
    pub(super) fn from_asset(lua: &Lua, identity: ScriptImage) -> Option<Self> {
        let asset_owners = ScriptedImageAssetOwners::for_lua(lua)?;
        let image = asset_owners.get(identity.asset_global_id())?;
        Some(Self::from_render_image_rc(image))
    }

    #[cfg(test)]
    pub(crate) fn from_render_image(image: Box<dyn RenderImage>) -> Self {
        Self::from_render_image_rc(Rc::from(image))
    }

    pub(crate) fn from_render_image_rc(image: Rc<dyn RenderImage>) -> Self {
        Self {
            source: ImageSource::Fixed(image),
            source_canvas: None,
            canvas_charge: None,
            cached_gpu_view: RefCell::new(None),
            cached_frame: Cell::new(None),
        }
    }

    pub(crate) fn from_render_canvas(
        canvas: RenderCanvasHandle,
        charge: Option<crate::gpu_canvas::ore::GpuCharge>,
    ) -> Result<Self> {
        let image = crate::SafeRefCell::safe_borrow(&*canvas)?.render_image();
        Ok(Self {
            source_canvas: Some(canvas),
            canvas_charge: charge,
            ..Self::from_render_image_rc(image)
        })
    }

    /// A picture that always shows the video controller's current frame.
    pub(crate) fn from_video_controller(video: Rc<dyn nux_runtime::ScriptVideoController>) -> Self {
        Self {
            source: ImageSource::VideoController(video),
            source_canvas: None,
            canvas_charge: None,
            cached_gpu_view: RefCell::new(None),
            cached_frame: Cell::new(None),
        }
    }

    fn current(&self) -> Option<Rc<dyn RenderImage>> {
        match &self.source {
            ImageSource::Fixed(image) => Some(Rc::clone(image)),
            ImageSource::VideoController(video) => video.render_image(),
        }
    }

    pub(super) fn render_image(&self) -> Result<Rc<dyn RenderImage>> {
        self.current()
            .ok_or_else(|| Error::runtime("the video has no frame to show yet"))
    }

    pub(super) fn with_render_image<R>(
        &self,
        callback: impl FnOnce(&dyn RenderImage) -> R,
    ) -> Result<R> {
        let image = self.render_image()?;
        Ok(callback(image.as_ref()))
    }

    /// The frame on show, for a video's picture.
    pub(crate) fn frame_identity(&self) -> Option<usize> {
        match &self.source {
            ImageSource::Fixed(_) => None,
            ImageSource::VideoController(_) => self.current().map(|image| image.image_identity()),
        }
    }

    /// A GPU view of the frame on show and that frame, made again when the
    /// frame moves on. None for a picture that is not a video's.
    pub(crate) fn video_texture_view(
        &self,
        lua: &Lua,
    ) -> Result<Option<(crate::gpu_canvas::ore::TextureView, usize)>> {
        if matches!(self.source, ImageSource::Fixed(_)) {
            return Ok(None);
        }
        let image = self.render_image()?;
        let frame = image.image_identity();
        if self.cached_frame.get() != Some(frame) {
            self.cached_gpu_view.replace(None);
            self.cached_frame.set(Some(frame));
        }
        let view =
            crate::gpu_canvas::ore::image_texture_view(lua, image, None, &self.cached_gpu_view)?;
        Ok(Some((view, frame)))
    }
}

fn check_image(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedImage>>, HostError> {
    check_tagged_userdata::<ScriptedImage>(ctx, 1, userdata_tags::IMAGE, "Image")
}

fn image_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_image(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"height".len())? else {
        return push_cached_method(ctx, IMAGE_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"width" => {
            // A video with no frame yet is a picture with no size.
            // Call host trait methods and drop any temporary `Rc<dyn RenderImage>`
            // inside the script panic boundary.
            let width = with_lent_vm_result(ctx, || {
                let this = borrow_tagged(&cell, "Image")?;
                Ok(this.current().map_or(0, |image| image.width()))
            })?;
            ctx.push(f64::from(width))?;
            Ok(1)
        }
        b"height" => {
            let height = with_lent_vm_result(ctx, || {
                let this = borrow_tagged(&cell, "Image")?;
                Ok(this.current().map_or(0, |image| image.height()))
            })?;
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, IMAGE_METHODS_KEY, key),
    }
}

fn image_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"view" => image_view(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of Image",
            String::from_utf8_lossy(&method)
        ))),
    }
}

// Upstream `image_index` returns `riveImageViewImpl` as a function, so
// scripts call `image:view()`.
fn image_view(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_image(ctx)?;
    let view = with_lent_lua_result(ctx, |lua| {
        let view = {
            let this = crate::SafeRefCell::safe_borrow(&*cell)?;
            if let Some((mut view, frame)) = this.video_texture_view(lua)? {
                // The view follows this picture, so a shader set up with it
                // once keeps sampling the frame on show.
                view.follows = Some((Rc::clone(&cell), frame));
                view
            } else {
                let mut view = crate::gpu_canvas::ore::image_texture_view(
                    lua,
                    this.render_image()?,
                    this.source_canvas.as_ref(),
                    &this.cached_gpu_view,
                )?;
                view.charge = this.canvas_charge.clone();
                view
            }
        };
        Ok(crate::gpu_canvas::ore::create_texture_view(lua, view)?
            .raw()
            .clone())
    })?;
    ctx.push(view)?;
    Ok(1)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScriptedImageSampler(pub(crate) ImageSampler);

fn image_sampler_constructor(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let wrap_x = get_string_arg(ctx, 1)?;
    let wrap_y = get_string_arg(ctx, 2)?;
    let filter = get_string_arg(ctx, 3)?;
    let parse_wrap = |value: &str| match value {
        "clamp" => Ok(ImageWrap::Clamp),
        "repeat" => Ok(ImageWrap::Repeat),
        "mirror" => Ok(ImageWrap::Mirror),
        other => Err(HostError::new(format!(
            "'{other}' is not a valid ImageWrap"
        ))),
    };
    let filter = match filter.as_str() {
        "bilinear" => ImageFilter::Bilinear,
        "nearest" => ImageFilter::Nearest,
        other => {
            return Err(HostError::new(format!(
                "'{other}' is not a valid ImageFilter"
            )));
        }
    };
    let sampler = ScriptedImageSampler(ImageSampler {
        wrap_x: parse_wrap(&wrap_x)?,
        wrap_y: parse_wrap(&wrap_y)?,
        filter,
    });
    ensure_image_sampler_tag(ctx)?;
    push_tagged_userdata(ctx, sampler, userdata_tags::IMAGE_SAMPLER)
}

pub(crate) fn install_image_globals(lua: &Lua) -> Result<()> {
    ScriptedImageAssetOwners::install(lua);
    if lua.app_data_ref::<ScriptedImageAssets>().is_none() {
        lua.set_app_data(ScriptedImageAssets::default());
    }
    lua.with_vm(|vm| {
        let ctor = userdata_tags::create_guarded_host_function(
            vm,
            "ImageSampler",
            image_sampler_constructor,
        )?;
        vm.globals()?.raw_set(vm, "ImageSampler", ctor)?;
        Ok(())
    })
}

pub(super) fn set_image_asset_owners(lua: &Lua, owners: Arc<RuntimeImageAssetOwners>) {
    ScriptedImageAssetOwners::set(lua, owners);
}

pub(super) fn set_script_image_assets(lua: &Lua, assets: ScriptImageAssets) {
    lua.set_app_data(ScriptedImageAssets(assets));
}

pub(super) fn script_image_asset_named(lua: &Lua, name: &str) -> Option<ScriptImage> {
    lua.app_data_ref::<ScriptedImageAssets>()
        .and_then(|assets| assets.0.named(name))
}

#[derive(Clone, Default)]
struct ImageLookupReports(Rc<RefCell<BTreeSet<(String, bool)>>>);

/// Report a nil `context:image(name)` once per name through the VM log, so a
/// host can show why a drawable drew nothing. An undecoded image is logged at
/// info level because it usually resolves within a frame or two; a name with
/// no asset is a warning that lists the names the file does carry. The
/// undecoded wording matches the Rive editor's own message.
pub(super) fn report_image_lookup_miss(lua: &Lua, name: &str, undecoded: bool) {
    let reports = match lua.app_data_ref::<ImageLookupReports>() {
        Some(reports) => reports.clone(),
        None => {
            let reports = ImageLookupReports::default();
            lua.set_app_data(reports.clone());
            reports
        }
    };
    if !reports
        .0
        .try_borrow_mut()
        .is_ok_and(|mut reports| reports.insert((name.to_owned(), undecoded)))
    {
        return;
    }
    let Some(logging) = LoggingScriptingContext::for_lua(lua) else {
        return;
    };
    if undecoded {
        logging.begin_line();
        logging.append(
            format!(
                "context:image(\"{name}\") has no decoded image (GPU-compressed format or still loading)"
            )
            .as_bytes(),
        );
        logging.end_line();
        return;
    }
    let names = lua
        .app_data_ref::<ScriptedImageAssets>()
        .map(|assets| {
            assets
                .0
                .names()
                .map(|name| format!("\"{name}\""))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let message = if names.is_empty() {
        format!("context:image(\"{name}\") found no image asset; this file has no image assets")
    } else {
        format!(
            "context:image(\"{name}\") found no image asset with that name; available: {}",
            names.join(", ")
        )
    };
    logging.print_warning(message.as_bytes());
}

#[derive(Clone, Default)]
struct ShaderLookupReports(Rc<RefCell<BTreeSet<(String, String)>>>);

/// Report a nil `context:shader(name)` once per name and reason through the
/// VM log, so a host can show why a GPU drawable drew nothing. Upstream
/// returns nil silently; the line is observability only.
pub(crate) fn report_shader_lookup_miss(lua: &Lua, name: &str, reason: &str) {
    let reports = match lua.app_data_ref::<ShaderLookupReports>() {
        Some(reports) => reports.clone(),
        None => {
            let reports = ShaderLookupReports::default();
            lua.set_app_data(reports.clone());
            reports
        }
    };
    if !reports
        .0
        .try_borrow_mut()
        .is_ok_and(|mut reports| reports.insert((name.to_owned(), reason.to_owned())))
    {
        return;
    }
    let Some(logging) = LoggingScriptingContext::for_lua(lua) else {
        return;
    };
    logging.print_warning(format!("context:shader(\"{name}\") is nil: {reason}").as_bytes());
}

pub(super) fn create_asset_image(lua: &Lua, image: ScriptImage) -> Result<Option<AnyUserData>> {
    ScriptedImage::from_asset(lua, image)
        .map(|image| create_scripted_image(lua, image))
        .transpose()
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use nux_render_api::{
        ColorInt, Factory, FillRule, GpuCanvasError, Mat2D, PersistentFactory, RawPath,
        RecordingFactory, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderPaint,
        RenderPath, RenderShader,
    };

    use crate::vm::{RoutedTestFactory, ScriptVm};

    #[derive(Clone, Default)]
    struct TestImage(Rc<()>, nux_render_api::RenderImageSizeState);

    impl RenderImage for TestImage {
        fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
            &self.1
        }

        fn retain_image(&self) -> Rc<dyn RenderImage> {
            Rc::new(self.clone())
        }
        fn image_identity(&self) -> usize {
            Rc::as_ptr(&self.0) as usize
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn width(&self) -> u32 {
            self.1.visible_width(7)
        }

        fn height(&self) -> u32 {
            self.1.visible_height(11)
        }

        fn uv_transform(&self) -> Mat2D {
            Mat2D::IDENTITY
        }
    }

    struct ImageViewFactory(RecordingFactory);

    impl Factory for ImageViewFactory {
        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.0.make_render_buffer(buffer_type, flags, size_in_bytes)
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
            self.0.make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }

        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.0.make_radial_gradient(cx, cy, radius, colors, stops)
        }

        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.0.make_render_path(path, fill_rule)
        }

        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.0.make_empty_render_path()
        }

        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.0.make_render_paint()
        }

        fn decode_image(
            &mut self,
            data: &[u8],
        ) -> std::result::Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
            self.0.decode_image(data)
        }

        fn make_gpu_canvas_image_view(
            &mut self,
            image: Rc<dyn RenderImage>,
        ) -> std::result::Result<Rc<dyn RenderImage>, GpuCanvasError> {
            Ok(image)
        }
    }

    #[test]
    fn image_members_include_a_cached_renderer_backed_gpu_view() {
        let vm = ScriptVm::new();
        let mut recorder =
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None);
        recorder.setCanvasRegistry(Some(Rc::new(RefCell::new(
            nux_renderer::deferred::cmd::foreign_image_registry::ForeignImageRegistry::default(),
        ))));
        let mut factory = PersistentFactory::new(RoutedTestFactory {
            inner: ImageViewFactory(RecordingFactory::new()),
            ore: Some(Rc::new(RefCell::new(recorder))),
            canvas_host: None,
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        let image = create_scripted_image(
            lua,
            ScriptedImage::from_render_image_rc(Rc::new(TestImage::default())),
        )
        .unwrap();
        lua.globals().set("image", image).unwrap();

        assert_eq!(lua.load("return image.width").eval::<u32>().unwrap(), 7);
        assert_eq!(lua.load("return image.height").eval::<u32>().unwrap(), 11);
        assert!(lua.load("image.width = 3").exec().is_err());
        assert!(lua.load("image.height = 5").exec().is_err());
        let format: String = lua
            .load(
                "local first = image:view()\n\
                 local second = image:view()\n\
                 return first.format",
            )
            .eval()
            .unwrap();
        assert_eq!(format, "rgba8unorm");
        assert_eq!(
            lua.load("return type(image.view)")
                .eval::<String>()
                .unwrap(),
            "function",
            "view is a method, as upstream: scripts call image:view()"
        );

        let image = lua.globals().get::<AnyUserData>("image").unwrap();
        let image = image.borrow::<ScriptedImage>().unwrap();
        let cached = image.cached_gpu_view.borrow().as_ref().unwrap().clone();
        let view = cached.textureViewBase().unwrap();
        assert_eq!(view.texture().width(), Some(7));
        assert_eq!(view.texture().height(), Some(11));

        let lua = Lua::new();
        lua.globals()
            .set(
                "image",
                create_scripted_image(
                    &lua,
                    ScriptedImage::from_render_image(Box::new(TestImage::default())),
                )
                .unwrap(),
            )
            .unwrap();
        let error = lua
            .load("return image:view()")
            .eval::<AnyUserData>()
            .expect_err("Image:view requires the active renderer context");
        assert!(
            error
                .to_string()
                .contains("GPU context not available for Image:view()")
        );
    }
}
