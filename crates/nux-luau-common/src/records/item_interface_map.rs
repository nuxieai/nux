#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct ItemInterfaceMap;

impl ItemInterfaceMap {
    #[inline]
    #[allow(non_snake_case)]
    pub fn getKey<Key, Value>(item: &(Key, Value)) -> &Key {
        &item.0
    }

    #[inline]
    #[allow(non_snake_case)]
    pub fn setKey<Key, Value>(item: &mut (Key, Value), key: Key) {
        item.0 = key;
    }
}
