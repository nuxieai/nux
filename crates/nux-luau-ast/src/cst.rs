//! Concrete Syntax Tree (CST) arena, node enum, and parser recording helpers.
//!
//! Replaces the legacy C++ raw-pointer `DenseHashMap<*mut AstNode, *mut CstNode>`,
//! bump-allocator `Cst*` structs, and manual `cst_node_as` RTTI downcasts with a
//! fully safe, owned [`CstArena`] / [`CstNodeMap`] and typed [`CstNode`] enum.
//!
//! All [`Parser`] recording helpers are marked `#[inline(never)]` so recursive
//! parser methods (`parse_expr`, `parse_stat`, `parse_type`, `parse_function_body`)
//! never spill [`CstNode`] enum temporaries onto their debug stack frames.

use crate::arena::{
    AttrId, BlockId, ExprId, FuncId, GenericTypeId, GenericTypePackId, StatId, TypeId, TypePackId,
};
pub use crate::enums::quote_style_cst::QuoteStyle;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{
    ScratchBinding, ScratchCstAttrList, ScratchCstItem, ScratchCstTableTypeProps, ScratchMark,
    ScratchPosition, ScratchPosition2, ScratchRange, ScratchString2,
};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::num::NonZeroU32;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_table::DenseDefault;

/// Crate-internal compact non-zero handle indexing a [`CstNode`] inside a
/// [`CstArena`].
///
/// Kept `pub(crate)` so external callers cannot pass foreign or stale IDs
/// across parses or after [`CstNodeMap::clear`]. `Option<CstId>` is 4 bytes
/// via `NonZeroU32` niche optimization, keeping recursive parser frames small.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CstId(NonZeroU32);

impl CstId {
    #[inline]
    fn from_index(index: usize) -> Option<Self> {
        let one_based = index.checked_add(1)?;
        let raw = u32::try_from(one_based).ok()?;
        NonZeroU32::new(raw).map(Self)
    }

    /// Zero-based index into the owning [`CstArena`].
    #[inline]
    pub(crate) fn index(self) -> usize {
        (self.0.get() as usize).saturating_sub(1)
    }
}

/// Crate-internal compact `Copy` handle for a pending [`CstTypeInstantiation`]
/// held on [`Parser`] between `parse_type_instantiation_expr` and the enclosing
/// call/instantiation node builder.
///
/// Being `Copy` and 4 bytes (zero `Drop` glue) keeps recursive method-call and
/// explicit-type-instantiation parser frames small on 2 MiB debug stacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CstInstantiationSlot(NonZeroU32);

impl CstInstantiationSlot {
    #[inline]
    fn from_index(index: usize) -> Option<Self> {
        let one_based = index.checked_add(1)?;
        let raw = u32::try_from(one_based).ok()?;
        NonZeroU32::new(raw).map(Self)
    }

    #[inline]
    fn index(self) -> usize {
        (self.0.get() as usize).saturating_sub(1)
    }
}

/// Crate-internal compact `Copy` handle for a pending [`CstExprFunction`] held
/// on [`Parser`] while parsing a function body.
///
/// Keeping unfinished function metadata out of [`CstNodeMap`] until
/// `finish_cst_expr_function` guarantees that fatal parse aborts never leave
/// orphaned placeholder entries inside the returned [`CstArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CstFunctionSlot(NonZeroU32);

impl CstFunctionSlot {
    #[inline]
    fn from_index(index: usize) -> Option<Self> {
        let one_based = index.checked_add(1)?;
        let raw = u32::try_from(one_based).ok()?;
        NonZeroU32::new(raw).map(Self)
    }

    #[inline]
    fn index(self) -> usize {
        (self.0.get() as usize).saturating_sub(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct CstSlot(Option<CstId>);

impl DenseDefault for CstSlot {
    #[inline]
    fn dense_default() -> Self {
        Self(None)
    }
}

/// Owning arena storing Concrete Syntax Tree nodes produced during a parse.
#[derive(Debug, Clone, Default)]
pub struct CstArena {
    nodes: Vec<CstNode>,
}

impl CstArena {
    #[inline]
    pub(crate) fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    #[inline]
    pub(crate) fn get(&self, id: CstId) -> Option<&CstNode> {
        self.nodes.get(id.index())
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: CstId) -> Option<&mut CstNode> {
        self.nodes.get_mut(id.index())
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
    }

    #[inline]
    pub fn as_slice(&self) -> &[CstNode] {
        &self.nodes
    }
}

/// Key identifying a mapped CST entry in [`CstNodeMap`].
///
/// Every CST entry is keyed by its typed arena handle with zero raw pointers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CstNodeKey {
    Expr(ExprId),
    Func(FuncId),
    Attr(AttrId),
    Stat(StatId),
    Block(BlockId),
    Type(TypeId),
    TypePack(TypePackId),
    GenericType(GenericTypeId),
    GenericTypePack(GenericTypePackId),
}

/// Safe mapping from parsed AST arena handles to their owning [`CstNode`]s.
///
/// Owns all CST payloads in an internal [`CstArena`] and indexes every node
/// family by its typed handle via `DenseHashMap`, with zero raw pointers or
/// RTTI casts.
#[derive(Debug, Clone)]
pub struct CstNodeMap {
    arena: CstArena,
    expr_index: DenseHashMap<ExprId, CstSlot>,
    func_index: DenseHashMap<FuncId, CstSlot>,
    attr_index: DenseHashMap<AttrId, CstSlot>,
    stat_index: DenseHashMap<StatId, CstSlot>,
    block_index: DenseHashMap<BlockId, CstSlot>,
    type_index: DenseHashMap<TypeId, CstSlot>,
    type_pack_index: DenseHashMap<TypePackId, CstSlot>,
    generic_type_index: DenseHashMap<GenericTypeId, CstSlot>,
    generic_type_pack_index: DenseHashMap<GenericTypePackId, CstSlot>,
}

impl Default for CstNodeMap {
    fn default() -> Self {
        Self::new()
    }
}

impl CstNodeMap {
    pub fn new() -> Self {
        Self {
            arena: CstArena::new(),
            expr_index: DenseHashMap::new(ExprId::NONE),
            func_index: DenseHashMap::new(FuncId::NONE),
            attr_index: DenseHashMap::new(AttrId::NONE),
            stat_index: DenseHashMap::new(StatId::NONE),
            block_index: DenseHashMap::new(BlockId::NONE),
            type_index: DenseHashMap::new(TypeId::NONE),
            type_pack_index: DenseHashMap::new(TypePackId::NONE),
            generic_type_index: DenseHashMap::new(GenericTypeId::NONE),
            generic_type_pack_index: DenseHashMap::new(GenericTypePackId::NONE),
        }
    }

    #[inline(never)]
    fn try_insert_in_map<'a, K: Copy + Eq + core::hash::Hash>(
        arena: &'a mut CstArena,
        map: &mut DenseHashMap<K, CstSlot>,
        key: K,
        node: CstNode,
    ) -> Option<(&'a mut CstNode, bool)> {
        let next_id = CstId::from_index(arena.len())?;
        let (slot, fresh) = map.try_insert(key, CstSlot(Some(next_id)))?;
        if fresh {
            arena.nodes.push(node);
            return arena.get_mut(next_id).map(|inserted| (inserted, true));
        }
        let existing_id = slot.0?;
        arena.get_mut(existing_id).map(|existing| (existing, false))
    }

    /// Inserts `node` for `key` if `key` is valid (`ExprId::is_some`) and not
    /// already mapped, using a single hash-table probe.
    ///
    /// Preserves `DenseHashMap::try_insert` semantics: an existing entry keeps
    /// its value without appending to the arena and returns
    /// `Some((existing, false))`.
    #[inline(never)]
    pub fn try_insert_expr(&mut self, key: ExprId, node: CstNode) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.expr_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`FuncId::is_some`) and not
    /// already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_func(&mut self, key: FuncId, node: CstNode) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.func_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`AttrId::is_some`) and not
    /// already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_attr(&mut self, key: AttrId, node: CstNode) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.attr_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`StatId::is_some`) and not
    /// already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_stat(&mut self, key: StatId, node: CstNode) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.stat_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`BlockId::is_some`) and not
    /// already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_block(
        &mut self,
        key: BlockId,
        node: CstNode,
    ) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.block_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`TypeId::is_some`) and not
    /// already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_type(&mut self, key: TypeId, node: CstNode) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.type_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`TypePackId::is_some`) and
    /// not already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_type_pack(
        &mut self,
        key: TypePackId,
        node: CstNode,
    ) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.type_pack_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`GenericTypeId::is_some`)
    /// and not already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_generic_type(
        &mut self,
        key: GenericTypeId,
        node: CstNode,
    ) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(&mut self.arena, &mut self.generic_type_index, key, node)
    }

    /// Inserts `node` for `key` if `key` is valid (`GenericTypePackId::is_some`)
    /// and not already mapped, using a single hash-table probe.
    #[inline(never)]
    pub fn try_insert_generic_type_pack(
        &mut self,
        key: GenericTypePackId,
        node: CstNode,
    ) -> Option<(&mut CstNode, bool)> {
        if key.is_none() {
            return None;
        }
        Self::try_insert_in_map(
            &mut self.arena,
            &mut self.generic_type_pack_index,
            key,
            node,
        )
    }

    #[inline]
    fn find_expr_id(&self, key: ExprId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.expr_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_func_id(&self, key: FuncId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.func_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_attr_id(&self, key: AttrId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.attr_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_stat_id(&self, key: StatId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.stat_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_block_id(&self, key: BlockId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.block_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_type_id(&self, key: TypeId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.type_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_type_pack_id(&self, key: TypePackId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.type_pack_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_generic_type_id(&self, key: GenericTypeId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.generic_type_index.find(&key).and_then(|slot| slot.0)
    }

    #[inline]
    fn find_generic_type_pack_id(&self, key: GenericTypePackId) -> Option<CstId> {
        if key.is_none() {
            return None;
        }
        self.generic_type_pack_index
            .find(&key)
            .and_then(|slot| slot.0)
    }

    #[inline]
    pub fn find_expr(&self, key: ExprId) -> Option<&CstNode> {
        let id = self.find_expr_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_expr_mut(&mut self, key: ExprId) -> Option<&mut CstNode> {
        let id = self.find_expr_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_func(&self, key: FuncId) -> Option<&CstNode> {
        let id = self.find_func_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_func_mut(&mut self, key: FuncId) -> Option<&mut CstNode> {
        let id = self.find_func_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_attr(&self, key: AttrId) -> Option<&CstNode> {
        let id = self.find_attr_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_attr_mut(&mut self, key: AttrId) -> Option<&mut CstNode> {
        let id = self.find_attr_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_stat(&self, key: StatId) -> Option<&CstNode> {
        let id = self.find_stat_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_stat_mut(&mut self, key: StatId) -> Option<&mut CstNode> {
        let id = self.find_stat_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_block(&self, key: BlockId) -> Option<&CstNode> {
        let id = self.find_block_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_block_mut(&mut self, key: BlockId) -> Option<&mut CstNode> {
        let id = self.find_block_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_type(&self, key: TypeId) -> Option<&CstNode> {
        let id = self.find_type_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_type_mut(&mut self, key: TypeId) -> Option<&mut CstNode> {
        let id = self.find_type_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_type_pack(&self, key: TypePackId) -> Option<&CstNode> {
        let id = self.find_type_pack_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_type_pack_mut(&mut self, key: TypePackId) -> Option<&mut CstNode> {
        let id = self.find_type_pack_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_generic_type(&self, key: GenericTypeId) -> Option<&CstNode> {
        let id = self.find_generic_type_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_generic_type_mut(&mut self, key: GenericTypeId) -> Option<&mut CstNode> {
        let id = self.find_generic_type_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn find_generic_type_pack(&self, key: GenericTypePackId) -> Option<&CstNode> {
        let id = self.find_generic_type_pack_id(key)?;
        self.arena.get(id)
    }

    #[inline]
    pub fn find_generic_type_pack_mut(&mut self, key: GenericTypePackId) -> Option<&mut CstNode> {
        let id = self.find_generic_type_pack_id(key)?;
        self.arena.get_mut(id)
    }

    #[inline]
    pub fn contains_expr(&self, key: ExprId) -> bool {
        self.find_expr_id(key).is_some()
    }

    #[inline]
    pub fn contains_func(&self, key: FuncId) -> bool {
        self.find_func_id(key).is_some()
    }

    #[inline]
    pub fn contains_attr(&self, key: AttrId) -> bool {
        self.find_attr_id(key).is_some()
    }

    #[inline]
    pub fn contains_stat(&self, key: StatId) -> bool {
        self.find_stat_id(key).is_some()
    }

    #[inline]
    pub fn contains_block(&self, key: BlockId) -> bool {
        self.find_block_id(key).is_some()
    }

    #[inline]
    pub fn contains_type(&self, key: TypeId) -> bool {
        self.find_type_id(key).is_some()
    }

    #[inline]
    pub fn contains_type_pack(&self, key: TypePackId) -> bool {
        self.find_type_pack_id(key).is_some()
    }

    #[inline]
    pub fn contains_generic_type(&self, key: GenericTypeId) -> bool {
        self.find_generic_type_id(key).is_some()
    }

    #[inline]
    pub fn contains_generic_type_pack(&self, key: GenericTypePackId) -> bool {
        self.find_generic_type_pack_id(key).is_some()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.expr_index
            .size()
            .saturating_add(self.func_index.size())
            .saturating_add(self.attr_index.size())
            .saturating_add(self.stat_index.size())
            .saturating_add(self.block_index.size())
            .saturating_add(self.type_index.size())
            .saturating_add(self.type_pack_index.size())
            .saturating_add(self.generic_type_index.size())
            .saturating_add(self.generic_type_pack_index.size())
    }

    #[inline]
    pub fn size(&self) -> usize {
        self.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.expr_index.is_empty()
            && self.func_index.is_empty()
            && self.attr_index.is_empty()
            && self.stat_index.is_empty()
            && self.block_index.is_empty()
            && self.type_index.is_empty()
            && self.type_pack_index.is_empty()
            && self.generic_type_index.is_empty()
            && self.generic_type_pack_index.is_empty()
    }

    #[inline]
    pub fn empty(&self) -> bool {
        self.is_empty()
    }

    #[inline]
    pub fn clear(&mut self) {
        self.expr_index.clear();
        self.func_index.clear();
        self.attr_index.clear();
        self.stat_index.clear();
        self.block_index.clear();
        self.type_index.clear();
        self.type_pack_index.clear();
        self.generic_type_index.clear();
        self.generic_type_pack_index.clear();
        self.arena.clear();
    }

    #[inline]
    pub fn arena(&self) -> &CstArena {
        &self.arena
    }

    #[inline]
    pub fn nodes(&self) -> &[CstNode] {
        self.arena.as_slice()
    }

    /// Iterates over every mapped CST entry across all node key families,
    /// matching [`Self::len`].
    pub fn iter(&self) -> impl Iterator<Item = (CstNodeKey, &CstNode)> {
        self.iter_exprs()
            .map(|(key, node)| (CstNodeKey::Expr(key), node))
            .chain(
                self.iter_funcs()
                    .map(|(key, node)| (CstNodeKey::Func(key), node)),
            )
            .chain(
                self.iter_attrs()
                    .map(|(key, node)| (CstNodeKey::Attr(key), node)),
            )
            .chain(
                self.iter_stats()
                    .map(|(key, node)| (CstNodeKey::Stat(key), node)),
            )
            .chain(
                self.iter_blocks()
                    .map(|(key, node)| (CstNodeKey::Block(key), node)),
            )
            .chain(
                self.iter_types()
                    .map(|(key, node)| (CstNodeKey::Type(key), node)),
            )
            .chain(
                self.iter_type_packs()
                    .map(|(key, node)| (CstNodeKey::TypePack(key), node)),
            )
            .chain(
                self.iter_generic_types()
                    .map(|(key, node)| (CstNodeKey::GenericType(key), node)),
            )
            .chain(
                self.iter_generic_type_packs()
                    .map(|(key, node)| (CstNodeKey::GenericTypePack(key), node)),
            )
    }

    pub fn iter_exprs(&self) -> impl Iterator<Item = (ExprId, &CstNode)> {
        self.expr_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_funcs(&self) -> impl Iterator<Item = (FuncId, &CstNode)> {
        self.func_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_attrs(&self) -> impl Iterator<Item = (AttrId, &CstNode)> {
        self.attr_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_stats(&self) -> impl Iterator<Item = (StatId, &CstNode)> {
        self.stat_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_blocks(&self) -> impl Iterator<Item = (BlockId, &CstNode)> {
        self.block_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_types(&self) -> impl Iterator<Item = (TypeId, &CstNode)> {
        self.type_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_type_packs(&self) -> impl Iterator<Item = (TypePackId, &CstNode)> {
        self.type_pack_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_generic_types(&self) -> impl Iterator<Item = (GenericTypeId, &CstNode)> {
        self.generic_type_index.iter().filter_map(|(&key, slot)| {
            let id = slot.0?;
            let node = self.arena.get(id)?;
            Some((key, node))
        })
    }

    pub fn iter_generic_type_packs(&self) -> impl Iterator<Item = (GenericTypePackId, &CstNode)> {
        self.generic_type_pack_index
            .iter()
            .filter_map(|(&key, slot)| {
                let id = slot.0?;
                let node = self.arena.get(id)?;
                Some((key, node))
            })
    }
}

/// Tagged Concrete Syntax Tree node stored inside [`CstArena`].
///
/// The two largest variants (`ExprFunction` and `TypeFunction`) are boxed so
/// `size_of::<CstNode>()` stays compact (56 bytes on 64-bit targets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CstNode {
    Attr(CstAttr),
    ParametrizedAttr(CstParametrizedAttr),
    ExprGroup(CstExprGroup),
    ExprConstantNumber(CstExprConstantNumber),
    ExprConstantInteger(CstExprConstantInteger),
    ExprConstantString(CstExprConstantString),
    ExprCall(CstExprCall),
    ExprIndexExpr(CstExprIndexExpr),
    ExprFunction(Box<CstExprFunction>),
    ExprTable(CstExprTable),
    ExprOp(CstExprOp),
    ExprTypeAssertion(CstExprTypeAssertion),
    ExprIfElse(CstExprIfElse),
    ExprInterpString(CstExprInterpString),
    ExprExplicitTypeInstantiation(CstExprExplicitTypeInstantiation),
    StatDo(CstStatDo),
    StatRepeat(CstStatRepeat),
    StatReturn(CstStatReturn),
    StatLocal(CstStatLocal),
    StatFor(CstStatFor),
    StatForIn(CstStatForIn),
    StatAssign(CstStatAssign),
    StatCompoundAssign(CstStatCompoundAssign),
    StatFunction(CstStatFunction),
    StatLocalFunction(CstStatLocalFunction),
    GenericType(CstGenericType),
    GenericTypePack(CstGenericTypePack),
    StatTypeAlias(CstStatTypeAlias),
    StatTypeFunction(CstStatTypeFunction),
    TypeReference(CstTypeReference),
    TypeTable(CstTypeTable),
    TypeFunction(Box<CstTypeFunction>),
    TypeTypeof(CstTypeTypeof),
    TypeUnion(CstTypeUnion),
    TypeIntersection(CstTypeIntersection),
    TypeSingletonString(CstTypeSingletonString),
    TypeGroup(CstTypeGroup),
    TypePackExplicit(CstTypePackExplicit),
    TypePackGeneric(CstTypePackGeneric),
}

// ---- CST payload & helper structs ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstAttr {
    pub has_at: bool,
}

impl CstAttr {
    pub fn new(has_at: bool) -> Self {
        Self { has_at }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstParametrizedAttr {
    pub open_paren_position: Position,
    pub close_paren_position: Position,
    pub args_comma_positions: Box<[Position]>,
}

impl CstParametrizedAttr {
    pub fn new(
        open_paren_position: Position,
        close_paren_position: Position,
        args_comma_positions: Box<[Position]>,
    ) -> Self {
        Self {
            open_paren_position,
            close_paren_position,
            args_comma_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstAttrList {
    pub at_bracket_position: Position,
    pub close_bracket_position: Position,
    pub comma_positions: Box<[Position]>,
}

impl CstAttrList {
    pub fn new(
        at_bracket_position: Position,
        close_bracket_position: Position,
        comma_positions: Box<[Position]>,
    ) -> Self {
        Self {
            at_bracket_position,
            close_bracket_position,
            comma_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CstTypeInstantiation {
    pub left_arrow_1_position: Position,
    pub left_arrow_2_position: Position,
    pub comma_positions: Box<[Position]>,
    pub right_arrow_1_position: Position,
    pub right_arrow_2_position: Position,
}

impl Default for CstTypeInstantiation {
    fn default() -> Self {
        Self {
            left_arrow_1_position: Position::missing(),
            left_arrow_2_position: Position::missing(),
            comma_positions: Box::default(),
            right_arrow_1_position: Position::missing(),
            right_arrow_2_position: Position::missing(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprGroup {
    pub close_position: Position,
}

impl CstExprGroup {
    pub fn new(close_position: Position) -> Self {
        Self { close_position }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprConstantNumber {
    pub value: Box<[u8]>,
}

impl CstExprConstantNumber {
    pub fn new(value: Box<[u8]>) -> Self {
        Self { value }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprConstantInteger {
    pub value: Box<[u8]>,
}

impl CstExprConstantInteger {
    pub fn new(value: Box<[u8]>) -> Self {
        Self { value }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprConstantString {
    pub source_string: Box<[u8]>,
    pub quote_style: QuoteStyle,
    pub block_depth: u32,
}

impl CstExprConstantString {
    pub fn new(source_string: Box<[u8]>, quote_style: QuoteStyle, block_depth: u32) -> Self {
        LUAU_ASSERT!(block_depth == 0 || quote_style == QuoteStyle::QuotedRaw);
        Self {
            source_string,
            quote_style,
            block_depth,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprCall {
    pub open_parens: Position,
    pub close_parens: Position,
    pub comma_positions: Box<[Position]>,
    pub explicit_types: Option<Box<CstTypeInstantiation>>,
}

impl CstExprCall {
    pub fn new(
        open_parens: Position,
        close_parens: Position,
        comma_positions: Box<[Position]>,
    ) -> Self {
        Self {
            open_parens,
            close_parens,
            comma_positions,
            explicit_types: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprIndexExpr {
    pub open_bracket_position: Position,
    pub close_bracket_position: Position,
}

impl CstExprIndexExpr {
    pub fn new(open_bracket_position: Position, close_bracket_position: Position) -> Self {
        Self {
            open_bracket_position,
            close_bracket_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprFunction {
    pub attr_lists: Box<[CstAttrList]>,
    pub function_keyword_position: Position,
    pub open_generics_position: Position,
    pub generics_comma_positions: Box<[Position]>,
    pub close_generics_position: Position,
    pub args_annotation_colon_positions: Box<[Position]>,
    pub args_comma_positions: Box<[Position]>,
    pub vararg_annotation_colon_position: Position,
    pub return_specifier_position: Position,
}

impl Default for CstExprFunction {
    fn default() -> Self {
        Self::new()
    }
}

impl CstExprFunction {
    pub fn new() -> Self {
        Self {
            attr_lists: Box::default(),
            function_keyword_position: Position::missing(),
            open_generics_position: Position::missing(),
            generics_comma_positions: Box::default(),
            close_generics_position: Position::missing(),
            args_annotation_colon_positions: Box::default(),
            args_comma_positions: Box::default(),
            vararg_annotation_colon_position: Position::missing(),
            return_specifier_position: Position::missing(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CstExprTableSeparator {
    Comma,
    Semicolon,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CstExprTableItem {
    pub indexer_open_position: Position,
    pub indexer_close_position: Position,
    pub equals_position: Position,
    pub separator: CstExprTableSeparator,
    pub separator_position: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprTable {
    pub items: Box<[CstExprTableItem]>,
}

impl CstExprTable {
    pub fn new(items: Box<[CstExprTableItem]>) -> Self {
        Self { items }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprOp {
    pub op_position: Position,
}

impl CstExprOp {
    pub fn new(op_position: Position) -> Self {
        Self { op_position }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprTypeAssertion {
    pub op_position: Position,
}

impl CstExprTypeAssertion {
    pub fn new(op_position: Position) -> Self {
        Self { op_position }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprIfElse {
    pub then_position: Position,
    pub else_position: Position,
    pub is_else_if: bool,
}

impl CstExprIfElse {
    pub fn new(then_position: Position, else_position: Position, is_else_if: bool) -> Self {
        Self {
            then_position,
            else_position,
            is_else_if,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprInterpString {
    pub source_strings: Box<[Box<[u8]>]>,
    pub string_positions: Box<[Position]>,
}

impl CstExprInterpString {
    pub fn new(source_strings: Box<[Box<[u8]>]>, string_positions: Box<[Position]>) -> Self {
        Self {
            source_strings,
            string_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstExprExplicitTypeInstantiation {
    pub instantiation: CstTypeInstantiation,
}

impl CstExprExplicitTypeInstantiation {
    pub fn new(instantiation: CstTypeInstantiation) -> Self {
        Self { instantiation }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatDo {
    pub stats_start_position: Position,
    pub end_position: Position,
}

impl CstStatDo {
    pub fn new(stats_start_position: Position, end_position: Position) -> Self {
        Self {
            stats_start_position,
            end_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatRepeat {
    pub until_position: Position,
}

impl CstStatRepeat {
    pub fn new(until_position: Position) -> Self {
        Self { until_position }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatReturn {
    pub comma_positions: Box<[Position]>,
}

impl CstStatReturn {
    pub fn new(comma_positions: Box<[Position]>) -> Self {
        Self { comma_positions }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatLocal {
    pub vars_annotation_colon_positions: Box<[Position]>,
    pub vars_comma_positions: Box<[Position]>,
    pub values_comma_positions: Box<[Position]>,
}

impl CstStatLocal {
    pub fn new(
        vars_annotation_colon_positions: Box<[Position]>,
        vars_comma_positions: Box<[Position]>,
        values_comma_positions: Box<[Position]>,
    ) -> Self {
        Self {
            vars_annotation_colon_positions,
            vars_comma_positions,
            values_comma_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatFor {
    pub annotation_colon_position: Position,
    pub equals_position: Position,
    pub end_comma_position: Position,
    pub step_comma_position: Position,
}

impl CstStatFor {
    pub fn new(
        annotation_colon_position: Position,
        equals_position: Position,
        end_comma_position: Position,
        step_comma_position: Position,
    ) -> Self {
        Self {
            annotation_colon_position,
            equals_position,
            end_comma_position,
            step_comma_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatForIn {
    pub vars_annotation_colon_positions: Box<[Position]>,
    pub vars_comma_positions: Box<[Position]>,
    pub values_comma_positions: Box<[Position]>,
}

impl CstStatForIn {
    pub fn new(
        vars_annotation_colon_positions: Box<[Position]>,
        vars_comma_positions: Box<[Position]>,
        values_comma_positions: Box<[Position]>,
    ) -> Self {
        Self {
            vars_annotation_colon_positions,
            vars_comma_positions,
            values_comma_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatAssign {
    pub vars_comma_positions: Box<[Position]>,
    pub equals_position: Position,
    pub values_comma_positions: Box<[Position]>,
}

impl CstStatAssign {
    pub fn new(
        vars_comma_positions: Box<[Position]>,
        equals_position: Position,
        values_comma_positions: Box<[Position]>,
    ) -> Self {
        Self {
            vars_comma_positions,
            equals_position,
            values_comma_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatCompoundAssign {
    pub op_position: Position,
}

impl CstStatCompoundAssign {
    pub fn new(op_position: Position) -> Self {
        Self { op_position }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatFunction {
    pub attr_lists: Box<[CstAttrList]>,
    pub function_keyword_position: Position,
}

impl CstStatFunction {
    pub fn new(function_keyword_position: Position) -> Self {
        Self {
            attr_lists: Box::default(),
            function_keyword_position,
        }
    }

    pub fn new_with_attr_lists(
        attr_lists: Box<[CstAttrList]>,
        function_keyword_position: Position,
    ) -> Self {
        Self {
            attr_lists,
            function_keyword_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatLocalFunction {
    pub attr_lists: Box<[CstAttrList]>,
    pub local_keyword_position: Position,
    pub function_keyword_position: Position,
}

impl CstStatLocalFunction {
    pub fn new(local_keyword_position: Position, function_keyword_position: Position) -> Self {
        Self {
            attr_lists: Box::default(),
            local_keyword_position,
            function_keyword_position,
        }
    }

    pub fn new_with_attr_lists(
        attr_lists: Box<[CstAttrList]>,
        local_keyword_position: Position,
        function_keyword_position: Position,
    ) -> Self {
        Self {
            attr_lists,
            local_keyword_position,
            function_keyword_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstGenericType {
    pub default_equals_position: Position,
}

impl CstGenericType {
    pub fn new(default_equals_position: Position) -> Self {
        Self {
            default_equals_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstGenericTypePack {
    pub ellipsis_position: Position,
    pub default_equals_position: Position,
}

impl CstGenericTypePack {
    pub fn new(ellipsis_position: Position, default_equals_position: Position) -> Self {
        Self {
            ellipsis_position,
            default_equals_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatTypeAlias {
    pub type_keyword_position: Position,
    pub generics_open_position: Position,
    pub generics_comma_positions: Box<[Position]>,
    pub generics_close_position: Position,
    pub equals_position: Position,
}

impl CstStatTypeAlias {
    pub fn new(
        type_keyword_position: Position,
        generics_open_position: Position,
        generics_comma_positions: Box<[Position]>,
        generics_close_position: Position,
        equals_position: Position,
    ) -> Self {
        Self {
            type_keyword_position,
            generics_open_position,
            generics_comma_positions,
            generics_close_position,
            equals_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstStatTypeFunction {
    pub type_keyword_position: Position,
    pub function_keyword_position: Position,
}

impl CstStatTypeFunction {
    pub fn new(type_keyword_position: Position, function_keyword_position: Position) -> Self {
        Self {
            type_keyword_position,
            function_keyword_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeReference {
    pub prefix_point_position: Position,
    pub open_parameters_position: Position,
    pub parameters_comma_positions: Box<[Position]>,
    pub close_parameters_position: Position,
}

impl CstTypeReference {
    pub fn new(
        prefix_point_position: Position,
        open_parameters_position: Position,
        parameters_comma_positions: Box<[Position]>,
        close_parameters_position: Position,
    ) -> Self {
        Self {
            prefix_point_position,
            open_parameters_position,
            parameters_comma_positions,
            close_parameters_position,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CstTypeTableItemKind {
    Indexer,
    Property,
    StringProperty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeTableItem {
    pub kind: CstTypeTableItemKind,
    pub indexer_open_position: Position,
    pub indexer_close_position: Position,
    pub colon_position: Position,
    pub separator: CstExprTableSeparator,
    pub separator_position: Position,
    pub string_info: Option<Box<CstExprConstantString>>,
    pub string_position: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeTable {
    pub items: Box<[CstTypeTableItem]>,
    pub is_array: bool,
}

impl CstTypeTable {
    pub fn new(items: Box<[CstTypeTableItem]>, is_array: bool) -> Self {
        Self { items, is_array }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeFunction {
    pub open_generics_position: Position,
    pub generics_comma_positions: Box<[Position]>,
    pub close_generics_position: Position,
    pub open_args_position: Position,
    pub argument_name_colon_positions: Box<[Position]>,
    pub arguments_comma_positions: Box<[Position]>,
    pub close_args_position: Position,
    pub return_arrow_position: Position,
}

impl CstTypeFunction {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        open_generics_position: Position,
        generics_comma_positions: Box<[Position]>,
        close_generics_position: Position,
        open_args_position: Position,
        argument_name_colon_positions: Box<[Position]>,
        arguments_comma_positions: Box<[Position]>,
        close_args_position: Position,
        return_arrow_position: Position,
    ) -> Self {
        Self {
            open_generics_position,
            generics_comma_positions,
            close_generics_position,
            open_args_position,
            argument_name_colon_positions,
            arguments_comma_positions,
            close_args_position,
            return_arrow_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeTypeof {
    pub open_position: Position,
    pub close_position: Position,
}

impl CstTypeTypeof {
    pub fn new(open_position: Position, close_position: Position) -> Self {
        Self {
            open_position,
            close_position,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeUnion {
    pub leading_position: Position,
    pub separator_positions: Box<[Position]>,
}

impl CstTypeUnion {
    pub fn new(leading_position: Position, separator_positions: Box<[Position]>) -> Self {
        Self {
            leading_position,
            separator_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeIntersection {
    pub leading_position: Position,
    pub separator_positions: Box<[Position]>,
}

impl CstTypeIntersection {
    pub fn new(leading_position: Position, separator_positions: Box<[Position]>) -> Self {
        Self {
            leading_position,
            separator_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeSingletonString {
    pub source_string: Box<[u8]>,
    pub quote_style: QuoteStyle,
    pub block_depth: u32,
}

impl CstTypeSingletonString {
    pub fn new(source_string: Box<[u8]>, quote_style: QuoteStyle, block_depth: u32) -> Self {
        LUAU_ASSERT!(quote_style != QuoteStyle::QuotedInterp);
        Self {
            source_string,
            quote_style,
            block_depth,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypeGroup {
    pub close_position: Position,
}

impl CstTypeGroup {
    pub fn new(close_position: Position) -> Self {
        Self { close_position }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypePackExplicit {
    pub open_parentheses_position: Position,
    pub close_parentheses_position: Position,
    pub comma_positions: Box<[Position]>,
}

impl Default for CstTypePackExplicit {
    fn default() -> Self {
        Self::new_empty()
    }
}

impl CstTypePackExplicit {
    pub fn new_empty() -> Self {
        Self {
            open_parentheses_position: Position::missing(),
            close_parentheses_position: Position::missing(),
            comma_positions: Box::default(),
        }
    }

    pub fn new(
        open_parentheses_position: Position,
        close_parentheses_position: Position,
        comma_positions: Box<[Position]>,
    ) -> Self {
        Self {
            open_parentheses_position,
            close_parentheses_position,
            comma_positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CstTypePackGeneric {
    pub ellipsis_position: Position,
}

impl CstTypePackGeneric {
    pub fn new(ellipsis_position: Position) -> Self {
        Self { ellipsis_position }
    }
}

// ---- Out-of-line Parser CST recording helpers ----
//
// Every helper below is `#[inline(never)]` so constructing `CstNode` variants
// never inflates the stack frames of recursive `Parser::parse_*` callers.

impl Parser<'_, '_> {
    #[inline(never)]
    pub(crate) fn record_cst_attr(&mut self, attr: AttrId, has_at: bool) {
        self.cst_node_map
            .try_insert_attr(attr, CstNode::Attr(CstAttr::new(has_at)));
    }

    #[inline(never)]
    pub(crate) fn record_cst_parametrized_attr(
        &mut self,
        attr: AttrId,
        open_paren_position: Position,
        close_paren_position: Position,
        arg_comma_positions: ScratchMark<ScratchPosition2>,
    ) {
        let copied_arg_commas = self.copy_scratch_boxed(arg_comma_positions);
        self.cst_node_map.try_insert_attr(
            attr,
            CstNode::ParametrizedAttr(CstParametrizedAttr::new(
                open_paren_position,
                close_paren_position,
                copied_arg_commas,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn push_cst_attr_list(
        &mut self,
        at_bracket_position: Position,
        close_bracket_position: Position,
        comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_commas = self.copy_scratch_boxed(comma_positions);
        self.scratch_cst_attr_list.push(CstAttrList::new(
            at_bracket_position,
            close_bracket_position,
            copied_commas,
        ));
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_group(&mut self, node: ExprId, close_position: Position) {
        self.cst_node_map
            .try_insert_expr(node, CstNode::ExprGroup(CstExprGroup::new(close_position)));
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_constant_number(&mut self, node: ExprId, value: Box<[u8]>) {
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprConstantNumber(CstExprConstantNumber::new(value)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_constant_integer(&mut self, node: ExprId, value: Box<[u8]>) {
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprConstantInteger(CstExprConstantInteger::new(value)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_constant_string(
        &mut self,
        node: ExprId,
        source_string: Box<[u8]>,
        quote_style: QuoteStyle,
        block_depth: u32,
    ) {
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprConstantString(CstExprConstantString::new(
                source_string,
                quote_style,
                block_depth,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_call(
        &mut self,
        node: ExprId,
        open_parens: Position,
        close_parens: Position,
        comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_commas = self.copy_scratch_boxed(comma_positions);
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprCall(CstExprCall::new(open_parens, close_parens, copied_commas)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_call_empty(&mut self, node: ExprId) {
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprCall(CstExprCall::new(
                Position::missing(),
                Position::missing(),
                Box::default(),
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn push_cst_type_instantiation(
        &mut self,
        left_arrow_1_position: Position,
        left_arrow_2_position: Position,
        comma_positions: ScratchMark<ScratchPosition>,
        right_arrow_1_position: Position,
        right_arrow_2_position: Position,
    ) -> Option<CstInstantiationSlot> {
        let copied_commas = self.copy_scratch_boxed(comma_positions);
        let slot = CstInstantiationSlot::from_index(self.cst_type_instantiations.len())?;
        self.cst_type_instantiations
            .push(Some(CstTypeInstantiation {
                left_arrow_1_position,
                left_arrow_2_position,
                comma_positions: copied_commas,
                right_arrow_1_position,
                right_arrow_2_position,
            }));
        Some(slot)
    }

    #[inline(never)]
    fn take_cst_type_instantiation(
        &mut self,
        slot: CstInstantiationSlot,
    ) -> Option<CstTypeInstantiation> {
        let inst = self.cst_type_instantiations.get_mut(slot.index())?.take();
        while self
            .cst_type_instantiations
            .last()
            .is_some_and(Option::is_none)
        {
            self.cst_type_instantiations.pop();
        }
        inst
    }

    #[inline(never)]
    pub(crate) fn set_cst_expr_call_explicit_types(
        &mut self,
        node: ExprId,
        slot: CstInstantiationSlot,
    ) {
        let Some(instantiation) = self.take_cst_type_instantiation(slot) else {
            return;
        };
        if let Some(cst_node) = self.cst_node_map.find_expr_mut(node) {
            if let CstNode::ExprCall(call) = cst_node {
                call.explicit_types = Some(Box::new(instantiation));
            } else {
                LUAU_ASSERT!(false);
            }
        }
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_index_expr(
        &mut self,
        node: ExprId,
        open_bracket_position: Position,
        close_bracket_position: Position,
    ) {
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprIndexExpr(CstExprIndexExpr::new(
                open_bracket_position,
                close_bracket_position,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn alloc_cst_expr_function(&mut self) -> Option<CstFunctionSlot> {
        let slot = CstFunctionSlot::from_index(self.cst_expr_functions.len())?;
        self.cst_expr_functions.push(Some(Box::default()));
        Some(slot)
    }

    #[inline(never)]
    fn take_cst_expr_function(&mut self, slot: CstFunctionSlot) -> Option<Box<CstExprFunction>> {
        let cst_fn = self.cst_expr_functions.get_mut(slot.index())?.take();
        while self.cst_expr_functions.last().is_some_and(Option::is_none) {
            self.cst_expr_functions.pop();
        }
        cst_fn
    }

    #[inline(never)]
    pub(crate) fn cst_expr_function_set_attr_lists(
        &mut self,
        slot: CstFunctionSlot,
        attr_lists: ScratchMark<ScratchCstAttrList>,
    ) {
        let copied_attr_lists = self.take_scratch_boxed(attr_lists);
        if let Some(Some(cst_fn)) = self.cst_expr_functions.get_mut(slot.index()) {
            cst_fn.attr_lists = copied_attr_lists;
        }
    }

    #[inline(never)]
    pub(crate) fn cst_expr_function_set_generics(
        &mut self,
        slot: CstFunctionSlot,
        open_generics_position: Position,
        close_generics_position: Position,
        generics_comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_commas = self.copy_scratch_boxed(generics_comma_positions);
        if let Some(Some(cst_fn)) = self.cst_expr_functions.get_mut(slot.index()) {
            cst_fn.open_generics_position = open_generics_position;
            cst_fn.close_generics_position = close_generics_position;
            cst_fn.generics_comma_positions = copied_commas;
        }
    }

    #[inline(never)]
    pub(crate) fn cst_expr_function_set_args(
        &mut self,
        slot: CstFunctionSlot,
        args_comma_positions: Box<[Position]>,
        vararg_annotation_colon_position: Position,
    ) {
        if let Some(Some(cst_fn)) = self.cst_expr_functions.get_mut(slot.index()) {
            cst_fn.args_comma_positions = args_comma_positions;
            cst_fn.vararg_annotation_colon_position = vararg_annotation_colon_position;
        }
    }

    #[inline(never)]
    pub(crate) fn finish_cst_expr_function(
        &mut self,
        func: FuncId,
        slot: CstFunctionSlot,
        function_keyword_position: Position,
        args: ScratchMark<ScratchBinding>,
        return_specifier_position: Position,
    ) {
        let args_annotation_colon_positions = self.extract_annotation_colon_positions(args);
        if let Some(mut cst_fn) = self.take_cst_expr_function(slot) {
            cst_fn.function_keyword_position = function_keyword_position;
            cst_fn.args_annotation_colon_positions = args_annotation_colon_positions;
            cst_fn.return_specifier_position = return_specifier_position;
            self.cst_node_map
                .try_insert_func(func, CstNode::ExprFunction(cst_fn));
        }
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_table(
        &mut self,
        node: ExprId,
        items: ScratchMark<ScratchCstItem>,
    ) {
        let copied_items = self.take_scratch_boxed(items);
        self.cst_node_map
            .try_insert_expr(node, CstNode::ExprTable(CstExprTable::new(copied_items)));
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_op(&mut self, node: ExprId, op_position: Position) {
        self.cst_node_map
            .try_insert_expr(node, CstNode::ExprOp(CstExprOp::new(op_position)));
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_type_assertion(&mut self, node: ExprId, op_position: Position) {
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprTypeAssertion(CstExprTypeAssertion::new(op_position)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_if_else(
        &mut self,
        node: ExprId,
        then_position: Position,
        else_position: Position,
        is_else_if: bool,
    ) {
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprIfElse(CstExprIfElse::new(then_position, else_position, is_else_if)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_interp_string(
        &mut self,
        node: ExprId,
        source_strings: ScratchMark<ScratchString2>,
        string_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_strings = self.take_scratch_boxed(source_strings);
        let copied_positions = self.copy_scratch_boxed(string_positions);
        self.cst_node_map.try_insert_expr(
            node,
            CstNode::ExprInterpString(CstExprInterpString::new(copied_strings, copied_positions)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_expr_explicit_type_instantiation(
        &mut self,
        node: ExprId,
        slot: CstInstantiationSlot,
    ) {
        if let Some(instantiation) = self.take_cst_type_instantiation(slot) {
            self.cst_node_map.try_insert_expr(
                node,
                CstNode::ExprExplicitTypeInstantiation(CstExprExplicitTypeInstantiation::new(
                    instantiation,
                )),
            );
        }
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_do(
        &mut self,
        node: BlockId,
        stats_start_position: Position,
        end_position: Position,
    ) {
        self.cst_node_map.try_insert_block(
            node,
            CstNode::StatDo(CstStatDo::new(stats_start_position, end_position)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_repeat(&mut self, node: StatId, until_position: Position) {
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatRepeat(CstStatRepeat::new(until_position)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_return(
        &mut self,
        node: StatId,
        comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_commas = self.copy_scratch_boxed(comma_positions);
        self.cst_node_map
            .try_insert_stat(node, CstNode::StatReturn(CstStatReturn::new(copied_commas)));
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_local(
        &mut self,
        node: StatId,
        names: ScratchMark<ScratchBinding>,
        vars_comma_positions: Box<[Position]>,
        values_comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let annotation_colons = self.extract_annotation_colon_positions(names);
        let values_commas = self.copy_scratch_boxed(values_comma_positions);
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatLocal(CstStatLocal::new(
                annotation_colons,
                vars_comma_positions,
                values_commas,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_for(
        &mut self,
        node: StatId,
        annotation_colon_position: Position,
        equals_position: Position,
        end_comma_position: Position,
        step_comma_position: Position,
    ) {
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatFor(CstStatFor::new(
                annotation_colon_position,
                equals_position,
                end_comma_position,
                step_comma_position,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_for_in(
        &mut self,
        node: StatId,
        names: ScratchMark<ScratchBinding>,
        vars_comma_positions: Box<[Position]>,
        values_comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let annotation = self.extract_annotation_colon_positions(names);
        let values_comma = self.copy_scratch_boxed(values_comma_positions);
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatForIn(CstStatForIn::new(
                annotation,
                vars_comma_positions,
                values_comma,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_assign(
        &mut self,
        node: StatId,
        vars_comma_range: ScratchRange<ScratchPosition>,
        equals_position: Position,
        values_comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let vars_comma = self.copy_scratch_range_boxed(vars_comma_range);
        let values_comma = self.copy_scratch_boxed(values_comma_positions);
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatAssign(CstStatAssign::new(
                vars_comma,
                equals_position,
                values_comma,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_compound_assign(&mut self, node: StatId, op_position: Position) {
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatCompoundAssign(CstStatCompoundAssign::new(op_position)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_function(
        &mut self,
        node: StatId,
        attr_lists: Option<ScratchMark<ScratchCstAttrList>>,
        function_keyword_position: Position,
    ) {
        let cst_stat = if let Some(attr_lists) = attr_lists {
            let copied = self.take_scratch_boxed(attr_lists);
            CstStatFunction::new_with_attr_lists(copied, function_keyword_position)
        } else {
            CstStatFunction::new(function_keyword_position)
        };
        self.cst_node_map
            .try_insert_stat(node, CstNode::StatFunction(cst_stat));
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_local_function(
        &mut self,
        node: StatId,
        attr_lists: Option<ScratchMark<ScratchCstAttrList>>,
        local_keyword_position: Position,
        function_keyword_position: Position,
    ) {
        let cst_stat = if let Some(attr_lists) = attr_lists {
            let copied = self.take_scratch_boxed(attr_lists);
            CstStatLocalFunction::new_with_attr_lists(
                copied,
                local_keyword_position,
                function_keyword_position,
            )
        } else {
            CstStatLocalFunction::new(local_keyword_position, function_keyword_position)
        };
        self.cst_node_map
            .try_insert_stat(node, CstNode::StatLocalFunction(cst_stat));
    }

    #[inline(never)]
    pub(crate) fn record_cst_generic_type(
        &mut self,
        node: GenericTypeId,
        default_equals_position: Position,
    ) {
        self.cst_node_map.try_insert_generic_type(
            node,
            CstNode::GenericType(CstGenericType::new(default_equals_position)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_generic_type_pack(
        &mut self,
        node: GenericTypePackId,
        ellipsis_position: Position,
        default_equals_position: Position,
    ) {
        self.cst_node_map.try_insert_generic_type_pack(
            node,
            CstNode::GenericTypePack(CstGenericTypePack::new(
                ellipsis_position,
                default_equals_position,
            )),
        );
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_cst_stat_type_alias(
        &mut self,
        node: StatId,
        type_keyword_position: Position,
        generics_open_position: Position,
        generics_comma_positions: ScratchMark<ScratchPosition>,
        generics_close_position: Position,
        equals_position: Position,
    ) {
        let generics_comma = self.copy_scratch_boxed(generics_comma_positions);
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatTypeAlias(CstStatTypeAlias::new(
                type_keyword_position,
                generics_open_position,
                generics_comma,
                generics_close_position,
                equals_position,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_stat_type_function(
        &mut self,
        node: StatId,
        type_keyword_position: Position,
        function_keyword_position: Position,
    ) {
        self.cst_node_map.try_insert_stat(
            node,
            CstNode::StatTypeFunction(CstStatTypeFunction::new(
                type_keyword_position,
                function_keyword_position,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_reference(
        &mut self,
        node: TypeId,
        prefix_point_position: Position,
        open_parameters_position: Position,
        parameters_comma_positions: ScratchMark<ScratchPosition>,
        close_parameters_position: Position,
    ) {
        let copied_commas = self.copy_scratch_boxed(parameters_comma_positions);
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeReference(CstTypeReference::new(
                prefix_point_position,
                open_parameters_position,
                copied_commas,
                close_parameters_position,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_table_array(&mut self, node: TypeId) {
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeTable(CstTypeTable::new(Box::default(), true)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_table(
        &mut self,
        node: TypeId,
        items: ScratchMark<ScratchCstTableTypeProps>,
    ) {
        let copied_items = self.take_scratch_boxed(items);
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeTable(CstTypeTable::new(copied_items, false)),
        );
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_cst_type_function(
        &mut self,
        node: TypeId,
        open_generics_position: Position,
        generics_comma_positions: Box<[Position]>,
        close_generics_position: Position,
        open_args_position: Position,
        argument_name_colon_positions: ScratchMark<ScratchPosition2>,
        arguments_comma_positions: ScratchMark<ScratchPosition>,
        close_args_position: Position,
        return_arrow_position: Position,
    ) {
        let names_colon = self.copy_scratch_boxed(argument_name_colon_positions);
        let args_comma = self.copy_scratch_boxed(arguments_comma_positions);
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeFunction(Box::new(CstTypeFunction::new(
                open_generics_position,
                generics_comma_positions,
                close_generics_position,
                open_args_position,
                names_colon,
                args_comma,
                close_args_position,
                return_arrow_position,
            ))),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_typeof(
        &mut self,
        node: TypeId,
        open_position: Position,
        close_position: Position,
    ) {
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeTypeof(CstTypeTypeof::new(open_position, close_position)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_union(
        &mut self,
        node: TypeId,
        leading_position: Position,
        separator_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_seps = self.copy_scratch_boxed(separator_positions);
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeUnion(CstTypeUnion::new(leading_position, copied_seps)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_intersection(
        &mut self,
        node: TypeId,
        leading_position: Position,
        separator_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_seps = self.copy_scratch_boxed(separator_positions);
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeIntersection(CstTypeIntersection::new(leading_position, copied_seps)),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_singleton_string(
        &mut self,
        node: TypeId,
        source_string: Box<[u8]>,
        quote_style: QuoteStyle,
        block_depth: u32,
    ) {
        self.cst_node_map.try_insert_type(
            node,
            CstNode::TypeSingletonString(CstTypeSingletonString::new(
                source_string,
                quote_style,
                block_depth,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_group(&mut self, node: TypeId, close_position: Position) {
        self.cst_node_map
            .try_insert_type(node, CstNode::TypeGroup(CstTypeGroup::new(close_position)));
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_group_from_pack(
        &mut self,
        explicit_type_pack: TypePackId,
        type_group: TypeId,
    ) {
        if let Some(CstNode::TypePackExplicit(pack)) =
            self.cst_node_map.find_type_pack(explicit_type_pack)
        {
            let close_pos = pack.close_parentheses_position;
            self.cst_node_map
                .try_insert_type(type_group, CstNode::TypeGroup(CstTypeGroup::new(close_pos)));
        }
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_pack_explicit_empty(&mut self, node: TypePackId) {
        self.cst_node_map.try_insert_type_pack(
            node,
            CstNode::TypePackExplicit(CstTypePackExplicit::new_empty()),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_pack_explicit(
        &mut self,
        node: TypePackId,
        open_parentheses_position: Position,
        close_parentheses_position: Position,
        comma_positions: ScratchMark<ScratchPosition>,
    ) {
        let copied_commas = self.copy_scratch_boxed(comma_positions);
        self.cst_node_map.try_insert_type_pack(
            node,
            CstNode::TypePackExplicit(CstTypePackExplicit::new(
                open_parentheses_position,
                close_parentheses_position,
                copied_commas,
            )),
        );
    }

    #[inline(never)]
    pub(crate) fn record_cst_type_pack_generic(
        &mut self,
        node: TypePackId,
        ellipsis_position: Position,
    ) {
        self.cst_node_map.try_insert_type_pack(
            node,
            CstNode::TypePackGeneric(CstTypePackGeneric::new(ellipsis_position)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::allocator::Allocator;
    use crate::records::ast_name_table::AstNameTable;
    use crate::records::parse_options::ParseOptions;

    #[test]
    fn cst_types_stay_compact() {
        assert_eq!(core::mem::size_of::<CstId>(), 4);
        assert_eq!(core::mem::size_of::<Option<CstId>>(), 4);
        assert_eq!(core::mem::size_of::<CstInstantiationSlot>(), 4);
        assert_eq!(core::mem::size_of::<Option<CstInstantiationSlot>>(), 4);
        assert_eq!(core::mem::size_of::<CstFunctionSlot>(), 4);
        assert_eq!(core::mem::size_of::<Option<CstFunctionSlot>>(), 4);
        assert!(
            core::mem::size_of::<CstNode>() <= 64,
            "CstNode grew unexpectedly: {} bytes",
            core::mem::size_of::<CstNode>()
        );
    }

    #[test]
    fn cst_node_map_operations_and_edge_cases() {
        let mut map = CstNodeMap::new();
        assert!(map.is_empty());
        assert_eq!(map.len(), 0);
        assert!(map.find_expr(ExprId::NONE).is_none());
        assert!(map.find_func(FuncId::NONE).is_none());
        assert!(map
            .try_insert_expr(
                ExprId::NONE,
                CstNode::ExprOp(CstExprOp::new(Position::new(0, 1)))
            )
            .is_none());
        assert!(map
            .try_insert_func(FuncId::NONE, CstNode::ExprFunction(Box::default()))
            .is_none());
        assert!(map.is_empty());
        assert!(map.arena().is_empty());

        let mut ast_arena = crate::arena::AstArena::new();
        let key_a =
            ast_arena.alloc_expr_constant_nil(crate::records::location::Location::default());
        let key_b = ast_arena.alloc_func(crate::records::ast_expr_function::AstExprFunction::new(
            crate::records::location::Location::default(),
            crate::arena::AstSlice::EMPTY,
            crate::arena::AstSlice::EMPTY,
            crate::arena::AstSlice::EMPTY,
            crate::arena::LocalId::NONE,
            crate::arena::AstSlice::EMPTY,
            false,
            crate::records::location::Location::default(),
            BlockId::NONE,
            0,
            crate::records::ast_name::AstName::NONE,
            TypePackId::NONE,
            TypePackId::NONE,
            None,
        ));

        let (inserted_a, fresh_a) = map
            .try_insert_expr(key_a, CstNode::ExprOp(CstExprOp::new(Position::new(1, 2))))
            .expect("insert key_a");
        assert!(fresh_a);
        assert_eq!(
            *inserted_a,
            CstNode::ExprOp(CstExprOp::new(Position::new(1, 2)))
        );
        assert_eq!(map.len(), 1);
        assert!(map.contains_expr(key_a));
        assert!(!map.contains_func(key_b));

        // Duplicate key preserves existing value without growing the arena.
        let (dup_node, fresh_dup) = map
            .try_insert_expr(key_a, CstNode::ExprOp(CstExprOp::new(Position::new(9, 9))))
            .expect("duplicate insert returns existing");
        assert!(!fresh_dup);
        assert_eq!(
            *dup_node,
            CstNode::ExprOp(CstExprOp::new(Position::new(1, 2)))
        );
        assert_eq!(map.arena().len(), 1);
        assert_eq!(
            map.find_expr(key_a),
            Some(&CstNode::ExprOp(CstExprOp::new(Position::new(1, 2))))
        );

        // Insert second entry and mutate via `find_func_mut`.
        let (inserted_b, fresh_b) = map
            .try_insert_func(key_b, CstNode::ExprFunction(Box::default()))
            .expect("insert key_b");
        assert!(fresh_b);
        if let CstNode::ExprFunction(f) = inserted_b {
            f.function_keyword_position = Position::new(3, 4);
        } else {
            panic!("expected ExprFunction for key_b");
        }
        assert_eq!(map.len(), 2);
        assert_eq!(map.nodes().len(), 2);
        assert_eq!(map.iter().count(), 2);

        if let Some(CstNode::ExprFunction(f)) = map.find_func(key_b) {
            assert_eq!(f.function_keyword_position, Position::new(3, 4));
        } else {
            panic!("expected ExprFunction for key_b");
        }

        // Cloned map owns independent CST payloads.
        let cloned = map.clone();
        map.clear();
        assert!(map.is_empty());
        assert!(map.arena().is_empty());
        assert_eq!(cloned.len(), 2);
        assert_eq!(
            cloned.find_expr(key_a),
            Some(&CstNode::ExprOp(CstExprOp::new(Position::new(1, 2))))
        );
    }

    #[test]
    fn parsed_cst_covers_all_constructs_and_outlives_allocator() {
        let source = r#"
@checked
@[deprecated { use = "newFn", reason = "old" }, native]
local function outer<T, U...>(a: number, b: (x: string, ...boolean) -> (number, string), ...: number): (T, (y: number) -> boolean)
    local x: number, y = 123, `hello {1 + 2} world`
    local t = { [1] = a, k = "raw", [2] = [[block]]; }
    x, y = y, x
    x += 1
    do
        repeat
            for i: number = 1, 10, 2 do
                for k: string, v in pairs(t) do
                    local f = @[checked] function(p: { [string]: number, ["str"]: boolean, read q: (("lit") | string?) & typeof(a) })
                        local g = (if true then p[1] elseif false then (a :: number) else -a)
                        local h = outer<<number, string>>
                        return p:foo<<number, string>>(i, v), p:bar(), g, h
                    end
                    return f
                end
            end
        until true
    end
end

@[native]
function global_fn() end

type Arr = { number }
type Alias<A = number, B... = (number, string)> = (A) -> (A, B...)
type function Tf(a) return a end
"#;

        let cst_map = {
            let mut allocator = Allocator::allocator();
            let mut names = AstNameTable::new();
            let options = ParseOptions {
                store_cst_data: true,
                ..Default::default()
            };
            let result = Parser::parse(source, source.len(), &mut names, &mut allocator, options);
            assert!(
                result.errors.is_empty(),
                "unexpected parse errors: {:?}",
                result.errors
            );
            assert!(!result.cst_node_map.is_empty());
            result.cst_node_map
            // `allocator` and `names` drop here — owned CST data must remain valid.
        };

        let nodes = cst_map.arena().as_slice();
        assert_eq!(cst_map.len(), nodes.len());
        assert_eq!(cst_map.iter().count(), nodes.len());
        assert_eq!(
            cst_map.iter_exprs().count()
                + cst_map.iter_funcs().count()
                + cst_map.iter_attrs().count()
                + cst_map.iter_stats().count()
                + cst_map.iter_blocks().count()
                + cst_map.iter_types().count()
                + cst_map.iter_type_packs().count()
                + cst_map.iter_generic_types().count()
                + cst_map.iter_generic_type_packs().count(),
            nodes.len()
        );
        assert!(cst_map.iter_exprs().any(|(id, n)| id.is_some()
            && cst_map.find_expr(id) == Some(n)
            && matches!(n, CstNode::ExprOp(_))));
        assert!(cst_map.iter_funcs().any(|(id, n)| id.is_some()
            && cst_map.find_func(id) == Some(n)
            && matches!(n, CstNode::ExprFunction(_))));
        assert!(cst_map.iter().any(|(key, n)| matches!(
            (key, n),
            (CstNodeKey::Attr(id), CstNode::Attr(_)) if id.is_some()
        )));
        assert!(cst_map.iter_stats().any(|(id, n)| id.is_some()
            && cst_map.find_stat(id) == Some(n)
            && matches!(n, CstNode::StatLocal(_))));
        assert!(cst_map.iter_blocks().any(|(id, n)| id.is_some()
            && cst_map.find_block(id) == Some(n)
            && matches!(n, CstNode::StatDo(_))));
        assert!(cst_map.iter_types().any(|(id, n)| id.is_some()
            && cst_map.find_type(id) == Some(n)
            && matches!(n, CstNode::TypeReference(_))));
        assert!(cst_map.iter_type_packs().any(|(id, n)| id.is_some()
            && cst_map.find_type_pack(id) == Some(n)
            && matches!(n, CstNode::TypePackExplicit(_))));
        assert!(cst_map.iter_generic_types().any(|(id, n)| id.is_some()
            && cst_map.find_generic_type(id) == Some(n)
            && matches!(n, CstNode::GenericType(_))));
        assert!(cst_map.iter_generic_type_packs().any(|(id, n)| id.is_some()
            && cst_map.find_generic_type_pack(id) == Some(n)
            && matches!(n, CstNode::GenericTypePack(_))));
        assert!(cst_map.iter_attrs().any(|(id, n)| id.is_some()
            && cst_map.find_attr(id) == Some(n)
            && matches!(n, CstNode::Attr(a) if a.has_at)));

        // Regression check: `@native function f() end` produces 3 CST entries
        // (1 FuncId-keyed ExprFunction + 1 StatFunction + 1 Attr) and `iter()` yields all 3.
        let mut allocator = Allocator::allocator();
        let mut names = AstNameTable::new();
        let attr_src = "@native function f() end";
        let attr_res = Parser::parse(
            attr_src,
            attr_src.len(),
            &mut names,
            &mut allocator,
            ParseOptions {
                store_cst_data: true,
                ..Default::default()
            },
        );
        assert!(attr_res.errors.is_empty());
        assert_eq!(attr_res.cst_node_map.len(), 3);
        assert_eq!(attr_res.cst_node_map.nodes().len(), 3);
        assert_eq!(attr_res.cst_node_map.iter().count(), 3);
        assert_eq!(attr_res.cst_node_map.iter_funcs().count(), 1);
        assert_eq!(attr_res.cst_node_map.iter_stats().count(), 1);
        assert_eq!(attr_res.cst_node_map.iter_attrs().count(), 1);
        assert!(attr_res.cst_node_map.iter().any(|(key, node)| {
            matches!((key, node), (CstNodeKey::Func(id), CstNode::ExprFunction(_)) if id.is_some())
        }));
        assert!(attr_res.cst_node_map.iter().any(|(key, node)| {
            matches!((key, node), (CstNodeKey::Attr(id), CstNode::Attr(_)) if id.is_some())
        }));
        assert!(attr_res.cst_node_map.iter().any(|(key, node)| {
            matches!((key, node), (CstNodeKey::Stat(id), CstNode::StatFunction(_)) if id.is_some())
        }));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::Attr(a) if a.has_at)));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::Attr(a) if !a.has_at)));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ParametrizedAttr(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::ExprGroup(_))));
        assert!(nodes.iter().any(
            |n| matches!(n, CstNode::ExprConstantNumber(num) if num.value.as_ref() == b"123")
        ));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprConstantString(s) if s.source_string.as_ref() == b"block" && s.quote_style == QuoteStyle::QuotedRaw)));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprCall(c) if c.explicit_types.as_ref().is_some_and(|e| e.left_arrow_1_position.has_value()))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprCall(c) if c.explicit_types.is_none())));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::ExprIndexExpr(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprFunction(f) if !f.attr_lists.is_empty() || f.open_generics_position.has_value())));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprTable(t) if t.items.len() == 3)));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::ExprOp(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprTypeAssertion(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprIfElse(ie) if ie.is_else_if)));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprInterpString(s) if s.source_strings.len() == 2)));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::ExprExplicitTypeInstantiation(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::StatDo(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::StatRepeat(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::StatReturn(r) if r.comma_positions.len() == 3)));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::StatLocal(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::StatFor(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::StatForIn(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::StatAssign(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::StatCompoundAssign(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::StatFunction(f) if !f.attr_lists.is_empty())));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::StatLocalFunction(f) if !f.attr_lists.is_empty())));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::GenericType(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::GenericTypePack(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::StatTypeAlias(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::StatTypeFunction(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::TypeReference(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::TypeTable(t) if t.is_array)));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::TypeTable(t) if !t.is_array && t.items.iter().any(|i| i.kind == CstTypeTableItemKind::StringProperty && i.string_info.is_some()))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::TypeFunction(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::TypeTypeof(_))));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::TypeUnion(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::TypeIntersection(_))));
        assert!(nodes.iter().any(
            |n| matches!(n, CstNode::TypeSingletonString(s) if s.source_string.as_ref() == b"lit")
        ));
        assert!(nodes.iter().any(|n| matches!(n, CstNode::TypeGroup(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::TypePackExplicit(_))));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, CstNode::TypePackGeneric(_))));
    }

    #[test]
    fn cst_integer_literal_records_source_bytes() {
        struct FlagGuard;
        impl Drop for FlagGuard {
            fn drop(&mut self) {
                nux_luau_common::FFlag::LuauIntegerType2.pop_test_override();
            }
        }
        nux_luau_common::FFlag::LuauIntegerType2.push_test_override(true);
        let _guard = FlagGuard;

        let source = "local n = 1_000i";
        let mut allocator = Allocator::allocator();
        let mut names = AstNameTable::new();
        let result = Parser::parse(
            source,
            source.len(),
            &mut names,
            &mut allocator,
            ParseOptions {
                store_cst_data: true,
                ..Default::default()
            },
        );
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        assert!(result.cst_node_map.arena().as_slice().iter().any(|n| {
            matches!(n, CstNode::ExprConstantInteger(int_cst) if int_cst.value.as_ref() == b"1_000i")
        }));
    }

    #[test]
    fn cst_type_group_promoted_from_parenthesized_type_param() {
        // Exercises parse_type_params converting a parenthesized 1-element
        // AstTypePackExplicit into AstTypeGroup and copying close_parentheses_position
        // safely via CstNode::TypePackExplicit -> CstNode::TypeGroup.
        let source = "type T = Foo<(number) | string>";
        let mut allocator = Allocator::allocator();
        let mut names = AstNameTable::new();
        let options = ParseOptions {
            store_cst_data: true,
            ..Default::default()
        };
        let result = Parser::parse(source, source.len(), &mut names, &mut allocator, options);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        assert!(result.cst_node_map.arena().as_slice().iter().any(
            |n| matches!(n, CstNode::TypeGroup(g) if g.close_position == Position::new(0, 20))
        ));
    }

    #[test]
    fn fatal_parse_abort_inside_function_leaves_no_orphan_cst_nodes() {
        // Trigger the parser error limit inside an unfinished function body.
        let mut source = String::from("local function f()\n");
        for _ in 0..200 {
            source.push_str("local =\n");
        }
        source.push_str("end\n");

        let mut allocator = Allocator::allocator();
        let mut names = AstNameTable::new();
        let result = Parser::parse(
            &source,
            source.len(),
            &mut names,
            &mut allocator,
            ParseOptions {
                store_cst_data: true,
                ..Default::default()
            },
        );
        assert!(result.root.is_none(), "expected fatal parse abort");
        assert!(!result.errors.is_empty());
        assert_eq!(result.cst_node_map.len(), result.cst_node_map.nodes().len());
        assert_eq!(
            result.cst_node_map.nodes().len(),
            result.cst_node_map.iter().count()
        );
        assert!(!result
            .cst_node_map
            .nodes()
            .iter()
            .any(|n| matches!(n, CstNode::ExprFunction(_))));
    }

    #[test]
    fn cst_nested_functions_and_expressions_stay_within_2mib_worker_stack() {
        let handle = std::thread::Builder::new()
            .name("luau-ast-cst-stack-budget".to_string())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut fn_src = String::new();
                for _ in 0..200 {
                    fn_src.push_str("local function f(a: number)\n");
                }
                fn_src.push_str("return 1\n");
                for _ in 0..200 {
                    fn_src.push_str("end\n");
                }

                let mut allocator = Allocator::allocator();
                let mut names = AstNameTable::new();
                let result = Parser::parse(
                    &fn_src,
                    fn_src.len(),
                    &mut names,
                    &mut allocator,
                    ParseOptions {
                        store_cst_data: true,
                        ..Default::default()
                    },
                );
                assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
                assert!(!result.cst_node_map.is_empty());

                let expr_src = format!("local x = {}1{}", "(".repeat(250), ")".repeat(250));
                let mut allocator2 = Allocator::allocator();
                let mut names2 = AstNameTable::new();
                let result2 = Parser::parse(
                    &expr_src,
                    expr_src.len(),
                    &mut names2,
                    &mut allocator2,
                    ParseOptions {
                        store_cst_data: true,
                        ..Default::default()
                    },
                );
                assert!(result2.errors.is_empty(), "errors: {:?}", result2.errors);
                assert!(!result2.cst_node_map.is_empty());

                // Deeply nested generic method calls with `typeof(...)` type arguments:
                // exercises `parse_expr -> parse_primary_expr -> parse_method_call ->
                // parse_type_instantiation_expr -> parse_type_params ->
                // parse_simple_type_typeof -> parse_expr` on a 2 MiB debug stack.
                let method_depth = 425;
                let method_src = format!(
                    "return {}nil{}",
                    "a:b<<typeof(".repeat(method_depth),
                    ")>>()".repeat(method_depth)
                );

                for store_cst_data in [false, true] {
                    let mut alloc_m = Allocator::allocator();
                    let mut names_m = AstNameTable::new();
                    let res = Parser::parse(
                        &method_src,
                        method_src.len(),
                        &mut names_m,
                        &mut alloc_m,
                        ParseOptions {
                            store_cst_data,
                            ..Default::default()
                        },
                    );
                    assert!(
                        res.errors.is_empty(),
                        "nested generic method calls failed (store_cst_data={store_cst_data}): {:?}",
                        res.errors
                    );
                    if store_cst_data {
                        assert!(!res.cst_node_map.is_empty());
                    }
                }

                // Deeply nested explicit type instantiations: exercises
                // `parse_explicit_type_instantiation_expr -> parse_type_instantiation_expr ->
                // parse_type_params -> parse_simple_type_typeof -> parse_expr`.
                let inst_depth = 480;
                let inst_src = format!(
                    "return {}nil{}",
                    "f<<typeof(".repeat(inst_depth),
                    ")>>".repeat(inst_depth)
                );

                for store_cst_data in [false, true] {
                    let mut alloc_i = Allocator::allocator();
                    let mut names_i = AstNameTable::new();
                    let res = Parser::parse(
                        &inst_src,
                        inst_src.len(),
                        &mut names_i,
                        &mut alloc_i,
                        ParseOptions {
                            store_cst_data,
                            ..Default::default()
                        },
                    );
                    assert!(
                        res.errors.is_empty(),
                        "nested explicit type instantiations failed (store_cst_data={store_cst_data}): {:?}",
                        res.errors
                    );
                    if store_cst_data {
                        assert!(!res.cst_node_map.is_empty());
                    }
                }
            })
            .expect("spawn cst stack-budget worker thread");
        handle
            .join()
            .expect("cst stack-budget worker thread panicked");
    }
}
