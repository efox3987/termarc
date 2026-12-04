#!/usr/bin/env bash
# Phase gate: everything here must pass before moving to the next phase.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== fmt";    cargo fmt --all -- --check
echo "== clippy"; cargo clippy --workspace --all-targets -- -D warnings
echo "== test";   cargo test --workspace --all-targets
echo "== soak (release, 50 seeds x 2000 inputs)"
cargo test --release -q -p delve --test soak -- --ignored
echo "== soak (release, cavefall: 40 seeds x 6000 frames of random piloting)"
cargo test --release -q -p cavefall --test session -- --ignored
cargo test --release -q -p cavefall --test playthrough -- --ignored
echo "== doctest";cargo test --workspace --doc
echo "== docs";   RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps -q

echo "== backend isolation (crossterm, wgpu, winit, cpal stay out of the engine crates)"
for c in termarc-core termarc-ecs termarc-input termarc-render termarc-grid termarc-engine termarc-physics termarc-particles termarc-audio termarc-mesh; do
  tree=$(cargo tree -p "$c" -e normal) || { echo "ERROR: cargo tree failed for $c"; exit 1; }
  for dep in crossterm wgpu winit cpal; do
    if grep -qE "^[│├└ ─]*$dep v" <<<"$tree"; then
      echo "ERROR: $c depends on $dep"; exit 1
    fi
  done
done

if rustup toolchain list | grep -q nightly && cargo +nightly miri --version >/dev/null 2>&1; then
  echo "== miri (termarc-ecs)"
  if cargo tree -p termarc-ecs >/dev/null 2>&1; then MIRIFLAGS=-Zmiri-disable-isolation cargo +nightly miri test -p termarc-ecs; fi
else
  echo "== miri skipped (install: rustup toolchain install nightly --component miri)"
fi
echo "CI OK"
