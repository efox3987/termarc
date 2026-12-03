use std::fmt;
use std::num::NonZeroU32;

/// A generational handle to an entity.
///
/// The `index` names a slot; the `generation` is bumped each time the slot is freed, so a
/// stale handle to a despawned entity is never confused with a newer entity in the same slot.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity {
    index: u32,
    generation: NonZeroU32,
}

impl Entity {
    /// Slot index (dense, reused after despawn).
    pub fn index(self) -> u32 {
        self.index
    }
    /// Generation of the slot when this handle was created.
    pub fn generation(self) -> u32 {
        self.generation.get()
    }
    /// Pack into a single `u64` (generation in the high bits).
    pub fn to_bits(self) -> u64 {
        (u64::from(self.generation.get()) << 32) | u64::from(self.index)
    }
    /// Inverse of [`Entity::to_bits`]; `None` if the generation is zero.
    pub fn from_bits(bits: u64) -> Option<Entity> {
        Some(Entity {
            index: bits as u32,
            generation: NonZeroU32::new((bits >> 32) as u32)?,
        })
    }
}

impl fmt::Debug for Entity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}v{}", self.index, self.generation)
    }
}
impl fmt::Display for Entity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    generation: u32,
    alive: bool,
}

/// Hands out entity ids and tracks which are alive.
#[derive(Debug, Default)]
pub(crate) struct EntityAllocator {
    slots: Vec<Slot>,
    free: Vec<u32>,
    alive: usize,
}

impl EntityAllocator {
    pub fn alloc(&mut self) -> Entity {
        self.alive += 1;
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.alive = true;
            return Entity {
                index,
                generation: NonZeroU32::new(slot.generation).expect("free slot has gen > 0"),
            };
        }
        let index = u32::try_from(self.slots.len()).expect("entity index overflow");
        self.slots.push(Slot {
            generation: 1,
            alive: true,
        });
        Entity {
            index,
            generation: NonZeroU32::MIN,
        }
    }

    /// Free `e`. Returns false if it was not alive.
    pub fn free(&mut self, e: Entity) -> bool {
        if !self.is_alive(e) {
            return false;
        }
        let slot = &mut self.slots[e.index as usize];
        slot.alive = false;
        self.alive -= 1;
        // Retire the slot forever if its generation would overflow.
        if let Some(g) = slot.generation.checked_add(1) {
            slot.generation = g;
            self.free.push(e.index);
        }
        true
    }

    pub fn is_alive(&self, e: Entity) -> bool {
        self.slots
            .get(e.index as usize)
            .is_some_and(|s| s.alive && s.generation == e.generation.get())
    }

    pub fn len(&self) -> usize {
        self.alive
    }

    pub fn alive_entities(&self) -> Vec<Entity> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.alive)
            .map(|(i, s)| Entity {
                index: i as u32,
                generation: NonZeroU32::new(s.generation).expect("alive slot has gen > 0"),
            })
            .collect()
    }

    #[cfg(test)]
    pub fn force_generation(&mut self, index: u32, generation: u32) {
        self.slots[index as usize].generation = generation;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_bumps_generation() {
        let mut a = EntityAllocator::default();
        let e1 = a.alloc();
        assert!(a.free(e1));
        assert!(!a.free(e1), "double free must be rejected");
        let e2 = a.alloc();
        assert_eq!(e1.index(), e2.index());
        assert_ne!(e1.generation(), e2.generation());
        assert!(!a.is_alive(e1));
        assert!(a.is_alive(e2));
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn generation_overflow_retires_slot() {
        let mut a = EntityAllocator::default();
        let e = a.alloc();
        a.force_generation(e.index(), u32::MAX);
        let e = Entity::from_bits(u64::from(u32::MAX) << 32).unwrap();
        assert!(a.free(e));
        let fresh = a.alloc();
        assert_ne!(fresh.index(), e.index(), "retired slot must not be reused");
    }

    #[test]
    fn bits_roundtrip() {
        let mut a = EntityAllocator::default();
        for _ in 0..5 {
            let e = a.alloc();
            assert_eq!(Entity::from_bits(e.to_bits()), Some(e));
        }
        assert_eq!(Entity::from_bits(7), None);
        assert_eq!(format!("{:?}", a.alloc()), "5v1");
    }
}
