//! Energy-based turn scheduling.
//!
//! Every actor accumulates `speed` energy per tick. An actor with at least [`THRESHOLD`]
//! energy may act; acting spends energy (usually [`THRESHOLD`], i.e. one normal action).
//! A speed-20 actor therefore acts twice for every action of a speed-10 actor.
//!
//! The scheduler never advances time while someone is ready, so a game can stop and wait
//! for player input when [`EnergyScheduler::next_actor`] returns the player.

/// Energy needed to act.
pub const THRESHOLD: i32 = 100;
/// "Normal" speed: one action per 10 ticks.
pub const NORMAL_SPEED: i32 = 10;

#[derive(Clone, Debug)]
struct Actor<K> {
    key: K,
    speed: i32,
    energy: i32,
    seq: u64,
}

/// Decides whose turn it is.
#[derive(Clone, Debug)]
pub struct EnergyScheduler<K> {
    actors: Vec<Actor<K>>,
    next_seq: u64,
    ticks: u64,
}

impl<K> Default for EnergyScheduler<K> {
    fn default() -> Self {
        EnergyScheduler {
            actors: Vec::new(),
            next_seq: 0,
            ticks: 0,
        }
    }
}

impl<K: Copy + PartialEq> EnergyScheduler<K> {
    /// Empty scheduler.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an actor (or update its speed if present). New actors start with zero energy.
    pub fn add(&mut self, key: K, speed: i32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.key == key) {
            a.speed = speed;
            return;
        }
        self.actors.push(Actor {
            key,
            speed,
            energy: 0,
            seq: self.next_seq,
        });
        self.next_seq += 1;
    }

    /// Add an actor that may act immediately (full energy).
    pub fn add_ready(&mut self, key: K, speed: i32) {
        self.add(key, speed);
        if let Some(a) = self.actors.iter_mut().find(|a| a.key == key) {
            a.energy = a.energy.max(THRESHOLD);
        }
    }

    /// Remove an actor (e.g. when it dies).
    pub fn remove(&mut self, key: K) {
        self.actors.retain(|a| a.key != key);
    }

    /// Whether `key` is scheduled.
    pub fn contains(&self, key: K) -> bool {
        self.actors.iter().any(|a| a.key == key)
    }

    /// Number of actors.
    pub fn len(&self) -> usize {
        self.actors.len()
    }

    /// Whether there are no actors.
    pub fn is_empty(&self) -> bool {
        self.actors.is_empty()
    }

    /// Total ticks elapsed (game time).
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Current energy of `key`.
    pub fn energy(&self, key: K) -> Option<i32> {
        self.actors.iter().find(|a| a.key == key).map(|a| a.energy)
    }

    /// Whose turn it is: the ready actor with the most energy (ties: earliest added).
    /// Advances time only if nobody is ready. Calling it again without [`spend`](Self::spend)
    /// returns the same actor. `None` if there are no actors or nobody can ever act.
    pub fn next_actor(&mut self) -> Option<K> {
        if !self
            .actors
            .iter()
            .any(|a| a.speed > 0 || a.energy >= THRESHOLD)
        {
            return None;
        }
        loop {
            let ready = self
                .actors
                .iter()
                .filter(|a| a.energy >= THRESHOLD)
                .max_by(|a, b| a.energy.cmp(&b.energy).then(b.seq.cmp(&a.seq)));
            if let Some(a) = ready {
                return Some(a.key);
            }
            // jump straight to the next tick where someone becomes ready
            let wait = self
                .actors
                .iter()
                .filter(|a| a.speed > 0)
                .map(|a| (THRESHOLD - a.energy + a.speed - 1) / a.speed)
                .min()
                .expect("someone has positive speed")
                .max(1);
            for a in &mut self.actors {
                a.energy += a.speed * wait;
            }
            self.ticks += wait as u64;
        }
    }

    /// `key` acted: subtract `cost` energy.
    pub fn spend(&mut self, key: K, cost: i32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.key == key) {
            a.energy -= cost;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn run(s: &mut EnergyScheduler<char>, n: usize) -> String {
        (0..n)
            .map(|_| {
                let k = s.next_actor().unwrap();
                s.spend(k, THRESHOLD);
                k
            })
            .collect()
    }

    #[test]
    fn double_speed_acts_twice() {
        let mut s = EnergyScheduler::new();
        s.add('p', 10);
        s.add('f', 20);
        let order = run(&mut s, 30);
        assert_eq!(order.matches('f').count(), 20);
        assert_eq!(order.matches('p').count(), 10);
        assert_eq!(&order[..6], "fpffpf");
    }

    #[test]
    fn next_actor_is_idempotent_until_spend() {
        let mut s = EnergyScheduler::new();
        s.add('a', 10);
        s.add('b', 10);
        assert_eq!(s.next_actor(), Some('a'), "tie goes to earliest added");
        let t = s.ticks();
        assert_eq!(s.next_actor(), Some('a'));
        assert_eq!(s.ticks(), t, "no time passes while someone is ready");
        s.spend('a', THRESHOLD);
        assert_eq!(s.next_actor(), Some('b'));
    }

    #[test]
    fn remove_ready_and_zero_speed() {
        let mut s = EnergyScheduler::new();
        assert_eq!(s.next_actor(), None);
        s.add('z', 0);
        assert_eq!(s.next_actor(), None, "nobody can ever act");
        s.add_ready('r', 10);
        assert_eq!(s.next_actor(), Some('r'));
        s.remove('r');
        assert!(!s.contains('r'));
        assert_eq!(s.next_actor(), None);
        s.add('x', 5);
        s.add('x', 50);
        assert_eq!(s.len(), 2);
    }

    proptest! {
        /// Over a long run, each actor's share of turns is proportional to its speed.
        #[test]
        fn fair_shares(speeds in proptest::collection::vec(1i32..40, 1..6)) {
            let mut s = EnergyScheduler::new();
            for (i, sp) in speeds.iter().enumerate() { s.add(i, *sp); }
            let mut counts = vec![0u32; speeds.len()];
            for _ in 0..5000 {
                let k = s.next_actor().unwrap();
                counts[k] += 1;
                s.spend(k, THRESHOLD);
            }
            let total: i32 = speeds.iter().sum();
            for (i, sp) in speeds.iter().enumerate() {
                let expected = 5000.0 * *sp as f64 / total as f64;
                prop_assert!((counts[i] as f64 - expected).abs() <= 2.0 + expected * 0.02,
                    "actor {} speed {} got {} expected {:.1}", i, sp, counts[i], expected);
            }
        }
    }
}
