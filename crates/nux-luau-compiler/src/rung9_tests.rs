use crate::functions::get_builtin_function_id::get_builtin_function_id;
use crate::functions::get_builtin_info::get_builtin_info;
use crate::records::builtin::Builtin;
use crate::records::builtin_info::BuiltinInfo;
use crate::records::compile_options::ResolvedCompileOptions;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::*;

fn builtin(names: &mut AstNameTable, object: &str, method: &str) -> Builtin {
    Builtin {
        object: names.get_or_add_str(object),
        method: names.get_or_add_str(method),
    }
}

#[test]
fn rive_builtin_names_have_pinned_ids() {
    let mut names = AstNameTable::new();
    let options = ResolvedCompileOptions::default();
    let cases = [
        ("math", "fround", LBF_RIVE_FROUND as i32),
        ("Vector", "xy", LBF_VECTOR as i32),
        ("Vector", "distance", LBF_RIVE_VECTOR_DISTANCE as i32),
        (
            "Vector",
            "distanceSquared",
            LBF_RIVE_VECTOR_DISTANCE_SQUARED as i32,
        ),
        ("Vector", "origin", LBF_RIVE_VECTOR_ORIGIN as i32),
        (
            "Vector",
            "lengthSquared",
            LBF_RIVE_VECTOR_LENGTH_SQUARED as i32,
        ),
        ("Vector", "dot", LBF_RIVE_VECTOR_DOT as i32),
        ("Vector", "length", LBF_RIVE_VECTOR_MAGNITUDE as i32),
        ("Vector", "normalized", LBF_RIVE_VECTOR_NORMALIZE as i32),
        ("Vector", "lerp", LBF_RIVE_VECTOR_LERP as i32),
        ("Vector", "cross", LBF_RIVE_VECTOR2_CROSS as i32),
        (
            "Vector",
            "scaleAndAdd",
            LBF_RIVE_VECTOR_SCALE_AND_ADD as i32,
        ),
        (
            "Vector",
            "scaleAndSub",
            LBF_RIVE_VECTOR_SCALE_AND_SUB as i32,
        ),
    ];

    for (object, method, expected) in cases {
        let b = builtin(&mut names, object, method);
        assert_eq!(
            get_builtin_function_id(&b, &names, &options),
            expected,
            "{object}.{method}"
        );
    }

    let b1 = builtin(&mut names, "vector", "origin");
    assert_eq!(get_builtin_function_id(&b1, &names, &options), -1);
    let b2 = builtin(&mut names, "Vector", "Distance");
    assert_eq!(get_builtin_function_id(&b2, &names, &options), -1);
}

#[test]
fn rive_builtin_layout_and_arities_are_exact() {
    assert_eq!(LBF_RIVE_FROUND as u8, 243);
    assert_eq!(LBF_RIVE_VECTOR_DISTANCE as u8, 245);
    assert_eq!(LBF_RIVE_VECTOR_SCALE_AND_SUB as u8, 255);

    let cases = [
        (LBF_RIVE_FROUND, 1),
        (LBF_RIVE_VECTOR_DISTANCE, 2),
        (LBF_RIVE_VECTOR_DISTANCE_SQUARED, 2),
        (LBF_RIVE_VECTOR_ORIGIN, 0),
        (LBF_RIVE_VECTOR_LENGTH_SQUARED, 1),
        (LBF_RIVE_VECTOR_DOT, 2),
        (LBF_RIVE_VECTOR_MAGNITUDE, 1),
        (LBF_RIVE_VECTOR_NORMALIZE, 1),
        (LBF_RIVE_VECTOR_LERP, 3),
        (LBF_RIVE_VECTOR2_CROSS, 2),
        (LBF_RIVE_VECTOR_SCALE_AND_ADD, 3),
        (LBF_RIVE_VECTOR_SCALE_AND_SUB, 3),
    ];

    for (id, params) in cases {
        let info = get_builtin_info(id as i32);
        assert_eq!(info.params, params);
        assert_eq!(info.results, 1);
        assert_eq!(info.flags, BuiltinInfo::Flag_NoneSafe);
    }
}

#[test]
fn integer_buffer_fastcalls_require_both_dark_flags() {
    let _guard = crate::rung8_tests::FLAG_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut names = AstNameTable::new();
    let options = ResolvedCompileOptions::default();
    let read_b = builtin(&mut names, "buffer", "readinteger");
    let write_b = builtin(&mut names, "buffer", "writeinteger");

    nux_luau_common::FFlag::LuauIntegerFastcalls.push_test_override(true);
    nux_luau_common::FFlag::LuauIntegerBufferFastcalls.push_test_override(false);
    let read_with_buffer_flag_off = get_builtin_function_id(&read_b, &names, &options);
    let write_with_buffer_flag_off = get_builtin_function_id(&write_b, &names, &options);
    nux_luau_common::FFlag::LuauIntegerBufferFastcalls.pop_test_override();
    nux_luau_common::FFlag::LuauIntegerFastcalls.pop_test_override();

    nux_luau_common::FFlag::LuauIntegerFastcalls.push_test_override(true);
    nux_luau_common::FFlag::LuauIntegerBufferFastcalls.push_test_override(true);
    let read_with_both_on = get_builtin_function_id(&read_b, &names, &options);
    let write_with_both_on = get_builtin_function_id(&write_b, &names, &options);
    nux_luau_common::FFlag::LuauIntegerBufferFastcalls.pop_test_override();
    nux_luau_common::FFlag::LuauIntegerFastcalls.pop_test_override();

    assert_eq!(read_with_buffer_flag_off, -1);
    assert_eq!(write_with_buffer_flag_off, -1);
    assert_eq!(read_with_both_on, LBF_BUFFER_READINTEGER as i32);
    assert_eq!(write_with_both_on, LBF_BUFFER_WRITEINTEGER as i32);
}
