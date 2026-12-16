pub fn compute_cost(model: u64, vars_const: &[bool]) -> i32 {
    let mut cost = (model & 0x7f) as i32;

    // don't apply discounts to what is likely a saturated sum
    if cost == 0x7f {
        return cost;
    }

    for (i, &is_const) in vars_const.iter().take(7).enumerate() {
        let shift = i.wrapping_mul(8).wrapping_add(8);
        let discount = ((model >> shift) & 0x7f) as i32;
        cost = cost.saturating_sub(discount.saturating_mul(i32::from(is_const)));
    }

    cost
}
