//! Browser shared objects are owned by the JS SharedArrayBuffer transport.
//! Rust stores only descriptors; no VM pointer crosses into the AudioWorklet.
use super::luau_audio_web::request;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
pub const MAX_SHARED_BYTES: usize = 256 << 20;
pub const DEFAULT_SHARED_BUDGET: usize = 512 << 20;
pub const MAX_SHARED_OBJECTS: usize = 65_536;
pub const PROCESSOR_HOLDS_ERROR: &str = "a processor cannot pass shared objects through rings or snapshots; pass them in Audio.start's argument";
include!("luau_audio_shared_codec.rs");

#[derive(Default)]
struct OwnerState {
    id: Option<Result<Value, String>>,
    closed: bool,
}

struct SharedBudgetInner {
    maximum_bytes: usize,
    parent: Option<super::host_memory_budget::HostMemoryBudget>,
    parent_charged: Mutex<usize>,
    owner: Mutex<OwnerState>,
}

pub struct SharedBudget {
    inner: Arc<SharedBudgetInner>,
}
impl Default for SharedBudget {
    fn default() -> Self {
        Self::new(DEFAULT_SHARED_BUDGET)
    }
}
impl SharedBudgetInner {
    fn current_owner_id(&self) -> Option<Value> {
        self.owner
            .lock()
            .ok()
            .and_then(|guard| guard.id.as_ref().and_then(|res| res.as_ref().ok().cloned()))
    }
    /// Reconcile the parent `HostMemoryBudget` charge against the JS owner's
    /// live backing bytes (`owner.used`), keeping worklet holds charged until
    /// their last reference is released on the JS side.
    fn sync_parent_usage(&self) {
        let Some(parent) = &self.parent else {
            return;
        };
        let Some(owner) = self.current_owner_id() else {
            return;
        };
        let Ok(value) = request(json!({"op":"owner.used","owner":owner})) else {
            return;
        };
        let Some(live_u64) = value.as_u64() else {
            return;
        };
        let Ok(live_bytes) = usize::try_from(live_u64) else {
            return;
        };
        let Ok(mut charged) = self.parent_charged.lock() else {
            return;
        };
        if live_bytes < *charged {
            let delta = charged.saturating_sub(live_bytes);
            parent.refund(delta);
            *charged = live_bytes;
        } else if live_bytes > *charged {
            let delta = live_bytes.saturating_sub(*charged);
            if parent.charge(delta).is_ok() {
                *charged = live_bytes;
            }
        }
    }
    fn charge_parent(&self, bytes: usize) -> Result<(), String> {
        let Some(parent) = &self.parent else {
            return Ok(());
        };
        self.sync_parent_usage();
        parent.charge(bytes).map_err(|error| error.to_string())?;
        let mut charged = self
            .parent_charged
            .lock()
            .map_err(|_| "shared budget lock poisoned")?;
        *charged = charged.saturating_add(bytes);
        Ok(())
    }
    fn refund_parent(&self, bytes: usize) {
        let Some(parent) = &self.parent else {
            return;
        };
        if let Ok(mut charged) = self.parent_charged.lock() {
            let release = bytes.min(*charged);
            *charged = charged.saturating_sub(release);
            parent.refund(release);
        }
    }
    fn owner(&self) -> Result<Value, String> {
        let effective_max = self.parent.as_ref().map_or(self.maximum_bytes, |parent| {
            self.maximum_bytes.min(parent.limit())
        });
        let mut state = self
            .owner
            .lock()
            .map_err(|_| "shared budget lock poisoned")?;
        if state.closed {
            return Err("shared owner has been released".into());
        }
        state
            .id
            .get_or_insert_with(|| {
                request(json!({"op":"owner.create","maximumBytes":effective_max}))
            })
            .clone()
    }
}
impl SharedBudget {
    pub fn new(maximum_bytes: usize) -> Self {
        Self {
            inner: Arc::new(SharedBudgetInner {
                maximum_bytes,
                parent: None,
                parent_charged: Mutex::new(0),
                owner: Mutex::new(OwnerState::default()),
            }),
        }
    }
    pub(super) fn with_parent(
        maximum_bytes: usize,
        parent: super::host_memory_budget::HostMemoryBudget,
    ) -> Self {
        let inner = Arc::new(SharedBudgetInner {
            maximum_bytes,
            parent: Some(parent.clone()),
            parent_charged: Mutex::new(0),
            owner: Mutex::new(OwnerState::default()),
        });
        let weak = Arc::downgrade(&inner);
        parent.add_reconciler(Arc::new(move || {
            if let Some(budget) = weak.upgrade() {
                budget.sync_parent_usage();
            }
        }));
        Self { inner }
    }
    fn sync_parent_usage(&self) {
        self.inner.sync_parent_usage();
    }
    fn charge_parent(&self, bytes: usize) -> Result<(), String> {
        self.inner.charge_parent(bytes)
    }
    fn refund_parent(&self, bytes: usize) {
        self.inner.refund_parent(bytes);
    }
    fn owner(&self) -> Result<Value, String> {
        self.inner.owner()
    }
    pub fn reserve_decode(self: &Arc<Self>, bytes: usize) -> Result<DecodeReservation, String> {
        self.charge_parent(bytes)?;
        let owner = match self.owner() {
            Ok(owner) => owner,
            Err(error) => {
                self.refund_parent(bytes);
                return Err(error);
            }
        };
        if let Err(error) = request(json!({"op":"owner.reserve","owner":owner,"bytes":bytes})) {
            self.refund_parent(bytes);
            return Err(error);
        }
        Ok(DecodeReservation {
            owner,
            bytes,
            budget: Arc::clone(self),
        })
    }
    pub fn close(&self) {
        if let Ok(mut state) = self.inner.owner.lock() {
            if let Some(Ok(id)) = state.id.as_ref() {
                let _ = request(json!({"op":"owner.close","owner":id}));
            }
            state.closed = true;
        }
        self.sync_parent_usage();
    }
}
pub struct DecodeReservation {
    owner: Value,
    bytes: usize,
    budget: Arc<SharedBudget>,
}
impl Drop for DecodeReservation {
    fn drop(&mut self) {
        let _ = request(json!({"op":"owner.refund","owner":self.owner,"bytes":self.bytes}));
        self.budget.refund_parent(self.bytes);
    }
}
struct Handle(Value, Option<Arc<SharedBudget>>);
impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Handle").field(&self.0).finish()
    }
}
impl Handle {
    fn raw(&self, op: u32, bytes: &mut [u8], offset: u32, value: u32) -> Result<usize, String> {
        let owner = self
            .0
            .get("owner")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("invalid shared owner")?;
        let id = self
            .0
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("invalid shared id")?;
        super::luau_audio_web::raw_shared(op, owner, id, bytes, offset, value)
    }
    fn call(&self, op: &str, args: Value) -> Result<Value, String> {
        // Every caller passes an object literal.
        let Value::Object(mut args) = args else {
            return Err("invalid shared request".into());
        };
        args.insert("op".into(), json!(op));
        args.insert("handle".into(), self.0.clone());
        request(Value::Object(args))
    }
    fn number(&self, op: &str) -> usize {
        self.call(op, json!({}))
            .ok()
            .and_then(|value| value.as_u64())
            .unwrap_or(0) as usize
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.call("shared.release", json!({}));
        if let Some(budget) = &self.1 {
            budget.sync_parent_usage();
        }
    }
}
const HEADER_BYTES: usize = 128;

fn backing_charge(kind: &str, capacity: usize) -> Result<usize, String> {
    let payload = if kind == "snapshot" {
        capacity.checked_mul(2).ok_or("invalid shared capacity")?
    } else {
        capacity
    };
    let storage = if kind == "region" {
        let rem = payload % 4;
        if rem == 0 {
            payload
        } else {
            payload
                .checked_add(4usize.saturating_sub(rem))
                .ok_or("invalid shared capacity")?
        }
    } else {
        payload
    };
    HEADER_BYTES
        .checked_add(storage)
        .ok_or_else(|| "invalid shared capacity".into())
}

fn create(
    kind: &str,
    capacity: usize,
    budget: Arc<SharedBudget>,
    bytes: Option<&[u8]>,
) -> Result<Handle, String> {
    let charge = backing_charge(kind, capacity)?;
    budget.charge_parent(charge)?;
    let owner = match budget.owner() {
        Ok(owner) => owner,
        Err(error) => {
            budget.refund_parent(charge);
            return Err(error);
        }
    };
    let mut args = serde_json::Map::new();
    args.insert("op".into(), json!(format!("{kind}.create")));
    args.insert("owner".into(), owner);
    args.insert("capacity".into(), json!(capacity));
    if let Some(bytes) = bytes {
        args.insert("bytes".into(), json!(bytes));
    }
    match request(Value::Object(args)) {
        Ok(descriptor) => Ok(Handle(descriptor, Some(budget))),
        Err(error) => {
            budget.refund_parent(charge);
            Err(error)
        }
    }
}
#[derive(Debug)]
pub struct SharedRing(Handle);
#[derive(Debug)]
pub struct SharedSnapshot(Handle);
#[derive(Debug)]
pub struct SharedBlob(Handle);
#[derive(Debug)]
pub struct SharedRegion(Handle);
fn descriptor(value: &SharedValue) -> Result<Value, String> {
    Ok(match value {
        SharedValue::Ring(v) => v.0.0.clone(),
        SharedValue::Snapshot(v) => v.0.0.clone(),
        SharedValue::Blob(v) => v.0.0.clone(),
        SharedValue::Region(v) => v.0.0.clone(),
        _ => return Err("invalid shared hold".into()),
    })
}
/// Encoded holds remain borrowed until the receiver's transport retains them.
pub(super) fn encode_wire(value: &SharedValue) -> Result<Value, String> {
    let encoded = encode(value)?;
    let holds = encoded
        .holds
        .iter()
        .map(descriptor)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"bytes":encoded.bytes,"holds":holds}))
}
/// Transport has transferred one hold per descriptor to this decoder.
pub(super) fn decode_wire(value: Value) -> Result<SharedValue, String> {
    let bytes: Vec<u8> = serde_json::from_value(value.get("bytes").cloned().unwrap_or_default())
        .map_err(|e| e.to_string())?;
    let descriptors = value
        .get("holds")
        .and_then(serde_json::Value::as_array)
        .ok_or("invalid shared holds")?;
    let mut holds = Vec::new();
    for descriptor in descriptors {
        let kind = descriptor
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or("invalid shared kind")?;
        let handle = Handle(descriptor.clone(), None);
        holds.push(match kind {
            "ring" => SharedValue::Ring(Arc::new(SharedRing(handle))),
            "snapshot" => SharedValue::Snapshot(Arc::new(SharedSnapshot(handle))),
            "blob" => SharedValue::Blob(Arc::new(SharedBlob(handle))),
            "region" => SharedValue::Region(Arc::new(SharedRegion(handle))),
            _ => return Err("invalid shared kind".into()),
        });
    }
    decode(&bytes, &holds)
}
fn truth(value: Value) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| "invalid shared boolean response".into())
}
impl SharedRing {
    pub fn new(capacity: usize) -> Result<Self, String> {
        Self::with_budget(capacity, Arc::new(SharedBudget::default()))
    }
    pub fn with_budget(capacity: usize, budget: Arc<SharedBudget>) -> Result<Self, String> {
        Ok(Self(create("ring", capacity, budget, None)?))
    }
    pub fn capacity(&self) -> usize {
        self.0.number("capacity")
    }
    pub fn used(&self) -> usize {
        self.0.number("ring.used")
    }
    pub fn references(this: &Arc<Self>) -> usize {
        this.0
            .raw(5, &mut [], 0, 0)
            .unwrap_or(0)
            .saturating_add(Arc::strong_count(this).saturating_sub(1))
    }
    pub fn read_record(&self, out: &mut [u8]) -> Result<usize, String> {
        self.0.raw(1, out, 0, 0)
    }
    pub fn write_record(&self, bytes: &[u8]) -> Result<bool, String> {
        // Producer only; its reusable PCM chunk is copied without callback work.
        let mut owned = bytes.to_vec();
        self.0.raw(2, &mut owned, 0, 0).map(|n| n != 0)
    }
    pub fn send(&self, value: SharedValue) -> Result<bool, String> {
        truth(
            self.0
                .call("ring.send", json!({"encoded":encode_wire(&value)?}))?,
        )
    }
    pub fn send_from_processor(&self, value: SharedValue) -> Result<bool, String> {
        if value.contains_handles() {
            return Err(PROCESSOR_HOLDS_ERROR.into());
        }
        truth(self.0.call(
            "ring.send",
            json!({"encoded":encode_wire(&value)?,"processor":true}),
        )?)
    }
    pub fn try_receive(&self) -> Result<Option<SharedValue>, String> {
        let value = self.0.call("ring.receive", json!({}))?;
        if value.is_null() {
            Ok(None)
        } else {
            decode_wire(value).map(Some)
        }
    }
    #[cfg(test)]
    pub fn receive(&self) -> Option<SharedValue> {
        self.try_receive().expect("shared transport invariant")
    }
    pub fn receive_for_processor(&self) -> Result<Option<SharedValue>, String> {
        let value = self.0.call("ring.receive", json!({"processor":true}))?;
        if value.is_null() {
            Ok(None)
        } else {
            decode_wire(value).map(Some)
        }
    }
}
impl SharedSnapshot {
    pub fn new(capacity: usize) -> Result<Self, String> {
        Self::with_budget(capacity, Arc::new(SharedBudget::default()))
    }
    pub fn with_budget(capacity: usize, budget: Arc<SharedBudget>) -> Result<Self, String> {
        Ok(Self(create("snapshot", capacity, budget, None)?))
    }
    pub fn capacity(&self) -> usize {
        self.0.number("capacity")
    }
    pub fn seq(&self) -> u64 {
        self.0
            .call("snapshot.seq", json!({}))
            .ok()
            .and_then(|v| v.as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(0)
    }
    pub fn publish(&self, value: SharedValue) -> Result<bool, String> {
        truth(
            self.0
                .call("snapshot.publish", json!({"encoded":encode_wire(&value)?}))?,
        )
    }
    pub fn publish_from_processor(&self, value: SharedValue) -> Result<bool, String> {
        if value.contains_handles() {
            return Err(PROCESSOR_HOLDS_ERROR.into());
        }
        truth(self.0.call(
            "snapshot.publish",
            json!({"encoded":encode_wire(&value)?,"processor":true}),
        )?)
    }
    fn read(&self, processor: bool) -> Result<Option<(u64, SharedValue)>, String> {
        let value = self
            .0
            .call("snapshot.read", json!({"processor":processor}))?;
        if value.is_null() {
            return Ok(None);
        }
        let sequence = value
            .get("sequence")
            .and_then(serde_json::Value::as_str)
            .ok_or("invalid shared sequence")?
            .parse::<u64>()
            .map_err(|e| e.to_string())?;
        Ok(Some((
            sequence,
            decode_wire(value.get("encoded").cloned().unwrap_or_default())?,
        )))
    }
    pub fn try_latest(&self) -> Result<Option<(u64, SharedValue)>, String> {
        self.read(false)
    }
    #[cfg(test)]
    pub fn latest(&self) -> Option<(u64, SharedValue)> {
        self.try_latest().expect("shared transport invariant")
    }
    pub fn latest_for_processor(&self) -> Result<Option<(u64, SharedValue)>, String> {
        self.read(true)
    }
}
impl SharedBlob {
    pub fn with_budget(bytes: &[u8], budget: Arc<SharedBudget>) -> Result<Self, String> {
        Ok(Self(create("blob", bytes.len(), budget, Some(bytes))?))
    }
    pub fn size(&self) -> usize {
        self.0.number("size")
    }
    pub fn read(&self, offset: usize, out: &mut [u8]) -> usize {
        let Ok(value) = self
            .0
            .call("blob.read", json!({"offset":offset,"length":out.len()}))
        else {
            return 0;
        };
        let Ok(bytes) = serde_json::from_value::<Vec<u8>>(value) else {
            return 0;
        };
        let mut count = 0usize;
        for (byte, value) in out.iter_mut().zip(&bytes) {
            *byte = *value;
            count = count.saturating_add(1);
        }
        count
    }
}
impl SharedRegion {
    pub fn with_budget(size: usize, budget: Arc<SharedBudget>) -> Result<Self, String> {
        Ok(Self(create("region", size, budget, None)?))
    }
    pub fn size(&self) -> usize {
        self.0.number("size")
    }
    pub fn poisoned(&self) -> bool {
        self.0
            .call("region.poisoned", json!({}))
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }
    fn atomic(&self, op: &str, args: Value) -> Result<u32, String> {
        self.0
            .call(op, args)?
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| "invalid shared word".into())
    }
    pub fn atomic_load(&self, offset: usize) -> Result<u32, String> {
        self.0
            .raw(
                3,
                &mut [],
                u32::try_from(offset).map_err(|_| "invalid offset")?,
                0,
            )
            .map(|n| n as u32)
    }
    pub fn atomic_store(&self, offset: usize, value: u32) -> Result<u32, String> {
        self.atomic("region.store", json!({"offset":offset,"value":value}))
    }
    pub fn atomic_add(&self, offset: usize, value: u32) -> Result<u32, String> {
        self.0
            .raw(
                4,
                &mut [],
                u32::try_from(offset).map_err(|_| "invalid offset")?,
                value,
            )
            .map(|n| n as u32)
    }
    pub fn atomic_cas(&self, offset: usize, expected: u32, desired: u32) -> Result<u32, String> {
        self.atomic(
            "region.cas",
            json!({"offset":offset,"expected":expected,"desired":desired}),
        )
    }
    pub fn try_lock(
        self: &Arc<Self>,
        timeout: std::time::Duration,
    ) -> Result<Option<RegionGuard>, String> {
        Ok(
            if truth(self.0.call(
                "region.lock",
                json!({"timeoutMs":timeout.as_secs_f64()*1000.0}),
            )?)? {
                Some(RegionGuard {
                    region: self.clone(),
                    poison: std::cell::Cell::new(false),
                })
            } else {
                None
            },
        )
    }
}
pub struct RegionGuard {
    region: Arc<SharedRegion>,
    poison: std::cell::Cell<bool>,
}
impl RegionGuard {
    pub fn poison(&self) {
        self.poison.set(true);
    }
    pub fn read(&self, offset: usize, out: &mut [u8]) -> Result<(), String> {
        let bytes: Vec<u8> = serde_json::from_value(
            self.region
                .0
                .call("region.read", json!({"offset":offset,"length":out.len()}))?,
        )
        .map_err(|e| e.to_string())?;
        if bytes.len() != out.len() {
            return Err("invalid region read length".into());
        }
        for (byte, value) in out.iter_mut().zip(bytes) {
            *byte = value;
        }
        Ok(())
    }
    pub fn write(&self, offset: usize, bytes: &[u8]) -> Result<(), String> {
        self.region
            .0
            .call("region.write", json!({"offset":offset,"bytes":bytes}))?;
        Ok(())
    }
}
impl Drop for RegionGuard {
    fn drop(&mut self) {
        let _ = self
            .region
            .0
            .call("region.unlock", json!({"poison":self.poison.get()}));
    }
}
