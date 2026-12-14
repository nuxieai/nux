use core::any::Any;

impl<T0: 'static, T1: 'static, T2: 'static, T3: 'static, T4: 'static, T5: 'static, T6: 'static>
    crate::records::variant::Variant7<T0, T1, T2, T3, T4, T5, T6>
{
    pub fn get_if_mut<T: 'static>(&mut self) -> ::core::option::Option<&mut T> {
        match Self::get_type_id::<T>() {
            0 => self
                .get_if_0_mut()
                .and_then(|x| (x as &mut dyn Any).downcast_mut::<T>()),
            1 => self
                .get_if_1_mut()
                .and_then(|x| (x as &mut dyn Any).downcast_mut::<T>()),
            2 => self
                .get_if_2_mut()
                .and_then(|x| (x as &mut dyn Any).downcast_mut::<T>()),
            3 => self
                .get_if_3_mut()
                .and_then(|x| (x as &mut dyn Any).downcast_mut::<T>()),
            4 => self
                .get_if_4_mut()
                .and_then(|x| (x as &mut dyn Any).downcast_mut::<T>()),
            5 => self
                .get_if_5_mut()
                .and_then(|x| (x as &mut dyn Any).downcast_mut::<T>()),
            6 => self
                .get_if_6_mut()
                .and_then(|x| (x as &mut dyn Any).downcast_mut::<T>()),
            _ => ::core::option::Option::None,
        }
    }
}
