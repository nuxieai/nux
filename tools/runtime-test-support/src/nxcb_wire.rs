//! Minimal pure-wire `NXCB` command buffer encoder for C-API tests.
//!
//! Encodes the documented public `NUX_SCENE_COMMAND_*` binary command format
//! without importing internal `nux::engine` modules across the portable ABI
//! boundary.

const MAGIC: [u8; 4] = *b"NXCB";
const REVISION: u16 = 1;
const TAG_CREATE: u16 = 1;
const TAG_SET: u16 = 2;
const REFERENCE_NONE: u32 = 0;
const REFERENCE_LOADED: u32 = 1;
const REFERENCE_ID: u32 = 2;
const VALUE_NUMBER: u8 = 1;
const VALUE_UNSIGNED: u8 = 2;
const VALUE_COLOR: u8 = 4;
const VALUE_ID: u8 = 7;
const VALUE_ASSET: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireObjectRef {
    Loaded(u32),
    Id(u64),
}

pub struct WireCommandBuffer {
    out: Vec<u8>,
}

impl WireCommandBuffer {
    pub fn new(schema_digest: u64) -> Self {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&REVISION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        out.extend_from_slice(&schema_digest.to_le_bytes());
        Self { out }
    }

    pub fn create(
        &mut self,
        id: u64,
        kind: u16,
        parent: Option<WireObjectRef>,
        after: Option<WireObjectRef>,
    ) -> &mut Self {
        let start = self.begin_record(TAG_CREATE);
        self.out.extend_from_slice(&id.to_le_bytes());
        self.out.extend_from_slice(&kind.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.put_ref(parent);
        self.put_ref(after);
        self.finish_record(start);
        self
    }

    pub fn set_number(&mut self, object: WireObjectRef, property: u16, value: f32) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_NUMBER, 0]);
        self.out.extend_from_slice(&value.to_bits().to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_unsigned(&mut self, object: WireObjectRef, property: u16, value: u32) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_UNSIGNED, 0]);
        self.out.extend_from_slice(&value.to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_color(&mut self, object: WireObjectRef, property: u16, value: u32) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_COLOR, 0]);
        self.out.extend_from_slice(&value.to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_id(
        &mut self,
        object: WireObjectRef,
        property: u16,
        target: WireObjectRef,
    ) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_ID, 0]);
        self.put_ref(Some(target));
        self.finish_record(start);
        self
    }

    pub fn set_asset(&mut self, object: WireObjectRef, property: u16, name: &str) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_ASSET, 0]);
        self.put_bytes(name.as_bytes());
        self.finish_record(start);
        self
    }

    pub fn finish(mut self) -> Vec<u8> {
        let total = self.out.len() as u64;
        if let Some(slot) = self.out.get_mut(8..16) {
            slot.copy_from_slice(&total.to_le_bytes());
        }
        self.out
    }

    fn begin_record(&mut self, tag: u16) -> usize {
        let start = self.out.len();
        self.out.extend_from_slice(&tag.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out.extend_from_slice(&0u32.to_le_bytes());
        start
    }

    fn finish_record(&mut self, start: usize) {
        let len = self.out.len().saturating_sub(start) as u32;
        if let Some(slot) = self
            .out
            .get_mut(start.saturating_add(4)..start.saturating_add(8))
        {
            slot.copy_from_slice(&len.to_le_bytes());
        }
    }

    fn put_ref(&mut self, object: Option<WireObjectRef>) {
        let (kind, val): (u32, u64) = match object {
            None => (REFERENCE_NONE, 0),
            Some(WireObjectRef::Loaded(idx)) => (REFERENCE_LOADED, u64::from(idx)),
            Some(WireObjectRef::Id(id)) => (REFERENCE_ID, id),
        };
        self.out.extend_from_slice(&kind.to_le_bytes());
        self.out.extend_from_slice(&val.to_le_bytes());
    }

    fn put_bytes(&mut self, bytes: &[u8]) {
        self.out
            .extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        self.out.extend_from_slice(bytes);
        let pad = (4usize.wrapping_sub(bytes.len() & 3)) & 3;
        self.out.resize(self.out.len().saturating_add(pad), 0);
    }
}

/// Encode a solid-filled rectangle under a root `LayoutComponent` on loaded artboard 0.
pub fn solid_rect_batch(schema_digest: u64, width: f32, height: f32, argb: u32) -> Vec<u8> {
    const LAYOUT_COMPONENT: u16 = 409;
    const SHAPE: u16 = 3;
    const NODE_X: u16 = 13;
    const NODE_Y: u16 = 14;
    const RECTANGLE: u16 = 7;
    const PARAMETRIC_PATH_WIDTH: u16 = 20;
    const PARAMETRIC_PATH_HEIGHT: u16 = 21;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;

    let mut b = WireCommandBuffer::new(schema_digest);
    b.create(
        1,
        LAYOUT_COMPONENT,
        Some(WireObjectRef::Loaded(0)),
        None,
    )
    .create(2, SHAPE, Some(WireObjectRef::Id(1)), None)
    .set_number(WireObjectRef::Id(2), NODE_X, width * 0.5)
    .set_number(WireObjectRef::Id(2), NODE_Y, height * 0.5)
    .create(3, RECTANGLE, Some(WireObjectRef::Id(2)), None)
    .set_number(WireObjectRef::Id(3), PARAMETRIC_PATH_WIDTH, width)
    .set_number(WireObjectRef::Id(3), PARAMETRIC_PATH_HEIGHT, height)
    .create(4, FILL, Some(WireObjectRef::Id(2)), None)
    .create(5, SOLID_COLOR, Some(WireObjectRef::Id(4)), None)
    .set_color(WireObjectRef::Id(5), SOLID_COLOR_VALUE, argb);
    b.finish()
}
