//! Debug view of a generated level: `cargo run -p cavefall --example levelmap -- SEED LEVEL`.
#![allow(missing_docs)]
use cavefall::level::{self, clearance};
use termarc::prelude::*;

fn main() {
    let args: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let (seed, number) = (
        args.first().copied().unwrap_or(1),
        args.get(1).copied().unwrap_or(1) as u32,
    );
    let (t, l) = level::generate(seed, number);
    let clear = clearance(&t);
    println!("flyable: {}  pads: {:?}", level::flyable(&t, &l), l.pads);
    for y in (0..t.height()).step_by(2) {
        let row: String = (0..t.width())
            .step_by(2)
            .map(|x| {
                let p = Point::new(x, y);
                if l.pads.iter().any(|pad| {
                    pad.approach() == p
                        || (pad.approach() - p).x.abs() <= 1 && (pad.approach() - p).y.abs() <= 1
                }) {
                    '@'
                } else if t.is_solid(p) {
                    '#'
                } else if clear.get(p) == Some(&true) {
                    '.'
                } else {
                    ' '
                }
            })
            .collect();
        println!("{row}");
    }
}
