use core::any::Any;

use crate::records::variant::{
    Variant1, Variant2, Variant3, Variant4, Variant5, Variant6, Variant7,
};

pub fn variant_get_if() {
    // Per-arity `get_if` methods live in the impl blocks below.
}

/// Returns `Some(&T)` if the active alternative has type `T`, else `None`.
impl<T0: 'static> Variant1<T0> {
    pub fn get_if<T: 'static>(&self) -> Option<&T> {
        let tid = Self::get_type_id::<T>();
        if tid == 0 {
            self.get_if_0()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>())
        } else {
            None
        }
    }
}

/// Returns `Some(&T)` if the active alternative has type `T`, else `None`.
impl<T0: 'static, T1: 'static> Variant2<T0, T1> {
    pub fn get_if<T: 'static>(&self) -> Option<&T> {
        match Self::get_type_id::<T>() {
            0 => self
                .get_if_0()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            1 => self
                .get_if_1()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            _ => None,
        }
    }
}

/// Returns `Some(&T)` if the active alternative has type `T`, else `None`.
impl<T0: 'static, T1: 'static, T2: 'static> Variant3<T0, T1, T2> {
    pub fn get_if<T: 'static>(&self) -> Option<&T> {
        match Self::get_type_id::<T>() {
            0 => self
                .get_if_0()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            1 => self
                .get_if_1()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            2 => self
                .get_if_2()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            _ => None,
        }
    }
}

/// Returns `Some(&T)` if the active alternative has type `T`, else `None`.
impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static> Variant4<T0, T1, T2, T3> {
    pub fn get_if<T: 'static>(&self) -> Option<&T> {
        match Self::get_type_id::<T>() {
            0 => self
                .get_if_0()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            1 => self
                .get_if_1()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            2 => self
                .get_if_2()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            3 => self
                .get_if_3()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            _ => None,
        }
    }
}

/// Returns `Some(&T)` if the active alternative has type `T`, else `None`.
impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static, T4: 'static> Variant5<T0, T1, T2, T3, T4> {
    pub fn get_if<T: 'static>(&self) -> Option<&T> {
        match Self::get_type_id::<T>() {
            0 => self
                .get_if_0()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            1 => self
                .get_if_1()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            2 => self
                .get_if_2()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            3 => self
                .get_if_3()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            4 => self
                .get_if_4()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            _ => None,
        }
    }
}

/// Returns `Some(&T)` if the active alternative has type `T`, else `None`.
impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static, T4: 'static, T5: 'static>
    Variant6<T0, T1, T2, T3, T4, T5>
{
    pub fn get_if<T: 'static>(&self) -> Option<&T> {
        match Self::get_type_id::<T>() {
            0 => self
                .get_if_0()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            1 => self
                .get_if_1()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            2 => self
                .get_if_2()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            3 => self
                .get_if_3()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            4 => self
                .get_if_4()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            5 => self
                .get_if_5()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            _ => None,
        }
    }
}

/// Returns `Some(&T)` if the active alternative has type `T`, else `None`.
impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static, T4: 'static, T5: 'static, T6: 'static>
    Variant7<T0, T1, T2, T3, T4, T5, T6>
{
    pub fn get_if<T: 'static>(&self) -> Option<&T> {
        match Self::get_type_id::<T>() {
            0 => self
                .get_if_0()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            1 => self
                .get_if_1()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            2 => self
                .get_if_2()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            3 => self
                .get_if_3()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            4 => self
                .get_if_4()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            5 => self
                .get_if_5()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            6 => self
                .get_if_6()
                .and_then(|v| (v as &dyn Any).downcast_ref::<T>()),
            _ => None,
        }
    }
}
