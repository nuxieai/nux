use crate::records::dense_hash_map::DenseHashMap;
use crate::records::dense_hash_table::{DenseDefault, DenseEq, DenseHasher};

impl<K, V, H, E> DenseHashMap<K, V, H, E>
where
    K: Clone,
    V: DenseDefault,
    H: DenseHasher<K> + Default,
    E: DenseEq<K> + Default + Clone,
{
    #[allow(non_snake_case)]
    pub fn try_insert_mut(&mut self, key: K, value: V) -> Option<(&mut V, bool)> {
        self.try_insert(key, value)
    }
}
