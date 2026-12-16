//! Focused regression coverage for Luau 0.734 BytecodeOps and SCCP deltas.
#[test]
fn clear_strings_resets_string_ids_and_debug_names_together() {
    use crate::records::{bytecode_builder::BytecodeBuilder, string_ref::StringRef};
    let mut builder = BytecodeBuilder::new(None);
    builder.set_dump_flags(crate::enums::dump_flags::DumpFlags::Dump_Code as u32);
    let first = b"first";
    let second = b"second";
    builder.add_string_table_entry(StringRef::from_bytes(first));
    assert_eq!(builder.debug_strings.len(), 1);
    builder.clear_strings();
    assert!(builder.debug_strings.is_empty());
    assert_eq!(
        builder.add_string_table_entry(StringRef::from_bytes(second)),
        1
    );
    assert_eq!(builder.debug_strings.len(), 1);
}

#[test]
fn detailed_closure_constants_identify_named_and_anonymous_functions() {
    use crate::records::bytecode_builder::BytecodeBuilder;
    let mut builder = BytecodeBuilder::new(None);
    let id = builder.begin_function(0, false);
    let constant = builder.add_constant_closure(id);
    let mut dump = String::new();
    builder.dump_constant(&mut dump, constant, true);
    assert_eq!(dump, "function");
    builder.functions[id as usize].dumpname = "example".into();
    dump.clear();
    builder.dump_constant(&mut dump, constant, true);
    assert_eq!(dump, "function example");
    dump.clear();
    builder.dump_constant(&mut dump, constant, false);
    assert_eq!(dump, "'example'");
}

use crate::enums::{bc_imm_kind::BcImmKind, bc_op_kind::BcOpKind, bc_vm_const_kind::BcVmConstKind};
use crate::records::{
    bc_block::BcBlock,
    bc_function::BcFunction,
    bc_imm::{BcImm, BcImmValue},
    bc_inst_helper::BcInstHelper,
    bc_op::BcOp,
    bc_set_list::BcSetList,
    bc_vm_const::{BcVmConst, BcVmConstValue},
    bc_vm_const_impl::BcVmConstImpl,
};

#[test]
fn setlist_target_is_not_a_parameter_and_detach_removes_block_membership() {
    let mut graph = BcFunction::default();
    graph.blocks.push(BcBlock::default());
    let block = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Block, 0);
    let inst = graph.add_inst();
    let table = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, 2);
    let value = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, 3);
    for operand in [BcOp::new(), BcOp::new(), table, value] {
        graph.instructions[0].ops.push_back(operand);
    }
    graph.instructions[0].block = block;
    graph.blocks[0].ops.push_back(inst);
    {
        let mut setlist = BcSetList::<BcVmConst>::from(&mut graph, inst);
        assert_eq!(setlist.target(), table);
        assert_eq!(setlist.params(), vec![value]);
    }
    {
        let mut helper = BcInstHelper::new(&mut graph, inst);
        helper.detach();
        helper.detach();
    }
    assert!(graph.blocks[0].ops.is_empty());
    assert_eq!(graph.instructions[0].block, BcOp::new());
}

#[test]
fn sccp_incompatible_immediate_comparison_matches_upstream_zero() {
    let mut graph = BcFunction::default();
    graph.constants.push(BcVmConst {
        kind: BcVmConstKind::Boolean,
        value: BcVmConstValue::Boolean(true),
    });
    let implementation = BcVmConstImpl::new();
    let value = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmConst, 0);
    let immediate = BcImm {
        kind: BcImmKind::Int,
        value: BcImmValue::Int(1),
    };
    assert_eq!(
        implementation.cmp_bc_imm(&graph, &value, &immediate),
        Some(0)
    );
}

#[test]
fn add_string_table_entry_bytes_deduplicates_with_owned_entries() {
    use crate::records::{bytecode_builder::BytecodeBuilder, string_ref::StringRef};
    let mut builder = BytecodeBuilder::new(None);
    let idx_a = builder.add_string_table_entry_bytes(b"field");
    assert_eq!(builder.add_string_table_entry_bytes(b"field"), idx_a);
    assert_eq!(
        builder.add_string_table_entry(StringRef::from_bytes(b"field")),
        idx_a
    );
    let idx_empty = builder.add_string_table_entry_bytes(b"");
    assert_eq!(builder.add_string_table_entry_bytes(b""), idx_empty);
    assert_ne!(idx_empty, idx_a);
    let idx_nul = builder.add_string_table_entry_bytes(b"a\0b");
    let idx_prefix = builder.add_string_table_entry_bytes(b"a");
    assert_ne!(idx_nul, idx_prefix);
    assert_eq!(builder.add_string_table_entry_bytes(b"a\0b"), idx_nul);
    assert_eq!(builder.string_table.size(), 4);
}

#[test]
fn add_constant_table_rejects_oversized_shape() {
    use crate::records::{bytecode_builder::BytecodeBuilder, table_shape::TableShape};
    let mut builder = BytecodeBuilder::new(None);
    let _fid = builder.begin_function(0, false);
    let mut oversized = TableShape::default();
    oversized.length = TableShape::kMaxLength + 1;
    assert_eq!(builder.add_constant_table(&oversized), -1);
    assert!(builder.table_shapes.is_empty());
    assert!(builder.constants.is_empty());
}

#[test]
fn to_function_bytecode_aborts_on_missing_table_shape() {
    use crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function;
    use crate::records::bytecode_builder::BytecodeBuilder;
    let mut builder = BytecodeBuilder::new(None);
    let mut graph = BcFunction::default();
    graph.blocks.push(BcBlock::default());
    // Constant 0 references missing table shape 0; constant 1 is a valid number.
    graph.constants.push(BcVmConst {
        kind: BcVmConstKind::Table,
        value: BcVmConstValue::Table(0),
    });
    graph.constants.push(BcVmConst {
        kind: BcVmConstKind::Number,
        value: BcVmConstValue::Number(24.5),
    });
    let out = to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut builder, &mut graph);
    assert!(
        out.is_empty(),
        "missing shape must abort graph serialization instead of shifting constants"
    );
    assert_eq!(builder.current_function, u32::MAX);
}

#[test]
fn from_function_bytecode_rejects_truncated_and_overlong_varints() {
    use crate::functions::from_function_bytecode::{from_function_bytecode, DecodedStringTable};
    use nux_luau_common::enums::luau_bytecode_tag::LuauBytecodeTag;

    let mut strings = DecodedStringTable::new(&[]);

    // 1. Truncated varint for `types_size` after the 5-byte header.
    let truncated_types_size = vec![0, 0, 0, 0, 0, 0x80];
    assert!(
        from_function_bytecode(truncated_types_size, &mut strings).is_none(),
        "truncated varint must return None instead of panicking"
    );

    // 2. Overlong 5-byte varint with bits above bit 31 (`0x10` in 5th byte)
    //    for `types_size` (would have silently truncated to 0 before).
    let overlong_32_payload = vec![
        0, 0, 0, 0, 0, // header
        0x80, 0x80, 0x80, 0x80, 0x10, // types_size = 2^32 (overflows u32)
        0,    // codesize = 0
        0,    // sizek = 0
        0,    // psize = 0
        0,    // linedefined = 0
        0,    // debugname = 0
        0,    // lineinfo = 0
        0,    // debuginfo = 0
        0,    // feedbackvecsize = 0
    ];
    assert!(
        from_function_bytecode(overlong_32_payload, &mut strings).is_none(),
        ">32-bit varint in u32 field must be rejected"
    );

    // 3. 6-byte continuation-overflow varint for `types_size`.
    let overlong_32_continuation = vec![
        0, 0, 0, 0, 0, // header
        0x80, 0x80, 0x80, 0x80, 0x80, 0x00, // 6-byte varint for u32 field
        0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert!(
        from_function_bytecode(overlong_32_continuation, &mut strings).is_none(),
        "6-byte varint in u32 field must be rejected"
    );

    // 4. Overlong >64-bit varint in an integer constant.
    let overlong_64_integer = vec![
        0,
        0,
        0,
        0,
        0, // header
        0, // types_size = 0
        0, // codesize = 0
        1, // sizek = 1
        LuauBytecodeTag::LBC_CONSTANT_INTEGER.0 as u8,
        0, // is_negative = false
        0xff,
        0xff,
        0xff,
        0xff,
        0xff,
        0xff,
        0xff,
        0xff,
        0xff,
        0x02, // 10th byte bit 64 set
    ];
    assert!(
        from_function_bytecode(overlong_64_integer, &mut strings).is_none(),
        ">64-bit integer varint must be rejected"
    );
}

#[test]
fn to_function_bytecode_preserves_full_width_constant_ids() {
    use crate::functions::from_function_bytecode::{from_function_bytecode, DecodedStringTable};
    use crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function;
    use crate::records::bytecode_builder::BytecodeBuilder;
    use nux_luau_common::enums::luau_opcode::LuauOpcode;

    // Build a valid function containing 65,537 distinct constants and a single
    // LOADK referencing low constant 2.
    let mut seed_bcb = BytecodeBuilder::new(None);
    let fid = seed_bcb.begin_function(0, false);
    for i in 0..65_537u32 {
        assert_eq!(seed_bcb.add_constant_number(i as f64), i as i32);
    }
    seed_bcb.emit_ad(LuauOpcode::LOP_LOADK, 0, 2);
    seed_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    seed_bcb.end_function(2, 0, 0, 0);
    let seed_bytes = seed_bcb.get_function_data(fid);

    let mut strings = DecodedStringTable::new(&[]);
    let mut graph = from_function_bytecode(seed_bytes, &mut strings)
        .expect("65,537-constant function must decode");
    assert_eq!(graph.constants.len(), 65_537);

    // Round-trip through to_function_bytecode: must succeed without rejecting
    // constant IDs >= 65,536 when instructions only reference low IDs.
    let mut rt_bcb = BytecodeBuilder::new(None);
    let rt_bytes =
        to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut rt_bcb, &mut graph);
    assert!(
        !rt_bytes.is_empty(),
        "65,537 constants with low-ID LOADK must serialize cleanly"
    );
    let decoded = from_function_bytecode(rt_bytes, &mut strings)
        .expect("round-tripped 65,537-constant function must decode");
    assert_eq!(decoded.constants.len(), 65_537);

    // Pointing LOADK at constant 65,536 (> u16::MAX) must be rejected cleanly by
    // get_vm_const_input_d instead of truncating to 0.
    let loadk = graph
        .instructions
        .iter_mut()
        .find(|inst| inst.op == LuauOpcode::LOP_LOADK)
        .expect("decoded graph must contain LOADK");
    let vm_const_op = loadk
        .ops
        .iter_mut()
        .find(|op| op.kind == BcOpKind::VmConst)
        .expect("LOADK must reference a VmConst operand");
    vm_const_op.index = 65_536;

    let mut err_bcb = BytecodeBuilder::new(None);
    let err_bytes =
        to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut err_bcb, &mut graph);
    assert!(
        err_bytes.is_empty(),
        "LOADK targeting constant >= 65536 must fail serialization without truncating"
    );
    assert_eq!(err_bcb.current_function, u32::MAX);
}

#[test]
fn udataks_and_namecalludata_reject_key_ids_above_u16_max() {
    use crate::functions::from_function_bytecode::{from_function_bytecode, DecodedStringTable};
    use crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function;
    use crate::records::{bytecode_builder::BytecodeBuilder, string_ref::StringRef};
    use nux_luau_common::enums::luau_opcode::LuauOpcode;

    for (opcode, follow_call) in [
        (LuauOpcode::LOP_GETUDATAKS, false),
        (LuauOpcode::LOP_SETUDATAKS, false),
        (LuauOpcode::LOP_NAMECALLUDATA, true),
    ] {
        let mut seed_bcb = BytecodeBuilder::new(None);
        let fid = seed_bcb.begin_function(0, false);
        for i in 0..65_536u32 {
            assert_eq!(seed_bcb.add_constant_number(i as f64), i as i32);
        }
        let key_cid = seed_bcb.add_constant_string(StringRef::from_bytes(b"prop"));
        assert_eq!(key_cid, 65_536);

        seed_bcb.emit_abc(opcode, 0, 1, 0);
        // Valid low key index 0 for initial decode, then retargeted to 65_536.
        seed_bcb.emit_aux(0);
        if follow_call {
            seed_bcb.emit_abc(LuauOpcode::LOP_CALL, 0, 1, 1);
        }
        seed_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
        seed_bcb.end_function(2, 0, 0, 0);

        let string_table = seed_bcb.get_string_table();
        let mut strings = DecodedStringTable::new(&string_table);
        let mut graph = from_function_bytecode(seed_bcb.get_function_data(fid), &mut strings)
            .expect("seed udata function must decode");
        let inst = graph
            .instructions
            .iter_mut()
            .find(|inst| inst.op == opcode)
            .expect("decoded graph must contain udata opcode");
        let vm_const_op = inst
            .ops
            .iter_mut()
            .find(|op| op.kind == BcOpKind::VmConst)
            .expect("udata opcode must carry VmConst key operand");
        vm_const_op.index = 65_536;

        let mut rt_bcb = BytecodeBuilder::new(None);
        let rt_bytes =
            to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut rt_bcb, &mut graph);
        assert!(
            rt_bytes.is_empty(),
            "{opcode:?} with key ID 65,536 must abort serialization instead of corrupting cache slot"
        );
        assert_eq!(rt_bcb.current_function, u32::MAX);
    }
}

#[test]
fn serializer_rejects_missing_remap_constant_and_verifier_rejects_dangling_members() {
    use crate::functions::verify_use_consistency::verify_use_consistency;
    use crate::records::{
        bytecode_builder::BytecodeBuilder,
        comp_time_bytecode_graph_serializer::CompTimeBytecodeGraphSerializer,
    };
    use nux_luau_common::enums::luau_opcode::LuauOpcode;

    // Missing constant in remap must set serializer.error instead of returning 0.
    let mut graph = BcFunction::default();
    graph.constants.push(BcVmConst {
        kind: BcVmConstKind::Number,
        value: BcVmConstValue::Number(1.0),
    });
    graph.constants.push(BcVmConst {
        kind: BcVmConstKind::Number,
        value: BcVmConstValue::Number(2.0),
    });
    let inst_op = graph.add_inst();
    graph.instructions[inst_op.index as usize].op = LuauOpcode::LOP_LOADK;
    graph.instructions[inst_op.index as usize]
        .ops
        .push_back(BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmConst, 1));
    let mut inst_copy = graph.instructions[inst_op.index as usize].clone();

    let mut bcb = BytecodeBuilder::new(None);
    let mut short_remap = vec![0u32]; // length 1 -> constant 1 missing!
    let mut serializer =
        CompTimeBytecodeGraphSerializer::comp_time_bytecode_graph_serializer_comp_time_bytecode_graph_serializer(
            &mut bcb,
            &mut graph,
            &mut short_remap,
        );
    let _ = serializer.get_vm_const_input_raw(&mut inst_copy, 0);
    assert!(
        serializer.error(),
        "missing remap constant must set serializer error"
    );

    // verify_use_consistency must return false for dangling inst/phi block members.
    let mut bad_inst_fn = BcFunction::default();
    let mut blk = BcBlock::default();
    blk.ops
        .push_back(BcOp::bc_op_bc_op_kind_u32(BcOpKind::Inst, 99));
    bad_inst_fn.blocks.push(blk);
    assert!(
        !verify_use_consistency(&bad_inst_fn),
        "dangling instruction in live block must fail verify_use_consistency"
    );

    let mut bad_phi_fn = BcFunction::default();
    let mut blk_phi = BcBlock::default();
    blk_phi
        .phis
        .push_back(BcOp::bc_op_bc_op_kind_u32(BcOpKind::Phi, 42));
    bad_phi_fn.blocks.push(blk_phi);
    assert!(
        !verify_use_consistency(&bad_phi_fn),
        "dangling phi in live block must fail verify_use_consistency"
    );
}

#[test]
fn serializer_rejects_missing_immediates_and_missing_registers() {
    use crate::functions::from_function_bytecode::{from_function_bytecode, DecodedStringTable};
    use crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function;
    use crate::records::bytecode_builder::BytecodeBuilder;
    use nux_luau_common::enums::luau_opcode::LuauOpcode;

    let mut seed_bcb = BytecodeBuilder::new(None);
    let fid = seed_bcb.begin_function(0, false);
    seed_bcb.emit_ad(LuauOpcode::LOP_LOADN, 0, 24);
    seed_bcb.emit_ad(LuauOpcode::LOP_LOADN, 1, 42);
    seed_bcb.emit_abc(LuauOpcode::LOP_RETURN, 1, 2, 0);
    seed_bcb.end_function(2, 0, 0, 0);
    let seed_bytes = seed_bcb.get_function_data(fid);

    let mut strings = DecodedStringTable::new(&[]);
    let base_graph =
        from_function_bytecode(seed_bytes, &mut strings).expect("seed LOADN function must decode");

    // 1. Removing the immediate operand from the second LOADN must abort
    //    serialization rather than substituting slot 0 (`24`).
    let mut missing_imm = base_graph.clone();
    let second_loadn_idx = missing_imm
        .instructions
        .iter()
        .enumerate()
        .filter(|(_, inst)| inst.op == LuauOpcode::LOP_LOADN)
        .nth(1)
        .expect("must have two LOADN instructions")
        .0;
    missing_imm.instructions[second_loadn_idx].ops.clear();
    let mut bcb1 = BytecodeBuilder::new(None);
    let out1 =
        to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut bcb1, &mut missing_imm);
    assert!(
        out1.is_empty(),
        "missing immediate operand must abort serialization instead of reading slot 0"
    );
    assert_eq!(bcb1.current_function, u32::MAX);

    // 2. Removing the register assignment for the second LOADN must abort
    //    serialization rather than emitting a write to R0.
    let mut missing_reg = base_graph;
    let second_loadn_op = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Inst, second_loadn_idx as u32);
    assert!(missing_reg.regs.remove(&second_loadn_op).is_some());
    let mut bcb2 = BytecodeBuilder::new(None);
    let out2 =
        to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut bcb2, &mut missing_reg);
    assert!(
        out2.is_empty(),
        "missing register assignment must abort serialization instead of emitting R0"
    );
    assert_eq!(bcb2.current_function, u32::MAX);
}

#[test]
fn serializer_rejects_dangling_fallthrough_edge() {
    use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
    use crate::functions::from_function_bytecode::{from_function_bytecode, DecodedStringTable};
    use crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function;
    use crate::records::bc_block_edge::BcBlockEdge;
    use crate::records::bytecode_builder::BytecodeBuilder;
    use nux_luau_common::enums::luau_opcode::LuauOpcode;

    let mut seed_bcb = BytecodeBuilder::new(None);
    let fid = seed_bcb.begin_function(0, false);
    seed_bcb.emit_ad(LuauOpcode::LOP_LOADN, 0, 1);
    seed_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    seed_bcb.end_function(2, 0, 0, 0);
    let seed_bytes = seed_bcb.get_function_data(fid);

    let mut strings = DecodedStringTable::new(&[]);
    let mut graph =
        from_function_bytecode(seed_bytes, &mut strings).expect("seed function must decode");
    let entry_idx = graph.entry_block.index as usize;
    graph.blocks[entry_idx].successors.clear();
    graph.blocks[entry_idx].successors.push(BcBlockEdge {
        target: BcOp::bc_op_bc_op_kind_u32(BcOpKind::Block, 999),
        kind: BcBlockEdgeKind::Fallthrough,
    });

    let mut rt_bcb = BytecodeBuilder::new(None);
    let out = to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut rt_bcb, &mut graph);
    assert!(
        out.is_empty(),
        "dangling fallthrough block target must abort serialization"
    );
    assert_eq!(rt_bcb.current_function, u32::MAX);
}

#[test]
#[cfg(debug_assertions)]
fn validate_instructions_rejects_loop_register_overflow() {
    use crate::records::bytecode_builder::BytecodeBuilder;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use nux_luau_common::enums::luau_opcode::LuauOpcode;
    use nux_luau_common::functions::assert_handler::set_assert_handler;
    use nux_luau_common::type_aliases::assert_handler::AssertHandler;

    static ASSERT_HITS: AtomicUsize = AtomicUsize::new(0);

    fn record_assert(_expr: &str, _file: &str, _line: i32, _func: &str) -> i32 {
        ASSERT_HITS.fetch_add(1, Ordering::SeqCst);
        0
    }

    struct HandlerGuard(AssertHandler);
    impl Drop for HandlerGuard {
        fn drop(&mut self) {
            set_assert_handler(self.0);
        }
    }

    let _guard = HandlerGuard(set_assert_handler(Some(record_assert)));

    // Each case places a loop opcode whose high register offset would wrap past
    // 255 in u8 arithmetic (e.g. 254 + 2 == 0 in u8, which is < maxstacksize=255),
    // with a valid jump target so only the VREG! assertion should fire.
    let cases: &[(LuauOpcode, u8, i16, Option<u32>)] = &[
        (LuauOpcode::LOP_FORNPREP, 254, 0, None),
        (LuauOpcode::LOP_FORGPREP, 253, 0, None),
        (LuauOpcode::LOP_FORGLOOP, 253, 1, Some(1)),
        (LuauOpcode::LOP_FORGPREP_INEXT, 252, 0, None),
    ];

    for &(op, reg_a, jump_d, aux) in cases {
        ASSERT_HITS.store(0, Ordering::SeqCst);
        let mut bcb = BytecodeBuilder::new(None);
        let fid = bcb.begin_function(0, false);
        bcb.emit_ad(op, reg_a, jump_d);
        if let Some(aux_word) = aux {
            bcb.emit_aux(aux_word);
        }
        bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 1, 0);
        bcb.functions[fid as usize].maxstacksize = 255;
        bcb.validate_instructions();
        assert_eq!(
            ASSERT_HITS.load(Ordering::SeqCst),
            1,
            "expected exactly one VREG assert for {op:?} at reg A={reg_a}"
        );
    }
}

#[test]
fn bytecode_graph_roundtrip_preserves_high_bit_linedefined() {
    use crate::functions::from_function_bytecode::{from_function_bytecode, DecodedStringTable};
    use crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function;
    use crate::records::bytecode_builder::BytecodeBuilder;
    use nux_luau_common::enums::luau_opcode::LuauOpcode;

    let mut seed_bcb = BytecodeBuilder::new(None);
    let fid = seed_bcb.begin_function(0, false);
    seed_bcb.set_debug_function_line_defined(0x8000_0000u32 as i32);
    seed_bcb.emit_ad(LuauOpcode::LOP_LOADN, 0, 1);
    seed_bcb.emit_abc(LuauOpcode::LOP_RETURN, 0, 2, 0);
    seed_bcb.end_function(2, 0, 0, 0);
    let seed_bytes = seed_bcb.get_function_data(fid);

    let mut strings = DecodedStringTable::new(&[]);
    let mut graph =
        from_function_bytecode(seed_bytes, &mut strings).expect("high-bit linedefined must decode");
    assert_eq!(graph.linedefined, 0x8000_0000);

    let mut rt_bcb = BytecodeBuilder::new(None);
    let rt_bytes =
        to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut rt_bcb, &mut graph);
    assert!(!rt_bytes.is_empty());

    let mut strings2 = DecodedStringTable::new(&[]);
    let decoded = from_function_bytecode(rt_bytes, &mut strings2)
        .expect("round-tripped high-bit linedefined must decode");
    assert_eq!(decoded.linedefined, 0x8000_0000);
}

#[test]
fn serializer_rejects_out_of_range_projected_register() {
    use crate::functions::from_function_bytecode::{from_function_bytecode, DecodedStringTable};
    use crate::functions::to_function_bytecode_bytecode_graph::to_function_bytecode_bytecode_builder_comp_time_bc_function;
    use crate::records::bytecode_builder::BytecodeBuilder;
    use nux_luau_common::enums::luau_opcode::LuauOpcode;

    // Seed: R0 = 1; R1 = R0; return R1 (maxstacksize = 2).
    let mut seed_bcb = BytecodeBuilder::new(None);
    let fid = seed_bcb.begin_function(0, false);
    seed_bcb.emit_ad(LuauOpcode::LOP_LOADN, 0, 1);
    seed_bcb.emit_abc(LuauOpcode::LOP_MOVE, 1, 0, 0);
    seed_bcb.emit_abc(LuauOpcode::LOP_RETURN, 1, 2, 0);
    seed_bcb.end_function(2, 0, 0, 0);
    let seed_bytes = seed_bcb.get_function_data(fid);

    // Case 1: proj wraps past u8 (base=1 + proj.index=255 == 256 -> wraps to 0 in u8).
    // Case 2: proj does not wrap u8 but exceeds maxstacksize (base=1 + proj.index=1 == 2).
    for proj_index in [255u32, 1u32] {
        let mut strings = DecodedStringTable::new(&[]);
        let mut graph = from_function_bytecode(seed_bytes.clone(), &mut strings)
            .expect("seed function must decode");
        let base_vmreg = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, 1);
        let bad_proj = graph.add_proj(base_vmreg, proj_index);
        let move_inst = graph
            .instructions
            .iter_mut()
            .find(|i| i.op == LuauOpcode::LOP_MOVE)
            .expect("seed must contain LOP_MOVE");
        move_inst.ops[0] = bad_proj;

        let mut rt_bcb = BytecodeBuilder::new(None);
        let out =
            to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut rt_bcb, &mut graph);
        assert!(
            out.is_empty(),
            "out-of-range projected register (proj_index={proj_index}) must abort serialization"
        );
        assert_eq!(rt_bcb.current_function, u32::MAX);
    }

    // Case 3: VmReg with index >= 256 (wraps to 0 in u8).
    let mut strings = DecodedStringTable::new(&[]);
    let mut graph =
        from_function_bytecode(seed_bytes, &mut strings).expect("seed function must decode");
    let move_inst = graph
        .instructions
        .iter_mut()
        .find(|i| i.op == LuauOpcode::LOP_MOVE)
        .expect("seed must contain LOP_MOVE");
    move_inst.ops[0] = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, 256);

    let mut rt_bcb = BytecodeBuilder::new(None);
    let out = to_function_bytecode_bytecode_builder_comp_time_bc_function(&mut rt_bcb, &mut graph);
    assert!(
        out.is_empty(),
        "out-of-range VmReg (index=256) must abort serialization"
    );
    assert_eq!(rt_bcb.current_function, u32::MAX);
}
