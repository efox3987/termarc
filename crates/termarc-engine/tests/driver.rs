//! Externally driven apps: `frame_due` scheduling and backends that own the event loop
//! (window systems), as used by the GPU backend.
#![allow(missing_docs)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use termarc_core::{Result, Size};
use termarc_ecs::World;
use termarc_engine::{App, AppExit, DefaultPlugins, LoopMode, ManualClock, Redraw, Stage};
use termarc_input::InputEvent;
use termarc_render::{
    Backend, Capabilities, ColorDepth, EventLoopDriver, Frame, FrameDue, HeadlessBackend,
    InputBackend, RenderBackend, Steppable,
};

const STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);

fn counted(app: App) -> (App, Rc<RefCell<u32>>) {
    let frames = Rc::new(RefCell::new(0));
    let f = frames.clone();
    let app = app.with_system(Stage::Update, move |_: &mut World| *f.borrow_mut() += 1);
    (app, frames)
}

#[test]
fn continuous_mode_is_due_one_period_after_the_last_frame() {
    let clock = ManualClock::new();
    let mut app = App::headless(10, 4)
        .clock(clock.clone())
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins);
    assert_eq!(
        app.frame_due(false),
        FrameDue::Now,
        "the first frame is never delayed"
    );
    clock.advance(Duration::from_millis(5));
    app.step().unwrap();
    assert_eq!(
        app.frame_due(false),
        FrameDue::At(Duration::from_millis(5) + STEP)
    );
    assert_eq!(
        app.frame_due(true),
        FrameDue::At(Duration::from_millis(5) + STEP),
        "input doesn't hurry it"
    );
}

#[test]
fn reactive_mode_waits_for_input_or_a_redraw() {
    let clock = ManualClock::new();
    let mut app = App::headless(10, 4)
        .clock(clock.clone())
        .loop_mode(LoopMode::Reactive { max_wait: None })
        .with_plugin(DefaultPlugins);
    app.step().unwrap();
    assert_eq!(app.frame_due(false), FrameDue::OnInput);
    assert_eq!(
        app.frame_due(true),
        FrameDue::Now,
        "input waiting in the backend"
    );
    app.world_mut().resource_mut::<Redraw>().request();
    assert_eq!(
        app.frame_due(false),
        FrameDue::Now,
        "an animation asked for a frame"
    );
}

#[test]
fn reactive_max_wait_sets_a_deadline() {
    let clock = ManualClock::new();
    let mut app = App::headless(10, 4)
        .clock(clock.clone())
        .loop_mode(LoopMode::Reactive {
            max_wait: Some(Duration::from_millis(250)),
        })
        .with_plugin(DefaultPlugins);
    app.step().unwrap();
    assert_eq!(
        app.frame_due(false),
        FrameDue::At(Duration::from_millis(250))
    );
}

/// A backend whose "event loop" is a scripted driver: it advances a manual clock to each
/// deadline, as a window system would, and records what it was asked to do.
struct DrivenBackend {
    inner: HeadlessBackend,
    clock: ManualClock,
    log: Rc<RefCell<Vec<FrameDue>>>,
    shut_down: Rc<RefCell<bool>>,
}

impl RenderBackend for DrivenBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            color: ColorDepth::TrueColor,
            mouse: false,
            key_release: true,
            pixels: false,
            name: "driven",
        }
    }
    fn size(&self) -> Result<Size> {
        self.inner.size()
    }
    fn present(&mut self, frame: &Frame) -> Result<()> {
        self.inner.present(frame)
    }
    fn invalidate(&mut self) {}
}

impl InputBackend for DrivenBackend {
    fn poll(&mut self, _: Option<Duration>) -> Result<Option<InputEvent>> {
        // a driven backend never blocks: events arrive through the driver
        Ok(None)
    }
}

impl Backend for DrivenBackend {
    fn init(&mut self) -> Result<()> {
        Ok(())
    }
    fn shutdown(&mut self) -> Result<()> {
        *self.shut_down.borrow_mut() = true;
        Ok(())
    }
    fn take_driver(&mut self) -> Option<Box<dyn EventLoopDriver>> {
        Some(Box::new(ScriptDriver {
            clock: self.clock.clone(),
            log: self.log.clone(),
        }))
    }
}

struct ScriptDriver {
    clock: ManualClock,
    log: Rc<RefCell<Vec<FrameDue>>>,
}

impl EventLoopDriver for ScriptDriver {
    fn run(self: Box<Self>, app: &mut dyn Steppable) -> Result<()> {
        for _ in 0..1_000 {
            if app.has_exited() {
                return Ok(());
            }
            let due = app.frame_due(false);
            self.log.borrow_mut().push(due);
            match due {
                FrameDue::Now => {}
                FrameDue::At(t) => {
                    let now = app.now();
                    if t > now {
                        self.clock.advance(t - now);
                    }
                }
                FrameDue::OnInput => return Ok(()),
            }
            app.step()?;
        }
        panic!("the app never exited");
    }
}

#[test]
fn run_hands_the_loop_to_a_backends_driver() {
    let clock = ManualClock::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let shut_down = Rc::new(RefCell::new(false));
    let backend = DrivenBackend {
        inner: HeadlessBackend::new(10, 4),
        clock: clock.clone(),
        log: log.clone(),
        shut_down: shut_down.clone(),
    };
    let (app, frames) = counted(
        App::new()
            .with_backend(backend)
            .clock(clock.clone())
            .loop_mode(LoopMode::Continuous { fps: 60 })
            .with_plugin(DefaultPlugins),
    );
    let f = frames.clone();
    let app = app.with_system(Stage::Last, move |w: &mut World| {
        if *f.borrow() >= 30 {
            w.send_event(AppExit);
        }
    });
    app.run().unwrap();
    assert_eq!(*frames.borrow(), 30);
    assert!(
        *shut_down.borrow(),
        "the backend is shut down after the driver returns"
    );
    let log = log.borrow();
    assert_eq!(log[0], FrameDue::Now);
    // every later frame was scheduled exactly one period after the previous one
    for (i, due) in log.iter().enumerate().skip(1) {
        assert_eq!(*due, FrameDue::At(STEP * i as u32), "frame {i}");
    }
}
