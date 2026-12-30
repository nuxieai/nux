//! The libraries Nuxie ships with the compiler, as `.pr` text.
//!
//! A `use … from "nux/store"` reaches one of these, never a file handed
//! in. Everything specific to a Nuxie feature (products, purchases, the
//! customer, experiments, the person's device) is written here in the
//! language's own declarations. The checker knows some of these names: the
//! connection ([`CONNECTION`]), only to hold a test to its two steps, the
//! submission ([`SUBMIT`]), to hold its value to a check of its rules, and
//! the read of it ([`RESPONSE`]), to hold its type to a shape submitted,
//! and the opened link's event ([`NAVIGATE`]),
//! to hold its `on` line to the router.

/// Each shipped library: the path a `use` names it by, and its text.
pub const LIBRARIES: &[(&str, &str)] = &[
    ("nux/store", include_str!("library/nux/store.pr")),
    ("nuxie/person", include_str!("library/nuxie/person.pr")),
    ("nuxie/experiments", include_str!("library/nuxie/experiments.pr")),
    ("nux/app", include_str!("library/nux/app.pr")),
    ("nuxie/responses", include_str!("library/nuxie/responses.pr")),
    (RECORDS, include_str!("library/nuxie/records.pr")),
    (REALTIME, include_str!("library/nuxie/realtime.pr")),
    (MESSAGES, include_str!("library/nuxie/messages.pr")),
    ("nuxie/segments", include_str!("library/nuxie/segments.pr")),
    (TEXT, include_str!("library/nux/text.pr")),
    ("nuxie/media", include_str!("library/nuxie/media.pr")),
    (GRAPHICS, include_str!("library/nux/graphics.pr")),
    (RECORDING, include_str!("library/nux/recording.pr")),
    ("nux/health", include_str!("library/nux/health.pr")),
    ("nux/auth", include_str!("library/nux/auth.pr")),
    ("nux/system", include_str!("library/nux/system.pr")),
    (AUDIO, include_str!("library/nux/audio.pr")),
];

/// Reserved prefixes for shipped open-core (`nux/*`) and Nuxie platform
/// (`nuxie/*`) libraries. Local Experience files and external packages may
/// never occupy either namespace.
pub const NUX_NAMESPACE_PREFIX: &str = "nux/";
pub const NUXIE_NAMESPACE_PREFIX: &str = "nuxie/";

/// Whether `prefix` is one of the reserved built-in library prefixes
/// (`"nux"` or `"nuxie"`).
pub fn is_reserved_package_prefix(prefix: &str) -> bool {
    matches!(prefix, "nux" | "nuxie")
}

/// Whether `name` occupies a reserved built-in namespace (`"nux"`, `"nuxie"`,
/// `"nux/..."`, or `"nuxie/..."`).
pub fn is_reserved_package_name(name: &str) -> bool {
    is_reserved_package_prefix(name)
        || name.starts_with(NUX_NAMESPACE_PREFIX)
        || name.starts_with(NUXIE_NAMESPACE_PREFIX)
}

/// Whether `segment` is a valid non-empty ASCII path segment inside a package
/// name (up to 64 bytes, `[A-Za-z0-9_.-]`, neither `.` nor `..`).
fn is_valid_package_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 64
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Whether `prefix` is a valid external library package prefix (non-empty
/// ASCII `[A-Za-z0-9_.-]` and not reserved `"nux"` or `"nuxie"`).
pub fn is_valid_package_prefix(prefix: &str) -> bool {
    !is_reserved_package_prefix(prefix) && is_valid_package_segment(prefix)
}

/// Whether `name` is a valid first-class Primer package name: either a single
/// segment (`"panelkit"`) or a two-segment scoped name (`"workspace/drafts"`),
/// at most 128 bytes and never in the reserved `nux` / `nuxie` namespaces.
pub fn is_valid_package_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 || is_reserved_package_name(name) {
        return false;
    }
    match name.split_once('/') {
        None => is_valid_package_prefix(name),
        Some((scope, pkg)) => {
            !pkg.contains('/')
                && is_valid_package_prefix(scope)
                && is_valid_package_segment(pkg)
        }
    }
}

/// Validates an open-ended host contract identifier of the form
/// `<namespace>/<contract>@<major>` (for example `"nuxie/workspace@1"` or
/// `"nux/device@1"`): lowercase ASCII segments separated by `/`, followed by
/// `@` and a positive base-10 major version without leading zeros.
pub fn is_valid_host_contract(host: &str) -> bool {
    if host.is_empty() || host.len() > 128 {
        return false;
    }
    let Some((path, version)) = host.split_once('@') else {
        return false;
    };
    if version.is_empty()
        || version.len() > 10
        || version.starts_with('0')
        || !version.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let Some((ns, contract)) = path.split_once('/') else {
        return false;
    };
    if contract.contains('/') {
        return false;
    }
    let is_slug = |seg: &str| {
        !seg.is_empty()
            && seg.len() <= 64
            && seg.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && !seg.ends_with('-')
            && !seg.ends_with('_')
            && seg
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    };
    is_slug(ns) && is_slug(contract)
}

/// Hyphenated tags already owned by shipped `nux/*` libraries, which host
/// `[modules]` declarations may never shadow.
pub const RESERVED_HOST_MODULE_TAGS: &[&str] = &[
    SHADER_EFFECT,
    SHADER_PAINT,
    "text-motion",
    "text-range",
    RECORDING_DEVICE,
    RECORDING_CAMERA,
    RECORDING_AUDIO,
    RECORDING_EXPORT,
    RECORDING_TARGET_DEVICE,
];

/// Whether `tag` collides with a hyphenated tag owned by a shipped `nux/*`
/// library.
pub fn is_reserved_host_module_tag(tag: &str) -> bool {
    RESERVED_HOST_MODULE_TAGS.contains(&tag)
}

/// Whether `tag` is a valid `[modules]` custom host element tag name:
/// lowercase ASCII hyphenated (`^[a-z][a-z0-9]*-[a-z0-9-]*[a-z0-9]$`, at most
/// 64 bytes) and not colliding with any shipped library tag.
///
/// Requiring a hyphen prevents collisions with every unhyphenated built-in
/// Primer view tag (`box`, `column`, `row`, `text`, `button`, `canvas`, etc.).
pub fn is_valid_host_module_tag(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > 64 || tag.contains("--") || is_reserved_host_module_tag(tag) {
        return false;
    }
    let Some((prefix, rest)) = tag.split_once('-') else {
        return false;
    };
    let Some(&first) = prefix.as_bytes().first() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    if !prefix
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return false;
    }
    !rest.is_empty()
        && !rest.starts_with('-')
        && !rest.ends_with('-')
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Portable declarations inside `nux/app` that carry no native OS permission
/// or device-settings entitlement and are safe inside sandboxed hosts.
pub const PORTABLE_NUX_APP_ITEMS: &[&str] = &[
    "App",
    "app",
    "Device",
    "device",
    "app_opened",
    "app_backgrounded",
    "navigate",
    "open_link",
];

/// Closed admission policy for built-in shipped libraries inside a [`CatalogSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShippedAdmission<'a> {
    /// Admits every shipped built-in library (`nux/*` and `nuxie/*`).
    All,
    /// Admits only shipped built-in libraries whose path begins with one of
    /// these namespace prefixes (for example `&["nux/"]`).
    Prefixes(&'a [&'a str]),
    /// Closed allowlist of built-in libraries and/or specific declarations
    /// inside a built-in library.
    ///
    /// Any library or declaration not explicitly listed — including future
    /// additions to shipped libraries — is denied fail-closed.
    Allowlist {
        /// Built-in library paths admitted in full (for example `&["nux/text", "nux/graphics"]`).
        libraries: &'a [&'a str],
        /// Per-library declaration allowlists: `(library_path, allowed_declaration_names)`.
        items: &'a [(&'a str, &'a [&'a str])],
    },
}

/// Open-source-neutral, data-driven closed package catalog specification
/// governing library admission, standalone execution mode, capability
/// enforcement, and trusted host escape hatches.
///
/// Primer itself is one unified profile-less language across all catalogs;
/// embedding hosts supply a [`CatalogSpec`] describing their runtime surface
/// with zero product-specific enum variants baked into the compiler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogSpec<'a> {
    /// Human-readable catalog identifier for diagnostics and manifests
    /// (for example `"hosted"`, `"standalone"`, `"sandboxed"`, `"closed"`,
    /// or a host contract such as `"nuxie/workspace@1"`).
    pub name: &'a str,
    /// When `true`, runs without a remote server runtime (refuses `server`
    /// resources/sends/events, top-level `goal`, and background/away root `task`s).
    pub standalone: bool,
    /// When `true`, permits trusted host escape hatches (`[host]` `hatches` /
    /// `data-*` and `[modules]` custom host element tags) when opted into via
    /// [`HostFeatures`].
    pub allow_host_features: bool,
    /// When `true`, permits external-library host widget declarations
    /// (`tag <hyphenated-name> host="..."` with typed props and `event`
    /// clauses) imported from admitted external packages, independently of
    /// [`Self::allow_host_features`].
    pub allow_library_widgets: bool,
    /// When `true`, enforces `used_capabilities ⊆ declared_capabilities` even
    /// if `[capabilities]` is omitted from `nux.toml` (treating omitted as empty).
    pub require_declared_capabilities: bool,
    /// Closed admission policy for shipped built-in libraries.
    pub shipped: ShippedAdmission<'a>,
    /// Optional closed allowlist of external package prefixes (for example
    /// `Some(&["workspace"])`). `None` admits all configured [`ExternalPackages`].
    pub allowed_external_prefixes: Option<&'a [&'a str]>,
}

impl CatalogSpec<'static> {
    /// Full hosted runtime catalog admitting all shipped libraries (`nux/*` +
    /// `nuxie/*`) and remote server runtime features, with host escape hatches
    /// disabled.
    pub const HOSTED: Self = Self {
        name: "hosted",
        standalone: false,
        allow_host_features: false,
        allow_library_widgets: false,
        require_declared_capabilities: false,
        shipped: ShippedAdmission::All,
        allowed_external_prefixes: None,
    };

    /// Standalone client/device catalog admitting open-core `nux/*` libraries
    /// (refusing `nuxie/*` and server runtime features) and permitting opted-in
    /// trusted host features (`[host]` / `[modules]`).
    pub const STANDALONE: Self = Self {
        name: "standalone",
        standalone: true,
        allow_host_features: true,
        allow_library_widgets: true,
        require_declared_capabilities: false,
        shipped: ShippedAdmission::Prefixes(&[NUX_NAMESPACE_PREFIX]),
        allowed_external_prefixes: None,
    };

    /// Fail-closed sandboxed catalog admitting only portable built-in
    /// primitives (`nux/text`, `nux/graphics`, and [`PORTABLE_NUX_APP_ITEMS`]
    /// from `nux/app`), blocking all device side-effect libraries (`nux/store`,
    /// `nux/health`, `nux/auth`, `nux/system`, `nux/recording`, native OS
    /// permission APIs in `nux/app`, and `nuxie/*`), forbidding host escape
    /// hatches, and requiring explicit `[capabilities].required` declarations.
    pub const SANDBOXED: Self = Self {
        name: "sandboxed",
        standalone: true,
        allow_host_features: false,
        allow_library_widgets: true,
        require_declared_capabilities: true,
        shipped: ShippedAdmission::Allowlist {
            libraries: &[TEXT, GRAPHICS],
            items: &[("nux/app", PORTABLE_NUX_APP_ITEMS)],
        },
        allowed_external_prefixes: None,
    };

    /// Completely closed built-in catalog admitting zero shipped `nux/*` or
    /// `nuxie/*` libraries (only explicitly supplied external packages),
    /// forbidding host escape hatches, and requiring explicit
    /// `[capabilities].required` declarations.
    pub const CLOSED: Self = Self {
        name: "closed",
        standalone: true,
        allow_host_features: false,
        allow_library_widgets: true,
        require_declared_capabilities: true,
        shipped: ShippedAdmission::Allowlist {
            libraries: &[],
            items: &[],
        },
        allowed_external_prefixes: None,
    };

    /// Parses a built-in open-source catalog preset name from `nux.toml` or CLI flags.
    pub fn from_preset(value: &str) -> Option<Self> {
        match value {
            "hosted" => Some(Self::HOSTED),
            "standalone" => Some(Self::STANDALONE),
            "sandboxed" => Some(Self::SANDBOXED),
            "closed" => Some(Self::CLOSED),
            _ => None,
        }
    }
}

impl Default for CatalogSpec<'static> {
    fn default() -> Self {
        Self::HOSTED
    }
}

impl<'a> CatalogSpec<'a> {
    /// Canonical catalog name for diagnostics, `nux.toml`, and manifests.
    pub const fn as_str(&self) -> &'a str {
        self.name
    }

    /// Whether this catalog runs without a remote server runtime.
    pub const fn is_standalone(&self) -> bool {
        self.standalone
    }

    /// Whether this catalog permits trusted host escape hatches (`[host]` and `[modules]`).
    pub const fn allows_host_features(&self) -> bool {
        self.allow_host_features
    }

    /// Whether this catalog permits external-library host widget tags (`tag <name> host="..."`).
    pub const fn allows_library_widgets(&self) -> bool {
        self.allow_library_widgets
    }

    /// Whether built-in shipped library `path` is admitted (in whole or in part).
    pub fn admits_shipped_library(&self, path: &str) -> bool {
        match self.shipped {
            ShippedAdmission::All => true,
            ShippedAdmission::Prefixes(prefixes) => {
                prefixes.iter().any(|prefix| path.starts_with(prefix))
            }
            ShippedAdmission::Allowlist { libraries, items } => {
                libraries.contains(&path) || items.iter().any(|(lib, _)| *lib == path)
            }
        }
    }

    /// Whether a specific declaration `item_name` inside built-in shipped
    /// library `path` is admitted by this catalog.
    pub fn admits_shipped_item(&self, path: &str, item_name: &str) -> bool {
        match self.shipped {
            ShippedAdmission::All => true,
            ShippedAdmission::Prefixes(prefixes) => {
                prefixes.iter().any(|prefix| path.starts_with(prefix))
            }
            ShippedAdmission::Allowlist { libraries, items } => {
                if libraries.contains(&path) {
                    return true;
                }
                items
                    .iter()
                    .find(|(lib, _)| *lib == path)
                    .is_some_and(|(_, allowed)| allowed.contains(&item_name))
            }
        }
    }

    /// Whether an external package module `path` (e.g. `"workspace/drafts"` or
    /// `"panelkit"`) is admitted by [`Self::allowed_external_prefixes`].
    pub fn admits_external_library(&self, path: &str) -> bool {
        let Some(allowed_prefixes) = self.allowed_external_prefixes else {
            return true;
        };
        allowed_prefixes.iter().any(|prefix| {
            path == *prefix
                || path
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}

/// Trusted host-only escape hatches explicitly opted into by a host build
/// (`[host]` and `[modules]` in `nux.toml`).
///
/// All fields default to `false` / empty so customer Experiences and sandboxed
/// Workspace Tools fail closed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostFeatures<'a> {
    /// Admits `hatch="..."` and `data-*` attributes for 120Hz host DOM overlays.
    pub allow_hatches: bool,
    /// Admits custom hyphenated host module element tags declared in `host_modules`.
    pub allow_host_modules: bool,
    /// Registered custom host module tag names (ignored unless `allow_host_modules` is `true`).
    pub host_modules: &'a [&'a str],
}

/// One external `.pr` module belonging to a resolved Primer `[lib]` package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalModule<'a> {
    /// Canonical primary module specifier without `.pr` (for example
    /// `"workspace/drafts"`, `"panelkit/easing"`, or `"panelkit/internal/math"`).
    pub specifier: &'a str,
    /// Additional public specifiers that alias this exact same module (for
    /// example `"workspace/drafts/main"` when `"workspace/drafts"` is primary).
    pub aliases: &'a [&'a str],
    /// Owning package name from `[lib].name` (for example `"workspace/drafts"`
    /// or `"panelkit"`).
    pub package: &'a str,
    /// Normalized relative `.pr` stem inside the owning package (for example
    /// `"main"` or `"src/easing"`), used to resolve intra-package relative
    /// `"./..."` and `"../..."` imports.
    pub internal_path: &'a str,
    /// Whether consumers outside `package` may import this module via its
    /// public specifiers. When `false`, only modules inside `package` can
    /// import it.
    pub public: bool,
    /// Primer `.pr` source text.
    pub text: &'a str,
}

/// Canonical asset path prefix for binary assets bundled inside external
/// `[lib]` packages (`@pkg/<package>/<rel_path>`).
pub const PACKAGE_ASSET_PREFIX: &str = "@pkg/";

/// Formats the canonical asset key for `rel_path` inside `[lib]` package `package`.
pub fn package_asset_path(package: &str, rel_path: &str) -> String {
    let rel = rel_path.trim_start_matches("./");
    format!("{PACKAGE_ASSET_PREFIX}{package}/{rel}")
}

/// External pure-Primer packages supplied beside an app's own files (resolved
/// from `nux.toml`'s `[dependencies]` table and/or `--lib <pkg>=<dir>`).
///
/// Each configured prefix reserves `<prefix>` and `<prefix>/*` so local app
/// files can never shadow it. Callers may supply either flat `(specifier, text)`
/// entries in `modules` (for lightweight tests) or package-scoped
/// [`ExternalModule`] entries in `package_modules` plus per-package direct
/// dependency allowlists in `direct_dependencies` and canonical package-scoped
/// binary asset rows in `assets` (`@pkg/<package>/<rel_path>`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ExternalPackages<'a> {
    pub prefixes: &'a [&'a str],
    pub modules: &'a [(&'a str, &'a str)],
    /// Package-owned modules with explicit package ownership, intra-package
    /// relative-import paths, and public/private visibility.
    pub package_modules: &'a [ExternalModule<'a>],
    /// Direct dependency allowlists: `(importer_package, allowed_dep_packages)`,
    /// using `""` for the root app. When non-empty, each importer can only
    /// import external modules from its own package or its listed direct
    /// dependencies (preventing phantom transitive imports).
    pub direct_dependencies: &'a [(&'a str, &'a [&'a str])],
    /// Package-scoped binary asset rows (`@pkg/<package>/<rel_path>`) supplied
    /// by resolved `[lib]` packages.
    pub assets: &'a [crate::Asset<'a>],
}

/// Whether `path` falls in a reserved shipped library namespace (`nux/*` or
/// `nuxie/*`) or names a library registered via [`with_libraries`].
pub fn is_reserved_library_path(path: &str) -> bool {
    path.starts_with(NUX_NAMESPACE_PREFIX)
        || path.starts_with(NUXIE_NAMESPACE_PREFIX)
        || library(path).is_some()
}

/// The library for procedural drawings, declarative GPU shaders, 3D models, and procedural 3D scenes (`nux/graphics`).
pub const GRAPHICS: &str = "nux/graphics";
pub const CANVAS: &str = "canvas";
pub const SHADER: &str = "shader";
pub const SHADER_EFFECT: &str = "shader-effect";
pub const SHADER_PAINT: &str = "shader-paint";
pub const MODEL3D: &str = "model3d";
pub const SCENE3D: &str = "scene3d";

/// The library of recording tags read by Nuxie's tools: its path and the
/// four tags it declares. A component whose view holds a
/// [`RECORDING_DEVICE`] is a recording and never ships.
pub const RECORDING: &str = "nux/recording";
pub const RECORDING_HOST: &str = "recording";
pub const RECORDING_DEVICE: &str = "recording-device";
pub const RECORDING_CAMERA: &str = "recording-camera";
pub const RECORDING_AUDIO: &str = "recording-audio";
pub const RECORDING_EXPORT: &str = "recording-export";
pub const RECORDING_TARGET_DEVICE: &str = "target-device";

/// The audio file extensions accepted by [`RECORDING_AUDIO`]'s `file=`
/// attribute (`audio.kind`).
pub const RECORDING_AUDIO_EXTENSIONS: &[&str] = &["m4a", "mp3", "wav", "ogg"];

/// The library of tags that move the words of a `text`, a word or a
/// letter at a time: its path. Every word of it is a placeholder until it
/// is named, each written once here and in its text.
pub const TEXT: &str = "nux/text";

/// `nux/text`'s tag that moves the words of one `text`, and the
/// attribute that names that `text` by its `id`. The checker holds the
/// attribute to a `text` of the same view (`text-motion.target`), and the
/// emitter puts the tag's object under the text's.
pub const TEXT_MOTION: &str = "text-motion";
pub const TEXT_TARGET: &str = "target";

/// `nux/text`'s tag that says which of the words a [`TEXT_MOTION`]
/// moves, and its attribute that counts them by a unit
/// (`text-range.unit`).
pub const TEXT_RANGE: &str = "text-range";
pub const TEXT_UNIT: &str = "unit";

/// The units [`TEXT_UNIT`] takes, each with the engine's value for it: a
/// letter is any character, a space among them (the engine's characters,
/// 0), and `letter-no-spaces` skips the spaces, so a space takes no turn
/// (its characters excluding spaces, 1).
pub const TEXT_UNITS: [(&str, u32); 4] = [("word", 2), ("letter", 0), ("letter-no-spaces", 1), ("line", 3)];

/// The resource that says what the person's device knows about itself:
/// the path of the library that declares it, and its name. A test sets
/// `onLine` only with `offline` and `online` (`test.given_connection`), and
/// `prefersReducedMotion` only with `prefer prefers-reduced-motion`
/// (`test.given_preference`); the compiled tests name its row, when the
/// program reads it, so a test's host sets it from those steps
/// ([`crate::CompiledTest::connection`]).
pub const APP: (&str, &str) = ("nux/app", "app");
pub const APP_OPEN_FIELD: &str = "open";
pub const CONNECTION: (&str, &str) = ("nux/app", "device");

/// The field of `nux/app`'s `Device` that says whether the person asked
/// the device for less motion (decided 2026-12-05).
pub const DEVICE_REDUCED_MOTION: &str = "prefersReducedMotion";

/// The field of `nux/app`'s `Device` that says which platform the client
/// runs on (`"ios"`, `"android"`, or `"web"`).
pub const DEVICE_PLATFORM: &str = "platform";

/// The field of `nux/app`'s `Device` that says whether the device supports
/// haptic playback (`true` on hardware with haptics, `false` otherwise).
pub const DEVICE_SUPPORTS_HAPTICS: &str = "supportsHaptics";

/// `nux/app`'s send that opens an external link on the client.
pub const OPEN_LINK: (&str, &str) = ("nux/app", "open_link");

/// The library for declarative client audio playback (`nux/audio`).
pub const AUDIO: &str = "nux/audio";
pub const PLAY_AUDIO: (&str, &str) = (AUDIO, "play_audio");
pub const STOP_AUDIO: (&str, &str) = (AUDIO, "stop_audio");

/// The event an opened link's address raises while the Experience is
/// open: the path of the library that declares it, and its name. The root
/// hears it only in a program with a `routes` table (`navigate.routes`),
/// with an action that takes its one `Location` (`navigate.action`) and no
/// `once` (`navigate.once`); its `on` line is the router's `navigate`
/// entry, and a test hands it an address with the step `navigate`.
pub const NAVIGATE: (&str, &str) = ("nux/app", "navigate");

/// The shapes `nux/app`'s permission calls answer, and their common field names.
pub const PERMISSION_STATUS_SHAPE: &str = "PermissionStatus";
pub const LIMITED_PERMISSION_STATUS_SHAPE: &str = "LimitedPermissionStatus";
pub const LOCATION_PERMISSION_STATUS_SHAPE: &str = "LocationPermissionStatus";
pub const APP_SETTINGS_OUTCOME_SHAPE: &str = "AppSettingsOutcome";
pub const PERMISSION_STATUS_FIELD: &str = "state";
pub const PERMISSION_CAN_PROMPT_FIELD: &str = "can_prompt";

/// `nux/app`'s permission reads, asks, and system settings sends.
pub const NOTIFICATION_STATUS: (&str, &str) = ("nux/app", "notificationStatus");
pub const REQUEST_NOTIFICATION_PERMISSION: (&str, &str) = ("nux/app", "requestNotificationPermission");
pub const TRACKING_STATUS: (&str, &str) = ("nux/app", "trackingStatus");
pub const REQUEST_TRACKING_PERMISSION: (&str, &str) = ("nux/app", "requestTrackingPermission");
pub const CAMERA_STATUS: (&str, &str) = ("nux/app", "cameraStatus");
pub const REQUEST_CAMERA_PERMISSION: (&str, &str) = ("nux/app", "requestCameraPermission");
pub const MICROPHONE_STATUS: (&str, &str) = ("nux/app", "microphoneStatus");
pub const REQUEST_MICROPHONE_PERMISSION: (&str, &str) = ("nux/app", "requestMicrophonePermission");
pub const PHOTOS_STATUS: (&str, &str) = ("nux/app", "photosStatus");
pub const REQUEST_PHOTOS_PERMISSION: (&str, &str) = ("nux/app", "requestPhotosPermission");
pub const PHOTOS_ADD_ONLY_STATUS: (&str, &str) = ("nux/app", "photosAddOnlyStatus");
pub const REQUEST_PHOTOS_ADD_ONLY_PERMISSION: (&str, &str) = ("nux/app", "requestPhotosAddOnlyPermission");
pub const LOCATION_STATUS: (&str, &str) = ("nux/app", "locationStatus");
pub const REQUEST_LOCATION_PERMISSION: (&str, &str) = ("nux/app", "requestLocationPermission");
pub const REQUEST_BACKGROUND_LOCATION_PERMISSION: (&str, &str) = ("nux/app", "requestBackgroundLocationPermission");
pub const CONTACTS_STATUS: (&str, &str) = ("nux/app", "contactsStatus");
pub const REQUEST_CONTACTS_PERMISSION: (&str, &str) = ("nux/app", "requestContactsPermission");
pub const CALENDAR_STATUS: (&str, &str) = ("nux/app", "calendarStatus");
pub const REQUEST_CALENDAR_PERMISSION: (&str, &str) = ("nux/app", "requestCalendarPermission");
pub const REMINDERS_STATUS: (&str, &str) = ("nux/app", "remindersStatus");
pub const REQUEST_REMINDERS_PERMISSION: (&str, &str) = ("nux/app", "requestRemindersPermission");
pub const BLUETOOTH_STATUS: (&str, &str) = ("nux/app", "bluetoothStatus");
pub const REQUEST_BLUETOOTH_PERMISSION: (&str, &str) = ("nux/app", "requestBluetoothPermission");
pub const MOTION_STATUS: (&str, &str) = ("nux/app", "motionStatus");
pub const REQUEST_MOTION_PERMISSION: (&str, &str) = ("nux/app", "requestMotionPermission");
pub const LOCAL_NETWORK_STATUS: (&str, &str) = ("nux/app", "localNetworkStatus");
pub const REQUEST_LOCAL_NETWORK_PERMISSION: (&str, &str) = ("nux/app", "requestLocalNetworkPermission");
pub const SPEECH_RECOGNITION_STATUS: (&str, &str) = ("nux/app", "speechRecognitionStatus");
pub const REQUEST_SPEECH_RECOGNITION_PERMISSION: (&str, &str) = ("nux/app", "requestSpeechRecognitionPermission");
pub const SCREEN_TIME_STATUS: (&str, &str) = ("nux/app", "screenTimeStatus");
pub const REQUEST_SCREEN_TIME_PERMISSION: (&str, &str) = ("nux/app", "requestScreenTimePermission");
pub const EXACT_ALARM_STATUS: (&str, &str) = ("nux/app", "exactAlarmStatus");
pub const REQUEST_EXACT_ALARM_PERMISSION: (&str, &str) = ("nux/app", "requestExactAlarmPermission");
pub const BATTERY_OPTIMIZATION_STATUS: (&str, &str) = ("nux/app", "batteryOptimizationStatus");
pub const REQUEST_IGNORE_BATTERY_OPTIMIZATIONS: (&str, &str) = ("nux/app", "requestIgnoreBatteryOptimizations");
pub const USAGE_ACCESS_STATUS: (&str, &str) = ("nux/app", "usageAccessStatus");
pub const REQUEST_USAGE_ACCESS_PERMISSION: (&str, &str) = ("nux/app", "requestUsageAccessPermission");
pub const OVERLAY_STATUS: (&str, &str) = ("nux/app", "overlayStatus");
pub const REQUEST_OVERLAY_PERMISSION: (&str, &str) = ("nux/app", "requestOverlayPermission");
pub const OPEN_APP_SETTINGS: (&str, &str) = ("nux/app", "openAppSettings");

/// `nux/store`'s review and subscription management shapes & sends.
pub const REVIEW_OUTCOME_SHAPE: &str = "ReviewOutcome";
pub const STORE_SHEET_OUTCOME_SHAPE: &str = "StoreSheetOutcome";
pub const REQUEST_REVIEW: (&str, &str) = ("nux/store", "requestReview");
pub const MANAGE_SUBSCRIPTIONS: (&str, &str) = ("nux/store", "manageSubscriptions");
pub const REDEEM_OFFER_CODE: (&str, &str) = ("nux/store", "redeemOfferCode");

/// `nux/health`'s shapes, source, and send.
pub const HEALTH_AVAILABILITY_SHAPE: &str = "HealthAvailability";
pub const HEALTH_ACCESS_RESULT_SHAPE: &str = "HealthAccessResult";
pub const HEALTH_AVAILABILITY: (&str, &str) = ("nux/health", "healthAvailability");
pub const REQUEST_HEALTH_ACCESS: (&str, &str) = ("nux/health", "requestHealthAccess");

/// `nux/auth`'s shapes, source, and sends.
pub const AUTH_CREDENTIAL_SHAPE: &str = "AuthCredential";
pub const WEB_AUTH_RESULT_SHAPE: &str = "WebAuthResult";
pub const BIOMETRIC_CAPABILITY_SHAPE: &str = "BiometricCapability";
pub const BIOMETRIC_RESULT_SHAPE: &str = "BiometricResult";
pub const BIOMETRIC_CAPABILITY: (&str, &str) = ("nux/auth", "biometricCapability");
pub const SIGN_IN_WITH_APPLE: (&str, &str) = ("nux/auth", "signInWithApple");
pub const SIGN_IN_WITH_GOOGLE: (&str, &str) = ("nux/auth", "signInWithGoogle");
pub const AUTHENTICATE_PASSKEY: (&str, &str) = ("nux/auth", "authenticatePasskey");
pub const AUTHENTICATE_WEB: (&str, &str) = ("nux/auth", "authenticateWeb");
pub const AUTHENTICATE_BIOMETRIC: (&str, &str) = ("nux/auth", "authenticateBiometric");

/// `nux/system`'s shapes and sends.
pub const SHARE_RESULT_SHAPE: &str = "ShareResult";
pub const PICKED_MEDIA_ITEM_SHAPE: &str = "PickedMediaItem";
pub const MEDIA_PICK_RESULT_SHAPE: &str = "MediaPickResult";
pub const CONTACT_PICK_RESULT_SHAPE: &str = "ContactPickResult";
pub const SHARE: (&str, &str) = ("nux/system", "share");
pub const PICK_MEDIA: (&str, &str) = ("nux/system", "pickMedia");
pub const PICK_CONTACT: (&str, &str) = ("nux/system", "pickContact");

/// The resource that says when the server last heard from an app of the
/// person's: the path of the library that declares it, and its name. Each
/// holder of a record keeps its own of it, so its row is marked
/// holder-owned (the emitter's `mark_holders`).
pub const LAST_SEEN: (&str, &str) = ("nuxie/person", "last_seen");

/// The removed library path `nuxie/goals`: a `use` of it is refused with
/// `goal.removed`, pointing at the top-level `goal` line.
pub const REMOVED_GOALS: &str = "nuxie/goals";

/// The send that hands the server one value of a declared shape, the
/// person's answers: the path of the library that declares it, and its
/// name. A value of a shape with rules is sent only beneath `if valid(`
/// the same written path `)` (`submit.unchecked`, `submit.changed`), and
/// the server host judges it again by the same rules, by the same path and
/// name.
pub const SUBMIT: (&str, &str) = ("nuxie/responses", "submit");

/// The source that reads back the person's latest answers to a form this
/// Experience submits: the path of the library that declares it, and its
/// name. It says nothing of what it answers, so each read states the form
/// as an optional of a shape (`response.shape`), one a [`SUBMIT`] in the
/// program hands over (`response.not_submitted`). The test harness answers
/// it from the test's own submits, by the same path and name.
pub const RESPONSE: (&str, &str) = ("nuxie/responses", "response");

/// The library for reading App custom records (`sdk_public_read` and
/// `sdk_customer_read`) in Customer Experiences (`nuxie/records`).
pub const RECORDS: &str = "nuxie/records";
pub const PUBLIC_RECORDS: (&str, &str) = (RECORDS, "publicRecords");
pub const PUBLIC_RECORD: (&str, &str) = (RECORDS, "publicRecord");
pub const CUSTOMER_RECORDS: (&str, &str) = (RECORDS, "customerRecords");
pub const CUSTOMER_RECORD: (&str, &str) = (RECORDS, "customerRecord");

/// The library for subscribing to live invalidation counters on customer- or
/// public-scoped App realtime topics in Customer Experiences (`nuxie/realtime`).
pub const REALTIME: &str = "nuxie/realtime";
pub const WATCH_TOPIC: (&str, &str) = (REALTIME, "watchTopic");

/// The library for outbound messages (`push`, `email`, `sms`): its path and
/// three sends (`UNIV-7559`).
pub const MESSAGES: &str = "nuxie/messages";
pub const PUSH: (&str, &str) = (MESSAGES, "push");
pub const EMAIL: (&str, &str) = (MESSAGES, "email");
pub const SMS: (&str, &str) = (MESSAGES, "sms");

/// `nuxie/person`'s read of the person's record, which says nothing of
/// what it answers, so each read states a shape of the fields it reads:
/// the path of the library that declares it, and its name. A message that
/// writes a read of it names the read [`CUSTOMER_READ`],
/// `resource who: Customer = customer()`.
pub const CUSTOMER: (&str, &str) = ("nuxie/person", "customer");
pub const CUSTOMER_READ: &str = "who";

/// `nuxie/person`'s count of what she did: the path of the library that
/// declares it, and its name. It reads the number from before the action
/// ran, so a read after a [`TRACK`] of the same name in one action is
/// refused (`count.after_track`).
pub const COUNT: (&str, &str) = ("nuxie/person", "count");

/// The parameters of [`COUNT`], by name: what it counts, and over how
/// long.
pub const COUNT_PARAMETERS: [&str; 2] = ["event", "within"];

/// `nuxie/person`'s send that records what she did: the path of the
/// library that declares it, its name, and the parameter that names what
/// it records.
pub const TRACK: (&str, &str) = ("nuxie/person", "track");
pub const TRACK_NAME: &str = "name";

/// `nuxie/media`'s still picture maker: the path of the library that
/// declares it, and its name. A call of it with publish-time inputs is
/// evaluated at compile time as an asset; one with a run-time input
/// beneath a `source server` line or in a `resource` is refused
/// (`media.runtime_input`).
pub const MEDIA_PICTURE: (&str, &str) = ("nuxie/media", "picture");

/// `nuxie/media`'s `Picture` shape: the path of the library that declares
/// it, and its name.
pub const MEDIA_PICTURE_SHAPE: (&str, &str) = ("nuxie/media", "Picture");

/// `nuxie/media`'s video maker: the path of the library that declares it, and
/// its name.
pub const MEDIA_VIDEO: (&str, &str) = ("nuxie/media", "video");

/// `nuxie/media`'s `Video` shape: the path of the library that declares it, and
/// its name.
pub const MEDIA_VIDEO_SHAPE: (&str, &str) = ("nuxie/media", "Video");

/// `nuxie/media`'s 3D model maker: the path of the library that declares it,
/// and its name.
pub const MEDIA_MODEL3D: (&str, &str) = ("nuxie/media", "model3d");

/// `nuxie/media`'s `Model3D` shape: the path of the library that declares it,
/// and its name.
pub const MEDIA_MODEL3D_SHAPE: (&str, &str) = ("nuxie/media", "Model3D");

/// `nuxie/media`'s audio maker: the path of the library that declares it,
/// and its name.
pub const MEDIA_AUDIO: (&str, &str) = ("nuxie/media", "audio");

/// `nuxie/media`'s `Audio` shape: the path of the library that declares it,
/// and its name.
pub const MEDIA_AUDIO_SHAPE: (&str, &str) = ("nuxie/media", "Audio");

/// `nux/store`'s `Product` shape: the path of the library that declares
/// it and its name. Reading `TRIAL_DAYS` on it is refused with a fix that
/// teaches the introductory offer fields to read for a free trial.
pub const PRODUCT: (&str, &str) = ("nux/store", "Product");
pub const TRIAL_DAYS: &str = "trial_days";

/// `nuxie/person`'s send that writes the person's own properties: the
/// path of the library that declares it, its name, and its one parameter,
/// with no type, which each call states as a shape whose fields are the
/// properties written (every value kind the language allows in a shape).
/// The server writes them on her, so a later read of [`CUSTOMER`] answers
/// them.
pub const UPDATE_CUSTOMER: (&str, &str) = ("nuxie/person", "update_customer");
pub const UPDATE_CUSTOMER_ATTRIBUTES: &str = "attributes";

/// `nuxie/person`'s send that removes one or more properties of the person's
/// by name: the path of the library that declares it, its name, and its one
/// parameter (`string[]`). The server removes those properties from her, so a
/// later read of [`CUSTOMER`] no longer sees them.
pub const UNSET_CUSTOMER: (&str, &str) = ("nuxie/person", "unset_customer");
pub const UNSET_CUSTOMER_NAMES: &str = "names";

/// `nuxie/experiments`'s read of the version the server assigned this person:
/// the path of the library that declares it, and its name.
pub const ASSIGNED: (&str, &str) = ("nuxie/experiments", "assigned");
/// The parameters of [`ASSIGNED`], by name: the experiment's name, the
/// optional traffic split, and the optional holdout percent.
pub const ASSIGNED_NAME: &str = "name";
pub const ASSIGNED_SPLIT: &str = "split";
pub const ASSIGNED_HOLDOUT: &str = "holdout";
pub const ASSIGNED_PARAMETERS: [&str; 3] = [ASSIGNED_NAME, ASSIGNED_SPLIT, ASSIGNED_HOLDOUT];

/// `nuxie/experiments`'s send that counts the person as having seen the
/// experiment: the path of the library that declares it, its name, and its
/// parameter.
pub const EXPOSED: (&str, &str) = ("nuxie/experiments", "exposed");
pub const EXPOSED_NAME: &str = "name";

use std::cell::Cell;

thread_local! {
    /// Libraries a test of the compiler ships for the length of one run
    /// ([`with_libraries`]), read before [`LIBRARIES`].
    static TRIED: Cell<&'static [(&'static str, &'static str)]> = const { Cell::new(&[]) };
}

/// The text of the shipped library a `use` names by `path`, if there is one.
pub fn library(path: &str) -> Option<&'static str> {
    shipped(path).map(|(_, text)| text)
}

/// The path of the shipped library that declares the view tag `tag`, if one
/// does: `"nux/graphics"` for `model3d`. A file shows such a tag only where a
/// `use` line brings it in.
pub fn tag_library(tag: &str) -> Option<&'static str> {
    let declares = |text: &str| text.lines().any(|line| line.strip_prefix("tag ").and_then(|rest| rest.split_whitespace().next()) == Some(tag));
    LIBRARIES.iter().find(|(_, text)| declares(text)).map(|(path, _)| *path) // unmetered: the shipped libraries, a fixed list
}

/// The shipped library a `use` names by `path`, if there is one: its path
/// as the compiler ships it, and its text.
pub(crate) fn shipped(path: &str) -> Option<(&'static str, &'static str)> {
    let tried = TRIED.with(Cell::get);
    tried.iter().chain(LIBRARIES).find(|(name, _)| *name == path).copied()
}

/// Runs `run` as though the compiler also shipped `libraries`, so a test
/// can prove what only a shipped library may write on a library made up
/// for it. Nothing outside a test calls it.
#[doc(hidden)]
pub fn with_libraries<R>(libraries: &'static [(&'static str, &'static str)], run: impl FnOnce() -> R) -> R {
    let before = TRIED.with(|tried| tried.replace(libraries));
    let out = run();
    TRIED.with(|tried| tried.set(before));
    out
}
