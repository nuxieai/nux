//! Scene metadata carried by a plan alongside its command-built element
//! tables: the root's event subscriptions ([`Hearing`]), the declared scene
//! asset manifest ([`SceneAsset`]), and per-component transition metadata
//! ([`ComponentTransition`], [`FadeHalves`], [`MoveStep`]).

use crate::ids::{ComponentId, RegionId};

/// One `on` line of the root, as a host sends what it hears: the name the
/// host sends the event by (an author's own event by its own name, one a
/// Nuxie library declares by `$` and its name), and the names of the
/// event's values in the order the event declares them, which name a
/// start's values by position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hearing {
    pub event: String,
    pub values: Vec<String>,
}

/// One asset referenced by a plan's views, at its position in
/// [`crate::Tables::assets`]. None holds its bytes: the host loads and
/// registers each before the scene is drawn, by its path in the Experience's
/// folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneAsset {
    /// A face a text with no font draws in: the host loads the platform's
    /// own face into it, upright or italic.
    PlatformFont { italic: bool },
    /// A face of a font declared with `font`, by the path of its file in
    /// the Experience's folder, once however many texts draw in it.
    Font { path: String },
    /// A picture an `image` or a `video`'s `poster=` shows, by its path in
    /// the Experience's folder, together with its declared intrinsic size in
    /// pixels (`0` when unset) so command-built surfaces lay out before its
    /// bytes arrive.
    Picture { path: String, width: u32, height: u32 },
    /// A video a `video` plays, by its path in the Experience's folder,
    /// together with its declared intrinsic size in pixels (`0` when unset).
    Video { path: String, width: u32, height: u32 },
    /// A Luau script a `canvas` runs, by its path in the Experience's folder.
    Script { path: String },
    /// A WGSL shader a `canvas`'s script loads via `context:shader(...)` or
    /// a declarative `shader` / `shader-effect` / `shader-paint` runs, by its
    /// path in the Experience's folder.
    Shader { path: String },
    /// A binary glTF 3D model (`.glb`) a `model3d` renders, by its path in the
    /// Experience's folder.
    Model3d { path: String },
    /// An audio clip (`.mp3`, `.wav`, `.ogg`, `.m4a`, `.aac`, `.flac`) a
    /// `scene3d` controller triggers via `scene:audio(...)`, by its path in the
    /// Experience's folder.
    Audio { path: String },
}

/// Per-component transition metadata read by the runtime driver and session
/// for `presentation="fade"` and `presentation="move"` screens.
///
/// Stored in [`crate::Tables::transitions`] sorted by `component` with no
/// duplicate component id.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentTransition {
    pub component: ComponentId,
    /// How long each half of its plain fade lasts, when a `fade` or a `move`
    /// row presents it ([`FadeHalves`]).
    pub fade: Option<FadeHalves>,
    /// Its steps, when a `move` row presents it: one over each component
    /// that can be beneath it, sorted by `beneath` with no duplicates.
    pub steps: Vec<MoveStep>,
}

impl ComponentTransition {
    /// How long each half of its plain fade lasts, when a `fade` or a `move`
    /// row presents it.
    pub fn fade(&self) -> Option<FadeHalves> {
        self.fade
    }

    /// Its steps, when a `move` row presents it, in ascending order of the
    /// component beneath.
    pub fn steps(&self) -> &[MoveStep] {
        &self.steps
    }

    /// Its step over `beneath`, when a `move` row presents it.
    pub fn step_over(&self, beneath: ComponentId) -> Option<&MoveStep> {
        let at = self.steps.binary_search_by_key(&beneath, |step| step.beneath).ok()?;
        self.steps.get(at)
    }
}

/// One step of a component a `move` row presents, over one component that
/// can be beneath it. Forward the component arrives over the one beneath, and
/// back it leaves to show it again; each way is one half of the step, and
/// each half lasts `length_ms`.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveStep {
    /// The component beneath.
    pub beneath: ComponentId,
    /// The number identifying this step
    /// ([`crate::step_inputs::move_step`] when elements fly, or
    /// [`crate::step_inputs::FADE_STEP`] when nothing flies).
    pub number: f32,
    /// The engine's name of the step forward, from the component beneath
    /// to this one, and back, from this one to the component beneath.
    pub forward: String,
    pub back: String,
    /// How long each half lasts, in milliseconds.
    pub length_ms: u32,
    /// Each pair of uses the step carries one living instance between, in
    /// the order of the upper component's view.
    pub carried: Vec<CarriedPair>,
    /// Each non-carried shared-element pair allowed to fly in place on this
    /// step, in the order of the upper component's view.
    pub pairs: Vec<MovePair>,
}

/// How one copy of a [`MovePair`] changes size while flying in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveSizeMode {
    /// Scaled from its departure size (`LiveFlight::sizeMode = 0`).
    Scale,
    /// Laid out at the blended flight size (`LiveFlight::sizeMode = 1`).
    Layout,
}

/// One non-carried shared-element pair allowed to fly in place on a
/// [`MoveStep`].
#[derive(Debug, Clone, PartialEq)]
pub struct MovePair {
    /// Authored `id` shared by both ends (matching `ComponentBase::name`).
    pub id: String,
    /// Size mode of the copy on the component beneath.
    pub lower: MoveSizeMode,
    /// Size mode of the copy on the upper component.
    pub upper: MoveSizeMode,
    /// Whether the copy beneath stays at full opacity (`fade = 1.0 -> 1.0`)
    /// instead of cross-fading.
    pub holds: bool,
    /// Shared plain corner radii `[beneath_radii, upper_radii]` when both
    /// copies share an outline.
    pub outline: Option<[[f32; 4]; 2]>,
}

/// Two uses of one `transferable` component a step carries one living
/// instance between, by their regions: the use of the component beneath,
/// and the use of the upper one ([`MoveStep::carried`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarriedPair {
    pub beneath: RegionId,
    pub upper: RegionId,
}

/// The two halves of the plain fade of a component a `fade` or a `move`
/// row presents: entering as it arrives on top of its page, and exiting as
/// it leaves, each in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FadeHalves {
    pub entering_ms: u32,
    pub exiting_ms: u32,
}
