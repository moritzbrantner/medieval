# Medieval

A campaign and battle strategy game with a deterministic Rust simulation, for desktop (Tauri) and browser (WebGPU).

## Boundaries

- `crates/medieval-core` is the authority for campaign and battle rules. It knows no platform and no user interface.
- `crates/medieval-renderer` prepares and draws battles. Desktop and browser use the same renderer; do not write a second one.
- `crates/medieval-controls` turns player requests and clicks into camera, selection and core orders. Both battle surfaces drive it; a control that works on one surface belongs here.
- `src-tauri`, `web-wasm` and `web-battle-wasm` are platform adapters. `web/` is menus, campaign presentation and input. None of them decides a rule. A transition both platforms need (ending the player's turn, advancing a battle against the opponent, opening a campaign battle) is one core method, not the same steps in each adapter.
- `docs/BATTLE-ARCHITECTURE.md` is binding for the 3D battle. `docs/PROVINCE-DEFINITIONS.md` covers the validated campaign content; province IDs stay stable when names change.
- Desktop and WebGPU browser are the targets. Mobile is deferred.
- The soldiers are made in Blender by the recipes in `kits/` (`kits/README.md`) and committed in `assets/kits/`; `scripts/stage-battle-kits.mjs` packs them. Land and castle are shared releases, pinned in `assets/kits/<release>.pin.json` and fetched by `scripts/fetch-kits.sh`; Renovate moves the pins.
- This is an original work. Use no code, names or assets of the Total War games.

## Checks

- `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`, `cargo test --locked --workspace`, `node --test web-tests/*.test.mjs`.
- `web-wasm` and `web-battle-wasm` are outside the workspace. Each has its own `Cargo.lock`; update it when a dependency of a shared crate changes. Build them for `wasm32-unknown-unknown` with their own manifests, as `pages.yml` does. The tests of `web-battle-wasm` run natively: `cargo test --locked --manifest-path web-battle-wasm/Cargo.toml`.
- Browser: `npm run test:e2e:controls` and `npm run test:e2e:campaign`.
- Changes to battle work follow `docs/TACTICAL-PERFORMANCE.md`. Its work budgets are part of the contract; timings are only advisory.
