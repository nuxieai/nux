pub fn compute_cost(model: u64, vars_const: *const bool, var_count: usize) -> i32 {
    let mut cost = (model & 0x7f) as i32;

    // don't apply discounts to what is likely a saturated sum
    if cost == 0x7f {
        return cost;
    }

    let limit = var_count.min(7);
    for i in 0..limit {
        let shift = i.wrapping_mul(8).wrapping_add(8);
        let discount = ((model >> shift) & 0x7f) as i32;
        let is_const = unsafe { *vars_const.add(i) };
        cost = cost.saturating_sub(discount.saturating_mul(i32::from(is_const)));
    }

    cost
}
