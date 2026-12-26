# Medieval roadmap

## Product direction

Medieval should reproduce the *shape* that made the first Medieval: Total War compelling — a turn-based province campaign feeding into battles — without trying to reproduce proprietary assets, source code, data, or presentation.

Campaign is not the application shell. Medieval opens on a simple mode menu so tactical battles can later exist independently as Online Battle, without requiring a campaign save.

The first single-player target remains deliberately compact: a two-faction, six-province campaign that can be finished in roughly 30–60 minutes. Every campaign slice must improve that loop before the campaign expands outward.

The current shipping and acceptance target is desktop. Android/iOS packaging, mobile-specific input, touch-layout acceptance, and mobile performance work are deferred until mobile becomes an explicit product priority. Active CI should not build or validate mobile in the meantime.


## Owner-confirmed strategic intelligence and succession (2026-10-21)

- **Targeted espionage — choice B:** a successful spy mission against an enemy army or garrison may yield a **precise, dated snapshot** of troop counts and composition. Those facts are legitimately observed historical intelligence only: they must not track hidden current movements, silently refresh or confer perpetual fog-of-war visibility. Ordinary one-hop reconnaissance still exposes only approximate strength and troop roles; human and AI must use the same faction-scoped information. See [#137](https://github.com/moritzbrantner/medieval/issues/137) and [#132](https://github.com/moritzbrantner/medieval/issues/132).
- **No-heir ruler death — choice B:** when a ruler dies without a legitimate successor, the faction enters a **recoverable succession crisis**, not automatic painless replacement or immediate defeat. Rival claimants, instability/rebellions and meaningful political choices may determine a successor. The faction remains playable while the crisis resolves; terminal consequences, claimant mechanics and balancing require explicit future definition as their own gameplay slice. See [#119](https://github.com/moritzbrantner/medieval/issues/119) and [#118](https://github.com/moritzbrantner/medieval/issues/118).

The succession crisis is implemented; targeted espionage is approved intent and not implemented yet. Keep core authority and seeded deterministic resolution.

## Turn summary and notifications

Carried over from [#134](https://github.com/moritzbrantner/medieval/issues/134); the work continues in [#155](https://github.com/moritzbrantner/medieval/issues/155).

Owner decisions (2026-10-12):

- **Foreign battles — choice B:** when two other factions fight, a faction receives **one concise battle notification** only if it **observed the battle province at the authoritative result event** through ordinary one-hop scouting. The notification may name the location, both factions, the outcome and the turn. It never discloses exact troops, per-unit counts, casualties or survivors, private battle logs or unrelated orders. Eligibility is fixed when the event occurs, not when a player later reads the summary or scouts the province. Humans and AI use the same faction-scoped projection from `medieval-core`.
- **Diplomatic status — choice A:** every faction can read the current committed war, peace or alliance relation between all factions; unaccepted proposals and confidential terms stay private. Public status does **not** by itself choose an automatic global feed of diplomatic changes; that would need its own decision.

Acceptance recorded in the issue (not a separate owner decision):

- Summarize battles, construction, recruitment, diplomacy, finances, sieges, rebellions, and other meaningful completed events.
- Notifications reference stable campaign entities where possible.
- Group repetitive events to avoid noise.
- Preserve the raw deterministic event/history data separately where useful for debugging.
- The UI prioritizes items that require a player decision.

## Ownership boundaries

- **`medieval-core` owns truth:** campaign state, adjacency, movement legality, economy, recruitment rules, combat resolution, AI decisions, seeded randomness, victory conditions, serialization versions, and future tactical simulation state.
- **Tauri owns platform integration:** application lifecycle, constrained local save-file access, desktop packaging, and later platform integrations. Mobile remains a deferred target rather than part of the active acceptance surface.
- **GitHub Pages is a playable browser surface:** it runs the Rust core and the shared `wgpu` renderer as WebAssembly. Menu and navigation state, accessibility, campaign presentation, and translating gestures into explicit player intents may live in JavaScript. It must not silently reimplement game rules, simulation, or trust decisions.
- **The production desktop renderer is Rust + `wgpu`:** tactical rendering, GPU resource management, batching/instancing, and frame scheduling stay on the Rust side so desktop performance does not depend on the browser.
- **Future real-time battles remain Rust-owned:** unit state, formation rules, morale, pathing, collision/combat outcomes, and deterministic simulation ticks. A renderer may project the simulation but cannot become the authority.
- **RTS controls stay Medieval-local until a second real consumer exists:** camera, selection, control groups, and semantic tactical commands may be shaped for Medieval now. Extract shared gaming primitives only after another project proves which parts are genuinely common.
- **`multiplayer-setup-service` owns rendezvous only:** lobby capabilities, targeted opaque WebRTC signaling, resilience helpers, TURN policy hooks, and optional peer-content coordination. It never owns Medieval gameplay truth or asset authority.

## MVP vertical slices

### 0. Foundation — complete

- Rust workspace with platform-independent `medieval-core`.
- Tauri 2 shell with desktop as the active product target.
- Tiny campaign bootstrap with factions, provinces, armies, and event log.
- First Rust-owned state transition: end turn.
- Minimal campaign UI that only projects Rust state.
- Rust format, Clippy, and test CI.

**Exit:** the app opens, renders the six-province campaign, and ending a turn changes authoritative Rust state.

### 0.5. Main menu and mode shell — complete

- Open Medieval on a small mode chooser instead of directly entering Campaign.
- Campaign loads the Rust-owned campaign only after the player chooses it.
- Add Online Battle as a first-class destination without pretending its network controls are implemented yet.
- Preview the future lobby and verified-asset readiness gate.
- Keep mode/navigation state presentation-owned; no campaign rule migrates into JavaScript.

**Exit:** Campaign and future Online Battle have independent entry points and the existing campaign remains playable through the menu.

### 1. Army movement — complete

- Select one army and request its legal destinations from Rust.
- Rust validates active faction, adjacency, one-move-per-turn state, and pending-battle constraints.
- Friendly movement relocates the army immediately in authoritative Rust state.
- Movement into an enemy-held province creates a Rust-owned pending battle without resolving combat.
- UI highlights only destination IDs returned by Rust and sends explicit move intents back to Rust.
- End turn is rejected while a battle remains pending.

**Exit:** the player can create a conflict by moving an army across a border without moving campaign rules into JavaScript.

### 2. Economy and recruitment — complete

- Provincial income is computed in Rust from controlled territory and paid once at each faction-turn start.
- Turn-start economy processing is idempotent for the same faction/turn pair.
- Small unit roster: levy, spearmen, archers, knights.
- Rust owns recruitment batch sizes, prices, treasury checks, and one-turn completion timing.
- Units unlock from explicit local settlement/barracks state and are recruited from bounded, deterministically replenished province pools (#111).
- Recruitment orders deduct their price immediately and complete when that faction next becomes active.
- Completed recruits reinforce an army in the province or create a deterministic local army when none exists.
- Armies pay core-owned upkeep per unit kind, proportional to current strength, at each owner turn start. The treasury never goes negative: an unpaid share becomes deterministic desertion that can deplete and disband formations (#112).
- Surviving formations in an owned province replenish at most one batch per owner turn up to their recruited establishment, paying gold pro rata; tactical casualties flow into this path (#112).
- `treasury_forecast` projects the player's next owner-turn income, upkeep, desertion, and replenishment before the turn ends (#112).
- `economy_overview` wraps that forecast with per-province income and the paid-for construction and recruitment still in progress; the campaign sidebar's Treasury panel renders it with drill-downs and refreshes after every legal command (#114).
- Province UI displays treasury, queue state, costs, availability, and rejection reasons returned by Rust.

**Exit:** territory generates resources and those resources become military force without duplicating economic rules in JavaScript.

### 3. Deterministic auto-resolve — complete

- A Rust-owned pending battle is resolved only through an explicit `u64` seed.
- The battle kernel derives scores from troop composition and a small fixed defender advantage.
- Rust applies deterministic casualty percentages to attacker and defending armies.
- Attacker victory captures the target province; surviving defenders retreat to the first adjacent friendly province or are destroyed if no retreat exists.
- Every resolution persists a `BattleReport` containing seed, inputs, scores, before/after rosters, casualty rules, outcome, capture, and retreat information.
- The browser only submits the seed and renders the persisted report; no combat arithmetic is duplicated in JavaScript.
- Tests cover deterministic replay, casualty conservation, capture, and the browser ownership boundary.

**Exit:** moving into hostile territory completes a reproducible strategic conquest loop without a tactical renderer.

### 4. Opponent and victory — complete

- Narrow AI that recruits, reinforces, and attacks using the same legal commands as the player.
- AI scoring remains deterministic for a given state/seed.
- Win when all provinces are controlled; lose when no controlled province/army remains.
- New-campaign flow selects player faction.

**Exit:** a complete single-player campaign can be won or lost.

### 5. Save/load and desktop platform acceptance — complete

- Versioned Rust serialization for campaign saves.
- Tauri file persistence with a constrained capability surface.
- Autosave at turn boundaries plus explicit manual save/load.
- Desktop keyboard/mouse acceptance.
- Package smoke tests for Linux, Windows, and macOS.

**Exit:** the campaign MVP is durable enough to play across sessions and package on the supported desktop targets.

## Tactical battle track

A real Online Battle depends on this deterministic battle foundation. It does not depend on the campaign.

The production renderer projects immutable `medieval-core` tactical snapshots through `medieval-renderer` into renderer-owned camera/view metadata and a batched `wgpu` instance stream. The native integration hosts that renderer in a dedicated desktop Tauri window with lazy GPU initialization, bounded main-thread frame scheduling, resize and lost-surface recovery, and explicit cleanup when the application window is destroyed. The native shell keeps a Rust-owned tactical session and reprojects its latest battle/control state before rendering instead of retaining one frozen preview snapshot.

Medieval also has a deliberately local RTS control and desktop-input model in Rust. It owns bounded camera pan/zoom, deterministic replace/add/toggle and box selection, control groups, order-preview state, semantic move/engage/stop operations, viewport-to-world mapping, hit selection, and physical-input interpretation. Multi-unit commands are applied transactionally to a cloned battle first, so any `medieval-core` rejection leaves the authoritative battle unchanged. The browser path on Windows/macOS only forwards ordered physical keyboard/pointer/wheel data through a click-through tactical overlay; Linux feeds the same Rust mapper from the native GTK tactical window. Neither path chooses units, world destinations, or combat semantics outside Rust. These controls are not a shared `game-controls` abstraction yet; extraction waits for a second consumer.

**Approved future simulation direction (2026-10-16, /tech-steer Question 1 B):** hybrid formation-level authority with bounded authoritative local soldier interactions only where tactically consequential. Retain the completed deterministic formation/combat baseline below; [#236](https://github.com/moritzbrantner/medieval/issues/236) owns the first playable core-to-Pages local soldier/casualty slice, while [#98](https://github.com/moritzbrantner/medieval/issues/98) projects animations and [#165](https://github.com/moritzbrantner/medieval/issues/165) limits renderer work. See [battle architecture](BATTLE-ARCHITECTURE.md#hybrid-formation-and-soldier-simulation-owner-decision-2026-10-16). This direction is **not yet implemented**, does not require a global per-soldier rigid-body simulation, and does not reopen already completed aggregate combat slices.

1. **Battle simulation kernel — complete:** flat test battlefield, fixed-step clock, units, formations, movement orders.
2. **Morale and combat — complete:** frontage, fatigue, simultaneous casualties, morale shocks, routs, pursuit.
3. **Production desktop renderer — complete foundation:** Rust + `wgpu` battlefield projection, camera, selection, order previews, GPU batching/instancing, native Tauri window/surface/frame lifecycle, and session-backed snapshot refresh are in place.
4. **Medieval RTS controls and desktop input — complete foundation:** click/Shift/Ctrl selection, drag-box selection, right-click move/engage, wheel and keyboard camera control, stop, control groups, order previews, Escape-close behavior, and fail-closed ordered browser input all converge on the same Rust-local semantic controls.
5. **GitHub Pages battle — complete acceptance foundation:** the browser projects the same authoritative tactical state, uses the shared Rust-local control semantics, and now has release-WASM Playwright acceptance for physical pointer/keyboard/wheel controls.
6. **Terrain and battlefield legality — complete foundation:** deterministic height/cell geometry, forest movement, explicit rivers/ford routing, elevation combat modifiers, and forest ranged protection live in `medieval-core`; renderers only project the core-owned terrain contract.
7. **Procedural soldier animation and terrain contact presentation:** consume pinned `3d-lab` skeletal/procedural animation semantics for two-bone leg IK, foot planting/locking, pelvis correction, slope alignment, and later bounded motion warping. Derive presentation contact points/normals from the **core-owned terrain contract** or domain-neutral geometry kernels where applicable; `medieval-core` remains authoritative for movement, formation, combat, timing, and terrain legality. `physics-engine` is not required for proximity-only rules (see [geometry dependency retirement](physics-engine-integration.md)); reintroduce it only for an accepted physical-simulation feature. **First slice ([#97](https://github.com/moritzbrantner/medieval/issues/97)):** `medieval-renderer::soldier_motion` rigs the packaged part-group meshes as a `three-d-animation` skeleton, samples idle/walk/run/turn/routed clips into a GPU pose palette, derives gait from snapshot orders, and plants soles with pelvis correction and bounded slope alignment against `TacticalTerrain`. Two-bone leg IK waits for kneed character meshes; the current kit has single-segment legs. **Combat states ([#98](https://github.com/moritzbrantner/medieval/issues/98)):** ready/attack/defend stances follow core engagement targets, frontage and attack range; hit and death reactions play only core-reported `RenderSoldierEvent`s, and fallen soldiers are drawn apart from the living formation slots. The palette spans two WebGL2-sized uniform blocks. [#236](https://github.com/moritzbrantner/medieval/issues/236) still has to emit the localized hit/death events.
8. **Sieges — complete foundation:** deterministic walls, gate state, towers, capture-point state, siege deployment, pathing constraints, and Rust/wgpu projection are in place. Browser acceptance currently proves closed-gate routing; open-gate traversal and physical capture progression remain follow-up evidence.
9. **Campaign handoff — complete foundation:** a pending campaign battle opens as a core-owned tactical battle with the exact armies of both sides. Its casualties, retreats, and control changes are applied to the campaign once, with a persisted report.

## Online Battle track

The entry point exists early, but real networking should reuse `multiplayer-setup-service` and only launch once a deterministic tactical kernel can run the same battle on both peers.

See [`ONLINE-BATTLE.md`](ONLINE-BATTLE.md) for the full contract.

1. **Private two-player lobby:** host/join/invite flow through `/lobbies` and `LobbySession`; private participant capabilities never appear in invite links.
2. **Release readiness:** both peers identify a compatible Medieval release/battle protocol and exchange compact ready state.
3. **Verified asset gate:** trusted release manifest, persistent verified cache, optional P2P seeding, multi-source chunk download, and progress based only on verified chunks.
4. **Start gate:** battle cannot start until both peers have the same compatible release and all required battle assets verified.
5. **Battle command transport:** deterministic fixed ticks, compact commands/inputs, sequence validation, and periodic state hashes over direct WebRTC.
6. **Resilience:** reuse signaling reconnect, ICE restart, and TURN fallback; gameplay bandwidth always outranks bulk asset transfer.
7. **Divergence handling:** detect state-hash mismatch and fail/recover explicitly rather than silently drifting.
8. **Competitive authority, later if needed:** friendly peer matches do not claim cheat resistance; add an authoritative game server only if competitive anti-cheat becomes a product requirement.

## Later campaign depth

Buildings, commanders with traits, the faction court, and diplomacy are in place. Add further depth incrementally: more factions and provinces, agents, religion, rebellions, naval transport, historical events, and larger campaign maps.

### Campaign events and one expedition objective

Proposed in [#139](https://github.com/moritzbrantner/medieval/issues/139), not a recorded owner decision; strategic event content is tracked in [#172](https://github.com/moritzbrantner/medieval/issues/172). The aim is campaign variation from explicit content definitions rather than hard-coded historical scripts:

- A data-driven, versioned contract for defining and executing events, with explicit deterministic triggers, choices, effects, and provenance.
- One expedition/crusade-style objective that runs over several turns and uses the existing faction, geography, diplomacy, and army systems.
- The UI renders choices and effects but does not execute arbitrary scripts.
- Validation rejects unknown entity references and unsupported effects.

## V1 release gate

The acceptance boundary for calling Medieval a full v1 game, carried over from [#175](https://github.com/moritzbrantner/medieval/issues/175). [#176](https://github.com/moritzbrantner/medieval/issues/176) tracks the way there and names this as its final gate.

- A new player can install and launch, complete onboarding, start a final campaign, manage economy, buildings, recruitment, diplomacy and characters, fight or auto-resolve field battles and sieges, save and reload, and reach a campaign win or loss.
- Tactical battles use the production Rust/`wgpu` renderer and the authoritative deterministic core.
- Representative historical saves and replays migrate and play correctly.
- Accessibility, settings and input binding flows are functional.
- Large-campaign and battle performance evidence meets documented budgets on representative desktop hardware, or in CI where measurable.
- Linux, Windows and macOS packaging smoke remains healthy.
- Critical product failures have actionable recovery paths.
- Online Battle may ship as an additional mode but is not required to make campaign v1 complete.

## Deferred mobile track

Mobile remains possible because the authoritative core is platform-independent, but it is not part of the active roadmap or acceptance surface. Re-open this track only when mobile becomes a deliberate product priority.

Deferred work includes:

- Android and iOS packaging/distribution.
- Mobile-specific touch and gesture controls.
- Small-screen layout acceptance and accessibility tuning.
- Mobile GPU/performance profiling and power constraints.
- Store-specific release and signing workflows.

Until that track is reactivated, CI should not build Android/iOS packages or require mobile-specific layout/input checks.

## Explicit non-goals for the campaign MVP

- Full Europe/North Africa/Middle East campaign map.
- Thousands of independently simulated soldiers.
- Real-time tactical battles inside campaign slices 1–5.
- Sieges, naval battles, diplomacy, agents, dynasties, religion, or crusades.
- Shipping Online Battle before the deterministic tactical kernel exists.
- Mobile packaging and mobile-specific input/layout acceptance until the deferred mobile track is explicitly reactivated.
- Historical-accuracy content pass beyond a coherent medieval-inspired sandbox.

These are valuable later, but none should delay a small complete strategy loop.
