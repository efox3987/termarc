//! Mouse-look input and backend requests: raw motion is summed per frame, recorded in
//! replays, and requests reach the backend after the frame is presented.
#![allow(missing_docs)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use termarc_core::{Result, Size};
use termarc_ecs::World;
use termarc_engine::{
    App, BackendRequests, DefaultPlugins, Input, LoopMode, ManualClock, Recording, Stage,
};
use termarc_input::InputEvent;
use termarc_render::{
    Backend, BackendRequest, Capabilities, Frame, HeadlessBackend, InputBackend, RenderBackend,
};

#[test]
fn mouse_motion_is_summed_per_frame() {
    let mut app = App::headless(10, 4).with_plugin(DefaultPlugins);
    app.send_input(InputEvent::MouseMotion { dx: 3, dy: -2 });
    app.send_input(InputEvent::MouseMotion { dx: 4, dy: 1 });
    app.step().unwrap();
    assert_eq!(app.world().resource::<Input>().mouse_motion(), (7, -1));
    app.step().unwrap();
    assert_eq!(
        app.world().resource::<Input>().mouse_motion(),
        (0, 0),
        "reset each frame"
    );
}

/// Records what it was asked to do, and in what order relative to presents.
struct Logging {
    inner: HeadlessBackend,
    log: Rc<RefCell<Vec<String>>>,
}

impl RenderBackend for Logging {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
    fn size(&self) -> Result<Size> {
        self.inner.size()
    }
    fn present(&mut self, f: &Frame) -> Result<()> {
        self.log.borrow_mut().push("present".into());
        self.inner.present(f)
    }
    fn invalidate(&mut self) {}
}

impl InputBackend for Logging {
    fn poll(&mut self, t: Option<Duration>) -> Result<Option<InputEvent>> {
        self.inner.poll(t)
    }
}

impl Backend for Logging {
    fn init(&mut self) -> Result<()> {
        Ok(())
    }
    fn shutdown(&mut self) -> Result<()> {
        Ok(())
    }
    fn apply(&mut self, r: &BackendRequest) -> Result<()> {
        self.log.borrow_mut().push(format!("{r:?}"));
        Ok(())
    }
}

#[test]
fn requests_reach_the_backend_after_present_once() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new()
        .with_backend(Logging {
            inner: HeadlessBackend::new(10, 4),
            log: log.clone(),
        })
        .with_plugin(DefaultPlugins)
        .with_system(Stage::Update, {
            let mut sent = false;
            move |w: &mut World| {
                if !std::mem::replace(&mut sent, true) {
                    let mut r = w.resource_mut::<BackendRequests>();
                    r.push(BackendRequest::CursorGrab(true));
                    r.push(BackendRequest::CursorVisible(false));
                }
            }
        });
    app.step().unwrap();
    app.step().unwrap();
    assert_eq!(
        *log.borrow(),
        [
            "present",
            "CursorGrab(true)",
            "CursorVisible(false)",
            "present"
        ]
    );
}

#[test]
fn the_default_backends_ignore_requests() {
    let mut b = HeadlessBackend::new(4, 4);
    for r in [
        BackendRequest::CursorGrab(true),
        BackendRequest::CursorVisible(false),
        BackendRequest::Fullscreen(true),
    ] {
        b.apply(&r).unwrap();
    }
}

#[test]
fn mouse_motion_replays_to_the_same_state() {
    let looked = |app: &App| app.world().resource::<Yaw>().0;
    struct Yaw(i64);
    let build = |app: App| {
        app.loop_mode(LoopMode::Continuous { fps: 60 })
            .with_plugin(DefaultPlugins)
            .with_resource(Yaw(0))
            .with_system(Stage::Update, |w: &mut World| {
                let (dx, _) = w.resource::<Input>().mouse_motion();
                w.resource_mut::<Yaw>().0 += i64::from(dx);
            })
    };
    let clock = ManualClock::new();
    let mut rec = build(App::headless(10, 4).clock(clock.clone())).record();
    for i in 0..20 {
        rec.send_input(InputEvent::MouseMotion { dx: i, dy: -i });
        clock.advance(Duration::from_millis(16));
        rec.step().unwrap();
    }
    let yaw = looked(&rec);
    assert_eq!(yaw, (0..20).sum::<i32>() as i64);
    let recording: Recording = rec.recording().unwrap().clone();
    let text = recording.to_text();
    assert!(text.contains("v19,-19"), "motion is in the replay file");
    let parsed = Recording::from_text(&text).unwrap();
    let mut play = build(App::headless(10, 4)).replay(parsed, Default::default());
    play.step_until(100, |a| a.has_exited()).unwrap();
    assert_eq!(looked(&play), yaw);
}
