use core::any::Any;

fn take_as<T: 'static, U: 'static>(slot: &mut Option<T>) -> Option<U> {
    (slot as &mut dyn Any)
        .downcast_mut::<Option<U>>()
        .and_then(Option::take)
}

impl<T0: 'static> crate::records::variant::Variant1<T0> {
    pub fn variant_t_enable_if_t_get_type_id_t<T: 'static>(value: T) -> Self {
        let mut slot = Some(value);
        if let Some(v) = take_as(&mut slot) {
            return Self::V0(v);
        }
        panic!("Variant1: type not found in variant")
    }
}

impl<T0: 'static, T1: 'static> crate::records::variant::Variant2<T0, T1> {
    pub fn variant_t_enable_if_t_get_type_id_t<T: 'static>(value: T) -> Self {
        let mut slot = Some(value);
        if let Some(v) = take_as(&mut slot) {
            return Self::V0(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V1(v);
        }
        panic!("Variant2: type not found in variant")
    }
}

impl<T0: 'static, T1: 'static, T2: 'static> crate::records::variant::Variant3<T0, T1, T2> {
    pub fn variant_t_enable_if_t_get_type_id_t<T: 'static>(value: T) -> Self {
        let mut slot = Some(value);
        if let Some(v) = take_as(&mut slot) {
            return Self::V0(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V1(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V2(v);
        }
        panic!("Variant3: type not found in variant")
    }
}

impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static>
    crate::records::variant::Variant4<T0, T1, T2, T3>
{
    pub fn variant_t_enable_if_t_get_type_id_t<T: 'static>(value: T) -> Self {
        let mut slot = Some(value);
        if let Some(v) = take_as(&mut slot) {
            return Self::V0(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V1(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V2(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V3(v);
        }
        panic!("Variant4: type not found in variant")
    }
}

impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static, T4: 'static>
    crate::records::variant::Variant5<T0, T1, T2, T3, T4>
{
    pub fn variant_t_enable_if_t_get_type_id_t<T: 'static>(value: T) -> Self {
        let mut slot = Some(value);
        if let Some(v) = take_as(&mut slot) {
            return Self::V0(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V1(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V2(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V3(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V4(v);
        }
        panic!("Variant5: type not found in variant")
    }
}

impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static, T4: 'static, T5: 'static>
    crate::records::variant::Variant6<T0, T1, T2, T3, T4, T5>
{
    pub fn variant_t_enable_if_t_get_type_id_t<T: 'static>(value: T) -> Self {
        let mut slot = Some(value);
        if let Some(v) = take_as(&mut slot) {
            return Self::V0(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V1(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V2(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V3(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V4(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V5(v);
        }
        panic!("Variant6: type not found in variant")
    }
}

impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static, T4: 'static, T5: 'static, T6: 'static>
    crate::records::variant::Variant7<T0, T1, T2, T3, T4, T5, T6>
{
    pub fn variant_t_enable_if_t_get_type_id_t<T: 'static>(value: T) -> Self {
        let mut slot = Some(value);
        if let Some(v) = take_as(&mut slot) {
            return Self::V0(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V1(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V2(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V3(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V4(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V5(v);
        }
        if let Some(v) = take_as(&mut slot) {
            return Self::V6(v);
        }
        panic!("Variant7: type not found in variant")
    }
}
