use crate::enums::type_constant_folding::Type;
use crate::functions::cnum::cnum;
use crate::functions::compile_or_throw_compiler_alt_b::compile_or_throw_bytecode_builder_string_compile_options_parse_options;
use crate::functions::fold_binary::fold_binary;
use crate::functions::fold_builtin::fold_builtin;
use crate::records::compile_options::CompileOptions;
use crate::records::constant::{ConstStringPool, Constant, ConstantData};
use nux_luau_ast::records::ast_expr_binary::AstExprBinaryOp;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::LBF_VECTOR;

#[test]
fn vector_builtin_folding_respects_component_precision() {
    let mut const_strings = ConstStringPool::new();
    let args = [cnum(1.0 / 3.0), cnum(2.0), cnum(3.0)];

    let vectorf = fold_builtin(&mut const_strings, LBF_VECTOR as i32, &args, false);
    let vectord = fold_builtin(&mut const_strings, LBF_VECTOR as i32, &args, true);

    assert_eq!(vectorf.r#type, Type::Type_Vectorf);
    assert_eq!(vectord.r#type, Type::Type_Vectord);
    assert_eq!(vectorf.data.as_vectorf()[0], (1.0 / 3.0) as f32);
    assert_eq!(vectord.data.as_vectord()[0], 1.0 / 3.0);
    assert_eq!(CompileOptions::default().vector_precision, 0);
}

#[test]
fn double_vector_arithmetic_preserves_double_components() {
    let mut const_strings = ConstStringPool::new();
    let lhs = Constant {
        r#type: Type::Type_Vectord,
        data: ConstantData::Vectord([1.0 / 3.0, 4.0, 9.0, 0.0]),
    };
    let rhs = Constant {
        r#type: Type::Type_Vectord,
        data: ConstantData::Vectord([3.0, 2.0, 3.0, 0.0]),
    };
    let mut result = Constant::default();

    fold_binary(
        &mut result,
        AstExprBinaryOp::Mul,
        &lhs,
        &rhs,
        &mut const_strings,
    );

    assert_eq!(result.r#type, Type::Type_Vectord);
    assert_eq!(result.data.as_vectord(), [1.0, 8.0, 27.0, 0.0]);
}

#[test]
fn class_declarations_are_hoisted_for_forward_references() {
    let _guard = crate::rung8_tests::FLAG_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let _flag = crate::rung8_tests::ScopedFlag::enter(
        &nux_luau_common::FFlag::DebugLuauUserDefinedClasses,
        true,
    );

    let source = "local ref = Point\nclass Point\n    public x\nend\nreturn ref, Point";
    let mut bytecode = BytecodeBuilder::new(None);
    compile_or_throw_bytecode_builder_string_compile_options_parse_options(
        &mut bytecode,
        source,
        &CompileOptions::default(),
        &ParseOptions::default(),
    )
    .expect("class hoisting compilation should succeed");
    assert!(!bytecode.get_bytecode().starts_with(b"\0"));
}

#[test]
fn assignment_default_is_safe_and_invalid_regs() {
    use crate::enums::kind::Kind;
    use crate::records::assignment::Assignment;
    use crate::records::l_value::LValueName;

    let a = Assignment::default();
    assert_eq!(a.lvalue.kind, Kind::Kind_Local);
    assert!(matches!(a.lvalue.name, LValueName::None));
    assert_eq!(a.conflict_reg, Assignment::kInvalidReg);
    assert_eq!(a.value_reg, Assignment::kInvalidReg);
}

#[test]
fn const_string_pool_and_string_folding_preserve_embedded_nuls() {
    use crate::functions::constants_equal::constants_equal;
    use crate::functions::cstring_builtin_folding::cstring_bytes;
    use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::{
        LBF_STRING_BYTE, LBF_STRING_CHAR, LBF_STRING_LEN, LBF_STRING_SUB, LBF_TYPE, LBF_TYPEOF,
    };

    let mut pool = ConstStringPool::new();
    let s1 = cstring_bytes(&mut pool, b"a\0bc");
    let s2 = cstring_bytes(&mut pool, b"a\0bc");
    let s3 = cstring_bytes(&mut pool, b"de");
    assert_eq!(s1.as_const_str(), s2.as_const_str());
    assert!(constants_equal(&s1, &s2, &pool));
    assert!(!constants_equal(&s1, &s3, &pool));

    let mut cat = Constant::default();
    fold_binary(&mut cat, AstExprBinaryOp::Concat, &s1, &s3, &mut pool);
    assert_eq!(cat.r#type, Type::Type_String);
    assert_eq!(pool.get(cat.as_const_str()), b"a\0bcde");

    let len = fold_builtin(&mut pool, LBF_STRING_LEN as i32, &[cat], false);
    assert_eq!(len.r#type, Type::Type_Number);
    assert_eq!(len.data.as_number(), 6.0);

    let nul_byte = fold_builtin(&mut pool, LBF_STRING_BYTE as i32, &[cat, cnum(2.0)], false);
    assert_eq!(nul_byte.r#type, Type::Type_Number);
    assert_eq!(nul_byte.data.as_number(), 0.0);

    let sub = fold_builtin(
        &mut pool,
        LBF_STRING_SUB as i32,
        &[cat, cnum(2.0), cnum(-2.0)],
        false,
    );
    assert_eq!(sub.r#type, Type::Type_String);
    assert_eq!(pool.get(sub.as_const_str()), b"\0bcd");

    let ch = fold_builtin(
        &mut pool,
        LBF_STRING_CHAR as i32,
        &[cnum(65.0), cnum(0.0), cnum(66.0)],
        false,
    );
    assert_eq!(ch.r#type, Type::Type_String);
    assert_eq!(pool.get(ch.as_const_str()), b"A\0B");

    let ty = fold_builtin(&mut pool, LBF_TYPE as i32, &[cat], false);
    assert_eq!(pool.get(ty.as_const_str()), b"string");
    let tyof = fold_builtin(&mut pool, LBF_TYPEOF as i32, &[cnum(1.0)], false);
    assert_eq!(pool.get(tyof.as_const_str()), b"number");
}

#[test]
fn const_string_pool_borrows_ast_literals_without_copying() {
    let literal_a = vec![b'a'; 4096];
    let literal_b = b"hello\0world".to_vec();
    let mut pool = ConstStringPool::new();

    let id_a = pool
        .push_borrowed(&literal_a)
        .expect("borrowed push should succeed");
    assert_eq!(pool.owned_byte_len(), 0);
    assert_eq!(pool.get(id_a), literal_a.as_slice());

    let id_b = pool
        .push_borrowed(&literal_b)
        .expect("second borrowed push should succeed");
    let sub_b = pool
        .subslice(id_b, 4, 4)
        .expect("subslice of borrowed string should stay zero-copy");
    assert_eq!(pool.owned_byte_len(), 0);
    assert_eq!(pool.get(sub_b), b"o\0wo");

    // Concatenating borrowed + owned materializes only the synthesized result.
    let owned = pool.intern_bytes(b"!").expect("owned intern");
    let joined = pool.concat(sub_b, owned).expect("concat borrowed + owned");
    assert_eq!(pool.get(joined), b"o\0wo!");
    assert_eq!(pool.owned_byte_len(), 1 + 5);
}
