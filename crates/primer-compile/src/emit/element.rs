//! What one element of a view becomes in the engine: its description.
//!
//! One function draws an element (`Emit::drawn_element`). It writes the
//! element's own records, everything but what the element holds, into a
//! [`Writing`], and closes it into a [`Description`] once they are whole:
//! its objects in tree order, each object's parent by its position among
//! them (none for the first, whose parent is the box or artboard that
//! holds the element), each object's constants, its bindings, and the
//! faces and pictures the file holds for it. The description is the whole
//! of what the element becomes: its layout styles, its flight key, and the
//! asset each text style and image names are in it too.
//!
//! The board writes it into its artboard ([`Placed`]): the records the
//! element draws where it is drawn (`Emit::written_element`), its layout styles
//! after the view, after the board's own boxes' (`Emit::board`), and each
//! asset's position once the file's assets are listed (`Emit::whole`).
//!
//! A value of a description is one the engine holds ([`Held`]): a number,
//! an unsigned number, a bool, a color, a text or bytes as a record holds
//! it, an object of the same element by its position, or an asset of the
//! file by its kind and the name its record carries ([`named`]).

use std::collections::{BTreeMap, BTreeSet};

use primer_plan::{ComponentId, ObjectId};
use primer_plan::property::{ValueKind};
use primer_plan::{SceneAsset};
use crate::emit::scene_addresses::{Target};
use crate::emit::animation_graph::{RuntimeObjectRecord, RuntimeProperty, RuntimePropertyValue as V};

use super::super::look::{self, Keys};
use super::{Records, put};
use crate::check::meter::Meter;
use crate::checked::{Canvas, FaceDecl, FaceFile, Picture, Scene3d, Video, VideoAsset, VideoPoster, VideoSource};

/// What a property the board writes later holds until it is written: an
/// object's local id or an asset's position not known yet.
pub(super) const PENDING: u32 = u32::MAX;

/// What one element of a view becomes in the engine, the whole of it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Description<'p> {
    /// Its objects in tree order, each before its children: its records as
    /// the element draws them, then a layout style for each of its boxes,
    /// in the order of the boxes. An object's position is its place here.
    pub(super) objects: Vec<Object>,
    /// The position of its first layout style: the objects before it are
    /// drawn where the element is, and its layout styles are written after
    /// the view, with every box's.
    pub(super) styles: usize,
    /// The face each of its text styles draws in, by the style's position,
    /// in the order written: the faces the file lists for it.
    pub(super) faces: Vec<(usize, &'p FaceDecl)>,
    /// The picture each of its images shows, by the image's position, in
    /// the order written.
    pub(super) pictures: Vec<(usize, &'p Picture)>,
    /// The video each of its videos plays, by the video's position, in the
    /// order written.
    pub(super) videos: Vec<(usize, &'p Video)>,
    /// The script and shaders each of its canvases uses, by the
    /// `ScriptedDrawable`'s position, in the order written.
    pub(super) canvases: Vec<(usize, &'p Canvas)>,
    /// The picture each of its canvas `Input<Image>` inputs binds, by the
    /// `ScriptInputImage`'s position, in the order written.
    pub(super) canvas_images: Vec<(usize, &'p Picture)>,
    /// The video each of its canvas `Input<Video>` inputs binds, by the
    /// `ScriptInputVideo`'s position, in the order written.
    pub(super) canvas_videos: Vec<(usize, &'p VideoAsset)>,
    /// The component each of its canvas `Input<Component>` inputs binds, by
    /// the `ScriptInputArtboard`'s position, in the order written.
    pub(super) canvas_components: Vec<(usize, ComponentId)>,
    /// Declarative `ShaderDrawable` nodes, by position and `.wgsl` path.
    pub(super) shaders: Vec<(usize, &'p str)>,
    /// Declarative `ShaderEffect` nodes, by position and `.wgsl` path.
    pub(super) shader_effects: Vec<(usize, &'p str)>,
    /// Declarative `ShaderPaint` nodes, by position and `.wgsl` path.
    pub(super) shader_paints: Vec<(usize, &'p str)>,
    /// `ShaderInputImage` nodes, by position and picture.
    pub(super) shader_images: Vec<(usize, &'p Picture)>,
    /// Additional picture assets referenced by reactive finite-domain
    /// `ShaderInputImage` texture bindings (registered in `scene.assets`).
    pub(super) shader_image_choices: Vec<&'p Picture>,
    /// `ShaderInputVideo` nodes, by position and video.
    pub(super) shader_videos: Vec<(usize, &'p VideoAsset)>,
    /// Additional video assets referenced by reactive finite-domain
    /// `ShaderInputVideo` texture bindings (registered in `scene.assets`).
    pub(super) shader_video_choices: Vec<&'p VideoAsset>,
    /// Native `Model3d` nodes, by position and `.glb` path.
    pub(super) models3d: Vec<(usize, &'p str)>,
    /// Native `Scene3d` nodes, by position and checked `Scene3d` data.
    pub(super) scenes3d: Vec<(usize, &'p Scene3d)>,
    /// `ScriptInputModel3d` nodes, by position and `.glb` path.
    pub(super) script_models3d: Vec<(usize, &'p str)>,
    /// `ScriptInputMaterial3d` nodes, by position and `.wgsl` path.
    pub(super) script_materials3d: Vec<(usize, &'p str)>,
    /// What the machine writes into its objects, in the order the board
    /// gives them addresses.
    pub(super) bindings: Vec<Binding<'p>>,
}

/// One object of an element.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Object {
    /// Its type, as the engine keys it.
    pub(super) type_key: u16,
    /// Its parent, by its position among the element's objects; none for
    /// the first, whose parent holds the element.
    pub(super) parent: Option<usize>,
    /// Each property it holds beside its parent, in the order its record
    /// holds them.
    pub(super) constants: Vec<Constant>,
}

/// A property of an object, and its value.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Constant {
    pub(super) key: u16,
    pub(super) value: Held,
}

/// A value an object holds.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Held {
    /// A value as a record holds it.
    Value(V),
    /// An object of the same element, by its position.
    Object(usize),
    /// An asset of the file.
    Asset(Asset),
}

/// An asset of the file, by its kind and the name its record carries: a
/// font's face or a picture. Two assets of one kind never share a name:
/// the phone's own faces are named as no font's file is (the checker
/// takes a font's file only by a path that ends in its suffix, `.ttf` or
/// `.otf`), and the file lists each font's file and each picture once, by
/// its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Asset {
    Font(String),
    Picture(String),
    Video(String),
    Script(String),
    Shader(String),
    Model3d(String),
    Audio(String),
    Component(ComponentId),
}

/// The asset `asset` of the file is, by the name its record carries
/// (`AssetBase`'s name): the phone's faces by their own names, any other
/// by its path in the folder.
pub(super) fn named(asset: &SceneAsset) -> Asset {
    match asset {
        SceneAsset::PlatformFont { italic } => Asset::Font(platform(*italic).to_owned()),
        SceneAsset::Font { path } => Asset::Font(path.clone()),
        SceneAsset::Picture { path, .. } => Asset::Picture(path.clone()),
        SceneAsset::Video { path, .. } => Asset::Video(path.clone()),
        SceneAsset::Script { path } => Asset::Script(path.clone()),
        SceneAsset::Shader { path } => Asset::Shader(path.clone()),
        SceneAsset::Model3d { path } => Asset::Model3d(path.clone()),
        SceneAsset::Audio { path } => Asset::Audio(path.clone()),
    }
}

/// The name of the phone's own face of a slant.
fn platform(italic: bool) -> &'static str {
    if italic { look::PLATFORM_ITALIC } else { look::PLATFORM_FONT }
}

/// The asset a text style drawing in `face` names: the face itself, or for
/// a face worked out as the view runs, the one no weight and no slant draw
/// in, until the machine writes its face. None when it may switch to no
/// such face.
fn starting(face: &FaceDecl) -> Option<Asset> {
    match face {
        FaceDecl::Platform { italic } => Some(Asset::Font(platform(*italic).to_owned())),
        FaceDecl::File(path) => Some(Asset::Font(path.clone())),
        FaceDecl::Running { files, .. } => {
            let at = primer_plan::property::look::nearest(files, primer_plan::property::words::NORMAL_WEIGHT, false)?;
            files.get(at).map(face_file)
        }
    }
}

/// The asset of a face a text may switch to.
fn face_file(file: &FaceFile) -> Asset {
    Asset::Font(file.path.clone().unwrap_or_else(|| platform(file.italic).to_owned()))
}

/// A binding of an element: what its targets are written from, and each
/// property of the element's objects it lands in.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Binding<'p> {
    pub(super) to: Bound<'p>,
    pub(super) targets: Vec<Aim>,
}

/// What a binding's targets are written from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Bound<'p> {
    /// A key of the element's own object.
    Key(&'p str),
    /// A key of a run of a paragraph, by the run's place in the view's
    /// order and its object.
    Run { place: usize, object: ObjectId, key: &'p str },
    /// The `color` the machine works out for an element in this view or
    /// inherited into the component from its use site: more targets of that
    /// binding's address.
    Color(super::look::ColorSource),
    /// The component's unconditional `1rem` text-size binding, which every
    /// text with no `font-size` targets.
    Size,
}

/// A property of an object of an element that a binding writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Aim {
    pub(super) position: usize,
    pub(super) property: u16,
    pub(super) kind: ValueKind,
}

impl Description<'_> {
    /// The position of the element's `LayoutCssStyleBase` child of its box
    /// (object 0), where use-site placement lands.
    pub(super) fn layout_position(&self, keys: &Keys, meter: &Meter) -> Option<u32> {
        let kind = keys.get("LayoutCssStyleBase");
        meter
            .each(&self.objects)
            .position(|object| object.parent == Some(0) && object.type_key == kind)
            .and_then(|at| u32::try_from(at).ok())
    }

    /// The position of the element's `SemanticDataBase` child of its box
    /// (object 0), where use-site screen-reader hiding lands.
    pub(super) fn semantic_position(&self, keys: &Keys, meter: &Meter) -> Option<u32> {
        let kind = keys.get("SemanticDataBase");
        meter
            .each(&self.objects)
            .position(|object| object.parent == Some(0) && object.type_key == kind)
            .and_then(|at| u32::try_from(at).ok())
    }

    /// The authored `SemanticDataBase::stateFlagsPropertyKey` constant on the
    /// element's object at `position`, or `0` when none is written.
    pub(super) fn semantic_state_flags(&self, position: u32, keys: &Keys, meter: &Meter) -> u32 {
        let Some(object) = usize::try_from(position).ok().and_then(|at| self.objects.get(at)) else {
            return 0;
        };
        let state_key = keys.get("SemanticDataBase::stateFlagsPropertyKey");
        meter
            .each(&object.constants)
            .find(|constant| constant.key == state_key)
            .and_then(|constant| match constant.value {
                Held::Value(V::Uint(flags)) => Some(flags),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// The object at `position` as the record the board writes: its parent
    /// first, `holder` for the first object, then each constant, an object
    /// it names by the local id `local` gives its position, and an asset by
    /// the position `asset` gives it among the file's. One not known yet
    /// is [`PENDING`] until the board writes it.
    pub(super) fn record(&self, position: usize, parent_key: u16, holder: u32, local: impl Fn(usize) -> Option<u32>, asset: impl Fn(&Asset) -> Option<u32>) -> Option<RuntimeObjectRecord> {
        let object = self.objects.get(position)?;
        let parent = match object.parent {
            Some(parent) => local(parent).unwrap_or(PENDING),
            None => holder,
        };
        let mut properties = Vec::new();
        properties.push(RuntimeProperty { key: parent_key, value: V::Uint(parent) });
        for constant in &object.constants { // unmetered: charged as each was written
            let value = match &constant.value {
                Held::Value(value) => value.clone(),
                Held::Object(at) => V::Uint(local(*at).unwrap_or(PENDING)),
                Held::Asset(named) => V::Uint(asset(named).unwrap_or(PENDING)),
            };
            properties.push(RuntimeProperty { key: constant.key, value });
        }
        Some(RuntimeObjectRecord { type_key: object.type_key, properties })
    }

    /// The layout style of its box at `at`, by its position.
    pub(super) fn style_of(&self, at: usize) -> Option<usize> {
        let styles = self.objects.get(self.styles..)?;
        styles.iter().position(|object| object.parent == Some(at)).map(|found| found.saturating_add(self.styles)) // unmetered: an element's few boxes
    }

    /// The value the object at `position` holds of `key`, as written: the
    /// last constant of `key` with a concrete value.
    pub(super) fn holds(&self, meter: &Meter, position: usize, key: u16) -> Option<&V> {
        let constants = &self.objects.get(position)?.constants;
        if constants.is_empty() {
            return None;
        }
        meter.charge(constants.len().saturating_add(1));
        constants.iter().rev().find(|one| one.key == key).and_then(|one| match &one.value { // unmetered: charged above
            Held::Value(value) => Some(value),
            _ => None,
        })
    }
}

/// An element's description as its artboard holds it: the local id of its
/// first record, the box or artboard that holds it, and the local id of
/// its first layout style once written ([`PENDING`] until then).
#[derive(Debug, Clone)]
pub(super) struct Placed<'p> {
    pub(super) base: u32,
    pub(super) holder: u32,
    pub(super) styles_at: u32,
    pub(super) description: Description<'p>,
}

impl<'p> Placed<'p> {
    /// The local id of its object at `position`: a record where it is
    /// drawn, or a layout style after the view.
    pub(super) fn local(&self, position: usize) -> u32 {
        let (from, at) = match position.checked_sub(self.description.styles) {
            Some(style) => (self.styles_at, style),
            None => (self.base, position),
        };
        u32::try_from(at).ok().and_then(|at| from.checked_add(at)).unwrap_or(PENDING)
    }

    /// The position of its object `local_id` among its objects drawn where
    /// it is, none for one outside them.
    pub(super) fn position(&self, local_id: u32) -> Option<usize> {
        let at = usize::try_from(local_id.checked_sub(self.base)?).ok()?;
        (at < self.description.styles).then_some(at)
    }

    /// Each of its bindings, each target by the local id of its record
    /// drawn where it is, and whether it is in that box's layout style,
    /// which the address table names once the style is written.
    pub(super) fn bindings(&self) -> Vec<(Bound<'p>, Vec<(Target, bool)>)> {
        let base = |at: usize| u32::try_from(at).ok().and_then(|at| self.base.checked_add(at)).unwrap_or(PENDING);
        let objects = &self.description.objects;
        let mut bindings = Vec::new();
        for binding in &self.description.bindings { // unmetered: charged as each was written
            let mut targets = Vec::new();
            for aim in &binding.targets { // unmetered: charged as each was written
                let (at, styled) = match objects.get(aim.position).and_then(|object| object.parent).filter(|_| aim.position >= self.description.styles) {
                    Some(held) => (held, true),
                    None => (aim.position, false),
                };
                targets.push((Target { local_id: base(at), property: aim.property, kind: aim.kind }, styled));
            }
            bindings.push((binding.to, targets));
        }
        bindings
    }

    /// Its object at `position` as the record the board writes, each
    /// object it names by its local id, and each asset by `asset`.
    pub(super) fn record(&self, position: usize, parent_key: u16, asset: impl Fn(&Asset) -> Option<u32>) -> Option<RuntimeObjectRecord> {
        let styles_written = self.styles_at != PENDING;
        let local = |at: usize| (at < self.description.styles || styles_written).then(|| self.local(at));
        self.description.record(position, parent_key, self.holder, local, asset)
    }
}

/// One element's records as they are written, before it is closed into
/// its [`Description`]: each record as the board will hold it, a record of
/// the element named by the local id it takes on the board.
pub(super) struct Writing<'p> {
    pub(super) meter: &'p Meter,
    /// The local id its first record takes.
    base: u32,
    records: Vec<RuntimeObjectRecord>,
    /// Each property whose value names a record of the element, by the
    /// record's position and the property's key.
    refers: BTreeSet<(usize, u16)>,
    /// Each of its boxes, by its local id, in the order written: each has a
    /// layout style.
    boxes: Vec<u32>,
    /// What each box's layout style holds beside its parent, by the box.
    styled: BTreeMap<u32, Vec<RuntimeProperty>>,
    /// Each text style, by its local id, and the face it draws in.
    faces: Vec<(u32, &'p FaceDecl)>,
    /// Each image, by its local id, and the picture it shows.
    pictures: Vec<(u32, &'p Picture)>,
    /// Each video, by its local id, and the video it plays.
    videos: Vec<(u32, &'p Video)>,
    /// Each `ScriptedDrawable`, by its local id, and the canvas it draws.
    canvases: Vec<(u32, &'p Canvas)>,
    /// Each `ScriptInputImage`, by its local id, and the picture it binds.
    canvas_images: Vec<(u32, &'p Picture)>,
    /// Each `ScriptInputVideo`, by its local id, and the video it binds.
    canvas_videos: Vec<(u32, &'p VideoAsset)>,
    /// Each `ScriptInputArtboard`, by its local id, and the component it binds.
    canvas_components: Vec<(u32, ComponentId)>,
    /// Each `ShaderDrawable`, by its local id, and its `.wgsl` path.
    shaders: Vec<(u32, &'p str)>,
    /// Each `ShaderEffect`, by its local id, and its `.wgsl` path.
    shader_effects: Vec<(u32, &'p str)>,
    /// Each `ShaderPaint`, by its local id, and its `.wgsl` path.
    shader_paints: Vec<(u32, &'p str)>,
    /// Each `ShaderInputImage`, by its local id, and the picture it binds.
    shader_images: Vec<(u32, &'p Picture)>,
    /// Pictures referenced by reactive finite-domain `ShaderInputImage` inputs.
    shader_image_choices: Vec<&'p Picture>,
    /// Each `ShaderInputVideo`, by its local id, and the video it binds.
    shader_videos: Vec<(u32, &'p VideoAsset)>,
    /// Videos referenced by reactive finite-domain `ShaderInputVideo` inputs.
    shader_video_choices: Vec<&'p VideoAsset>,
    /// Each `Model3d`, by its local id, and its `.glb` path.
    models3d: Vec<(u32, &'p str)>,
    /// Each `Scene3d`, by its local id, and its checked `Scene3d` data.
    scenes3d: Vec<(u32, &'p Scene3d)>,
    /// Each `ScriptInputModel3d`, by its local id, and its `.glb` path.
    script_models3d: Vec<(u32, &'p str)>,
    /// Each `ScriptInputMaterial3d`, by its local id, and its `.wgsl` path.
    script_materials3d: Vec<(u32, &'p str)>,
    /// The colors of the paints each `symbol` leaves to the current color,
    /// by their local ids, one `symbol`'s together ([`super::Drawn::paints`]).
    pub(super) paints: Vec<u32>,
    /// Its records and their properties, as charged.
    written: usize,
}

impl<'p> Writing<'p> {
    /// An element whose first record takes the local id `base`.
    pub(super) fn at(meter: &'p Meter, base: u32) -> Self {
        Writing {
            meter,
            base,
            records: Vec::new(),
            refers: BTreeSet::new(),
            boxes: Vec::new(),
            styled: BTreeMap::new(),
            faces: Vec::new(),
            pictures: Vec::new(),
            videos: Vec::new(),
            canvases: Vec::new(),
            canvas_images: Vec::new(),
            canvas_videos: Vec::new(),
            canvas_components: Vec::new(),
            shaders: Vec::new(),
            shader_effects: Vec::new(),
            shader_paints: Vec::new(),
            shader_images: Vec::new(),
            shader_image_choices: Vec::new(),
            shader_videos: Vec::new(),
            shader_video_choices: Vec::new(),
            models3d: Vec::new(),
            scenes3d: Vec::new(),
            script_models3d: Vec::new(),
            script_materials3d: Vec::new(),
            paints: Vec::new(),
            written: 0,
        }
    }

    /// The local id the next record takes.
    pub(super) fn next(&self) -> u32 {
        u32::try_from(self.records.len()).ok().and_then(|count| self.base.checked_add(count)).unwrap_or(u32::MAX)
    }

    /// Write a record of `type_key`; its local id.
    pub(super) fn push(&mut self, type_key: u16, properties: Vec<RuntimeProperty>) -> u32 {
        let units = properties.len().saturating_add(1);
        self.meter.charge(units);
        self.written = self.written.saturating_add(units);
        let id = self.next();
        self.records.push(RuntimeObjectRecord { type_key, properties });
        id
    }

    /// The position among the element's records of the record `local_id`.
    pub(super) fn position(&self, local_id: u32) -> Option<usize> {
        let at = usize::try_from(local_id.checked_sub(self.base)?).ok()?;
        (at < self.records.len()).then_some(at)
    }

    fn record_mut(&mut self, local_id: u32) -> Option<&mut RuntimeObjectRecord> {
        let at = self.position(local_id)?;
        self.records.get_mut(at)
    }

    /// That `key` of the record `local_id` names a record of the element by
    /// its local id.
    pub(super) fn refers(&mut self, local_id: u32, key: u16) {
        if let Some(at) = self.position(local_id) {
            self.refers.insert((at, key));
        }
    }

    /// That the record `local_id` is a box, which has a layout style.
    pub(super) fn boxed(&mut self, local_id: u32) {
        self.boxes.push(local_id);
    }

    /// That the text style `style` draws in `face`.
    pub(super) fn drew_face(&mut self, style: u32, face: &'p FaceDecl) {
        self.faces.push((style, face));
    }

    /// That the image `image` shows `picture`.
    pub(super) fn drew_picture(&mut self, image: u32, picture: &'p Picture) {
        self.pictures.push((image, picture));
    }

    /// That the video `video_node` plays `video`.
    pub(super) fn drew_video(&mut self, video_node: u32, video: &'p Video) {
        self.videos.push((video_node, video));
    }

    /// That the `ScriptedDrawable` `drawable` runs `canvas`.
    pub(super) fn drew_canvas(&mut self, drawable: u32, canvas: &'p Canvas) {
        self.canvases.push((drawable, canvas));
    }

    /// That the `ScriptInputImage` `input` binds `picture`.
    pub(super) fn drew_canvas_image(&mut self, input: u32, picture: &'p Picture) {
        self.canvas_images.push((input, picture));
    }

    /// That the `ScriptInputVideo` `input` binds `video`.
    pub(super) fn drew_canvas_video(&mut self, input: u32, video: &'p VideoAsset) {
        self.canvas_videos.push((input, video));
    }

    /// That the `ScriptInputArtboard` `input` binds `component`.
    pub(super) fn drew_canvas_component(&mut self, input: u32, component: ComponentId) {
        self.canvas_components.push((input, component));
    }

    pub(super) fn drew_shader(&mut self, drawable: u32, path: &'p str) {
        self.shaders.push((drawable, path));
    }

    pub(super) fn drew_shader_effect(&mut self, node: u32, path: &'p str) {
        self.shader_effects.push((node, path));
    }

    pub(super) fn drew_shader_paint(&mut self, node: u32, path: &'p str) {
        self.shader_paints.push((node, path));
    }

    pub(super) fn drew_shader_image(&mut self, input: u32, picture: &'p Picture) {
        self.shader_images.push((input, picture));
    }

    pub(super) fn drew_shader_image_choice(&mut self, picture: &'p Picture) {
        self.shader_image_choices.push(picture);
    }

    pub(super) fn drew_shader_video(&mut self, input: u32, video: &'p VideoAsset) {
        self.shader_videos.push((input, video));
    }

    pub(super) fn drew_shader_video_choice(&mut self, video: &'p VideoAsset) {
        self.shader_video_choices.push(video);
    }

    pub(super) fn drew_model3d(&mut self, drawable: u32, path: &'p str) {
        self.models3d.push((drawable, path));
    }

    pub(super) fn drew_scene3d(&mut self, drawable: u32, scene3d: &'p Scene3d) {
        self.scenes3d.push((drawable, scene3d));
    }

    pub(super) fn drew_script_model3d(&mut self, input: u32, path: &'p str) {
        self.script_models3d.push((input, path));
    }

    pub(super) fn drew_script_material3d(&mut self, input: u32, path: &'p str) {
        self.script_materials3d.push((input, path));
    }

    /// The element whole: its description, and its records and their
    /// properties as charged. `flight` is its layout record and its flight
    /// key, when it flies; `bindings` each of its bindings, each target by
    /// its local id and whether it is in its box's layout style. A record
    /// that names one outside the element, as no element's records do, is
    /// the compiler's fault, given as what it names.
    pub(super) fn close(mut self, keys: &Keys, flight: Option<(u32, u32)>, bindings: Vec<(Bound<'p>, Vec<(Target, bool)>)>) -> Result<(Description<'p>, usize), &'static str> {
        let parent_key = keys.get("ComponentBase::parentIdPropertyKey");
        let count = self.records.len();
        let mut objects = Vec::new();
        for (at, record) in self.meter.each(self.records.iter().enumerate()) {
            let (first, rest) = match record.properties.split_first() {
                Some((first, rest)) if first.key == parent_key => (first, rest),
                _ => return Err("a record of an element with no parent"),
            };
            // The first record's parent holds the element; every other's
            // is one of its records.
            let parent = match (at, &first.value) {
                (0, _) => None,
                (_, V::Uint(parent)) => Some(self.position(*parent).ok_or("a record of an element under a record outside it")?),
                _ => return Err("a record of an element under no record"),
            };
            let mut constants = Vec::new();
            for one in rest { // unmetered: charged as each was written
                let value = match (&one.value, self.refers.contains(&(at, one.key))) {
                    (V::Uint(named), true) => Held::Object(self.position(*named).ok_or("a record of an element naming a record outside it")?),
                    (value, _) => Held::Value(value.clone()),
                };
                constants.push(Constant { key: one.key, value });
            }
            objects.push(Object { type_key: record.type_key, parent, constants });
        }
        let mut written = self.written;
        // A property written once the record is whole, charged as the board
        // charges one written into a record it holds.
        let mut later = |objects: &mut Vec<Object>, at: usize, key: u16, value: Held| {
            self.meter.charge(1);
            written = written.saturating_add(1);
            if let Some(object) = objects.get_mut(at) {
                object.constants.push(Constant { key, value });
            }
        };
        // The phone's upright face is named in its style as the style is
        // written ([`Emit::paint`]); every other face, each picture, the
        // flight key and each box's layout style once the record is whole,
        // as the file has always held them.
        let font_key = keys.get("TextStyleBase::fontAssetIdPropertyKey");
        let mut faces = Vec::new();
        for (style, face) in self.meter.each(&self.faces) {
            let at = self.position(*style).ok_or("a text style outside its element")?;
            faces.push((at, *face));
            let Some(asset) = starting(face) else { continue };
            let named = objects.get_mut(at).and_then(|object| object.constants.iter_mut().find(|one| one.key == font_key)); // unmetered: a style's few properties
            match named {
                Some(named) => named.value = Held::Asset(asset),
                None => later(&mut objects, at, font_key, Held::Asset(asset)),
            }
        }
        let image_key = keys.get("ImageBase::assetIdPropertyKey");
        let mut pictures = Vec::new();
        for (image, picture) in self.meter.each(&self.pictures) {
            let at = self.position(*image).ok_or("an image outside its element")?;
            pictures.push((at, *picture));
            later(&mut objects, at, image_key, Held::Asset(Asset::Picture(picture.path.clone())));
        }
        let poster_key = keys.get("VideoBase::posterAssetIdPropertyKey");
        let mut videos = Vec::new();
        for (node, video) in self.meter.each(&self.videos) {
            let at = self.position(*node).ok_or("a video outside its element")?;
            videos.push((at, *video));
            if let VideoSource::One(asset) = &video.source {
                later(&mut objects, at, image_key, Held::Asset(Asset::Video(asset.path.clone())));
            }
            if let Some(VideoPoster::One(poster)) = &video.poster {
                later(&mut objects, at, poster_key, Held::Asset(Asset::Picture(poster.path.clone())));
            }
        }
        let script_key = keys.get("ScriptedDrawableBase::scriptAssetIdPropertyKey");
        let mut canvases = Vec::new();
        for (node, canvas) in self.meter.each(&self.canvases) {
            let at = self.position(*node).ok_or("a canvas outside its element")?;
            canvases.push((at, *canvas));
            later(&mut objects, at, script_key, Held::Asset(Asset::Script(canvas.script.clone())));
        }
        let canvas_image_key = keys.get("ScriptInputImageBase::assetIdPropertyKey");
        let mut canvas_images = Vec::new();
        for (node, picture) in self.meter.each(&self.canvas_images) {
            let at = self.position(*node).ok_or("a canvas image input outside its element")?;
            canvas_images.push((at, *picture));
            later(&mut objects, at, canvas_image_key, Held::Asset(Asset::Picture(picture.path.clone())));
        }
        let canvas_video_key = keys.get("ScriptInputVideoBase::assetIdPropertyKey");
        let mut canvas_videos = Vec::new();
        for (node, video) in self.meter.each(&self.canvas_videos) {
            let at = self.position(*node).ok_or("a canvas video input outside its element")?;
            canvas_videos.push((at, *video));
            later(&mut objects, at, canvas_video_key, Held::Asset(Asset::Video(video.path.clone())));
        }
        let canvas_artboard_key = keys.get("ScriptInputArtboardBase::artboardIdPropertyKey");
        let mut canvas_components = Vec::new();
        for (node, component) in self.meter.each(&self.canvas_components) {
            let at = self.position(*node).ok_or("a canvas component input outside its element")?;
            canvas_components.push((at, *component));
            later(&mut objects, at, canvas_artboard_key, Held::Asset(Asset::Component(*component)));
        }
        let shader_drawable_key = keys.get("ShaderDrawableBase::shaderAssetIdPropertyKey");
        let mut shaders = Vec::new();
        for (node, path) in self.meter.each(&self.shaders) {
            let at = self.position(*node).ok_or("a shader drawable outside its element")?;
            shaders.push((at, *path));
            later(&mut objects, at, shader_drawable_key, Held::Asset(Asset::Shader((*path).to_owned())));
        }
        let shader_effect_key = keys.get("ShaderEffectBase::shaderAssetIdPropertyKey");
        let mut shader_effects = Vec::new();
        for (node, path) in self.meter.each(&self.shader_effects) {
            let at = self.position(*node).ok_or("a shader effect outside its element")?;
            shader_effects.push((at, *path));
            later(&mut objects, at, shader_effect_key, Held::Asset(Asset::Shader((*path).to_owned())));
        }
        let shader_paint_key = keys.get("ShaderPaintBase::shaderAssetIdPropertyKey");
        let mut shader_paints = Vec::new();
        for (node, path) in self.meter.each(&self.shader_paints) {
            let at = self.position(*node).ok_or("a shader paint outside its element")?;
            shader_paints.push((at, *path));
            later(&mut objects, at, shader_paint_key, Held::Asset(Asset::Shader((*path).to_owned())));
        }
        let shader_image_key = keys.get("ShaderInputImageBase::assetIdPropertyKey");
        let mut shader_images = Vec::new();
        for (node, picture) in self.meter.each(&self.shader_images) {
            let at = self.position(*node).ok_or("a shader image input outside its element")?;
            shader_images.push((at, *picture));
            later(&mut objects, at, shader_image_key, Held::Asset(Asset::Picture(picture.path.clone())));
        }
        let shader_video_key = keys.get("ShaderInputVideoBase::assetIdPropertyKey");
        let mut shader_videos = Vec::new();
        for (node, video) in self.meter.each(&self.shader_videos) {
            let at = self.position(*node).ok_or("a shader video input outside its element")?;
            shader_videos.push((at, *video));
            later(&mut objects, at, shader_video_key, Held::Asset(Asset::Video(video.path.clone())));
        }
        let model3d_asset_key = keys.get("Model3dBase::modelAssetIdPropertyKey");
        let mut models3d = Vec::new();
        for (node, path) in self.meter.each(&self.models3d) {
            let at = self.position(*node).ok_or("a model3d drawable outside its element")?;
            models3d.push((at, *path));
            later(&mut objects, at, model3d_asset_key, Held::Asset(Asset::Model3d((*path).to_owned())));
        }
        let scene3d_script_key = keys.get("Scene3dBase::scriptAssetIdPropertyKey");
        let mut scenes3d = Vec::new();
        for (node, scene3d) in self.meter.each(&self.scenes3d) {
            let at = self.position(*node).ok_or("a scene3d drawable outside its element")?;
            scenes3d.push((at, *scene3d));
            later(&mut objects, at, scene3d_script_key, Held::Asset(Asset::Script(scene3d.script.clone())));
        }
        let script_model3d_key = keys.get("ScriptInputModel3dBase::assetIdPropertyKey");
        let mut script_models3d = Vec::new();
        for (node, path) in self.meter.each(&self.script_models3d) {
            let at = self.position(*node).ok_or("a scene3d model input outside its element")?;
            script_models3d.push((at, *path));
            later(&mut objects, at, script_model3d_key, Held::Asset(Asset::Model3d((*path).to_owned())));
        }
        let script_material3d_key = keys.get("ScriptInputMaterial3dBase::assetIdPropertyKey");
        let mut script_materials3d = Vec::new();
        for (node, path) in self.meter.each(&self.script_materials3d) {
            let at = self.position(*node).ok_or("a scene3d material input outside its element")?;
            script_materials3d.push((at, *path));
            later(&mut objects, at, script_material3d_key, Held::Asset(Asset::Shader((*path).to_owned())));
        }
        if let Some((layout, key)) = flight {
            let at = self.position(layout).ok_or("a flight key outside its element")?;
            later(&mut objects, at, keys.get("LayoutCssStyleBase::flightKeyPropertyKey"), Held::Value(V::Uint(key)));
        }
        let style_key = keys.get("LayoutComponentBase::styleIdPropertyKey");
        let style_type = keys.get("LayoutComponentStyleBase");
        let mut styled = core::mem::take(&mut self.styled);
        let mut styles = Vec::new();
        for (place, held) in self.meter.each(self.boxes.iter().enumerate()) {
            let at = self.position(*held).ok_or("a box outside its element")?;
            later(&mut objects, at, style_key, Held::Object(count.saturating_add(place)));
            let constants = styled.remove(held).unwrap_or_default().into_iter().map(|one| Constant { key: one.key, value: Held::Value(one.value) }).collect(); // unmetered: charged as each was put
            styles.push(Object { type_key: style_type, parent: Some(at), constants });
        }
        objects.append(&mut styles);
        let mut described = Vec::new();
        for (to, targets) in self.meter.each(bindings) {
            let mut aims = Vec::new();
            for (target, in_style) in self.meter.each(targets) {
                let position = if in_style {
                    // In the layout style of its box.
                    let place = self.boxes.iter().position(|held| *held == target.local_id).ok_or("a target in the layout style of no box")?; // unmetered: an element's few boxes
                    count.saturating_add(place)
                } else {
                    self.position(target.local_id).ok_or("a target outside its element")?
                };
                aims.push(Aim { position, property: target.property, kind: target.kind });
            }
            described.push(Binding { to, targets: aims });
        }
        Ok((Description { objects, styles: count, faces, pictures, videos, canvases, canvas_images, canvas_videos, canvas_components, shaders, shader_effects, shader_paints, shader_images, shader_image_choices: self.shader_image_choices, shader_videos, shader_video_choices: self.shader_video_choices, models3d, scenes3d, script_models3d, script_materials3d, bindings: described }, written))
    }
}

impl Records for Writing<'_> {
    fn set(&mut self, local_id: u32, key: u16, value: V) {
        self.meter.charge(1);
        self.written = self.written.saturating_add(1);
        if let Some(record) = self.record_mut(local_id) {
            record.properties.push(RuntimeProperty { key, value });
        }
    }

    fn put(&mut self, local_id: u32, key: u16, value: V) {
        let meter = self.meter;
        let Some(record) = self.record_mut(local_id) else { return };
        meter.charge(record.properties.len().saturating_add(1));
        let before = record.properties.len();
        put(&mut record.properties, key, value);
        if record.properties.len() > before {
            self.written = self.written.saturating_add(1);
        }
    }

    fn put_style(&mut self, at: u32, key: u16, value: V) {
        let properties = self.styled.entry(at).or_default();
        self.meter.charge(properties.len().saturating_add(1));
        let before = properties.len();
        put(properties, key, value);
        if properties.len() > before {
            self.written = self.written.saturating_add(1);
        }
    }

    fn paints(&self, from: usize, past: usize) -> Vec<u32> {
        self.paints.get(from..past).map(<[u32]>::to_vec).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::words::SYMBOL_SETS;
    use crate::{AssetKind, Drawing, Header, Scene};

    const HEADER: Header<'static> = Header { app: "", experience: "descriptions", version: 0 };

    /// The crates' folder.
    fn crates() -> PathBuf {
        let dir = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
        dir.parent().expect("the folder of the crates").to_path_buf()
    }

    /// Every folder with a root among the compiler's fixtures and the
    /// identity check's programs (`primer-folder/tests/builds/programs`),
    /// which draw what no fixture draws.
    fn folders() -> Vec<(String, PathBuf)> {
        let mut all = Vec::new();
        for at in [crates().join("primer-compile/fixtures"), crates().join("primer-folder/tests/builds/programs")] {
            let mut names: Vec<String> = fs::read_dir(&at)
                .unwrap_or_else(|error| panic!("{}: {error}", at.display()))
                .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
                .filter(|name| at.join(name).join("main.pr").is_file())
                .collect();
            names.sort();
            all.extend(names.into_iter().map(|name| (name.clone(), at.join(name))));
        }
        all
    }

    fn walk(folder: &Path, inside: &str, found: &mut Vec<String>) {
        let at = if inside.is_empty() { folder.to_path_buf() } else { folder.join(inside) };
        let mut entries: Vec<fs::DirEntry> = fs::read_dir(&at).expect("a folder").map(|entry| entry.expect("an entry")).collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name().into_string().expect("a UTF-8 name");
            let path = if inside.is_empty() { name } else { format!("{inside}/{name}") };
            // Followed through a link: the test's files may be links to
            // them (Bazel's runfiles).
            let kind = fs::metadata(entry.path()).expect("a file's kind");
            if kind.is_dir() {
                walk(folder, &path, found);
            } else if kind.is_file() {
                found.push(path);
            }
        }
    }

    /// A file's kind as the programs hold them: a font by its suffix, a
    /// PNG picture by its header, anything else none of them.
    fn kind(path: &str, bytes: &[u8]) -> AssetKind {
        if path.ends_with(".ttf") || path.ends_with(".otf") {
            return AssetKind::Font;
        }
        if path.ends_with(".mp4") || path.ends_with(".mov") || path.ends_with(".webm") {
            return AssetKind::Video { width: 1280, height: 720 };
        }
        let be = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
        if path.ends_with(".png") && bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return AssetKind::Picture { width: be(16), height: be(20) };
        }
        AssetKind::Other
    }

    /// Compiles every folder in the corpus on the command route and passes its
    /// name, loaded plan, and emitted scene to `each`.
    fn each_compiled(mut each: impl FnMut(&str, &primer_plan::Plan, &Scene)) {
        let sets: Vec<(&str, String)> = SYMBOL_SETS.iter().map(|set| (*set, fs::read_to_string(crates().join(format!("nux-cli/symbols/{set}.tsv"))).expect("a set's file"))).collect();
        let drawings: Vec<Drawing<'_>> = sets
            .iter()
            .flat_map(|(set, text)| {
                text.lines().filter_map(move |line| {
                    let mut fields = line.splitn(4, '\t');
                    let (name, width, height, body) = (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
                    Some(Drawing { set, name, width: width.parse().ok()?, height: height.parse().ok()?, body })
                })
            })
            .collect();
        for (name, at) in folders() {
            let mut found = Vec::new();
            walk(&at, "", &mut found);
            let mut files = Vec::new();
            let mut rows = Vec::new();
            for path in found {
                let bytes = fs::read(at.join(&path)).expect("a file");
                if path.ends_with(".pr") {
                    files.push((path, String::from_utf8(bytes).expect("UTF-8")));
                } else {
                    rows.push((kind(&path, &bytes), bytes.len() as u64, path));
                }
            }
            let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            let assets_in: Vec<crate::Asset<'_>> = rows.iter().map(|(kind, bytes, path)| crate::Asset { path: path.as_str(), kind: *kind, bytes: *bytes }).collect();
            let Ok(program) = crate::check_in(&handed, &assets_in, &drawings, "main") else { continue };
            let (plan, _, scene) = crate::emit_with_scene(&program, &HEADER).unwrap_or_else(|refused| panic!("{name}: {}", refused.text(&handed)));
            assert!(scene.file.is_empty(), "{name}: expected zero scene-file bytes on product command route");
            each(&name, &plan, &scene);
        }
    }

    /// Every corpus program compiles cleanly on the command route, emitting
    /// element objects with valid intra-element object references and assets
    /// and zero `.riv` scene bytes.
    #[test]
    fn each_element_s_description_gives_its_records() {
        let (mut elements, mut checked, mut refers, mut assets, mut bindings) = (0, 0, 0, 0, 0);
        each_compiled(|name, plan, _| {
            let t = plan.tables();
            for (idx, el) in t.elements.iter().enumerate() {
                let id = primer_plan::ElementId(idx as u32);
                elements += 1;
                let objs = t.element_objects_of(id).expect("element objects");
                for (position, _) in objs.iter().enumerate() {
                    let row = el.objects.start + position as u32;
                    for constant in t.constants_of(row).expect("object constants") {
                        match &constant.value {
                            primer_plan::EngineValue::Object(target) => {
                                assert!((*target as usize) < objs.len(), "{name}: object {position} references out-of-bounds object {target}");
                                refers += 1;
                            }
                            primer_plan::EngineValue::Asset(_) => assets += 1,
                            primer_plan::EngineValue::Bytes(_) => panic!("{name}: unexpected bytes constant in element description"),
                            _ => {}
                        }
                    }
                    checked += 1;
                }
            }
            bindings += t.bindings.len();
        });
        eprintln!("{elements} elements, {checked} objects, {refers} objects named, {assets} assets named, {bindings} bindings");
        assert!(elements > 0 && assets > 0 && refers > 0);
    }

    /// An element's objects are in tree order: the first has no parent
    /// among them, and every object with a parent names one before it.
    #[test]
    fn each_element_s_objects_are_in_tree_order() {
        let mut objects = 0;
        each_compiled(|name, plan, _| {
            let t = plan.tables();
            for idx in 0..t.elements.len() {
                let id = primer_plan::ElementId(idx as u32);
                for (position, object) in t.element_objects_of(id).expect("element objects").iter().enumerate() {
                    match object.parent {
                        None if position == 0 => {}
                        None => {
                            // Parentless interpolator records sit at artboard scope beside their element.
                            let sym = crate::engine_keys::type_symbol_for_key(object.kind).unwrap_or_default();
                            assert!(sym.ends_with("InterpolatorBase"), "{name}: unexpected parentless {sym} at position {position}");
                        }
                        Some(parent) => assert!((parent as usize) < position, "{name}: object {position}'s parent {parent} comes before it"),
                    }
                    objects += 1;
                }
            }
        });
        assert!(objects > 0);
    }
}
