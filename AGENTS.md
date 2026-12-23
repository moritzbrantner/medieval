# Medieval

A campaign and battle strategy game with a deterministic Rust simulation, for desktop (Tauri) and browser (WebGPU).

## Boundaries

- `crates/medieval-core` is the authority for campaign and battle rules. It knows no platform and no user interface.
- `crates/medieval-renderer` prepares and draws battles. Desktop and browser use the same renderer; do not write a second one.
- `src-tauri`, `web-wasm` and `web-battle-wasm` are platform adapters. `web/` is menus, campaign presentation and input. None of them decides a rule.
- `docs/BATTLE-ARCHITECTURE.md` is binding for the 3D battle. `docs/PROVINCE-DEFINITIONS.md` covers the validated campaign content; province IDs stay stable when names change.
- Desktop and WebGPU browser are the targets. Mobile is deferred.
- This is an original work. Use no code, names or assets of the Total War games.

## Checks

- `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`, `cargo test --locked --workspace`, `node --test web-tests/*.test.mjs`.
- `web-wasm` and `web-battle-wasm` are outside the workspace. Build them for `wasm32-unknown-unknown` with their own manifests, as `pages.yml` does.
- Browser: `npm run test:e2e:controls` and `npm run test:e2e:campaign`.
- Changes to battle work follow `docs/TACTICAL-PERFORMANCE.md`. Its work budgets are part of the contract; timings are only advisory.
