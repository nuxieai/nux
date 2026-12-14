//! Slim non-legacy asset owner registries (replaces `host_assets` when
//! `legacy-runtime` is disabled in shipping `nux-capi` builds).

use std::{collections::BTreeMap, rc::Rc, sync::Arc};

use crate::source::text_engine::FontRef;
use nux_render_api::{Factory, ImageDecodeError, RenderImage};

#[derive(Clone, Default)]
pub struct RuntimeImageAssetOwners {
    assets: BTreeMap<u32, Rc<dyn RenderImage>>,
}

impl std::fmt::Debug for RuntimeImageAssetOwners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeImageAssetOwners")
            .field("count", &self.assets.len())
            .finish()
    }
}

impl RuntimeImageAssetOwners {
    pub fn get(&self, id: u32) -> Option<Rc<dyn RenderImage>> {
        self.assets.get(&id).cloned()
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
pub struct RuntimeFontAssetOwners {
    assets: BTreeMap<u32, (Arc<[u8]>, FontRef)>,
}

impl std::fmt::Debug for RuntimeFontAssetOwners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeFontAssetOwners")
            .field("count", &self.assets.len())
            .finish()
    }
}

impl RuntimeFontAssetOwners {
    pub fn get(&self, id: u32) -> Option<Arc<[u8]>> {
        self.assets.get(&id).map(|(bytes, _)| Arc::clone(bytes))
    }

    pub fn native_font(&self, id: u32) -> Option<FontRef> {
        self.assets.get(&id).map(|(_, font)| font.clone())
    }

    pub fn decode(&self, _id: u32, _bytes: &[u8], _factory: &mut dyn Factory) -> bool {
        false
    }
}

#[derive(Clone, Default)]
pub struct RuntimeAudioAssetOwners {
    assets: BTreeMap<u32, Arc<nux_audio::AudioSource>>,
}

impl std::fmt::Debug for RuntimeAudioAssetOwners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeAudioAssetOwners")
            .field("count", &self.assets.len())
            .finish()
    }
}

impl RuntimeAudioAssetOwners {
    pub fn get(&self, id: u32) -> Option<Arc<nux_audio::AudioSource>> {
        self.assets.get(&id).cloned()
    }

    pub fn insert(&self, _id: u32, _source: Arc<nux_audio::AudioSource>) {}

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
