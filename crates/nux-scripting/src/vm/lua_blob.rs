//! Direct port of pinned `src/lua/renderer/lua_blob.cpp`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, Value};
use nux_runtime::RuntimeBlobAsset;

use super::userdata_tags::{self, borrow_tagged, check_tagged_userdata};

struct BlobTagInstalled;

fn ensure_blob_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<BlobTagInstalled>().is_some() {
        return Ok(());
    }
    let mt = vm.create_table()?;
    let index_fn = userdata_tags::create_guarded_host_function(vm, "Blob.__index", blob_index)?;
    mt.raw_set(vm, "__index", index_fn)?;
    mt.set_readonly(vm, true)?;
    userdata_tags::install_builtin_tag_metatable(vm, userdata_tags::BLOB, &mt)?;
    vm.register_direct_fields::<ScriptedBlob>(
        userdata_tags::BLOB,
        &[("size", |blob| blob.0.bytes().len() as f64)],
    )?;
    vm.set_app_data(BlobTagInstalled);
    Ok(())
}

pub(super) fn create_scripted_blob(lua: &Lua, asset: Arc<RuntimeBlobAsset>) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_blob_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(ScriptedBlob::from_asset(asset), userdata_tags::BLOB)
}

#[derive(Debug)]
struct ScriptedBlobData {
    name: String,
    asset: Arc<RuntimeBlobAsset>,
}

#[derive(Debug, Clone)]
/// A blob. One a script's value was copied into keeps the charge for its
/// bytes itself (`RuntimeBlobAsset::host_owner`).
pub(super) struct ScriptedBlob(Arc<RuntimeBlobAsset>);

impl ScriptedBlob {
    pub(super) fn from_asset(asset: Arc<RuntimeBlobAsset>) -> Self {
        Self(asset)
    }
}

fn blob_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_tagged_userdata::<ScriptedBlob>(ctx, 1, userdata_tags::BLOB, "Blob")?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"size".len())? else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let asset = Arc::clone(&borrow_tagged(&cell, "Blob")?.0);
    match key_bytes.as_slice() {
        b"size" => {
            ctx.push(asset.bytes().len() as f64)?;
            Ok(1)
        }
        b"name" => {
            let name = ctx.create_string(asset.name().as_bytes())?;
            ctx.push(name)?;
            Ok(1)
        }
        b"data" => {
            let bytes = asset.bytes();
            if bytes.is_empty() {
                ctx.push(vm::Value::Nil)?;
            } else {
                let buf = ctx.create_buffer_from(bytes)?;
                ctx.push(buf)?;
            }
            Ok(1)
        }
        _ => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

/// File-owned BlobAsset values visible to `Context:blob`.
///
/// Values are retained independently of the VM stack, matching C++'s
/// `ScriptedBlob::asset` reference-counted FileAsset owner.
#[derive(Clone, Default)]
pub(super) struct ScriptedBlobAssets {
    // File order is significant: equal-rank matches keep the first authored
    // asset, exactly like C++'s linear `file->assets()` scan.
    assets: Rc<RefCell<Vec<Rc<ScriptedBlobData>>>>,
}

impl ScriptedBlobAssets {
    pub(super) fn install(lua: &Lua) -> Self {
        let assets = Self::default();
        lua.set_app_data(assets.clone());
        assets
    }

    pub(super) fn register(&self, name: &str, short_name: &str, bytes: &[u8]) -> Result<()> {
        crate::SafeRefCell::safe_borrow_mut(&self.assets)?.push(Rc::new(ScriptedBlobData {
            name: name.to_owned(),
            asset: Arc::new(RuntimeBlobAsset::new(short_name, Arc::from(bytes))),
        }));
        Ok(())
    }

    pub(super) fn lookup(lua: &Lua, name: &str) -> Result<Value> {
        let Some(assets) = lua.app_data_ref::<Self>().map(|assets| assets.clone()) else {
            return Ok(Value::Nil);
        };
        let reference = ScopedAssetReference::new(lua, name);
        let mut best_rank = 0;
        let mut asset = None;
        for candidate in crate::SafeRefCell::safe_borrow(&assets.assets)?.iter() {
            let rank = reference.rank(&candidate.name, candidate.asset.name());
            if rank > best_rank && !candidate.asset.bytes().is_empty() {
                best_rank = rank;
                asset = Some(Arc::clone(&candidate.asset));
            }
        }
        match asset {
            // Pinned Context:blob deliberately rejects zero-byte BlobAssets.
            Some(asset) => create_scripted_blob(lua, asset).map(Value::UserData),
            _ => Ok(Value::Nil),
        }
    }
}

pub(crate) struct ScopedAssetReference {
    label: String,
    path: String,
    scope_prefix: String,
    bare: String,
}

impl ScopedAssetReference {
    pub(crate) fn new(lua: &Lua, reference: &str) -> Self {
        if let Some(rest) = reference.strip_prefix("lib:")
            && let Some((label, path)) = rest.split_once('/')
        {
            return Self {
                label: label.to_owned(),
                path: path.to_owned(),
                scope_prefix: String::new(),
                bare: String::new(),
            };
        }
        let scope_prefix = super::caller_chunk_source(lua)
            .and_then(|chunkname| {
                let slash = chunkname.find('/')?;
                let first = chunkname.get(..slash)?;
                first
                    .find('@')
                    .filter(|at| *at > 0)
                    .map(|_| first.to_owned())
            })
            .unwrap_or_default();
        Self {
            label: String::new(),
            path: String::new(),
            scope_prefix,
            bare: reference.to_owned(),
        }
    }

    pub(crate) fn rank(&self, registered_name: &str, short_name: &str) -> u8 {
        if !self.label.is_empty() {
            return u8::from(self.matches_library(registered_name));
        }
        if let Some(relative) = registered_name
            .strip_prefix(&self.scope_prefix)
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|_| !self.scope_prefix.is_empty())
        {
            return if relative == self.bare || short_name == self.bare {
                2
            } else {
                0
            };
        }
        let first_segment = registered_name.split('/').next().unwrap_or(registered_name);
        if first_segment.find('@').is_some_and(|at| at > 0) {
            return 0;
        }
        u8::from(registered_name == self.bare || short_name == self.bare)
    }

    fn matches_library(&self, registered_name: &str) -> bool {
        let Some(mut rest) = registered_name.strip_prefix(&self.label) else {
            return false;
        };
        if let Some(after_hash) = rest.strip_prefix('#') {
            let digits = after_hash.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return false;
            }
            rest = &after_hash[digits..];
        }
        let Some(after_at) = rest.strip_prefix('@') else {
            return false;
        };
        let digits = after_at.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && after_at[digits..].strip_prefix('/') == Some(self.path.as_str())
    }
}

#[cfg(test)]
mod upstream_scope_tests {
    use super::*;

    #[test]
    fn scoped_asset_reference_matching_direct_port() {
        let lua = Lua::new();

        let bare = ScopedAssetReference::new(&lua, "lit");
        assert_eq!(bare.rank("lit", "lit"), 1);
        assert_eq!(bare.rank("shaders/lit", "lit"), 1);
        assert_eq!(bare.rank("draco@1531/lit", "lit"), 0);
        assert_eq!(bare.rank("draco@1531/other", "other"), 0);

        let library = ScopedAssetReference::new(&lua, "lib:draco/lit");
        assert_eq!(library.rank("draco@1531/lit", "lit"), 1);
        assert_eq!(library.rank("draco#9@2/lit", "lit"), 1);
        assert_eq!(library.rank("draco@1531/other", "other"), 0);
        assert_eq!(library.rank("other@3/lit", "lit"), 0);
        assert_eq!(library.rank("lit", "lit"), 0);
        assert_eq!(library.rank("dracoish@3/lit", "lit"), 0);
    }
}
