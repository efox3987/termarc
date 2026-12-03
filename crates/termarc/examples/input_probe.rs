//! Shows how held keys are detected on this terminal. Hold keys to see them light up; a thrust
//! gauge fills while `w` or Up is held. Esc quits and prints a summary.
//! Run: `cargo run -p termarc --example input_probe`
//! (`TERMARC_KEYBOARD=legacy` forces the auto-repeat fallback.)
#![allow(missing_docs)]

use termarc::engine::HoldMode;
use termarc::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Ship {
    Thrust,
}

#[derive(Default)]
struct Stats {
    thrust_steps: u32,
    releases: u32,
    longest_hold_ms: u128,
}

fn main() -> termarc::Result<()> {
    let mut app = App::new()
        .with_backend(TerminalBackend::new()?)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_actions(
            ActionMap::new()
                .with('w', Ship::Thrust)
                .with(KeyCode::Up, Ship::Thrust),
        )
        .with_resource(Stats::default())
        .with_resource(0.0f32)
        .with_system(Stage::PreUpdate, |w: &mut World| {
            let input = w.resource::<Input>();
            if input.just_pressed(KeyCode::Esc) {
                w.send_event(AppExit);
            }
            let mut st = w.resource_mut::<Stats>();
            for k in input.held_keys() {
                if let Some(d) = input.held_for(k) {
                    st.longest_hold_ms = st.longest_hold_ms.max(d.as_millis());
                }
            }
            st.releases += ['w', 'a', 's', 'd']
                .iter()
                .filter(|c| input.just_released(**c))
                .count() as u32
                + u32::from(input.just_released(KeyCode::Up));
        })
        .with_system(Stage::FixedUpdate, |w: &mut World| {
            let thrust = w.resource::<ActionState<Ship>>().held(Ship::Thrust);
            let mut gauge = w.resource_mut::<f32>();
            *gauge = if thrust {
                (*gauge + 0.02).min(1.0)
            } else {
                (*gauge - 0.03).max(0.0)
            };
            if thrust {
                w.resource_mut::<Stats>().thrust_steps += 1;
            }
        })
        .with_system(Stage::Render, |w: &mut World| {
            let input = w.resource::<Input>();
            let mode = match input.hold_mode() {
                HoldMode::Exact => "exact (terminal reports key releases)",
                HoldMode::Repeat => "auto-repeat fallback (no release events)",
            };
            let held: Vec<String> = input.held_keys().iter().map(|k| format!("{k:?}")).collect();
            let gauge = *w.resource::<f32>();
            let mut frame = w.resource_mut::<Frame>();
            let mut l = frame.layer(0);
            l.text(
                Point::new(1, 1),
                format!("hold mode: {mode}"),
                Style::fg(Color::CYAN),
            );
            l.text(
                Point::new(1, 2),
                format!("held: {}", held.join(" ")),
                Style::fg(Color::YELLOW),
            );
            ui::progress_bar(
                &mut l,
                Rect::new(1, 4, 40, 1),
                (gauge * 100.0) as i32,
                100,
                Color::ORANGE,
                Color::DARK_GREY,
                "thrust",
            );
            l.text(
                Point::new(1, 6),
                "hold w / Up for thrust, any key to test, Esc quits",
                Style::fg(Color::GREY),
            );
        })
        .with_system(Stage::Last, |w: &mut World| {
            let exiting = w.resource::<Events<AppExit>>().iter().next().is_some();
            if exiting {
                let st = w.resource::<Stats>();
                let mode = w.resource::<Input>().hold_mode();
                // Printed after the terminal is restored (stored, printed in main).
                let line = format!(
                    "PROBE mode={mode:?} thrust_steps={} releases={} longest_hold_ms={}",
                    st.thrust_steps, st.releases, st.longest_hold_ms
                );
                drop(st);
                w.insert_resource(Some(line));
            }
        });
    app.insert_resource(None::<String>);
    let summary = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let s2 = summary.clone();
    app.add_system(Stage::Last, move |w: &mut World| {
        if let Some(line) = w.resource::<Option<String>>().clone() {
            *s2.borrow_mut() = Some(line);
        }
    });
    app.run()?;
    if let Some(line) = summary.borrow().as_ref() {
        println!("{line}");
    }
    Ok(())
}
