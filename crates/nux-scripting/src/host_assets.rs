//! Slim non-legacy asset owner registries (replaces `host_assets` when
//! `legacy-runtime` is disabled in shipping `nux-capi` builds).

use std::{rc::Rc, sync::Arc};

use nux_kernels::text::text_engine::FontRef;
use nux_render_api::{Factory, ImageDecodeError, RenderImage};

#[derive(Clone, Default)]
pub struct RuntimeImageAssetOwners {}

impl std::fmt::Debug for RuntimeImageAssetOwners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeImageAssetOwners")
            .field("count", &0usize)
            .finish()
    }
}

impl RuntimeImageAssetOwners {
    pub fn get(&self, _id: u32) -> Option<Rc<dyn RenderImage>> {
        None
    }

    pub fn insert(&self, _id: u32, _image: Box<dyn RenderImage>) {}

    pub fn decode(
        &self,
        _id: u32,
        bytes: &[u8],
        factory: &mut dyn Factory,
    ) -> Result<(), ImageDecodeError> {
        let _ = factory.decode_image(bytes)?;
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct RuntimeFontAssetOwners {}

impl std::fmt::Debug for RuntimeFontAssetOwners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeFontAssetOwners")
            .field("count", &0usize)
            .finish()
    }
}

impl RuntimeFontAssetOwners {
    pub fn get(&self, _id: u32) -> Option<Arc<[u8]>> {
        None
    }

    pub fn native_font(&self, _id: u32) -> Option<FontRef> {
        None
    }

    pub fn decode(&self, _id: u32, _bytes: &[u8], _factory: &mut dyn Factory) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeBlobAsset {
    name: String,
    bytes: Arc<[u8]>,
}

impl RuntimeBlobAsset {
    pub fn new(name: impl Into<String>, bytes: Arc<[u8]>) -> Self {
        Self {
            name: name.into(),
            bytes,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn bytes_arc(&self) -> Arc<[u8]> {
        Arc::clone(&self.bytes)
    }
}
