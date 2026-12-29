//! Host-facing session and player facade (`EngineFile` & `EnginePlayer`).
//!
//! Bridges `nux-engine`'s flat [`Scene`] to embedding hosts (`nux-capi`,
//! native SDKs, Editor / WASM) with zero `mechanical_port` dependency:
//! - [`EngineFile`] owns named & indexed assets (fonts, images, videos, scripts)
//!   and artboard definitions (either empty CSS-mode surfaces or `.riv` artboards
//!   lowered by `nux-riv-convert`).
//! - [`EnginePlayer`] wraps a [`Scene`], lazily syncs late-arriving file assets
//!   before `step()` / `draw()`, executes the transactional multi-round
//!   [`EngineDriver`] loop (up to [`MAX_DRIVER_ROUNDS`] = 8), and returns a
//!   complete [`EngineStepOutput`] matching `nux_player_step`.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_PLAYER_ID: AtomicU64 = AtomicU64::new(1);

use nux_kernels::math::aabb::Aabb;
use nux_kernels::text::text_engine::FontRef;
use nux_render_api::{Factory, RenderImage, Renderer};

use crate::compact_map::{CompactStringHashMap, CompactU64HashSet};
use crate::draw_order::{DrawOp, InterleavedDrawOp};
use crate::haptic::EngineHapticCommand;
use crate::id::{NodeIdx, ObjectRef};
use crate::model3d::{BakedModel3d, Model3dTable};
use crate::motion::StateChangeReport;
use crate::nxcb::BorrowedValue;
use crate::scene::{
    AdvanceStats, ApplyError, BatchReceipt, EngineTextEdit, FrameDrawStats, PressReport, Scene,
};
use crate::scene3d::{Scene3dAudioCommand, ScriptEventReport};
use crate::script::ScriptArtboardTemplate;
use crate::scroll::SwipeReport;
use crate::semantics::SemanticNodeSnapshot;
use crate::video::VideoAssetEntry;

/// Maximum driver rounds executed in a single [`EnginePlayer::step`] call
/// (matching `NUX_PLAYER_DRIVER_MAX_ROUNDS`).
pub const MAX_DRIVER_ROUNDS: usize = 8;

/// Error returned by [`EngineFile`] / [`EnginePlayer`] lifecycle operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerError {
    ArtboardOutOfRange { index: usize, count: usize },
    InvalidSize,
    InitCommandFailed(String),
    DriverFault(String),
}

impl std::fmt::Display for PlayerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ArtboardOutOfRange { index, count } => {
                write!(f, "artboard index {index} out of range (count {count})")
            }
            Self::InvalidSize => write!(f, "artboard width and height must be finite and >= 0"),
            Self::InitCommandFailed(msg) => write!(f, "initial artboard NXCB failed: {msg}"),
            Self::DriverFault(msg) => write!(f, "host driver fault: {msg}"),
        }
    }
}

impl std::error::Error for PlayerError {}

/// Metadata for a linear animation or state machine defined inside an artboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineMotionMeta {
    pub name: String,
    pub definition_id: u64,
    pub is_state_machine: bool,
    /// Ordered target `CommandId`s corresponding to remapped `KeyedObject::objectId` slots `0..N`.
    pub targets: Vec<u64>,
}

/// One artboard template stored inside an [`EngineFile`].
#[derive(Clone, Debug)]
pub struct EngineArtboardDef {
    pub name: String,
    pub width: f32,
    pub height: f32,
    /// Optional initial `NXCB` command buffer applied when instantiating this artboard
    /// (empty for `EngineFile::new_empty`, populated by `nux-riv-convert` for `.riv` files).
    pub init_nxcb: Vec<u8>,
    pub animations: Vec<EngineMotionMeta>,
    pub state_machines: Vec<EngineMotionMeta>,
    /// Authored default state machine index (`Artboard.defaultStateMachineId`), if valid.
    pub default_state_machine_index: Option<usize>,
}

impl EngineArtboardDef {
    pub fn empty(name: impl Into<String>, width: f32, height: f32) -> Self {
        Self {
            name: name.into(),
            width,
            height,
            init_nxcb: Vec::new(),
            animations: Vec::new(),
            state_machines: vec![EngineMotionMeta {
                name: "main".to_owned(),
                definition_id: 0,
                is_state_machine: true,
                targets: Vec::new(),
            }],
            default_state_machine_index: None,
        }
    }
}

#[derive(Clone)]
struct StoredFont {
    asset_id: u32,
    name: String,
    font: FontRef,
}

#[derive(Clone)]
struct StoredImage {
    asset_id: u32,
    name: String,
    image: Option<Rc<dyn RenderImage>>,
    width: f32,
    height: f32,
}

#[derive(Clone)]
struct StoredVideo {
    name: String,
    entry: VideoAssetEntry,
}

#[derive(Clone)]
struct StoredScript {
    asset_id: u32,
    name: String,
    bytecode: Vec<u8>,
}

#[derive(Clone)]
struct StoredShader {
    asset_id: u32,
    name: String,
    bytes: Vec<u8>,
    provenance: Option<nux_render_api::GpuCanvasShaderProvenance>,
}

#[derive(Clone)]
struct StoredModel3d {
    asset_id: u32,
    name: String,
    bytes: Option<Vec<u8>>,
    baked: Rc<RefCell<Option<Result<Arc<BakedModel3d>, String>>>>,
    revision: u64,
}

impl StoredModel3d {
    fn baked_or_bake(&self) -> Option<Arc<BakedModel3d>> {
        let mut slot = self.baked.borrow_mut();
        let entry = slot.get_or_insert_with(|| {
            let Some(bytes) = self.bytes.as_deref() else {
                return Err("missing raw GLB bytes".to_owned());
            };
            Model3dTable::bake_glb(bytes)
        });
        entry.as_ref().ok().map(Arc::clone)
    }
}

/// Shared mutable asset store owned by [`EngineFile`] and observed by live
/// [`EnginePlayer`] instances so late-arriving `register_*` calls take effect
/// automatically on the next `step()` or `draw()`.
#[derive(Default)]
struct EngineAssetStore {
    revision: u64,
    models3d_revision: u64,
    next_asset_id: u32,
    fonts: Vec<StoredFont>,
    font_by_name: CompactStringHashMap<usize>,
    default_font: Option<FontRef>,
    images: Vec<StoredImage>,
    image_by_name: CompactStringHashMap<usize>,
    videos: Vec<StoredVideo>,
    video_by_name: CompactStringHashMap<usize>,
    scripts: Vec<StoredScript>,
    script_by_name: CompactStringHashMap<usize>,
    shaders: Vec<StoredShader>,
    shader_by_name: CompactStringHashMap<usize>,
    models3d: Vec<StoredModel3d>,
    model3d_by_name: CompactStringHashMap<usize>,
    artboard_templates: Vec<ScriptArtboardTemplate>,
    artboard_template_by_name: CompactStringHashMap<usize>,
}

impl EngineAssetStore {
    fn alloc_id(&mut self) -> u32 {
        let id = self.next_asset_id;
        self.next_asset_id = self.next_asset_id.saturating_add(1);
        id
    }

    fn note_external_id(&mut self, asset_id: u32) {
        if asset_id >= self.next_asset_id {
            self.next_asset_id = asset_id.saturating_add(1);
        }
    }

    fn register_font(
        &mut self,
        explicit_id: Option<u32>,
        name: &str,
        font: FontRef,
    ) -> (u32, bool) {
        if let Some(&slot) = self.font_by_name.get(name) {
            let entry = &mut self.fonts[slot];
            entry.font = font;
            self.revision = self.revision.saturating_add(1);
            return (entry.asset_id, false);
        }
        let asset_id = match explicit_id {
            Some(id) => {
                self.note_external_id(id);
                id
            }
            None => self.alloc_id(),
        };
        let slot = self.fonts.len();
        self.fonts.push(StoredFont {
            asset_id,
            name: name.to_owned(),
            font,
        });
        self.font_by_name.insert(name.to_owned(), slot);
        self.revision = self.revision.saturating_add(1);
        (asset_id, true)
    }

    fn register_image(
        &mut self,
        explicit_id: Option<u32>,
        name: &str,
        image: Option<Rc<dyn RenderImage>>,
        width: f32,
        height: f32,
    ) -> (u32, bool) {
        if let Some(&slot) = self.image_by_name.get(name) {
            let entry = &mut self.images[slot];
            entry.image = image;
            entry.width = width;
            entry.height = height;
            self.revision = self.revision.saturating_add(1);
            return (entry.asset_id, false);
        }
        let asset_id = match explicit_id {
            Some(id) => {
                self.note_external_id(id);
                id
            }
            None => self.alloc_id(),
        };
        let slot = self.images.len();
        self.images.push(StoredImage {
            asset_id,
            name: name.to_owned(),
            image,
            width,
            height,
        });
        self.image_by_name.insert(name.to_owned(), slot);
        self.revision = self.revision.saturating_add(1);
        (asset_id, true)
    }

    fn register_video(&mut self, name: &str, mut entry: VideoAssetEntry) -> (u32, bool) {
        if let Some(&slot) = self.video_by_name.get(name) {
            let existing_id = self.videos[slot].entry.asset_id;
            entry.asset_id = existing_id;
            self.videos[slot].entry = entry;
            self.revision = self.revision.saturating_add(1);
            return (existing_id, false);
        }
        if entry.asset_id == u32::MAX {
            entry.asset_id = self.alloc_id();
        } else {
            self.note_external_id(entry.asset_id);
        }
        let asset_id = entry.asset_id;
        let slot = self.videos.len();
        self.videos.push(StoredVideo {
            name: name.to_owned(),
            entry,
        });
        self.video_by_name.insert(name.to_owned(), slot);
        self.revision = self.revision.saturating_add(1);
        (asset_id, true)
    }

    fn register_script(
        &mut self,
        explicit_id: Option<u32>,
        name: &str,
        bytecode: Vec<u8>,
    ) -> (u32, bool) {
        if let Some(&slot) = self.script_by_name.get(name) {
            let entry = &mut self.scripts[slot];
            entry.bytecode = bytecode;
            self.revision = self.revision.saturating_add(1);
            return (entry.asset_id, false);
        }
        let asset_id = match explicit_id {
            Some(id) => {
                self.note_external_id(id);
                id
            }
            None => self.alloc_id(),
        };
        let slot = self.scripts.len();
        self.scripts.push(StoredScript {
            asset_id,
            name: name.to_owned(),
            bytecode,
        });
        self.script_by_name.insert(name.to_owned(), slot);
        self.revision = self.revision.saturating_add(1);
        (asset_id, true)
    }

    fn register_shader(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        provenance: Option<nux_render_api::GpuCanvasShaderProvenance>,
    ) -> (u32, bool) {
        if let Some(&slot) = self.shader_by_name.get(name) {
            let entry = &mut self.shaders[slot];
            entry.bytes = bytes;
            entry.provenance = provenance;
            self.revision = self.revision.saturating_add(1);
            return (entry.asset_id, false);
        }
        let asset_id = self.alloc_id();
        let slot = self.shaders.len();
        self.shaders.push(StoredShader {
            asset_id,
            name: name.to_owned(),
            bytes,
            provenance,
        });
        self.shader_by_name.insert(name.to_owned(), slot);
        self.revision = self.revision.saturating_add(1);
        (asset_id, true)
    }

    fn register_model3d(
        &mut self,
        explicit_id: Option<u32>,
        name: &str,
        bytes: Option<Vec<u8>>,
        prebaked: Option<Arc<BakedModel3d>>,
    ) -> (u32, bool) {
        self.revision = self.revision.saturating_add(1);
        self.models3d_revision = self.models3d_revision.saturating_add(1);
        let entry_rev = self.models3d_revision;
        if let Some(id) = explicit_id {
            if let Some(slot) = self.models3d.iter().position(|e| e.asset_id == id) {
                let prev_name = std::mem::replace(&mut self.models3d[slot].name, name.to_owned());
                if !prev_name.is_empty()
                    && prev_name != name
                    && self.model3d_by_name.get(&prev_name) == Some(&slot)
                {
                    self.model3d_by_name.remove(&prev_name);
                }
                let entry = &mut self.models3d[slot];
                let same_bytes = entry
                    .bytes
                    .as_ref()
                    .is_some_and(|prev| bytes.as_ref() == Some(prev));
                entry.bytes = bytes;
                if let Some(baked) = prebaked {
                    entry.baked = Rc::new(RefCell::new(Some(Ok(baked))));
                } else if !same_bytes {
                    entry.baked = Rc::new(RefCell::new(None));
                }
                entry.revision = entry_rev;
                if !name.is_empty() {
                    self.model3d_by_name.insert(name.to_owned(), slot);
                }
                return (entry.asset_id, false);
            }
            self.note_external_id(id);
            let slot = self.models3d.len();
            self.models3d.push(StoredModel3d {
                asset_id: id,
                name: name.to_owned(),
                bytes,
                baked: Rc::new(RefCell::new(prebaked.map(Ok))),
                revision: entry_rev,
            });
            if !name.is_empty() {
                self.model3d_by_name.insert(name.to_owned(), slot);
            }
            return (id, true);
        }
        if !name.is_empty()
            && let Some(&slot) = self.model3d_by_name.get(name)
        {
            let entry = &mut self.models3d[slot];
            let same_bytes = entry
                .bytes
                .as_ref()
                .is_some_and(|prev| bytes.as_ref() == Some(prev));
            entry.bytes = bytes;
            if let Some(baked) = prebaked {
                entry.baked = Rc::new(RefCell::new(Some(Ok(baked))));
            } else if !same_bytes {
                entry.baked = Rc::new(RefCell::new(None));
            }
            entry.revision = entry_rev;
            return (entry.asset_id, false);
        }
        let asset_id = self.alloc_id();
        let slot = self.models3d.len();
        self.models3d.push(StoredModel3d {
            asset_id,
            name: name.to_owned(),
            bytes,
            baked: Rc::new(RefCell::new(prebaked.map(Ok))),
            revision: entry_rev,
        });
        if !name.is_empty() {
            self.model3d_by_name.insert(name.to_owned(), slot);
        }
        (asset_id, true)
    }

    fn find_cached_baked_model3d(
        &self,
        explicit_id: Option<u32>,
        name: &str,
        bytes: &[u8],
    ) -> Option<Arc<BakedModel3d>> {
        let slot = if let Some(id) = explicit_id {
            self.models3d.iter().position(|e| e.asset_id == id)
        } else if !name.is_empty() {
            self.model3d_by_name.get(name).copied()
        } else {
            None
        }?;
        let entry = self.models3d.get(slot)?;
        if entry.bytes.as_deref() != Some(bytes) {
            return None;
        }
        entry
            .baked
            .borrow()
            .as_ref()
            .and_then(|res| res.as_ref().ok().map(Arc::clone))
    }

    fn register_model3d_validated(
        &mut self,
        explicit_id: Option<u32>,
        name: &str,
        bytes: &[u8],
    ) -> Result<(u32, bool), String> {
        let baked = if let Some(cached) = self.find_cached_baked_model3d(explicit_id, name, bytes) {
            cached
        } else {
            Model3dTable::bake_glb(bytes)?
        };
        Ok(self.register_model3d(explicit_id, name, Some(bytes.to_vec()), Some(baked)))
    }

    fn register_artboard_template(&mut self, template: ScriptArtboardTemplate) {
        if let Some(&slot) = self.artboard_template_by_name.get(&template.name) {
            self.artboard_templates[slot] = template;
        } else {
            let slot = self.artboard_templates.len();
            self.artboard_template_by_name
                .insert(template.name.clone(), slot);
            self.artboard_templates.push(template);
        }
        self.revision = self.revision.saturating_add(1);
    }

    fn sync_models3d_into_scene(&self, scene: &mut Scene) {
        if self.models3d.is_empty() {
            return;
        }
        let update_scene3d_entries = scene.scene3d.has_active_worlds();
        let mut changed_ids = CompactU64HashSet::new();
        for (slot, m) in self.models3d.iter().enumerate() {
            if let Some(baked) = m.baked_or_bake() {
                // Only bind `m.name` when this slot is still the authoritative owner
                // in `model3d_by_name` so replaying vector order after a rename never
                // lets an older entry steal the name from its current owner.
                let effective_name =
                    if !m.name.is_empty() && self.model3d_by_name.get(&m.name) == Some(&slot) {
                        m.name.clone()
                    } else {
                        String::new()
                    };
                if scene.register_baked_model3d_asset_revision_deferred(
                    m.asset_id,
                    effective_name,
                    baked,
                    m.revision,
                    update_scene3d_entries,
                ) {
                    changed_ids.insert(m.asset_id);
                }
            } else if scene.evict_superseded_model3d_asset(m.asset_id, m.revision) {
                changed_ids.insert(m.asset_id);
            }
        }
        scene.finish_bulk_model3d_sync(&changed_ids);
    }

    fn evict_superseded_models3d_in_scene(&self, scene: &mut Scene) {
        if !scene.has_cached_models3d() {
            return;
        }
        for m in &self.models3d {
            let _ = scene.evict_superseded_model3d_asset(m.asset_id, m.revision);
        }
    }

    fn sync_into_scene(&self, scene: &mut Scene) {
        self.sync_into_scene_with_models(scene, true);
    }

    fn sync_assets_without_instantiating(&self, scene: &mut Scene, sync_models: bool) {
        if let Some(default_font) = self.default_font.as_ref() {
            scene.set_default_font(Arc::clone(default_font));
        }
        for f in &self.fonts {
            scene.register_named_font(f.asset_id, f.name.clone(), Arc::clone(&f.font));
        }
        for img in &self.images {
            if let Some(image) = img.image.as_ref() {
                scene.register_named_image_sized(
                    img.asset_id,
                    img.name.clone(),
                    Rc::clone(image),
                    img.width,
                    img.height,
                );
            } else {
                scene.register_image_placeholder_sized(
                    img.asset_id,
                    img.name.clone(),
                    img.width,
                    img.height,
                );
            }
        }
        for vid in &self.videos {
            scene.register_named_video_asset(vid.name.clone(), vid.entry.clone());
        }
        for tpl in &self.artboard_templates {
            scene.register_artboard_template(tpl.clone());
        }
        for sc in &self.scripts {
            if !scene
                .scene3d
                .script_matches(sc.asset_id, &sc.name, &sc.bytecode)
                || !scene
                    .scripts
                    .asset_matches(sc.asset_id, &sc.name, &sc.bytecode)
            {
                scene.stage_script_bytecode(sc.asset_id, sc.name.clone(), sc.bytecode.clone());
            }
        }
        for sh in &self.shaders {
            if !scene.shaders.asset_matches(
                sh.asset_id,
                &sh.name,
                &sh.bytes,
                sh.provenance.as_ref(),
            ) {
                let _ = scene.register_shader_asset_with_provenance(
                    sh.asset_id,
                    sh.name.clone(),
                    sh.bytes.clone(),
                    sh.provenance.clone(),
                );
            }
        }
        if sync_models {
            self.sync_models3d_into_scene(scene);
        }
    }

    fn sync_into_scene_with_models(&self, scene: &mut Scene, sync_models: bool) {
        self.sync_assets_without_instantiating(scene, sync_models);
        // Instantiate pending script / Scene3D controllers AFTER scripts, shaders,
        // and models have all been synchronized so `init(self)` sees every asset.
        scene.instantiate_pending_scripts();
    }
}

/// Command-tree runtime file owning artboard definitions and named/indexed assets.
#[derive(Clone)]
pub struct EngineFile {
    artboards: Rc<RefCell<Vec<EngineArtboardDef>>>,
    assets: Rc<RefCell<EngineAssetStore>>,
}

impl EngineFile {
    /// Construct an empty CSS-mode file with one default artboard `"main"`
    /// (matching `nux_file_new_empty`).
    pub fn new_empty(width: f32, height: f32) -> Result<Self, PlayerError> {
        if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
            return Err(PlayerError::InvalidSize);
        }
        Ok(Self {
            artboards: Rc::new(RefCell::new(vec![EngineArtboardDef::empty(
                "main", width, height,
            )])),
            assets: Rc::new(RefCell::new(EngineAssetStore::default())),
        })
    }

    /// Construct an [`EngineFile`] from artboard definitions (e.g. converted from `.riv`
    /// by `nux-riv-convert`).
    pub fn from_artboards(artboards: Vec<EngineArtboardDef>) -> Self {
        Self {
            artboards: Rc::new(RefCell::new(artboards)),
            assets: Rc::new(RefCell::new(EngineAssetStore::default())),
        }
    }

    /// Append a new empty CSS-mode artboard and return its index.
    pub fn add_empty_artboard(
        &mut self,
        name: impl Into<String>,
        width: f32,
        height: f32,
    ) -> Result<usize, PlayerError> {
        if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
            return Err(PlayerError::InvalidSize);
        }
        let mut artboards = self.artboards.borrow_mut();
        let idx = artboards.len();
        artboards.push(EngineArtboardDef::empty(name, width, height));
        Ok(idx)
    }

    #[inline]
    pub fn artboard_count(&self) -> usize {
        self.artboards.borrow().len()
    }

    pub fn artboard(&self, index: usize) -> Option<EngineArtboardDef> {
        self.artboards.borrow().get(index).cloned()
    }

    pub fn artboard_index_by_name(&self, name: &str) -> Option<usize> {
        self.artboards.borrow().iter().position(|a| a.name == name)
    }

    /// Push all currently registered file assets (fonts, images, placeholders,
    /// videos, artboard templates, scripts) into `scene`.
    pub fn sync_into_scene(&self, scene: &mut Scene) {
        self.assets.borrow().sync_into_scene(scene);
    }

    /// Set a fallback font used when a `TextStyle` does not name a specific font asset.
    pub fn set_default_font(&mut self, font: FontRef) {
        let mut store = self.assets.borrow_mut();
        store.default_font = Some(font);
        store.revision = store.revision.saturating_add(1);
    }

    /// Register or update a decoded font asset by name. Returns `(asset_id, is_new)`.
    pub fn register_font(&mut self, name: &str, font: FontRef) -> (u32, bool) {
        self.assets.borrow_mut().register_font(None, name, font)
    }

    /// Register or update a decoded font asset with an explicit numeric `asset_id` and `name`.
    pub fn register_font_with_id(
        &mut self,
        asset_id: u32,
        name: &str,
        font: FontRef,
    ) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_font(Some(asset_id), name, font)
    }

    /// Register or update a decoded GPU image asset by name. Returns `(asset_id, is_new)`.
    pub fn register_image(&mut self, name: &str, image: Rc<dyn RenderImage>) -> (u32, bool) {
        let w = image.width() as f32;
        let h = image.height() as f32;
        self.assets
            .borrow_mut()
            .register_image(None, name, Some(image), w, h)
    }

    /// Register or update a decoded GPU image asset with optional declared intrinsic
    /// `(width, height)` override when finite and `> 0.0` (matching `File::register_image`).
    pub fn register_image_sized(
        &mut self,
        name: &str,
        image: Rc<dyn RenderImage>,
        width: f32,
        height: f32,
    ) -> (u32, bool) {
        let w = if width.is_finite() && width > 0.0 {
            width
        } else {
            image.width() as f32
        };
        let h = if height.is_finite() && height > 0.0 {
            height
        } else {
            image.height() as f32
        };
        self.assets
            .borrow_mut()
            .register_image(None, name, Some(image), w, h)
    }

    /// Reserve a named image placeholder slot before decoded bytes arrive.
    pub fn register_image_placeholder(
        &mut self,
        name: &str,
        width: f32,
        height: f32,
    ) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_image(None, name, None, width, height)
    }

    /// Reserve a named image placeholder slot if no image with `name` is registered yet.
    pub fn register_image_placeholder_if_missing(&self, name: &str, width: f32, height: f32) {
        if name.is_empty() {
            return;
        }
        let mut store = self.assets.borrow_mut();
        if !store.image_by_name.contains_key(name) {
            store.register_image(None, name, None, width, height);
        }
    }

    /// Reserve a named video placeholder entry if no video with `name` is registered yet.
    pub fn register_video_placeholder_if_missing(&self, name: &str) {
        self.register_video_placeholder_sized_if_missing(name, 0.0, 0.0);
    }

    /// Reserve a named video placeholder entry with declared intrinsic `(width, height)`
    /// if no video with `name` is registered yet.
    pub fn register_video_placeholder_sized_if_missing(&self, name: &str, width: f32, height: f32) {
        if name.is_empty() {
            return;
        }
        let mut store = self.assets.borrow_mut();
        if !store.video_by_name.contains_key(name) {
            let id = store.alloc_id();
            store.register_video(
                name,
                VideoAssetEntry {
                    asset_id: id,
                    source_key: name.to_owned(),
                    content_type: "video/mp4".to_owned(),
                    duration: 0.0,
                    width: if width.is_finite() && width > 0.0 {
                        width
                    } else {
                        0.0
                    },
                    height: if height.is_finite() && height > 0.0 {
                        height
                    } else {
                        0.0
                    },
                    encoded_bytes: None,
                },
            );
        }
    }

    pub fn has_image(&self, name: &str) -> bool {
        self.assets.borrow().image_by_name.contains_key(name)
    }

    pub fn has_video(&self, name: &str) -> bool {
        self.assets.borrow().video_by_name.contains_key(name)
    }

    pub fn has_script(&self, name: &str) -> bool {
        self.assets.borrow().script_by_name.contains_key(name)
    }

    pub fn has_shader(&self, name: &str) -> bool {
        self.assets.borrow().shader_by_name.contains_key(name)
    }

    pub fn has_model3d(&self, name: &str) -> bool {
        self.assets.borrow().model3d_by_name.contains_key(name)
    }

    /// Register or update a decoded GPU image asset with an explicit numeric `asset_id` and `name`.
    pub fn register_image_with_id(
        &mut self,
        asset_id: u32,
        name: &str,
        image: Rc<dyn RenderImage>,
    ) -> (u32, bool) {
        let w = image.width() as f32;
        let h = image.height() as f32;
        self.assets
            .borrow_mut()
            .register_image(Some(asset_id), name, Some(image), w, h)
    }

    /// Register or update shader payload bytes by name without native Metal/Vulkan
    /// provenance (portable WebGPU/WebGL2 path). Returns `(asset_id, is_new)`.
    pub fn register_shader(&mut self, name: &str, bytes: Vec<u8>) -> (u32, bool) {
        self.assets.borrow_mut().register_shader(name, bytes, None)
    }

    /// Register or update shader payload bytes by name with optional host-issued
    /// [`nux_render_api::GpuCanvasShaderProvenance`] authorizing native Metal/Vulkan
    /// execution. Returns `(asset_id, is_new)`.
    pub fn register_shader_with_provenance(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        provenance: Option<nux_render_api::GpuCanvasShaderProvenance>,
    ) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_shader(name, bytes, provenance)
    }

    /// Look up registered shader payload bytes by name.
    pub fn shader(&self, name: &str) -> Option<Vec<u8>> {
        let store = self.assets.borrow();
        let &slot = store.shader_by_name.get(name)?;
        let entry = store.shaders.get(slot)?;
        debug_assert_eq!(entry.name, name);
        Some(entry.bytes.clone())
    }

    /// Register or update a binary glTF (`.glb`) 3D model asset by name. Returns `(asset_id, is_new)`.
    pub fn register_model3d(&mut self, name: &str, bytes: Vec<u8>) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_model3d(None, name, Some(bytes), None)
    }

    /// Validate, bake once, and register or update a binary glTF (`.glb`) 3D model
    /// asset by name, caching its [`Arc<BakedModel3d>`] for every scene that mounts it.
    pub fn register_model3d_validated(
        &mut self,
        name: &str,
        bytes: impl AsRef<[u8]>,
    ) -> Result<(u32, bool), String> {
        self.assets
            .borrow_mut()
            .register_model3d_validated(None, name, bytes.as_ref())
    }

    /// Register or update a pre-baked [`Arc<BakedModel3d>`] 3D model asset by
    /// name without re-parsing `.glb` bytes or invoking software image decoders.
    /// Returns `(asset_id, is_new)`.
    pub fn register_model3d_baked(&mut self, name: &str, baked: Arc<BakedModel3d>) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_model3d(None, name, None, Some(baked))
    }

    /// Register or update a binary glTF (`.glb`) 3D model asset with an explicit
    /// numeric `asset_id` and `name`. Returns `(asset_id, is_new)`.
    pub fn register_model3d_with_id(
        &mut self,
        asset_id: u32,
        name: &str,
        bytes: Vec<u8>,
    ) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_model3d(Some(asset_id), name, Some(bytes), None)
    }

    /// Validate, bake once, and register or update a binary glTF (`.glb`) 3D model
    /// asset with an explicit numeric `asset_id` and `name`.
    pub fn register_model3d_validated_with_id(
        &mut self,
        asset_id: u32,
        name: &str,
        bytes: impl AsRef<[u8]>,
    ) -> Result<(u32, bool), String> {
        self.assets
            .borrow_mut()
            .register_model3d_validated(Some(asset_id), name, bytes.as_ref())
    }

    /// Register or update a pre-baked [`Arc<BakedModel3d>`] 3D model asset with
    /// an explicit numeric `asset_id` and `name` without re-parsing `.glb`
    /// bytes or invoking software image decoders. Returns `(asset_id, is_new)`.
    pub fn register_model3d_baked_with_id(
        &mut self,
        asset_id: u32,
        name: &str,
        baked: Arc<BakedModel3d>,
    ) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_model3d(Some(asset_id), name, None, Some(baked))
    }

    /// Look up registered `.glb` model payload bytes by name.
    /// Returns `None` when the asset is unregistered or was registered pre-baked
    /// via [`Self::register_model3d_baked`] / [`Self::register_model3d_baked_with_id`].
    pub fn model3d(&self, name: &str) -> Option<Vec<u8>> {
        let store = self.assets.borrow();
        let &slot = store.model3d_by_name.get(name)?;
        let entry = store.models3d.get(slot)?;
        debug_assert_eq!(entry.name, name);
        entry.bytes.clone()
    }

    /// Commit an artboard template's command buffers at `artboard_index` so future
    /// instances and `ScriptInputArtboard` bindings (`self.scene:instance()`) build it.
    pub fn commit_artboard_batches(
        &mut self,
        artboard_index: usize,
        batches: Vec<Vec<u8>>,
    ) -> bool {
        let mut artboards = self.artboards.borrow_mut();
        let Some(def) = artboards.get_mut(artboard_index) else {
            return false;
        };
        let template = ScriptArtboardTemplate {
            name: def.name.clone(),
            width: def.width,
            height: def.height,
            init_batches: batches.clone(),
        };
        def.init_nxcb = batches.into_iter().next().unwrap_or_default();
        drop(artboards);
        self.assets
            .borrow_mut()
            .register_artboard_template(template);
        true
    }

    /// Register or update a `VideoAsset` entry by name. Returns `(asset_id, is_new)`.
    pub fn register_video(&mut self, name: &str, entry: VideoAssetEntry) -> (u32, bool) {
        self.assets.borrow_mut().register_video(name, entry)
    }

    /// Register or update compiled Luau script bytecode by name. Returns `(asset_id, is_new)`.
    pub fn register_script(&mut self, name: &str, bytecode: Vec<u8>) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_script(None, name, bytecode)
    }

    /// Register or update compiled Luau script bytecode with an explicit numeric `asset_id`.
    pub fn register_script_with_id(
        &mut self,
        asset_id: u32,
        name: &str,
        bytecode: Vec<u8>,
    ) -> (u32, bool) {
        self.assets
            .borrow_mut()
            .register_script(Some(asset_id), name, bytecode)
    }

    /// Instantiate a live [`EnginePlayer`] for `artboard_index`.
    pub fn instantiate(&self, artboard_index: usize) -> Result<EnginePlayer, PlayerError> {
        self.instantiate_with_script_backend(artboard_index, None)
    }

    /// Instantiate an artboard occurrence with an optional host-supplied
    /// [`crate::script::ExternalScriptBackend`] attached before `init_nxcb` runs.
    pub fn instantiate_with_script_backend(
        &self,
        artboard_index: usize,
        script_backend: Option<Box<dyn crate::script::ExternalScriptBackend>>,
    ) -> Result<EnginePlayer, PlayerError> {
        let def = {
            let artboards = self.artboards.borrow();
            let Some(def) = artboards.get(artboard_index) else {
                return Err(PlayerError::ArtboardOutOfRange {
                    index: artboard_index,
                    count: artboards.len(),
                });
            };
            def.clone()
        };
        let mut scene = Scene::with_size(def.width, def.height);
        #[cfg(feature = "scripting-luau")]
        let audio_installer = script_backend
            .as_ref()
            .and_then(|backend| backend.audio_processor_installer());
        #[cfg(feature = "scripting-luau")]
        let audio_mixer: Arc<dyn crate::audio::ExternalAudioProcessorHost> =
            if let Some(installer) = audio_installer.as_ref() {
                scene.scene3d.set_audio_installer(Rc::clone(installer));
                installer.mixer()
            } else {
                Arc::new(crate::audio::NoopAudioProcessorHost)
            };
        #[cfg(not(feature = "scripting-luau"))]
        let audio_mixer: Arc<dyn crate::audio::ExternalAudioProcessorHost> =
            Arc::new(crate::audio::NoopAudioProcessorHost);
        if let Some(backend) = script_backend {
            scene.scripts.set_external_backend(backend);
            scene.scripts.sync_interactive_flags(&mut scene.tree);
        }
        let synced_asset_revision = Rc::new(Cell::new(0u64));
        let synced_models3d_revision = Rc::new(Cell::new(0u64));
        scene.set_lazy_model3d_sync(make_lazy_model3d_sync(
            Rc::clone(&self.assets),
            Rc::clone(&synced_asset_revision),
            Rc::clone(&synced_models3d_revision),
        ));
        let assets_for_subscenes = Rc::clone(&self.assets);
        #[cfg(feature = "scripting-luau")]
        let audio_installer_for_subscenes = audio_installer.clone();
        scene
            .scripts
            .set_scene_initializer(Rc::new(move |sub_scene| {
                #[cfg(feature = "scripting-luau")]
                if let Some(installer) = audio_installer_for_subscenes.as_ref() {
                    sub_scene.scene3d.set_audio_installer(Rc::clone(installer));
                }
                let sub_synced_asset_rev = Rc::new(Cell::new(0u64));
                let sub_synced_models3d_rev = Rc::new(Cell::new(0u64));
                sub_scene.set_lazy_model3d_sync(make_lazy_model3d_sync(
                    Rc::clone(&assets_for_subscenes),
                    Rc::clone(&sub_synced_asset_rev),
                    Rc::clone(&sub_synced_models3d_rev),
                ));
                let store = assets_for_subscenes.borrow();
                let sync_models = sub_scene.has_live_3d_nodes();
                store.sync_into_scene_with_models(sub_scene, sync_models);
                sub_synced_asset_rev.set(store.revision);
                if sync_models {
                    sub_synced_models3d_rev.set(store.models3d_revision);
                }
            }));
        {
            let store = self.assets.borrow();
            store.sync_into_scene_with_models(&mut scene, false);
            synced_asset_revision.set(store.revision);
        }
        if !def.init_nxcb.is_empty() {
            scene
                .apply_command_buffer(&def.init_nxcb)
                .map_err(|err| PlayerError::InitCommandFailed(format!("{err:?}")))?;
        }
        Ok(EnginePlayer {
            id: NEXT_PLAYER_ID.fetch_add(1, Ordering::Relaxed),
            scene,
            audio_mixer,
            assets: Rc::clone(&self.assets),
            synced_asset_revision,
            synced_models3d_revision,
            driver: None,
            undelivered_events: VecDeque::new(),
            drag_start_distance: 10.0,
            artboard_index,
            artboard_name: def.name.clone(),
            animations: def.animations.clone(),
            state_machines: def.state_machines.clone(),
            default_state_machine_index: def.default_state_machine_index,
            next_host_motion_id: 1u64 << 61,
            recorded_batches: Vec::new(),
            recorded_batches_bytes: 0,
            recorded_batches_overflowed: false,
        })
    }
}

/// State-machine input change delivered in [`EngineStepInput`].
#[derive(Clone, Debug, PartialEq)]
pub enum EngineInputChange {
    Bool { name: String, value: bool },
    Number { name: String, value: f32 },
    Trigger { name: String },
}

/// Keyboard modifier bitflags forwarded via [`EnginePointerEvent::Modifiers`].
pub const POINTER_MOD_SHIFT: u8 = 1 << 0;
pub const POINTER_MOD_CTRL: u8 = 1 << 1;
pub const POINTER_MOD_ALT: u8 = 1 << 2;
pub const POINTER_MOD_META: u8 = 1 << 3;

/// Pointer event delivered in [`EngineStepInput`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EnginePointerEvent {
    /// Set active keyboard modifier bitmask (`POINTER_MOD_*`) for subsequent pointer events.
    Modifiers(u8),
    Down {
        x: f32,
        y: f32,
        pointer_id: i32,
    },
    Move {
        x: f32,
        y: f32,
        dt: f32,
        pointer_id: i32,
    },
    Up {
        x: f32,
        y: f32,
        pointer_id: i32,
    },
    UpWithIdle {
        x: f32,
        y: f32,
        idle_dt: f32,
        pointer_id: i32,
    },
    Cancel {
        pointer_id: i32,
    },
    Leave {
        pointer_id: i32,
    },
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
}

/// Keyboard/focus input delivered in [`EngineStepInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineFocusInput {
    SetFocus(Option<ObjectRef>),
    AdvanceFocus {
        reverse: bool,
    },
    InsertText(String),
    Backspace,
    DeleteForward,
    Submit,
    SelectAll,
    MoveCaret {
        direction: i8,
        to_boundary: bool,
        extend_selection: bool,
    },
    Undo,
    Redo,
    Escape,
    PassThroughKey,
}

/// One event reported to [`EngineDriver::drive`] and returned in [`EngineStepOutput`].
#[derive(Clone, Debug, PartialEq)]
pub enum EnginePlayerEvent {
    Press(PressReport),
    Swipe(SwipeReport),
    PresentationDrag(crate::scroll::PresentationDragReport),
    ScrollSnap(crate::scroll::ScrollSnapReport),
    StateChange(StateChangeReport),
    Reported(String),
    FocusChanged(Option<NodeIdx>),
    ScriptEvent(ScriptEventReport),
}

/// Input packet for [`EnginePlayer::step`].
#[derive(Clone, Debug, Default)]
pub struct EngineStepInput {
    pub dt: f32,
    pub input_changes: Vec<EngineInputChange>,
    pub pointer_events: Vec<EnginePointerEvent>,
    pub focus_inputs: Vec<EngineFocusInput>,
    pub text_edits: Vec<EngineTextEdit>,
}

/// Ordered publication record preserving chronological emission order across
/// the initial step and subsequent driver settle rounds.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineOrderedReport {
    Reported(String),
    ScriptEvent(ScriptEventReport),
}

/// Output packet returned by [`EnginePlayer::step`].
#[derive(Clone, Debug, Default)]
pub struct EngineStepOutput {
    pub owes_time: bool,
    pub settled: bool,
    pub pointer_hit: bool,
    pub hover_changed: bool,
    pub active_cursor: crate::layout::CursorStyle,
    pub wheel_consumed: bool,
    pub taken_pointer: bool,
    pub taken_pointer_ids: Vec<i32>,
    pub rounds_run: usize,
    pub driver_wrote: bool,
    pub presses: Vec<PressReport>,
    pub swipes: Vec<SwipeReport>,
    pub presentation_drags: Vec<crate::scroll::PresentationDragReport>,
    pub scroll_snaps: Vec<crate::scroll::ScrollSnapReport>,
    pub state_changes: Vec<StateChangeReport>,
    pub reported_events: Vec<String>,
    pub script_events: Vec<ScriptEventReport>,
    pub ordered_reports: Vec<EngineOrderedReport>,
    pub audio_commands: Vec<Scene3dAudioCommand>,
    pub haptic_commands: Vec<EngineHapticCommand>,
    pub focus_changed: bool,
    pub focused_node: Option<NodeIdx>,
    pub focus_handled: Vec<bool>,
    pub advance: AdvanceStats,
}

/// Context passed into each round of [`EngineDriver::drive`].
pub struct EngineDriverRound<'a> {
    pub index: usize,
    pub events: &'a [EnginePlayerEvent],
}

/// Scoped mutation handle passed to [`EngineDriver::drive`].
pub struct EngineWriter<'a> {
    scene: &'a mut Scene,
    recorded_batches: &'a mut Vec<Vec<u8>>,
    recorded_batches_bytes: &'a mut usize,
    recorded_batches_overflowed: &'a mut bool,
    wrote: bool,
}

impl<'a> EngineWriter<'a> {
    pub fn apply_command_buffer(&mut self, bytes: &[u8]) -> Result<BatchReceipt, ApplyError> {
        let rev_before = self.scene.revision();
        let receipt = self.scene.apply_command_buffer(bytes)?;
        const MAX_RECORDED_BYTES: usize = 1024 * 1024;
        if !*self.recorded_batches_overflowed {
            let next = self.recorded_batches_bytes.saturating_add(bytes.len());
            if next > MAX_RECORDED_BYTES {
                self.recorded_batches.clear();
                *self.recorded_batches_bytes = 0;
                *self.recorded_batches_overflowed = true;
            } else {
                self.recorded_batches.push(bytes.to_vec());
                *self.recorded_batches_bytes = next;
            }
        }
        if receipt.structural_changed
            || receipt.written > 0
            || !receipt.played.is_empty()
            || !receipt.ended.is_empty()
            || receipt.revision != rev_before
        {
            self.wrote = true;
        }
        Ok(receipt)
    }

    pub fn set_number(&mut self, target: ObjectRef, property: u16, value: f32) -> bool {
        let changed = self.scene.set_driver_number(target, property, value);
        if changed {
            self.wrote = true;
        }
        changed
    }

    pub fn set_unsigned(&mut self, target: ObjectRef, property: u16, value: u32) -> bool {
        let changed = self.scene.set_driver_unsigned(target, property, value);
        if changed {
            self.wrote = true;
        }
        changed
    }

    pub fn set_bool(&mut self, target: ObjectRef, property: u16, value: bool) -> bool {
        let changed = self.scene.set_driver_bool(target, property, value);
        if changed {
            self.wrote = true;
        }
        changed
    }

    pub fn set_color(&mut self, target: ObjectRef, property: u16, value: u32) -> bool {
        let changed = self.scene.set_driver_color(target, property, value);
        if changed {
            self.wrote = true;
        }
        changed
    }

    pub fn set_text(&mut self, target: ObjectRef, property: u16, value: &str) -> bool {
        let changed = self.scene.set_driver_text(target, property, value);
        if changed {
            self.wrote = true;
        }
        changed
    }

    /// Sync any late-registered file assets (such as runtime image/video
    /// placeholders registered during a driver round) into the scene immediately.
    pub fn sync_file_assets(&mut self, file: &EngineFile) {
        file.sync_into_scene(self.scene);
    }

    #[inline]
    pub fn scene(&self) -> &Scene {
        self.scene
    }

    #[inline]
    pub fn wrote(&self) -> bool {
        self.wrote
    }
}

/// External host driver callback executed inside [`EnginePlayer::step`]
/// (matching `PagePlayer`'s `HostDriver` / `nux_player_driver_set`).
pub trait EngineDriver {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        writer: &mut EngineWriter<'_>,
    ) -> Result<(), String>;
}

/// Single-source-of-truth runtime player wrapping [`Scene`] and [`EngineDriver`].
pub struct EnginePlayer {
    id: u64,
    pub scene: Scene,
    audio_mixer: Arc<dyn crate::audio::ExternalAudioProcessorHost>,
    assets: Rc<RefCell<EngineAssetStore>>,
    synced_asset_revision: Rc<Cell<u64>>,
    synced_models3d_revision: Rc<Cell<u64>>,
    driver: Option<Box<dyn EngineDriver>>,
    undelivered_events: VecDeque<EnginePlayerEvent>,
    drag_start_distance: f32,
    artboard_index: usize,
    artboard_name: String,
    animations: Vec<EngineMotionMeta>,
    state_machines: Vec<EngineMotionMeta>,
    default_state_machine_index: Option<usize>,
    next_host_motion_id: u64,
    recorded_batches: Vec<Vec<u8>>,
    recorded_batches_bytes: usize,
    recorded_batches_overflowed: bool,
}

impl Drop for EnginePlayer {
    fn drop(&mut self) {
        self.audio_mixer.stop_all();
    }
}

impl EnginePlayer {
    /// Process-unique identifier for this live [`EnginePlayer`] instance.
    #[inline]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Thread-safe handle to this player's host-pull Luau audio processor mixer.
    #[inline]
    pub fn audio_processor_mixer(&self) -> Arc<dyn crate::audio::ExternalAudioProcessorHost> {
        Arc::clone(&self.audio_mixer)
    }

    /// Pull late-arriving assets and re-solve dirty layout/transforms without
    /// advancing clocks or animations.
    pub fn refresh_layout(&mut self) {
        self.sync_assets();
        self.scene.refresh_layout();
    }

    /// Pull late-arriving assets and re-initialize every live script that binds
    /// a `ScriptInputArtboard` so cached artboard instances reflect updated templates.
    pub fn refresh_script_input_artboards(&mut self) -> bool {
        self.sync_assets();
        self.scene.refresh_script_input_artboards()
    }

    /// Return a copy of `NXCB` batches recorded for this player (used when committing
    /// a command-built artboard back into `EngineFile`).
    pub fn recorded_batches(&self) -> &[Vec<u8>] {
        &self.recorded_batches
    }

    /// Apply an `NXCB` command buffer directly to the player's scene (recording it for
    /// template commits while within the 1 MiB cap).
    pub fn apply_command_buffer(&mut self, bytes: &[u8]) -> Result<BatchReceipt, ApplyError> {
        let receipt = self.scene.apply_command_buffer(bytes)?;
        self.record_batch_bytes(bytes);
        Ok(receipt)
    }

    fn record_batch_bytes(&mut self, bytes: &[u8]) {
        const MAX_RECORDED_BYTES: usize = 1024 * 1024;
        if self.recorded_batches_overflowed {
            return;
        }
        let next = self.recorded_batches_bytes.saturating_add(bytes.len());
        if next > MAX_RECORDED_BYTES {
            self.recorded_batches.clear();
            self.recorded_batches_bytes = 0;
            self.recorded_batches_overflowed = true;
            return;
        }
        self.recorded_batches.push(bytes.to_vec());
        self.recorded_batches_bytes = next;
    }

    #[inline]
    pub fn artboard_index(&self) -> usize {
        self.artboard_index
    }

    #[inline]
    pub fn artboard_name(&self) -> &str {
        &self.artboard_name
    }

    pub fn animations(&self) -> &[EngineMotionMeta] {
        &self.animations
    }

    pub fn state_machines(&self) -> &[EngineMotionMeta] {
        &self.state_machines
    }

    pub fn default_state_machine_index(&self) -> Option<usize> {
        self.default_state_machine_index
    }

    /// Start playing the `anim_index`-th authored `LinearAnimation`, returning its motion handle.
    pub fn start_animation(&mut self, anim_index: usize) -> Option<u64> {
        let meta = self.animations.get(anim_index)?.clone();
        if meta.definition_id == 0 {
            return None;
        }
        let targets: Vec<Option<NodeIdx>> = meta
            .targets
            .iter()
            .map(|&cid| self.scene.resolve_ref(ObjectRef::Id(cid)))
            .collect();
        let motion_id = self.next_host_motion_id;
        self.next_host_motion_id = self.next_host_motion_id.saturating_add(1);
        if self
            .scene
            .motions
            .play(motion_id, meta.definition_id, targets, None)
        {
            Some(motion_id)
        } else {
            None
        }
    }

    /// Start playing the `sm_index`-th authored `StateMachine`, returning its motion handle.
    pub fn start_state_machine(&mut self, sm_index: usize) -> Option<u64> {
        let meta = self.state_machines.get(sm_index)?.clone();
        if meta.definition_id == 0 {
            return None;
        }
        let targets: Vec<Option<NodeIdx>> = meta
            .targets
            .iter()
            .map(|&cid| self.scene.resolve_ref(ObjectRef::Id(cid)))
            .collect();
        let motion_id = self.next_host_motion_id;
        self.next_host_motion_id = self.next_host_motion_id.saturating_add(1);
        if self
            .scene
            .motions
            .play(motion_id, meta.definition_id, targets, None)
        {
            Some(motion_id)
        } else {
            None
        }
    }

    /// Stop an active animation or state machine started via `start_animation` / `start_state_machine`.
    pub fn stop_motion(&mut self, motion_id: u64) -> bool {
        self.scene
            .motions
            .end_motion(motion_id, &mut self.scene.haptics)
    }

    /// Snapshot currently active live `StateMachine` layer states.
    pub fn active_state_machine_states(&self) -> Vec<crate::motion::ActiveStateMachineState> {
        self.scene.active_state_machine_states()
    }

    pub fn set_driver(&mut self, driver: Option<Box<dyn EngineDriver>>) {
        self.driver = driver;
    }

    pub fn set_reduce_motion(&mut self, on: bool) {
        self.scene.set_reduce_motion(on);
    }

    #[inline]
    pub fn reduce_motion(&self) -> bool {
        self.scene.reduce_motion()
    }

    pub fn set_reduce_transparency(&mut self, on: bool) {
        self.scene.set_reduce_transparency(on);
    }

    #[inline]
    pub fn reduce_transparency(&self) -> bool {
        self.scene.reduce_transparency()
    }

    pub fn set_drag_start_distance(&mut self, points: f32) {
        if points.is_finite() && points >= 0.0 {
            self.drag_start_distance = points;
        }
    }

    #[inline]
    pub fn drag_start_distance(&self) -> f32 {
        self.drag_start_distance
    }

    pub fn set_layout_size(&mut self, width: f32, height: f32) -> Result<(), PlayerError> {
        if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
            return Err(PlayerError::InvalidSize);
        }
        self.scene.set_viewport_size(width, height);
        Ok(())
    }

    /// Active scroll physics platform (`Ios` or `Android`).
    #[inline]
    pub fn scroll_platform(&self) -> crate::scroll::ScrollPlatform {
        self.scene.scroll_platform()
    }

    /// Select the scroll physics platform (`Ios` or `Android`).
    pub fn set_scroll_platform(&mut self, platform: crate::scroll::ScrollPlatform) {
        self.scene.set_scroll_platform(platform);
    }

    /// Update the live soft keyboard inset height (in artboard points) for
    /// automatic `<scroll>` bottom inset & scroll-into-view avoidance.
    pub fn set_keyboard_inset_height(&mut self, height: f32) -> bool {
        self.scene.set_keyboard_inset_height(height)
    }

    /// Update the live soft keyboard inset height and optional explicit focused
    /// target (used by native hosts whose platform islands disable engine focus).
    pub fn set_keyboard_inset_height_for(
        &mut self,
        height: f32,
        focused_target: Option<crate::id::ObjectRef>,
    ) -> bool {
        self.scene
            .set_keyboard_inset_height_for(height, focused_target)
    }

    /// Synchronize the active display pixel ratio (artboard-to-surface scale)
    /// into `<scene3d>` controllers and offscreen render targets. Returns `true`
    /// when the effective pixel ratio changed.
    pub fn set_pixel_ratio(&mut self, pixel_ratio: f32) -> bool {
        self.scene.set_pixel_ratio(pixel_ratio)
    }

    /// Configures the active screen target transform, pixel dimensions, and
    /// clear color for the upcoming frame draw. Automatically cleared at the
    /// end of `draw()`.
    pub fn set_screen_target_context(
        &mut self,
        ctx: Option<crate::draw_order::ScreenTargetContext>,
    ) {
        self.scene.set_screen_target_context(ctx);
    }

    #[inline]
    pub fn has_pending_pixel_ratio_resize(&self) -> bool {
        self.scene
            .scene3d
            .has_pending_pixel_ratio_resize(&self.scene.tree)
            || self
                .scene
                .scripts
                .has_pending_pixel_ratio_resize(&self.scene.tree)
    }

    #[inline]
    pub fn layout_size(&self) -> (f32, f32) {
        self.scene.viewport_size()
    }

    #[inline]
    pub fn content_height(&self) -> f32 {
        self.scene.content_height()
    }

    #[inline]
    pub fn awake_content_height(&self) -> Option<f32> {
        self.scene.awake_content_height()
    }

    /// Pull any late-arriving asset registrations from the owning [`EngineFile`].
    pub fn sync_assets(&mut self) {
        let store = self.assets.borrow();
        let scene_uses_3d = self.scene.has_live_3d_nodes();
        if store.revision != self.synced_asset_revision.get() {
            store.sync_into_scene_with_models(&mut self.scene, scene_uses_3d);
            self.synced_asset_revision.set(store.revision);
            if scene_uses_3d {
                self.synced_models3d_revision.set(store.models3d_revision);
            } else if store.models3d_revision != self.synced_models3d_revision.get() {
                store.evict_superseded_models3d_in_scene(&mut self.scene);
            }
        } else if scene_uses_3d
            && !store.models3d.is_empty()
            && store.models3d_revision != self.synced_models3d_revision.get()
        {
            store.sync_models3d_into_scene(&mut self.scene);
            self.scene.instantiate_pending_scripts();
            self.synced_models3d_revision.set(store.models3d_revision);
        }
    }

    /// Execute one transactional player step: sync assets, apply inputs/pointers/focus,
    /// advance the scene, and run the multi-round host driver loop (up to [`MAX_DRIVER_ROUNDS`]).
    pub fn step(&mut self, input: &EngineStepInput) -> Result<EngineStepOutput, PlayerError> {
        self.step_inner(input, false)
    }

    /// Settle pending driver writes, layout, pixel-ratio resizes, and dirty
    /// `<canvas>` / `<scene3d>` scripts (`dt = 0.0`) without re-invoking per-frame
    /// `advance(self, dt)` callbacks on untouched scripts.
    pub fn step_settle(&mut self) -> Result<EngineStepOutput, PlayerError> {
        self.step_inner(&EngineStepInput::default(), true)
    }

    fn step_inner(
        &mut self,
        input: &EngineStepInput,
        settle_only: bool,
    ) -> Result<EngineStepOutput, PlayerError> {
        self.sync_assets();

        // 1. State-machine input changes.
        for change in &input.input_changes {
            match change {
                EngineInputChange::Bool { name, value } => {
                    self.scene
                        .motions
                        .set_input_by_name(name, BorrowedValue::Bool(*value));
                }
                EngineInputChange::Number { name, value } => {
                    self.scene
                        .motions
                        .set_input_by_name(name, BorrowedValue::Number(*value));
                }
                EngineInputChange::Trigger { name } => {
                    self.scene.motions.fire_trigger_by_name(name);
                }
            }
        }

        // Prepare each live awake Scene3D controller's effective `scene.dt` and
        // advance the haptic expiry clock for this step BEFORE dispatching
        // pointer/wheel callbacks so handlers observe current dt and up-to-date
        // expiry (preventing stale Stops when an earlier haptic already expired).
        if !self.scene.scene3d.is_empty() {
            self.scene
                .scene3d
                .prepare_frame_dt(input.dt, &self.scene.tree);
        }
        if !settle_only {
            self.scene.haptics.advance_clock(input.dt);
        }

        // 2. Pointer events.
        let mut pointer_hit = false;
        let mut hover_changed = false;
        let mut wheel_consumed = false;
        let mut taken_pointer = false;
        let mut taken_pointer_ids: Vec<i32> = Vec::new();
        for ev in &input.pointer_events {
            match *ev {
                EnginePointerEvent::Modifiers(flags) => {
                    self.scene.set_pointer_modifiers(flags);
                }
                EnginePointerEvent::Down { x, y, pointer_id } => {
                    let out = self.scene.pointer_down_with_id(x, y, pointer_id);
                    pointer_hit |= out.hit.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some();
                    if out.scroll_active.is_some()
                        || out.drag_active.is_some()
                        || out.pressed_node.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some()
                    {
                        taken_pointer = true;
                    }
                }
                EnginePointerEvent::Move {
                    x,
                    y,
                    dt,
                    pointer_id,
                } => {
                    let out = self.scene.pointer_move_with_id(x, y, dt, pointer_id);
                    pointer_hit |= out.hit.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some();
                    if out.scroll_active.is_some()
                        || out.drag_active.is_some()
                        || out.presentation_drag.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some()
                    {
                        taken_pointer = true;
                    }
                    // `taken_pointer_ids` maps to `nux_player_step_result_taken_pointer`:
                    // pointers taken over by a CSS scroll or interactive presentation drag
                    // (listed once when the drag crosses its threshold).
                    let presentation_just_started = out
                        .presentation_drag
                        .is_some_and(|pd| pd.phase == crate::scroll::PresentationDragPhase::Begin);
                    if (out.scroll_just_started || presentation_just_started)
                        && !taken_pointer_ids.contains(&pointer_id)
                    {
                        taken_pointer_ids.push(pointer_id);
                    }
                }
                EnginePointerEvent::Up { x, y, pointer_id } => {
                    let out = self.scene.pointer_up_with_id(x, y, pointer_id);
                    pointer_hit |= out.hit.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some();
                    if out.clicked_node.is_some()
                        || out.swipe.is_some()
                        || out.presentation_drag.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some()
                    {
                        taken_pointer = true;
                    }
                }
                EnginePointerEvent::UpWithIdle {
                    x,
                    y,
                    idle_dt,
                    pointer_id,
                } => {
                    let out = self
                        .scene
                        .pointer_up_with_id_and_idle(x, y, pointer_id, idle_dt);
                    pointer_hit |= out.hit.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some();
                    if out.clicked_node.is_some()
                        || out.swipe.is_some()
                        || out.presentation_drag.is_some()
                        || out.slide.is_some()
                        || out.orbit_active.is_some()
                        || out.script_captured.is_some()
                    {
                        taken_pointer = true;
                    }
                }
                EnginePointerEvent::Cancel { pointer_id } => {
                    let _ = self.scene.pointer_cancel_with_id(pointer_id);
                }
                EnginePointerEvent::Leave { pointer_id } => {
                    hover_changed |= self.scene.pointer_leave_with_id(pointer_id);
                }
                EnginePointerEvent::Wheel { x, y, dx, dy } => {
                    if self.scene.scroll_wheel(x, y, dx, dy) {
                        pointer_hit = true;
                        wheel_consumed = true;
                        taken_pointer = true;
                    }
                }
            }
        }
        hover_changed |= self.scene.take_hover_changed();

        // 3. Focus / text-editing inputs.
        let mut focus_handled = Vec::with_capacity(input.focus_inputs.len());
        for focus in &input.focus_inputs {
            let handled = match focus {
                EngineFocusInput::SetFocus(target) => {
                    let prev = self.scene.input.focused_node();
                    let next = self.scene.set_focus(*target);
                    if target.is_none() {
                        prev.is_some()
                    } else {
                        next.is_some()
                    }
                }
                EngineFocusInput::AdvanceFocus { reverse } => {
                    self.scene.advance_focus(*reverse).is_some()
                }
                EngineFocusInput::InsertText(text) => self.scene.insert_text(text),
                EngineFocusInput::Backspace => self.scene.backspace(),
                EngineFocusInput::DeleteForward => self.scene.delete_forward(),
                EngineFocusInput::Submit => self.scene.submit_text_input(),
                EngineFocusInput::SelectAll => self.scene.select_all_text_input(),
                EngineFocusInput::MoveCaret {
                    direction,
                    to_boundary,
                    extend_selection,
                } => self
                    .scene
                    .move_caret_text_input(*direction, *to_boundary, *extend_selection),
                EngineFocusInput::Undo => self.scene.undo_text_input(),
                EngineFocusInput::Redo => self.scene.redo_text_input(),
                EngineFocusInput::Escape => self.scene.handle_escape(),
                EngineFocusInput::PassThroughKey => false,
            };
            focus_handled.push(handled);
        }

        // 3b. Targeted UTF-16 text-input edits (applied after focus inputs).
        for edit in &input.text_edits {
            let _ = self.scene.apply_text_edit(edit);
        }

        // 4. Primary scene advance (defer audio publication until the full step succeeds).
        let mut report = if settle_only {
            self.scene.step_settle_deferred_audio()
        } else {
            self.scene.step_deferred_audio(input.dt)
        };
        let mut all_presses = std::mem::take(&mut report.presses);
        let mut all_swipes = std::mem::take(&mut report.swipes);
        let mut all_presentation_drags = std::mem::take(&mut report.presentation_drags);
        let mut all_scroll_snaps = std::mem::take(&mut report.scroll_snaps);
        let mut all_state_changes = std::mem::take(&mut report.state_changes);
        let mut all_reported_events = std::mem::take(&mut report.reported_events);
        let mut all_script_events = std::mem::take(&mut report.script_events);
        let mut all_ordered_reports = std::mem::take(&mut report.ordered_reports);
        let mut any_focus_changed = report.focus_changed;
        let mut total_advance = report.advance;
        let mut owes_time = report.owes_time;

        let mut round_events: Vec<EnginePlayerEvent> = self.undelivered_events.drain(..).collect();
        collect_events(
            &all_presses,
            &all_swipes,
            &all_presentation_drags,
            &all_scroll_snaps,
            &all_state_changes,
            &all_ordered_reports,
            report.focus_changed,
            report.focused_node,
            &mut round_events,
        );

        // 5. Transactional multi-round driver loop (up to MAX_DRIVER_ROUNDS = 8).
        let mut settled = true;
        let mut rounds_run = 0usize;
        let mut driver_wrote = false;
        if let Some(mut driver) = self.driver.take() {
            let mut driver_err: Option<PlayerError> = None;
            for round_idx in 0..MAX_DRIVER_ROUNDS {
                rounds_run = round_idx + 1;
                let mut writer = EngineWriter {
                    scene: &mut self.scene,
                    recorded_batches: &mut self.recorded_batches,
                    recorded_batches_bytes: &mut self.recorded_batches_bytes,
                    recorded_batches_overflowed: &mut self.recorded_batches_overflowed,
                    wrote: false,
                };
                let res = driver.drive(
                    EngineDriverRound {
                        index: round_idx,
                        events: &round_events,
                    },
                    &mut writer,
                );
                let wrote = writer.wrote;
                if let Err(msg) = res {
                    driver_err = Some(PlayerError::DriverFault(msg));
                    break;
                }
                if !wrote {
                    break;
                }
                driver_wrote = true;
                self.sync_assets();
                // Settle driver writes within the same frame: dirty `<canvas>` and
                // `<scene3d>` scripts reconcile at `dt = 0.0` without replaying
                // per-frame simulation on untouched scripts.
                let settle = self.scene.step_settle_deferred_audio();
                owes_time = settle.owes_time;
                total_advance.transforms_updated = total_advance
                    .transforms_updated
                    .saturating_add(settle.advance.transforms_updated);
                total_advance.layout.rects_changed = total_advance
                    .layout
                    .rects_changed
                    .saturating_add(settle.advance.layout.rects_changed);
                total_advance.motion.writes_emitted = total_advance
                    .motion
                    .writes_emitted
                    .saturating_add(settle.advance.motion.writes_emitted);
                total_advance.video = settle.advance.video;
                total_advance.script.scripts_advanced = total_advance
                    .script
                    .scripts_advanced
                    .saturating_add(settle.advance.script.scripts_advanced);
                total_advance.script.owes_time = settle.advance.script.owes_time;
                total_advance.scene3d.scenes_advanced = total_advance
                    .scene3d
                    .scenes_advanced
                    .saturating_add(settle.advance.scene3d.scenes_advanced);
                total_advance.scene3d.owes_time = settle.advance.scene3d.owes_time;
                total_advance.owes_time = settle.advance.owes_time;
                any_focus_changed |= settle.focus_changed;

                round_events.clear();
                collect_events(
                    &settle.presses,
                    &settle.swipes,
                    &settle.presentation_drags,
                    &settle.scroll_snaps,
                    &settle.state_changes,
                    &settle.ordered_reports,
                    settle.focus_changed,
                    settle.focused_node,
                    &mut round_events,
                );
                all_presses.extend(settle.presses);
                all_swipes.extend(settle.swipes);
                all_presentation_drags.extend(settle.presentation_drags);
                all_scroll_snaps.extend(settle.scroll_snaps);
                all_state_changes.extend(settle.state_changes);
                all_ordered_reports.extend(settle.ordered_reports);
                all_reported_events.extend(settle.reported_events);
                all_script_events.extend(settle.script_events);

                if round_idx + 1 == MAX_DRIVER_ROUNDS {
                    settled = false;
                    self.undelivered_events.extend(round_events.drain(..));
                    if !self.undelivered_events.is_empty() {
                        owes_time = true;
                        total_advance.owes_time = true;
                    }
                }
            }
            self.driver = Some(driver);
            if let Some(err) = driver_err {
                self.scene.discard_pending_haptics();
                return Err(err);
            }
        }

        let all_audio_commands = self.scene.scene3d.take_pending_audio();
        let all_haptic_commands = self.scene.haptics.take_pending();

        Ok(EngineStepOutput {
            owes_time,
            settled,
            pointer_hit,
            hover_changed,
            active_cursor: self.scene.active_cursor(),
            wheel_consumed,
            taken_pointer,
            taken_pointer_ids,
            rounds_run,
            driver_wrote,
            presses: all_presses,
            swipes: all_swipes,
            presentation_drags: all_presentation_drags,
            scroll_snaps: all_scroll_snaps,
            state_changes: all_state_changes,
            reported_events: all_reported_events,
            script_events: all_script_events,
            ordered_reports: all_ordered_reports,
            audio_commands: all_audio_commands,
            haptic_commands: all_haptic_commands,
            focus_changed: any_focus_changed,
            focused_node: self.scene.input.focused_node(),
            focus_handled,
            advance: total_advance,
        })
    }

    /// Evaluate the `anim_index`-th authored `LinearAnimation` at an explicit
    /// timestamp (`time_sec`) and settle layout and transforms.
    pub fn apply_linear_animation_at(&mut self, anim_index: usize, time_sec: f32) -> bool {
        let Some(meta) = self.animations.get(anim_index) else {
            return false;
        };
        let def_id = meta.definition_id;
        let targets = meta.targets.clone();
        self.sync_assets();
        self.scene
            .apply_linear_animation_at(def_id, &targets, time_sec)
    }

    /// Evaluate a command-created `LinearAnimation` definition (`def_id`) with
    /// ordered target `CommandId` slots (`target_ids`) at an explicit timestamp
    /// (`time_sec`), syncing late assets and settling layout and transforms.
    pub fn apply_linear_animation_def_at(
        &mut self,
        def_id: crate::id::CommandId,
        target_ids: &[Option<crate::id::CommandId>],
        time_sec: f32,
    ) -> bool {
        self.sync_assets();
        self.scene
            .apply_linear_animation_targets_at(def_id, target_ids, time_sec)
    }

    /// Sync late assets and collect flattened CSS paint-order ops for interleaved rendering.
    pub fn prepare_interleaved_draw_ops(
        &mut self,
        marker_nodes: &[NodeIdx],
        factory: &mut dyn Factory,
    ) -> Vec<InterleavedDrawOp> {
        self.sync_assets();
        self.scene
            .prepare_interleaved_draw_ops(marker_nodes, factory)
    }

    /// Execute one [`DrawOp`] into `renderer` (used with [`Self::prepare_interleaved_draw_ops`]).
    pub fn execute_draw_op(
        &mut self,
        op: DrawOp,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) {
        self.scene.execute_draw_op(op, renderer, factory);
    }

    /// Temporarily override `node`'s local opacity, updating subtree `render_opacity`,
    /// and return its previous local opacity.
    pub fn set_node_opacity_override(&mut self, node: NodeIdx, opacity: f32) -> f32 {
        self.scene.set_node_opacity_override(node, opacity)
    }

    /// Ephemerally limit painted glyphs and decorations on `target` to the first
    /// `visible_chars` displayed Unicode scalars without reflowing layout.
    pub fn set_text_reveal_chars(
        &mut self,
        target: ObjectRef,
        visible_chars: Option<usize>,
    ) -> bool {
        self.scene.set_text_reveal_chars(target, visible_chars)
    }

    /// Ephemerally paint `before` inside `target`'s reserved `after` layout box
    /// without reflowing layout.
    pub fn set_text_reveal_before_text(&mut self, target: ObjectRef, before: Option<&str>) -> bool {
        self.scene.set_text_reveal_before_text(target, before)
    }

    /// Displayed Unicode scalar length of `target` (post CSS `text-transform` /
    /// `white-space`), syncing any late fonts registered on the owning `EngineFile`.
    pub fn text_reveal_displayed_len(&mut self, target: ObjectRef) -> Option<usize> {
        self.sync_assets();
        self.scene.text_reveal_displayed_len(target)
    }

    /// Board-local caret rectangle immediately after the last revealed cluster for
    /// `visible_chars` displayed Unicode scalars on `target`, syncing any late fonts
    /// registered on the owning `EngineFile`.
    pub fn text_reveal_caret_bounds(
        &mut self,
        target: ObjectRef,
        visible_chars: usize,
    ) -> Option<Aabb> {
        self.sync_assets();
        self.scene.text_reveal_caret_bounds(target, visible_chars)
    }

    /// Returns `true` if any awake node in the active scene currently requires a
    /// `backdrop-filter:` pass this frame (always `false` under Reduce Transparency).
    pub fn has_active_backdrop_filter(&self) -> bool {
        self.scene.has_active_backdrop_filter()
    }

    /// Sync late assets and draw the current frame into `renderer`.
    pub fn draw(
        &mut self,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> FrameDrawStats {
        self.sync_assets();
        self.scene.draw(renderer, factory)
    }

    /// Sync late assets and draw the current frame into a host-owned, already-populated
    /// [`crate::draw_order::ExternalBackdropRoot`] canvas so `backdrop-filter:` boxes
    /// in this player sample and blur pixels drawn by lower layers.
    ///
    /// Returns `Err(BackdropRootDrawError::NotStarted)` without touching `backdrop.canvas`
    /// if `backdrop` is invalid or the initial `resume_canvas_content` returns `None`,
    /// or `Err(BackdropRootDrawError::InterruptedMidFrame)` if a mid-frame resume fails
    /// after a backdrop blur split.
    pub fn draw_into_backdrop_root(
        &mut self,
        backdrop: crate::draw_order::ExternalBackdropRoot,
        factory: &mut dyn Factory,
    ) -> Result<FrameDrawStats, crate::draw_order::BackdropRootDrawError> {
        self.sync_assets();
        self.scene.draw_into_backdrop_root(backdrop, factory)
    }

    /// Build the flat accessibility semantics snapshot for the current frame.
    pub fn semantic_snapshot(&self) -> Vec<SemanticNodeSnapshot> {
        self.scene.semantic_snapshot()
    }
}

fn make_lazy_model3d_sync(
    assets: Rc<RefCell<EngineAssetStore>>,
    synced_asset_revision: Rc<Cell<u64>>,
    synced_models3d_revision: Rc<Cell<u64>>,
) -> Rc<dyn Fn(&mut Scene)> {
    Rc::new(move |scene: &mut Scene| {
        let store = assets.borrow();
        if store.revision != synced_asset_revision.get() {
            // Synchronize the complete outstanding asset revision (including any
            // replacement scripts or shaders) before `apply_command_buffer`
            // instantiates pending controllers so superseded controllers never run.
            store.sync_assets_without_instantiating(scene, true);
            synced_asset_revision.set(store.revision);
            synced_models3d_revision.set(store.models3d_revision);
        } else if !store.models3d.is_empty()
            && store.models3d_revision != synced_models3d_revision.get()
        {
            store.sync_models3d_into_scene(scene);
            synced_models3d_revision.set(store.models3d_revision);
        }
    })
}

fn collect_events(
    presses: &[PressReport],
    swipes: &[SwipeReport],
    presentation_drags: &[crate::scroll::PresentationDragReport],
    scroll_snaps: &[crate::scroll::ScrollSnapReport],
    state_changes: &[StateChangeReport],
    ordered_reports: &[EngineOrderedReport],
    focus_changed: bool,
    focused_node: Option<NodeIdx>,
    out: &mut Vec<EnginePlayerEvent>,
) {
    for p in presses {
        out.push(EnginePlayerEvent::Press(p.clone()));
    }
    for s in swipes {
        out.push(EnginePlayerEvent::Swipe(*s));
    }
    for pd in presentation_drags {
        out.push(EnginePlayerEvent::PresentationDrag(*pd));
    }
    for snap in scroll_snaps {
        out.push(EnginePlayerEvent::ScrollSnap(*snap));
    }
    for sc in state_changes {
        out.push(EnginePlayerEvent::StateChange(*sc));
    }
    for rep in ordered_reports {
        match rep {
            EngineOrderedReport::Reported(ev) => out.push(EnginePlayerEvent::Reported(ev.clone())),
            EngineOrderedReport::ScriptEvent(sev) => {
                out.push(EnginePlayerEvent::ScriptEvent(sev.clone()))
            }
        }
    }
    if focus_changed {
        out.push(EnginePlayerEvent::FocusChanged(focused_node));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nxcb::NxcbBuilder;
    use crate::scene::{PROP_NODE_X, TYPE_LAYOUT_COMPONENT};
    use crate::shape::{
        PROP_PATH_HEIGHT, PROP_PATH_WIDTH, PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_RECTANGLE,
        TYPE_SHAPE, TYPE_SOLID_COLOR,
    };
    use nux_render_api::{RecordingFactory, RenderImageSizeState};
    use std::any::Any;

    struct StubImg {
        size: RenderImageSizeState,
        w: u32,
        h: u32,
    }
    impl StubImg {
        fn new(w: u32, h: u32) -> Rc<Self> {
            Rc::new(Self {
                size: RenderImageSizeState::default(),
                w,
                h,
            })
        }
    }
    impl RenderImage for StubImg {
        fn image_size_state(&self) -> &RenderImageSizeState {
            &self.size
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn retain_image(&self) -> Rc<dyn RenderImage> {
            Self::new(self.w, self.h)
        }
        fn image_identity(&self) -> usize {
            ((self.w as usize) << 16) | (self.h as usize)
        }
        fn width(&self) -> u32 {
            self.w
        }
        fn height(&self) -> u32 {
            self.h
        }
    }

    #[test]
    fn engine_file_player_multi_round_driver_and_late_asset_sync() {
        let mut file = EngineFile::new_empty(320.0, 200.0).expect("empty file");
        assert_eq!(file.artboard_count(), 1);
        assert_eq!(file.artboard(0).expect("ab0").name, "main");

        let mut player = file.instantiate(0).expect("player");

        // Driver builds a box + rect in round 0, shifts x in round 1, then settles in round 2.
        struct TwoRoundDriver;
        impl EngineDriver for TwoRoundDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                match round.index {
                    0 => {
                        let mut b = NxcbBuilder::new();
                        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                            .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
                            .create(3, TYPE_RECTANGLE, Some(ObjectRef::Id(2)), None)
                            .set_number(ObjectRef::Id(3), PROP_PATH_WIDTH, 40.0)
                            .set_number(ObjectRef::Id(3), PROP_PATH_HEIGHT, 20.0)
                            .create(4, TYPE_FILL, Some(ObjectRef::Id(2)), None)
                            .create(5, TYPE_SOLID_COLOR, Some(ObjectRef::Id(4)), None)
                            .set_color(ObjectRef::Id(5), PROP_SOLID_COLOR_VALUE, 0xff112233);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    1 => {
                        writer.set_number(ObjectRef::Id(2), PROP_NODE_X, 55.0);
                    }
                    _ => {}
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(TwoRoundDriver)));
        let out = player.step(&EngineStepInput::default()).expect("step");
        assert!(out.settled);
        assert_eq!(out.rounds_run, 3);
        let shape_idx = player.scene.resolve_ref(ObjectRef::Id(2)).expect("shape");
        assert_eq!(player.scene.transforms.world(shape_idx)[4], 55.0);

        // Late-arriving named image registered on EngineFile syncs automatically on draw/step.
        let (aid, is_new) = file.register_image("hero", StubImg::new(64, 32));
        assert!(is_new);
        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = player.draw(&mut renderer, &mut factory);
        assert_eq!(draw.draw.shapes_drawn, 1);
        assert!(player.scene.media.asset(aid).is_some());

        // Viewport resize updates layout size cleanly.
        player.set_layout_size(400.0, 300.0).expect("resize");
        assert_eq!(player.layout_size(), (400.0, 300.0));
    }

    #[test]
    fn engine_player_cuts_off_unsettled_driver_at_max_rounds() {
        let file = EngineFile::new_empty(100.0, 100.0).expect("file");
        let mut player = file.instantiate(0).expect("player");

        struct AlwaysWritesDriver(f32);
        impl EngineDriver for AlwaysWritesDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index == 0 && writer.scene().resolve_ref(ObjectRef::Id(1)).is_none() {
                    let mut b = NxcbBuilder::new();
                    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
                    let _ = writer.apply_command_buffer(&b.finish());
                } else {
                    self.0 += 1.0;
                    writer.set_number(ObjectRef::Id(1), PROP_NODE_X, self.0);
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(AlwaysWritesDriver(0.0))));
        let out = player.step(&EngineStepInput::default()).expect("step");
        assert!(!out.settled);
        assert_eq!(out.rounds_run, MAX_DRIVER_ROUNDS);
    }

    #[test]
    fn editor_inspection_helpers_roundtrip() {
        use crate::scene::{DriverPropertyKind, OwnedPropertyValue, default_property_value};
        use nux_kernels::css_layout::keys as css_keys;

        let file = EngineFile::new_empty(400.0, 300.0).expect("empty file");
        assert!(!file.has_image("missing.png"));
        file.register_image_placeholder_if_missing("missing.png", 32.0, 16.0);
        assert!(file.has_image("missing.png"));
        file.register_video_placeholder_if_missing("clip.mp4");
        assert!(file.has_video("clip.mp4"));

        let mut p1 = file.instantiate(0).expect("p1");
        let p2 = file.instantiate(0).expect("p2");
        assert_ne!(p1.id(), p2.id());

        let mut b = NxcbBuilder::new();
        b.create(10, 409, Some(ObjectRef::Loaded(0)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 80.0)
            .set_number(ObjectRef::Id(10), 18, 0.75)
            .create(20, 409, Some(ObjectRef::Id(10)), None)
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 30.0);
        p1.apply_command_buffer(&b.finish()).expect("apply");
        p1.refresh_layout();

        let slot10 = p1.scene.command_slot(10).expect("slot 10");
        let slot11 = p1.scene.command_slot(11).expect("slot 11");
        let slot20 = p1.scene.command_slot(20).expect("slot 20");
        assert!(p1.scene.is_slot_alive(slot10));
        assert_eq!(p1.scene.node_parent(slot10), Some(0));
        assert_eq!(p1.scene.node_parent(slot20), Some(slot10));
        assert!(p1.scene.node_children(slot10).contains(&slot20));
        assert_eq!(p1.scene.node_ancestry(slot20), vec![slot20, slot10, 0]);
        assert!(p1.scene.node_is_drawn(slot20));

        let b10 = p1.scene.node_world_bounds(slot10).expect("bounds 10");
        assert!((b10.max_x - b10.min_x - 120.0).abs() < 0.01);
        assert!((b10.max_y - b10.min_y - 80.0).abs() < 0.01);

        let hits = p1.scene.hit_test_nodes_with_bounds(10.0, 10.0);
        let hit_slots: Vec<u32> = hits.iter().map(|(s, _)| *s).collect();
        assert_eq!(hit_slots.first().copied(), Some(slot20));
        assert!(hit_slots.contains(&slot10));

        assert_eq!(
            p1.scene
                .read_property(slot10, 18, DriverPropertyKind::Number),
            Some(OwnedPropertyValue::Number(0.75))
        );
        assert_eq!(
            p1.scene
                .read_property(slot11, css_keys::WIDTH_KIND + 1, DriverPropertyKind::Number),
            Some(OwnedPropertyValue::Number(120.0))
        );
        assert_eq!(
            default_property_value(409, 18, DriverPropertyKind::Number),
            Some(OwnedPropertyValue::Number(1.0))
        );
        assert_eq!(
            default_property_value(
                css_keys::LAYOUT_CSS_STYLE,
                css_keys::WIDTH_KIND + 1,
                DriverPropertyKind::Number
            ),
            Some(OwnedPropertyValue::Number(css_keys::default_value(
                css_keys::WIDTH_KIND + 1
            )))
        );
    }

    #[test]
    fn placeholder_media_dimensions_and_host_inspection_helpers() {
        use crate::input::{PROP_TEXT_INPUT_MULTILINE, PROP_TEXT_INPUT_TEXT, TYPE_TEXT_INPUT};
        use crate::media::{PROP_IMAGE_ASSET_ID, TYPE_IMAGE};
        use crate::scene::EnginePressKind;
        use crate::video::{PROP_VIDEO_AUTOPLAY, TYPE_VIDEO};
        use nux_kernels::css_layout::keys as css_keys;
        use nux_kernels::math::aabb::Aabb;

        let mut file = EngineFile::new_empty(400.0, 600.0).expect("file");
        // Image registered with 1x1 stub but declared 1200x600 intrinsic aspect ratio.
        file.register_image_sized("hero.png", StubImg::new(1, 1), 1200.0, 600.0);
        // Video registered with declared 320x180 intrinsic dimensions before any decoded frame.
        file.register_video(
            "intro.mp4",
            VideoAssetEntry {
                asset_id: u32::MAX,
                source_key: "assets/intro.mp4".to_owned(),
                content_type: "video/mp4".to_owned(),
                duration: 5.0,
                width: 320.0,
                height: 180.0,
                encoded_bytes: None,
            },
        );
        let mut player = file.instantiate(0).expect("player");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 2) // column
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 600.0)
            // Image inside a width=320 wrapper box, omitted height -> 320x160 from declared 1200x600.
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(11), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 320.0)
            .create(12, TYPE_IMAGE, Some(ObjectRef::Id(10)), None)
            .create(13, 1066, Some(ObjectRef::Id(12)), None) // LayoutParticipant
            .set_asset(ObjectRef::Id(12), PROP_IMAGE_ASSET_ID, "hero.png")
            // Video inside a width=320 wrapper box, omitted height -> 320x180 from declared 320x180.
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(21), css_keys::FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 320.0)
            .create(22, TYPE_VIDEO, Some(ObjectRef::Id(20)), None)
            .create(23, 1066, Some(ObjectRef::Id(22)), None) // LayoutParticipant
            .set_asset(ObjectRef::Id(22), PROP_IMAGE_ASSET_ID, "intro.mp4")
            .set_unsigned(ObjectRef::Id(22), PROP_VIDEO_AUTOPLAY, 1)
            // TextInput inside a sized box.
            .create(
                30,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(20)),
            )
            .create(
                31,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(30)),
                None,
            )
            .set_unsigned(ObjectRef::Id(31), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(31), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 44.0)
            .create(32, TYPE_TEXT_INPUT, Some(ObjectRef::Id(30)), None)
            .set_text(ObjectRef::Id(32), PROP_TEXT_INPUT_TEXT, "hi")
            .set_bool(ObjectRef::Id(32), PROP_TEXT_INPUT_MULTILINE, false);

        player.apply_command_buffer(&b.finish()).expect("apply");
        player.refresh_layout();

        let slot1 = player.scene.command_slot(1).expect("slot 1");
        let slot10 = player.scene.command_slot(10).expect("slot 10");
        let slot20 = player.scene.command_slot(20).expect("slot 20");
        let slot32 = player.scene.command_slot(32).expect("slot 32");

        assert_eq!(player.scene.node_command_id(slot10), Some(10));
        assert!(player.scene.alive_node_count() >= 5);
        assert_eq!(player.scene.node_flex_direction(slot1), Some(2));

        let img_rect = player.scene.node_layout_rect(slot10).expect("img rect");
        assert!(
            (img_rect.width - 320.0).abs() < 0.5 && (img_rect.height - 160.0).abs() < 0.5,
            "declared 1200x600 image at width=320 should lay out at 320x160, got {img_rect:?}"
        );
        let vid_rect = player.scene.node_layout_rect(slot20).expect("vid rect");
        assert!(
            (vid_rect.width - 320.0).abs() < 0.5 && (vid_rect.height - 180.0).abs() < 0.5,
            "declared 320x180 video at width=320 should lay out at 320x180, got {vid_rect:?}"
        );

        let visible = player
            .scene
            .visible_videos(Aabb::new(0.0, 0.0, 400.0, 600.0));
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].command_id, Some(22));
        assert_eq!(visible[0].source_key, "assets/intro.mp4");

        let inputs = player.scene.live_text_inputs();
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].command_id, Some(32));
        assert_eq!(inputs[0].text, "hi");
        assert!(inputs[0].bounds.is_some());

        assert_eq!(player.scene.collect_subtree_text(slot1), vec!["hi"]);
        assert!(player.scene.lifted_slots().is_empty());

        // Focus TextInput, type, backspace, submit -> verify PressKind::Change & Submit reports.
        let out = player
            .step(&EngineStepInput {
                dt: 1.0 / 60.0,
                focus_inputs: vec![
                    EngineFocusInput::SetFocus(Some(ObjectRef::Id(32))),
                    EngineFocusInput::InsertText("!".to_owned()),
                    EngineFocusInput::Submit,
                ],
                ..EngineStepInput::default()
            })
            .expect("step");
        assert_eq!(out.presses.len(), 2);
        assert_eq!(out.presses[0].kind, EnginePressKind::Change);
        assert_eq!(out.presses[0].object, Some(ObjectRef::Id(32)));
        assert_eq!(out.presses[0].text.as_deref(), Some("hi!"));
        assert_eq!(out.presses[1].kind, EnginePressKind::Submit);
        assert_eq!(out.presses[1].object, Some(ObjectRef::Id(32)));
        assert_eq!(out.presses[1].text.as_deref(), Some("hi!"));
        assert_eq!(player.scene.node_command_id(slot32), Some(32));
    }

    #[test]
    fn collect_subtree_text_respects_css_visibility_override_and_prunes_collapsed() {
        use crate::input::{PROP_TEXT_INPUT_MULTILINE, PROP_TEXT_INPUT_TEXT, TYPE_TEXT_INPUT};
        use crate::nxcb::NxcbBuilder;
        use crate::scene::TYPE_LAYOUT_COMPONENT;
        use nux_kernels::css_layout::keys as css_keys;

        let file = EngineFile::new_empty(200.0, 400.0).expect("empty file");
        let mut player = file.instantiate(0).expect("player");
        let _ = player.set_layout_size(200.0, 400.0);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            // Hidden container (`visibility: hidden`).
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(
                11,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(10)),
                None,
            )
            .set_unsigned(ObjectRef::Id(11), css_keys::VISIBILITY, 1)
            // Child inheriting hidden visibility.
            .create(12, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(10)), None)
            .create(13, TYPE_TEXT_INPUT, Some(ObjectRef::Id(12)), None)
            .set_text(
                ObjectRef::Id(13),
                PROP_TEXT_INPUT_TEXT,
                "Hidden inside hidden",
            )
            .set_bool(ObjectRef::Id(13), PROP_TEXT_INPUT_MULTILINE, false)
            // Child opting back into `visibility: visible`.
            .create(
                14,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(10)),
                Some(ObjectRef::Id(12)),
            )
            .create(
                15,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(14)),
                None,
            )
            .set_unsigned(ObjectRef::Id(15), css_keys::VISIBILITY, 0)
            .create(16, TYPE_TEXT_INPUT, Some(ObjectRef::Id(14)), None)
            .set_text(
                ObjectRef::Id(16),
                PROP_TEXT_INPUT_TEXT,
                "Visible inside hidden",
            )
            .set_bool(ObjectRef::Id(16), PROP_TEXT_INPUT_MULTILINE, false)
            // Collapsed container (`display: none`) containing an explicit `visibility: visible` child.
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(
                21,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(20)),
                None,
            )
            .set_unsigned(ObjectRef::Id(21), css_keys::DISPLAY, 3)
            .create(22, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(20)), None)
            .create(
                23,
                css_keys::LAYOUT_CSS_STYLE,
                Some(ObjectRef::Id(22)),
                None,
            )
            .set_unsigned(ObjectRef::Id(23), css_keys::VISIBILITY, 0)
            .create(24, TYPE_TEXT_INPUT, Some(ObjectRef::Id(22)), None)
            .set_text(
                ObjectRef::Id(24),
                PROP_TEXT_INPUT_TEXT,
                "Hidden by collapsed branch",
            )
            .set_bool(ObjectRef::Id(24), PROP_TEXT_INPUT_MULTILINE, false);

        player.apply_command_buffer(&b.finish()).expect("apply");
        player.refresh_layout();

        assert_eq!(
            player.scene.collect_subtree_text(0),
            vec!["Visible inside hidden"]
        );
        let collapsed_child = player.scene.command_slot(22).expect("collapsed child slot");
        assert!(
            player
                .scene
                .collect_subtree_text(collapsed_child)
                .is_empty()
        );
    }

    #[test]
    fn component_origin_pivot_visibility_override_artboard_block_and_shared_artboards() {
        use crate::nxcb::NxcbBuilder;
        use crate::scene::{
            PROP_COMPONENT_ORIGIN_X, PROP_COMPONENT_ORIGIN_Y, PROP_SCALE_X, PROP_SCALE_Y,
            TYPE_LAYOUT_COMPONENT,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // 1. Artboard defaults to CSS Block so a width-auto child stretches to 342px.
        // 2. ComponentOrigin (1039) with origin=(0.5, 0.5) pivots scale=2 around box center.
        // 3. CSS visibility:visible child inside visibility:hidden wrapper is drawn and hit.
        let mut file = EngineFile::new_empty(342.0, 200.0).expect("empty file");
        let file_clone = file.clone();
        let mut player = file.instantiate(0).expect("player");
        let mut b = NxcbBuilder::new();
        // Auto-width block child (id 1) of root artboard -> stretches to 342x40.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0)
            // Scaled box (id 3): 20x20 at (0, 40) with ComponentOrigin(0.5, 0.5) & scale=2
            // -> drawn world AABB is [-10, 30] x [30, 70].
            .create(
                3,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 20.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 20.0)
            .set_number(ObjectRef::Id(3), PROP_SCALE_X, 2.0)
            .set_number(ObjectRef::Id(3), PROP_SCALE_Y, 2.0)
            .create(5, 1039, Some(ObjectRef::Id(3)), None)
            .set_number(ObjectRef::Id(5), PROP_COMPONENT_ORIGIN_X, 0.5)
            .set_number(ObjectRef::Id(5), PROP_COMPONENT_ORIGIN_Y, 0.5)
            // Visibility: hidden wrapper (id 6) containing visible child (id 8).
            .create(
                6,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(3)),
            )
            .create(7, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(6)), None)
            .set_unsigned(ObjectRef::Id(7), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(7), css_keys::WIDTH_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(7), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(7), css_keys::HEIGHT_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(7), css_keys::VISIBILITY, 1)
            .create(8, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(6)), None)
            .create(9, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(8)), None)
            .set_unsigned(ObjectRef::Id(9), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(9), css_keys::WIDTH_KIND + 1, 12.0)
            .set_unsigned(ObjectRef::Id(9), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(9), css_keys::HEIGHT_KIND + 1, 12.0)
            .set_unsigned(ObjectRef::Id(9), css_keys::VISIBILITY, 0);

        player.apply_command_buffer(&b.finish()).expect("apply");
        player.refresh_layout();

        let s1 = player.scene.command_slot(1).expect("s1");
        let s3 = player.scene.command_slot(3).expect("s3");
        let s6 = player.scene.command_slot(6).expect("s6");
        let s8 = player.scene.command_slot(8).expect("s8");

        let r1 = player.scene.node_layout_rect(s1).expect("r1");
        assert!(
            (r1.width - 342.0).abs() < 0.5,
            "Artboard block default should stretch width-auto child to 342, got {r1:?}"
        );

        let b3 = player.scene.node_world_bounds(s3).expect("b3");
        assert!(
            (b3.min_x - (-10.0)).abs() < 0.1
                && (b3.max_x - 30.0).abs() < 0.1
                && (b3.min_y - 30.0).abs() < 0.1
                && (b3.max_y - 70.0).abs() < 0.1,
            "ComponentOrigin(0.5, 0.5) scale=2 must pivot about center: {b3:?}"
        );

        assert!(
            !player.scene.node_is_drawn(s6),
            "visibility:hidden wrapper is not drawn"
        );
        assert!(
            player.scene.node_is_drawn(s8),
            "visibility:visible child inside hidden wrapper IS drawn"
        );
        let hits = player.scene.hit_test_nodes_with_bounds(6.0, 66.0);
        assert!(
            hits.iter().any(|(slot, _)| *slot == s8) && !hits.iter().any(|(slot, _)| *slot == s6),
            "hit test must return visible child s8={s8} and skip hidden wrapper s6={s6}: {hits:?}"
        );

        // 4. Shared artboard list across cloned EngineFile handles.
        let idx = file
            .add_empty_artboard("card", 100.0, 80.0)
            .expect("add artboard");
        assert_eq!(file_clone.artboard_index_by_name("card"), Some(idx));
    }

    #[test]
    fn interleaved_draw_ops_and_linear_animation_scrub_work_with_opacity_override() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME, PROP_KEYFRAME_INTERP_TYPE,
            TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };
        use crate::scene::PROP_OPACITY;
        use nux_kernels::css_layout::keys as css_keys;

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(1)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xffff_ffff)
            // Unpainted marker child (id = 5)
            .create(5, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(6, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(5)), None)
            .set_unsigned(ObjectRef::Id(6), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::WIDTH_KIND + 1, 80.0)
            .set_unsigned(ObjectRef::Id(6), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(6), css_keys::HEIGHT_KIND + 1, 80.0)
            // Trailing painted sibling (id = 7)
            .create(
                7,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(5)),
            )
            .create(8, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(7)), None)
            .set_unsigned(ObjectRef::Id(8), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(8), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::HEIGHT_KIND + 1, 50.0)
            .create(9, TYPE_FILL, Some(ObjectRef::Id(7)), None)
            .create(10, TYPE_SOLID_COLOR, Some(ObjectRef::Id(9)), None)
            .set_color(ObjectRef::Id(10), PROP_SOLID_COLOR_VALUE, 0xff00_ff88)
            // LinearAnimation (id = 11) scrubbing container 1's opacity from 0.25 -> 0.75 over 1s
            .create(11, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(11), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(11), PROP_ANIM_DURATION, 60)
            .create(12, TYPE_KEYED_OBJECT, None, None)
            .set_unsigned(ObjectRef::Id(12), PROP_KEYED_OBJECT_ID, 0)
            .create(13, TYPE_KEYED_PROPERTY, None, None)
            .set_unsigned(
                ObjectRef::Id(13),
                PROP_KEYED_PROPERTY_KEY,
                PROP_OPACITY as u32,
            )
            .create(14, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 0.25)
            .create(15, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(15), PROP_KEYFRAME_FRAME, 60)
            .set_unsigned(ObjectRef::Id(15), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(15), PROP_KEYFRAME_DOUBLE_VALUE, 0.75);

        let def = EngineArtboardDef {
            name: "rec".to_string(),
            width: 200.0,
            height: 200.0,
            init_nxcb: b.finish(),
            animations: vec![EngineMotionMeta {
                name: "timeline".to_string(),
                definition_id: 11,
                is_state_machine: false,
                targets: vec![1],
            }],
            state_machines: Vec::new(),
            default_state_machine_index: None,
        };
        let file = EngineFile::from_artboards(vec![def]);
        let mut player = file.instantiate(0).expect("instantiate");
        assert!(player.apply_linear_animation_at(0, 0.5));

        let container = player.scene.resolve_ref(ObjectRef::Id(1)).expect("c1");
        let marker = player.scene.resolve_ref(ObjectRef::Id(5)).expect("m5");
        let sibling = player.scene.resolve_ref(ObjectRef::Id(7)).expect("s7");
        assert!((player.scene.transforms.render_opacity(container) - 0.5).abs() < 1e-3);
        assert!((player.scene.transforms.render_opacity(sibling) - 0.5).abs() < 1e-3);

        let mut factory = RecordingFactory::new();
        let ops = player.prepare_interleaved_draw_ops(&[marker], &mut factory);
        let enter_pos = ops
            .iter()
            .position(|op| *op == InterleavedDrawOp::EnterContainer(container))
            .expect("enter container");
        let marker_pos = ops
            .iter()
            .position(|op| *op == InterleavedDrawOp::Marker(marker))
            .expect("marker");
        let sibling_paint_pos = ops
            .iter()
            .position(|op| matches!(op, InterleavedDrawOp::Op(DrawOp::BoxPaint { node, .. }) if *node == sibling))
            .expect("sibling paint");
        let leave_pos = ops
            .iter()
            .position(|op| *op == InterleavedDrawOp::LeaveContainer(container))
            .expect("leave container");
        assert!(
            enter_pos < marker_pos
                && marker_pos < sibling_paint_pos
                && sibling_paint_pos < leave_pos
        );

        // Temporarily override container opacity to 1.0 and verify sibling render_opacity follows, then restores.
        let prev = player.set_node_opacity_override(container, 1.0);
        assert!((prev - 0.5).abs() < 1e-3);
        assert!((player.scene.transforms.render_opacity(sibling) - 1.0).abs() < 1e-3);
        let _ = player.set_node_opacity_override(container, prev);
        assert!((player.scene.transforms.render_opacity(sibling) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn apply_linear_animation_def_at_scrubs_sparse_command_targets_on_empty_file() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME, PROP_KEYFRAME_INTERP_TYPE,
            TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };
        use crate::scene::PROP_OPACITY;
        use nux_kernels::css_layout::keys as css_keys;

        let file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        let mut player = file.instantiate(0).expect("instantiate empty");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            // Standalone LinearAnimation targeting slot 1 (slot 0 intentionally absent).
            .create(11, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(11), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(11), PROP_ANIM_DURATION, 60)
            .create(12, TYPE_KEYED_OBJECT, None, None)
            .set_unsigned(ObjectRef::Id(12), PROP_KEYED_OBJECT_ID, 1)
            .create(13, TYPE_KEYED_PROPERTY, None, None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYED_PROPERTY_KEY, PROP_OPACITY as u32)
            .create(14, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 0.2)
            .create(15, TYPE_KEYFRAME_DOUBLE, None, None)
            .set_unsigned(ObjectRef::Id(15), PROP_KEYFRAME_FRAME, 60)
            .set_unsigned(ObjectRef::Id(15), PROP_KEYFRAME_INTERP_TYPE, 1)
            .set_number(ObjectRef::Id(15), PROP_KEYFRAME_DOUBLE_VALUE, 0.8);

        player.apply_command_buffer(&b.finish()).expect("apply nxcb");
        let container = player.scene.resolve_ref(ObjectRef::Id(1)).expect("container");
        let targets = [None, Some(1)];

        assert!(player.apply_linear_animation_def_at(11, &targets, 0.5));
        assert!((player.scene.transforms.render_opacity(container) - 0.5).abs() < 1e-3);

        // Scrub backwards cleanly and reject unknown definition IDs.
        assert!(player.apply_linear_animation_def_at(11, &targets, 0.0));
        assert!((player.scene.transforms.render_opacity(container) - 0.2).abs() < 1e-3);
        assert!(!player.apply_linear_animation_def_at(999, &targets, 0.5));
    }

    #[test]
    fn translucent_box_creates_stacking_context_painting_after_in_flow_siblings() {
        use crate::scene::PROP_OPACITY;
        use nux_kernels::css_layout::keys as css_keys;

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
            // First child: translucent (opacity = 0.8) -> creates a z:0 stacking context.
            .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(3), PROP_OPACITY, 0.8)
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 50.0)
            .create(5, TYPE_FILL, Some(ObjectRef::Id(3)), None)
            .create(6, TYPE_SOLID_COLOR, Some(ObjectRef::Id(5)), None)
            .set_color(ObjectRef::Id(6), PROP_SOLID_COLOR_VALUE, 0xff00_ccff)
            // Second child: opaque in-flow sibling (no stacking context).
            .create(
                7,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            )
            .create(8, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(7)), None)
            .set_unsigned(ObjectRef::Id(8), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::WIDTH_KIND + 1, 50.0)
            .set_unsigned(ObjectRef::Id(8), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(8), css_keys::HEIGHT_KIND + 1, 50.0)
            .create(9, TYPE_FILL, Some(ObjectRef::Id(7)), None)
            .create(10, TYPE_SOLID_COLOR, Some(ObjectRef::Id(9)), None)
            .set_color(ObjectRef::Id(10), PROP_SOLID_COLOR_VALUE, 0xffe0_6020);

        let def = EngineArtboardDef {
            name: "stack".to_string(),
            width: 200.0,
            height: 200.0,
            init_nxcb: b.finish(),
            animations: Vec::new(),
            state_machines: Vec::new(),
            default_state_machine_index: None,
        };
        let file = EngineFile::from_artboards(vec![def]);
        let mut player = file.instantiate(0).expect("instantiate");
        player.refresh_layout();

        let translucent = player.scene.resolve_ref(ObjectRef::Id(3)).expect("t");
        let opaque = player.scene.resolve_ref(ObjectRef::Id(7)).expect("o");
        let mut factory = RecordingFactory::new();
        let ops = player.prepare_interleaved_draw_ops(&[opaque], &mut factory);
        let translucent_pos = ops
            .iter()
            .position(|op| matches!(op, InterleavedDrawOp::Op(DrawOp::BoxPaint { node, .. }) if *node == translucent))
            .expect("translucent paint");
        let opaque_pos = ops
            .iter()
            .position(|op| *op == InterleavedDrawOp::Marker(opaque))
            .expect("opaque marker");
        assert!(
            opaque_pos < translucent_pos,
            "CSS opacity < 1 stacking context must paint after opaque in-flow sibling"
        );
    }

    #[test]
    fn tapping_input_or_pressable_does_not_mark_pointer_scroll_taken() {
        use crate::scroll::PROP_SCROLL_INTERACTIVE;
        use nux_kernels::css_layout::keys as css_keys;

        let mut player = EngineFile::new_empty(390.0, 844.0)
            .expect("empty")
            .instantiate(0)
            .expect("instantiate");
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 80.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::PRESSABLE, 1)
            .create(3, 521, Some(ObjectRef::Id(1)), None)
            .set_bool(ObjectRef::Id(3), PROP_SCROLL_INTERACTIVE, true)
            // Overflowing child so the scroll container has room to scroll.
            .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None)
            .set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 300.0)
            .set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 300.0);
        player.apply_command_buffer(&b.finish()).expect("apply");
        player.refresh_layout();

        let down = player
            .step(&EngineStepInput {
                dt: 0.016,
                pointer_events: vec![EnginePointerEvent::Down {
                    x: 20.0,
                    y: 20.0,
                    pointer_id: 7,
                }],
                ..Default::default()
            })
            .expect("down");
        assert!(
            down.taken_pointer_ids.is_empty(),
            "Down on pressable/scroll candidate must not report scroll-taken pointer: {:?}",
            down.taken_pointer_ids
        );

        let up = player
            .step(&EngineStepInput {
                dt: 0.016,
                pointer_events: vec![EnginePointerEvent::Up {
                    x: 20.0,
                    y: 20.0,
                    pointer_id: 7,
                }],
                ..Default::default()
            })
            .expect("up");
        assert!(
            up.taken_pointer_ids.is_empty(),
            "Tap Up must not report scroll-taken pointer: {:?}",
            up.taken_pointer_ids
        );

        // Now cross scroll threshold with Move: pointer_id must be listed once.
        let _ = player
            .step(&EngineStepInput {
                dt: 0.016,
                pointer_events: vec![EnginePointerEvent::Down {
                    x: 20.0,
                    y: 20.0,
                    pointer_id: 9,
                }],
                ..Default::default()
            })
            .expect("down2");
        let moved = player
            .step(&EngineStepInput {
                dt: 0.016,
                pointer_events: vec![EnginePointerEvent::Move {
                    x: 20.0,
                    y: 60.0,
                    dt: 0.016,
                    pointer_id: 9,
                }],
                ..Default::default()
            })
            .expect("move");
        assert_eq!(moved.taken_pointer_ids, vec![9]);
        let moved_again = player
            .step(&EngineStepInput {
                dt: 0.016,
                pointer_events: vec![EnginePointerEvent::Move {
                    x: 20.0,
                    y: 90.0,
                    dt: 0.016,
                    pointer_id: 9,
                }],
                ..Default::default()
            })
            .expect("move2");
        assert!(
            moved_again.taken_pointer_ids.is_empty(),
            "Scroll-taken pointer must be reported only once, on the threshold-crossing step"
        );
    }

    #[test]
    fn awake_content_height_measures_top_active_sheet_and_direct_leaf_text() {
        use nux_kernels::css_layout::keys as css_keys;

        // Case 1: two stacked awake rows (600pt behind + 160pt top sheet) -> 160pt.
        let mut player = EngineFile::new_empty(390.0, 844.0)
            .expect("empty")
            .instantiate(0)
            .expect("instantiate");
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 390.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 600.0)
            .create(
                3,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            )
            .create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None)
            .set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 390.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 160.0)
            .set_unsigned(ObjectRef::Id(4), css_keys::POSITION, 1)
            .set_unsigned(ObjectRef::Id(4), css_keys::INSET_TOP_KIND + 6, 1)
            .set_number(ObjectRef::Id(4), css_keys::INSET_TOP_KIND + 7, 0.0);
        player.apply_command_buffer(&b.finish()).expect("apply");
        player.refresh_layout();
        let h = player.awake_content_height().expect("sheet height");
        assert!((h - 160.0).abs() < 0.5, "expected top sheet 160, got {h}");

        // Case 2: direct Text leaf under artboard 0 (no Box wrapper) -> Some(h).
        let mut leaf_player = EngineFile::new_empty(390.0, 844.0)
            .expect("empty leaf")
            .instantiate(0)
            .expect("instantiate leaf");
        let mut lb = NxcbBuilder::new();
        lb.create(10, 134, Some(ObjectRef::Loaded(0)), None)
            .create(11, 135, Some(ObjectRef::Id(10)), None)
            .set_text(ObjectRef::Id(11), 268, "Hello direct text");
        leaf_player
            .apply_command_buffer(&lb.finish())
            .expect("apply leaf");
        leaf_player.refresh_layout();
        assert!(
            leaf_player.awake_content_height().is_some(),
            "direct Text leaf under artboard 0 must not return None"
        );
    }

    #[test]
    fn driver_settle_accumulates_primary_advance_and_sets_driver_wrote() {
        use crate::motion::{
            PROP_PROP_TRANSITION_DELAY, PROP_PROP_TRANSITION_DURATION,
            PROP_PROP_TRANSITION_END_EVENT, PROP_PROP_TRANSITION_KEY,
            PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
        };
        use crate::scene::{PROP_NODE_X, TYPE_LAYOUT_COMPONENT};
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};

        struct ColorWriteOnReportDriver;
        impl EngineDriver for ColorWriteOnReportDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round
                    .events
                    .iter()
                    .any(|ev| matches!(ev, EnginePlayerEvent::Reported(n) if n == "#t 1 end"))
                {
                    // Non-structural fill color write: does not move transforms or layout rects.
                    writer.set_color(ObjectRef::Id(3), PROP_SOLID_COLOR_VALUE, 0xFF00_FF00);
                }
                Ok(())
            }
        }

        let mut player = EngineFile::new_empty(200.0, 200.0)
            .expect("empty")
            .instantiate(0)
            .expect("instantiate");
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0)
            .create(2, TYPE_FILL, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_SOLID_COLOR, Some(ObjectRef::Id(2)), None)
            .set_color(ObjectRef::Id(3), PROP_SOLID_COLOR_VALUE, 0xFFFF_0000)
            .create(4, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(4),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(4), PROP_PROP_TRANSITION_DURATION, 0.2)
            .set_number(ObjectRef::Id(4), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(4), PROP_PROP_TRANSITION_REDUCIBLE, true)
            .set_text(ObjectRef::Id(4), PROP_PROP_TRANSITION_END_EVENT, "#t 1 end");
        player.apply_command_buffer(&b.finish()).expect("apply");
        player.set_driver(Some(Box::new(ColorWriteOnReportDriver)));

        // Prime scene and start transition on X.
        let _ = player.step(&EngineStepInput::default()).expect("prime");
        assert!(
            player
                .scene
                .set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 50.0)
        );

        // Step 0.25s: primary advance settles transition (writes_emitted > 0, transforms_updated > 0)
        // and emits `#t 1 end`; driver writes fill color (non-structural), triggering settle step(0.0).
        let out = player
            .step(&EngineStepInput {
                dt: 0.25,
                ..EngineStepInput::default()
            })
            .expect("step");
        assert!(
            out.driver_wrote,
            "non-structural driver write must set driver_wrote"
        );
        assert!(
            out.advance.motion.writes_emitted > 0,
            "primary advance motion writes_emitted must not be clobbered by settle round"
        );
        assert!(
            out.advance.transforms_updated > 0,
            "primary advance transforms_updated must not be clobbered by settle round"
        );

        // Next idle step has driver_wrote == false.
        let idle = player.step(&EngineStepInput::default()).expect("idle");
        assert!(!idle.driver_wrote);
    }

    #[test]
    fn driver_fire_sleep_settle_and_end_clears_owes_time() {
        use std::cell::Cell;
        use std::rc::Rc;

        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_ANIM_STATE_ANIMATION_ID,
            PROP_CONDITION_INPUT_ID, PROP_EVENT_NAME, PROP_FIRE_EVENT_ID, PROP_FIRE_EVENT_OCCURS,
            PROP_TRANSITION_STATE_TO_ID, TYPE_ANIMATION_STATE, TYPE_ENTRY_STATE, TYPE_EVENT,
            TYPE_LINEAR_ANIMATION, TYPE_STATE_MACHINE, TYPE_STATE_MACHINE_FIRE_EVENT,
            TYPE_STATE_MACHINE_LAYER, TYPE_STATE_MACHINE_TRIGGER, TYPE_STATE_TRANSITION,
            TYPE_TRANSITION_TRIGGER_CONDITION,
        };
        use crate::scene::TYPE_LAYOUT_COMPONENT;
        use crate::tree::NodeFlags;

        #[derive(Clone, Copy)]
        enum Action {
            None,
            Fire,
            Sleep,
            End,
        }

        struct ScriptedDriver {
            action: Rc<Cell<Action>>,
        }
        impl EngineDriver for ScriptedDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 {
                    return Ok(());
                }
                match self.action.replace(Action::None) {
                    Action::None => {}
                    Action::Fire => {
                        let mut b = NxcbBuilder::new();
                        b.fire_trigger(100, 20);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| e.to_string())?;
                    }
                    Action::Sleep => {
                        let mut b = NxcbBuilder::new();
                        b.sleep(true, &[ObjectRef::Id(1)]);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| e.to_string())?;
                    }
                    Action::End => {
                        let mut b = NxcbBuilder::new();
                        b.end_motion(100);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| e.to_string())?;
                    }
                }
                Ok(())
            }
        }

        let mut player = EngineFile::new_empty(200.0, 200.0)
            .expect("empty")
            .instantiate(0)
            .expect("instantiate");
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(5, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(5), PROP_EVENT_NAME, "#m 100 active")
            // Looping 1s animation (keeps owes_time == true while running)
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 1)
            // State machine: Entry -> Idle --(trigger 20)--> Active (looping anim + fires event 5)
            .create(15, TYPE_STATE_MACHINE, None, None)
            .create(
                20,
                TYPE_STATE_MACHINE_TRIGGER,
                Some(ObjectRef::Id(15)),
                None,
            )
            .create(21, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(15)), None)
            .create(22, TYPE_ENTRY_STATE, Some(ObjectRef::Id(21)), None)
            .create(23, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(21)), None)
            .create(24, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(21)), None)
            .set_id(
                ObjectRef::Id(24),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .create(
                25,
                TYPE_STATE_MACHINE_FIRE_EVENT,
                Some(ObjectRef::Id(24)),
                None,
            )
            .set_id(ObjectRef::Id(25), PROP_FIRE_EVENT_ID, ObjectRef::Id(5))
            .set_unsigned(ObjectRef::Id(25), PROP_FIRE_EVENT_OCCURS, 0)
            .create(26, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(22)), None)
            .set_id(
                ObjectRef::Id(26),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(23),
            )
            .create(27, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(23)), None)
            .set_id(
                ObjectRef::Id(27),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(24),
            )
            .create(
                28,
                TYPE_TRANSITION_TRIGGER_CONDITION,
                Some(ObjectRef::Id(27)),
                None,
            )
            .set_id(
                ObjectRef::Id(28),
                PROP_CONDITION_INPUT_ID,
                ObjectRef::Id(20),
            )
            .play(100, ObjectRef::Id(15), &[]);
        player.apply_command_buffer(&b.finish()).expect("apply");

        let action = Rc::new(Cell::new(Action::None));
        player.set_driver(Some(Box::new(ScriptedDriver {
            action: Rc::clone(&action),
        })));

        // Prime into Idle (no active timed motion yet -> owes_time == false).
        let prime = player.step(&EngineStepInput::default()).expect("prime");
        assert!(!prime.owes_time);

        // 1. Fire-only batch must mark driver_wrote, run settle, transition to Active, and report event.
        action.set(Action::Fire);
        let fired = player.step(&EngineStepInput::default()).expect("fire");
        assert!(fired.driver_wrote, "Fire-only batch must set driver_wrote");
        assert!(
            fired.rounds_run >= 2,
            "Fire-only batch must trigger settle round"
        );
        assert_eq!(fired.reported_events, vec!["#m 100 active".to_string()]);
        assert!(fired.owes_time, "looping animation in Active must owe time");

        // 2. Sleep-only batch must mark driver_wrote and sleep node 1 in the settle step.
        action.set(Action::Sleep);
        let slept = player.step(&EngineStepInput::default()).expect("sleep");
        assert!(slept.driver_wrote, "Sleep-only batch must set driver_wrote");
        let n1 = player.scene.resolve_ref(ObjectRef::Id(1)).unwrap();
        assert!(player.scene.tree.flags(n1).contains(NodeFlags::ASLEEP));

        // 3. Ending the last active motion in driver round 0 must clear owes_time from settle.
        action.set(Action::End);
        let ended = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("end");
        assert!(ended.driver_wrote, "End batch must set driver_wrote");
        assert!(
            !ended.owes_time && !ended.advance.owes_time,
            "ending the last active motion in a driver round must clear owes_time"
        );
    }

    #[test]
    fn desktop_hover_styles_cursor_resolution_and_pointer_leave() {
        use crate::layout::{
            CursorStyle, PROP_APP_CURSOR_STYLE, PROP_APP_HOVER_BACKGROUND_COLOR,
            PROP_APP_HOVER_OPACITY,
        };
        use crate::scene::TYPE_LAYOUT_COMPONENT;
        use nux_kernels::css_layout::keys as css_keys;

        let mut b = NxcbBuilder::new();
        // Root container (id 1) 300x100 row
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1); // flex
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 0); // row

        // Child A (id 3): 100x100 with :hover background + opacity + explicit grab cursor
        b.create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None);
        b.create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None);
        b.set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 100.0);
        b.set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 100.0);
        b.set_color(
            ObjectRef::Id(4),
            PROP_APP_HOVER_BACKGROUND_COLOR,
            0xFF27_272A,
        );
        b.set_number(ObjectRef::Id(4), PROP_APP_HOVER_OPACITY, 0.85);
        b.set_text(ObjectRef::Id(4), PROP_APP_CURSOR_STYLE, "grab");

        // Child B (id 5): 100x100 pressable without explicit cursor -> pointer fallback, no hover look
        b.create(
            5,
            TYPE_LAYOUT_COMPONENT,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(3)),
        );
        b.create(6, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(5)), None);
        b.set_unsigned(ObjectRef::Id(6), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(6), css_keys::WIDTH_KIND + 1, 100.0);
        b.set_unsigned(ObjectRef::Id(6), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(6), css_keys::HEIGHT_KIND + 1, 100.0);
        b.set_unsigned(ObjectRef::Id(6), css_keys::PRESSABLE, 1);

        // Child C (id 7): 100x100 plain unstyled box -> default cursor, zero hover redraw
        b.create(
            7,
            TYPE_LAYOUT_COMPONENT,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(5)),
        );
        b.create(8, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(7)), None);
        b.set_unsigned(ObjectRef::Id(8), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(8), css_keys::WIDTH_KIND + 1, 100.0);
        b.set_unsigned(ObjectRef::Id(8), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(8), css_keys::HEIGHT_KIND + 1, 100.0);

        let file = EngineFile::new_empty(300.0, 100.0).expect("empty file");
        let mut player = file.instantiate(0).expect("open player");
        player
            .scene
            .apply_command_buffer(&b.finish())
            .expect("apply scene");
        player.set_layout_size(300.0, 100.0).expect("size");
        let _ = player.step(&EngineStepInput::default()).expect("prime");

        // Enter Child A (x=50, y=50): hover visual changes, cursor becomes Grab.
        let s1 = player
            .step(&EngineStepInput {
                pointer_events: vec![EnginePointerEvent::Move {
                    x: 50.0,
                    y: 50.0,
                    dt: 0.016,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("hover A");
        assert!(
            s1.hover_changed,
            "entering :hover styled box must mark hover_changed"
        );
        assert_eq!(s1.active_cursor, CursorStyle::Grab);

        // Moving inside Child A keeps Grab cursor and does not flip hover_changed again.
        let s2 = player
            .step(&EngineStepInput {
                pointer_events: vec![EnginePointerEvent::Move {
                    x: 60.0,
                    y: 55.0,
                    dt: 0.016,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("move inside A");
        assert!(
            !s2.hover_changed,
            "moving inside same hovered box must not re-dirty"
        );
        assert_eq!(s2.active_cursor, CursorStyle::Grab);

        // Drawing while hovering Child A submits a box draw (synthetic hover fill).
        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = player.draw(&mut renderer, &mut factory);
        assert!(
            draw.draw.boxes_drawn >= 1,
            "hovered box with :hover bg must draw"
        );

        // Move to Child B (x=150, y=50): leaves Child A (hover_changed == true), cursor -> Pointer.
        let s3 = player
            .step(&EngineStepInput {
                pointer_events: vec![EnginePointerEvent::Move {
                    x: 150.0,
                    y: 50.0,
                    dt: 0.016,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("hover B");
        assert!(
            s3.hover_changed,
            "leaving :hover styled box must mark hover_changed"
        );
        assert_eq!(s3.active_cursor, CursorStyle::Pointer);

        // Move to Child C (x=250, y=50): neither B nor C has :hover look -> zero redraw!
        let s4 = player
            .step(&EngineStepInput {
                pointer_events: vec![EnginePointerEvent::Move {
                    x: 250.0,
                    y: 50.0,
                    dt: 0.016,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("hover C");
        assert!(
            !s4.hover_changed,
            "moving between unstyled boxes must not mark hover_changed"
        );
        assert_eq!(s4.active_cursor, CursorStyle::Default);

        // Re-enter Child A, then emit PointerLeave -> clears hover and restores Default cursor.
        let _ = player
            .step(&EngineStepInput {
                pointer_events: vec![EnginePointerEvent::Move {
                    x: 40.0,
                    y: 40.0,
                    dt: 0.016,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("re-enter A");
        let s5 = player
            .step(&EngineStepInput {
                pointer_events: vec![EnginePointerEvent::Leave { pointer_id: 1 }],
                ..EngineStepInput::default()
            })
            .expect("leave");
        assert!(
            s5.hover_changed,
            "Leave from :hover styled box must mark hover_changed"
        );
        assert_eq!(s5.active_cursor, CursorStyle::Default);
    }

    #[test]
    #[allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
    fn page_player_text_reveal_syncs_late_default_font_before_step_or_draw() {
        use crate::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
        use crate::text::{
            PROP_TEXT_RUN_STYLE_ID, PROP_TEXT_RUN_TEXT, PROP_TEXT_STYLE_FONT_SIZE, TYPE_TEXT,
            TYPE_TEXT_RUN, TYPE_TEXT_STYLE,
        };

        // Round-4 Finding P2 #5: Registering a default font on `EngineFile` AFTER
        // `PagePlayer` instantiation must be synced by `text_reveal_displayed_len`
        // and `text_reveal_caret_bounds` even before any `step` or `draw`.
        let mut file = EngineFile::new_empty(200.0, 100.0).expect("empty file");
        let mut player = file.instantiate(0).expect("instantiate player");

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_TEXT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_TEXT_STYLE, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(2), PROP_TEXT_STYLE_FONT_SIZE, 20.0)
            .create(3, TYPE_FILL, Some(ObjectRef::Id(2)), None)
            .create(4, TYPE_SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), PROP_SOLID_COLOR_VALUE, 0xFF11_2233)
            .create(5, TYPE_TEXT_RUN, Some(ObjectRef::Id(1)), None)
            .set_id(ObjectRef::Id(5), PROP_TEXT_RUN_STYLE_ID, ObjectRef::Id(2))
            .set_text(ObjectRef::Id(5), PROP_TEXT_RUN_TEXT, "Hello");
        player
            .apply_command_buffer(&b.finish())
            .expect("apply text");
        // Also run a step BEFORE the font arrives so layout settles at 0x0 with no font.
        player
            .step(&EngineStepInput::default())
            .expect("pre-font step");

        // Now register the default font on `EngineFile` late — WITHOUT calling `step` or `draw`!
        let hb_font = nux_kernels::text::font_hb::HbFont::decode(include_bytes!(
            "../../../fixtures/fonts/roboto-input.ttf"
        ))
        .expect("decode roboto font");
        file.set_default_font(hb_font);

        let text_ref = ObjectRef::Id(1);
        assert_eq!(
            player.text_reveal_displayed_len(text_ref),
            Some(5),
            "late default font must sync on text_reveal_displayed_len"
        );
        let c0 = player
            .text_reveal_caret_bounds(text_ref, 0)
            .expect("caret at 0");
        let c5 = player
            .text_reveal_caret_bounds(text_ref, 5)
            .expect("caret at 5");
        assert!(
            c5.min_x > c0.min_x + 20.0,
            "late default font must sync & shape for text_reveal_caret_bounds before draw/step: c0={c0:?} c5={c5:?}"
        );
        assert!(
            (c5.min_y - c0.min_y).abs() < 0.5,
            "late font sync must re-solve layout so 'Hello' stays single-line: c0={c0:?} c5={c5:?}"
        );
    }

    #[test]
    #[allow(clippy::expect_used, clippy::unwrap_used)]
    fn haptic_driver_fault_does_not_commit_active_owners() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_KEYED_OBJECT_ID,
            PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_FRAME, PROP_KEYFRAME_HAPTIC_DURATION_MS,
            PROP_KEYFRAME_HAPTIC_INTENSITY, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_KEYFRAME_HAPTIC, TYPE_LINEAR_ANIMATION,
        };
        use crate::scene::TYPE_LAYOUT_COMPONENT;

        struct FaultDriver;
        impl EngineDriver for FaultDriver {
            fn drive(
                &mut self,
                _round: EngineDriverRound<'_>,
                _writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                Err("injected fault".to_owned())
            }
        }

        let file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        let mut player = file.instantiate(0).expect("instantiate");
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 1000)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 100)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 0)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(ObjectRef::Id(12), PROP_KEYED_PROPERTY_KEY, 0)
            .create(13, TYPE_KEYFRAME_HAPTIC, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_HAPTIC_DURATION_MS, 500)
            .set_number(ObjectRef::Id(13), PROP_KEYFRAME_HAPTIC_INTENSITY, 0.8)
            .play(100, ObjectRef::Id(10), &[Some(ObjectRef::Id(1))]);
        player.apply_command_buffer(&b.finish()).expect("apply");
        player.set_driver(Some(Box::new(FaultDriver)));

        let err = player.step(&EngineStepInput::default()).unwrap_err();
        assert!(matches!(err, PlayerError::DriverFault(_)));
        assert_eq!(
            player.scene.haptics.active_owner_count(),
            0,
            "driver fault must not publish or commit haptic active_owners"
        );
        assert!(
            player.scene.haptics.take_pending().is_empty(),
            "driver fault must discard pending haptic commands cleanly"
        );
    }

    #[test]
    #[allow(clippy::expect_used, clippy::unwrap_used)]
    fn register_model3d_baked_preserves_predecoded_textures_without_rebaking() {
        use crate::model3d::{
            DecodedTextureImage, PROP_MODEL3D_ASSET_ID, TYPE_MODEL3D, glb_bake_count,
            reset_glb_bake_count,
        };

        // Valid 1x1 straight-alpha RGBA PNG `[240, 120, 60, 128]`.
        const PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x01, 0x01, 0x05, 0x00, 0xfa, 0xff, 0x00, 0xf0, 0x78, 0x3c, 0x80, 0x06, 0x25, 0x02,
            0x25, 0x95, 0xd9, 0xf7, 0x15, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
            0x42, 0x60, 0x82,
        ];
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let img_offset = bin.len();
        bin.extend_from_slice(PNG_1X1);
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],"images":[{{"bufferView":1,"mimeType":"image/png"}}],"textures":[{{"source":0}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len(),
            PNG_1X1.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let extracted = nux_model3d::extract_encoded_images(&glb).expect("extract GLB images");
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].bytes, PNG_1X1);

        let predecoded = DecodedTextureImage {
            width: 1,
            height: 1,
            pixels: vec![240, 120, 60, 128],
        };
        reset_glb_bake_count();
        let baked = BakedModel3d::from_glb_with_images(&glb, vec![Some(predecoded.clone())])
            .expect("bake GLB with predecoded images");
        assert_eq!(glb_bake_count(), 1);
        assert_eq!(baked.baked.images, vec![Some(predecoded.clone())]);

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        let (id_by_name, is_new) = file.register_model3d_baked("hero.glb", Arc::clone(&baked));
        assert!(is_new);
        assert!(file.has_model3d("hero.glb"));
        assert_eq!(file.model3d("hero.glb"), None);

        // Registering invalid empty bytes via `register_model3d_validated` must not
        // falsely hit the pre-baked entry's cache (so it invokes `from_glb` and fails).
        assert!(file.register_model3d_validated("hero.glb", &[]).is_err());
        assert_eq!(glb_bake_count(), 2);

        let (id_explicit, is_new_explicit) =
            file.register_model3d_baked_with_id(77, "explicit.glb", Arc::clone(&baked));
        assert_eq!((id_explicit, is_new_explicit), (77, true));

        let bakes_before_sync = glb_bake_count();
        let mut player = file.instantiate(0).expect("instantiate");
        let mut b = NxcbBuilder::new();
        b.create(
            1,
            crate::scene::TYPE_LAYOUT_COMPONENT,
            Some(ObjectRef::Loaded(0)),
            None,
        )
        .create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None)
        .set_asset(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, "hero.glb");
        player.apply_command_buffer(&b.finish()).expect("apply");
        let _ = player.step(&EngineStepInput::default()).expect("step");

        // Syncing into Scene must reuse the pre-baked `Arc<BakedModel3d>` with zero re-bakes.
        assert_eq!(glb_bake_count(), bakes_before_sync);
        let registered = player
            .scene
            .models
            .registered_asset(id_by_name)
            .expect("registered hero.glb");
        assert!(Arc::ptr_eq(&registered.baked, &baked.baked));
        assert_eq!(registered.baked.images, vec![Some(predecoded.clone())]);
        let registered_explicit = player
            .scene
            .models
            .registered_asset(77)
            .expect("registered explicit.glb");
        assert!(Arc::ptr_eq(&registered_explicit.baked, &baked.baked));

        // Replacing an explicit baked asset updates cleanly without re-baking.
        let replacement = BakedModel3d::from_glb_with_images(&glb, vec![None])
            .expect("bake replacement with None texture");
        let (id_replaced, is_new_replaced) =
            file.register_model3d_baked_with_id(77, "explicit.glb", Arc::clone(&replacement));
        assert_eq!((id_replaced, is_new_replaced), (77, false));
        let _ = player.step(&EngineStepInput::default()).expect("step");
        let registered_after = player
            .scene
            .models
            .registered_asset(77)
            .expect("replaced explicit.glb");
        assert!(Arc::ptr_eq(&registered_after.baked, &replacement.baked));
        assert_eq!(registered_after.baked.images, vec![None]);
    }

    #[test]
    fn universal_overlay_inset_shadow_flex_wrap_and_overflow_axes_apply_cleanly() {
        use crate::layout::{
            PROP_APP_ALIGN_CONTENT, PROP_APP_BOX_SHADOW_INSET, PROP_APP_COMMAND_FOR,
            PROP_APP_COMMAND_NAME, PROP_APP_FLEX_WRAP, PROP_APP_HATCH_NAME, PROP_APP_POPOVER_MODE,
            PROP_APP_POPOVER_TARGET,
        };
        use nux_kernels::css_layout::keys as css_keys;

        let file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        let mut player = file.instantiate(0).expect("instantiate");

        let mut b = NxcbBuilder::new();
        // Root wrapping row (width 100) with 2 children of width 60 each -> child 2 must wrap to row 2.
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), css_keys::DISPLAY, 1) // flex
            .set_unsigned(ObjectRef::Id(2), css_keys::FLEX_DIRECTION, 0) // row
            .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_text(ObjectRef::Id(2), PROP_APP_FLEX_WRAP, "wrap")
            .set_text(ObjectRef::Id(2), PROP_APP_ALIGN_CONTENT, "flex-start")
            .set_text(ObjectRef::Id(2), PROP_APP_POPOVER_MODE, "auto")
            .set_text(ObjectRef::Id(2), PROP_APP_POPOVER_TARGET, "pop")
            .set_text(ObjectRef::Id(2), PROP_APP_COMMAND_FOR, "dlg")
            .set_text(ObjectRef::Id(2), PROP_APP_COMMAND_NAME, "show-modal")
            .set_text(ObjectRef::Id(2), PROP_APP_HATCH_NAME, "slot");

        // BoxShadow with inset flag on child 1 (width 60, height 30).
        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 60.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 30.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::OVERFLOW_X, 2) // hidden -> cross-axis computes to clipping
            .create(12, TYPE_FILL, Some(ObjectRef::Id(10)), None)
            .create(13, TYPE_SOLID_COLOR, Some(ObjectRef::Id(12)), None)
            .create(14, css_keys::BOX_SHADOW, Some(ObjectRef::Id(12)), None)
            .set_bool(ObjectRef::Id(14), PROP_APP_BOX_SHADOW_INSET, true);

        // Child 2 (width 60, height 30) with overflow-x=clip (independent of Y).
        b.create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(21, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 60.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 30.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::OVERFLOW_X, 1); // clip -> Y stays unclipped

        player
            .apply_command_buffer(&b.finish())
            .expect("command batch with universal overlay, inset shadow, and flex-wrap must validate and apply");
        let _ = player.step(&EngineStepInput::default()).expect("step");

        let r1 = player
            .scene
            .layout_rect(ObjectRef::Id(10))
            .expect("child 1 rect");
        let r2 = player
            .scene
            .layout_rect(ObjectRef::Id(20))
            .expect("child 2 rect");
        assert!(
            (r2.y - r1.y).abs() >= 29.0 && r1.x.abs() < 0.5 && r2.x.abs() < 0.5,
            "flex-wrap=\"wrap\" must wrap the two 60px children onto two stacked rows inside a 100px row: r1={r1:?}, r2={r2:?}"
        );

        let id10 = player.scene.resolve_ref(ObjectRef::Id(10)).expect("node 10");
        let id20 = player.scene.resolve_ref(ObjectRef::Id(20)).expect("node 20");
        let box10 = crate::id::BoxId(player.scene.tree.payload(id10));
        let box20 = crate::id::BoxId(player.scene.tree.payload(id20));
        assert_eq!(
            player.scene.layout.box_overflow_axes(box10),
            (true, true),
            "overflow-x=hidden must clip both axes per CSS Overflow 3"
        );
        assert_eq!(
            player.scene.layout.box_overflow_axes(box20),
            (true, false),
            "overflow-x=clip must keep Y axis unclipped"
        );
    }

    #[test]
    fn register_model3d_validated_loads_ext_texture_webp_glb_with_exact_rgba_pixels() {
        const VALID_2X1_WEBP: &[u8] = &[
            0x52, 0x49, 0x46, 0x46, 0x22, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
            0x38, 0x4c, 0x15, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x00, 0x00, 0x10, 0x0f, 0x70, 0x04,
            0xbc, 0x43, 0xc2, 0x9f, 0x67, 0xb8, 0x80, 0x31, 0xa2, 0x02, 0x11, 0xfd, 0x0f, 0x00,
        ];
        const EXPECTED_RGBA: [u8; 8] = [240, 120, 60, 128, 128, 128, 255, 0];

        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let img_offset = bin.len();
        bin.extend_from_slice(VALID_2X1_WEBP);
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"extensionsUsed":["EXT_texture_webp"],"extensionsRequired":["EXT_texture_webp"],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],"images":[{{"bufferView":1,"mimeType":"image/webp"}}],"textures":[{{"extensions":{{"EXT_texture_webp":{{"source":0}}}}}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len(),
            VALID_2X1_WEBP.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let extracted = nux_model3d::extract_encoded_images(&glb).expect("extract WebP images");
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].format, nux_model3d::ImageFormat::WebP);
        assert_eq!(extracted[0].format.mime_type(), "image/webp");

        let baked = BakedModel3d::from_glb(&glb).expect("bake EXT_texture_webp GLB");
        assert_eq!(baked.baked.images.len(), 1);
        if nux_model3d::bake::HAS_BUILT_IN_IMAGE_DECODER {
            let decoded = baked.baked.images[0]
                .as_ref()
                .expect("decoded straight-alpha WebP texture");
            assert_eq!((decoded.width, decoded.height), (2, 1));
            assert_eq!(decoded.pixels, EXPECTED_RGBA);
        } else {
            assert_eq!(baked.baked.images[0], None);
        }

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        let (id, is_new) = file
            .register_model3d_validated("trellis.glb", &glb)
            .expect("register EXT_texture_webp GLB");
        assert!(is_new);
        let (id_again, is_new_again) = file
            .register_model3d_validated("trellis.glb", &glb)
            .expect("re-register EXT_texture_webp GLB");
        assert_eq!(id_again, id);
        assert!(!is_new_again);
        assert!(file.has_model3d("trellis.glb"));
        assert_eq!(file.model3d("trellis.glb").as_deref(), Some(glb.as_slice()));
    }

    #[derive(Default)]
    struct MockCanvasState {
        input_stage: f64,
        derived_stage: f64,
        advance_dts: Vec<f32>,
        drawn_pairs: Vec<(f64, f64)>,
        keep_going: bool,
        emit_event_on_advance: Option<String>,
        emit_every_advance: bool,
        emitted_once: bool,
        has_advance_probes: usize,
        play_video_on_stage: Option<f64>,
        video_bridge: Option<std::rc::Rc<std::cell::RefCell<crate::video::ScriptVideoBridge>>>,
    }

    struct MockCanvasInstance {
        state: std::rc::Rc<std::cell::RefCell<MockCanvasState>>,
        pending_events: Vec<(String, crate::scene3d::ScriptEventPayload)>,
    }

    impl crate::script::ExternalScriptInstance for MockCanvasInstance {
        fn set_number(&mut self, name: &str, value: f64) {
            if name == "stage" {
                self.state.borrow_mut().input_stage = value;
            }
        }
        fn set_bool(&mut self, _name: &str, _value: bool) {}
        fn set_string(&mut self, _name: &str, _value: &str) {}
        fn set_color(&mut self, _name: &str, _value: nux_render_api::ColorInt) {}
        fn set_artboard(
            &mut self,
            _name: &str,
            _template: Option<crate::script::ScriptArtboardTemplate>,
        ) {
        }
        fn set_video(
            &mut self,
            _name: &str,
            video: Option<std::rc::Rc<std::cell::RefCell<crate::video::ScriptVideoBridge>>>,
        ) {
            self.state.borrow_mut().video_bridge = video;
        }
        fn init(&mut self) -> Result<bool, crate::script::ScriptError> {
            // Simulate a canvas whose derived geometry/layout starts unpopulated
            // after `init()` and is reconciled in `advance(self, dt)`.
            self.state.borrow_mut().derived_stage = -1.0;
            Ok(true)
        }
        fn advance(&mut self, dt: f32) -> Result<bool, crate::script::ScriptError> {
            let mut st = self.state.borrow_mut();
            st.advance_dts.push(dt);
            st.derived_stage = st.input_stage;
            if let Some(target_stage) = st.play_video_on_stage
                && (st.derived_stage - target_stage).abs() < 1e-6
                && let Some(bridge) = st.video_bridge.as_ref()
            {
                bridge
                    .borrow_mut()
                    .pending_commands
                    .push(crate::video::ScriptVideoCommand::Play);
            }
            if let Some(ev_name) = st.emit_event_on_advance.clone()
                && (st.emit_every_advance || !st.emitted_once)
            {
                st.emitted_once = true;
                self.pending_events.push((
                    ev_name,
                    crate::scene3d::ScriptEventPayload::Number(st.derived_stage),
                ));
            }
            Ok(st.keep_going)
        }
        fn has_advance_handler(&self) -> bool {
            self.state.borrow_mut().has_advance_probes += 1;
            true
        }
        fn drain_emitted_events(&mut self) -> Vec<(String, crate::scene3d::ScriptEventPayload)> {
            std::mem::take(&mut self.pending_events)
        }
        fn draw(&mut self, _renderer: &mut dyn Renderer, _factory: &mut dyn Factory) {
            let mut st = self.state.borrow_mut();
            let pair = (st.input_stage, st.derived_stage);
            st.drawn_pairs.push(pair);
        }
    }

    struct MockCanvasBackend {
        states: std::collections::HashMap<String, std::rc::Rc<std::cell::RefCell<MockCanvasState>>>,
    }

    impl crate::script::ExternalScriptBackend for MockCanvasBackend {
        fn instantiate(
            &mut self,
            _asset_id: u32,
            name: &str,
            _bytecode: &[u8],
            _protocol: crate::script::ScriptProtocol,
        ) -> Result<Box<dyn crate::script::ExternalScriptInstance>, crate::script::ScriptError>
        {
            let state = self
                .states
                .get(name)
                .cloned()
                .ok_or_else(|| crate::script::ScriptError::Runtime(format!("missing {name}")))?;
            Ok(Box::new(MockCanvasInstance {
                state,
                pending_events: Vec::new(),
            }))
        }
    }

    #[test]
    fn canvas_input_mutation_on_tap_settles_at_zero_dt_without_double_ticking_sibling() {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::rc::Rc;

        use nux_kernels::css_layout::keys as css_keys;
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            TYPE_SCRIPT_INPUT_NUMBER, TYPE_SCRIPTED_DRAWABLE,
        };

        let mutated_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: false,
            ..MockCanvasState::default()
        }));
        let sibling_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: true,
            ..MockCanvasState::default()
        }));
        let mut states = HashMap::new();
        states.insert("mutated.luau".to_owned(), Rc::clone(&mutated_state));
        states.insert("sibling.luau".to_owned(), Rc::clone(&sibling_state));

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        file.register_script("mutated.luau", vec![0]);
        file.register_script("sibling.luau", vec![0]);
        let mut player = file
            .instantiate_with_script_backend(0, Some(Box::new(MockCanvasBackend { states })))
            .expect("instantiate");

        // Build initial scene: pressable button (10) + mutated canvas box (19 -> 20, input 21) + sibling canvas box (29 -> 30).
        let mut init_b = NxcbBuilder::new();
        init_b
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::PRESSABLE, 1)
            .create(19, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(20, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(19)), None)
            .set_asset(
                ObjectRef::Id(20),
                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                "mutated.luau",
            )
            .create(21, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(20)), None)
            .set_text(ObjectRef::Id(21), PROP_COMPONENT_NAME, "stage")
            .set_number(ObjectRef::Id(21), PROP_CUSTOM_NUMBER_VALUE, 1.0)
            .create(29, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(30, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(29)), None)
            .set_asset(
                ObjectRef::Id(30),
                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                "sibling.luau",
            );
        let init_batch = init_b.finish();

        let mut mutate_b = NxcbBuilder::new();
        mutate_b.set_number(ObjectRef::Id(21), PROP_CUSTOM_NUMBER_VALUE, 2.0);
        let mutate_batch = mutate_b.finish();

        struct TapMutateDriver {
            init: Option<Vec<u8>>,
            mutate: Vec<u8>,
        }
        impl EngineDriver for TapMutateDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if let Some(raw) = self.init.take() {
                    writer
                        .apply_command_buffer(&raw)
                        .map_err(|e| format!("{e:?}"))?;
                    return Ok(());
                }
                if round.events.iter().any(|ev| {
                    matches!(
                        ev,
                        EnginePlayerEvent::Press(p) if p.object == Some(ObjectRef::Id(10))
                    )
                }) {
                    writer
                        .apply_command_buffer(&self.mutate)
                        .map_err(|e| format!("{e:?}"))?;
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(TapMutateDriver {
            init: Some(init_batch),
            mutate: mutate_batch,
        })));

        // Frame 0 mounts both canvases: both run initial settle advance(0.0).
        let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
        assert!(s0.settled);
        assert!(s0.owes_time, "animating sibling must keep owes_time true");
        assert_eq!(mutated_state.borrow().advance_dts, vec![0.0]);
        assert_eq!(sibling_state.borrow().advance_dts, vec![0.0]);

        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = player.draw(&mut renderer, &mut factory);
        assert_eq!(mutated_state.borrow().drawn_pairs, vec![(1.0, 1.0)]);

        // Frame N (dt = 1/60): tap button -> driver mutates `mutated.stage` 1.0 -> 2.0.
        let dt = 1.0 / 60.0;
        let s_tap = player
            .step(&EngineStepInput {
                dt,
                pointer_events: vec![
                    EnginePointerEvent::Down {
                        x: 50.0,
                        y: 50.0,
                        pointer_id: 1,
                    },
                    EnginePointerEvent::Up {
                        x: 50.0,
                        y: 50.0,
                        pointer_id: 1,
                    },
                ],
                ..EngineStepInput::default()
            })
            .expect("frame N tap");
        assert!(s_tap.settled);
        assert!(s_tap.driver_wrote);
        assert!(
            s_tap.owes_time,
            "untouched animating sibling must preserve owes_time across settle"
        );
        assert_eq!(
            s_tap.advance.script.scripts_advanced, 3,
            "expected 2 primary advances + 1 dirty settle advance"
        );
        assert!(s_tap.advance.script.owes_time);
        assert_eq!(
            mutated_state.borrow().advance_dts,
            vec![0.0, dt, 0.0],
            "mutated canvas must settle at dt=0.0 on the exact same Frame N"
        );
        assert_eq!(
            sibling_state.borrow().advance_dts,
            vec![0.0, dt],
            "untouched sibling must NOT double-tick during Frame N settle"
        );

        // Render Frame N BEFORE Frame N+1: draw() must see reconciled derived state (2.0), zero flash!
        let _ = player.draw(&mut renderer, &mut factory);
        assert_eq!(
            mutated_state.borrow().drawn_pairs,
            vec![(1.0, 1.0), (2.0, 2.0)],
            "Frame N draw must see post-settle derived state 2.0, never stale 1.0"
        );

        // Subsequent clean step_settle() must not replay advance() on either canvas while keeping owes_time.
        let s_clean = player.step_settle().expect("clean step_settle");
        assert!(s_clean.owes_time);
        assert_eq!(s_clean.advance.script.scripts_advanced, 0);
        assert_eq!(mutated_state.borrow().advance_dts, vec![0.0, dt, 0.0]);
        assert_eq!(sibling_state.borrow().advance_dts, vec![0.0, dt]);
    }

    #[test]
    fn canvas_freshly_mounted_on_tap_settles_at_zero_dt_before_first_draw() {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::rc::Rc;

        use nux_kernels::css_layout::keys as css_keys;
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            TYPE_SCRIPT_INPUT_NUMBER, TYPE_SCRIPTED_DRAWABLE,
        };

        let mounted_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: false,
            ..MockCanvasState::default()
        }));
        let mut states = HashMap::new();
        states.insert("mounted.luau".to_owned(), Rc::clone(&mounted_state));

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        file.register_script("mounted.luau", vec![0]);
        let mut player = file
            .instantiate_with_script_backend(0, Some(Box::new(MockCanvasBackend { states })))
            .expect("instantiate");

        let mut init_b = NxcbBuilder::new();
        init_b
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::PRESSABLE, 1);
        let init_batch = init_b.finish();

        let mut mount_b = NxcbBuilder::new();
        mount_b
            .create(19, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(20, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(19)), None)
            .set_asset(
                ObjectRef::Id(20),
                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                "mounted.luau",
            )
            .create(21, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(20)), None)
            .set_text(ObjectRef::Id(21), PROP_COMPONENT_NAME, "stage")
            .set_number(ObjectRef::Id(21), PROP_CUSTOM_NUMBER_VALUE, 42.0);
        let mount_batch = mount_b.finish();

        struct TapMountDriver {
            init: Option<Vec<u8>>,
            mount: Option<Vec<u8>>,
        }
        impl EngineDriver for TapMountDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if let Some(raw) = self.init.take() {
                    writer
                        .apply_command_buffer(&raw)
                        .map_err(|e| format!("{e:?}"))?;
                    return Ok(());
                }
                if round.events.iter().any(|ev| {
                    matches!(
                        ev,
                        EnginePlayerEvent::Press(p) if p.object == Some(ObjectRef::Id(10))
                    )
                }) && let Some(raw) = self.mount.take()
                {
                    writer
                        .apply_command_buffer(&raw)
                        .map_err(|e| format!("{e:?}"))?;
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(TapMountDriver {
            init: Some(init_batch),
            mount: Some(mount_batch),
        })));

        let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
        assert!(!s0.owes_time);
        assert!(mounted_state.borrow().advance_dts.is_empty());

        // Frame N: tap mounts the new canvas -> must settle at dt=0.0 BEFORE Frame N draws!
        let s_tap = player
            .step(&EngineStepInput {
                dt: 1.0 / 60.0,
                pointer_events: vec![
                    EnginePointerEvent::Down {
                        x: 50.0,
                        y: 50.0,
                        pointer_id: 1,
                    },
                    EnginePointerEvent::Up {
                        x: 50.0,
                        y: 50.0,
                        pointer_id: 1,
                    },
                ],
                ..EngineStepInput::default()
            })
            .expect("frame N mount tap");
        assert!(s_tap.settled);
        assert!(s_tap.driver_wrote);
        assert_eq!(s_tap.advance.script.scripts_advanced, 1);
        assert!(
            !s_tap.owes_time,
            "freshly mounted canvas returning false from settle advance(0.0) is already idle"
        );
        assert_eq!(mounted_state.borrow().advance_dts, vec![0.0]);

        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = player.draw(&mut renderer, &mut factory);
        assert_eq!(
            mounted_state.borrow().drawn_pairs,
            vec![(42.0, 42.0)],
            "Frame N draw of freshly mounted canvas must see populated geometry (42.0), never uninitialized (-1.0)"
        );
    }

    #[test]
    fn canvas_asleep_mutation_defers_until_wake_and_settles_on_wake_frame() {
        use std::cell::{Cell, RefCell};
        use std::collections::HashMap;
        use std::rc::Rc;

        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            TYPE_SCRIPT_INPUT_NUMBER, TYPE_SCRIPTED_DRAWABLE,
        };

        let canvas_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: false,
            ..MockCanvasState::default()
        }));
        let mut states = HashMap::new();
        states.insert("sleepy.luau".to_owned(), Rc::clone(&canvas_state));

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        file.register_script("sleepy.luau", vec![0]);
        let mut player = file
            .instantiate_with_script_backend(0, Some(Box::new(MockCanvasBackend { states })))
            .expect("instantiate");

        #[derive(Clone, Copy)]
        enum Phase {
            Init,
            SleepAndMutate,
            Wake,
            Idle,
        }
        let phase = Rc::new(Cell::new(Phase::Init));

        struct SleepWakeDriver {
            phase: Rc<Cell<Phase>>,
        }
        impl EngineDriver for SleepWakeDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 {
                    return Ok(());
                }
                match self.phase.replace(Phase::Idle) {
                    Phase::Init => {
                        let mut b = NxcbBuilder::new();
                        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                            .create(20, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(10)), None)
                            .set_asset(
                                ObjectRef::Id(20),
                                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                                "sleepy.luau",
                            )
                            .create(21, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(20)), None)
                            .set_text(ObjectRef::Id(21), PROP_COMPONENT_NAME, "stage")
                            .set_number(ObjectRef::Id(21), PROP_CUSTOM_NUMBER_VALUE, 1.0);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Phase::SleepAndMutate => {
                        let mut b = NxcbBuilder::new();
                        b.sleep(true, &[ObjectRef::Id(10)])
                            .set_number(ObjectRef::Id(21), PROP_CUSTOM_NUMBER_VALUE, 5.0);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Phase::Wake => {
                        let mut b = NxcbBuilder::new();
                        b.sleep(false, &[ObjectRef::Id(10)]);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Phase::Idle => {}
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(SleepWakeDriver {
            phase: Rc::clone(&phase),
        })));

        let s0 = player.step(&EngineStepInput::default()).expect("init");
        assert!(!s0.owes_time);
        assert_eq!(canvas_state.borrow().advance_dts, vec![0.0]);

        // Sleep + mutate: must NOT advance while asleep and must NOT force owes_time.
        phase.set(Phase::SleepAndMutate);
        let s1 = player.step_settle().expect("sleep and mutate");
        assert!(!s1.owes_time);
        assert_eq!(s1.advance.script.scripts_advanced, 0);
        assert_eq!(canvas_state.borrow().advance_dts, vec![0.0]);
        assert_eq!(canvas_state.borrow().derived_stage, 1.0);

        // Wake: deferred needs_advance settles immediately at dt=0.0 on the wake frame!
        phase.set(Phase::Wake);
        let s2 = player.step_settle().expect("wake");
        assert!(!s2.owes_time);
        assert_eq!(s2.advance.script.scripts_advanced, 1);
        assert_eq!(canvas_state.borrow().advance_dts, vec![0.0, 0.0]);
        assert_eq!(canvas_state.borrow().derived_stage, 5.0);

        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let _ = player.draw(&mut renderer, &mut factory);
        assert_eq!(canvas_state.borrow().drawn_pairs, vec![(5.0, 5.0)]);
    }

    #[test]
    fn canvas_settle_dirty_event_ping_pong_terminates_at_max_driver_rounds() {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::rc::Rc;

        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            TYPE_SCRIPT_INPUT_NUMBER, TYPE_SCRIPTED_DRAWABLE,
        };

        let ping_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: false,
            emit_event_on_advance: Some("ping".to_owned()),
            emit_every_advance: true,
            ..MockCanvasState::default()
        }));
        let mut states = HashMap::new();
        states.insert("ping.luau".to_owned(), Rc::clone(&ping_state));

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        file.register_script("ping.luau", vec![0]);
        let mut player = file
            .instantiate_with_script_backend(0, Some(Box::new(MockCanvasBackend { states })))
            .expect("instantiate");

        struct PingPongDriver {
            mounted: bool,
            next_val: f32,
        }
        impl EngineDriver for PingPongDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if !self.mounted {
                    self.mounted = true;
                    let mut b = NxcbBuilder::new();
                    b.create(19, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                        .create(20, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(19)), None)
                        .set_asset(
                            ObjectRef::Id(20),
                            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                            "ping.luau",
                        )
                        .create(21, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(20)), None)
                        .set_text(ObjectRef::Id(21), PROP_COMPONENT_NAME, "stage")
                        .set_number(ObjectRef::Id(21), PROP_CUSTOM_NUMBER_VALUE, 1.0);
                    writer
                        .apply_command_buffer(&b.finish())
                        .map_err(|e| format!("{e:?}"))?;
                    return Ok(());
                }
                if round.events.iter().any(|ev| {
                    matches!(ev, EnginePlayerEvent::ScriptEvent(se) if se.name == "ping")
                }) {
                    self.next_val += 1.0;
                    let mut b = NxcbBuilder::new();
                    b.set_number(ObjectRef::Id(21), PROP_CUSTOM_NUMBER_VALUE, self.next_val);
                    writer
                        .apply_command_buffer(&b.finish())
                        .map_err(|e| format!("{e:?}"))?;
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(PingPongDriver {
            mounted: false,
            next_val: 1.0,
        })));

        let out = player.step(&EngineStepInput::default()).expect("bounded step");
        assert!(!out.settled, "ping-pong must cut off at MAX_DRIVER_ROUNDS");
        assert_eq!(out.rounds_run, MAX_DRIVER_ROUNDS);
        assert!(
            out.owes_time && out.advance.owes_time,
            "deferred events at MAX_DRIVER_ROUNDS must keep owes_time true so the host schedules delivery"
        );
        assert_eq!(ping_state.borrow().advance_dts.len(), MAX_DRIVER_ROUNDS);
        assert!(
            ping_state.borrow().advance_dts.iter().all(|&dt| dt == 0.0),
            "all settle advances must run at dt=0.0"
        );

        // Stop emitting further pings and run the next step: the deferred final ping
        // must be delivered to the driver, update stage, settle at dt=0.0, and go idle.
        ping_state.borrow_mut().emit_every_advance = false;
        let next = player.step_settle().expect("deliver deferred ping");
        assert!(next.settled);
        assert!(next.driver_wrote);
        assert!(!next.owes_time);
        assert_eq!(
            ping_state.borrow().derived_stage,
            (MAX_DRIVER_ROUNDS + 1) as f64,
            "deferred ping from round MAX_DRIVER_ROUNDS must be delivered on next step"
        );
        assert_eq!(ping_state.borrow().advance_dts.len(), MAX_DRIVER_ROUNDS + 1);
    }

    #[test]
    fn canvas_settle_dirty_skips_clean_and_sleeping_advance_handler_probes() {
        use std::cell::{Cell, RefCell};
        use std::collections::HashMap;
        use std::rc::Rc;

        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            TYPE_SCRIPT_INPUT_NUMBER, TYPE_SCRIPTED_DRAWABLE,
        };

        let mutated_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: false,
            ..MockCanvasState::default()
        }));
        let clean_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: true,
            ..MockCanvasState::default()
        }));
        let sleeping_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: false,
            ..MockCanvasState::default()
        }));
        let mut states = HashMap::new();
        states.insert("mutated.luau".to_owned(), Rc::clone(&mutated_state));
        states.insert("clean.luau".to_owned(), Rc::clone(&clean_state));
        states.insert("sleeping.luau".to_owned(), Rc::clone(&sleeping_state));

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        file.register_script("mutated.luau", vec![0]);
        file.register_script("clean.luau", vec![0]);
        file.register_script("sleeping.luau", vec![0]);
        let mut player = file
            .instantiate_with_script_backend(0, Some(Box::new(MockCanvasBackend { states })))
            .expect("instantiate");

        #[derive(Clone, Copy)]
        enum StepMode {
            Init,
            MutateOnlyFirst,
            Idle,
        }
        let mode = Rc::new(Cell::new(StepMode::Init));

        struct ProbeDriver(Rc<Cell<StepMode>>);
        impl EngineDriver for ProbeDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 {
                    return Ok(());
                }
                match self.0.replace(StepMode::Idle) {
                    StepMode::Init => {
                        let mut b = NxcbBuilder::new();
                        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                            .create(11, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(10)), None)
                            .set_asset(
                                ObjectRef::Id(11),
                                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                                "mutated.luau",
                            )
                            .create(12, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(11)), None)
                            .set_text(ObjectRef::Id(12), PROP_COMPONENT_NAME, "stage")
                            .set_number(ObjectRef::Id(12), PROP_CUSTOM_NUMBER_VALUE, 1.0)
                            .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                            .create(21, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(20)), None)
                            .set_asset(
                                ObjectRef::Id(21),
                                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                                "clean.luau",
                            )
                            .create(30, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                            .create(31, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(30)), None)
                            .set_asset(
                                ObjectRef::Id(31),
                                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                                "sleeping.luau",
                            )
                            .create(32, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(31)), None)
                            .set_text(ObjectRef::Id(32), PROP_COMPONENT_NAME, "stage")
                            .set_number(ObjectRef::Id(32), PROP_CUSTOM_NUMBER_VALUE, 1.0)
                            .sleep(true, &[ObjectRef::Id(30)]);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    StepMode::MutateOnlyFirst => {
                        let mut b = NxcbBuilder::new();
                        b.set_number(ObjectRef::Id(12), PROP_CUSTOM_NUMBER_VALUE, 2.0);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    StepMode::Idle => {}
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(ProbeDriver(Rc::clone(&mode)))));
        let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
        assert!(s0.owes_time);
        assert_eq!(mutated_state.borrow().advance_dts, vec![0.0]);
        assert_eq!(clean_state.borrow().advance_dts, vec![0.0]);
        assert!(sleeping_state.borrow().advance_dts.is_empty());

        // Reset probe counters and settle ONLY `mutated` during a driver settle round:
        // clean and sleeping siblings must NOT have `has_advance_handler()` queried at all!
        clean_state.borrow_mut().has_advance_probes = 0;
        sleeping_state.borrow_mut().has_advance_probes = 0;
        mode.set(StepMode::MutateOnlyFirst);
        let s1 = player.step_settle().expect("settle dirty only");
        assert!(s1.owes_time, "clean animating sibling retains last_owes_time");
        assert_eq!(s1.advance.script.scripts_advanced, 1);
        assert_eq!(mutated_state.borrow().derived_stage, 2.0);
        assert_eq!(
            clean_state.borrow().has_advance_probes,
            0,
            "clean sibling must not have has_advance_handler() queried during settle_dirty"
        );
        assert_eq!(
            sleeping_state.borrow().has_advance_probes,
            0,
            "sleeping sibling must not have has_advance_handler() queried during settle_dirty"
        );
    }

    #[test]
    fn canvas_settle_dirty_video_play_refreshes_video_owes_time() {
        use std::cell::{Cell, RefCell};
        use std::collections::HashMap;
        use std::rc::Rc;

        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
            PROP_SCRIPTED_DRAWABLE_ASSET_ID, TYPE_SCRIPT_INPUT_NUMBER, TYPE_SCRIPT_INPUT_VIDEO,
            TYPE_SCRIPTED_DRAWABLE,
        };
        use crate::video::{VideoAssetEntry, VideoPlaybackState};

        let canvas_state = Rc::new(RefCell::new(MockCanvasState {
            keep_going: false,
            play_video_on_stage: Some(2.0),
            ..MockCanvasState::default()
        }));
        let mut states = HashMap::new();
        states.insert("vid_player.luau".to_owned(), Rc::clone(&canvas_state));

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        file.register_script("vid_player.luau", vec![0]);
        file.register_video(
            "clip.mp4",
            VideoAssetEntry {
                asset_id: u32::MAX,
                source_key: "clip.mp4".to_owned(),
                content_type: "video/mp4".to_owned(),
                duration: 5.0,
                width: 128.0,
                height: 72.0,
                encoded_bytes: Some(b"ftypmp42".to_vec()),
            },
        );
        let mut player = file
            .instantiate_with_script_backend(0, Some(Box::new(MockCanvasBackend { states })))
            .expect("instantiate");

        #[derive(Clone, Copy)]
        enum Mode {
            Init,
            TriggerPlay,
            Idle,
        }
        let mode = Rc::new(Cell::new(Mode::Init));

        struct VideoPlayDriver(Rc<Cell<Mode>>);
        impl EngineDriver for VideoPlayDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 {
                    return Ok(());
                }
                match self.0.replace(Mode::Idle) {
                    Mode::Init => {
                        let mut b = NxcbBuilder::new();
                        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                            .create(11, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(10)), None)
                            .set_asset(
                                ObjectRef::Id(11),
                                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                                "vid_player.luau",
                            )
                            .create(12, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(11)), None)
                            .set_text(ObjectRef::Id(12), PROP_COMPONENT_NAME, "stage")
                            .set_number(ObjectRef::Id(12), PROP_CUSTOM_NUMBER_VALUE, 1.0)
                            .create(13, TYPE_SCRIPT_INPUT_VIDEO, Some(ObjectRef::Id(11)), None)
                            .set_text(ObjectRef::Id(13), PROP_COMPONENT_NAME, "clip")
                            .set_asset(
                                ObjectRef::Id(13),
                                PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
                                "clip.mp4",
                            );
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Mode::TriggerPlay => {
                        let mut b = NxcbBuilder::new();
                        b.set_number(ObjectRef::Id(12), PROP_CUSTOM_NUMBER_VALUE, 2.0);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Mode::Idle => {}
                }
                Ok(())
            }
        }

        player.set_driver(Some(Box::new(VideoPlayDriver(Rc::clone(&mode)))));

        // Mount canvas + hidden video, then simulate host decoder reporting Ready (paused).
        let s0 = player.step(&EngineStepInput::default()).expect("init");
        assert!(!s0.owes_time);
        let vid = player
            .scene
            .videos
            .live_videos()
            .next()
            .expect("hidden video")
            .0;
        player
            .scene
            .videos
            .step_host_observation(vid, 1, 0, 5.0)
            .expect("host ready");
        assert_eq!(
            player.scene.videos.video(vid).expect("video").state,
            VideoPlaybackState::Ready
        );

        // Driver mutates stage -> 2.0; settle_dirty calls advance(0.0) which queues `video:play()`
        // and returns `false` (canvas itself is idle). Flushing script video commands must refresh
        // `video.owes_time` so the player schedules playback frames!
        mode.set(Mode::TriggerPlay);
        let s_play = player.step_settle().expect("trigger video play during settle");
        assert_eq!(s_play.advance.script.scripts_advanced, 1);
        assert!(!s_play.advance.script.owes_time);
        assert_eq!(s_play.advance.video.playing_videos, 1);
        assert!(
            s_play.advance.video.owes_time && s_play.owes_time,
            "video:play() issued during dirty canvas settle must refresh video.owes_time"
        );
        assert_eq!(
            player.scene.videos.video(vid).expect("video").state,
            VideoPlaybackState::Playing
        );
    }

    #[cfg(feature = "scripting-luau")]
    fn compile_scene3d_test_luau(source: &str) -> Vec<u8> {
        use nux_luau_ast::records::parse_options::ParseOptions;
        use nux_luau_bytecode::records::bytecode_encoder::BytecodeEncoder;
        use nux_luau_compiler::functions::compile::compile_bytes;
        use nux_luau_compiler::records::compile_options::CompileOptions;

        struct NoopEncoder;
        impl BytecodeEncoder for NoopEncoder {
            fn encode(&mut self, _data: &mut [u32]) {}
        }

        nux_luau_common::set_all_flags(true);
        let mut encoder = NoopEncoder;
        let bytes = compile_bytes(
            source.as_bytes(),
            &CompileOptions::default(),
            &ParseOptions::default(),
            &mut encoder as *mut dyn BytecodeEncoder,
        );
        assert!(
            bytes.first().copied().is_some_and(|version| version != 0),
            "Scene3D test Luau compilation failed: {}",
            String::from_utf8_lossy(bytes.get(1..).unwrap_or(&[]))
        );
        bytes
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_fresh_mount_reconciles_camera_and_entity_transforms_before_frame_0_draw() {
        use crate::id::Scene3dId;
        use crate::scene3d::{
            CameraProjection, PROP_SCENE3D_SCRIPT_ASSET_ID, ScriptEventPayload, TYPE_SCENE3D,
        };
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, TYPE_SCRIPT_INPUT_NUMBER,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // Script leaves camera at engine default (0, 1.5, 4.0) / FOV 40 and entity at origin
        // during factory, reconciling both ONLY inside `advance(self, dt)`.
        let luau = r#"
            return function(scene)
                local crate = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    stage = 0,
                    advance = function(self, dt)
                        scene.camera:setPosition(vector.create(0, 3.0, 9.0))
                        scene.camera:lookAt(vector.create(0, 0, 0))
                        scene.camera:perspective(58, 0.1, 100)
                        crate:setPosition(self.stage * 2.0, 1.25, -3.5)
                        scene:emit("settled", if dt == 0 and scene.dt == 0 then 1 else 0)
                        return false
                    end,
                }
            end
        "#;

        struct MountDriver {
            mounted: bool,
        }
        impl EngineDriver for MountDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 || self.mounted {
                    return Ok(());
                }
                self.mounted = true;
                let mut b = NxcbBuilder::new();
                b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                    .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
                    .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
                    .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 320.0)
                    .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
                    .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 320.0)
                    .create(12, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
                    .set_unsigned(ObjectRef::Id(12), PROP_SCENE3D_SCRIPT_ASSET_ID, 1)
                    .create(13, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(12)), None)
                    .set_text(ObjectRef::Id(13), PROP_COMPONENT_NAME, "stage")
                    .set_number(ObjectRef::Id(13), PROP_CUSTOM_NUMBER_VALUE, 3.0);
                writer
                    .apply_command_buffer(&b.finish())
                    .map_err(|e| format!("{e:?}"))?;
                Ok(())
            }
        }

        let mut file = EngineFile::new_empty(320.0, 320.0).expect("file");
        file.register_script_with_id(1, "frame0.luau", compile_scene3d_test_luau(luau));
        let mut player = file.instantiate(0).expect("player");
        player.set_driver(Some(Box::new(MountDriver { mounted: false })));

        // Frame 0: driver mounts <scene3d> -> settle round reconciles advance(0.0) BEFORE draw!
        let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
        assert!(s0.driver_wrote);
        assert!(s0.settled);
        assert!(
            !s0.owes_time,
            "advance(0.0) returning false must settle idle on Frame 0"
        );
        assert_eq!(s0.advance.scene3d.scenes_advanced, 1);
        assert!(
            s0.script_events
                .iter()
                .any(|e| e.name == "settled" && e.payload == ScriptEventPayload::Number(1.0)),
            "expected dt==0 && scene.dt==0 settle event on Frame 0: {:?}",
            s0.script_events
        );

        let s3_node = player
            .scene
            .resolve_ref(ObjectRef::Id(12))
            .expect("scene3d node");
        let s3_id = Scene3dId(player.scene.tree.payload(s3_node));
        {
            let entry = player.scene.scene3d.entry(s3_id).expect("entry");
            assert!(entry.last_error.is_none());
            let w = entry.world.borrow();
            assert_eq!(w.elapsed_time, 0.0, "settle advance must not increment elapsed_time");
            assert!(
                (w.camera.position[0] - 0.0).abs() < 1e-4
                    && (w.camera.position[1] - 3.0).abs() < 1e-4
                    && (w.camera.position[2] - 9.0).abs() < 1e-4,
                "Frame 0 camera must be reconciled (not default 0,1.5,4): {:?}",
                w.camera.position
            );
            match w.camera.projection {
                CameraProjection::Perspective { fov_deg, .. } => {
                    assert!(
                        (fov_deg - 58.0).abs() < 1e-4,
                        "Frame 0 camera FOV must be 58 (not default 40): {fov_deg}"
                    );
                }
                other => panic!("expected perspective camera, got {other:?}"),
            }
            assert!(
                (w.local_pos[0][0] - 6.0).abs() < 1e-4
                    && (w.local_pos[0][1] - 1.25).abs() < 1e-4
                    && (w.local_pos[0][2] - (-3.5)).abs() < 1e-4,
                "Frame 0 entity local_pos must be reconciled: {:?}",
                w.local_pos[0]
            );
            let wm = w.world_matrix[0];
            assert!(
                (wm[12] - 6.0).abs() < 1e-4
                    && (wm[13] - 1.25).abs() < 1e-4
                    && (wm[14] - (-3.5)).abs() < 1e-4,
                "Frame 0 entity world_matrix must be updated before draw: {:?}",
                [wm[12], wm[13], wm[14]]
            );
        }

        // Subsequent clean step_settle() must not replay advance().
        let s_clean = player.step_settle().expect("clean step_settle");
        assert!(!s_clean.owes_time);
        assert_eq!(s_clean.advance.scene3d.scenes_advanced, 0);
        assert!(s_clean.script_events.is_empty());
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_tap_input_mutation_and_layout_resize_settle_at_zero_dt_without_double_ticking_sibling()
    {
        use crate::id::Scene3dId;
        use crate::scene3d::{
            CameraProjection, PROP_SCENE3D_SCRIPT_ASSET_ID, ScriptEventPayload, TYPE_SCENE3D,
        };
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, TYPE_SCRIPT_INPUT_NUMBER,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // Target <scene3d> implements ONLY advance(self, dt) (no resize/update) and derives
        // FOV from `scene.height` and entity X from `self.stage`.
        let target_luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    stage = 1,
                    advance = function(self, dt)
                        local fov = 30 + scene.height * 0.1
                        scene.camera:perspective(fov, 0.1, 100)
                        e:setPosition(self.stage * 5.0, scene.dt, 0)
                        scene:emit("target_adv", if dt == 0 and scene.dt == 0 then 0 else 1)
                        return false
                    end,
                }
            end
        "#;

        // Untouched sibling <scene3d> ticks continuously and must NOT double-tick during settle.
        let sibling_luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                local ticks = 0
                return {
                    advance = function(self, dt)
                        ticks = ticks + 1
                        e:setPosition(ticks, 0, 0)
                        scene:emit("sibling_tick", ticks)
                        return true
                    end,
                }
            end
        "#;

        struct TapDriver {
            mounted: bool,
        }
        impl EngineDriver for TapDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if !self.mounted && round.index == 0 {
                    self.mounted = true;
                    let mut b = NxcbBuilder::new();
                    // Root column container (5) stacking button (10), target (20), sibling (30).
                    b.create(5, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                        .create(6, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(5)), None)
                        .set_unsigned(ObjectRef::Id(6), css_keys::WIDTH_KIND, 1)
                        .set_number(ObjectRef::Id(6), css_keys::WIDTH_KIND + 1, 320.0)
                        .set_unsigned(ObjectRef::Id(6), css_keys::HEIGHT_KIND, 1)
                        .set_number(ObjectRef::Id(6), css_keys::HEIGHT_KIND + 1, 520.0)
                        .set_unsigned(ObjectRef::Id(6), css_keys::FLEX_DIRECTION, 2)
                        // Pressable button (10)
                        .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(5)), None)
                        .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
                        .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
                        .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 100.0)
                        .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
                        .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 60.0)
                        .set_unsigned(ObjectRef::Id(11), css_keys::PRESSABLE, 1)
                        // Target <scene3d> box (20, css 21, scene3d 22, input 23)
                        .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(5)), None)
                        .create(21, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(20)), None)
                        .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
                        .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 320.0)
                        .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
                        .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 320.0)
                        .create(22, TYPE_SCENE3D, Some(ObjectRef::Id(20)), None)
                        .set_unsigned(ObjectRef::Id(22), PROP_SCENE3D_SCRIPT_ASSET_ID, 1)
                        .create(23, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(22)), None)
                        .set_text(ObjectRef::Id(23), PROP_COMPONENT_NAME, "stage")
                        .set_number(ObjectRef::Id(23), PROP_CUSTOM_NUMBER_VALUE, 1.0)
                        // Untouched animating sibling <scene3d> box (30, css 31, scene3d 32)
                        .create(30, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(5)), None)
                        .create(31, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(30)), None)
                        .set_unsigned(ObjectRef::Id(31), css_keys::WIDTH_KIND, 1)
                        .set_number(ObjectRef::Id(31), css_keys::WIDTH_KIND + 1, 120.0)
                        .set_unsigned(ObjectRef::Id(31), css_keys::HEIGHT_KIND, 1)
                        .set_number(ObjectRef::Id(31), css_keys::HEIGHT_KIND + 1, 120.0)
                        .create(32, TYPE_SCENE3D, Some(ObjectRef::Id(30)), None)
                        .set_unsigned(ObjectRef::Id(32), PROP_SCENE3D_SCRIPT_ASSET_ID, 2);
                    writer
                        .apply_command_buffer(&b.finish())
                        .map_err(|e| format!("{e:?}"))?;
                    return Ok(());
                }
                if round.events.iter().any(|ev| {
                    matches!(ev, EnginePlayerEvent::Press(p) if p.object == Some(ObjectRef::Id(10)))
                }) {
                    // Mutate target input AND resize target layout box height 320 -> 180.
                    let mut b = NxcbBuilder::new();
                    b.set_number(ObjectRef::Id(23), PROP_CUSTOM_NUMBER_VALUE, 4.0)
                        .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 180.0);
                    writer
                        .apply_command_buffer(&b.finish())
                        .map_err(|e| format!("{e:?}"))?;
                }
                Ok(())
            }
        }

        let mut file = EngineFile::new_empty(320.0, 520.0).expect("file");
        file.register_script_with_id(1, "target.luau", compile_scene3d_test_luau(target_luau));
        file.register_script_with_id(2, "sibling.luau", compile_scene3d_test_luau(sibling_luau));
        let mut player = file.instantiate(0).expect("player");
        player.set_driver(Some(Box::new(TapDriver { mounted: false })));

        // Frame 0: mount both scenes; both settle once at dt=0.0.
        let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
        assert!(s0.owes_time, "animating sibling keeps owes_time true");
        let target_id = Scene3dId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(22)).unwrap()),
        );
        let sibling_id = Scene3dId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(32)).unwrap()),
        );
        {
            let tw = player.scene.scene3d.entry(target_id).unwrap().world.borrow();
            assert!((tw.local_pos[0][0] - 5.0).abs() < 1e-4);
            assert!(matches!(
                tw.camera.projection,
                CameraProjection::Perspective { fov_deg, .. } if (fov_deg - 62.0).abs() < 1e-4
            ));
            let sw = player.scene.scene3d.entry(sibling_id).unwrap().world.borrow();
            assert!((sw.local_pos[0][0] - 1.0).abs() < 1e-4);
        }

        // Frame N (dt = 1/60): tap button (10) at its solved bounds center -> driver updates
        // target stage=4 + height=180.
        let btn_node = player.scene.resolve_ref(ObjectRef::Id(10)).unwrap();
        let btn_bounds = player
            .scene
            .node_world_bounds(btn_node.0)
            .expect("button bounds");
        let tap_x = (btn_bounds.min_x + btn_bounds.max_x) * 0.5;
        let tap_y = (btn_bounds.min_y + btn_bounds.max_y) * 0.5;
        let dt = 1.0 / 60.0;
        let s_tap = player
            .step(&EngineStepInput {
                dt,
                pointer_events: vec![
                    EnginePointerEvent::Down {
                        x: tap_x,
                        y: tap_y,
                        pointer_id: 1,
                    },
                    EnginePointerEvent::Up {
                        x: tap_x,
                        y: tap_y,
                        pointer_id: 1,
                    },
                ],
                ..EngineStepInput::default()
            })
            .expect("frame N tap");
        assert!(
            s_tap.driver_wrote,
            "expected driver write on tap at ({tap_x}, {tap_y}) bounds={btn_bounds:?} presses={:?}",
            s_tap.presses
        );
        assert!(s_tap.owes_time, "untouched animating sibling retains owes_time");
        assert!(
            s_tap
                .script_events
                .iter()
                .any(|e| e.name == "target_adv" && e.payload == ScriptEventPayload::Number(0.0)),
            "target must settle at dt=0 && scene.dt=0 on Frame N: {:?}",
            s_tap.script_events
        );
        let sibling_ticks: Vec<_> = s_tap
            .script_events
            .iter()
            .filter(|e| e.name == "sibling_tick")
            .map(|e| e.payload.clone())
            .collect();
        assert_eq!(
            sibling_ticks,
            vec![ScriptEventPayload::Number(2.0)],
            "untouched sibling must tick ONCE on Frame N (zero double-tick)"
        );
        {
            let tw = player.scene.scene3d.entry(target_id).unwrap().world.borrow();
            assert!(
                (tw.local_pos[0][0] - 20.0).abs() < 1e-4
                    && (tw.world_matrix[0][12] - 20.0).abs() < 1e-4,
                "target entity must reflect stage=4 immediately on Frame N: pos={:?} wm={:?}",
                tw.local_pos[0],
                tw.world_matrix[0][12]
            );
            assert!(
                (tw.local_pos[0][1] - 0.0).abs() < 1e-6,
                "scene.dt inside settle advance(0.0) must be 0.0, got {}",
                tw.local_pos[0][1]
            );
            assert!(
                (tw.last_dt - dt).abs() < 1e-5,
                "presentation frame last_dt must be preserved after intra-frame settle, got {}",
                tw.last_dt
            );
            assert!(
                matches!(
                    tw.camera.projection,
                    CameraProjection::Perspective { fov_deg, .. } if (fov_deg - 48.0).abs() < 1e-4
                ),
                "target camera FOV must settle to 48.0 (30 + 180*0.1) BEFORE draw, got {:?}",
                tw.camera.projection
            );
            let sw = player.scene.scene3d.entry(sibling_id).unwrap().world.borrow();
            assert!((sw.local_pos[0][0] - 2.0).abs() < 1e-4);
            assert!((sw.elapsed_time - dt).abs() < 1e-5);
        }

        // Clean step_settle() must NOT replay advance() on either <scene3d>, while keeping owes_time.
        let s_clean = player.step_settle().expect("clean step_settle");
        assert!(s_clean.owes_time);
        assert_eq!(s_clean.advance.scene3d.scenes_advanced, 0);
        assert!(s_clean.script_events.is_empty());
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_post_layout_motion_resize_on_normal_frame_settles_at_zero_dt_without_double_ticking_sibling()
    {
        use crate::id::Scene3dId;
        use crate::motion::{
            PROP_PROP_TRANSITION_DURATION, PROP_PROP_TRANSITION_KEY, TYPE_PROPERTY_TRANSITION,
        };
        use crate::scene3d::{CameraProjection, PROP_SCENE3D_SCRIPT_ASSET_ID, TYPE_SCENE3D};
        use nux_kernels::css_layout::keys as css_keys;

        // Target <scene3d> has NO resize handler; it computes camera FOV from `scene.height`
        // inside `advance(self, dt)` and records `(scene.height, scene.dt)` on entity pos.
        let target_luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    advance = function(self, dt)
                        scene.camera:perspective(20 + scene.height * 0.1, 0.1, 100)
                        e:setPosition(scene.height, scene.dt, 0)
                        return false
                    end,
                }
            end
        "#;

        let sibling_luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                local ticks = 0
                return {
                    advance = function(self, dt)
                        ticks = ticks + 1
                        e:setPosition(ticks, 0, 0)
                        return true
                    end,
                }
            end
        "#;

        let mut file = EngineFile::new_empty(320.0, 500.0).expect("file");
        file.register_script_with_id(1, "post_layout.luau", compile_scene3d_test_luau(target_luau));
        file.register_script_with_id(2, "sib.luau", compile_scene3d_test_luau(sibling_luau));
        let mut player = file.instantiate(0).expect("player");

        let mut b = NxcbBuilder::new();
        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 320.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 320.0)
            // PropertyTransition animates CSS height during `motions.advance(dt)` so layout
            // shrinks AFTER primary `scene3d.advance_inner(dt, Frame)` already ran!
            .create(12, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_PROP_TRANSITION_KEY,
                u32::from(css_keys::HEIGHT_KIND + 1),
            )
            .set_number(ObjectRef::Id(12), PROP_PROP_TRANSITION_DURATION, 0.1)
            .create(13, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_SCENE3D_SCRIPT_ASSET_ID, 1)
            .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(21, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(21), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), css_keys::HEIGHT_KIND + 1, 100.0)
            .create(22, TYPE_SCENE3D, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(22), PROP_SCENE3D_SCRIPT_ASSET_ID, 2);
        player
            .scene
            .apply_command_buffer(&b.finish())
            .expect("apply init");
        let _ = player.step(&EngineStepInput::default()).expect("frame 0");

        let target_id = Scene3dId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(13)).unwrap()),
        );
        let sibling_id = Scene3dId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(22)).unwrap()),
        );

        // Trigger the 0.1s CSS height transition via `set_driver_number`: 320.0 -> 160.0.
        assert!(
            player
                .scene
                .set_driver_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 160.0)
        );

        // Normal frame at dt = 0.05 (halfway through transition): motion writes interpolated
        // height -> post-layout Taffy solve resizes <scene3d> -> single Scene3D `advance(dt)`
        // pass reconciles camera FOV + entity pose on THIS SAME FRAME without double-ticking!
        let dt = 0.05;
        let out = player
            .step(&EngineStepInput {
                dt,
                ..EngineStepInput::default()
            })
            .expect("frame 1 normal step");
        assert!(out.owes_time);
        assert_eq!(
            out.advance.scene3d.scenes_advanced, 2,
            "target and sibling must each advance exactly once on the transition frame"
        );

        let tw = player.scene.scene3d.entry(target_id).unwrap().world.borrow();
        let solved_h = tw.height;
        assert!(
            solved_h < 300.0 && solved_h > 170.0,
            "expected mid-transition solved height between 170 and 300, got {solved_h}"
        );
        let expected_fov = 20.0 + solved_h * 0.1;
        assert!(
            matches!(
                tw.camera.projection,
                CameraProjection::Perspective { fov_deg, .. } if (fov_deg - expected_fov).abs() < 1e-3
            ),
            "post-layout resized <scene3d> must settle camera FOV to {expected_fov} BEFORE draw, got {:?}",
            tw.camera.projection
        );
        assert!(
            (tw.local_pos[0][0] - solved_h).abs() < 1e-3
                && (tw.world_matrix[0][12] - solved_h).abs() < 1e-3,
            "post-layout resize must update entity pos/world_matrix to {solved_h}: {:?}",
            tw.local_pos[0]
        );
        assert!(
            (tw.local_pos[0][1] - dt).abs() < 1e-5,
            "single normal-frame advance after final layout must see scene.dt == {dt}, got {}",
            tw.local_pos[0][1]
        );
        assert!(
            (tw.elapsed_time - dt).abs() < 1e-5,
            "single normal-frame advance must advance elapsed_time once: {}",
            tw.elapsed_time
        );
        assert!(
            (tw.last_dt - dt).abs() < 1e-5,
            "presentation frame last_dt must remain {dt}, got {}",
            tw.last_dt
        );

        let sw = player.scene.scene3d.entry(sibling_id).unwrap().world.borrow();
        assert!(
            (sw.local_pos[0][0] - 2.0).abs() < 1e-4,
            "untouched sibling must stay at ticks=2 (no post-layout double-tick), got {}",
            sw.local_pos[0][0]
        );
        assert!((sw.elapsed_time - dt).abs() < 1e-5);
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_sleeping_mutation_and_resize_defer_until_wake_and_settle_on_wake_frame() {
        use std::cell::Cell;
        use std::rc::Rc;

        use crate::id::Scene3dId;
        use crate::scene3d::{CameraProjection, PROP_SCENE3D_SCRIPT_ASSET_ID, TYPE_SCENE3D};
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, TYPE_SCRIPT_INPUT_NUMBER,
        };
        use nux_kernels::css_layout::keys as css_keys;

        let luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    stage = 1,
                    advance = function(self, dt)
                        scene.camera:perspective(25 + scene.height * 0.1, 0.1, 100)
                        e:setPosition(self.stage, scene.height, 0)
                        return false
                    end,
                }
            end
        "#;

        #[derive(Clone, Copy)]
        enum Phase {
            Init,
            SleepAndMutate,
            Wake,
            Idle,
        }
        let phase = Rc::new(Cell::new(Phase::Init));

        struct SleepWakeDriver(Rc<Cell<Phase>>);
        impl EngineDriver for SleepWakeDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 {
                    return Ok(());
                }
                match self.0.replace(Phase::Idle) {
                    Phase::Init => {
                        let mut b = NxcbBuilder::new();
                        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                            .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
                            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
                            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 300.0)
                            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
                            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 300.0)
                            .create(12, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
                            .set_unsigned(ObjectRef::Id(12), PROP_SCENE3D_SCRIPT_ASSET_ID, 1)
                            .create(13, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(12)), None)
                            .set_text(ObjectRef::Id(13), PROP_COMPONENT_NAME, "stage")
                            .set_number(ObjectRef::Id(13), PROP_CUSTOM_NUMBER_VALUE, 1.0);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Phase::SleepAndMutate => {
                        let mut b = NxcbBuilder::new();
                        b.sleep(true, &[ObjectRef::Id(10)])
                            .set_number(ObjectRef::Id(13), PROP_CUSTOM_NUMBER_VALUE, 7.0)
                            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 180.0);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Phase::Wake => {
                        let mut b = NxcbBuilder::new();
                        b.sleep(false, &[ObjectRef::Id(10)]);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Phase::Idle => {}
                }
                Ok(())
            }
        }

        let mut file = EngineFile::new_empty(300.0, 300.0).expect("file");
        file.register_script_with_id(1, "sleep_s3d.luau", compile_scene3d_test_luau(luau));
        let mut player = file.instantiate(0).expect("player");
        player.set_driver(Some(Box::new(SleepWakeDriver(Rc::clone(&phase)))));

        // Frame 0: settles stage=1, height=300.
        let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
        assert!(!s0.owes_time);
        let s3_id = Scene3dId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(12)).unwrap()),
        );
        {
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!((w.local_pos[0][0] - 1.0).abs() < 1e-4);
            assert!((w.local_pos[0][1] - 300.0).abs() < 1e-4);
        }

        // Sleep + mutate stage -> 7 and height -> 180: must defer while asleep!
        phase.set(Phase::SleepAndMutate);
        let s1 = player.step_settle().expect("sleep and mutate");
        assert!(!s1.owes_time);
        assert_eq!(s1.advance.scene3d.scenes_advanced, 0);
        {
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!(
                (w.local_pos[0][0] - 1.0).abs() < 1e-4 && (w.local_pos[0][1] - 300.0).abs() < 1e-4,
                "sleeping <scene3d> must defer advance(0.0) until wake: {:?}",
                w.local_pos[0]
            );
        }

        // Wake: deferred mutation and resize settle immediately on the wake frame!
        phase.set(Phase::Wake);
        let s2 = player.step_settle().expect("wake");
        assert!(!s2.owes_time);
        assert_eq!(s2.advance.scene3d.scenes_advanced, 1);
        {
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!(
                (w.local_pos[0][0] - 7.0).abs() < 1e-4
                    && (w.local_pos[0][1] - 180.0).abs() < 1e-4
                    && (w.world_matrix[0][12] - 7.0).abs() < 1e-4,
                "woken <scene3d> must settle stage=7, height=180 on wake frame: {:?}",
                w.local_pos[0]
            );
            assert!(
                matches!(
                    w.camera.projection,
                    CameraProjection::Perspective { fov_deg, .. } if (fov_deg - 43.0).abs() < 1e-4
                ),
                "woken <scene3d> camera FOV must settle to 43.0 (25 + 180*0.1): {:?}",
                w.camera.projection
            );
        }
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_settle_dirty_event_ping_pong_terminates_at_max_driver_rounds() {
        use crate::id::Scene3dId;
        use crate::scene3d::{PROP_SCENE3D_SCRIPT_ASSET_ID, TYPE_SCENE3D};
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, TYPE_SCRIPT_INPUT_NUMBER,
        };
        use nux_kernels::css_layout::keys as css_keys;

        let luau = format!(
            r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {{
                    stage = 0,
                    advance = function(self, dt)
                        e:setPosition(self.stage, dt, 0)
                        if self.stage <= {max_rounds} then
                            scene:emit("ping", self.stage)
                        end
                        return false
                    end,
                }}
            end
        "#,
            max_rounds = MAX_DRIVER_ROUNDS
        );

        struct PingPongDriver {
            mounted: bool,
            next_val: f32,
        }
        impl EngineDriver for PingPongDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if !self.mounted {
                    self.mounted = true;
                    let mut b = NxcbBuilder::new();
                    b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                        .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
                        .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
                        .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
                        .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
                        .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 200.0)
                        .create(12, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
                        .set_unsigned(ObjectRef::Id(12), PROP_SCENE3D_SCRIPT_ASSET_ID, 1)
                        .create(13, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(12)), None)
                        .set_text(ObjectRef::Id(13), PROP_COMPONENT_NAME, "stage")
                        .set_number(ObjectRef::Id(13), PROP_CUSTOM_NUMBER_VALUE, 1.0);
                    writer
                        .apply_command_buffer(&b.finish())
                        .map_err(|e| format!("{e:?}"))?;
                    return Ok(());
                }
                if round.events.iter().any(|ev| {
                    matches!(ev, EnginePlayerEvent::ScriptEvent(se) if se.name == "ping")
                }) {
                    self.next_val += 1.0;
                    let mut b = NxcbBuilder::new();
                    b.set_number(ObjectRef::Id(13), PROP_CUSTOM_NUMBER_VALUE, self.next_val);
                    writer
                        .apply_command_buffer(&b.finish())
                        .map_err(|e| format!("{e:?}"))?;
                }
                Ok(())
            }
        }

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("file");
        file.register_script_with_id(1, "ping3d.luau", compile_scene3d_test_luau(&luau));
        let mut player = file.instantiate(0).expect("player");
        player.set_driver(Some(Box::new(PingPongDriver {
            mounted: false,
            next_val: 1.0,
        })));

        let out = player.step(&EngineStepInput::default()).expect("bounded step");
        assert!(!out.settled, "ping-pong must cut off at MAX_DRIVER_ROUNDS");
        assert_eq!(out.rounds_run, MAX_DRIVER_ROUNDS);
        assert!(
            out.owes_time && out.advance.owes_time,
            "deferred events at MAX_DRIVER_ROUNDS must keep owes_time true"
        );
        assert_eq!(out.advance.scene3d.scenes_advanced, MAX_DRIVER_ROUNDS);

        let s3_id = Scene3dId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(12)).unwrap()),
        );
        {
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!((w.local_pos[0][0] - (MAX_DRIVER_ROUNDS as f32)).abs() < 1e-4);
            assert_eq!(w.local_pos[0][1], 0.0, "all settle advances must run at dt=0.0");
            assert_eq!(w.elapsed_time, 0.0);
        }

        // Next step delivers the deferred round-MAX_DRIVER_ROUNDS ping, advances stage to
        // MAX_DRIVER_ROUNDS + 1 (which stops emitting), settles at dt=0.0, and goes idle!
        let next = player.step_settle().expect("deliver deferred ping");
        assert!(next.settled);
        assert!(next.driver_wrote);
        assert!(!next.owes_time);
        assert_eq!(next.advance.scene3d.scenes_advanced, 1);
        {
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!(
                (w.local_pos[0][0] - ((MAX_DRIVER_ROUNDS + 1) as f32)).abs() < 1e-4,
                "deferred ping must update stage to {} on next step, got {}",
                MAX_DRIVER_ROUNDS + 1,
                w.local_pos[0][0]
            );
        }
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_same_batch_mount_and_height_animation_runs_single_settle_advance_at_final_layout() {
        use crate::id::Scene3dId;
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME, TYPE_KEYED_OBJECT,
            TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };
        use crate::scene3d::{PROP_SCENE3D_SCRIPT_ASSET_ID, ScriptEventPayload, TYPE_SCENE3D};
        use nux_kernels::css_layout::keys as css_keys;

        let luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    advance = function(self, dt)
                        e:setPosition(scene.height, dt, 0)
                        scene:emit("settled_h", scene.height)
                        return false
                    end,
                }
            end
        "#;

        let build_batch = || {
            let mut b = NxcbBuilder::new();
            b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
                .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 320.0)
                .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 320.0)
                .create(12, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
                .set_unsigned(ObjectRef::Id(12), PROP_SCENE3D_SCRIPT_ASSET_ID, 1)
                // LinearAnimation(20): frame 0 -> 160.0, frame 60 -> 160.0 on target 0 (CssStyle 11)
                .create(20, TYPE_LINEAR_ANIMATION, None, None)
                .set_unsigned(ObjectRef::Id(20), PROP_ANIM_FPS, 60)
                .set_unsigned(ObjectRef::Id(20), PROP_ANIM_DURATION, 60)
                .create(21, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(20)), None)
                .set_unsigned(ObjectRef::Id(21), PROP_KEYED_OBJECT_ID, 0)
                .create(22, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(21)), None)
                .set_unsigned(
                    ObjectRef::Id(22),
                    PROP_KEYED_PROPERTY_KEY,
                    u32::from(css_keys::HEIGHT_KIND + 1),
                )
                .create(23, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(22)), None)
                .set_unsigned(ObjectRef::Id(23), PROP_KEYFRAME_FRAME, 0)
                .set_number(ObjectRef::Id(23), PROP_KEYFRAME_DOUBLE_VALUE, 160.0)
                .create(24, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(22)), None)
                .set_unsigned(ObjectRef::Id(24), PROP_KEYFRAME_FRAME, 60)
                .set_number(ObjectRef::Id(24), PROP_KEYFRAME_DOUBLE_VALUE, 160.0)
                .play(30, ObjectRef::Id(20), &[Some(ObjectRef::Id(11))]);
            b.finish()
        };

        struct MountAndAnimateDriver {
            batch: Option<Vec<u8>>,
        }
        impl EngineDriver for MountAndAnimateDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 {
                    return Ok(());
                }
                if let Some(raw) = self.batch.take() {
                    writer
                        .apply_command_buffer(&raw)
                        .map_err(|e| format!("{e:?}"))?;
                }
                Ok(())
            }
        }

        // Case 1: driver-mounted batch settled via `step_settle_deferred_audio()`.
        {
            let mut file = EngineFile::new_empty(320.0, 400.0).expect("file");
            file.register_script_with_id(1, "anim_mount.luau", compile_scene3d_test_luau(luau));
            let mut player = file.instantiate(0).expect("player");
            player.set_driver(Some(Box::new(MountAndAnimateDriver {
                batch: Some(build_batch()),
            })));

            let out = player.step(&EngineStepInput::default()).expect("frame 0");
            assert!(out.driver_wrote);
            let settled_heights: Vec<_> = out
                .script_events
                .iter()
                .filter(|e| e.name == "settled_h")
                .map(|e| e.payload.clone())
                .collect();
            assert_eq!(
                settled_heights,
                vec![ScriptEventPayload::Number(160.0)],
                "driver settle advance(0.0) must run ONCE at final 160px layout (never 320 then 160)"
            );
            assert_eq!(
                out.advance.scene3d.scenes_advanced, 1,
                "single settlement must advance the controller exactly once"
            );
            let s3_id = Scene3dId(
                player
                    .scene
                    .tree
                    .payload(player.scene.resolve_ref(ObjectRef::Id(12)).unwrap()),
            );
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!((w.height - 160.0).abs() < 1e-3);
            assert!((w.local_pos[0][0] - 160.0).abs() < 1e-3);
        }

        // Case 2: direct `apply_command_buffer()` mount followed by zero-dt `step()` (`Frame` mode).
        {
            let mut file = EngineFile::new_empty(320.0, 400.0).expect("file");
            file.register_script_with_id(1, "anim_mount.luau", compile_scene3d_test_luau(luau));
            let mut player = file.instantiate(0).expect("player");
            player
                .apply_command_buffer(&build_batch())
                .expect("direct apply");

            let out = player.step(&EngineStepInput::default()).expect("frame 0");
            let settled_heights: Vec<_> = out
                .script_events
                .iter()
                .filter(|e| e.name == "settled_h")
                .map(|e| e.payload.clone())
                .collect();
            assert_eq!(
                settled_heights,
                vec![ScriptEventPayload::Number(160.0)],
                "direct-mount zero-dt step must run advance(0.0) ONCE at final 160px layout"
            );
            assert_eq!(
                out.advance.scene3d.scenes_advanced, 1,
                "direct-mount zero-dt step must advance the controller exactly once"
            );
            let s3_id = Scene3dId(
                player
                    .scene
                    .tree
                    .payload(player.scene.resolve_ref(ObjectRef::Id(12)).unwrap()),
            );
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!((w.height - 160.0).abs() < 1e-3);
            assert!((w.local_pos[0][0] - 160.0).abs() < 1e-3);
        }
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_advance_only_controller_reconciles_pixel_ratio_change_after_frame_0_settle() {
        use crate::id::Scene3dId;
        use crate::scene3d::{PROP_SCENE3D_SCRIPT_ASSET_ID, ScriptEventPayload, TYPE_SCENE3D};
        use nux_kernels::css_layout::keys as css_keys;

        // Advance-only controller (NO `resize` handler) returning false that reads `scene.pixelRatio`.
        let luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    advance = function(self, dt)
                        e:setPosition(scene.pixelRatio, dt, 0)
                        scene:emit("dpr", scene.pixelRatio)
                        return false
                    end,
                }
            end
        "#;

        struct MountDriver {
            mounted: bool,
        }
        impl EngineDriver for MountDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index > 0 || self.mounted {
                    return Ok(());
                }
                self.mounted = true;
                let mut b = NxcbBuilder::new();
                b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
                    .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
                    .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
                    .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 200.0)
                    .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
                    .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 200.0)
                    .create(12, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
                    .set_unsigned(ObjectRef::Id(12), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
                writer
                    .apply_command_buffer(&b.finish())
                    .map_err(|e| format!("{e:?}"))?;
                Ok(())
            }
        }

        let mut file = EngineFile::new_empty(200.0, 200.0).expect("file");
        file.register_script_with_id(1, "dpr_adv.luau", compile_scene3d_test_luau(luau));
        let mut player = file.instantiate(0).expect("player");
        player.set_driver(Some(Box::new(MountDriver { mounted: false })));

        // Frame 0 mounts at default pixelRatio = 1.0 and settles idle.
        let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
        assert!(!s0.owes_time);
        assert_eq!(s0.advance.scene3d.scenes_advanced, 1);
        assert!(
            s0.script_events
                .iter()
                .any(|e| e.name == "dpr" && e.payload == ScriptEventPayload::Number(1.0))
        );

        // Renderer supplies actual DPR = 2.0 during Frame 0 presentation.
        assert!(player.set_pixel_ratio(2.0));
        assert!(
            player.has_pending_pixel_ratio_resize(),
            "advance-only controller must queue pixel-ratio reconciliation"
        );

        // Next settle step reconciles at dt=0.0 with scene.pixelRatio == 2.0 and returns to idle.
        let s1 = player.step_settle().expect("dpr settle");
        assert!(!s1.owes_time);
        assert!(!player.has_pending_pixel_ratio_resize());
        assert_eq!(s1.advance.scene3d.scenes_advanced, 1);
        assert!(
            s1.script_events
                .iter()
                .any(|e| e.name == "dpr" && e.payload == ScriptEventPayload::Number(2.0)),
            "expected dpr=2.0 event on settle: {:?}",
            s1.script_events
        );
        let s3_id = Scene3dId(
            player
                .scene
                .tree
                .payload(player.scene.resolve_ref(ObjectRef::Id(12)).unwrap()),
        );
        {
            let w = player.scene.scene3d.entry(s3_id).unwrap().world.borrow();
            assert!((w.local_pos[0][0] - 2.0).abs() < 1e-4);
            assert_eq!(w.local_pos[0][1], 0.0);
        }

        // Subsequent clean step_settle must not replay advance.
        let s_clean = player.step_settle().expect("clean settle");
        assert!(!s_clean.owes_time);
        assert_eq!(s_clean.advance.scene3d.scenes_advanced, 0);
        assert!(s_clean.script_events.is_empty());

        // Subsequent DPR change (2.0 -> 3.0) followed by a normal frame reconciles once at dt.
        assert!(player.set_pixel_ratio(3.0));
        assert!(player.has_pending_pixel_ratio_resize());
        let s2 = player
            .step(&EngineStepInput {
                dt: 1.0 / 60.0,
                ..EngineStepInput::default()
            })
            .expect("normal step after dpr 3.0");
        assert!(!s2.owes_time);
        assert!(!player.has_pending_pixel_ratio_resize());
        assert_eq!(s2.advance.scene3d.scenes_advanced, 1);
        assert!(
            s2.script_events
                .iter()
                .any(|e| e.name == "dpr" && e.payload == ScriptEventPayload::Number(3.0))
        );
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn scene3d_post_motion_resize_observes_updated_time_scale_effective_dt() {
        use crate::motion::{
            PROP_PROP_TRANSITION_DURATION, PROP_PROP_TRANSITION_KEY, TYPE_PROPERTY_TRANSITION,
        };
        use crate::scene3d::{
            PROP_SCENE3D_SCRIPT_ASSET_ID, PROP_SCENE3D_TIME_SCALE, ScriptEventPayload, TYPE_SCENE3D,
        };
        use nux_kernels::css_layout::keys as css_keys;

        let luau = r#"
            return function(scene)
                return {
                    resize = function(self, w, h)
                        scene:emit("resize_dt", scene.dt)
                    end,
                    advance = function(self, dt)
                        scene:emit("advance_dt", dt)
                        return false
                    end,
                }
            end
        "#;

        let mut file = EngineFile::new_empty(320.0, 400.0).expect("file");
        file.register_script_with_id(1, "ts_resize.luau", compile_scene3d_test_luau(luau));
        let mut player = file.instantiate(0).expect("player");

        let mut b = NxcbBuilder::new();
        b.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(11, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), css_keys::WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::WIDTH_KIND + 1, 320.0)
            .set_unsigned(ObjectRef::Id(11), css_keys::HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 320.0)
            .create(12, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_PROP_TRANSITION_KEY,
                u32::from(css_keys::HEIGHT_KIND + 1),
            )
            .set_number(ObjectRef::Id(12), PROP_PROP_TRANSITION_DURATION, 0.1)
            .create(13, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_SCENE3D_SCRIPT_ASSET_ID, 1)
            .set_number(ObjectRef::Id(13), PROP_SCENE3D_TIME_SCALE, 1.0)
            .create(14, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(13)), None)
            .set_unsigned(
                ObjectRef::Id(14),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_SCENE3D_TIME_SCALE),
            )
            .set_number(ObjectRef::Id(14), PROP_PROP_TRANSITION_DURATION, 0.1);
        player
            .apply_command_buffer(&b.finish())
            .expect("apply init");
        let _ = player.step(&EngineStepInput::default()).expect("frame 0");

        // Animate both CSS height (320 -> 160) and Scene3D timeScale (1.0 -> 0.0) together.
        assert!(
            player
                .scene
                .set_driver_number(ObjectRef::Id(11), css_keys::HEIGHT_KIND + 1, 160.0)
        );
        assert!(
            player
                .scene
                .set_driver_number(ObjectRef::Id(13), PROP_SCENE3D_TIME_SCALE, 0.0)
        );

        let out = player
            .step(&EngineStepInput {
                dt: 0.05,
                ..EngineStepInput::default()
            })
            .expect("frame 1");
        let resize_dt = out
            .script_events
            .iter()
            .find_map(|e| match (&e.name[..], &e.payload) {
                ("resize_dt", ScriptEventPayload::Number(v)) => Some(*v),
                _ => None,
            })
            .expect("resize_dt event");
        let advance_dt = out
            .script_events
            .iter()
            .find_map(|e| match (&e.name[..], &e.payload) {
                ("advance_dt", ScriptEventPayload::Number(v)) => Some(*v),
                _ => None,
            })
            .expect("advance_dt event");
        assert!(
            (resize_dt - advance_dt).abs() < 1e-5,
            "post-motion resize must observe the same updated timeScale dt as advance: resize={resize_dt}, advance={advance_dt}"
        );
        assert!(
            resize_dt < 0.049,
            "expected post-motion scaled dt below unscaled 0.05, got {resize_dt}"
        );
    }
}
