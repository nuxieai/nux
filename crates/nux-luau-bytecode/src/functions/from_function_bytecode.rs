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
use nux_luau_common::functions::read::read;
use nux_luau_common::functions::read_var_int::read_var_int;
use nux_luau_common::functions::read_var_int_64::read_var_int_64;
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
        let string_id = read_var_int(data, offset) as usize;
        strings.get_or_intern(string_id)
    };

    let mut fn_ = BcFunction::default();

    fn_.maxstacksize = read::<u8>(&data, &mut offset);
    fn_.numparams = read::<u8>(&data, &mut offset);
    fn_.nups = read::<u8>(&data, &mut offset);
    fn_.is_vararg = read::<u8>(&data, &mut offset) != 0;
    fn_.flags = read::<u8>(&data, &mut offset);

    let types_size = read_var_int(&data, &mut offset);
    if types_size > 0 {
        let type_info_size = read_var_int(&data, &mut offset);
        let typed_upval_size = read_var_int(&data, &mut offset);
        let typed_local_size = read_var_int(&data, &mut offset);

        let end = offset.checked_add(type_info_size as usize)?;
        let type_info = data.get(offset..end)?;
        fn_.type_info = type_info.to_vec();
        offset = end;

        fn_.upvalue_types
            .resize(typed_upval_size as usize, LBC_TYPE_NIL);
        for i in 0..typed_upval_size as usize {
            let ty = read::<u8>(&data, &mut offset);
            fn_.upvalue_types[i] = LuauBytecodeType(ty as u16);
        }

        fn_.local_types
            .resize(typed_local_size as usize, TypedLocal::default());
        for i in 0..typed_local_size as usize {
            let ty = read::<u8>(&data, &mut offset);
            let reg = read::<u8>(&data, &mut offset);
            let startpc = read_var_int(&data, &mut offset);
            let endpc = startpc + read_var_int(&data, &mut offset);
            fn_.local_types[i] = TypedLocal {
                r#type: LuauBytecodeType(ty as u16),
                reg,
                startpc,
                endpc,
            };
        }
    }

    let codesize = read_var_int(&data, &mut offset) as usize;
    let code_bytes = codesize.checked_mul(core::mem::size_of::<Instruction>())?;
    if offset.checked_add(code_bytes)? > data.len() {
        return None;
    }
    let mut code: Vec<Instruction> = Vec::with_capacity(codesize);
    for _ in 0..codesize {
        code.push(read::<Instruction>(&data, &mut offset));
    }

    let sizek = read_var_int(&data, &mut offset) as usize;
    fn_.constants.resize(sizek, BcVmConst::new());
    for i in 0..sizek {
        let const_type = read::<u8>(&data, &mut offset);
        match const_type {
            LBC_CONSTANT_NIL => {
                fn_.constants[i].kind = BcVmConstKind::Nil;
                fn_.constants[i].value = BcVmConstValue::Nil;
            }
            LBC_CONSTANT_BOOLEAN => {
                fn_.constants[i].kind = BcVmConstKind::Boolean;
                fn_.constants[i].value =
                    BcVmConstValue::Boolean(read::<u8>(&data, &mut offset) != 0);
            }
            LBC_CONSTANT_NUMBER => {
                fn_.constants[i].kind = BcVmConstKind::Number;
                fn_.constants[i].value = BcVmConstValue::Number(read::<f64>(&data, &mut offset));
            }
            LBC_CONSTANT_VECTOR => {
                fn_.constants[i].kind = BcVmConstKind::Vectorf;
                fn_.constants[i].value = BcVmConstValue::Vectorf([
                    read::<f32>(&data, &mut offset),
                    read::<f32>(&data, &mut offset),
                    read::<f32>(&data, &mut offset),
                    read::<f32>(&data, &mut offset),
                ]);
            }
            LBC_CONSTANT_VECTORD => {
                fn_.constants[i].kind = BcVmConstKind::Vectord;
                fn_.constants[i].value = BcVmConstValue::Vectord([
                    read::<f64>(&data, &mut offset),
                    read::<f64>(&data, &mut offset),
                    read::<f64>(&data, &mut offset),
                    read::<f64>(&data, &mut offset),
                ]);
            }
            LBC_CONSTANT_STRING => {
                fn_.constants[i].kind = BcVmConstKind::String;
                let s = read_shared_string(&mut offset)?;
                fn_.constants[i].value = BcVmConstValue::String(s);
            }
            LBC_CONSTANT_IMPORT => {
                fn_.constants[i].kind = BcVmConstKind::Import;
                fn_.constants[i].value = BcVmConstValue::Import(read::<u32>(&data, &mut offset));
            }
            LBC_CONSTANT_TABLE | LBC_CONSTANT_TABLE_WITH_CONSTANTS => {
                fn_.constants[i].kind = BcVmConstKind::Table;
                fn_.constants[i].value = BcVmConstValue::Table(fn_.table_shapes.len() as u32);

                let mut shape = TableShape::default();
                shape.length = read_var_int(&data, &mut offset);
                shape.hasConstants = const_type == LBC_CONSTANT_TABLE_WITH_CONSTANTS;

                for j in 0..shape.length as usize {
                    let key = read_var_int(&data, &mut offset) as i32;
                    shape.keys[j] = key;
                    if shape.hasConstants {
                        let value = read::<i32>(&data, &mut offset);
                        shape.constants[j] = value;
                    }
                }
                fn_.table_shapes.push(shape);
            }
            LBC_CONSTANT_CLOSURE => {
                fn_.constants[i].kind = BcVmConstKind::Closure;
                fn_.constants[i].value = BcVmConstValue::Closure(read_var_int(&data, &mut offset));
            }
            LBC_CONSTANT_INTEGER => {
                fn_.constants[i].kind = BcVmConstKind::Integer;
                let is_negative = read::<u8>(&data, &mut offset) != 0;
                let magnitude = read_var_int_64(&data, &mut offset);
                fn_.constants[i].value = BcVmConstValue::Integer(if is_negative {
                    !(magnitude - 1) as i64
                } else {
                    magnitude as i64
                });
            }
            LBC_CONSTANT_CLASS_SHAPE => {
                LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());

                fn_.constants[i].kind = BcVmConstKind::ClassShape;
                fn_.constants[i].value = BcVmConstValue::ClassShape(fn_.class_shapes.len() as u32);

                let class_name = read_var_int(&data, &mut offset) as i32;
                let num_props = read_var_int(&data, &mut offset) as usize;
                let num_methods = read_var_int(&data, &mut offset) as usize;
                let mut shape = ClassShape {
                    className: class_name,
                    propertyNames: Vec::new(),
                    methodNames: Vec::new(),
                };

                shape.propertyNames.reserve(num_props);
                shape.methodNames.reserve(num_methods);

                for _ in 0..num_props {
                    shape
                        .propertyNames
                        .push(read_var_int(&data, &mut offset) as i32);
                }
                for _ in 0..num_methods {
                    shape
                        .methodNames
                        .push(read_var_int(&data, &mut offset) as i32);
                }

                fn_.class_shapes.push(shape);
            }
            _ => {
                LUAU_ASSERT!(false, "Unknown constant type!");
                return None;
            }
        }
    }

    let psize = read_var_int(&data, &mut offset) as usize;
    fn_.protos.clear();
    fn_.protos.reserve(psize);
    for _ in 0..psize {
        fn_.protos.push(read_var_int(&data, &mut offset));
    }

    fn_.linedefined = read_var_int(&data, &mut offset);
    fn_.debugname = read_shared_string(&mut offset)?;

    let lineinfo = read::<u8>(&data, &mut offset);
    let mut lines: Vec<u32> = Vec::new();

    if lineinfo != 0 {
        let linegaplog2 = read::<u8>(&data, &mut offset) as usize;
        if codesize == 0 || linegaplog2 >= usize::BITS as usize {
            return None;
        }

        let intervals = ((codesize - 1) >> linegaplog2) + 1;
        let absoffset = (codesize + 3) & !3;

        let mut lineinfo_bytes = vec![0u8; absoffset];
        let mut abslineinfo = vec![0i32; intervals];

        let mut lastoffset = 0u8;
        for i in 0..codesize {
            lastoffset = lastoffset.wrapping_add(read::<u8>(&data, &mut offset));
            lineinfo_bytes[i] = lastoffset;
        }

        let mut lastline = 0i32;
        for i in 0..intervals {
            lastline += read::<i32>(&data, &mut offset);
            abslineinfo[i] = lastline;
        }

        lines.resize(codesize, 0);
        for i in 0..codesize {
            let idx = i >> linegaplog2;
            let abs = abslineinfo[idx];
            let off = lineinfo_bytes[i] as i32;
            lines[i] = (abs + off) as u32;
        }
    }

    let debuginfo = read::<u8>(&data, &mut offset);

    if debuginfo != 0 {
        let sizelocvars = read_var_int(&data, &mut offset) as usize;
        fn_.locals.clear();
        fn_.locals.reserve(sizelocvars);

        for _ in 0..sizelocvars {
            let varname = read_shared_string(&mut offset)?;
            let startpc = read_var_int(&data, &mut offset);
            let endpc = read_var_int(&data, &mut offset);
            let reg = read::<u8>(&data, &mut offset);
            fn_.locals.push(DebugLocal {
                varname,
                reg,
                startpc,
                endpc,
            });
        }

        let sizeupvalues = read_var_int(&data, &mut offset) as usize;
        fn_.upvalue_names.clear();
        fn_.upvalue_names.reserve(sizeupvalues);

        for _ in 0..sizeupvalues {
            let name = read_shared_string(&mut offset)?;
            fn_.upvalue_names.push(name);
        }
    }

    if nux_luau_common::FFlag::LuauCallFeedback.get() {
        let feedbackvecsize = read_var_int(&data, &mut offset);
        for _ in 0..feedbackvecsize {
            let slottype = read::<u8>(&data, &mut offset);
            LUAU_ASSERT!(slottype == LuauFeedbackType::LFT_CALLTARGET as u8);
            read_var_int(&data, &mut offset);
        }
    }

    if nux_luau_common::FFlag::LuauCostModel.get() && (fn_.flags & 8) != 0 {
        read_var_int_64(&data, &mut offset);
    }

    let mut insns_pc: Vec<u32> = Vec::new();
    let mut graph_parser = BytecodeGraphParser::new(&mut fn_);
    if !graph_parser.rebuild_graph(&code, &mut lines, &mut insns_pc) {
        return None;
    }

    for l in &mut fn_.local_types {
        l.startpc = if l.startpc < insns_pc.len() as u32 {
            insns_pc[l.startpc as usize]
        } else {
            codesize as u32
        };
        l.endpc = if l.endpc < insns_pc.len() as u32 {
            insns_pc[l.endpc as usize]
        } else {
            codesize as u32
        };
    }

    for l in &mut fn_.locals {
        l.startpc = if l.startpc < insns_pc.len() as u32 {
            insns_pc[l.startpc as usize]
        } else {
            codesize as u32
        };
        l.endpc = if l.endpc < insns_pc.len() as u32 {
            insns_pc[l.endpc as usize]
        } else {
            codesize as u32
        };
    }

    Some(fn_)
}
