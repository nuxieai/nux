use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::comp_time_bytecode_graph_serializer::CompTimeBytecodeGraphSerializer;
use crate::type_aliases::comp_time_bc_function::CompTimeBcFunction;
use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

pub fn to_function_bytecode_bytecode_builder_comp_time_bc_function(
    bcb: &mut BytecodeBuilder,
    fn_: &mut CompTimeBcFunction,
) -> Vec<u8> {
    let function_id = bcb.begin_function(fn_.numparams, fn_.is_vararg);

    if !fn_.debugname.is_empty() {
        let name = bcb.intern_owned_arc(&fn_.debugname);
        bcb.set_debug_function_name(name);
    }

    bcb.set_debug_function_line_defined(fn_.linedefined as i32);
    bcb.set_function_type_info(fn_.type_info.clone());

    for t in &fn_.upvalue_types {
        bcb.push_upval_type_info(*t);
    }

    for upval in &fn_.upvalue_names {
        let upval_ref = bcb.intern_owned_arc(upval);
        bcb.push_debug_upval(upval_ref);
    }

    let mut consts: Vec<u16> = Vec::with_capacity(fn_.constants.len());

    for c in &fn_.constants {
        match c.kind {
            BcVmConstKind::Nil => consts.push(bcb.add_constant_nil() as u16),
            BcVmConstKind::Boolean => {
                consts.push(bcb.add_constant_boolean(c.value.as_bool()) as u16)
            }
            BcVmConstKind::Number => {
                consts.push(bcb.add_constant_number(c.value.as_number()) as u16)
            }
            BcVmConstKind::Vectorf => {
                let value = c.value.as_vectorf();
                consts
                    .push(bcb.add_constant_vectorf(value[0], value[1], value[2], value[3]) as u16);
            }
            BcVmConstKind::Vectord => {
                let value = c.value.as_vectord();
                consts
                    .push(bcb.add_constant_vectord(value[0], value[1], value[2], value[3]) as u16);
            }
            BcVmConstKind::String => {
                let sref = match c.value.as_arc_bytes() {
                    Some(bytes) => bcb.intern_owned_arc(bytes),
                    None => bcb.intern_owned_bytes(c.value.as_bytes()),
                };
                consts.push(bcb.add_constant_string(sref) as u16)
            }
            BcVmConstKind::Import => consts.push(bcb.add_import(c.value.as_import()) as u16),
            BcVmConstKind::Table => {
                let value_table = c.value.as_table();
                LUAU_ASSERT!(value_table < fn_.table_shapes.len() as u32);
                consts.push(bcb.add_constant_table(&fn_.table_shapes[value_table as usize]) as u16);
            }
            BcVmConstKind::Closure => {
                consts.push(bcb.add_constant_closure(c.value.as_closure()) as u16)
            }
            BcVmConstKind::Integer => {
                consts.push(bcb.add_constant_integer(c.value.as_integer()) as u16)
            }
            BcVmConstKind::ClassShape => {
                LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
                let value_class_shape = c.value.as_class_shape();
                LUAU_ASSERT!(value_class_shape < fn_.class_shapes.len() as u32);
                consts.push(
                    bcb.add_class_shape(fn_.class_shapes[value_class_shape as usize].clone())
                        as u16,
                );
            }
        }
    }

    for fid in &fn_.protos {
        bcb.add_child_function(*fid);
    }

    let (insns_pc, serializer_error) = {
        let mut serializer = CompTimeBytecodeGraphSerializer::comp_time_bytecode_graph_serializer_comp_time_bytecode_graph_serializer(bcb, fn_, &mut consts);
        let insns_pc = serializer.emit_bytecode();
        (insns_pc, serializer.error())
    };
    if serializer_error {
        bcb.abort_function();
        return Vec::new();
    }

    for local in &fn_.local_types {
        let startpc = if local.startpc < insns_pc.len() as u32 {
            insns_pc[local.startpc as usize]
        } else {
            bcb.get_debug_pc()
        };
        let endpc = if local.endpc < insns_pc.len() as u32 {
            insns_pc[local.endpc as usize]
        } else {
            bcb.get_debug_pc()
        };
        bcb.push_local_type_info(local.r#type, local.reg, startpc, endpc);
    }

    for local in &fn_.locals {
        let startpc = if local.startpc < insns_pc.len() as u32 {
            insns_pc[local.startpc as usize]
        } else {
            bcb.get_debug_pc()
        };
        let endpc = if local.endpc < insns_pc.len() as u32 {
            insns_pc[local.endpc as usize]
        } else {
            bcb.get_debug_pc()
        };
        let varname = bcb.intern_owned_arc(&local.varname);
        bcb.push_debug_local(varname, local.reg, startpc, endpc);
    }

    bcb.fold_jumps();
    bcb.expand_jumps();
    if bcb.has_jump_overflow() {
        bcb.abort_function();
        return Vec::new();
    }
    bcb.end_function(fn_.maxstacksize, fn_.nups, fn_.flags, 0);

    bcb.get_function_data(function_id)
}
