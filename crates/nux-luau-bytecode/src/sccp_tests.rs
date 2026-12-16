use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::enums::constness::Constness;
use crate::functions::fold_constants::fold_constants;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_function::BcFunction;
use crate::records::bc_imm::{BcImm, BcImmValue};
use crate::records::bc_vm_const::{BcVmConst, BcVmConstValue};
use crate::records::bc_vm_const_impl::BcVmConstImpl;
use crate::records::constness_lattice::ConstnessLattice;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

fn number(value: f64) -> BcVmConst {
    BcVmConst {
        kind: BcVmConstKind::Number,
        value: BcVmConstValue::Number(value),
    }
}

#[test]
fn evaluates_numeric_arithmetic_and_deduplicates_results() {
    let mut func = BcFunction::default();
    let lhs = func.add_const(&number(7.0));
    let rhs = func.add_const(&number(3.0));
    let existing = func.add_const(&number(10.0));
    let ops = BcVmConstImpl::new();

    assert_eq!(
        ops.evaluate(&mut func, &lhs, &rhs, LuauOpcode::LOP_ADD),
        Some(existing)
    );
    let quotient = ops
        .evaluate(&mut func, &lhs, &rhs, LuauOpcode::LOP_IDIV)
        .expect("constant quotient");
    assert_eq!(
        func.const_op(quotient).expect("quotient").value.as_number(),
        2.0
    );
}

#[test]
fn evaluates_division_by_zero_with_ieee_results() {
    let mut func = BcFunction::default();
    let one = func.add_const(&number(1.0));
    let zero = func.add_const(&number(0.0));
    let ops = BcVmConstImpl::new();

    let div = ops
        .evaluate(&mut func, &one, &zero, LuauOpcode::LOP_DIV)
        .expect("division by zero is folded");
    let idiv = ops
        .evaluate(&mut func, &one, &zero, LuauOpcode::LOP_IDIV)
        .expect("floor division by zero is folded");

    assert_eq!(
        func.const_op(div).expect("div").value.as_number(),
        f64::INFINITY
    );
    assert_eq!(
        func.const_op(idiv).expect("idiv").value.as_number(),
        f64::INFINITY
    );
    assert_eq!(
        ops.evaluate(&mut func, &one, &zero, LuauOpcode::LOP_MOD),
        None
    );
}

#[test]
fn set_ops_rebuilds_def_use_links() {
    let mut func = BcFunction::default();
    let block = func.add_block();
    let old = func.add_inst();
    let new = func.add_inst();
    let user = func.add_inst();

    for op in [old, new, user] {
        func.instructions[op.index as usize].block = block;
        func.blocks[block.index as usize].ops.push_back(op);
    }
    func.instructions[user.index as usize].ops.push(old);
    func.instructions[old.index as usize].uses.push(user);

    func.set_ops(user, &[new]);

    assert!(func.instructions[old.index as usize].uses.is_empty());
    assert_eq!(func.instructions[new.index as usize].uses, vec![user]);
    assert_eq!(
        func.instructions[user.index as usize].ops.as_slice(),
        &[new]
    );
}

#[test]
fn preserves_luau_truthiness_and_optional_comparisons() {
    let mut func = BcFunction::default();
    let nil = func.add_const(&BcVmConst::new());
    let number = func.add_const(&number(1.0));
    let false_imm = BcImm {
        kind: BcImmKind::Boolean,
        value: BcImmValue::Boolean(false),
    };
    let false_op = func.add_imm_value(&false_imm);
    let ops = BcVmConstImpl::new();

    assert_eq!(ops.falsey(&func, &nil), Some(true));
    assert_eq!(ops.falsey(&func, &false_op), Some(true));
    assert_eq!(ops.eq_int(&func, &number, 1), Some(true));
    assert_eq!(ops.eq_bool(&func, &number, true), None);
}

#[test]
fn lattice_meet_keeps_equal_constants_and_drops_disagreement() {
    let op = crate::records::bc_op::BcOp::new();
    let top = ConstnessLattice::default();
    let constant = ConstnessLattice::from_vm_const(Constness::VmConstant, op);

    assert_eq!(top.merge(&constant), constant);
    assert_eq!(constant.merge(&constant), constant);
    assert_eq!(
        constant
            .merge(&ConstnessLattice::from_kind(Constness::NotAConstant))
            .kind,
        Constness::NotAConstant
    );
}

#[test]
fn sccp_rewrites_folded_immediate_arithmetic_to_loadn() {
    let mut func = BcFunction::default();
    let entry = func.add_block();
    let exit = func.add_block();
    func.entry_block = entry;
    func.exit_block = exit;
    func.blocks[entry.index as usize]
        .successors
        .push(BcBlockEdge {
            kind: BcBlockEdgeKind::Fallthrough,
            target: exit,
        });

    let lhs_imm = func.add_imm_value(&BcImm {
        kind: BcImmKind::Int,
        value: BcImmValue::Int(-7),
    });
    let rhs_imm = func.add_imm_value(&BcImm {
        kind: BcImmKind::Int,
        value: BcImmValue::Int(3),
    });
    let lhs = func.add_inst();
    func.instructions[lhs.index as usize].op = LuauOpcode::LOP_LOADN;
    func.instructions[lhs.index as usize].block = entry;
    func.instructions[lhs.index as usize].ops.push(lhs_imm);
    let rhs = func.add_inst();
    func.instructions[rhs.index as usize].op = LuauOpcode::LOP_LOADN;
    func.instructions[rhs.index as usize].block = entry;
    func.instructions[rhs.index as usize].ops.push(rhs_imm);
    let idiv = func.add_inst();
    func.instructions[idiv.index as usize].op = LuauOpcode::LOP_IDIV;
    func.instructions[idiv.index as usize].block = entry;
    func.instructions[idiv.index as usize].ops.push(lhs);
    func.instructions[idiv.index as usize].ops.push(rhs);
    func.instructions[lhs.index as usize].uses.push(idiv);
    func.instructions[rhs.index as usize].uses.push(idiv);
    func.blocks[entry.index as usize]
        .ops
        .extend([lhs, rhs, idiv]);

    let ops = BcVmConstImpl::new();
    fold_constants(&mut func, &ops);

    let folded = &func.instructions[idiv.index as usize];
    assert_eq!(folded.op, LuauOpcode::LOP_LOADN);
    assert_eq!(folded.ops.len(), 1);
    assert_eq!(
        func.imm_op(folded.ops[0]).expect("imm").value.as_int(),
        -3,
        "Luau integer division rounds toward negative infinity"
    );
}

fn fold_vm_constant_arithmetic(opcode: LuauOpcode, value: f64) -> LuauOpcode {
    let mut func = BcFunction::default();
    let entry = func.add_block();
    let exit = func.add_block();
    func.entry_block = entry;
    func.exit_block = exit;
    func.blocks[entry.index as usize]
        .successors
        .push(BcBlockEdge {
            kind: BcBlockEdgeKind::Fallthrough,
            target: exit,
        });

    let constant = func.add_const(&number(value));
    let load = func.add_inst();
    func.instructions[load.index as usize].op = LuauOpcode::LOP_LOADK;
    func.instructions[load.index as usize].block = entry;
    func.instructions[load.index as usize].ops.push(constant);
    let arithmetic = func.add_inst();
    func.instructions[arithmetic.index as usize].op = opcode;
    func.instructions[arithmetic.index as usize].block = entry;
    func.instructions[arithmetic.index as usize].ops.push(
        crate::records::bc_op::BcOp::bc_op_bc_op_kind_u32(
            crate::enums::bc_op_kind::BcOpKind::VmReg,
            0,
        ),
    );
    func.instructions[arithmetic.index as usize].ops.push(load);
    func.instructions[load.index as usize].uses.push(arithmetic);
    func.blocks[entry.index as usize]
        .ops
        .extend([load, arithmetic]);

    let ops = BcVmConstImpl::new();
    fold_constants(&mut func, &ops);
    func.instructions[arithmetic.index as usize].op
}

#[test]
fn sccp_preserves_upstream_unmatched_zero_and_one_arithmetic_cases() {
    assert_eq!(
        fold_vm_constant_arithmetic(LuauOpcode::LOP_DIV, 0.0),
        LuauOpcode::LOP_DIV
    );
    assert_eq!(
        fold_vm_constant_arithmetic(LuauOpcode::LOP_ADD, 1.0),
        LuauOpcode::LOP_ADD
    );
}

#[test]
fn missing_vm_const_keeps_sccp_branches_unknown() {
    use crate::enums::bc_op_kind::BcOpKind;
    use crate::enums::condition_state::ConditionState;
    use crate::records::bc_op::BcOp;
    use crate::records::sccp_interpreter::SccpInterpreter;
    use crate::records::sccp_state::SccpState;

    let mut func = BcFunction::default();
    let ops = BcVmConstImpl::new();
    let missing_const = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmConst, 99);
    let imm_int = BcImm {
        kind: BcImmKind::Int,
        value: BcImmValue::Int(0),
    };

    assert_eq!(ops.falsey(&func, &missing_const), None);
    assert_eq!(ops.cmp_bc_op(&func, &missing_const, &missing_const), None);
    assert_eq!(ops.cmp_bc_imm(&func, &missing_const, &imm_int), None);
    assert_eq!(ops.kind_equals(&func, &missing_const, &missing_const), None);

    let inst = func.add_inst();
    func.instructions[inst.index as usize].op = LuauOpcode::LOP_JUMPXEQKNIL;
    let lhs_op = func.add_inst();
    let rhs_op = func.add_inst();
    func.instructions[inst.index as usize].ops.push(lhs_op);

    let mut state = SccpState::default();
    state.op_constness.set(
        lhs_op,
        ConstnessLattice::from_vm_const(Constness::VmConstant, missing_const),
    );
    state.op_constness.set(
        rhs_op,
        ConstnessLattice::from_imm_const(Constness::ImmConstant, imm_int),
    );

    let mut interp = SccpInterpreter::new(&ops);
    assert_eq!(
        interp.evaluate_condition(&mut state, &func, lhs_op),
        ConditionState::Unknown
    );
    assert_eq!(
        interp.evaluate_comparison_condition(
            &mut state,
            &func,
            LuauOpcode::LOP_JUMPIFEQ,
            lhs_op,
            rhs_op,
        ),
        ConditionState::Unknown
    );
    assert_eq!(
        interp.evaluate_comparison_condition(
            &mut state,
            &func,
            LuauOpcode::LOP_JUMPIFEQ,
            rhs_op,
            lhs_op,
        ),
        ConditionState::Unknown
    );
    assert_eq!(
        interp.evaluate_xeqk_condition(&mut state, &mut func, inst),
        ConditionState::Unknown
    );
}

#[test]
fn invalid_handles_return_none_and_keep_graph_consistent() {
    use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
    use crate::enums::bc_op_kind::BcOpKind;
    use crate::functions::count_uses::count_uses;
    use crate::functions::uses_of::uses_of;
    use crate::records::bc_inst_helper::BcInstHelper;
    use crate::records::bc_op::BcOp;
    use crate::records::bytecode_graph_parser::BytecodeGraphParser;

    let mut func = BcFunction::default();
    let valid_block = func.add_block();
    let valid_inst = func.add_inst();
    let valid_phi = func.add_phi();
    let bad_inst = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Inst, 99);
    let bad_block = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Block, 99);
    let bad_phi = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Phi, 99);

    // Checked lookups return None / &[] consistently in debug and release builds.
    assert!(func.block_op(valid_inst).is_none());
    assert!(func.const_op(valid_inst).is_none());
    assert!(func.const_op_ref(valid_inst).is_none());
    assert!(func.imm_op(valid_inst).is_none());
    assert!(func.inst_op(valid_block).is_none());
    assert!(func.phi_op(valid_inst).is_none());
    assert!(func.proj_op(valid_inst).is_none());
    assert!(func.inst(bad_inst).operator_deref().is_none());
    assert!(BcInstHelper::new(&mut func, bad_inst)
        .operator_deref()
        .is_none());
    assert!(uses_of(&func, valid_block).is_empty());

    // Attachment helpers validate both endpoints before mutating either side.
    BcInstHelper::new(&mut func, bad_inst).append_to(valid_block);
    BcInstHelper::new(&mut func, bad_inst).prepend_to(valid_block);
    assert!(func.blocks[valid_block.index as usize].ops.is_empty());

    BcInstHelper::new(&mut func, valid_inst).append_to(bad_block);
    BcInstHelper::new(&mut func, valid_inst).prepend_to(bad_block);
    assert_eq!(
        func.instructions[valid_inst.index as usize].block,
        BcOp::default()
    );

    let other_inst = func.add_inst();
    BcInstHelper::new(&mut func, other_inst).insert_before(valid_inst);
    assert_eq!(
        func.instructions[other_inst.index as usize].block,
        BcOp::default()
    );
    assert!(func.blocks[valid_block.index as usize].ops.is_empty());

    // add_use_inst / add_use_phi do not record uses when either consumer or producer is invalid.
    func.add_use_inst(bad_inst, valid_inst);
    func.add_use_phi(bad_phi, valid_phi);
    assert_eq!(count_uses(&func, valid_inst, bad_inst), 0);
    assert_eq!(count_uses(&func, valid_phi, bad_phi), 0);

    func.add_use_inst(valid_inst, bad_inst);
    func.add_use_inst(valid_inst, bad_phi);
    func.add_use_phi(valid_phi, bad_inst);
    func.add_use_phi(valid_phi, bad_phi);
    assert!(func.instructions[valid_inst.index as usize].ops.is_empty());
    assert!(func.phis[valid_phi.index as usize].ops.is_empty());

    // add_successor validates both endpoints before mutating either block.
    let mut parser = BytecodeGraphParser::new(&mut func);
    assert!(!parser.add_successor(valid_block, bad_block, BcBlockEdgeKind::Fallthrough));
    assert!(!parser.add_successor(bad_block, valid_block, BcBlockEdgeKind::Fallthrough));
    assert!(func.blocks[valid_block.index as usize]
        .successors
        .is_empty());
    assert!(func.blocks[valid_block.index as usize]
        .predecessors
        .is_empty());
}

#[test]
fn inliner_rejects_call_with_missing_immediate_count_without_mutating_caller() {
    use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
    use crate::enums::bc_op_kind::BcOpKind;
    use crate::functions::inline_call::inline_call;
    use crate::records::bc_block_edge::BcBlockEdge;
    use crate::records::bc_inst_helper::BcInstHelper;
    use crate::records::bc_op::BcOp;

    let mut caller = BcFunction::default();
    caller.maxstacksize = 4;
    let entry = caller.add_block();
    let exit = caller.add_block();
    caller.entry_block = entry;
    caller.exit_block = exit;
    caller.blocks[entry.index as usize]
        .successors
        .push_back(BcBlockEdge {
            kind: BcBlockEdgeKind::Fallthrough,
            target: exit,
        });
    caller.blocks[exit.index as usize]
        .predecessors
        .push_back(BcBlockEdge {
            kind: BcBlockEdgeKind::Fallthrough,
            target: entry,
        });

    let param_imm = caller.add_imm_value(&BcImm {
        kind: BcImmKind::Int,
        value: BcImmValue::Int(0),
    });
    let missing_return_imm = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Imm, 99);
    let fb_imm = caller.add_imm_value(&BcImm {
        kind: BcImmKind::Int,
        value: BcImmValue::Int(0),
    });
    let callee_reg = BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, 0);

    let call_op = caller.add_inst();
    caller.instructions[call_op.index as usize].op = LuauOpcode::LOP_CALLFB;
    caller.instructions[call_op.index as usize].block = entry;
    caller.instructions[call_op.index as usize]
        .ops
        .push(param_imm);
    caller.instructions[call_op.index as usize]
        .ops
        .push(missing_return_imm);
    caller.instructions[call_op.index as usize].ops.push(fb_imm);
    caller.instructions[call_op.index as usize]
        .ops
        .push(callee_reg);
    caller.blocks[entry.index as usize].ops.push_back(call_op);
    caller.regs.insert(call_op, 0);

    assert_eq!(
        BcInstHelper::new(&mut caller, call_op).int_imm_input(1),
        None
    );

    let mut target = BcFunction::default();
    target.maxstacksize = 2;
    let t_entry = target.add_block();
    let t_exit = target.add_block();
    target.entry_block = t_entry;
    target.exit_block = t_exit;
    target.blocks[t_entry.index as usize]
        .successors
        .push_back(BcBlockEdge {
            kind: BcBlockEdgeKind::Fallthrough,
            target: t_exit,
        });
    target.blocks[t_exit.index as usize]
        .predecessors
        .push_back(BcBlockEdge {
            kind: BcBlockEdgeKind::Fallthrough,
            target: t_entry,
        });

    let blocks_before = caller.blocks.len();
    let maxstack_before = caller.maxstacksize;
    assert!(!inline_call(&mut caller, &mut target, call_op, 1, 1));
    assert_eq!(caller.blocks.len(), blocks_before);
    assert_eq!(caller.maxstacksize, maxstack_before);
}
