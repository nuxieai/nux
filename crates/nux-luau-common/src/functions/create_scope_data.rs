use crate::functions::create_token::create_token;
use crate::functions::get_global_context::get_global_context;

pub fn create_scope_data(name: &str, category: &str) -> u16 {
    let context = get_global_context();
    create_token(&context, name, category)
}
