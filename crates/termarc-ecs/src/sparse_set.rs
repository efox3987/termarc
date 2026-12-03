use crate::Entity;

const PAGE_BITS: u32 = 10;
const PAGE_SIZE: usize = 1 << PAGE_BITS;
const EMPTY: u32 = u32::MAX;

/// Paged map from entity index to dense index.
#[derive(Debug, Default)]
pub(crate) struct SparseIndex {
    pages: Vec<Option<Box<[u32; PAGE_SIZE]>>>,
}

impl SparseIndex {
    fn split(index: u32) -> (usize, usize) {
        (
            (index >> PAGE_BITS) as usize,
            (index as usize) & (PAGE_SIZE - 1),
        )
    }

    pub fn get(&self, index: u32) -> Option<usize> {
        let (p, o) = Self::split(index);
        let v = self.pages.get(p)?.as_ref()?[o];
        (v != EMPTY).then_some(v as usize)
    }

    fn set(&mut self, index: u32, dense: u32) {
        let (p, o) = Self::split(index);
        if self.pages.len() <= p {
            self.pages.resize_with(p + 1, || None);
        }
        self.pages[p].get_or_insert_with(|| Box::new([EMPTY; PAGE_SIZE]))[o] = dense;
    }

    fn clear(&mut self, index: u32) {
        let (p, o) = Self::split(index);
        if let Some(Some(page)) = self.pages.get_mut(p) {
            page[o] = EMPTY;
        }
    }
}

/// Storage for one component type: a sparse index into densely packed entities and values.
///
/// `entities[i]` owns `data[i]`. Removal swaps the last element into the hole.
#[derive(Debug)]
pub struct SparseSet<T> {
    pub(crate) sparse: SparseIndex,
    pub(crate) entities: Vec<Entity>,
    pub(crate) data: Vec<T>,
}

impl<T> Default for SparseSet<T> {
    fn default() -> Self {
        SparseSet {
            sparse: SparseIndex::default(),
            entities: Vec::new(),
            data: Vec::new(),
        }
    }
}

impl<T> SparseSet<T> {
    /// Empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Dense index of `e`, verifying the generation.
    pub(crate) fn dense_index(
        sparse: &SparseIndex,
        entities: &[Entity],
        e: Entity,
    ) -> Option<usize> {
        let i = sparse.get(e.index())?;
        (entities[i] == e).then_some(i)
    }

    /// Insert or replace `e`'s value. Returns the previous value if `e` already had one.
    pub fn insert(&mut self, e: Entity, value: T) -> Option<T> {
        if let Some(i) = self.sparse.get(e.index()) {
            if self.entities[i] == e {
                return Some(std::mem::replace(&mut self.data[i], value));
            }
            // A stale entity in the same slot: overwrite it (the World never lets this happen,
            // but the set stays consistent if used directly).
            self.entities[i] = e;
            self.data[i] = value;
            return None;
        }
        let dense = u32::try_from(self.entities.len()).expect("sparse set overflow");
        self.sparse.set(e.index(), dense);
        self.entities.push(e);
        self.data.push(value);
        None
    }

    /// Remove `e`'s value.
    pub fn remove(&mut self, e: Entity) -> Option<T> {
        let i = Self::dense_index(&self.sparse, &self.entities, e)?;
        let last = self.entities.len() - 1;
        self.entities.swap_remove(i);
        let value = self.data.swap_remove(i);
        self.sparse.clear(e.index());
        if i != last {
            let moved = self.entities[i];
            self.sparse.set(moved.index(), i as u32);
        }
        Some(value)
    }

    /// Shared access to `e`'s value.
    pub fn get(&self, e: Entity) -> Option<&T> {
        Self::dense_index(&self.sparse, &self.entities, e).map(|i| &self.data[i])
    }

    /// Exclusive access to `e`'s value.
    pub fn get_mut(&mut self, e: Entity) -> Option<&mut T> {
        Self::dense_index(&self.sparse, &self.entities, e).map(|i| &mut self.data[i])
    }

    /// Whether `e` has a value.
    pub fn contains(&self, e: Entity) -> bool {
        Self::dense_index(&self.sparse, &self.entities, e).is_some()
    }

    /// Number of values.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Entities in dense order.
    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    /// Iterate `(entity, &value)` in dense order.
    pub fn iter(&self) -> impl Iterator<Item = (Entity, &T)> {
        self.entities.iter().copied().zip(self.data.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;

    fn ents(n: usize) -> Vec<Entity> {
        let mut w = World::new();
        (0..n).map(|_| w.spawn(())).collect()
    }

    #[test]
    fn insert_get_remove_with_swap_fixup() {
        let e = ents(4);
        let mut s = SparseSet::new();
        for (i, &x) in e.iter().enumerate() {
            assert_eq!(s.insert(x, i), None);
        }
        assert_eq!(s.insert(e[1], 10), Some(1));
        // remove a middle element: last (e[3]) moves into its slot
        assert_eq!(s.remove(e[0]), Some(0));
        assert_eq!(s.entities()[0], e[3]);
        assert_eq!(s.get(e[3]), Some(&3));
        assert_eq!(s.get(e[1]), Some(&10));
        assert_eq!(s.get(e[0]), None);
        assert_eq!(s.remove(e[0]), None);
        // remove last element: no fixup needed
        let last = *s.entities().last().unwrap();
        assert!(s.remove(last).is_some());
        assert_eq!(s.len(), 2);
        for (ent, v) in s.iter() {
            assert_eq!(s.get(ent), Some(v));
        }
    }

    #[test]
    fn spans_multiple_pages() {
        let e = ents(PAGE_SIZE * 2 + 5);
        let mut s = SparseSet::new();
        for &x in e.iter().step_by(7) {
            s.insert(x, x.index());
        }
        for &x in e.iter().step_by(7) {
            assert_eq!(s.get(x), Some(&x.index()));
        }
        assert!(!s.contains(e[1]));
    }
}
