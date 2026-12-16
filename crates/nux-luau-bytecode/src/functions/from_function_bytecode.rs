extern crate alloc;
use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_vm_const::{BcVmConst, BcVmConstValue};
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::records::class_shape::ClassShape;
use crate::records::debug_local_bytecode_graph::DebugLocal;
use crate::records::table_shape::TableShape;
use crate::records::typed_local_bytecode_graph::TypedLocal;
use crate::type_aliases::comp_time_bc_function::CompTimeBcFunction;
use crate::type_aliases::instruction::Instruction;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::option::Option;
use nux_luau_common::enums::luau_bytecode_tag::LuauBytecodeTag;
use nux_luau_common::enums::luau_bytecode_type::{LuauBytecodeType, LBC_TYPE_NIL};
use nux_luau_common::enums::luau_feedback_type::LuauFeedbackType;
use nux_luau_common::functions::read::try_read;
use nux_luau_common::functions::read_var_int::try_read_var_int;
use nux_luau_common::functions::read_var_int_64::try_read_var_int_64;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

#[allow(non_upper_case_globals)]
const LBC_CONSTANT_NIL: u8 = LuauBytecodeTag::LBC_CONSTANT_NIL.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_BOOLEAN: u8 = LuauBytecodeTag::LBC_CONSTANT_BOOLEAN.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_NUMBER: u8 = LuauBytecodeTag::LBC_CONSTANT_NUMBER.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_STRING: u8 = LuauBytecodeTag::LBC_CONSTANT_STRING.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_IMPORT: u8 = LuauBytecodeTag::LBC_CONSTANT_IMPORT.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_TABLE: u8 = LuauBytecodeTag::LBC_CONSTANT_TABLE.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_CLOSURE: u8 = LuauBytecodeTag::LBC_CONSTANT_CLOSURE.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_VECTOR: u8 = LuauBytecodeTag::LBC_CONSTANT_VECTOR.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_TABLE_WITH_CONSTANTS: u8 =
    LuauBytecodeTag::LBC_CONSTANT_TABLE_WITH_CONSTANTS.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_INTEGER: u8 = LuauBytecodeTag::LBC_CONSTANT_INTEGER.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_VECTORD: u8 = LuauBytecodeTag::LBC_CONSTANT_VECTORD.0 as u8;
#[allow(non_upper_case_globals)]
const LBC_CONSTANT_CLASS_SHAPE: u8 = LuauBytecodeTag::LBC_CONSTANT_CLASS_SHAPE.0 as u8;

/// Chunk-scoped string table for decoding one or more functions with
/// [`from_function_bytecode`].
///
/// Referenced string-table entries are materialized into `Arc<[u8]>` lazily at
/// most once per table and shared across all decoded functions.
#[derive(Debug, Clone)]
pub struct DecodedStringTable<'a> {
    strings: &'a [&'a [u8]],
    cache: alloc::collections::BTreeMap<usize, Arc<[u8]>>,
    empty: Arc<[u8]>,
}

impl<'a> DecodedStringTable<'a> {
    pub fn new(strings: &'a [&'a [u8]]) -> Self {
        Self {
            strings,
            cache: alloc::collections::BTreeMap::new(),
            empty: Arc::default(),
        }
    }

    pub fn get_or_intern(&mut self, string_id: usize) -> Option<Arc<[u8]>> {
        if string_id == 0 {
            return Some(Arc::clone(&self.empty));
        }
        let idx = string_id.checked_sub(1)?;
        if let Some(existing) = self.cache.get(&idx) {
            return Some(Arc::clone(existing));
        }
        let bytes = *self.strings.get(idx)?;
        if bytes.is_empty() {
            return Some(Arc::clone(&self.empty));
        }
        let owned: Arc<[u8]> = Arc::from(bytes);
        self.cache.insert(idx, Arc::clone(&owned));
        Some(owned)
    }
}

pub fn from_function_bytecode(
    bytecode: Vec<u8>,
    strings: &mut DecodedStringTable<'_>,
) -> Option<CompTimeBcFunction> {
    let data = bytecode.as_slice();
    let mut offset = 0usize;

    let mut read_shared_string = |offset: &mut usize| -> Option<Arc<[u8]>> {
        let string_id = try_read_var_int(data, offset)? as usize;
        strings.get_or_intern(string_id)
    };

    let mut fn_ = BcFunction {
        maxstacksize: try_read::<u8>(data, &mut offset)?,
        numparams: try_read::<u8>(data, &mut offset)?,
        nups: try_read::<u8>(data, &mut offset)?,
        is_vararg: try_read::<u8>(data, &mut offset)? != 0,
        flags: try_read::<u8>(data, &mut offset)?,
        ..BcFunction::default()
    };

    let types_size = try_read_var_int(data, &mut offset)?;
    if types_size > 0 {
        let type_info_size = try_read_var_int(data, &mut offset)?;
        let typed_upval_size = try_read_var_int(data, &mut offset)?;
        let typed_local_size = try_read_var_int(data, &mut offset)?;

        let end = offset.checked_add(type_info_size as usize)?;
        let type_info = data.get(offset..end)?;
        fn_.type_info = type_info.to_vec();
        offset = end;

        let upval_count = typed_upval_size as usize;
        fn_.upvalue_types.clear();
        fn_.upvalue_types
            .reserve(upval_count.min(data.len().saturating_sub(offset)));
        for _ in 0..upval_count {
            let ty = try_read::<u8>(data, &mut offset)?;
            fn_.upvalue_types.push(LuauBytecodeType(ty as u16));
        }

        let local_count = typed_local_size as usize;
        fn_.local_types.clear();
        fn_.local_types
            .reserve(local_count.min(data.len().saturating_sub(offset)));
        for _ in 0..local_count {
            let ty = try_read::<u8>(data, &mut offset)?;
            let reg = try_read::<u8>(data, &mut offset)?;
            let startpc = try_read_var_int(data, &mut offset)?;
            let endpc = startpc.checked_add(try_read_var_int(data, &mut offset)?)?;
            fn_.local_types.push(TypedLocal {
                r#type: LuauBytecodeType(ty as u16),
                reg,
                startpc,
                endpc,
            });
        }
    }

    let codesize = try_read_var_int(data, &mut offset)? as usize;
    let code_bytes = codesize.checked_mul(core::mem::size_of::<Instruction>())?;
    if offset.checked_add(code_bytes)? > data.len() {
        return None;
    }
    let mut code: Vec<Instruction> = Vec::with_capacity(codesize);
    for _ in 0..codesize {
        code.push(try_read::<Instruction>(data, &mut offset)?);
    }

    let sizek = try_read_var_int(data, &mut offset)? as usize;
    fn_.constants.clear();
    fn_.constants
        .reserve(sizek.min(data.len().saturating_sub(offset)));
    for _ in 0..sizek {
        let const_type = try_read::<u8>(data, &mut offset)?;
        let mut entry = BcVmConst::new();
        match const_type {
            LBC_CONSTANT_NIL => {
                entry.kind = BcVmConstKind::Nil;
                entry.value = BcVmConstValue::Nil;
            }
            LBC_CONSTANT_BOOLEAN => {
                entry.kind = BcVmConstKind::Boolean;
                entry.value = BcVmConstValue::Boolean(try_read::<u8>(data, &mut offset)? != 0);
            }
            LBC_CONSTANT_NUMBER => {
                entry.kind = BcVmConstKind::Number;
                entry.value = BcVmConstValue::Number(try_read::<f64>(data, &mut offset)?);
            }
            LBC_CONSTANT_VECTOR => {
                entry.kind = BcVmConstKind::Vectorf;
                entry.value = BcVmConstValue::Vectorf([
                    try_read::<f32>(data, &mut offset)?,
                    try_read::<f32>(data, &mut offset)?,
                    try_read::<f32>(data, &mut offset)?,
                    try_read::<f32>(data, &mut offset)?,
                ]);
            }
            LBC_CONSTANT_VECTORD => {
                entry.kind = BcVmConstKind::Vectord;
                entry.value = BcVmConstValue::Vectord([
                    try_read::<f64>(data, &mut offset)?,
                    try_read::<f64>(data, &mut offset)?,
                    try_read::<f64>(data, &mut offset)?,
                    try_read::<f64>(data, &mut offset)?,
                ]);
            }
            LBC_CONSTANT_STRING => {
                entry.kind = BcVmConstKind::String;
                let s = read_shared_string(&mut offset)?;
                entry.value = BcVmConstValue::String(s);
            }
            LBC_CONSTANT_IMPORT => {
                entry.kind = BcVmConstKind::Import;
                entry.value = BcVmConstValue::Import(try_read::<u32>(data, &mut offset)?);
            }
            LBC_CONSTANT_TABLE | LBC_CONSTANT_TABLE_WITH_CONSTANTS => {
                entry.kind = BcVmConstKind::Table;
                entry.value = BcVmConstValue::Table(fn_.table_shapes.len() as u32);

                let mut shape = TableShape {
                    length: try_read_var_int(data, &mut offset)?,
                    hasConstants: const_type == LBC_CONSTANT_TABLE_WITH_CONSTANTS,
                    ..TableShape::default()
                };
                if shape.length as usize > shape.keys.len() {
                    return None;
                }

                for j in 0..shape.length as usize {
                    let key = try_read_var_int(data, &mut offset)? as i32;
                    if let Some(slot) = shape.keys.get_mut(j) {
                        *slot = key;
                    }
                    if shape.hasConstants {
                        let value = try_read::<i32>(data, &mut offset)?;
                        if let Some(slot) = shape.constants.get_mut(j) {
                            *slot = value;
                        }
                    }
                }
                fn_.table_shapes.push(shape);
            }
            LBC_CONSTANT_CLOSURE => {
                entry.kind = BcVmConstKind::Closure;
                entry.value = BcVmConstValue::Closure(try_read_var_int(data, &mut offset)?);
            }
            LBC_CONSTANT_INTEGER => {
                entry.kind = BcVmConstKind::Integer;
                let is_negative = try_read::<u8>(data, &mut offset)? != 0;
                let magnitude = try_read_var_int_64(data, &mut offset)?;
                entry.value = BcVmConstValue::Integer(if is_negative {
                    !(magnitude.wrapping_sub(1)) as i64
                } else {
                    magnitude as i64
                });
            }
            LBC_CONSTANT_CLASS_SHAPE => {
                LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());

                entry.kind = BcVmConstKind::ClassShape;
                entry.value = BcVmConstValue::ClassShape(fn_.class_shapes.len() as u32);

                let class_name = try_read_var_int(data, &mut offset)? as i32;
                let num_props = try_read_var_int(data, &mut offset)? as usize;
                let num_methods = try_read_var_int(data, &mut offset)? as usize;
                let mut shape = ClassShape {
                    className: class_name,
                    propertyNames: Vec::new(),
                    methodNames: Vec::new(),
                };

                shape
                    .propertyNames
                    .reserve(num_props.min(data.len().saturating_sub(offset)));
                shape
                    .methodNames
                    .reserve(num_methods.min(data.len().saturating_sub(offset)));

                for _ in 0..num_props {
                    shape
                        .propertyNames
                        .push(try_read_var_int(data, &mut offset)? as i32);
                }
                for _ in 0..num_methods {
                    shape
                        .methodNames
                        .push(try_read_var_int(data, &mut offset)? as i32);
                }

                fn_.class_shapes.push(shape);
            }
            _ => {
                LUAU_ASSERT!(false, "Unknown constant type!");
                return None;
            }
        }
        fn_.constants.push(entry);
    }

    let psize = try_read_var_int(data, &mut offset)? as usize;
    fn_.protos.clear();
    fn_.protos
        .reserve(psize.min(data.len().saturating_sub(offset)));
    for _ in 0..psize {
        fn_.protos.push(try_read_var_int(data, &mut offset)?);
    }

    fn_.linedefined = try_read_var_int(data, &mut offset)?;
    fn_.debugname = read_shared_string(&mut offset)?;

    let lineinfo = try_read::<u8>(data, &mut offset)?;
    let mut lines: Vec<u32> = Vec::new();

    if lineinfo != 0 {
        let linegaplog2 = try_read::<u8>(data, &mut offset)? as usize;
        if codesize == 0 || linegaplog2 >= usize::BITS as usize {
            return None;
        }

        let intervals = codesize
            .checked_sub(1)?
            .checked_shr(linegaplog2 as u32)?
            .checked_add(1)?;
        let absoffset = codesize.checked_add(3)? & !3;

        let mut lineinfo_bytes = vec![0u8; absoffset];
        let mut abslineinfo = vec![0i32; intervals];

        let mut lastoffset = 0u8;
        for slot in lineinfo_bytes.iter_mut().take(codesize) {
            lastoffset = lastoffset.wrapping_add(try_read::<u8>(data, &mut offset)?);
            *slot = lastoffset;
        }

        let mut lastline = 0i32;
        for slot in &mut abslineinfo {
            lastline = lastline.wrapping_add(try_read::<i32>(data, &mut offset)?);
            *slot = lastline;
        }

        lines.reserve(codesize);
        for (i, &off_byte) in lineinfo_bytes.iter().take(codesize).enumerate() {
            let idx = i.checked_shr(linegaplog2 as u32).unwrap_or(0);
            let abs = abslineinfo.get(idx).copied().unwrap_or(0);
            let off = off_byte as i32;
            lines.push(abs.wrapping_add(off) as u32);
        }
    }

    let debuginfo = try_read::<u8>(data, &mut offset)?;

    if debuginfo != 0 {
        let sizelocvars = try_read_var_int(data, &mut offset)? as usize;
        fn_.locals.clear();
        fn_.locals
            .reserve(sizelocvars.min(data.len().saturating_sub(offset)));

        for _ in 0..sizelocvars {
            let varname = read_shared_string(&mut offset)?;
            let startpc = try_read_var_int(data, &mut offset)?;
            let endpc = try_read_var_int(data, &mut offset)?;
            let reg = try_read::<u8>(data, &mut offset)?;
            fn_.locals.push(DebugLocal {
                varname,
                reg,
                startpc,
                endpc,
            });
        }

        let sizeupvalues = try_read_var_int(data, &mut offset)? as usize;
        fn_.upvalue_names.clear();
        fn_.upvalue_names
            .reserve(sizeupvalues.min(data.len().saturating_sub(offset)));

        for _ in 0..sizeupvalues {
            let name = read_shared_string(&mut offset)?;
            fn_.upvalue_names.push(name);
        }
    }

    if nux_luau_common::FFlag::LuauCallFeedback.get() {
        let feedbackvecsize = try_read_var_int(data, &mut offset)?;
        for _ in 0..feedbackvecsize {
            let slottype = try_read::<u8>(data, &mut offset)?;
            LUAU_ASSERT!(slottype == LuauFeedbackType::LFT_CALLTARGET as u8);
            let _ = try_read_var_int(data, &mut offset)?;
        }
    }

    if nux_luau_common::FFlag::LuauCostModel.get() && (fn_.flags & 8) != 0 {
        let _ = try_read_var_int_64(data, &mut offset)?;
    }

    let mut insns_pc: Vec<u32> = Vec::new();
    let mut graph_parser = BytecodeGraphParser::new(&mut fn_);
    if !graph_parser.rebuild_graph(&code, &lines, &mut insns_pc) {
        return None;
    }

    for l in &mut fn_.local_types {
        l.startpc = insns_pc
            .get(l.startpc as usize)
            .copied()
            .unwrap_or(codesize as u32);
        l.endpc = insns_pc
            .get(l.endpc as usize)
            .copied()
            .unwrap_or(codesize as u32);
    }

    for l in &mut fn_.locals {
        l.startpc = insns_pc
            .get(l.startpc as usize)
            .copied()
            .unwrap_or(codesize as u32);
        l.endpc = insns_pc
            .get(l.endpc as usize)
            .copied()
            .unwrap_or(codesize as u32);
    }

    Some(fn_)
}
