use std::{collections::HashMap, num::NonZeroUsize};

/// A map that forgets its least recently used entry once it holds `capacity` entries.
// why: a few hundred entries at most, so a linear scan on eviction is cheaper than pulling in
// an LRU crate; lookups stay O(1)
#[derive(Debug)]
pub(super) struct Lru<V> {
    entries: HashMap<Box<str>, (V, u64)>,
    capacity: NonZeroUsize,
    clock: u64,
}

impl<V: Clone> Lru<V> {
    pub(super) fn new(capacity: NonZeroUsize) -> Self {
        Self {
            entries: HashMap::new(),
            capacity,
            clock: 0,
        }
    }

    pub(super) fn get(&mut self, key: &str) -> Option<V> {
        self.clock += 1;
        let (value, used) = self.entries.get_mut(key)?;
        *used = self.clock;
        Some(value.clone())
    }

    pub(super) fn insert(&mut self, key: Box<str>, value: V) {
        self.clock += 1;
        if self.entries.len() >= self.capacity.get() && !self.entries.contains_key(&key) {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key, (value, self.clock));
    }

    pub(super) fn remove(&mut self, key: &str) -> Option<V> {
        self.entries.remove(key).map(|(value, _)| value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lru(capacity: usize) -> Lru<u32> {
        Lru::new(NonZeroUsize::new(capacity).unwrap())
    }

    #[test]
    fn full_cache_evicts_the_least_recently_used_entry() {
        let mut cache = lru(2);
        cache.insert("a".into(), 1);
        cache.insert("b".into(), 2);
        cache.get("a");
        cache.insert("c".into(), 3);
        assert_eq!(cache.get("b"), None);
        assert_eq!(cache.get("a"), Some(1));
        assert_eq!(cache.get("c"), Some(3));
    }

    #[test]
    fn replacing_a_key_never_evicts_another() {
        let mut cache = lru(2);
        cache.insert("a".into(), 1);
        cache.insert("b".into(), 2);
        cache.insert("a".into(), 10);
        assert_eq!(cache.get("a"), Some(10));
        assert_eq!(cache.get("b"), Some(2));
    }

    #[test]
    fn removed_entries_are_gone() {
        let mut cache = lru(2);
        cache.insert("a".into(), 1);
        assert_eq!(cache.remove("a"), Some(1));
        assert_eq!(cache.get("a"), None);
    }
}
