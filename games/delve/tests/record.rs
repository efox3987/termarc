//! Record long random sessions through the real app and replay them bit for bit.
#![allow(missing_docs)]

use termarc::prelude::*;

const KEYS: &str = "hjklyubnhjklyubnhjklyubn..gggi>>dfnabc?";

fn random_key(rng: &mut Rng) -> KeyEvent {
    if rng.chance(0.04) {
        return KeyEvent::new(if rng.chance(0.5) {
            KeyCode::Esc
        } else {
            KeyCode::Enter
        });
    }
    let keys: Vec<char> = KEYS.chars().collect();
    KeyEvent::char(*rng.choose(&keys).unwrap())
}

#[test]
fn random_sessions_replay_exactly() {
    for seed in [3u64, 17, 2024] {
        let mut app = delve::configure(App::headless(80, 24).record(), seed);
        let mut rng = Rng::seed_from_u64(seed ^ 0xABCD);
        app.step().unwrap();
        for _ in 0..1500 {
            if app.has_exited() {
                break;
            }
            app.press(random_key(&mut rng));
            app.step().unwrap();
        }
        let screen = app.screen().unwrap();
        let state = delve::checksum(app.world());
        let rec = Recording::from_text(&app.recording().unwrap().to_text()).unwrap();
        assert!(rec.frames.len() > 100);

        let mut replayed = delve::configure(
            App::headless(80, 24).replay(rec, ReplayOptions::default()),
            seed,
        );
        replayed
            .step_until(10_000, |a| {
                a.world()
                    .get_resource::<ReplayStatus>()
                    .is_some_and(|s| s.finished)
            })
            .unwrap();
        let status = *replayed.world().resource::<ReplayStatus>();
        assert_eq!(status.diverged_at, None, "seed {seed}");
        assert_eq!(delve::checksum(replayed.world()), state, "seed {seed}");
        assert_eq!(
            replayed.screen().unwrap(),
            screen,
            "seed {seed}: same final screen"
        );
    }
}

#[test]
fn replaying_with_the_wrong_seed_is_detected() {
    let mut app = delve::configure(App::headless(80, 24).record(), 5);
    app.step().unwrap();
    for k in "nlllljjjhhh".chars() {
        app.press(k);
        app.step().unwrap();
    }
    let rec = app.recording().unwrap().clone();
    let mut wrong = delve::configure(
        App::headless(80, 24).replay(rec, ReplayOptions::default()),
        6,
    );
    wrong
        .step_until(1_000, |a| {
            a.world()
                .get_resource::<ReplayStatus>()
                .is_some_and(|s| s.finished)
        })
        .unwrap();
    assert!(
        wrong
            .world()
            .resource::<ReplayStatus>()
            .diverged_at
            .is_some()
    );
}
