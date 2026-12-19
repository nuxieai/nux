use nux_binary::{Result, bail, ensure};

/// Optional host admission limits around the native source importer.
/// Serialized allocation budgets are checked before import; actual imported
/// assets are checked before their loader or decoder and before scripts run.
///
/// [`Self::new`] and [`Default::default`] are deliberately bounded. Hosts that
/// accept larger trusted artifacts can raise individual ceilings explicitly;
/// [`Self::unbounded`] is reserved for already-authenticated, host-controlled
/// inputs. Allocation limits do not grant video capability; even unbounded
/// mode requires explicit video opt-in and an independently bounded video asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileImportLimits {
    video_playback_available: bool,
    max_embedded_video_bytes: usize,
    max_input_bytes: Option<usize>,
    max_runtime_objects: Option<usize>,
    max_runtime_properties: Option<usize>,
    max_imported_file_assets: Option<usize>,
    max_file_asset_content_bytes: Option<usize>,
    max_total_file_asset_content_bytes: Option<usize>,
    max_retained_decoded_image_bytes: Option<usize>,
}

impl FileImportLimits {
    const DEFAULT_MAX_INPUT_BYTES: usize = 128 * 1024 * 1024;
    const DEFAULT_MAX_RUNTIME_OBJECTS: usize = 1_000_000;
    const DEFAULT_MAX_RUNTIME_PROPERTIES: usize = 1_000_000;
    const DEFAULT_MAX_IMPORTED_FILE_ASSETS: usize = 16_384;
    const DEFAULT_MAX_FILE_ASSET_CONTENT_BYTES: usize = 64 * 1024 * 1024;
    const DEFAULT_MAX_TOTAL_FILE_ASSET_CONTENT_BYTES: usize = 128 * 1024 * 1024;
    const DEFAULT_MAX_RETAINED_DECODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;

    pub const fn new() -> Self {
        Self {
            video_playback_available: false,
            max_embedded_video_bytes: 64 * 1024 * 1024,
            max_input_bytes: Some(Self::DEFAULT_MAX_INPUT_BYTES),
            max_runtime_objects: Some(Self::DEFAULT_MAX_RUNTIME_OBJECTS),
            max_runtime_properties: Some(Self::DEFAULT_MAX_RUNTIME_PROPERTIES),
            max_imported_file_assets: Some(Self::DEFAULT_MAX_IMPORTED_FILE_ASSETS),
            max_file_asset_content_bytes: Some(Self::DEFAULT_MAX_FILE_ASSET_CONTENT_BYTES),
            max_total_file_asset_content_bytes: Some(
                Self::DEFAULT_MAX_TOTAL_FILE_ASSET_CONTENT_BYTES,
            ),
            max_retained_decoded_image_bytes: Some(Self::DEFAULT_MAX_RETAINED_DECODED_IMAGE_BYTES),
        }
    }

    pub const fn unbounded() -> Self {
        Self {
            video_playback_available: false,
            max_embedded_video_bytes: 64 * 1024 * 1024,
            max_input_bytes: None,
            max_runtime_objects: None,
            max_runtime_properties: None,
            max_imported_file_assets: None,
            max_file_asset_content_bytes: None,
            max_total_file_asset_content_bytes: None,
            max_retained_decoded_image_bytes: None,
        }
    }

    /// Explicit host assertion: its decoder and renderer can present video.
    /// Default and unbounded allocation policies both leave video unavailable.
    pub const fn with_video_playback(mut self, available: bool) -> Self {
        self.video_playback_available = available;
        self
    }
    pub const fn with_max_embedded_video_bytes(mut self, maximum: usize) -> Self {
        self.max_embedded_video_bytes = maximum;
        self
    }
    /// Structural allocation/capability check with no loaders, scripts or decoders.
    pub fn preflight(self, bytes: &[u8]) -> Result<()> {
        {
            self.validate_input(bytes)?;
            if self.max_runtime_objects().is_some()
                || self.max_runtime_properties().is_some()
                || !self.video_playback_available
            {
                let metadata = nux_binary::read_runtime_metadata(
                    bytes,
                    self.max_runtime_objects(),
                    self.max_runtime_properties(),
                )?;
                ensure!(
                    self.video_playback_available
                        || !metadata
                            .objects
                            .iter()
                            .flatten()
                            .any(|object| matches!(object.type_key, 60000 | 60001 | 60009)),
                    "video playback capability is unavailable for this host"
                );
            }
            Ok(())
        }
    }

    pub const fn with_max_input_bytes(mut self, maximum: usize) -> Self {
        self.max_input_bytes = Some(maximum);
        self
    }

    pub const fn with_max_runtime_objects(mut self, maximum: usize) -> Self {
        self.max_runtime_objects = Some(maximum);
        self
    }

    /// Bound every serialized property occurrence decoded by the binary
    /// parser, including skipped/unknown/duplicate properties and properties
    /// on objects that ultimately become null slots. The same aggregate also
    /// covers header property-table entries and manifest name, path-entry, and
    /// path-component declarations.
    pub const fn with_max_runtime_properties(mut self, maximum: usize) -> Self {
        self.max_runtime_properties = Some(maximum);
        self
    }

    pub const fn with_max_imported_file_assets(mut self, maximum: usize) -> Self {
        self.max_imported_file_assets = Some(maximum);
        self
    }

    /// Bound each source-accepted `FileAssetContents` payload occurrence.
    /// This never substitutes a final-contents catalog for the source records.
    pub const fn with_max_file_asset_content_bytes(mut self, maximum: usize) -> Self {
        self.max_file_asset_content_bytes = Some(maximum);
        self
    }

    pub const fn with_max_total_file_asset_content_bytes(mut self, maximum: usize) -> Self {
        self.max_total_file_asset_content_bytes = Some(maximum);
        self
    }

    /// Bound decoded RGBA bytes retained by the native file's imported images.
    /// In-band image dimensions are admitted before loader/decode; images supplied
    /// by a host loader are checked when it returns. Later external asset loads
    /// remain the host's responsibility. This optional policy is not part of the
    /// upstream importer; `unbounded` disables this ceiling.
    pub const fn with_max_retained_decoded_image_bytes(mut self, maximum: usize) -> Self {
        self.max_retained_decoded_image_bytes = Some(maximum);
        self
    }

    pub const fn max_input_bytes(self) -> Option<usize> {
        self.max_input_bytes
    }

    pub const fn max_runtime_objects(self) -> Option<usize> {
        self.max_runtime_objects
    }

    pub const fn max_runtime_properties(self) -> Option<usize> {
        self.max_runtime_properties
    }

    pub const fn max_imported_file_assets(self) -> Option<usize> {
        self.max_imported_file_assets
    }

    pub const fn max_file_asset_content_bytes(self) -> Option<usize> {
        self.max_file_asset_content_bytes
    }

    pub const fn max_total_file_asset_content_bytes(self) -> Option<usize> {
        self.max_total_file_asset_content_bytes
    }

    pub const fn max_retained_decoded_image_bytes(self) -> Option<usize> {
        self.max_retained_decoded_image_bytes
    }

    pub(crate) fn validate_input(self, bytes: &[u8]) -> Result<()> {
        if let Some(maximum) = self.max_input_bytes()
            && bytes.len() > maximum
        {
            bail!(
                "Rive file is {} bytes; the import limit is {maximum} bytes",
                bytes.len()
            );
        }
        Ok(())
    }
}

impl Default for FileImportLimits {
    fn default() -> Self {
        Self::new()
    }
}
