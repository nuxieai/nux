use crate::records::variant::Variant1;

impl<T0> Variant1<T0> {
    pub const fn cmax(mut l: &[usize]) -> usize {
        let mut res = 0;
        while let [val, rest @ ..] = l {
            if res < *val {
                res = *val;
            }
            l = rest;
        }
        res
    }
}

#[allow(non_snake_case)]
pub const fn variant_cmax(l: &[usize]) -> usize {
    Variant1::<()>::cmax(l)
}
