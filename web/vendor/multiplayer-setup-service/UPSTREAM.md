# multiplayer-setup-service browser source pin

These browser files are copied without modification from `moritzbrantner/multiplayer-setup-service` at commit `556f1aa2ac889acffd5b2b27163fca10f1901793`, the last upstream revision that ships the browser sources as JavaScript (upstream migrated to TypeScript afterwards):

- `lobby-session.js`, `resilient-lobby-session.js` — lobby identity, signaling, WebRTC recovery
- `game-commands.js` — reliable game command channel
- `content-verification.js`, `verified-chunk-store.js`, `persistent-verified-chunk-store.js` — trusted manifest checks and the release-scoped verified cache
- `content-seeder-discovery.js`, `content-peer-pool.js`, `content-upload-budget.js`, `content-chunk-exchange.js`, `content-swarm-downloader.js` — opt-in peer content sharing

The Git blob of every file is asserted in `web-tests/online-battle-readiness.test.mjs`.

Medieval vendors this exact browser foundation because its Tauri CSP keeps scripts self-hosted. Product-specific release compatibility, readiness semantics, battle content selection, and battle authority remain outside these vendored files.

When updating the pin, replace the source files from one exact upstream revision and update the blob assertions. Do not patch the vendored transport or content helpers locally.
