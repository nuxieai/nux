use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

#[allow(non_upper_case_globals)]
const LBC_TYPE_NIL: u8 = 0;
#[allow(non_upper_case_globals)]
const LBC_TYPE_BOOLEAN: u8 = 1;
#[allow(non_upper_case_globals)]
const LBC_TYPE_NUMBER: u8 = 2;
#[allow(non_upper_case_globals)]
const LBC_TYPE_STRING: u8 = 3;
#[allow(non_upper_case_globals)]
const LBC_TYPE_TABLE: u8 = 4;
#[allow(non_upper_case_globals)]
const LBC_TYPE_FUNCTION: u8 = 5;
#[allow(non_upper_case_globals)]
const LBC_TYPE_THREAD: u8 = 6;
#[allow(non_upper_case_globals)]
const LBC_TYPE_USERDATA: u8 = 7;
#[allow(non_upper_case_globals)]
const LBC_TYPE_VECTOR: u8 = 8;
#[allow(non_upper_case_globals)]
const LBC_TYPE_BUFFER: u8 = 9;
#[allow(non_upper_case_globals)]
const LBC_TYPE_INTEGER: u8 = 10;
#[allow(non_upper_case_globals)]
const LBC_TYPE_ANY: u8 = 15;

#[allow(non_upper_case_globals)]
const LBC_TYPE_OPTIONAL_BIT: u8 = 128;

pub(crate) fn get_base_type_string(r#type: u8) -> &'static str {
    let tag = r#type & !LBC_TYPE_OPTIONAL_BIT;

    match tag {
        LBC_TYPE_NIL => "nil",
        LBC_TYPE_BOOLEAN => "boolean",
        LBC_TYPE_NUMBER => "number",
        LBC_TYPE_INTEGER => "integer",
        LBC_TYPE_STRING => "string",
        LBC_TYPE_TABLE => "table",
        LBC_TYPE_FUNCTION => "function",
        LBC_TYPE_THREAD => "thread",
        LBC_TYPE_USERDATA => "userdata",
        LBC_TYPE_VECTOR => "vector",
        LBC_TYPE_BUFFER => "buffer",
        LBC_TYPE_ANY => "any",
        _ => {
            LUAU_ASSERT!(false);
            ""
        }
    }
}
