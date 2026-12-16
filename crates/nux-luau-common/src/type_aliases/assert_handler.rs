#[allow(non_camel_case_types)]
pub type AssertHandler = Option<fn(expression: &str, file: &str, line: i32, function: &str) -> i32>;
