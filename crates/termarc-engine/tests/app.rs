//! Engine integration tests: full frames through `App` with a headless backend and a manual
//! clock, so every test is deterministic.
#![allow(missing_docs)]

use std::time::Duration;
use termarc_core::{Dir, Point, Size};
use termarc_ecs::{EventReader, Events, World};
use termarc_engine::*;
use termarc_input::{InputEvent, KeyEvent};
use termarc_render::{Frame, HeadlessBackend, Style};

#[derive(Default)]
struct Log(Vec<String>);

fn log(w: &World, s: impl Into<String>) {
    w.resource_mut::<Log>().0.push(s.into());
}
fn take_log(app: &mut App) -> Vec<String> {
    std::mem::take(&mut app.world_mut().resource_mut::<Log>().0)
}

fn recorder(name: &'static str) -> impl FnMut(&mut World) {
    move |w| log(w, name)
}

#[test]
fn stage_order_and_startup_once() {
    let clock = ManualClock::new();
    let mut app = App::headless(10, 3)
        .clock(clock.clone())
        .with_resource(Log::default());
    for (stage, name) in [
        (Stage::Last, "last"),
        (Stage::Render, "render"),
        (Stage::PostUpdate, "post"),
        (Stage::Update, "update"),
        (Stage::PreUpdate, "pre"),
        (Stage::FixedUpdate, "fixed"),
        (Stage::First, "first"),
        (Stage::Startup, "startup"),
    ] {
        app.add_system(stage, recorder(name));
    }
    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        [
            "startup", "first", "pre", "update", "post", "render", "last"
        ]
    );
    clock.advance(Duration::from_millis(40)); // 2 fixed steps at 60 Hz
    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        [
            "first", "fixed", "fixed", "pre", "update", "post", "render", "last"
        ]
    );
    assert_eq!(app.world().resource::<Time>().frame, 2);
}

#[test]
fn fixed_update_runs_60_times_per_second() {
    #[derive(Default)]
    struct Count(u32);
    let clock = ManualClock::new();
    let mut app = App::headless(4, 1)
        .clock(clock.clone())
        .with_resource(Count::default());
    app.add_system(Stage::FixedUpdate, |w: &mut World| {
        w.resource_mut::<Count>().0 += 1
    });
    app.step().unwrap();
    for _ in 0..50 {
        clock.advance(Duration::from_millis(20));
        app.step().unwrap();
    }
    assert_eq!(app.world().resource::<Count>().0, 60);
}

#[test]
fn ordering_errors_surface_at_start() {
    fn a(_: &mut World) {}
    fn b(_: &mut World) {}
    let mut app = App::headless(4, 1);
    app.add_system(Stage::Update, a.after(b));
    app.add_system(Stage::Update, b.after(a));
    let err = app.step().unwrap_err().to_string();
    assert!(err.contains("cycle"), "{err}");

    let mut app = App::headless(4, 1).with_state(0u8);
    app.add_system(OnEnter(1u8), a.after(Label("missing")));
    assert!(app.step().unwrap_err().to_string().contains("missing"));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Game {
    Menu,
    Play,
    Inventory,
}

#[test]
fn state_machine_enter_exit_push_pop() {
    let mut app = App::headless(4, 1)
        .with_resource(Log::default())
        .with_state(Game::Menu);
    app.add_system(OnEnter(Game::Menu), recorder("enter menu"));
    app.add_system(OnExit(Game::Menu), recorder("exit menu"));
    app.add_system(OnEnter(Game::Play), recorder("enter play"));
    app.add_system(OnExit(Game::Play), recorder("exit play"));
    app.add_system(OnEnter(Game::Inventory), recorder("enter inv"));
    app.add_system(OnExit(Game::Inventory), recorder("exit inv"));
    app.add_system(
        Stage::Update,
        recorder("play update").run_if(in_state(Game::Play)),
    );
    app.add_system(
        Stage::Render,
        recorder("play render").run_if(state_in_stack(Game::Play)),
    );

    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        ["enter menu"],
        "initial OnEnter runs at start"
    );

    app.world()
        .resource_mut::<NextState<Game>>()
        .set(Game::Play);
    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        ["exit menu", "enter play", "play render"]
    );

    app.step().unwrap();
    assert_eq!(take_log(&mut app), ["play update", "play render"]);

    app.world()
        .resource_mut::<NextState<Game>>()
        .push(Game::Inventory);
    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        ["play update", "enter inv", "play render"]
    );
    assert_eq!(
        app.world().resource::<State<Game>>().stack(),
        [Game::Play, Game::Inventory]
    );

    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        ["play render"],
        "gameplay paused under overlay but still drawn"
    );

    app.world().resource_mut::<NextState<Game>>().pop();
    app.world().resource_mut::<NextState<Game>>().pop(); // extra pop is ignored
    app.step().unwrap();
    assert_eq!(take_log(&mut app), ["exit inv", "play render"]);
    assert_eq!(*app.world().resource::<State<Game>>().get(), Game::Play);

    app.world()
        .resource_mut::<NextState<Game>>()
        .set(Game::Play); // same state: no-op
    app.step().unwrap();
    assert_eq!(take_log(&mut app), ["play update", "play render"]);
}

#[test]
fn reset_and_pop_to_bottom() {
    let mut app = App::headless(4, 1)
        .with_resource(Log::default())
        .with_state(Game::Menu);
    for g in [Game::Menu, Game::Play, Game::Inventory] {
        let name: &'static str = Box::leak(format!("exit {g:?}").into_boxed_str());
        app.add_system(OnExit(g), recorder(name));
        let name: &'static str = Box::leak(format!("enter {g:?}").into_boxed_str());
        app.add_system(OnEnter(g), recorder(name));
    }
    app.step().unwrap();
    {
        let mut n = app.world().resource_mut::<NextState<Game>>();
        n.set(Game::Play);
        n.push(Game::Inventory);
        n.push(Game::Menu);
    }
    app.step().unwrap();
    take_log(&mut app);
    assert_eq!(
        app.world().resource::<State<Game>>().stack(),
        [Game::Play, Game::Inventory, Game::Menu]
    );

    app.world()
        .resource_mut::<NextState<Game>>()
        .pop_to_bottom();
    app.step().unwrap();
    assert_eq!(take_log(&mut app), ["exit Menu", "exit Inventory"]);
    assert_eq!(app.world().resource::<State<Game>>().stack(), [Game::Play]);

    app.world()
        .resource_mut::<NextState<Game>>()
        .push(Game::Inventory);
    app.world()
        .resource_mut::<NextState<Game>>()
        .reset(Game::Menu);
    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        [
            "enter Inventory",
            "exit Inventory",
            "exit Play",
            "enter Menu"
        ]
    );
    assert_eq!(app.world().resource::<State<Game>>().stack(), [Game::Menu]);
}

#[test]
fn transitions_chained_from_on_enter() {
    let mut app = App::headless(4, 1)
        .with_resource(Log::default())
        .with_state(Game::Menu);
    app.add_system(OnEnter(Game::Play), |w: &mut World| {
        log(w, "enter play");
        w.resource_mut::<NextState<Game>>().push(Game::Inventory);
    });
    app.add_system(OnEnter(Game::Inventory), recorder("enter inv"));
    app.step().unwrap();
    app.world()
        .resource_mut::<NextState<Game>>()
        .set(Game::Play);
    app.step().unwrap();
    assert_eq!(take_log(&mut app), ["enter play", "enter inv"]);
}

#[test]
#[should_panic(expected = "chained transitions")]
fn infinite_transition_loop_is_caught() {
    let mut app = App::headless(4, 1).with_state(Game::Menu);
    app.add_system(OnEnter(Game::Play), |w: &mut World| {
        w.resource_mut::<NextState<Game>>().set(Game::Menu)
    });
    app.add_system(OnEnter(Game::Menu), |w: &mut World| {
        w.resource_mut::<NextState<Game>>().set(Game::Play)
    });
    app.step().unwrap();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Act {
    Move(Dir),
    Quit,
}

#[test]
fn actions_trigger_only_on_press_frame() {
    let map = ActionMap::new()
        .with_all(
            keys::directions()
                .into_iter()
                .map(|(k, d)| (k, Act::Move(d))),
        )
        .with('q', Act::Quit);
    let mut app = App::headless(4, 1)
        .with_actions(map)
        .with_resource(Log::default());
    app.add_system(Stage::Update, |w: &mut World| {
        let acts: Vec<Act> = w.resource::<ActionState<Act>>().triggered().to_vec();
        for a in acts {
            log(w, format!("{a:?}"));
        }
    });
    app.press('l').press(KeyEvent::char('k'));
    app.step().unwrap();
    assert_eq!(
        take_log(&mut app),
        ["Move(E)", "Move(N)"],
        "continuous mode consumes all input"
    );
    app.step().unwrap();
    assert!(take_log(&mut app).is_empty());
}

#[test]
fn reactive_mode_one_command_per_frame() {
    let mut app = App::headless(4, 1)
        .loop_mode(LoopMode::Reactive { max_wait: None })
        .with_resource(Log::default());
    app.add_system(Stage::Update, |w: &mut World| {
        let keys: String = w.resource::<Input>().typed_chars().collect();
        log(w, keys);
    });
    app.send_input(InputEvent::Focus(true));
    app.press('a').press('b');
    app.step().unwrap();
    app.step().unwrap();
    app.step().unwrap();
    assert_eq!(take_log(&mut app), ["a", "b", ""]);
}

#[test]
fn run_reactive_until_input_exhausted() {
    // Headless returns CloseRequested once its script is drained, so run() terminates.
    let mut backend = HeadlessBackend::new(12, 2).record_history();
    backend.push_chars("hello");
    let app = App::new()
        .with_backend(backend)
        .loop_mode(LoopMode::Reactive { max_wait: None })
        .with_resource(String::new())
        .with_system(Stage::Update, |w: &mut World| {
            let typed: String = w.resource::<Input>().typed_chars().collect();
            w.resource_mut::<String>().push_str(&typed);
        })
        .with_system(Stage::Render, |w: &mut World| {
            let text = w.resource::<String>().clone();
            w.resource_mut::<Frame>()
                .layer(0)
                .text(Point::ZERO, text, Style::DEFAULT);
        });
    app.run().unwrap();
}

#[test]
fn app_exit_and_ctrl_c() {
    let mut app = App::headless(4, 1).with_plugin(DefaultPlugins);
    app.step().unwrap();
    assert!(!app.should_exit());
    app.press(KeyEvent::ctrl('c'));
    app.step().unwrap();
    assert!(app.should_exit());

    let mut app = App::headless(4, 1);
    app.send_input(InputEvent::CloseRequested);
    app.step().unwrap();
    assert!(app.should_exit());
}

#[test]
fn resize_updates_viewport_and_frame() {
    let mut app = App::headless(10, 4);
    app.add_system(Stage::Render, |w: &mut World| {
        let size = w.resource::<Viewport>().size;
        let mut f = w.resource_mut::<Frame>();
        assert_eq!(f.size(), size);
        let area = f.area();
        f.layer(0).fill(area, '#');
    });
    app.step().unwrap();
    assert_eq!(
        app.screen().unwrap(),
        "##########\n##########\n##########\n##########"
    );
    app.backend_mut::<HeadlessBackend>()
        .unwrap()
        .resize(Size::new(3, 2));
    app.step().unwrap();
    assert_eq!(app.world().resource::<Viewport>().size, Size::new(3, 2));
    assert_eq!(app.screen().unwrap(), "###\n###");
}

#[test]
fn input_events_are_readable_with_reader() {
    let mut app = App::headless(4, 1).with_resource(0usize);
    let mut reader = EventReader::<InputEvent>::default();
    app.add_system(Stage::Update, move |w: &mut World| {
        let n = reader.read(&w.resource::<Events<InputEvent>>()).count();
        *w.resource_mut::<usize>() += n;
    });
    app.press('x').press('y');
    app.step().unwrap();
    app.step().unwrap();
    assert_eq!(
        *app.world().resource::<usize>(),
        2,
        "each event seen exactly once"
    );
}

#[test]
fn plugins_are_deduplicated() {
    struct P;
    impl Plugin for P {
        fn build(&self, app: &mut App) {
            app.add_system(Stage::Update, |w: &mut World| *w.resource_mut::<u32>() += 1);
        }
    }
    let mut app = App::headless(1, 1)
        .with_resource(0u32)
        .with_plugin(P)
        .with_plugin(P);
    app.step().unwrap();
    assert_eq!(*app.world().resource::<u32>(), 1);
}

#[test]
fn run_without_backend_is_an_error() {
    assert!(App::new().run().is_err());
}

#[test]
fn redraw_request_is_visible_and_cleared() {
    let mut app = App::headless(1, 1).loop_mode(LoopMode::Reactive { max_wait: None });
    app.add_system(Stage::Update, |w: &mut World| {
        if w.resource::<Time>().frame == 1 {
            w.resource_mut::<Redraw>().request();
        }
    });
    app.step().unwrap();
    assert!(app.world().resource::<Redraw>().is_requested());
    app.step().unwrap();
    assert!(!app.world().resource::<Redraw>().is_requested());
}

#[test]
fn step_until() {
    let mut app = App::headless(1, 1);
    let n = app
        .step_until(100, |a| a.world().resource::<Time>().frame >= 5)
        .unwrap();
    assert_eq!(n, 5);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Ship {
    Thrust,
}

/// A thrust-style system: counts fixed steps during which Thrust is held.
fn thrust_app(key_release: bool, clock: &ManualClock) -> App {
    let backend = HeadlessBackend::new(4, 1).with_key_release(key_release);
    let mut app = App::new()
        .with_backend(backend)
        .clock(clock.clone())
        .with_actions(ActionMap::new().with('w', Ship::Thrust))
        .with_resource(0u32);
    app.add_system(Stage::FixedUpdate, |w: &mut World| {
        if w.resource::<ActionState<Ship>>().held(Ship::Thrust) {
            *w.resource_mut::<u32>() += 1;
        }
    });
    app
}

fn advance(app: &mut App, clock: &ManualClock, ms: u64) {
    clock.advance(Duration::from_millis(ms));
    app.step().unwrap();
}

#[test]
fn hold_mode_comes_from_backend() {
    for (release, mode) in [(true, HoldMode::Exact), (false, HoldMode::Repeat)] {
        let clock = ManualClock::new();
        let mut app = thrust_app(release, &clock);
        app.step().unwrap();
        assert_eq!(app.world().resource::<Input>().hold_mode(), mode);
    }
}

#[test]
fn thrust_held_exact_mode() {
    let clock = ManualClock::new();
    let mut app = thrust_app(true, &clock);
    app.step().unwrap();
    app.backend_mut::<HeadlessBackend>().unwrap().push_key('w');
    advance(&mut app, &clock, 1); // press
    for _ in 0..60 {
        advance(&mut app, &clock, 16); // ~1 s with no further input
    }
    // 961 ms elapsed at a 60 Hz fixed step = 57 whole steps, every one of them thrusting
    let steps = *app.world().resource::<u32>();
    assert_eq!(steps, 961 * 60 / 1000, "held for every fixed step");
    app.backend_mut::<HeadlessBackend>()
        .unwrap()
        .push_key_up('w');
    advance(&mut app, &clock, 17);
    let after_release = *app.world().resource::<u32>();
    for _ in 0..30 {
        advance(&mut app, &clock, 17);
    }
    assert_eq!(
        *app.world().resource::<u32>(),
        after_release,
        "no thrust after release"
    );
}

#[test]
fn thrust_held_repeat_mode() {
    let clock = ManualClock::new();
    let mut app = thrust_app(false, &clock);
    app.step().unwrap();
    // OS auto-repeat: press, 400 ms delay, then a repeat every ~33 ms for a second
    app.press('w');
    advance(&mut app, &clock, 1);
    let mut t = 0;
    while t < 1400 {
        if t >= 400 && (t - 400) % 33 == 0 {
            app.press('w');
        }
        advance(&mut app, &clock, 1);
        t += 1;
    }
    let held_steps = *app.world().resource::<u32>();
    assert!(
        held_steps >= 80,
        "continuously held across the repeat delay: {held_steps}"
    );
    for _ in 0..20 {
        advance(&mut app, &clock, 10);
    }
    let input = app.world().resource::<Input>();
    assert!(!input.held('w'), "released after repeats stop");
}
