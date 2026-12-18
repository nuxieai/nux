//! Scene metadata carried by a plan alongside its command-built element
//! tables: the root's event subscriptions ([`Hearing`]), the declared scene
//! asset manifest ([`SceneAsset`]), per-component transition metadata
//! ([`ComponentTransition`], [`PresentationTiming`]), and dynamic
//! shared-element declarations ([`SharedElementRow`]).

use crate::ids::{ArmId, BindingId, ComponentId, ElementId, StrId};

/// Default presentation duration in milliseconds (`400ms`), matching
/// `packages/models/src/schemas/journey-step-defaults.json`.
pub const DEFAULT_PRESENTATION_DURATION_MS: u32 = 400;

/// Default presentation cubic-bezier curve `(0.4, 0, 0.2, 1)`, matching
/// `packages/models/src/schemas/journey-step-defaults.json`.
pub const DEFAULT_PRESENTATION_CURVE: [f32; 4] = [0.4, 0.0, 0.2, 1.0];

/// Canonical asset name of an upright platform font in engine commands and
/// `FaceSlotRow::asset`.
pub const PLATFORM_FONT_NAME: &str = "System";

/// Canonical asset name of an italic platform font in engine commands and
/// `FaceSlotRow::asset`.
pub const PLATFORM_FONT_ITALIC_NAME: &str = "System Italic";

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
    /// A binary glTF 3D model (`.glb`) a `model3d` renders, by its path in
    /// the Experience's folder.
    Model3d { path: String },
    /// An audio clip (`.mp3`, `.wav`, `.ogg`, `.m4a`, `.aac`, `.flac`) a
    /// `scene3d` controller triggers via `scene:audio(...)`, by its path in
    /// the Experience's folder.
    Audio { path: String },
}

impl SceneAsset {
    /// Canonical engine asset name matching `EngineValue::Asset` and
    /// `FaceSlotRow::asset` references.
    pub fn name(&self) -> &str {
        match self {
            SceneAsset::PlatformFont { italic: false } => PLATFORM_FONT_NAME,
            SceneAsset::PlatformFont { italic: true } => PLATFORM_FONT_ITALIC_NAME,
            SceneAsset::Font { path }
            | SceneAsset::Picture { path, .. }
            | SceneAsset::Video { path, .. }
            | SceneAsset::Script { path }
            | SceneAsset::Shader { path }
            | SceneAsset::Model3d { path }
            | SceneAsset::Audio { path } => path.as_str(),
        }
    }
}

/// Easing curve for one half (enter or exit) of an in-scene route presentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimingCurve {
    /// CSS cubic-bezier `(x1, y1, x2, y2)` with `x1, x2 in [0, 1]`.
    CubicBezier([f32; 4]),
    /// Perceptual duration + bounce spring (`-primer-spring(bounce)` with
    /// bounce in `[-1.0, 1.0]` and explicit `duration_ms > 0`).
    SpringBounce { duration_ms: u32, bounce: f32 },
    /// Analytical physics spring (`-primer-spring(stiffness, damping, mass)`
    /// with `stiffness > 0`, `damping > 0`, `mass > 0`).
    SpringPhysics { stiffness: f32, damping: f32, mass: f32 },
}

/// One half (enter or exit) of an in-scene route presentation's timing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingHalf {
    /// Duration in milliseconds (explicit for `CubicBezier`/`SpringBounce`,
    /// precomputed analytical oscillator rest time for `SpringPhysics`).
    pub duration_ms: u32,
    pub curve: TimingCurve,
}

impl TimingHalf {
    pub const fn default_half() -> Self {
        Self {
            duration_ms: DEFAULT_PRESENTATION_DURATION_MS,
            curve: TimingCurve::CubicBezier(DEFAULT_PRESENTATION_CURVE),
        }
    }
}

/// Enter and exit timing for an in-scene route presentation (`"custom"` or `"fade"`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresentationTiming {
    pub enter: TimingHalf,
    pub exit: TimingHalf,
}

impl PresentationTiming {
    pub const fn default_timing() -> Self {
        Self {
            enter: TimingHalf::default_half(),
            exit: TimingHalf::default_half(),
        }
    }

    pub const fn symmetric(half: TimingHalf) -> Self {
        Self { enter: half, exit: half }
    }
}

/// Per-component transition timing read by the runtime driver and session
/// for `presentation="fade"` and `presentation="custom"` screens when a
/// stack route does not override `timing`.
///
/// Stored in [`crate::Tables::transitions`] sorted by `component` with no
/// duplicate component id.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentTransition {
    pub component: ComponentId,
    /// Enter and exit timing halves for in-scene presentations.
    pub timing: PresentationTiming,
}

impl ComponentTransition {
    pub fn timing(&self) -> PresentationTiming {
        self.timing
    }
}

/// How one copy of a shared-element flight changes size while flying in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlightSizeMode {
    /// Scaled from its departure size (`LiveFlight::sizeMode = 0`).
    Scale,
    /// Laid out at the blended flight size (`LiveFlight::sizeMode = 1`).
    Layout,
}

/// How an element's or component use's `shared-element=` key is obtained at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedElementKey {
    /// Static non-empty string literal from the string pool.
    Static(StrId),
    /// Dynamic `text` binding evaluated on the owning component (`Value::Text`).
    /// An empty string `""` at runtime opts out of matching.
    Binding(BindingId),
}

/// Which authored node in a component owns a `shared-element=` declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedElementTarget {
    /// A command-created layout element (`elements` table).
    Element(ElementId),
    /// A component `use` arm (`arms` table, `Shows::Component`, covering `Use`, `If`, `Hidden`, `Match`, and `For`).
    Use(ArmId),
}

/// One `shared-element=` declaration on an element or component `use` in a
/// component's view (including inside `for`, `if`, `match`, and child components).
///
/// Stored in [`crate::Tables::shared_elements`] sorted by `component`.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedElementRow {
    pub component: ComponentId,
    pub target: SharedElementTarget,
    pub key: SharedElementKey,
    pub size_mode: FlightSizeMode,
    /// Output of `rive_compiler_core::flight_rules::solid(&copy)`.
    pub solid: bool,
    /// Output of `rive_compiler_core::flight_rules::outline(&copy)`:
    /// finite non-negative `[tl, tr, br, bl]` corner radii in points when
    /// `size_mode == FlightSizeMode::Layout` and every corner is plain.
    pub plain_corners: Option<[f32; 4]>,
    /// Static rest pose `[translate, rotate, scale]` when all three are plain
    /// and un-keyed by animations, or `None` when dynamic/animated.
    pub rest_pose: Option<[[f32; 2]; 3]>,
    /// When `target` is `Use(region)` of a `transferable` component, its id.
    pub transferable: Option<ComponentId>,
}
