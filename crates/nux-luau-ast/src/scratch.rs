use crate::arena::{
    AstSlice, AttrId, ExprId, GenericTypeId, GenericTypePackId, LocalId, StatId, TypeId,
};
use crate::cst::{CstAttrList, CstExprTableItem, CstTypeTableItem};
use crate::records::ast_array::AstArray;
use crate::records::ast_declared_extern_type_property::AstDeclaredExternTypeProperty;
use crate::records::ast_expr_table;
use crate::records::ast_table_prop::AstTableProp;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::binding::Binding;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::type_aliases::ast_argument_name::AstArgumentName;
use crate::type_aliases::ast_class_member::AstClassMember;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::marker::PhantomData;

/// Marker trait identifying a reusable LIFO scratch `Vec` on [`Parser`].
pub(crate) trait ScratchSlot: Copy {
    type Item;

    fn vec<'a>(parser: &'a Parser<'_, '_>) -> &'a Vec<Self::Item>;
    fn vec_mut<'a>(parser: &'a mut Parser<'_, '_>) -> &'a mut Vec<Self::Item>;
}

macro_rules! define_scratch_slot {
    ($name:ident, $field:ident, $item:ty) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) struct $name;

        impl ScratchSlot for $name {
            type Item = $item;

            #[inline]
            fn vec<'a>(parser: &'a Parser<'_, '_>) -> &'a Vec<Self::Item> {
                &parser.$field
            }

            #[inline]
            fn vec_mut<'a>(parser: &'a mut Parser<'_, '_>) -> &'a mut Vec<Self::Item> {
                &mut parser.$field
            }
        }
    };
}

define_scratch_slot!(ScratchAttr, scratch_attr, AttrId);
define_scratch_slot!(ScratchStat, scratch_stat, StatId);
define_scratch_slot!(ScratchString, scratch_string, AstSlice<u8>);
define_scratch_slot!(ScratchString2, scratch_string_2, Box<[u8]>);
define_scratch_slot!(ScratchExpr, scratch_expr, ExprId);
define_scratch_slot!(ScratchExprAux, scratch_expr_aux, ExprId);
define_scratch_slot!(ScratchBinding, scratch_binding, Binding);
define_scratch_slot!(ScratchLocal, scratch_local, LocalId);
define_scratch_slot!(
    ScratchTableTypeProps,
    scratch_table_type_props,
    AstTableProp
);
define_scratch_slot!(
    ScratchCstTableTypeProps,
    scratch_cst_table_type_props,
    CstTypeTableItem
);
define_scratch_slot!(ScratchType, scratch_type, TypeId);
define_scratch_slot!(ScratchTypeOrPack, scratch_type_or_pack, AstTypeOrPack);
define_scratch_slot!(
    ScratchDeclaredClassProps,
    scratch_declared_class_props,
    AstDeclaredExternTypeProperty
);
define_scratch_slot!(
    ScratchClassDeclarations,
    scratch_class_declarations,
    AstClassMember
);
define_scratch_slot!(ScratchItem, scratch_item, ast_expr_table::Item);
define_scratch_slot!(ScratchCstItem, scratch_cst_item, CstExprTableItem);
define_scratch_slot!(ScratchArgName, scratch_arg_name, AstArgumentName);
define_scratch_slot!(ScratchGenericTypes, scratch_generic_types, GenericTypeId);
define_scratch_slot!(
    ScratchGenericTypePacks,
    scratch_generic_type_packs,
    GenericTypePackId
);
define_scratch_slot!(
    ScratchOptArgName,
    scratch_opt_arg_name,
    Option<AstArgumentName>
);
define_scratch_slot!(ScratchPosition, scratch_position, Position);
define_scratch_slot!(ScratchPosition2, scratch_position_2, Position);
define_scratch_slot!(ScratchCstAttrList, scratch_cst_attr_list, CstAttrList);

/// Selector for helpers that can append expressions into either `scratch_expr`
/// or `scratch_expr_aux`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExprScratch {
    Primary,
    Aux,
}

/// Selector for helpers that can append CST positions into either
/// `scratch_position` or `scratch_position_2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PositionScratch {
    Primary,
    Secondary,
}

/// Starting index of an active LIFO scratch slice inside `Parser`'s `S` vector.
///
/// `Copy` and 8 bytes wide so recursive parser frames keep minimal stack size.
#[derive(Debug)]
pub(crate) struct ScratchMark<S: ScratchSlot> {
    start: usize,
    _marker: PhantomData<S>,
}

impl<S: ScratchSlot> Clone for ScratchMark<S> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: ScratchSlot> Copy for ScratchMark<S> {}

impl<S: ScratchSlot> ScratchMark<S> {
    #[inline]
    fn new(start: usize) -> Self {
        Self {
            start,
            _marker: PhantomData,
        }
    }
}

/// Closed `[start, end)` range inside `Parser`'s `S` scratch vector, used when
/// a single frame opens a second consecutive slice on the same scratch vector
/// (e.g. `parse_assignment` storing LHS and RHS comma positions in
/// `scratch_position`).
#[derive(Debug)]
pub(crate) struct ScratchRange<S: ScratchSlot> {
    start: usize,
    end: usize,
    _marker: PhantomData<S>,
}

impl<S: ScratchSlot> Clone for ScratchRange<S> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: ScratchSlot> Copy for ScratchRange<S> {}

/// Single-slot RAII guard that truncates `Parser`'s `S` scratch vector back to
/// `start` on every scope exit (normal return, early `return Ok(...)`, or `?`
/// `ParseAbort`).
///
/// Call [`Self::parser`] once to bind `&mut Parser` directly rather than going
/// through `DerefMut` on every statement — that avoids per-call MIR reborrow
/// temporaries in unoptimized debug frames.
pub(crate) struct ScratchGuard<'a, 'src, 'names, S: ScratchSlot> {
    parser: &'a mut Parser<'src, 'names>,
    start: usize,
    _marker: PhantomData<S>,
}

impl<'src, 'names, S: ScratchSlot> ScratchGuard<'_, 'src, 'names, S> {
    #[inline]
    pub(crate) fn mark(&self) -> ScratchMark<S> {
        ScratchMark::new(self.start)
    }

    #[inline]
    pub(crate) fn parser(&mut self) -> &mut Parser<'src, 'names> {
        self.parser
    }
}

impl<S: ScratchSlot> Drop for ScratchGuard<'_, '_, '_, S> {
    #[inline]
    fn drop(&mut self) {
        let vec = S::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec.len() >= self.start);
        vec.truncate(self.start);
    }
}

/// Two-slot RAII guard (24 bytes total vs 48 bytes for two `TempVector`s).
pub(crate) struct ScratchGuard2<'a, 'src, 'names, S1: ScratchSlot, S2: ScratchSlot> {
    parser: &'a mut Parser<'src, 'names>,
    start1: usize,
    start2: usize,
    _marker: PhantomData<(S1, S2)>,
}

impl<'src, 'names, S1: ScratchSlot, S2: ScratchSlot> ScratchGuard2<'_, 'src, 'names, S1, S2> {
    #[inline]
    pub(crate) fn marks(&self) -> (ScratchMark<S1>, ScratchMark<S2>) {
        (ScratchMark::new(self.start1), ScratchMark::new(self.start2))
    }

    #[inline]
    pub(crate) fn parser(&mut self) -> &mut Parser<'src, 'names> {
        self.parser
    }
}

impl<S1: ScratchSlot, S2: ScratchSlot> Drop for ScratchGuard2<'_, '_, '_, S1, S2> {
    #[inline]
    fn drop(&mut self) {
        let vec2 = S2::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec2.len() >= self.start2);
        vec2.truncate(self.start2);
        let vec1 = S1::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec1.len() >= self.start1);
        vec1.truncate(self.start1);
    }
}

/// Three-slot RAII guard (32 bytes total vs 72 bytes for three `TempVector`s).
pub(crate) struct ScratchGuard3<'a, 'src, 'names, S1: ScratchSlot, S2: ScratchSlot, S3: ScratchSlot>
{
    parser: &'a mut Parser<'src, 'names>,
    start1: usize,
    start2: usize,
    start3: usize,
    _marker: PhantomData<(S1, S2, S3)>,
}

impl<'src, 'names, S1: ScratchSlot, S2: ScratchSlot, S3: ScratchSlot>
    ScratchGuard3<'_, 'src, 'names, S1, S2, S3>
{
    #[inline]
    pub(crate) fn marks(&self) -> (ScratchMark<S1>, ScratchMark<S2>, ScratchMark<S3>) {
        (
            ScratchMark::new(self.start1),
            ScratchMark::new(self.start2),
            ScratchMark::new(self.start3),
        )
    }

    #[inline]
    pub(crate) fn parser(&mut self) -> &mut Parser<'src, 'names> {
        self.parser
    }
}

impl<S1: ScratchSlot, S2: ScratchSlot, S3: ScratchSlot> Drop
    for ScratchGuard3<'_, '_, '_, S1, S2, S3>
{
    #[inline]
    fn drop(&mut self) {
        let vec3 = S3::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec3.len() >= self.start3);
        vec3.truncate(self.start3);
        let vec2 = S2::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec2.len() >= self.start2);
        vec2.truncate(self.start2);
        let vec1 = S1::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec1.len() >= self.start1);
        vec1.truncate(self.start1);
    }
}

/// Four-slot RAII guard (40 bytes total vs 96 bytes for four `TempVector`s).
pub(crate) struct ScratchGuard4<
    'a,
    'src,
    'names,
    S1: ScratchSlot,
    S2: ScratchSlot,
    S3: ScratchSlot,
    S4: ScratchSlot,
> {
    parser: &'a mut Parser<'src, 'names>,
    start1: usize,
    start2: usize,
    start3: usize,
    start4: usize,
    _marker: PhantomData<(S1, S2, S3, S4)>,
}

impl<'src, 'names, S1: ScratchSlot, S2: ScratchSlot, S3: ScratchSlot, S4: ScratchSlot>
    ScratchGuard4<'_, 'src, 'names, S1, S2, S3, S4>
{
    #[inline]
    pub(crate) fn marks(
        &self,
    ) -> (
        ScratchMark<S1>,
        ScratchMark<S2>,
        ScratchMark<S3>,
        ScratchMark<S4>,
    ) {
        (
            ScratchMark::new(self.start1),
            ScratchMark::new(self.start2),
            ScratchMark::new(self.start3),
            ScratchMark::new(self.start4),
        )
    }

    #[inline]
    pub(crate) fn parser(&mut self) -> &mut Parser<'src, 'names> {
        self.parser
    }
}

impl<S1: ScratchSlot, S2: ScratchSlot, S3: ScratchSlot, S4: ScratchSlot> Drop
    for ScratchGuard4<'_, '_, '_, S1, S2, S3, S4>
{
    #[inline]
    fn drop(&mut self) {
        let vec4 = S4::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec4.len() >= self.start4);
        vec4.truncate(self.start4);
        let vec3 = S3::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec3.len() >= self.start3);
        vec3.truncate(self.start3);
        let vec2 = S2::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec2.len() >= self.start2);
        vec2.truncate(self.start2);
        let vec1 = S1::vec_mut(self.parser);
        nux_luau_common::LUAU_ASSERT!(vec1.len() >= self.start1);
        vec1.truncate(self.start1);
    }
}

impl<'src, 'names> Parser<'src, 'names> {
    #[inline]
    pub(crate) fn scratch_guard<S: ScratchSlot>(&mut self) -> ScratchGuard<'_, 'src, 'names, S> {
        let start = S::vec(self).len();
        ScratchGuard {
            parser: self,
            start,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub(crate) fn scratch_guard2<S1: ScratchSlot, S2: ScratchSlot>(
        &mut self,
    ) -> ScratchGuard2<'_, 'src, 'names, S1, S2> {
        let start1 = S1::vec(self).len();
        let start2 = S2::vec(self).len();
        ScratchGuard2 {
            parser: self,
            start1,
            start2,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub(crate) fn scratch_guard3<S1: ScratchSlot, S2: ScratchSlot, S3: ScratchSlot>(
        &mut self,
    ) -> ScratchGuard3<'_, 'src, 'names, S1, S2, S3> {
        let start1 = S1::vec(self).len();
        let start2 = S2::vec(self).len();
        let start3 = S3::vec(self).len();
        ScratchGuard3 {
            parser: self,
            start1,
            start2,
            start3,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub(crate) fn scratch_guard4<
        S1: ScratchSlot,
        S2: ScratchSlot,
        S3: ScratchSlot,
        S4: ScratchSlot,
    >(
        &mut self,
    ) -> ScratchGuard4<'_, 'src, 'names, S1, S2, S3, S4> {
        let start1 = S1::vec(self).len();
        let start2 = S2::vec(self).len();
        let start3 = S3::vec(self).len();
        let start4 = S4::vec(self).len();
        ScratchGuard4 {
            parser: self,
            start1,
            start2,
            start3,
            start4,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub(crate) fn scratch_push<S: ScratchSlot>(&mut self, _mark: ScratchMark<S>, item: S::Item) {
        S::vec_mut(self).push(item);
    }

    #[inline]
    pub(crate) fn scratch_slice<S: ScratchSlot>(&self, mark: ScratchMark<S>) -> &[S::Item] {
        S::vec(self).get(mark.start..).unwrap_or(&[])
    }

    #[inline]
    pub(crate) fn scratch_len<S: ScratchSlot>(&self, mark: ScratchMark<S>) -> usize {
        S::vec(self).len().saturating_sub(mark.start)
    }

    #[inline]
    pub(crate) fn scratch_is_empty<S: ScratchSlot>(&self, mark: ScratchMark<S>) -> bool {
        self.scratch_len(mark) == 0
    }

    #[inline]
    pub(crate) fn scratch_first<S: ScratchSlot>(&self, mark: ScratchMark<S>) -> Option<&S::Item> {
        self.scratch_slice(mark).first()
    }

    #[inline]
    pub(crate) fn scratch_last<S: ScratchSlot>(&self, mark: ScratchMark<S>) -> Option<&S::Item> {
        self.scratch_slice(mark).last()
    }

    #[inline]
    pub(crate) fn scratch_get<S: ScratchSlot>(
        &self,
        mark: ScratchMark<S>,
        index: usize,
    ) -> Option<&S::Item> {
        self.scratch_slice(mark).get(index)
    }

    #[inline]
    pub(crate) fn scratch_range<S: ScratchSlot>(&self, mark: ScratchMark<S>) -> ScratchRange<S> {
        ScratchRange {
            start: mark.start,
            end: S::vec(self).len(),
            _marker: PhantomData,
        }
    }

    #[inline]
    pub(crate) fn copy_scratch<S: ScratchSlot>(&mut self, mark: ScratchMark<S>) -> AstArray<S::Item>
    where
        S::Item: Clone,
    {
        let allocator = self.allocator;
        let data = S::vec(self).get(mark.start..).unwrap_or(&[]);
        crate::methods::parser_copy_parser::copy_slice_with_allocator(allocator, data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_attrs(
        &mut self,
        mark: ScratchMark<ScratchAttr>,
    ) -> AstSlice<AttrId> {
        let data = self.scratch_attr.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_attr_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_locals(
        &mut self,
        mark: ScratchMark<ScratchLocal>,
    ) -> AstSlice<LocalId> {
        let data = self.scratch_local.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_local_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_types(
        &mut self,
        mark: ScratchMark<ScratchType>,
    ) -> AstSlice<TypeId> {
        let data = self.scratch_type.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_type_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_type_or_packs(
        &mut self,
        mark: ScratchMark<ScratchTypeOrPack>,
    ) -> AstSlice<AstTypeOrPack> {
        let data = self.scratch_type_or_pack.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_type_or_pack_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_generic_types(
        &mut self,
        mark: ScratchMark<ScratchGenericTypes>,
    ) -> AstSlice<GenericTypeId> {
        let data = self.scratch_generic_types.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_generic_type_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_generic_type_packs(
        &mut self,
        mark: ScratchMark<ScratchGenericTypePacks>,
    ) -> AstSlice<GenericTypePackId> {
        let data = self
            .scratch_generic_type_packs
            .get(mark.start..)
            .unwrap_or(&[]);
        self.arena.alloc_generic_type_pack_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_table_props(
        &mut self,
        mark: ScratchMark<ScratchTableTypeProps>,
    ) -> AstSlice<AstTableProp> {
        let data = self
            .scratch_table_type_props
            .get(mark.start..)
            .unwrap_or(&[]);
        self.arena.alloc_table_prop_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_opt_arg_names(
        &mut self,
        mark: ScratchMark<ScratchOptArgName>,
    ) -> AstSlice<Option<AstArgumentName>> {
        let data = self.scratch_opt_arg_name.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_opt_arg_name_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_arg_names(
        &mut self,
        mark: ScratchMark<ScratchArgName>,
    ) -> AstSlice<AstArgumentName> {
        let data = self.scratch_arg_name.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_arg_name_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_stats(
        &mut self,
        mark: ScratchMark<ScratchStat>,
    ) -> AstSlice<StatId> {
        let data = self.scratch_stat.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_stat_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_declared_extern_type_props(
        &mut self,
        mark: ScratchMark<ScratchDeclaredClassProps>,
    ) -> AstSlice<AstDeclaredExternTypeProperty> {
        let data = self
            .scratch_declared_class_props
            .get(mark.start..)
            .unwrap_or(&[]);
        self.arena.alloc_declared_extern_type_prop_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_class_members(
        &mut self,
        mark: ScratchMark<ScratchClassDeclarations>,
    ) -> AstSlice<AstClassMember> {
        let data = self
            .scratch_class_declarations
            .get(mark.start..)
            .unwrap_or(&[]);
        self.arena.alloc_class_member_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_exprs(
        &mut self,
        mark: ScratchMark<ScratchExpr>,
    ) -> AstSlice<ExprId> {
        let data = self.scratch_expr.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_expr_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_exprs_aux(
        &mut self,
        mark: ScratchMark<ScratchExprAux>,
    ) -> AstSlice<ExprId> {
        let data = self.scratch_expr_aux.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_expr_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_items(
        &mut self,
        mark: ScratchMark<ScratchItem>,
    ) -> AstSlice<ast_expr_table::Item> {
        let data = self.scratch_item.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_table_item_slice(data)
    }

    #[inline(never)]
    pub(crate) fn copy_scratch_strings(
        &mut self,
        mark: ScratchMark<ScratchString>,
    ) -> AstSlice<AstSlice<u8>> {
        let data = self.scratch_string.get(mark.start..).unwrap_or(&[]);
        self.arena.alloc_string_slice(data)
    }

    #[inline]
    pub(crate) fn copy_scratch_range<S: ScratchSlot>(
        &mut self,
        range: ScratchRange<S>,
    ) -> AstArray<S::Item>
    where
        S::Item: Clone,
    {
        let allocator = self.allocator;
        let data = S::vec(self).get(range.start..range.end).unwrap_or(&[]);
        crate::methods::parser_copy_parser::copy_slice_with_allocator(allocator, data)
    }

    #[inline]
    pub(crate) fn copy_scratch_boxed<S: ScratchSlot>(&self, mark: ScratchMark<S>) -> Box<[S::Item]>
    where
        S::Item: Clone,
    {
        let data = self.scratch_slice(mark);
        if data.is_empty() {
            Box::default()
        } else {
            data.to_vec().into_boxed_slice()
        }
    }

    #[inline]
    pub(crate) fn copy_scratch_range_boxed<S: ScratchSlot>(
        &self,
        range: ScratchRange<S>,
    ) -> Box<[S::Item]>
    where
        S::Item: Clone,
    {
        let data = S::vec(self).get(range.start..range.end).unwrap_or(&[]);
        if data.is_empty() {
            Box::default()
        } else {
            data.to_vec().into_boxed_slice()
        }
    }

    #[inline]
    pub(crate) fn take_scratch_boxed<S: ScratchSlot>(
        &mut self,
        mark: ScratchMark<S>,
    ) -> Box<[S::Item]> {
        let vec = S::vec_mut(self);
        let start = mark.start.min(vec.len());
        if start == vec.len() {
            Box::default()
        } else {
            vec.drain(start..).collect::<Vec<_>>().into_boxed_slice()
        }
    }

    #[inline]
    pub(crate) fn push_expr_scratch(&mut self, slot: ExprScratch, expr: ExprId) {
        match slot {
            ExprScratch::Primary => self.scratch_expr.push(expr),
            ExprScratch::Aux => self.scratch_expr_aux.push(expr),
        }
    }

    #[inline]
    pub(crate) fn push_position_scratch(&mut self, slot: PositionScratch, pos: Position) {
        match slot {
            PositionScratch::Primary => self.scratch_position.push(pos),
            PositionScratch::Secondary => self.scratch_position_2.push(pos),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::allocator::Allocator;
    use crate::records::ast_name_table::AstNameTable;
    use crate::records::location::Location;
    use crate::records::parse_options::ParseOptions;
    use crate::records::parser::ParseAbort;

    fn assert_all_scratch_empty(parser: &Parser<'_, '_>) {
        assert!(parser.scratch_attr.is_empty());
        assert!(parser.scratch_stat.is_empty());
        assert!(parser.scratch_string.is_empty());
        assert!(parser.scratch_string_2.is_empty());
        assert!(parser.scratch_expr.is_empty());
        assert!(parser.scratch_expr_aux.is_empty());
        assert!(parser.scratch_binding.is_empty());
        assert!(parser.scratch_local.is_empty());
        assert!(parser.scratch_table_type_props.is_empty());
        assert!(parser.scratch_cst_table_type_props.is_empty());
        assert!(parser.scratch_type.is_empty());
        assert!(parser.scratch_type_or_pack.is_empty());
        assert!(parser.scratch_declared_class_props.is_empty());
        assert!(parser.scratch_class_declarations.is_empty());
        assert!(parser.scratch_item.is_empty());
        assert!(parser.scratch_cst_item.is_empty());
        assert!(parser.scratch_arg_name.is_empty());
        assert!(parser.scratch_generic_types.is_empty());
        assert!(parser.scratch_generic_type_packs.is_empty());
        assert!(parser.scratch_opt_arg_name.is_empty());
        assert!(parser.scratch_position.is_empty());
        assert!(parser.scratch_position_2.is_empty());
        assert!(parser.scratch_cst_attr_list.is_empty());
    }

    #[test]
    fn scratch_guard_truncates_across_nesting_early_return_and_abort() {
        let mut allocator = Allocator::allocator();
        let mut names = AstNameTable::new();
        let mut parser = Parser::new("", &mut names, &mut allocator, ParseOptions::default());

        {
            let mut outer_guard = parser.scratch_guard::<ScratchPosition>();
            let outer_mark = outer_guard.mark();
            let outer = outer_guard.parser();
            outer.scratch_push(outer_mark, Position::new(1, 0));

            // Nested frame returning early via Err(ParseAbort) must restore outer slice.
            let aborted: Result<(), ParseAbort> = {
                let mut inner_guard = outer.scratch_guard::<ScratchPosition>();
                let inner_mark = inner_guard.mark();
                let inner = inner_guard.parser();
                inner.scratch_push(inner_mark, Position::new(2, 0));
                inner.scratch_push(inner_mark, Position::new(3, 0));
                assert_eq!(inner.scratch_len(inner_mark), 2);
                Err(inner.abort_parse(Location::default(), alloc::string::String::from("abort")))
            };
            assert!(aborted.is_err());
            assert_eq!(outer.scratch_slice(outer_mark), &[Position::new(1, 0)]);

            // Consecutive range + second guard on the same scratch vector (parse_assignment pattern).
            let first_range = outer.scratch_range(outer_mark);
            {
                let mut second_guard = outer.scratch_guard::<ScratchPosition>();
                let second_mark = second_guard.mark();
                let second = second_guard.parser();
                second.scratch_push(second_mark, Position::new(4, 0));
                second.scratch_push(second_mark, Position::new(5, 0));

                let copied_first = second.copy_scratch_range(first_range);
                let copied_second = second.copy_scratch(second_mark);
                assert_eq!(copied_first.as_slice(), &[Position::new(1, 0)]);
                assert_eq!(
                    copied_second.as_slice(),
                    &[Position::new(4, 0), Position::new(5, 0)]
                );
                assert_eq!(
                    second.copy_scratch_range_boxed(first_range).as_ref(),
                    &[Position::new(1, 0)]
                );
                assert_eq!(
                    second.copy_scratch_boxed(second_mark).as_ref(),
                    &[Position::new(4, 0), Position::new(5, 0)]
                );
                assert_eq!(
                    second.take_scratch_boxed(second_mark).as_ref(),
                    &[Position::new(4, 0), Position::new(5, 0)]
                );
                assert!(second.scratch_is_empty(second_mark));
            }
            assert_eq!(outer.scratch_slice(outer_mark), &[Position::new(1, 0)]);
        }

        assert_all_scratch_empty(&parser);
    }

    #[test]
    fn parser_leaves_all_scratch_vectors_empty_with_cst_errors_and_abort() {
        let clean_source = r#"
@[deprecated { use = "newFn", reason = "old" }, native]
local function outer<T, U...>(a: number, b: (x: string, ...boolean) -> (number, string), ...: number): (T, (y: number) -> boolean)
    local x, y = `hello {1 + 2} world`, { [1] = a, k = b }
    x, y = y, x
    for i, v in pairs(y) do
        local f = @[checked] function(p: { [string]: number, read q: boolean | string? })
            return p:foo<<number, string>>(i, v)
        end
        return f
    end
end
type Alias<A = number, B... = ...string> = (a: A, B...) -> A | boolean
"#;

        let recovery_source = r#"
@[]
local function bad(a, )
    local s = `bad \xZZ escape {1}`
    local t = { a = `double {{brace}}`, b = (1, ) }
    return s, t
end
declare function f(a, b: number)
"#;

        for store_cst_data in [false, true] {
            let mut allocator = Allocator::allocator();
            let mut names = AstNameTable::new();
            let options = ParseOptions {
                store_cst_data,
                allow_declaration_syntax: true,
                ..Default::default()
            };
            let mut parser = Parser::new(clean_source, &mut names, &mut allocator, options);
            let parsed = parser.parse_chunk();
            assert!(parsed.is_ok(), "clean fixture should not abort");
            assert!(
                parser.parse_errors.is_empty(),
                "clean fixture should parse without diagnostics (store_cst_data={store_cst_data}): {:?}",
                parser.parse_errors
            );
            assert_all_scratch_empty(&parser);
        }

        for store_cst_data in [false, true] {
            let mut allocator = Allocator::allocator();
            let mut names = AstNameTable::new();
            let options = ParseOptions {
                store_cst_data,
                allow_declaration_syntax: true,
                ..Default::default()
            };
            let mut parser = Parser::new(recovery_source, &mut names, &mut allocator, options);
            let parsed = parser.parse_chunk();
            assert!(
                parsed.is_ok(),
                "recovery fixture should recover without abort"
            );
            assert!(
                !parser.parse_errors.is_empty(),
                "recovery fixture should record diagnostics"
            );
            assert_all_scratch_empty(&parser);
        }

        // Fatal ParseAbort via deep recursion inside nested tables/types must also unwind cleanly.
        let deep = format!("local x = {}{}", "{".repeat(1200), "}".repeat(1200));
        let mut allocator = Allocator::allocator();
        let mut names = AstNameTable::new();
        let options = ParseOptions {
            store_cst_data: true,
            ..Default::default()
        };
        let mut parser = Parser::new(&deep, &mut names, &mut allocator, options);
        let res = parser.parse_chunk();
        assert!(res.is_err());
        assert_all_scratch_empty(&parser);
    }

    #[test]
    fn recursive_return_types_and_for_loops_stay_within_2mib_worker_stack() {
        // Verify recursive parser frames guarded by ScratchGuard* reach Luau's
        // recursion limit cleanly on a default 2 MiB Rust worker thread stack
        // (even in unoptimized debug builds).
        let handle = std::thread::Builder::new()
            .name("luau-ast-stack-budget".to_string())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                // Deeply nested function return types: `type T = () -> () -> ... -> number`
                // Exercises `parse_return_type -> parse_function_type_tail -> parse_return_type`
                // all the way to Luau's recursion limit without overflowing a 2 MiB debug stack.
                let depth = 1100;
                let mut fn_type_src = String::from("type T = ");
                for _ in 0..depth {
                    fn_type_src.push_str("() -> ");
                }
                fn_type_src.push_str("number");

                for store_cst_data in [false, true] {
                    let mut allocator = Allocator::allocator();
                    let mut names = AstNameTable::new();
                    let options = ParseOptions {
                        store_cst_data,
                        ..Default::default()
                    };
                    let mut parser = Parser::new(&fn_type_src, &mut names, &mut allocator, options);
                    let res = parser.parse_chunk();
                    assert!(
                        res.is_err(),
                        "expected recursion-limit ParseAbort for depth={depth} (store_cst_data={store_cst_data})"
                    );
                    assert_all_scratch_empty(&parser);
                }

                // Deeply nested generic `for` loops: exercises `parse_for -> parse_block -> parse_for`.
                let for_depth = 450;
                let mut for_src = String::new();
                for _ in 0..for_depth {
                    for_src.push_str("for k, v in pairs(t) do\n");
                }
                for _ in 0..for_depth {
                    for_src.push_str("end\n");
                }

                for store_cst_data in [false, true] {
                    let mut allocator = Allocator::allocator();
                    let mut names = AstNameTable::new();
                    let options = ParseOptions {
                        store_cst_data,
                        ..Default::default()
                    };
                    let mut parser = Parser::new(&for_src, &mut names, &mut allocator, options);
                    let res = parser.parse_chunk();
                    assert!(
                        res.is_ok(),
                        "expected nested for loops (depth={for_depth}) to parse cleanly (store_cst_data={store_cst_data})"
                    );
                    assert!(
                        parser.parse_errors.is_empty(),
                        "expected no parse errors for nested for loops"
                    );
                    assert_all_scratch_empty(&parser);
                }
            })
            .expect("spawn stack-budget worker thread");
        handle.join().expect("stack-budget worker thread panicked");
    }
}
