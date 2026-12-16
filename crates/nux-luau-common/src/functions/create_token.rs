use crate::macros::luau_assert::LUAU_ASSERT;
use crate::records::global_context::GlobalContext;
use crate::records::token::Token;
use alloc::string::ToString;

pub fn create_token(context: &GlobalContext, name: &str, category: &str) -> u16 {
    let mut state = context.state.lock().unwrap_or_else(|e| e.into_inner());

    LUAU_ASSERT!(state.tokens.len() < 64 * 1024);

    state.tokens.push(Token {
        name: name.to_string(),
        category: category.to_string(),
    });
    state.tokens.len().saturating_sub(1) as u16
}
