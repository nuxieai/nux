#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct ItemInterfaceSet;

#[allow(non_snake_case)]
impl ItemInterfaceSet {
    #[inline]
    pub fn getKey<Key>(item: &Key) -> &Key {
        item
    }

    #[inline]
    pub fn setKey<Key: Clone>(item: &mut Key, key: &Key) {
        *item = key.clone();
    }
}
