use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::class_shape::ClassShape;
use crate::records::string_ref::StringRef;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use std::sync::Mutex;

static FFLAG_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn namecalludata_validation_accepts_call_feedback() {
    let mut builder = BytecodeBuilder::new(None);
    let function_id = builder.begin_function(0, false);
    let method = b"method";
    assert_eq!(
        builder.add_constant_string(StringRef::new(method.as_ptr().cast(), method.len())),
        0
    );
    builder.emit_abc(LuauOpcode::LOP_NAMECALLUDATA, 0, 1, 0);
    builder.emit_aux(0);
    builder.emit_abc(LuauOpcode::LOP_CALLFB, 0, 1, 1);
    builder.emit_aux(0);
    builder.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
    builder.functions[function_id as usize].maxstacksize = 2;

    builder.validate_instructions();
}

#[test]
fn bytecode_version_ladder_preserves_tip_precedence_and_default_target() {
    let _guard = FFLAG_LOCK.lock().unwrap();
    let old_classes = nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get();
    let old_vector_double = nux_luau_common::FFlag::LuauCompileEmitVectorDouble.get();
    let old_cost_model = nux_luau_common::FFlag::LuauBytecodeCostModel.get();
    let old_call_feedback = nux_luau_common::FFlag::LuauEmitCallFeedback.get();

    nux_luau_common::FFlag::DebugLuauUserDefinedClasses.set(false);
    nux_luau_common::FFlag::LuauCompileEmitVectorDouble.set(false);
    nux_luau_common::FFlag::LuauBytecodeCostModel.set(false);
    nux_luau_common::FFlag::LuauEmitCallFeedback.set(false);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 7);

    nux_luau_common::FFlag::LuauEmitCallFeedback.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 11);

    nux_luau_common::FFlag::LuauBytecodeCostModel.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 12);

    nux_luau_common::FFlag::LuauCompileEmitVectorDouble.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 13);

    nux_luau_common::FFlag::DebugLuauUserDefinedClasses.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 100);

    // The C tip has no version-10 selection branch; its ladder is
    // classes/13/12/11 followed by the pinned target 7.
    nux_luau_common::FFlag::DebugLuauUserDefinedClasses.set(old_classes);
    nux_luau_common::FFlag::LuauCompileEmitVectorDouble.set(old_vector_double);
    nux_luau_common::FFlag::LuauBytecodeCostModel.set(old_cost_model);
    nux_luau_common::FFlag::LuauEmitCallFeedback.set(old_call_feedback);
}

#[test]
fn class_shape_graph_decode_preserves_upstream_734_shape_layout() {
    let _guard = FFLAG_LOCK.lock().unwrap();
    let old_classes = nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get();
    nux_luau_common::FFlag::DebugLuauUserDefinedClasses.set(true);

    let mut builder = BytecodeBuilder::new(None);
    let function_id = builder.begin_function(0, false);
    assert_eq!(
        builder.add_class_shape(ClassShape {
            className: 7,
            propertyNames: vec![11, 12],
            methodNames: vec![13],
        }),
        0
    );
    builder.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
    builder.end_function(1, 0, 0, 0);

    let mut strings = Vec::new();
    let mut decoded = crate::functions::from_function_bytecode::from_function_bytecode(
        builder.get_function_data(function_id),
        &mut strings,
    )
    .unwrap();
    assert_eq!(decoded.class_shapes[0].propertyNames, vec![11, 12]);
    assert_eq!(decoded.class_shapes[0].methodNames, vec![13]);

    let roundtripped = crate::functions::to_function_bytecode_bytecode_graph_alt_b::to_function_bytecode_comp_time_bc_function(
        &mut decoded,
    );
    let decoded_again = crate::functions::from_function_bytecode::from_function_bytecode(
        roundtripped,
        &mut strings,
    )
    .unwrap();
    assert_eq!(decoded_again.class_shapes[0].propertyNames, vec![11, 12]);
    assert_eq!(decoded_again.class_shapes[0].methodNames, vec![13]);

    nux_luau_common::FFlag::DebugLuauUserDefinedClasses.set(old_classes);
}

#[test]
fn decoded_string_constants_own_bytes_and_survive_non_utf8_after_table_drop() {
    let mut builder = BytecodeBuilder::new(None);
    let function_id = builder.begin_function(0, false);
    let raw_bytes: &[u8] = b"\xff\xfehello";
    let cid =
        builder.add_constant_string(StringRef::new(raw_bytes.as_ptr().cast(), raw_bytes.len()));
    assert_eq!(cid, 0);
    builder.emit_abc(LuauOpcode::LOP_LOADK, 0, cid as u8, 0);
    builder.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    builder.end_function(1, 0, 0, 0);

    let func_data = builder.get_function_data(function_id);
    let decoded = {
        let backing = raw_bytes.to_vec();
        let mut strings = vec![backing.as_slice()];
        crate::functions::from_function_bytecode::from_function_bytecode(func_data, &mut strings)
            .unwrap()
    };
    // `backing` and `strings` are dropped here; decoded graph owns its bytes.
    assert_eq!(decoded.constants[0].value.as_bytes(), raw_bytes);
    let debug_text = format!("{:?}", decoded.constants[0]);
    assert!(debug_text.contains("String"));

    // Serialize into a shared BytecodeBuilder, drop the decoded function BEFORE
    // finalize(), and verify the finalized bytecode retains the exact bytes.
    let mut shared_bcb = BytecodeBuilder::new(None);
    {
        let mut graph = decoded;
        let _func_blob =
            crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
                &mut shared_bcb,
                &mut graph,
            );
    }
    shared_bcb.set_main_function(0);
    shared_bcb.finalize();
    let final_bc = shared_bcb.get_bytecode();
    assert!(
        final_bc.windows(raw_bytes.len()).any(|w| w == raw_bytes),
        "finalized bytecode must retain string constant bytes after decoded graph is dropped"
    );
}

#[test]
fn decoded_empty_string_constant_roundtrips_through_bytecode_builder() {
    let mut builder = BytecodeBuilder::new(None);
    let function_id = builder.begin_function(0, false);
    let empty_sref = StringRef::new(b"\0".as_ptr().cast(), 0);
    let cid = builder.add_constant_string(empty_sref);
    assert_eq!(cid, 0);
    builder.emit_abc(LuauOpcode::LOP_LOADK, 0, cid as u8, 0);
    builder.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    builder.end_function(1, 0, 0, 0);

    let func_data = builder.get_function_data(function_id);
    let mut strings: Vec<&[u8]> = vec![b""];
    let mut decoded =
        crate::functions::from_function_bytecode::from_function_bytecode(func_data, &mut strings)
            .unwrap();
    assert_eq!(decoded.constants[0].value.as_bytes(), b"");

    let mut shared_bcb = BytecodeBuilder::new(None);
    let _func_blob =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut shared_bcb,
            &mut decoded,
        );
    drop(decoded);
    shared_bcb.set_main_function(0);
    shared_bcb.finalize();
    // BytecodeBuilder::get_string_table returns the interned raw byte slices in order.
    let table = shared_bcb.get_string_table();
    assert_eq!(table, vec![&b""[..]]);
}

#[test]
fn from_function_bytecode_rejects_out_of_bounds_type_info() {
    // Minimal header: maxstacksize, numparams, nups, is_vararg, flags = 0,
    // types_size = 1, type_info_size = 100 (exceeds buffer), upval=0, local=0.
    let truncated = vec![0u8, 0, 0, 0, 0, 1, 100, 0, 0];
    let mut strings: Vec<&[u8]> = Vec::new();
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(truncated, &mut strings)
            .is_none(),
        "truncated type_info must return None instead of advancing past buffer"
    );
}

#[test]
fn intern_owned_bytes_deduplicates_and_releases_on_clear_strings() {
    let mut bcb = BytecodeBuilder::new(None);
    let a = bcb.intern_owned_bytes(b"shared_literal");
    let b = bcb.intern_owned_bytes(b"shared_literal");
    assert_eq!(a.data, b.data);
    assert_eq!(a.length, b.length);
    assert_eq!(bcb.owned_strings.len(), 1);
    assert_eq!(bcb.add_string_table_entry(a), bcb.add_string_table_entry(b));

    bcb.clear_strings();
    assert!(bcb.owned_strings.is_empty());
}

fn encode_raw_function(insns: &[u32]) -> Vec<u8> {
    let mut out = vec![
        1u8, // maxstacksize
        0,   // numparams
        0,   // nups
        0,   // is_vararg
        0,   // flags
        0,   // types_size
    ];
    out.push(insns.len() as u8);
    for &word in insns {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&[
        0, // sizek
        0, // psize
        0, // linedefined
        0, // debugname
        0, // lineinfo
        0, // debuginfo
    ]);
    out
}

#[test]
fn from_function_bytecode_rejects_invalid_instruction_streams() {
    let mut strings: Vec<&[u8]> = Vec::new();
    let encode_ad = |op: LuauOpcode, a: u8, d: i16| -> u32 {
        (op as u32) | ((a as u32) << 8) | (((d as u16) as u32) << 16)
    };

    // Invalid opcode byte (0xff) and LOP__COUNT sentinel.
    for bad_op in [0xffu32, LuauOpcode::LOP__COUNT as u32] {
        let bytes = encode_raw_function(&[bad_op]);
        assert!(
            crate::functions::from_function_bytecode::from_function_bytecode(bytes, &mut strings)
                .is_none(),
            "opcode {bad_op:#x} must be rejected"
        );
    }

    // Truncated 2-word instruction (LOP_GETGLOBAL without its aux word).
    let truncated_aux = encode_raw_function(&[LuauOpcode::LOP_GETGLOBAL as u32]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            truncated_aux,
            &mut strings,
        )
        .is_none()
    );

    // Out-of-bounds forward jump (target >= codesize).
    let oob_forward = encode_raw_function(&[encode_ad(LuauOpcode::LOP_JUMP, 0, 10)]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(oob_forward, &mut strings)
            .is_none()
    );

    // Out-of-bounds negative jump (target < 0).
    let oob_negative = encode_raw_function(&[encode_ad(LuauOpcode::LOP_JUMP, 0, -10)]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            oob_negative,
            &mut strings,
        )
        .is_none()
    );

    // Jump targeting an AUX word (PC 1 is the aux word of LOP_GETGLOBAL at PC 0).
    let jump_into_aux = encode_raw_function(&[
        LuauOpcode::LOP_GETGLOBAL as u32,
        0,
        encode_ad(LuauOpcode::LOP_JUMP, 0, -2),
    ]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            jump_into_aux,
            &mut strings,
        )
        .is_none()
    );

    // LOP_FORGPREP targeting a non-LOP_FORGLOOP instruction.
    let bad_forgprep = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_FORGPREP, 0, 0),
        LuauOpcode::LOP_RETURN as u32,
    ]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            bad_forgprep,
            &mut strings,
        )
        .is_none()
    );

    // Standalone LOP_JUMPX with an out-of-bounds target is rejected.
    let return_zero = (LuauOpcode::LOP_RETURN as u32) | (1u32 << 16); // B = 1 => 0 results
    let oob_jumpx =
        encode_raw_function(&[(LuauOpcode::LOP_JUMPX as u32) | (10u32 << 8), return_zero]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(oob_jumpx, &mut strings)
            .is_none()
    );

    // Standalone LOP_JUMPX with a valid target decodes and builds its CFG edge.
    let valid_jumpx = encode_raw_function(&[
        (LuauOpcode::LOP_JUMPX as u32) | (1u32 << 8), // pc 0 + 1 + 1 = pc 2
        LuauOpcode::LOP_NOP as u32,
        return_zero,
    ]);
    let decoded_jumpx =
        crate::functions::from_function_bytecode::from_function_bytecode(valid_jumpx, &mut strings)
            .expect("standalone LOP_JUMPX with valid target must decode");
    assert_eq!(decoded_jumpx.instructions.len(), 3);
    assert_eq!(decoded_jumpx.instructions[0].op, LuauOpcode::LOP_JUMPX);
    let entry_block = &decoded_jumpx.blocks[decoded_jumpx.entry_block.index as usize];
    assert_eq!(entry_block.successors.len(), 1);
    assert_eq!(
        entry_block.successors[0].target,
        decoded_jumpx.instructions[2].block
    );

    // Sequence whose leading LOP_JUMP skips past pc + 2 must NOT be collapsed as a trampoline.
    let non_trampoline = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMP, 0, 2), // targets pc 3, not pc 2
        (LuauOpcode::LOP_JUMPX as u32) | (1u32 << 8), // targets pc 3
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, -2), // targets pc 1
        return_zero,
    ]);
    let decoded_non_trampoline = crate::functions::from_function_bytecode::from_function_bytecode(
        non_trampoline,
        &mut strings,
    )
    .expect("valid non-trampoline JUMP/JUMPX sequence must decode");
    assert_eq!(decoded_non_trampoline.instructions.len(), 4);
    assert_eq!(
        decoded_non_trampoline.instructions[0].op,
        LuauOpcode::LOP_JUMP
    );

    // Declared codesize exceeds available bytes.
    let truncated_code = vec![1u8, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0];
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            truncated_code,
            &mut strings,
        )
        .is_none()
    );
}

#[test]
fn bc_vm_const_string_clones_share_arc_payload() {
    use crate::enums::bc_vm_const_kind::BcVmConstKind;
    use crate::records::bc_vm_const::{BcVmConst, BcVmConstValue};

    let original = BcVmConst {
        kind: BcVmConstKind::String,
        value: BcVmConstValue::String(alloc::sync::Arc::from(&b"shared_inlined_literal"[..])),
    };
    let cloned = original.clone();

    assert_eq!(original, cloned);
    assert!(alloc::sync::Arc::ptr_eq(
        original.value.as_arc_bytes().unwrap(),
        cloned.value.as_arc_bytes().unwrap(),
    ));
}

#[test]
fn get_string_table_round_trips_non_utf8_and_shares_decoded_arcs() {
    let raw_bytes: &[u8] = b"\xff\x00\xfe\x80binary_name";
    let mut bcb = BytecodeBuilder::new(None);
    let fid = bcb.begin_function(0, false);
    let sref = crate::records::string_ref::StringRef {
        data: raw_bytes.as_ptr().cast(),
        length: raw_bytes.len(),
    };
    let cid = bcb.add_constant_string(sref);
    bcb.set_debug_function_name(sref);
    bcb.push_debug_local(sref, 0, 0, 1);
    bcb.push_debug_local(sref, 1, 0, 1);
    bcb.push_debug_upval(sref);
    bcb.emit_ad(LuauOpcode::LOP_LOADK, 0, cid as i16);
    bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    bcb.end_function(2, 1, 0, 0);
    bcb.set_main_function(fid);
    bcb.finalize();

    let func_data = bcb.get_function_data(fid);
    let mut string_table = bcb.get_string_table();
    assert_eq!(string_table, vec![raw_bytes]);

    let mut decoded = crate::functions::from_function_bytecode::from_function_bytecode(
        func_data,
        &mut string_table,
    )
    .expect("function with non-UTF-8 string table entry must decode");

    let const_arc = decoded.constants[0]
        .value
        .as_arc_bytes()
        .expect("expected string constant");
    assert_eq!(const_arc.as_ref(), raw_bytes);
    assert!(alloc::sync::Arc::ptr_eq(const_arc, &decoded.debugname));
    assert_eq!(decoded.locals.len(), 2);
    assert!(alloc::sync::Arc::ptr_eq(
        const_arc,
        &decoded.locals[0].varname
    ));
    assert!(alloc::sync::Arc::ptr_eq(
        const_arc,
        &decoded.locals[1].varname
    ));
    assert_eq!(decoded.upvalue_names.len(), 1);
    assert!(alloc::sync::Arc::ptr_eq(
        const_arc,
        &decoded.upvalue_names[0]
    ));

    // Round-trip through to_function_bytecode -> get_string_table -> from_function_bytecode.
    let mut bcb2 = BytecodeBuilder::new(None);
    let re_encoded =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut bcb2,
            &mut decoded,
        );
    drop(decoded);
    bcb2.set_main_function(0);
    bcb2.finalize();

    let mut table2 = bcb2.get_string_table();
    assert_eq!(table2, vec![raw_bytes]);
    let decoded2 =
        crate::functions::from_function_bytecode::from_function_bytecode(re_encoded, &mut table2)
            .expect("round-tripped non-UTF-8 function must decode");
    assert_eq!(decoded2.constants[0].value.as_bytes(), raw_bytes);
    assert_eq!(decoded2.debugname.as_ref(), raw_bytes);
    assert_eq!(decoded2.locals[0].varname.as_ref(), raw_bytes);
    assert_eq!(decoded2.upvalue_names[0].as_ref(), raw_bytes);
}
