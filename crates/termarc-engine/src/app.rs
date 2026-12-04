use crate::Plugin;
use crate::input::{Action, ActionMap, ActionState, HoldMode, Input};
use crate::replay::{FrameRecord, Recording, ReplayEnd, ReplayOptions, ReplayStatus};
use crate::schedule::{IntoSystemConfig, Schedule, Stage};
use crate::state::{
    OnEnter, OnExit, StateSchedules, StateValue, apply_transitions, init_state, validate_state,
};
use crate::time::{Clock, LoopMode, SystemClock, Time};
use std::any::{Any, TypeId};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::time::Duration;
use termarc_core::{Error, Result, Size};
use termarc_ecs::{Component, EventReader, Events, World};
use termarc_input::{InputEvent, KeyEvent};
use termarc_render::{Backend, BackendRequest, Frame, FrameDue, HeadlessBackend, Steppable};

/// Requests for the backend (cursor grab, fullscreen, ...), applied after the frame is
/// presented. Backends ignore requests they can't carry out, so games can push them freely.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BackendRequests(pub Vec<BackendRequest>);

impl BackendRequests {
    /// Queue a request.
    pub fn push(&mut self, r: BackendRequest) {
        self.0.push(r);
    }
}

/// Send this event to stop the app at the end of the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppExit;

/// Current drawable size; updated on resize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    /// Size in cells.
    pub size: Size,
}

/// Ask a [`LoopMode::Reactive`] app to run another frame without waiting for input
/// (e.g. while an animation plays).
#[derive(Debug, Default, Clone, Copy)]
pub struct Redraw {
    requested: bool,
}

impl Redraw {
    /// Request one more frame.
    pub fn request(&mut self) {
        self.requested = true;
    }
    /// Whether a frame was requested.
    pub fn is_requested(&self) -> bool {
        self.requested
    }
}

/// Where a system can be added: a [`Stage`], [`OnEnter`] or [`OnExit`].
pub trait ScheduleTarget {
    /// Insert `sys` into the matching schedule.
    fn add_to(self, app: &mut App, sys: crate::SystemConfig);
}

impl ScheduleTarget for Stage {
    fn add_to(self, app: &mut App, sys: crate::SystemConfig) {
        app.stages[self.index()].add(sys);
    }
}

fn state_schedules<S: StateValue>(app: &mut App) -> termarc_ecs::ResMut<'_, StateSchedules<S>> {
    app.world
        .get_resource_mut::<StateSchedules<S>>()
        .unwrap_or_else(|| {
            panic!(
                "state {} not registered: call add_state first",
                std::any::type_name::<S>()
            )
        })
}

impl<S: StateValue> ScheduleTarget for OnEnter<S> {
    fn add_to(self, app: &mut App, sys: crate::SystemConfig) {
        let name = format!("OnEnter({:?})", self.0);
        state_schedules::<S>(app)
            .enter
            .entry(self.0)
            .or_insert_with(|| Schedule::named(name))
            .add(sys);
    }
}

impl<S: StateValue> ScheduleTarget for OnExit<S> {
    fn add_to(self, app: &mut App, sys: crate::SystemConfig) {
        let name = format!("OnExit({:?})", self.0);
        state_schedules::<S>(app)
            .exit
            .entry(self.0)
            .or_insert_with(|| Schedule::named(name))
            .add(sys);
    }
}

/// The application: world + schedules + backend + main loop.
pub struct App {
    world: World,
    stages: Vec<Schedule>,
    backend: Option<Box<dyn Backend>>,
    clock: Box<dyn Clock>,
    loop_mode: LoopMode,
    plugins: HashSet<TypeId>,
    transitions: Vec<fn(&mut World)>,
    validators: Vec<fn(&mut World) -> Result<()>>,
    action_updaters: Vec<fn(&mut World)>,
    pending_input: VecDeque<InputEvent>,
    /// At least one frame has run (the first is never delayed).
    ran_frame: bool,
    exit_reader: EventReader<AppExit>,
    started: bool,
    exit: bool,
    last_frame_start: Duration,
    recorder: Option<Recorder>,
    player: Option<Player>,
    checksum: Option<fn(&World) -> u64>,
    /// Nanoseconds subtracted from the clock for live frames (non-zero after a replay hands
    /// control back, so game time continues smoothly).
    time_offset: i128,
}

/// Collects frames while recording; saves to `path` on exit, and on drop (so a panicking
/// session still leaves its recording behind).
struct Recorder {
    rec: Recording,
    last: Option<Duration>,
    path: Option<PathBuf>,
    saved: bool,
}

impl Recorder {
    fn save(&mut self) -> Result<()> {
        if let Some(path) = &self.path {
            self.rec.save(path)?;
            self.saved = true;
        }
        Ok(())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if !self.saved {
            let _ = self.save();
        }
    }
}

struct Player {
    rec: Recording,
    opts: ReplayOptions,
    next: usize,
    now: Duration,
    done: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// A new app with the core resources (`Time`, `Input`, `Frame`, `Viewport`, `Redraw`) and
    /// events (`InputEvent`, `AppExit`). No backend yet.
    pub fn new() -> Self {
        let mut world = World::new();
        world.insert_resource(Time::default());
        world.insert_resource(Input::default());
        world.insert_resource(Frame::new(Size::new(80, 24)));
        world.insert_resource(Viewport {
            size: Size::new(80, 24),
        });
        world.insert_resource(Redraw::default());
        world.insert_resource(BackendRequests::default());
        world.add_event::<InputEvent>();
        world.add_event::<AppExit>();
        App {
            world,
            stages: Stage::ALL
                .iter()
                .map(|s| Schedule::named(format!("{s:?}")))
                .collect(),
            backend: None,
            clock: Box::new(SystemClock::default()),
            loop_mode: LoopMode::default(),
            plugins: HashSet::new(),
            transitions: Vec::new(),
            validators: Vec::new(),
            action_updaters: Vec::new(),
            pending_input: VecDeque::new(),
            ran_frame: false,
            exit_reader: EventReader::default(),
            started: false,
            exit: false,
            last_frame_start: Duration::ZERO,
            recorder: None,
            player: None,
            checksum: None,
            time_offset: 0,
        }
    }

    /// An app on a `w`×`h` [`HeadlessBackend`] — handy for tests and tools.
    pub fn headless(w: u16, h: u16) -> Self {
        Self::new().with_backend(HeadlessBackend::new(w, h))
    }

    // ---------------------------------------------------------------- builder

    /// Use this backend for rendering and input.
    pub fn with_backend(mut self, backend: impl Backend) -> Self {
        self.backend = Some(Box::new(backend));
        self
    }

    /// Set how frames are paced.
    pub fn loop_mode(mut self, mode: LoopMode) -> Self {
        self.loop_mode = mode;
        self
    }

    /// Record the session in memory (see [`App::recording`]).
    pub fn record(mut self) -> Self {
        self.recorder = Some(Recorder {
            rec: Recording::new(Size::new(80, 24), HoldMode::Repeat),
            last: None,
            path: None,
            saved: false,
        });
        self
    }

    /// Record the session and save it to `path` when the app exits, or is dropped (including
    /// while unwinding from a panic).
    pub fn record_to(self, path: impl Into<PathBuf>) -> Self {
        let mut app = self.record();
        if let Some(r) = &mut app.recorder {
            r.path = Some(path.into());
        }
        app
    }

    /// Attach a metadata value to the recording (e.g. the game's seed). No-op when not
    /// recording.
    pub fn set_recording_meta(&mut self, key: impl Into<String>, value: impl Into<String>) {
        if let Some(r) = &mut self.recorder {
            r.rec.set_meta(key, value);
        }
    }

    /// The recording so far, if recording.
    pub fn recording(&self) -> Option<&Recording> {
        self.recorder.as_ref().map(|r| &r.rec)
    }

    /// Save the recording now (to the `record_to` path).
    pub fn save_recording(&mut self) -> Result<()> {
        self.recorder.as_mut().map_or(Ok(()), Recorder::save)
    }

    /// Replay a recording instead of reading input from the backend. The backend still renders
    /// (watch the replay) and can abort it (close / ctrl+c). A [`ReplayStatus`] resource tracks
    /// progress. The game must be set up exactly as when recording (same seed and settings).
    pub fn replay(mut self, recording: Recording, options: ReplayOptions) -> Self {
        self.player = Some(Player {
            rec: recording,
            opts: options,
            next: 0,
            now: Duration::ZERO,
            done: false,
        });
        self
    }

    /// Checksum the game state after every frame: stored when recording, verified when
    /// replaying (the first mismatch is reported in [`ReplayStatus::diverged_at`]). Hash only
    /// gameplay state, e.g. with [`StateHash`](crate::StateHash).
    pub fn checksum(mut self, f: fn(&World) -> u64) -> Self {
        self.checksum = Some(f);
        self
    }

    /// Replace the clock (e.g. a [`ManualClock`](crate::ManualClock) in tests).
    pub fn clock(mut self, clock: impl Clock) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// Set the `FixedUpdate` timestep (default 1/60 s).
    pub fn fixed_timestep(self, step: Duration) -> Self {
        self.world.resource_mut::<Time>().fixed_delta = step;
        self
    }

    /// Add a plugin (each plugin type is only added once).
    pub fn add_plugin(&mut self, plugin: impl Plugin) -> &mut Self {
        if self.plugins.insert(plugin.type_id()) {
            plugin.build(self);
        }
        self
    }

    /// Builder-style [`App::add_plugin`].
    pub fn with_plugin(mut self, plugin: impl Plugin) -> Self {
        self.add_plugin(plugin);
        self
    }

    /// Add a system to a stage or state schedule:
    /// `app.add_system(Stage::Update, movement)`, `app.add_system(OnEnter(Game::Play), setup)`.
    pub fn add_system(
        &mut self,
        target: impl ScheduleTarget,
        sys: impl IntoSystemConfig,
    ) -> &mut Self {
        target.add_to(self, sys.into_config());
        self
    }

    /// Builder-style [`App::add_system`].
    pub fn with_system(mut self, target: impl ScheduleTarget, sys: impl IntoSystemConfig) -> Self {
        self.add_system(target, sys);
        self
    }

    /// Insert a resource.
    pub fn insert_resource<R: Component>(&mut self, r: R) -> &mut Self {
        self.world.insert_resource(r);
        self
    }

    /// Builder-style [`App::insert_resource`].
    pub fn with_resource<R: Component>(mut self, r: R) -> Self {
        self.insert_resource(r);
        self
    }

    /// Register an event type.
    pub fn add_event<T: Component>(&mut self) -> &mut Self {
        self.world.add_event::<T>();
        self
    }

    /// Register a state machine starting in `initial`.
    pub fn add_state<S: StateValue>(&mut self, initial: S) -> &mut Self {
        assert!(
            !self.world.contains_resource::<StateSchedules<S>>(),
            "state {} added twice",
            std::any::type_name::<S>()
        );
        init_state(&mut self.world, initial);
        self.transitions.push(apply_transitions::<S>);
        self.validators.push(validate_state::<S>);
        self
    }

    /// Builder-style [`App::add_state`].
    pub fn with_state<S: StateValue>(mut self, initial: S) -> Self {
        self.add_state(initial);
        self
    }

    /// Install an action map; `ActionState<A>` is refreshed from input every frame before
    /// `First`.
    pub fn add_actions<A: Action>(&mut self, map: ActionMap<A>) -> &mut Self {
        if !self.world.contains_resource::<ActionState<A>>() {
            self.action_updaters.push(|w| {
                let input = w.resource::<Input>();
                let map = w.resource::<ActionMap<A>>();
                w.resource_mut::<ActionState<A>>().update(&input, &map);
            });
        }
        self.world.insert_resource(map);
        self.world.insert_resource(ActionState::<A>::default());
        self
    }

    /// Builder-style [`App::add_actions`].
    pub fn with_actions<A: Action>(mut self, map: ActionMap<A>) -> Self {
        self.add_actions(map);
        self
    }

    // ---------------------------------------------------------------- access

    /// The world.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The world, mutably.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// The backend as its concrete type.
    pub fn backend<B: Backend>(&self) -> Option<&B> {
        let b: &dyn Any = self.backend.as_deref()?;
        b.downcast_ref()
    }

    /// The backend as its concrete type, mutably.
    pub fn backend_mut<B: Backend>(&mut self) -> Option<&mut B> {
        let b: &mut dyn Any = self.backend.as_deref_mut()?;
        b.downcast_mut()
    }

    /// Text of the last presented frame, if the backend is a [`HeadlessBackend`].
    pub fn screen(&self) -> Option<String> {
        self.backend::<HeadlessBackend>()
            .map(HeadlessBackend::screen)
    }

    /// Whether an [`AppExit`] has been received.
    pub fn should_exit(&self) -> bool {
        self.exit
    }

    /// Queue input as if the backend had produced it (consumed by the next frame).
    pub fn send_input(&mut self, ev: impl Into<InputEvent>) -> &mut Self {
        self.pending_input.push_back(ev.into());
        self
    }

    /// Queue a key press.
    pub fn press(&mut self, key: impl Into<KeyEvent>) -> &mut Self {
        self.send_input(InputEvent::Key(key.into()))
    }

    // ---------------------------------------------------------------- lifecycle

    /// Validate schedules, init the backend, run `Startup` and the initial `OnEnter`s.
    /// Called automatically by [`App::run`] and the first [`App::step`].
    pub fn start(&mut self) -> Result<()> {
        if self.started {
            return Ok(());
        }
        if self.recorder.is_some() && self.player.is_some() {
            return Err(Error::config(
                "an app can't record and replay at the same time",
            ));
        }
        for s in &mut self.stages {
            s.prepare()?;
        }
        for v in self.validators.clone() {
            v(&mut self.world)?;
        }
        if let Some(b) = &mut self.backend {
            b.init()?;
            let size = b.size()?;
            self.world.resource_mut::<Viewport>().size = size;
            // what the backend can do, for systems that draw differently with real pixels
            self.world.insert_resource(b.capabilities());
            let mode = if b.capabilities().key_release {
                HoldMode::Exact
            } else {
                HoldMode::Repeat
            };
            self.world.resource_mut::<Input>().set_hold_mode(mode);
        }
        if let Some(p) = &self.player {
            // gameplay must see what the recording saw, whatever this backend is
            self.world.resource_mut::<Viewport>().size = p.rec.viewport;
            self.world
                .resource_mut::<Input>()
                .set_hold_mode(p.rec.hold_mode);
            if let Some(b) = &mut self.backend {
                b.invalidate();
            }
            self.world.insert_resource(ReplayStatus {
                total: p.rec.frames.len(),
                ..Default::default()
            });
            // so plugins can tell how fast the replay runs (audio mutes when it isn't 1×)
            self.world.insert_resource(p.opts);
        }
        if let Some(r) = &mut self.recorder {
            r.rec.viewport = self.world.resource::<Viewport>().size;
            r.rec.hold_mode = self.world.resource::<Input>().hold_mode();
        }
        self.started = true;
        self.last_frame_start = self.clock.now();
        self.stages[Stage::Startup.index()].run(&mut self.world);
        for t in self.transitions.clone() {
            t(&mut self.world);
        }
        Ok(())
    }

    /// Run exactly one frame (pulling any input the backend has ready, without waiting).
    /// Does nothing once the app has exited.
    pub fn step(&mut self) -> Result<()> {
        self.start()?;
        if self.exit {
            return Ok(());
        }
        self.drain_backend()?;
        self.run_frame()
    }

    /// Whether the app has exited (an [`AppExit`] was handled, or a replay ended).
    pub fn has_exited(&self) -> bool {
        self.exit
    }

    /// Run frames until `cond` holds or `max` frames have run. Returns frames run.
    pub fn step_until(&mut self, max: usize, mut cond: impl FnMut(&App) -> bool) -> Result<usize> {
        for i in 0..max {
            if cond(self) || self.exit {
                return Ok(i);
            }
            self.step()?;
        }
        Ok(max)
    }

    /// Run the main loop until [`AppExit`]. The backend is shut down afterwards even on error.
    pub fn run(mut self) -> Result<()> {
        if self.backend.is_none() {
            return Err(Error::config(
                "App::run needs a backend; call with_backend first",
            ));
        }
        let result = match self.start() {
            Err(e) => Err(e),
            Ok(()) => match self.backend.as_mut().and_then(|b| b.take_driver()) {
                // a window system owns the main thread and steps the app when frames are due
                Some(driver) => driver.run(&mut self),
                None => self.run_loop(),
            },
        };
        let shutdown = self.backend.as_mut().map_or(Ok(()), |b| b.shutdown());
        let saved = self.save_recording();
        result.and(shutdown).and(saved)
    }

    fn run_loop(&mut self) -> Result<()> {
        self.start()?;
        let mut first = true;
        while !self.exit {
            self.wait(first)?;
            self.drain_backend()?;
            self.run_frame()?;
            first = false;
        }
        Ok(())
    }

    fn wait(&mut self, first: bool) -> Result<()> {
        let Some(b) = self.backend.as_mut() else {
            return Ok(());
        };
        if let Some(p) = self.player.as_ref().filter(|p| !p.done) {
            // pace playback in real time; only the look changes, never the result
            if p.opts.speed > 0.0 && !first {
                let gap = p.rec.frames.get(p.next).map_or(Duration::ZERO, |f| f.delta);
                let wait = gap.div_f32(p.opts.speed).min(p.opts.max_wait);
                let deadline = self.last_frame_start + wait;
                loop {
                    let now = self.clock.now();
                    if now >= deadline {
                        break;
                    }
                    match b.poll(Some(deadline - now))? {
                        Some(ev) => self.pending_input.push_back(ev),
                        None => break,
                    }
                }
            }
            return Ok(());
        }
        match self.loop_mode {
            LoopMode::Reactive { max_wait } => {
                let redraw = self.world.resource::<Redraw>().requested;
                if !first && !redraw && self.pending_input.is_empty() {
                    if let Some(ev) = b.poll(max_wait)? {
                        self.pending_input.push_back(ev);
                    }
                }
            }
            LoopMode::Continuous { fps } => {
                let deadline = self.last_frame_start + Duration::from_secs(1) / fps.max(1);
                loop {
                    let now = self.clock.now();
                    if now >= deadline {
                        break;
                    }
                    match b.poll(Some(deadline - now))? {
                        Some(ev) => self.pending_input.push_back(ev),
                        None => break,
                    }
                }
            }
        }
        Ok(())
    }

    /// When the next frame is due, mirroring [`App::wait`]'s rules for every loop mode and for
    /// replay pacing, without blocking.
    fn next_frame_due(&self, input_waiting: bool) -> FrameDue {
        if self.exit {
            return FrameDue::OnInput;
        }
        if !self.ran_frame {
            return FrameDue::Now;
        }
        if let Some(p) = self.player.as_ref().filter(|p| !p.done) {
            if p.opts.speed <= 0.0 {
                return FrameDue::Now;
            }
            let gap = p.rec.frames.get(p.next).map_or(Duration::ZERO, |f| f.delta);
            let wait = gap.div_f32(p.opts.speed).min(p.opts.max_wait);
            return FrameDue::At(self.last_frame_start + wait);
        }
        match self.loop_mode {
            LoopMode::Reactive { max_wait } => {
                let redraw = self.world.resource::<Redraw>().requested;
                if redraw || input_waiting || !self.pending_input.is_empty() {
                    FrameDue::Now
                } else {
                    max_wait.map_or(FrameDue::OnInput, |m| {
                        FrameDue::At(self.last_frame_start + m)
                    })
                }
            }
            LoopMode::Continuous { fps } => {
                FrameDue::At(self.last_frame_start + Duration::from_secs(1) / fps.max(1))
            }
        }
    }

    fn drain_backend(&mut self) -> Result<()> {
        if let Some(b) = self.backend.as_mut() {
            while let Some(ev) = b.poll(Some(Duration::ZERO))? {
                self.pending_input.push_back(ev);
            }
        }
        Ok(())
    }

    /// Events consumed this frame. Reactive mode handles at most one key/mouse event per frame
    /// (one player command per turn); continuous mode takes everything pending.
    fn take_frame_input(&mut self) -> Vec<InputEvent> {
        match self.loop_mode {
            LoopMode::Continuous { .. } => self.pending_input.drain(..).collect(),
            LoopMode::Reactive { .. } => {
                let mut out = Vec::new();
                while let Some(ev) = self.pending_input.pop_front() {
                    let is_command = matches!(ev, InputEvent::Key(_) | InputEvent::Mouse(_));
                    out.push(ev);
                    if is_command {
                        break;
                    }
                }
                out
            }
        }
    }

    /// This frame's game time and input: from the replay, or live (recording it if asked).
    fn frame_source(&mut self) -> Option<(Duration, Vec<InputEvent>)> {
        let real = self.clock.now();
        self.last_frame_start = real;
        if self.player.as_ref().is_some_and(|p| !p.done) {
            let live = self.take_frame_input();
            let abort = live.iter().any(|e| {
                matches!(e, InputEvent::CloseRequested)
                    || *e == InputEvent::Key(KeyEvent::ctrl('c'))
            });
            if abort {
                self.exit = true;
                return None;
            }
            let p = self.player.as_mut().expect("checked");
            let frame = &p.rec.frames.get(p.next)?;
            p.now += frame.delta;
            p.next += 1;
            return Some((p.now, frame.events.clone()));
        }
        let now = Duration::from_nanos((real.as_nanos() as i128 - self.time_offset).max(0) as u64);
        let events = self.take_frame_input();
        if let Some(r) = &mut self.recorder {
            let delta = r.last.map_or(Duration::ZERO, |l| now.saturating_sub(l));
            r.last = Some(now);
            r.rec.frames.push(FrameRecord {
                delta,
                events: events.clone(),
                checksum: None,
            });
        }
        Some((now, events))
    }

    /// After a frame: checksums, replay progress and hand-over.
    fn finish_frame(&mut self) {
        let hash = self.checksum.map(|f| f(&self.world));
        if let (Some(h), Some(r)) = (hash, &mut self.recorder)
            && let Some(f) = r.rec.frames.last_mut()
        {
            f.checksum = Some(h);
        }
        let Some(p) = self.player.as_mut().filter(|p| !p.done) else {
            return;
        };
        let index = p.next - 1;
        let expected = p.rec.frames[index].checksum;
        let finished = p.next >= p.rec.frames.len();
        {
            let mut status = self.world.resource_mut::<ReplayStatus>();
            status.frame = p.next;
            if let (Some(h), Some(e)) = (hash, expected)
                && h != e
                && status.diverged_at.is_none()
            {
                log::warn!("replay diverged at frame {index}: checksum {h:x}, recorded {e:x}");
                status.diverged_at = Some(index);
            }
            status.finished = finished;
        }
        if finished {
            p.done = true;
            match p.opts.at_end {
                ReplayEnd::Exit => self.exit = true,
                ReplayEnd::Continue => {
                    // continue game time from where the replay left it
                    self.time_offset =
                        self.clock.now().as_nanos() as i128 - p.now.as_nanos() as i128;
                }
            }
        }
    }

    fn run_frame(&mut self) -> Result<()> {
        self.ran_frame = true;
        let Some((now, frame_input)) = self.frame_source() else {
            if self.player.as_ref().is_some_and(|p| !p.done) && !self.exit {
                // a replay with no frames at all
                self.player.as_mut().expect("checked").done = true;
                self.exit = self.player.as_ref().expect("checked").opts.at_end == ReplayEnd::Exit;
            }
            return Ok(());
        };
        self.world.update_events();
        let steps = self.world.resource_mut::<Time>().tick(now);
        self.world.resource_mut::<Redraw>().requested = false;
        self.world.resource_mut::<Input>().begin_frame(now);

        for ev in frame_input {
            match ev {
                InputEvent::Resize(size) => {
                    self.world.resource_mut::<Viewport>().size = size;
                    if let Some(b) = &mut self.backend {
                        b.invalidate();
                    }
                }
                InputEvent::CloseRequested => self.world.send_event(AppExit),
                _ => {}
            }
            self.world.resource_mut::<Input>().handle(&ev);
            self.world.send_event(ev);
        }
        self.world.resource_mut::<Input>().end_events();
        for f in self.action_updaters.clone() {
            f(&mut self.world);
        }

        let w = &mut self.world;
        self.stages[Stage::First.index()].run(w);
        for _ in 0..steps {
            self.stages[Stage::FixedUpdate.index()].run(w);
        }
        self.stages[Stage::PreUpdate.index()].run(w);
        self.stages[Stage::Update.index()].run(w);
        for t in &self.transitions {
            t(w);
        }
        self.stages[Stage::PostUpdate.index()].run(w);

        let size = w.resource::<Viewport>().size;
        w.resource_mut::<Frame>().reset(size);
        self.stages[Stage::Render.index()].run(w);
        if let Some(b) = &mut self.backend {
            b.present(&w.resource::<Frame>())?;
            let requests = std::mem::take(&mut w.resource_mut::<BackendRequests>().0);
            for r in &requests {
                b.apply(r)?;
            }
        } else {
            w.resource_mut::<BackendRequests>().0.clear();
        }
        self.stages[Stage::Last.index()].run(w);

        if self
            .exit_reader
            .read(&w.resource::<Events<AppExit>>())
            .next()
            .is_some()
        {
            self.exit = true;
        }
        self.finish_frame();
        Ok(())
    }
}

impl Steppable for App {
    fn step(&mut self) -> Result<()> {
        App::step(self)
    }
    fn frame_due(&self, input_waiting: bool) -> FrameDue {
        self.next_frame_due(input_waiting)
    }
    fn now(&self) -> Duration {
        self.clock.now()
    }
    fn has_exited(&self) -> bool {
        self.exit
    }
}
