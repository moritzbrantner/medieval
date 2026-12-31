# Medieval

A Rust-first strategy game inspired by the campaign-and-battle structure of *Medieval: Total War* (2002), built as an original implementation rather than a reuse of proprietary game code, names, or assets.

The current vertical target is a real 3D mass-battle layer backed by deterministic Rust simulation. The compact province campaign is the strategic layer: its battles can be fought in 3D or resolved automatically, and the result returns to the campaign. GitHub Pages and the desktop shell are product surfaces for the same Rust-owned battle rules and `wgpu` renderer; browser JavaScript is only a platform/input adapter.

The current product and acceptance target is desktop plus WebGPU browser dogfood. Android/iOS packaging, mobile-specific input, and mobile layout validation remain deferred until mobile becomes a deliberate product priority.

## Architecture

- `crates/medieval-core` — authoritative deterministic campaign and battle rules/state transitions in Rust.
- `crates/medieval-renderer` — renderer-owned world-space battle snapshots, 3D scene preparation, and `wgpu` GPU rendering.
- `crates/medieval-controls` — the player's camera, selection and semantic battle orders, shared by desktop and browser.
- `src-tauri` — desktop platform adapter and native tactical surface/input integration.
- `web-wasm` — campaign adapter for the browser: the commands of the desktop shell, compiled to WebAssembly.
- `web-battle-wasm` — WebGPU/WASM tactical surface adapter using the same Rust core and renderer.
- `web` — campaign/menu/browser presentation and physical-input adaptation; it does not own game rules.
- `docs/BATTLE-ARCHITECTURE.md` — non-negotiable 3D tactical architecture and its boundaries.
- `docs/ROADMAP.md` — broader campaign, tactical, and online-battle roadmap.

The core remains UI- and platform-independent. Tactical rendering is also singular: desktop and browser consume `medieval-renderer` rather than maintaining separate gameplay renderers.

## Current playable surfaces

The compact campaign already supports armies, movement, recruitment, economy, deterministic auto-resolved battles, AI turns, victory conditions, and save/load.

New campaigns use the validated [province definitions](docs/PROVINCE-DEFINITIONS.md)
packaged with the core. Province IDs remain stable when display names change.

A single-player tactical sandbox is also available on GitHub Pages and through the desktop battle surface. Its battle simulation, semantic controls, and GPU rendering are Rust-owned. See [`docs/BATTLE-ARCHITECTURE.md`](docs/BATTLE-ARCHITECTURE.md) for the 3D battle contract.

## Development

See [tactical workload evidence](docs/TACTICAL-PERFORMANCE.md) for the deterministic
scenario matrix, subsystem work budgets, and advisory timing command.

Prerequisites: rustup using the Rust toolchain channel in `rust-toolchain.toml`, plus the platform prerequisites for Tauri 2 on desktop.

```sh
scripts/fetch-kits.sh && node scripts/stage-battle-kits.mjs
cargo install tauri-cli --version "^2.0.0" --locked
cargo tauri dev
```

The first line puts the battle's art into `web/battle-kits/`
([Battle art](docs/BATTLE-ARCHITECTURE.md#battle-art)): the soldiers from this repository ([`kits/`](kits/README.md)),
the land and the castle from the releases that other games use too, each pinned in `assets/kits/<release>.pin.json`. A build without it opens no battle.

Validation:

```sh
cargo fmt --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace
node --test web-tests/*.test.mjs
```

The Playwright suites (`npm run test:e2e:controls`, `npm run test:e2e:campaign`) need the battle's art and
the WebAssembly builds in `web/pkg`, as [`pages.yml`](.github/workflows/pages.yml) stages them. They serve the game on
port 4173; set `MEDIEVAL_TEST_PORT` to use another one.
