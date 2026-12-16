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
        builder.add_constant_string(StringRef::from_bytes(method)),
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

    let mut strings = crate::functions::from_function_bytecode::DecodedStringTable::new(&[]);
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
    let cid = builder.add_constant_string(StringRef::from_bytes(raw_bytes));
    assert_eq!(cid, 0);
    builder.emit_abc(LuauOpcode::LOP_LOADK, 0, cid as u8, 0);
    builder.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    builder.end_function(1, 0, 0, 0);

    let func_data = builder.get_function_data(function_id);
    let decoded = {
        let backing = raw_bytes.to_vec();
        let raw_table = [backing.as_slice()];
        let mut strings =
            crate::functions::from_function_bytecode::DecodedStringTable::new(&raw_table);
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
    let empty_sref = StringRef::from_bytes(&[]);
    let cid = builder.add_constant_string(empty_sref);
    assert_eq!(cid, 0);
    builder.emit_abc(LuauOpcode::LOP_LOADK, 0, cid as u8, 0);
    builder.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    builder.end_function(1, 0, 0, 0);

    let func_data = builder.get_function_data(function_id);
    let raw_strings: [&[u8]; 1] = [b""];
    let mut strings =
        crate::functions::from_function_bytecode::DecodedStringTable::new(&raw_strings);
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
    let mut strings = crate::functions::from_function_bytecode::DecodedStringTable::new(&[]);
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
    assert_eq!(a.as_bytes(), b.as_bytes());
    assert_eq!(a.len(), b.len());
    assert!(alloc::sync::Arc::ptr_eq(
        a.data.as_ref().unwrap(),
        b.data.as_ref().unwrap()
    ));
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
    let mut strings = crate::functions::from_function_bytecode::DecodedStringTable::new(&[]);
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

    // Standalone LOP_JUMPX with a valid target survives decode -> SCCP -> serialize -> decode
    // with its non-zero jump target preserved.
    let return_one = (LuauOpcode::LOP_RETURN as u32) | (2u32 << 16); // B = 2 => 1 result
    let mut jumpx_stream = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, 1), // pc 0 -> pc 2 (keeps block at pc 2 live)
        (LuauOpcode::LOP_JUMPX as u32) | (2u32 << 8), // pc 1 + 2 + 1 = pc 4 (skips pc 2..4)
        encode_ad(LuauOpcode::LOP_LOADN, 0, 1),  // pc 2
        return_one,                              // pc 3
        encode_ad(LuauOpcode::LOP_LOADN, 0, 2),  // pc 4
        return_one,                              // pc 5
    ]);
    jumpx_stream[1] = 1; // numparams = 1 so R0 is an unknown parameter during SCCP
    let mut decoded_jumpx = crate::functions::from_function_bytecode::from_function_bytecode(
        jumpx_stream,
        &mut strings,
    )
    .expect("standalone LOP_JUMPX with valid target must decode");
    assert_eq!(decoded_jumpx.instructions.len(), 6);
    assert_eq!(decoded_jumpx.instructions[1].op, LuauOpcode::LOP_JUMPX);

    // Run SCCP over the decoded graph containing standalone LOP_JUMPX.
    let ops = crate::records::bc_vm_const_impl::BcVmConstImpl::new();
    crate::functions::fold_constants::fold_constants(&mut decoded_jumpx, &ops);

    // Round-trip back through BytecodeGraphSerializer and verify the patched LOP_JUMPX target.
    let mut rt_bcb = BytecodeBuilder::new(None);
    let serialized =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut rt_bcb,
            &mut decoded_jumpx,
        );
    assert!(!serialized.is_empty());
    // Decode the serialized instruction stream directly (header = 5 bytes, types_size = 0, then codesize + insns).
    let mut off = 5usize;
    let types_size =
        nux_luau_common::functions::read_var_int::try_read_var_int(&serialized, &mut off)
            .expect("types_size");
    assert_eq!(types_size, 0);
    let codesize = nux_luau_common::functions::read_var_int::try_read_var_int(&serialized, &mut off)
        .expect("codesize") as usize;
    let mut emitted_insns = Vec::with_capacity(codesize);
    for _ in 0..codesize {
        let word = u32::from_le_bytes(serialized[off..off + 4].try_into().unwrap());
        off += 4;
        emitted_insns.push(word);
    }
    let jumpx_pc = emitted_insns
        .iter()
        .position(|&insn| (insn & 0xff) == LuauOpcode::LOP_JUMPX as u32)
        .expect("serialized bytecode must contain LOP_JUMPX");
    let jumpx_insn = emitted_insns[jumpx_pc];
    let target_pc =
        nux_luau_common::functions::get_jump_target::get_jump_target(jumpx_insn, jumpx_pc as u32);
    assert!(target_pc >= 0 && (target_pc as usize) < emitted_insns.len());
    let target_insn = emitted_insns[target_pc as usize];
    assert_eq!(target_insn & 0xff, LuauOpcode::LOP_LOADN as u32);
    assert_eq!(
        nux_luau_common::macros::luau_insn_d::LUAU_INSN_D(target_insn),
        2,
        "serialized LOP_JUMPX must jump to LOADN 2, not fall through to LOADN 1"
    );
    let rt_raw_strings = rt_bcb.get_string_table();
    let mut rt_strings =
        crate::functions::from_function_bytecode::DecodedStringTable::new(&rt_raw_strings);
    let re_decoded = crate::functions::from_function_bytecode::from_function_bytecode(
        serialized,
        &mut rt_strings,
    )
    .expect("serialized standalone LOP_JUMPX function must re-decode");
    assert!(re_decoded
        .instructions
        .iter()
        .any(|inst| inst.op == LuauOpcode::LOP_JUMPX));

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

    // JUMP +1 -> JUMPX -2 -> JUMPX +1 resembles a trampoline shape, but JUMPX is not a
    // trampoline branch opcode; all three standalone jumps must decode normally.
    let jumpx_resembling_trampoline = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),        // pc 0 -> pc 2
        (LuauOpcode::LOP_JUMPX as u32) | (1u32 << 8), // pc 1 -> pc 3
        (LuauOpcode::LOP_JUMPX as u32) | ((((-2i32) as u32) & 0x00ff_ffff) << 8), // pc 2 -> pc 1
        return_zero,                                  // pc 3
    ]);
    let decoded_jumpx_chain = crate::functions::from_function_bytecode::from_function_bytecode(
        jumpx_resembling_trampoline,
        &mut strings,
    )
    .expect("valid JUMP + JUMPX + JUMPX sequence must decode normally");
    assert_eq!(decoded_jumpx_chain.instructions.len(), 4);
    assert_eq!(decoded_jumpx_chain.instructions[0].op, LuauOpcode::LOP_JUMP);
    assert_eq!(
        decoded_jumpx_chain.instructions[1].op,
        LuauOpcode::LOP_JUMPX
    );
    assert_eq!(
        decoded_jumpx_chain.instructions[2].op,
        LuauOpcode::LOP_JUMPX
    );

    // Standalone LOP_JUMPX immediately following a 2-word instruction whose AUX word
    // matches `LOP_JUMP +1` must NOT be misclassified as a trampoline JUMPX.
    let aux_resembling_trampoline = encode_raw_function(&[
        LuauOpcode::LOP_NEWTABLE as u32, // pc 0 (2-word op; pc 1 is its AUX word)
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1), // pc 1 (AUX word resembling `LOP_JUMP +1`)
        (LuauOpcode::LOP_JUMPX as u32) | (1u32 << 8), // pc 2 -> pc 4 (sole branch to pc 4)
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, -2), // pc 3 -> pc 2 (completes false trampoline at pc 1)
        return_zero,                              // pc 4
    ]);
    let decoded_after_aux = crate::functions::from_function_bytecode::from_function_bytecode(
        aux_resembling_trampoline,
        &mut strings,
    )
    .expect("standalone LOP_JUMPX after AUX word matching trampoline pattern must decode");
    assert_eq!(decoded_after_aux.instructions.len(), 4);
    assert_eq!(decoded_after_aux.instructions[1].op, LuauOpcode::LOP_JUMPX);

    // Signed 24-bit JUMPX range checks reject overflow and propagate jump_overflow.
    assert!(BytecodeBuilder::encode_jumpx_offset(-(1 << 23)).is_some());
    assert!(BytecodeBuilder::encode_jumpx_offset((1 << 23) - 1).is_some());
    assert!(BytecodeBuilder::encode_jumpx_offset(-(1 << 23) - 1).is_none());
    assert!(BytecodeBuilder::encode_jumpx_offset(1 << 23).is_none());
    let mut overflow_bcb = BytecodeBuilder::new(None);
    overflow_bcb.begin_function(0, false);
    overflow_bcb.emit_e(LuauOpcode::LOP_JUMPX, 0);
    assert!(!overflow_bcb.patch_jump_e(0, 10));
    assert!(overflow_bcb.has_jump_overflow());

    // Backward standalone LOP_JUMPX targeting an earlier instruction in its own block
    // must split the block and record the self-edge on the loop block so SCCP does not
    // miscompile the loop-carried increment into a constant load.
    let encode_abc = |op: LuauOpcode, a: u8, b: u8, c: u8| -> u32 {
        (op as u32) | ((a as u32) << 8) | ((b as u32) << 16) | ((c as u32) << 24)
    };
    let jumpx_back_2 = (LuauOpcode::LOP_JUMPX as u32) | ((((-2i32) as u32) & 0x00ff_ffff) << 8);
    let back_loop = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_LOADN, 0, 0),   // pc 0 (prefix)
        encode_ad(LuauOpcode::LOP_LOADN, 1, 1),   // pc 1 (prefix)
        encode_abc(LuauOpcode::LOP_ADD, 0, 0, 1), // pc 2 (loop header, split from prefix)
        jumpx_back_2,                             // pc 3 -> pc 2 (self-loop edge)
    ]);
    let mut decoded_loop =
        crate::functions::from_function_bytecode::from_function_bytecode(back_loop, &mut strings)
            .expect("backward standalone LOP_JUMPX loop must decode");
    let loop_block_op = decoded_loop.instructions[2].block;
    assert_eq!(decoded_loop.instructions[3].block, loop_block_op);
    assert_ne!(loop_block_op, decoded_loop.entry_block);
    let loop_block = &decoded_loop.blocks[loop_block_op.index as usize];
    assert!(
        loop_block
            .successors
            .iter()
            .any(|edge| edge.target == loop_block_op),
        "backward standalone LOP_JUMPX must attach a self-edge to the split loop block"
    );
    let loop_ops = crate::records::bc_vm_const_impl::BcVmConstImpl::new();
    crate::functions::fold_constants::fold_constants(&mut decoded_loop, &loop_ops);
    assert_eq!(
        decoded_loop.instructions[2].op,
        LuauOpcode::LOP_ADD,
        "SCCP must not fold a loop-carried ADD back-edged by standalone LOP_JUMPX"
    );

    // Self-targeting standalone LOP_JUMPX (target == own PC, not already a block boundary)
    // must split the preceding block with a Fallthrough edge and attach a Loop self-edge.
    let jumpx_self = (LuauOpcode::LOP_JUMPX as u32) | ((((-1i32) as u32) & 0x00ff_ffff) << 8);
    let self_loop = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_LOADN, 0, 0), // pc 0 (prefix block)
        jumpx_self,                             // pc 1 -> pc 1 (self-loop block)
    ]);
    let decoded_self =
        crate::functions::from_function_bytecode::from_function_bytecode(self_loop, &mut strings)
            .expect("self-targeting standalone LOP_JUMPX must decode");
    let prefix_block_op = decoded_self.instructions[0].block;
    let self_block_op = decoded_self.instructions[1].block;
    assert_eq!(prefix_block_op, decoded_self.entry_block);
    assert_ne!(self_block_op, prefix_block_op);
    let prefix_block = &decoded_self.blocks[prefix_block_op.index as usize];
    assert!(
        prefix_block.successors.iter().any(|edge| {
            edge.target == self_block_op
                && edge.kind == crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Fallthrough
        }),
        "prefix block must fall through into the split self-loop block"
    );
    let self_block = &decoded_self.blocks[self_block_op.index as usize];
    assert!(
        self_block.successors.iter().any(|edge| {
            edge.target == self_block_op
                && edge.kind == crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Loop
        }),
        "split self-loop block must carry a Loop self-edge"
    );

    // Serializer patch_jump propagates out-of-range LOP_JUMPX failure as error without trapping.
    let mut err_bcb = BytecodeBuilder::new(None);
    err_bcb.begin_function(0, false);
    err_bcb.emit_e(LuauOpcode::LOP_JUMPX, 0);
    let mut err_fn = crate::records::bc_function::BcFunction::default();
    let target_block = err_fn.add_block();
    err_fn.block_op(target_block).expect("target block").startpc = (1u32 << 24) + 10;
    let mut err_consts = Vec::new();
    let mut serializer =
        crate::records::comp_time_bytecode_graph_serializer::CompTimeBytecodeGraphSerializer::comp_time_bytecode_graph_serializer_comp_time_bytecode_graph_serializer(
            &mut err_bcb,
            &mut err_fn,
            &mut err_consts,
        );
    serializer
        .base
        .patch_jump(&crate::records::jump_info::JumpInfo {
            op: LuauOpcode::LOP_JUMPX,
            instructionPC: 0,
            targetBlock: target_block,
        });
    assert!(serializer.error());

    let extract_emitted_insns = |bytes: &[u8]| -> Vec<u32> {
        let mut cursor = 5usize;
        let types_sz =
            nux_luau_common::functions::read_var_int::try_read_var_int(bytes, &mut cursor)
                .expect("types_sz");
        assert_eq!(types_sz, 0);
        let insn_count =
            nux_luau_common::functions::read_var_int::try_read_var_int(bytes, &mut cursor)
                .expect("insn_count") as usize;
        let mut out = Vec::with_capacity(insn_count);
        for _ in 0..insn_count {
            let word = u32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap());
            cursor += 4;
            out.push(word);
        }
        out
    };

    // Standalone LOP_JUMPX targeting the conditional inside a trampoline (t + 2) must prevent
    // trampoline collapse so the target block retains LOP_JUMPIF rather than becoming empty.
    let mut jump_into_trampoline_cond = encode_raw_function(&[
        (LuauOpcode::LOP_JUMPX as u32) | (2u32 << 8), // pc 0 -> pc 3 (trampoline conditional)
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),        // pc 1 -> pc 3 (trampoline start)
        (LuauOpcode::LOP_JUMPX as u32) | (3u32 << 8), // pc 2 -> pc 6
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, -2),     // pc 3 -> pc 2
        encode_ad(LuauOpcode::LOP_LOADN, 0, 1),       // pc 4
        return_one,                                   // pc 5
        encode_ad(LuauOpcode::LOP_LOADN, 0, 2),       // pc 6
        return_one,                                   // pc 7
    ]);
    jump_into_trampoline_cond[1] = 1; // numparams = 1
    let mut decoded_into_cond = crate::functions::from_function_bytecode::from_function_bytecode(
        jump_into_trampoline_cond,
        &mut strings,
    )
    .expect("direct jump into trampoline conditional must decode");
    assert_eq!(decoded_into_cond.instructions.len(), 8);
    let cond_target_block = decoded_into_cond.instructions[0].ops[0];
    let cond_first_inst = decoded_into_cond.blocks[cond_target_block.index as usize]
        .ops
        .front()
        .copied()
        .expect("target block for jump into trampoline conditional must not be empty");
    assert_eq!(
        cond_first_inst.kind,
        crate::enums::bc_op_kind::BcOpKind::Inst
    );
    assert_eq!(
        decoded_into_cond.instructions[cond_first_inst.index as usize].op,
        LuauOpcode::LOP_JUMPIF
    );
    let mut cond_bcb = BytecodeBuilder::new(None);
    let cond_serialized =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut cond_bcb,
            &mut decoded_into_cond,
        );
    assert!(!cond_serialized.is_empty());
    let cond_insns = extract_emitted_insns(&cond_serialized);
    assert_eq!(cond_insns[0] & 0xff, LuauOpcode::LOP_JUMPX as u32);
    let pc0_target =
        nux_luau_common::functions::get_jump_target::get_jump_target(cond_insns[0], 0) as usize;
    assert_eq!(
        cond_insns[pc0_target] & 0xff,
        LuauOpcode::LOP_JUMPIF as u32,
        "serialized LOP_JUMPX must still target LOP_JUMPIF, not fallthrough LOADN"
    );
    let cond_branch_target = nux_luau_common::functions::get_jump_target::get_jump_target(
        cond_insns[pc0_target],
        pc0_target as u32,
    ) as usize;
    assert_eq!(
        cond_insns[cond_branch_target] & 0xff,
        LuauOpcode::LOP_JUMPX as u32
    );
    let long_target_pc = nux_luau_common::functions::get_jump_target::get_jump_target(
        cond_insns[cond_branch_target],
        cond_branch_target as u32,
    ) as usize;
    assert_eq!(
        cond_insns[long_target_pc] & 0xff,
        LuauOpcode::LOP_LOADN as u32
    );
    assert_eq!(
        nux_luau_common::macros::luau_insn_d::LUAU_INSN_D(cond_insns[long_target_pc]),
        2
    );

    // Direct jump into the LOP_JUMPX inside a trampoline (t + 1) must also disable collapse.
    let mut jump_into_trampoline_jumpx = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, 1), // pc 0 -> pc 2 (trampoline JUMPX)
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),   // pc 1 -> pc 3 (trampoline start)
        (LuauOpcode::LOP_JUMPX as u32) | (3u32 << 8), // pc 2 -> pc 6
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, -2), // pc 3 -> pc 2
        encode_ad(LuauOpcode::LOP_LOADN, 0, 1),  // pc 4
        return_one,                              // pc 5
        encode_ad(LuauOpcode::LOP_LOADN, 0, 2),  // pc 6
        return_one,                              // pc 7
    ]);
    jump_into_trampoline_jumpx[1] = 1;
    let decoded_into_jumpx = crate::functions::from_function_bytecode::from_function_bytecode(
        jump_into_trampoline_jumpx,
        &mut strings,
    )
    .expect("direct jump into trampoline JUMPX must decode");
    assert_eq!(decoded_into_jumpx.instructions.len(), 8);
    let jumpx_target_block = decoded_into_jumpx.instructions[0].ops[1];
    let jumpx_first_inst = decoded_into_jumpx.blocks[jumpx_target_block.index as usize]
        .ops
        .front()
        .copied()
        .expect("target block for jump into trampoline JUMPX must not be empty");
    assert_eq!(
        decoded_into_jumpx.instructions[jumpx_first_inst.index as usize].op,
        LuauOpcode::LOP_JUMPX
    );

    // A jump trampoline is preserved intact through graph decode and serialization so the
    // LOP_JUMPX interrupt check on the taken branch is not lost when re-emitted.
    let mut jump_trampoline = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1), // pc 0 -> pc 2 (trampoline start)
        (LuauOpcode::LOP_JUMPX as u32) | (3u32 << 8), // pc 1 -> pc 5
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, -2), // pc 2 -> pc 1
        encode_ad(LuauOpcode::LOP_LOADN, 0, 1), // pc 3
        return_one,                            // pc 4
        encode_ad(LuauOpcode::LOP_LOADN, 0, 2), // pc 5
        return_one,                            // pc 6
    ]);
    jump_trampoline[1] = 1;
    let mut decoded_trampoline = crate::functions::from_function_bytecode::from_function_bytecode(
        jump_trampoline,
        &mut strings,
    )
    .expect("jump trampoline must decode intact");
    assert_eq!(decoded_trampoline.instructions.len(), 7);
    assert_eq!(decoded_trampoline.instructions[0].op, LuauOpcode::LOP_JUMP);
    assert_eq!(decoded_trampoline.instructions[1].op, LuauOpcode::LOP_JUMPX);
    assert_eq!(
        decoded_trampoline.instructions[2].op,
        LuauOpcode::LOP_JUMPIF
    );
    let mut tramp_bcb = BytecodeBuilder::new(None);
    let tramp_serialized =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut tramp_bcb,
            &mut decoded_trampoline,
        );
    assert!(!tramp_serialized.is_empty());
    let tramp_insns = extract_emitted_insns(&tramp_serialized);
    let jumpif_pc = tramp_insns
        .iter()
        .position(|&insn| (insn & 0xff) == LuauOpcode::LOP_JUMPIF as u32)
        .expect("serialized trampoline must retain LOP_JUMPIF");
    let jumpif_target = nux_luau_common::functions::get_jump_target::get_jump_target(
        tramp_insns[jumpif_pc],
        jumpif_pc as u32,
    ) as usize;
    assert_eq!(
        tramp_insns[jumpif_target] & 0xff,
        LuauOpcode::LOP_JUMPX as u32,
        "taken trampoline branch must still route through LOP_JUMPX to preserve interrupt checks"
    );
    let tramp_dest = nux_luau_common::functions::get_jump_target::get_jump_target(
        tramp_insns[jumpif_target],
        jumpif_target as u32,
    ) as usize;
    assert_eq!(tramp_insns[tramp_dest] & 0xff, LuauOpcode::LOP_LOADN as u32);
    assert_eq!(
        nux_luau_common::macros::luau_insn_d::LUAU_INSN_D(tramp_insns[tramp_dest]),
        2
    );

    // A trampoline whose own JUMPX targets its own interior (t + 2) is kept uncollapsed.
    let mut self_interior_trampoline = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),        // pc 0 -> pc 2
        (LuauOpcode::LOP_JUMPX as u32) | (0u32 << 8), // pc 1 -> pc 2 (own interior)
        encode_ad(LuauOpcode::LOP_JUMPIF, 0, -2),     // pc 2 -> pc 1
        return_zero,                                  // pc 3
    ]);
    self_interior_trampoline[1] = 1;
    let decoded_self_interior = crate::functions::from_function_bytecode::from_function_bytecode(
        self_interior_trampoline,
        &mut strings,
    )
    .expect("trampoline whose JUMPX targets its own interior must decode uncollapsed");
    assert_eq!(decoded_self_interior.instructions.len(), 4);

    // BytecodeGraphParser::is_jump_trampoline recognizes all D-operand jump trampolines
    // (including JUMPBACK and 2-word FORGLOOP) while rejecting standalone JUMPX sequences.
    let mut probe_fn = crate::records::bc_function::BcFunction::default();
    let probe_parser =
        crate::records::bytecode_graph_parser::BytecodeGraphParser::new(&mut probe_fn);
    let jumpback_trampoline = [
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),
        (LuauOpcode::LOP_JUMPX as u32) | ((((-1i32) as u32) & 0x00ff_ffff) << 8),
        encode_ad(LuauOpcode::LOP_JUMPBACK, 0, -2),
    ];
    assert!(probe_parser.is_jump_trampoline(0, &jumpback_trampoline));
    let forgloop_trampoline = [
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),
        (LuauOpcode::LOP_JUMPX as u32) | ((((-1i32) as u32) & 0x00ff_ffff) << 8),
        encode_ad(LuauOpcode::LOP_FORGLOOP, 0, -2),
        1u32, // FORGLOOP aux word
    ];
    assert!(probe_parser.is_jump_trampoline(0, &forgloop_trampoline));
    assert!(
        !probe_parser.is_jump_trampoline(0, &forgloop_trampoline[..3]),
        "truncated 2-word FORGLOOP trampoline must not match"
    );
    let non_d_trampoline = [
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),
        (LuauOpcode::LOP_JUMPX as u32) | (1u32 << 8),
        (LuauOpcode::LOP_JUMPX as u32) | ((((-2i32) as u32) & 0x00ff_ffff) << 8),
    ];
    assert!(!probe_parser.is_jump_trampoline(0, &non_d_trampoline));

    // Long generic `for` loop where BytecodeBuilder::expand_jumps routes LOP_FORGPREP through
    // a LOP_JUMPX trampoline must decode (keeping the CFG edge through JUMPX and reading
    // FORGLOOP's aux word across the trampoline) and round-trip cleanly.
    let mut long_for_bcb = BytecodeBuilder::new(None);
    let long_for_fid = long_for_bcb.begin_function(3, false);
    let prep_pc = long_for_bcb.emit_label();
    long_for_bcb.emit_ad(LuauOpcode::LOP_FORGPREP, 0, 0);
    let body_pc = long_for_bcb.emit_label();
    for _ in 0..33_000 {
        long_for_bcb.emit_abc(LuauOpcode::LOP_NOP, 0, 0, 0);
    }
    let loop_pc = long_for_bcb.emit_label();
    long_for_bcb.patch_jump_d(prep_pc, loop_pc);
    long_for_bcb.emit_ad(LuauOpcode::LOP_FORGLOOP, 0, 0);
    long_for_bcb.emit_aux(3); // 3 loop variables
    long_for_bcb.patch_jump_d(loop_pc, body_pc);
    long_for_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
    long_for_bcb.expand_jumps();
    long_for_bcb.end_function(6, 0, 0, 0);
    let long_for_raw_strings = long_for_bcb.get_string_table();
    let mut long_for_strings =
        crate::functions::from_function_bytecode::DecodedStringTable::new(&long_for_raw_strings);
    let mut decoded_long_for = crate::functions::from_function_bytecode::from_function_bytecode(
        long_for_bcb.get_function_data(long_for_fid),
        &mut long_for_strings,
    )
    .expect("long generic for loop with FORGPREP JUMPX trampoline must decode");
    let forgprep_inst = decoded_long_for
        .instructions
        .iter()
        .find(|inst| inst.op == LuauOpcode::LOP_FORGPREP)
        .expect("decoded long generic for loop must contain LOP_FORGPREP");
    let forgprep_target_block = forgprep_inst.ops[3];
    let forgprep_target_first = decoded_long_for.blocks[forgprep_target_block.index as usize]
        .ops
        .front()
        .copied()
        .expect("FORGPREP target block must not be empty");
    assert_eq!(
        decoded_long_for.instructions[forgprep_target_first.index as usize].op,
        LuauOpcode::LOP_JUMPX,
        "FORGPREP CFG edge must remain routed through LOP_JUMPX"
    );
    let mut long_for_rt_bcb = BytecodeBuilder::new(None);
    let long_for_rt =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut long_for_rt_bcb,
            &mut decoded_long_for,
        );
    assert!(!long_for_rt.is_empty());
    let long_for_rt_raw_strings = long_for_rt_bcb.get_string_table();
    let mut long_for_rt_strings =
        crate::functions::from_function_bytecode::DecodedStringTable::new(&long_for_rt_raw_strings);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            long_for_rt,
            &mut long_for_rt_strings,
        )
        .is_some(),
        "round-tripped long generic for loop must re-decode cleanly"
    );

    // Hostile FORGPREP -> JUMPX -> RETURN (non-FORGLOOP) and FORGPREP -> JUMPX cycle must fail.
    let bad_forgprep_via_jumpx = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1),        // pc 0 -> pc 2
        (LuauOpcode::LOP_JUMPX as u32) | (1u32 << 8), // pc 1 -> pc 3 (RETURN, not FORGLOOP)
        encode_ad(LuauOpcode::LOP_FORGPREP, 0, -2),   // pc 2 -> pc 1
        return_zero,                                  // pc 3
    ]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            bad_forgprep_via_jumpx,
            &mut strings,
        )
        .is_none()
    );
    let cyclic_forgprep_jumpx = encode_raw_function(&[
        encode_ad(LuauOpcode::LOP_JUMP, 0, 1), // pc 0 -> pc 2
        (LuauOpcode::LOP_JUMPX as u32) | ((((-1i32) as u32) & 0x00ff_ffff) << 8), // pc 1 -> pc 1
        encode_ad(LuauOpcode::LOP_FORGPREP, 0, -2), // pc 2 -> pc 1
        return_zero,                           // pc 3
    ]);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            cyclic_forgprep_jumpx,
            &mut strings,
        )
        .is_none()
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
fn failed_graph_serialization_rolls_back_prototype_on_shared_builder() {
    let mut shared_bcb = BytecodeBuilder::new(None);
    shared_bcb.set_dump_flags(BytecodeBuilder::DUMP_CODE);

    // Commit valid function 0 with a string constant and debug name.
    let fid0 = shared_bcb.begin_function(0, false);
    assert_eq!(fid0, 0);
    let keep_lit = shared_bcb.intern_owned_bytes(b"kept_func0_literal");
    let keep_name = shared_bcb.intern_owned_bytes(b"kept_func0_name");
    let cid0 = shared_bcb.add_constant_string(keep_lit);
    shared_bcb.set_debug_function_name(keep_name);
    shared_bcb.emit_ad(LuauOpcode::LOP_LOADK, 0, cid0 as i16);
    shared_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    shared_bcb.end_function(1, 0, 0, 0);
    assert_eq!(shared_bcb.functions.len(), 1);
    assert_eq!(
        shared_bcb.get_string_table(),
        vec![&b"kept_func0_literal"[..], &b"kept_func0_name"[..]]
    );
    assert_eq!(shared_bcb.debug_strings.len(), 2);
    assert_eq!(shared_bcb.owned_strings.len(), 2);

    // Trigger a serializer error (LOP_ADDK referencing constant index 256, out of 8-bit ABC range)
    // with new strings and debugname, and verify both the incomplete prototype and its new string
    // entries are rolled back while function 0's string IDs remain intact.
    let mut bad_fn = crate::records::bc_function::BcFunction::default();
    bad_fn.maxstacksize = 1;
    bad_fn.debugname = alloc::sync::Arc::from(&b"aborted_debug_name"[..]);
    let entry = bad_fn.add_block();
    bad_fn.entry_block = entry;
    let exit = bad_fn.add_block();
    bad_fn.exit_block = exit;
    bad_fn
        .constants
        .push(crate::records::bc_vm_const::BcVmConst {
            kind: crate::enums::bc_vm_const_kind::BcVmConstKind::String,
            value: crate::records::bc_vm_const::BcVmConstValue::String(alloc::sync::Arc::from(
                &b"aborted_string_literal"[..],
            )),
        });
    for i in 1..=256 {
        bad_fn
            .constants
            .push(crate::records::bc_vm_const::BcVmConst {
                kind: crate::enums::bc_vm_const_kind::BcVmConstKind::Number,
                value: crate::records::bc_vm_const::BcVmConstValue::Number(i as f64),
            });
    }
    let addk = bad_fn.add_inst();
    bad_fn.inst_op(addk).expect("addk").op = LuauOpcode::LOP_ADDK;
    bad_fn.inst_op(addk).expect("addk").block = entry;
    bad_fn.add_use_inst(
        addk,
        crate::records::bc_op::BcOp::bc_op_bc_op_kind_u32(
            crate::enums::bc_op_kind::BcOpKind::VmReg,
            0,
        ),
    );
    bad_fn.add_use_inst(
        addk,
        crate::records::bc_op::BcOp::bc_op_bc_op_kind_u32(
            crate::enums::bc_op_kind::BcOpKind::VmConst,
            256,
        ),
    );
    bad_fn
        .block_op(entry)
        .expect("entry")
        .append_instruction(addk);
    bad_fn.regs.insert(addk, 0);
    let failed_bytes =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut shared_bcb,
            &mut bad_fn,
        );
    assert!(failed_bytes.is_empty());
    assert_eq!(
        shared_bcb.functions.len(),
        1,
        "failed serialization must discard the incomplete prototype"
    );
    assert_eq!(shared_bcb.current_function, u32::MAX);
    assert_eq!(
        shared_bcb.get_string_table(),
        vec![&b"kept_func0_literal"[..], &b"kept_func0_name"[..]],
        "failed serialization must roll back newly added string_table entries"
    );
    assert_eq!(shared_bcb.debug_strings.len(), 2);
    assert_eq!(shared_bcb.owned_strings.len(), 2);

    // A LOP_JUMPX targeting an empty final block (startpc == insns.len()) must be rejected
    // during serialization and rolled back cleanly instead of emitting bytecode the VM rejects.
    let mut empty_target_fn = crate::records::bc_function::BcFunction::default();
    empty_target_fn.maxstacksize = 1;
    empty_target_fn.debugname = alloc::sync::Arc::from(&b"aborted_empty_target_jumpx"[..]);
    let jt_entry = empty_target_fn.add_block();
    let jt_empty_end = empty_target_fn.add_block();
    let jt_exit = empty_target_fn.add_block();
    empty_target_fn.entry_block = jt_entry;
    empty_target_fn.exit_block = jt_exit;
    empty_target_fn
        .block_op(jt_entry)
        .expect("jt_entry")
        .successors
        .push_back(crate::records::bc_block_edge::BcBlockEdge {
            kind: crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Branch,
            target: jt_empty_end,
        });
    empty_target_fn
        .block_op(jt_empty_end)
        .expect("jt_empty_end")
        .predecessors
        .push_back(crate::records::bc_block_edge::BcBlockEdge {
            kind: crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Branch,
            target: jt_entry,
        });
    let jumpx = empty_target_fn.add_inst();
    empty_target_fn.inst_op(jumpx).expect("jumpx").op = LuauOpcode::LOP_JUMPX;
    empty_target_fn.inst_op(jumpx).expect("jumpx").block = jt_entry;
    empty_target_fn.add_use_inst(jumpx, jt_empty_end);
    empty_target_fn
        .block_op(jt_entry)
        .expect("jt_entry")
        .append_instruction(jumpx);
    let empty_target_bytes =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut shared_bcb,
            &mut empty_target_fn,
        );
    assert!(
        empty_target_bytes.is_empty(),
        "LOP_JUMPX targeting an empty final block (startpc == insns.len()) must fail serialization"
    );
    assert_eq!(shared_bcb.functions.len(), 1);
    assert_eq!(shared_bcb.current_function, u32::MAX);
    assert!(!shared_bcb.has_jump_overflow());
    assert_eq!(
        shared_bcb.get_string_table(),
        vec![&b"kept_func0_literal"[..], &b"kept_func0_name"[..]]
    );
    assert_eq!(shared_bcb.debug_strings.len(), 2);
    assert_eq!(shared_bcb.owned_strings.len(), 2);

    // Direct patch_jump_e rejects target_label == insns.len() and abort_function rolls back state.
    let aborted_fid = shared_bcb.begin_function(0, false);
    assert_eq!(aborted_fid, 1);
    shared_bcb.emit_e(LuauOpcode::LOP_JUMPX, 0);
    assert!(!shared_bcb.patch_jump_e(0, 1));
    assert!(shared_bcb.has_jump_overflow());
    shared_bcb.abort_function();
    assert_eq!(shared_bcb.functions.len(), 1);
    assert_eq!(shared_bcb.current_function, u32::MAX);
    assert!(!shared_bcb.has_jump_overflow());

    // Subsequent valid function reuses prototype slot 1, keeps function 0's strings intact, and
    // omits all strings from rolled-back attempts in the finalized chunk.
    let fid1 = shared_bcb.begin_function(0, false);
    assert_eq!(fid1, 1);
    shared_bcb.emit_ad(LuauOpcode::LOP_LOADN, 0, 7);
    shared_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    shared_bcb.end_function(1, 0, 0, 0);
    assert_eq!(shared_bcb.functions.len(), 2);
    shared_bcb.set_main_function(fid1);
    shared_bcb.finalize();
    let final_bc = shared_bcb.get_bytecode();
    assert!(!final_bc.is_empty());
    assert!(final_bc
        .windows(b"kept_func0_literal".len())
        .any(|w| w == b"kept_func0_literal"));
    assert!(!final_bc
        .windows(b"aborted_string_literal".len())
        .any(|w| w == b"aborted_string_literal"));
    assert!(!final_bc
        .windows(b"aborted_debug_name".len())
        .any(|w| w == b"aborted_debug_name"));
    assert!(!final_bc
        .windows(b"aborted_empty_target_jumpx".len())
        .any(|w| w == b"aborted_empty_target_jumpx"));
}

#[test]
fn get_string_table_round_trips_non_utf8_and_shares_decoded_arcs() {
    let raw_bytes: &[u8] = b"\xff\x00\xfe\x80binary_name";
    let mut bcb = BytecodeBuilder::new(None);
    let sref = crate::records::string_ref::StringRef::from_bytes(raw_bytes);

    let fid1 = bcb.begin_function(0, false);
    let cid1 = bcb.add_constant_string(sref.clone());
    bcb.set_debug_function_name(sref.clone());
    bcb.push_debug_local(sref.clone(), 0, 0, 1);
    bcb.push_debug_local(sref.clone(), 1, 0, 1);
    bcb.push_debug_upval(sref.clone());
    bcb.emit_ad(LuauOpcode::LOP_LOADK, 0, cid1 as i16);
    bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    bcb.end_function(2, 1, 0, 0);

    let fid2 = bcb.begin_function(0, false);
    let cid2 = bcb.add_constant_string(sref.clone());
    bcb.set_debug_function_name(sref);
    bcb.emit_ad(LuauOpcode::LOP_LOADK, 0, cid2 as i16);
    bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    bcb.end_function(1, 0, 0, 0);

    bcb.set_main_function(fid1);
    bcb.finalize();

    let func_data1 = bcb.get_function_data(fid1);
    let func_data2 = bcb.get_function_data(fid2);
    let raw_string_table = bcb.get_string_table();
    assert_eq!(raw_string_table, vec![raw_bytes]);

    // Decode both functions against one chunk-scoped DecodedStringTable and confirm the same
    // Arc<[u8]> allocation is shared both within and across functions.
    let mut shared_table =
        crate::functions::from_function_bytecode::DecodedStringTable::new(&raw_string_table);
    let mut decoded1 = crate::functions::from_function_bytecode::from_function_bytecode(
        func_data1,
        &mut shared_table,
    )
    .expect("function 1 with non-UTF-8 string table entry must decode");
    let decoded2 = crate::functions::from_function_bytecode::from_function_bytecode(
        func_data2,
        &mut shared_table,
    )
    .expect("function 2 with non-UTF-8 string table entry must decode");

    let const_arc = decoded1.constants[0]
        .value
        .as_arc_bytes()
        .expect("expected string constant");
    assert_eq!(const_arc.as_ref(), raw_bytes);
    assert!(alloc::sync::Arc::ptr_eq(const_arc, &decoded1.debugname));
    assert_eq!(decoded1.locals.len(), 2);
    assert!(alloc::sync::Arc::ptr_eq(
        const_arc,
        &decoded1.locals[0].varname
    ));
    assert!(alloc::sync::Arc::ptr_eq(
        const_arc,
        &decoded1.locals[1].varname
    ));
    assert_eq!(decoded1.upvalue_names.len(), 1);
    assert!(alloc::sync::Arc::ptr_eq(
        const_arc,
        &decoded1.upvalue_names[0]
    ));
    assert!(alloc::sync::Arc::ptr_eq(
        const_arc,
        decoded2.constants[0]
            .value
            .as_arc_bytes()
            .expect("expected string constant in function 2")
    ));
    assert!(alloc::sync::Arc::ptr_eq(const_arc, &decoded2.debugname));

    // Round-trip through to_function_bytecode -> get_string_table -> from_function_bytecode.
    let mut bcb2 = BytecodeBuilder::new(None);
    let re_encoded =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut bcb2,
            &mut decoded1,
        );
    drop(decoded1);
    bcb2.set_main_function(0);
    bcb2.finalize();

    let raw_table2 = bcb2.get_string_table();
    assert_eq!(raw_table2, vec![raw_bytes]);
    let mut table2 = crate::functions::from_function_bytecode::DecodedStringTable::new(&raw_table2);
    let decoded_rt =
        crate::functions::from_function_bytecode::from_function_bytecode(re_encoded, &mut table2)
            .expect("round-tripped non-UTF-8 function must decode");
    assert_eq!(decoded_rt.constants[0].value.as_bytes(), raw_bytes);
    assert_eq!(decoded_rt.debugname.as_ref(), raw_bytes);
    assert_eq!(decoded_rt.locals[0].varname.as_ref(), raw_bytes);
    assert_eq!(decoded_rt.upvalue_names[0].as_ref(), raw_bytes);
}

#[test]
fn dump_constant_escapes_invalid_utf8_without_changing_serialized_bytes() {
    // `b"\xff\xfe\x80abc"` has no ASCII control bytes (< 0x20), so `printableStringConstant`
    // returns true, yet it is invalid UTF-8 and must be escaped safely when dumping.
    let binary_no_ctrl: &[u8] = b"\xff\xfe\x80abc";
    let binary_with_ctrl: &[u8] = b"\x01\xffxyz";

    let mut src_bcb = BytecodeBuilder::new(None);
    let fid = src_bcb.begin_function(0, false);
    let s1 = src_bcb.intern_owned_bytes(binary_no_ctrl);
    let s2 = src_bcb.intern_owned_bytes(binary_with_ctrl);
    let c1 = src_bcb.add_constant_string(s1);
    let c2 = src_bcb.add_constant_string(s2);
    src_bcb.emit_ad(LuauOpcode::LOP_LOADK, 0, c1 as i16);
    src_bcb.emit_ad(LuauOpcode::LOP_LOADK, 1, c2 as i16);
    src_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    src_bcb.end_function(2, 0, 0, 0);
    src_bcb.set_main_function(fid);
    src_bcb.finalize();

    let raw_table = src_bcb.get_string_table();
    let mut table = crate::functions::from_function_bytecode::DecodedStringTable::new(&raw_table);
    let mut decoded = crate::functions::from_function_bytecode::from_function_bytecode(
        src_bcb.get_function_data(fid),
        &mut table,
    )
    .expect("binary string constants must decode");

    // Round-trip with DUMP_CODE enabled so `end_function` formats every constant via `dump_constant`.
    let mut dump_bcb = BytecodeBuilder::new(None);
    dump_bcb.set_dump_flags(BytecodeBuilder::DUMP_CODE | BytecodeBuilder::DUMP_CONSTANTS);
    let rt_bytes =
        crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function(
            &mut dump_bcb,
            &mut decoded,
        );
    assert!(!rt_bytes.is_empty());
    let dump = &dump_bcb.functions[0].dump;
    assert!(
        dump.contains("'\\xFF\\xFE\\x80abc'"),
        "invalid UTF-8 without control bytes must be escaped in dump, got:\n{dump}"
    );
    assert!(
        dump.contains("'\\x01\\xFFxyz'"),
        "invalid UTF-8 with control bytes must be escaped in dump, got:\n{dump}"
    );

    dump_bcb.set_main_function(0);
    dump_bcb.finalize();
    let final_bc = dump_bcb.get_bytecode();
    assert!(final_bc
        .windows(binary_no_ctrl.len())
        .any(|w| w == binary_no_ctrl));
    assert!(final_bc
        .windows(binary_with_ctrl.len())
        .any(|w| w == binary_with_ctrl));
}

#[test]
fn long_jump_trampolines_do_not_exhaust_cfg_block_budget() {
    // 340 long conditional jumps to a shared return expand into 340 trampolines
    // (> 1,000 physical blocks when trampolines are kept intact, but only ~343 logical blocks).
    let mut bcb = BytecodeBuilder::new(None);
    let fid = bcb.begin_function(1, false);
    let mut jump_pcs = Vec::with_capacity(340);
    for _ in 0..340 {
        let jpc = bcb.emit_label();
        bcb.emit_ad(LuauOpcode::LOP_JUMPIF, 0, 0);
        jump_pcs.push(jpc);
    }
    for _ in 0..33_000 {
        bcb.emit_abc(LuauOpcode::LOP_NOP, 0, 0, 0);
    }
    let ret_pc = bcb.emit_label();
    bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
    for jpc in jump_pcs {
        bcb.patch_jump_d(jpc, ret_pc);
    }
    bcb.expand_jumps();
    bcb.end_function(1, 0, 0, 0);

    let raw_table = bcb.get_string_table();
    let mut table = crate::functions::from_function_bytecode::DecodedStringTable::new(&raw_table);
    let decoded = crate::functions::from_function_bytecode::from_function_bytecode(
        bcb.get_function_data(fid),
        &mut table,
    )
    .expect("340 long-jump trampolines must fit within the logical CFG block budget");
    assert!(decoded.blocks.len() > 1000);

    // Exceeding the logical block limit (> 1,000 non-trampoline blocks) must still be rejected.
    let mut too_many = BytecodeBuilder::new(None);
    let fid_big = too_many.begin_function(1, false);
    let mut big_jumps = Vec::with_capacity(1050);
    for _ in 0..1050 {
        let jpc = too_many.emit_label();
        too_many.emit_ad(LuauOpcode::LOP_JUMPIF, 0, 0);
        big_jumps.push(jpc);
    }
    let big_ret = too_many.emit_label();
    too_many.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
    for jpc in big_jumps {
        too_many.patch_jump_d(jpc, big_ret);
    }
    too_many.end_function(1, 0, 0, 0);

    let big_table = too_many.get_string_table();
    let mut big_decoded_table =
        crate::functions::from_function_bytecode::DecodedStringTable::new(&big_table);
    assert!(
        crate::functions::from_function_bytecode::from_function_bytecode(
            too_many.get_function_data(fid_big),
            &mut big_decoded_table,
        )
        .is_none(),
        "functions exceeding K_MAX_CFG_BLOCKS logical blocks must still be rejected"
    );
}
