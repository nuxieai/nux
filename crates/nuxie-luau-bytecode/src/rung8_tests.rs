use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::class_shape::ClassShape;
use crate::records::string_ref::StringRef;
use nuxie_luau_common::enums::luau_opcode::LuauOpcode;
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
    let old_classes = nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.get();
    let old_vector_double = nuxie_luau_common::FFlag::LuauCompileEmitVectorDouble.get();
    let old_cost_model = nuxie_luau_common::FFlag::LuauBytecodeCostModel.get();
    let old_call_feedback = nuxie_luau_common::FFlag::LuauEmitCallFeedback.get();

    nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.set(false);
    nuxie_luau_common::FFlag::LuauCompileEmitVectorDouble.set(false);
    nuxie_luau_common::FFlag::LuauBytecodeCostModel.set(false);
    nuxie_luau_common::FFlag::LuauEmitCallFeedback.set(false);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 7);

    nuxie_luau_common::FFlag::LuauEmitCallFeedback.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 11);

    nuxie_luau_common::FFlag::LuauBytecodeCostModel.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 12);

    nuxie_luau_common::FFlag::LuauCompileEmitVectorDouble.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 13);

    nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.set(true);
    assert_eq!(BytecodeBuilder::new(None).get_version(), 100);

    // The C tip has no version-10 selection branch; its ladder is
    // classes/13/12/11 followed by the pinned target 7.
    nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.set(old_classes);
    nuxie_luau_common::FFlag::LuauCompileEmitVectorDouble.set(old_vector_double);
    nuxie_luau_common::FFlag::LuauBytecodeCostModel.set(old_cost_model);
    nuxie_luau_common::FFlag::LuauEmitCallFeedback.set(old_call_feedback);
}

#[test]
fn class_shape_graph_decode_preserves_upstream_734_shape_layout() {
    let _guard = FFLAG_LOCK.lock().unwrap();
    let old_classes = nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.get();
    nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.set(true);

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

    nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.set(old_classes);
}
