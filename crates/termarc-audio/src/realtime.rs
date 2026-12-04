//! The real-time path: commands go from the game thread to the audio thread through a
//! lock-free ring, and finished sounds come back through another, so the audio thread never
//! locks, allocates or frees.

use rtrb::{Consumer, Producer, RingBuffer};

use crate::mixer::{Command, Mixer, Retired};

/// What happened on the audio thread, for capture logs and tests.
#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    /// The mixer frame the command took effect at.
    pub frame: u64,
    /// The command.
    pub command: Command,
}

/// The game thread's end: sends commands, collects finished sounds.
pub struct Sender {
    commands: Producer<Command>,
    retired: Consumer<Retired>,
    rate: u32,
}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender")
            .field("free", &self.commands.slots())
            .finish()
    }
}

impl Sender {
    /// Room left in the command ring.
    pub fn free(&self) -> usize {
        self.commands.slots()
    }

    /// Send a command; gives it back if the ring is full.
    pub fn send(&mut self, cmd: Command) -> Result<(), Command> {
        self.commands
            .push(cmd)
            .map_err(|rtrb::PushError::Full(c)| c)
    }

    /// Drop sounds the audio thread is done with (here, on the game thread).
    pub fn collect(&mut self) -> usize {
        let mut n = 0;
        while self.retired.pop().is_ok() {
            n += 1;
        }
        n
    }

    /// The mixer's sample rate.
    pub fn rate(&self) -> u32 {
        self.rate
    }
}

/// The audio thread's end: owns the mixer.
pub struct Renderer {
    mixer: Mixer,
    commands: Consumer<Command>,
    retired: Producer<Retired>,
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("mixer", &self.mixer)
            .finish()
    }
}

/// A connected pair around `mixer`, with room for `capacity` commands in flight.
pub fn channel(mixer: Mixer, capacity: usize) -> (Sender, Renderer) {
    let rate = mixer.rate();
    let (cp, cc) = RingBuffer::new(capacity.max(1));
    // every voice can finish in one block, and every queued play can be dropped
    let (rp, rc) = RingBuffer::new(mixer.max_voices() * 2 + capacity + 16);
    (
        Sender {
            commands: cp,
            retired: rc,
            rate,
        },
        Renderer {
            mixer,
            commands: cc,
            retired: rp,
        },
    )
}

impl Renderer {
    /// Apply waiting commands, then render interleaved stereo into `out`. Real-time safe.
    pub fn render(&mut self, out: &mut [f32]) {
        while let Ok(cmd) = self.commands.pop() {
            self.mixer.apply(cmd);
        }
        self.mixer.render(out);
        self.hand_back();
    }

    /// As [`Renderer::render`], recording each command with the frame it took effect at
    /// (allocates; for [`crate::Capture`] and tests, not the device).
    pub fn render_logged(&mut self, out: &mut [f32], log: &mut Vec<Logged>) {
        while let Ok(cmd) = self.commands.pop() {
            log.push(Logged {
                frame: self.mixer.frame(),
                command: cmd.clone(),
            });
            self.mixer.apply(cmd);
        }
        self.mixer.render(out);
        self.hand_back();
    }

    /// Throw away waiting commands without playing them (a silent output).
    pub fn discard(&mut self) {
        while let Ok(cmd) = self.commands.pop() {
            match cmd {
                Command::Play { sound, .. } => {
                    let _ = self.retired.push(sound.into());
                }
                Command::PlayStream { .. } => {} // the handle's Arc; dropping it frees nothing
                _ => {}
            }
        }
    }

    fn hand_back(&mut self) {
        for s in self.mixer.take_retired() {
            // if the game isn't collecting, the ring may be full: then drop it here
            let _ = self.retired.push(s);
        }
    }

    /// The mixer (for inspection).
    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }
}
