use std::marker::PhantomData;

/// A double-buffered event queue, stored as a resource.
///
/// Events sent during frame N stay readable through frame N+1, then are dropped on the
/// second [`Events::update`]. Each system reads with its own [`EventReader`], so every
/// reader sees every event exactly once regardless of system order — as long as it runs
/// at least once every frame.
#[derive(Debug)]
pub struct Events<T> {
    prev: Vec<T>,
    curr: Vec<T>,
    prev_start: usize,
    curr_start: usize,
}

impl<T> Default for Events<T> {
    fn default() -> Self {
        Events {
            prev: Vec::new(),
            curr: Vec::new(),
            prev_start: 0,
            curr_start: 0,
        }
    }
}

impl<T> Events<T> {
    /// Queue an event.
    pub fn send(&mut self, event: T) {
        self.curr.push(event);
    }

    /// Swap buffers: current events become "previous", previous ones are dropped.
    pub fn update(&mut self) {
        self.prev = std::mem::take(&mut self.curr);
        self.prev_start = self.curr_start;
        self.curr_start = self.prev_start + self.prev.len();
    }

    /// All live events (previous frame then current), without tracking.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.prev.iter().chain(self.curr.iter())
    }

    /// Number of live events.
    pub fn len(&self) -> usize {
        self.prev.len() + self.curr.len()
    }

    /// Whether there are no live events.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drop all events.
    pub fn clear(&mut self) {
        self.update();
        self.update();
    }

    fn end(&self) -> usize {
        self.curr_start + self.curr.len()
    }
}

/// A cursor into an [`Events`] queue. Keep one per system (e.g. captured by the system closure).
#[derive(Debug)]
pub struct EventReader<T> {
    next: usize,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Default for EventReader<T> {
    fn default() -> Self {
        EventReader {
            next: 0,
            _marker: PhantomData,
        }
    }
}

impl<T> Clone for EventReader<T> {
    fn clone(&self) -> Self {
        EventReader {
            next: self.next,
            _marker: PhantomData,
        }
    }
}

impl<T> EventReader<T> {
    /// A reader that ignores everything already in `events`.
    pub fn new_at_end(events: &Events<T>) -> Self {
        EventReader {
            next: events.end(),
            _marker: PhantomData,
        }
    }

    /// Events not yet seen by this reader.
    pub fn read<'a>(&mut self, events: &'a Events<T>) -> impl Iterator<Item = &'a T> + use<'a, T> {
        let start = self.next.max(events.prev_start);
        self.next = events.end();
        let p = (start - events.prev_start).min(events.prev.len());
        let c = start
            .saturating_sub(events.curr_start)
            .min(events.curr.len());
        events.prev[p..].iter().chain(events.curr[c..].iter())
    }

    /// Whether there are unread events (without consuming them).
    pub fn has_unread(&self, events: &Events<T>) -> bool {
        events.end() > self.next.max(events.prev_start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;

    fn read(r: &mut EventReader<u32>, e: &Events<u32>) -> Vec<u32> {
        r.read(e).copied().collect()
    }

    #[test]
    fn each_event_seen_once() {
        let mut ev = Events::default();
        let mut r = EventReader::default();
        ev.send(1);
        ev.send(2);
        assert_eq!(read(&mut r, &ev), [1, 2]);
        assert_eq!(read(&mut r, &ev), [] as [u32; 0]);
        ev.send(3);
        ev.update();
        ev.send(4);
        assert_eq!(read(&mut r, &ev), [3, 4]);
    }

    #[test]
    fn reader_running_before_sender_sees_events_next_frame() {
        let mut ev = Events::default();
        let mut r = EventReader::default();
        // frame 1: reader runs first, then sender
        assert!(read(&mut r, &ev).is_empty());
        ev.send(10);
        ev.update();
        // frame 2: reader sees it
        assert_eq!(read(&mut r, &ev), [10]);
    }

    #[test]
    fn events_expire_after_two_updates() {
        let mut ev = Events::default();
        ev.send(1);
        ev.update();
        assert_eq!(ev.len(), 1);
        ev.update();
        assert!(ev.is_empty());
        let mut late = EventReader::default();
        assert!(read(&mut late, &ev).is_empty());
    }

    #[test]
    fn slow_reader_misses_dropped_events_only() {
        let mut ev = Events::default();
        let mut r = EventReader::default();
        ev.send(1);
        ev.update();
        ev.send(2);
        ev.update();
        ev.send(3);
        // event 1 is gone; 2 (prev) and 3 (curr) remain
        assert_eq!(read(&mut r, &ev), [2, 3]);
        assert!(!r.has_unread(&ev));
        ev.send(4);
        assert!(r.has_unread(&ev));
    }

    #[test]
    fn new_at_end_skips_existing() {
        let mut ev = Events::default();
        ev.send(1);
        let mut r = EventReader::new_at_end(&ev);
        ev.send(2);
        assert_eq!(read(&mut r, &ev), [2]);
        ev.clear();
        assert!(ev.is_empty());
    }

    #[test]
    fn world_event_integration() {
        let mut w = World::new();
        w.add_event::<u32>();
        w.add_event::<u32>(); // idempotent
        let mut r = EventReader::<u32>::default();
        w.send_event(5u32);
        assert_eq!(read(&mut r, &w.resource::<Events<u32>>()), [5]);
        w.update_events();
        w.update_events();
        assert!(w.resource::<Events<u32>>().is_empty());
    }

    #[test]
    #[should_panic(expected = "not registered")]
    fn send_unregistered_panics() {
        World::new().send_event(1u8);
    }
}
