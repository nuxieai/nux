//! renderer/ore/cmd/ore_command_buffer.hpp at e949498e.
#![allow(non_snake_case)]
use super::{
    ore_commands::{CommandType, DestroyResourcePOD, isRenderPassCommand, ore_payload_size_of},
    ore_handle::{INVALID_HANDLE, ResourceHandle},
    ore_resource_commands::{BlobRef, NO_BLOB},
};
use crate::cmd::{
    command_stream::{CommandByteStream, CommandReader, WirePod},
    id_allocator::IdAllocator,
    recording_thread::RecordingThread,
};
use crate::gpu_resource::AnyResourceHandle;
use std::{
    any::Any,
    cell::RefCell,
    collections::HashMap,
    ops::{Deref, DerefMut},
    rc::Rc,
    sync::{Arc, Mutex, Weak},
};

pub type SharedOreCommandBuffer = Rc<RefCell<OreCommandBuffer>>;
pub type SharedIdAllocator = Arc<Mutex<IdAllocator>>;
pub type DestroyQueue = Arc<Mutex<Vec<PendingDestroy>>>;
pub type OreCommandReader<'a> = CommandReader<'a>;
pub struct PendingDestroy {
    pub handle: ResourceHandle,
    pub generation: u32,
    pub allocator: Option<Weak<Mutex<IdAllocator>>>,
}

#[derive(Default)]
pub struct OreCommandBuffer {
    bytes: CommandByteStream,
    recordingThread: RecordingThread,
    pendingDestroys: DestroyQueue,
    /// Byte length of the pure-destroy prefix emitted by `drainDestroysAtReset`
    /// that has not yet been copied out by `takeResetDestroysPrefix`.
    resetDestroysEnd: usize,
    /// True once any command other than `destroyResource` has been recorded
    /// since the last `reset()`.
    hasNonDestroyCommands: bool,
    keepAlive: Vec<AnyResourceHandle>,
    /// Opaque owners kept beside what the recording captured, keyed by
    /// address so each is kept once, dropped by `reset`. The recorder never
    /// looks inside them.
    ownerIndex: HashMap<u64, u32>,
    owners: Vec<Rc<dyn Any>>,
    resourceIds: HashMap<u64, ResourceHandle>,
    pub realHandleProvider: Option<Box<dyn FnMut(&AnyResourceHandle) -> ResourceHandle>>,
}
impl Deref for OreCommandBuffer {
    type Target = CommandByteStream;
    fn deref(&self) -> &Self::Target {
        &self.bytes
    }
}
impl DerefMut for OreCommandBuffer {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.bytes
    }
}
impl OreCommandBuffer {
    pub fn bindRecordingThread(&mut self) {
        self.recordingThread.bind();
    }
    pub fn recorderIdentity(&self) -> usize {
        Arc::as_ptr(&self.pendingDestroys) as usize
    }
    pub fn destroyQueue(&self) -> Weak<Mutex<Vec<PendingDestroy>>> {
        Arc::downgrade(&self.pendingDestroys)
    }
    pub fn capture(&mut self, resource: Option<&AnyResourceHandle>) -> ResourceHandle {
        let Some(resource) = resource else {
            return INVALID_HANDLE;
        };
        self.recordingThread.check();
        if let Some(provider) = &mut self.realHandleProvider {
            return provider(resource);
        }
        let identity = resource.allocation_identity() as u64;
        if let Some(handle) = self.resourceIds.get(&identity) {
            return *handle;
        }
        let handle = self.keepAlive.len() as ResourceHandle;
        self.keepAlive.push(resource.clone());
        self.resourceIds.insert(identity, handle);
        handle
    }
    pub fn append<P: WirePod>(&mut self, command: CommandType, pod: &P) {
        self.recordingThread.check();
        self.appendUnchecked(command, pod);
    }
    fn appendUnchecked<P: WirePod>(&mut self, command: CommandType, pod: &P) {
        if command != CommandType::destroyResource {
            self.hasNonDestroyCommands = true;
        }
        self.bytes.write(&command);
        self.bytes.write(pod);
    }
    pub fn appendOpcode(&mut self, command: CommandType) {
        self.recordingThread.check();
        if command != CommandType::destroyResource {
            self.hasNonDestroyCommands = true;
        }
        self.bytes.write(&command);
    }
    pub fn appendPayload<P: WirePod>(&mut self, pod: &P) {
        self.recordingThread.check();
        self.hasNonDestroyCommands = true;
        self.bytes.write(pod);
    }
    pub fn hasNonDestroyCommands(&self) -> bool {
        self.hasNonDestroyCommands
    }
    pub fn appendBlobRef(&mut self, data: Option<&[u8]>, size: u32, absent: bool) -> BlobRef {
        if absent {
            return NO_BLOB;
        }
        let data = data.unwrap_or(&[]);
        assert!(
            size as usize <= data.len(),
            "blob source is shorter than its recorded size"
        );
        BlobRef {
            offset: self.bytes.append_blob(&data[..size as usize]),
            size,
            pad: 0,
        }
    }
    pub fn appendStringRef(&mut self, value: Option<&str>) -> BlobRef {
        let Some(value) = value else {
            return NO_BLOB;
        };
        // C++ strlen ends at the first NUL and records its terminator.
        let prefix = value.as_bytes().split(|byte| *byte == 0).next().unwrap();
        let mut bytes = Vec::with_capacity(prefix.len() + 1);
        bytes.extend_from_slice(prefix);
        bytes.push(0);
        self.appendBlobRef(Some(&bytes), bytes.len() as u32, false)
    }
    pub fn queueDestroy(&self, pending: PendingDestroy) {
        self.pendingDestroys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(pending);
    }
    pub fn drainDestroys(&mut self) {
        let pending = std::mem::take(
            &mut *self
                .pendingDestroys
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for pending in pending {
            self.appendUnchecked(
                CommandType::destroyResource,
                &DestroyResourcePOD {
                    handle: pending.handle,
                    generation: pending.generation,
                },
            );
            if let Some(allocator) = pending.allocator.and_then(|allocator| allocator.upgrade()) {
                allocator
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .release(pending.handle, pending.generation);
            }
        }
    }
    pub fn drainDestroysAtReset(&mut self) {
        debug_assert!(self.bytes.command_bytes().is_empty());
        self.drainDestroys();
        self.resetDestroysEnd = self.bytes.command_bytes().len();
    }
    pub fn takeResetDestroysPrefix(&mut self) -> Vec<u8> {
        let end = self
            .resetDestroysEnd
            .min(self.bytes.command_bytes().len());
        self.resetDestroysEnd = 0;
        if end == 0 {
            return Vec::new();
        }
        self.bytes
            .command_bytes()
            .get(..end)
            .map_or_else(Vec::new, <[u8]>::to_vec)
    }
    pub fn takeAllDestroysAndClear(&mut self) -> Vec<u8> {
        debug_assert!(!self.hasNonDestroyCommands);
        self.drainDestroys();
        let bytes = self.bytes.command_bytes().to_vec();
        self.bytes.clear_bytes();
        self.resetDestroysEnd = 0;
        bytes
    }
    pub fn hoistNestedRenderPass(&mut self, outerBegin: usize, innerBegin: usize) -> usize {
        self.recordingThread.check();
        assert!(outerBegin < innerBegin && innerBegin <= self.command_bytes().len());
        self.resetDestroysEnd = self.resetDestroysEnd.min(outerBegin);
        let mut kept = Vec::new();
        let mut outer = Vec::new();
        let mut depth = -1;
        let mut pos = outerBegin;
        while pos < innerBegin {
            let command = CommandType::decode(&self.command_bytes()[pos..pos + CommandType::SIZE]);
            let size = CommandType::SIZE + ore_payload_size_of(command);
            let mut own = false;
            if isRenderPassCommand(command) {
                if command == CommandType::beginRenderPass {
                    depth += 1;
                }
                own = depth == 0;
                if command == CommandType::finish {
                    depth -= 1;
                }
            }
            (if own { &mut outer } else { &mut kept })
                .extend_from_slice(&self.command_bytes()[pos..pos + size]);
            pos += size;
        }
        assert_eq!(pos, innerBegin);
        let nested = self.command_bytes()[innerBegin..].to_vec();
        self.bytes.truncate_commands(outerBegin);
        self.bytes.write_raw(&kept);
        self.bytes.write_raw(&nested);
        self.bytes.write_raw(&outer);
        outerBegin + kept.len() + nested.len()
    }
    pub fn reset(&mut self) {
        self.recordingThread.check();
        self.bytes.clear_bytes();
        self.resetDestroysEnd = 0;
        self.hasNonDestroyCommands = false;
        self.keepAlive.clear();
        self.ownerIndex.clear();
        self.owners.clear();
        self.resourceIds.clear();
    }
    /// Keeps `owner` alive until the next `reset`, beside the handles and
    /// blob copies this recording holds until then. A caller whose memory
    /// lives in the recording hands its owner here so the owner is dropped
    /// with the copy, not before. Keeping the same owner again is a no-op.
    pub fn keep(&mut self, owner: Rc<dyn Any>) {
        self.recordingThread.check();
        // The address identifies the owner while the map holds it.
        let key = Rc::as_ptr(&owner).cast::<()>() as usize as u64;
        if !self.ownerIndex.contains_key(&key) {
            let slot = self.owners.len() as u32;
            self.owners.push(owner);
            self.ownerIndex.insert(key, slot);
        }
    }
    pub fn keptOwners(&self) -> usize {
        self.owners.len()
    }
    pub fn keepAlive(&self) -> &[AnyResourceHandle] {
        &self.keepAlive
    }
}
