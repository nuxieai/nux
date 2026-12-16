#[allow(unused_macros)]
macro_rules! VJUMP {
    ($v:expr, $i:expr, $insns:expr, $insnvalid:expr) => {
        LUAU_ASSERT!({
            let target = ($i as isize)
                .checked_add(1)
                .and_then(|n| n.checked_add($v as isize));
            target.is_some_and(|t| {
                usize::try_from(t)
                    .ok()
                    .and_then(|idx| $insnvalid.get(idx))
                    .is_some_and(|&valid| valid != 0)
            })
        })
    };
}

pub(crate) use VJUMP;
