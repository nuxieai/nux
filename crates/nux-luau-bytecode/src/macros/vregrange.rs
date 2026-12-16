#[allow(unused_macros)]
macro_rules! VREGRANGE {
    ($v:expr, $count:expr, $func:expr) => {
        LUAU_ASSERT!({
            let count = ($count as i32).max(0) as u32;
            ($v as u32).saturating_add(count) <= ($func.maxstacksize as u32)
        })
    };
}

pub(crate) use VREGRANGE;
