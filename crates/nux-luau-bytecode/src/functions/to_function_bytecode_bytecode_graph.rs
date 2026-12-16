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

    let mut consts: Vec<u32> = Vec::with_capacity(fn_.constants.len());

    for c in &fn_.constants {
        let cid = match c.kind {
            BcVmConstKind::Nil => bcb.add_constant_nil(),
            BcVmConstKind::Boolean => bcb.add_constant_boolean(c.value.as_bool()),
            BcVmConstKind::Number => bcb.add_constant_number(c.value.as_number()),
            BcVmConstKind::Vectorf => {
                let value = c.value.as_vectorf();
                bcb.add_constant_vectorf(value[0], value[1], value[2], value[3])
            }
            BcVmConstKind::Vectord => {
                let value = c.value.as_vectord();
                bcb.add_constant_vectord(value[0], value[1], value[2], value[3])
            }
            BcVmConstKind::String => {
                let sref = match c.value.as_arc_bytes() {
                    Some(bytes) => bcb.intern_owned_arc(bytes),
                    None => bcb.intern_owned_bytes(c.value.as_bytes()),
                };
                bcb.add_constant_string(sref)
            }
            BcVmConstKind::Import => bcb.add_import(c.value.as_import()),
            BcVmConstKind::Table => {
                let value_table = c.value.as_table();
                let Some(shape) = fn_.table_shapes.get(value_table as usize) else {
                    bcb.abort_function();
                    return Vec::new();
                };
                bcb.add_constant_table(shape)
            }
            BcVmConstKind::Closure => bcb.add_constant_closure(c.value.as_closure()),
            BcVmConstKind::Integer => bcb.add_constant_integer(c.value.as_integer()),
            BcVmConstKind::ClassShape => {
                LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
                let value_class_shape = c.value.as_class_shape();
                let Some(shape) = fn_.class_shapes.get(value_class_shape as usize) else {
                    bcb.abort_function();
                    return Vec::new();
                };
                bcb.add_class_shape(shape.clone())
            }
        };
        let Ok(cid_u32) = u32::try_from(cid) else {
            bcb.abort_function();
            return Vec::new();
        };
        consts.push(cid_u32);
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
        let startpc = insns_pc
            .get(local.startpc as usize)
            .copied()
            .unwrap_or_else(|| bcb.get_debug_pc());
        let endpc = insns_pc
            .get(local.endpc as usize)
            .copied()
            .unwrap_or_else(|| bcb.get_debug_pc());
        bcb.push_local_type_info(local.r#type, local.reg, startpc, endpc);
    }

    for local in &fn_.locals {
        let startpc = insns_pc
            .get(local.startpc as usize)
            .copied()
            .unwrap_or_else(|| bcb.get_debug_pc());
        let endpc = insns_pc
            .get(local.endpc as usize)
            .copied()
            .unwrap_or_else(|| bcb.get_debug_pc());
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
