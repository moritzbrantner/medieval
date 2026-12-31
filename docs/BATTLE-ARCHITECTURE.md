# Tactical battle architecture

## Product invariant

Medieval tactical battles are a **3D mass-battle game**. A temporary asset, primitive mesh, or simple material is acceptable while a subsystem is being built; a 2D renderer or screen-space battle model is not an acceptable substitute for the final architecture.

Every tactical slice must therefore be a smaller piece of the final 3D system rather than a parallel prototype that will later be discarded.

## Coordinate contract

`medieval-core` owns deterministic battlefield ground coordinates. They are gameplay coordinates, not presentation coordinates:

- `BattlePoint.x_mm` maps to world X.
- `BattlePoint.y_mm` maps to world Z (battlefield depth).
- World Y is elevation. Its deterministic ground-to-height contract is owned by `medieval-core`; renderers only project it into world geometry.

Pixels, clip-space coordinates, projection matrices, camera state, GPU buffers, and renderer-only transforms must not enter `medieval-core`.

Keeping the current integer ground coordinates is deliberate. A 3D renderer does not require the simulation to adopt floating-point GPU vectors. Authoritative elevation is queried through the deterministic `TacticalTerrain` contract without coupling core truth to presentation types.

## Ownership

### `medieval-core`

Owns battle truth: units, positions on the battlefield, formations, movement, combat, morale, fatigue, routing, deterministic ticks, and the deterministic `TacticalTerrain` elevation/ground-cover contract. Forest movement is the first terrain-owned gameplay modifier; additional terrain effects remain explicit core rules.

The tactical core also owns **gameplay proximity and contact eligibility**. Simple integer-range tests do not require a rigid-body world or `physics-engine`; use reusable `rust-kernels` geometry/spatial algorithms when warranted. See [the approved geometry ownership and dependency retirement](physics-engine-integration.md). Only an independently approved physical-motion/response feature can justify bringing Physics Engine back.

### `medieval-renderer`

Owns the 3D scene projection and GPU work: perspective camera, world-space render snapshots, viewport rays, terrain mesh projection, kit pieces and their layout, soldier instances, selection/order visualization, lighting and shadows, depth, culling/LOD, and `wgpu` resources.

The current terrain profile is core-owned. `medieval-core::TacticalTerrain` owns deterministic height, cell-boundary, and ground-cover queries; `medieval-renderer` is only a projection adapter for geometry and picking. Elevation is still gameplay-neutral, while forest cover now applies one explicit movement-speed rule in core. Combat, morale, and line-of-sight remain independent of terrain.

A render snapshot may copy authoritative metadata needed to draw the battle, but it must not contain precomputed pixel or clip-space positions.

### Platform adapters

`src-tauri` and `web-battle-wasm` own surfaces, physical input adaptation, window/canvas lifecycle, and presentation integration. Both must drive the same Rust battle rules and `medieval-renderer`; neither may implement tactical rules independently.

## Hybrid formation and soldier simulation (owner decision 2026-10-16)

**Approval:** Medieval `/tech-steer` Question 1, **option B: hybrid formation + bounded local soldier state**. This defines the long-term tactical simulation direction, not a claim that per-soldier gameplay authority exists today. The current `TacticalBattle` simulates unit/formation identities and counts; `medieval-renderer` deterministically expands those into individual visible soldier instances. See the first [core-to-Pages acceptance slice #236](https://github.com/moritzbrantner/medieval/issues/236).

### Authority and granularity

- **Formation-level gameplay authority remains primary.** `medieval-core` owns orders, formation geometry/frontage, group movement, facing, morale, fatigue, tactical AI orders, melee/ranged rules, unit and soldier counts, persistent battle/campaign outcomes, and fixed deterministic ticks. No independent soldier command loop or second tactical authority is introduced.
- **Authoritative local soldier state only where tactically consequential.** Active engagements may track bounded, stable local soldier involvement and relative contact/position, hit/withdrawal participation, and casualties. An individual localized outcome must be physically and tactically coherent at its engagement position, but this is **not** an instruction to simulate an entire battlefield of independent soldiers with continuous AI, collision bodies, forces, or pathfinding. Inactive or remote soldiers may remain aggregate-only.
- **Single source of casualty truth.** Local soldier losses and the formation's aggregate strength must reconcile within one deterministic core transition. A casualty is applied **exactly once**; casualty conservation, stable identity/order, zero-strength removal, simultaneous opposing engagements, contact changes, and returning to aggregate-only state must not resurrect or duplicate soldiers. Detailed state can be introduced/retired only through documented deterministic transitions that preserve the authoritative unit totals. Stable individual identity scope and exact data layout are implementation choices for a bounded feature slice, not permission for a permanent world-scale person graph.
- **Geometry is not rigid-body simulation.** Local positioning/contact eligibility uses `medieval-core` gameplay rules and, where useful, domain-neutral `rust-kernels`; [the accepted geometry ownership](physics-engine-integration.md) still applies. Do not reintroduce `physics-engine` merely to give soldiers believable close combat. A distinct, justified physical simulation feature requires a separate decision.
- **Presentation never feeds back.** `BattleRenderSnapshot` projects the accepted formation, local soldier outcome/identity and event state as needed. `medieval-renderer`/`3d-lab` own animation, pose, procedural interpolation, ragdoll cosmetics, instancing, culling and LOD. Visible soldiers may be drawn in large numbers without becoming authoritative simulation entities; render budgets, camera proximity, animations or dropped frames cannot decide whether a soldier engaged or died. JS/desktop adapters only deliver semantic commands and present Rust-owned results.

### Determinism, scale, and adoption

- Preserve current integer/fixed-point and formation-based behavior as the compatibility baseline. Local engagement transitions, casualty mapping, command rejection, save/load/replay and any online battle command/state hashes must be deterministic and version-compatible where the state affects future results. A migration that intentionally changes melee semantics needs its own independently checked gameplay acceptance, not blanket regeneration of old fixtures.
- Retained local work follows **active encounters and their actual neighboring dependencies**, not every visible soldier across the entire battlefield. Measure per-engagement work, storage, aggregate reconciliation, and projection/drawing separately; existing mass-battle scales, stationary units, and adverse cases remain controls. Deterministic run results cannot depend on culling, LOD or graphics performance.
- First deliver one visibly playable, native/browser-proven slice: [#236](https://github.com/moritzbrantner/medieval/issues/236) moves two real formations into contact, resolves local soldier participation and casualties in the authoritative core, projects matching soldier actions/deaths through the existing 3D scene, and proves conservation/replay/whole-battle work. [#98](https://github.com/moritzbrantner/medieval/issues/98) owns reusable hit/rout/death animation, and [#165](https://github.com/moritzbrantner/medieval/issues/165) owns render LOD; neither may simulate combat independently. Formation-level tactical AI [#143](https://github.com/moritzbrantner/medieval/issues/143) continues issuing normal core orders rather than one command per soldier.
- **Alternatives not selected:** A — aggregate-only combat forever (less individual consequence), and C — every soldier fully authoritative in a global independent simulation (unnecessary state/compute/coordination). This decision authorizes a bounded hybrid direction, not a wholesale rewrite or a new simulation engine.

## Rendering and interaction path

```text
TacticalBattle
    ↓
world-space BattleRenderSnapshot
    ↓
BattleScene / terrain / soldier instances
    ↓
Camera3d perspective basis + viewport rays
    ├──→ GpuBattleRenderer (wgpu) → Tauri surface / WebGPU canvas
    └──→ projected selection + ray/terrain order placement
```

There is one production renderer and one camera geometry contract. Do not maintain a long-lived 2D renderer, Three.js battle renderer, browser-only gameplay renderer, or adapter-owned projection formula beside it.

The renderer also draws the country around the bounded battlefield: hills, woods and rocks, and the road, river and walls running on into it. These are decorative geometry, not extended legal terrain, forest collision, extra soldiers or combat evidence. For field battles, the opening `Camera3d::frame_armies` view frames the existing formations more closely; the explicit Fit Camera control still restores the full battlefield overview. Sieges continue to open at full-field fit so their walls and objectives remain visible. Browser and desktop use the same renderer and camera construction.

## Pause, simulation speed and tick scheduling

The browser battle offers four documented simulation speed multipliers: **0.5×**, **1×** (default), **2×** and **4×**. Pause and simulation speed are tick scheduling only. They decide how many fixed `TACTICAL_TICKS_PER_SECOND` ticks run for a span of wall time, never what a tick does. A battle at the same tick has the same simulation truth (units, siege capture state, battle state and outcome) at every speed and while paused.

- `web-battle-wasm` owns the scheduler. JavaScript passes the raw `requestAnimationFrame` timestamp to `battle_sandbox_frame(timestamp)` and selects a speed with `battle_sandbox_set_speed(multiplier)`, which only accepts the documented multipliers. JavaScript does no tick math.
- At speed `s`, each frame adds `elapsed_ms × 20 / 1000 × s` ticks to an accumulator and runs its whole ticks. A frame delta is clamped to 250 ms and the per-frame budget is `ceil(5 × s)` ticks, so one slow frame cannot cause a catch-up spiral.
- Pause runs no ticks. Resuming starts a new frame interval, so the time spent paused is not replayed.
- Ticks run in batches that split at the once-per-second opponent replanning boundary. The opponent replans at the same tick no matter how frames group the ticks (for example 4× with 37.5 ms frames gives three ticks per frame). Combat pulses and siege capture are already keyed to the core tick.
- A terminal outcome stops the scheduler mid-batch and pauses the battle.

Speed and pause are sandbox presentation and scheduling state. They are reported in the sandbox status (`paused`, `speedMultiplier`) but are not part of `TacticalBattle`, campaign results or saves.

## Tactical battle HUD

The browser HUD only renders the Rust sandbox status and forwards input:

- **Battle status** shows the run state, the player and opponent sides (`playerSide` / `opponentSide`: attacker or defender) and, only in a siege, a capture progress bar from `siege.capture.progress` out of `siegeCaptureMaxProgress` (core `SIEGE_CAPTURE_MAX_PROGRESS`). A terminal state with reason `siegeCapture` gets its own text, separate from a defeated force or a withdrawal.
- **Selected units** shows one card per Rust-selected unit with its kind, soldiers, morale, fatigue, ammunition, formation and current order. The order is derived in Rust from core unit state (`order.kind`: `hold`, `move`, `attackMove`, `engage` with `targetUnitId`, `attackGate`, `withdraw`, `rout`, `destroyed` or `escaped`).
- **Control groups** are shared `TacticalControls` state and are reported as `controlGroups`. As on desktop, Ctrl+1–9 assigns the selection, 1–9 recalls a group and Shift+1–9 adds it to the selection. A click means the same on both surfaces: a plain click replaces the selection, Shift adds, Ctrl (Command on a Mac) toggles, and a click on nothing clears the selection only without a modifier. `medieval-controls` owns that rule, unit picking and the right-click order in `pointer.rs`. Digit 0 stays bound to fit camera in the browser. Each group is a focusable button that recalls it. Resetting the battle clears the groups.
- **Presentation density** shows deployment commands first, hides simulation speed and Pause until the battle starts, and puts the longer army roster behind an optional disclosure. This does not change the Rust phase, available commands or faction-scoped data.

## Deployment phase

Supported single-player battles (the browser sandbox at every battlefield location and for every legal muster, a campaign Fight in the browser, and both desktop battle windows) open in the core-owned deployment phase, `TacticalBattleState::Deployment` (`{"phase":"deployment"}` in status and saves). `TacticalBattle::into_deployment` enters it from a freshly built battle and rejects an initial layout that already breaks the placement rule on either side.

- **Frozen clock.** No tick runs before the start: `advance_ticks` is a no-op in deployment and every order except formation edits and Withdraw is refused (`BattleNotStarted`). The schedulers in `web-battle-wasm` and `src-tauri` also drop the wall time spent deploying, so it is not replayed afterwards. JavaScript keeps forwarding raw frame timestamps and never gates the clock itself.
- **Start battle exactly once.** `TacticalBattle::begin_battle` (shared control `startBattle`) leaves deployment once: the deployed layout is the tick-0 layout, the completion rules become active and ticks run at the normal schedule from the next frame. A second start, and any deployment edit after the start, is refused (`DeploymentClosed`) and changes nothing. The browser's Start battle button and the desktop window's Enter key both send `startBattle`; on the start the opponent plans its first orders on the deployed layout.
- **Placement rule (owner decision 2026-10-11, option A).** A formation is legal only if its whole `FormationFootprint` lies inside its own side's deployment zone (edges inclusive) and does not overlap or touch another formation of the same side. The rule is checked by the authoritative core, not the page, for every deployment edit: `deploy_formation` / `deploy_formations` placements (shared control `deploySelected`, and a plain right-click move during deployment), rotation and facing changes (`Rotate`, `Turn`, Q/E), and frontage and formation changes (`Frontage`, Line/Column). A rejected edit fails with `InvalidDeploymentPlacement { unit_id, reason }`, where the reason is `OutsideZone` or `FriendlyOverlap` (zone first when both apply); it changes nothing, and batches are atomic.
- **In-place edits.** During deployment, Rotate/Turn change only the facing, Frontage and Line/Column only the formation, and `MoveAndFace` places the formation instantly with the requested facing. Placement is instant: no destination, no march, no tick.
- **Footprint model.** The footprint is today's axis-aligned file/rank rectangle, independent of facing, so a rotation in place always keeps a legal footprint. A facing-dependent footprint would be checked by the same rule without API changes.
- **Several selected formations.** `deploySelected` with one selected formation places it exactly; with several, they keep their relative anchor offsets and their anchor centroid lands on the target. The resulting layout is validated as a whole, so a group may shift over its own former ground.
- **Withdraw.** Withdraw is allowed during deployment. A side that withdraws before the start refuses battle: every surviving formation escapes at once with full strength, and the battle finishes at tick 0 as a `withdrawal` won by the other side.
- **Terrain and structures.** The owner rule covers zone and friendly overlap only. Construction already requires each anchor to stand on passable ground and off siege structures, and placements keep that requirement (`UnitOnImpassableTerrain` / `UnitOnImpassableSiegeStructure`) after the two rule checks.
- **Enemy placement.** The opponent uses the existing deterministic layouts (the sandbox's fixed opponent list and campaign packing), held to the same rule; player edits never move it. Selectable AI deployment profiles are #143.
- **Starting layouts.** The browser sandbox stacks the muster along x = 16 m: each footprint starts 3 m after the previous one, beginning 8 m from the near edge, which keeps every affordable muster legal at every location. The sandbox opponents stand at x = 83, 84 and 80 m, and the desktop sample at x = 16 m and 84 m.
- **Browser.** The status reports `battleState.phase` and each unit's `footprint` (the core `FormationFootprint`). The page shows a region named Deployment with the Start battle button while deploying, reports Rust rejections in the page alert, and does no zone or footprint maths. Fog (#132 B): during a campaign deployment the unit list does not print exact opponent soldier counts. Redacting the status JSON itself is left to #132.
- **Desktop.** Both desktop battle windows open in deployment through the same shared controls, so a right click places formations there too. The minimal Start control is Enter. A full desktop deployment editor is a follow-up.

## Converged 3D foundations

The original tactical preview assumptions have now been removed or contained at the correct domain boundary:

| Former assumption | Current contract |
| --- | --- |
| Unit render snapshots contained `clip_center` / `clip_half_extent` | Render snapshots contain only world-space soldier geometry and authoritative render metadata. |
| One rectangle represented an entire formation | Formations expand deterministically into instanced individual soldier geometry. |
| Tactical render pass had no depth target | The production 3D renderer always owns a depth attachment. |
| Shader received already-projected 2D positions | WGSL receives world geometry plus the renderer-owned perspective camera basis. |
| `Camera2d` existed in shared controls | Removed. Semantic controls own a `Camera3d` directly. |
| Browser used adapter-local affine projection/inverse math | Removed. Visible-unit picking uses `Camera3d::project_world_point`; orders use `ground_point_from_viewport`. |
| Native input used affine viewport conversion and ground-distance hit radii | Removed. Native drag selection uses projected visible anchors and a click uses the same formation picking as the browser; orders use the same viewport-ray terrain intersection. |
| Flat renderer ground had no elevation source | Replaced by the core-owned deterministic `TacticalTerrain::HeightFoundationV1` profile. wgpu geometry, unit elevation, camera targeting, viewport picking, and forest projection stand on one drawn surface made of it; forest cover now also feeds an explicit core movement modifier. |
| `BattlePoint` has two ground axes | Kept. It is deterministic ground-domain state, not a 2D rendering commitment. |

## Perspective camera contract

`Camera3d` owns the geometry used by both rendering and interaction:

- target position in battlefield ground coordinates, with world-Y taken from the active renderer terrain surface;
- camera distance;
- yaw and pitch;
- vertical field of view;
- near/far planes;
- world-to-screen projection;
- viewport-ray construction;
- ray-to-terrain intersection for order placement.

The GPU uniform is derived from that same camera basis. Platform adapters may provide physical coordinates and semantic pan/zoom intents, but they must not reproduce projection equations.

Zoom is a camera dolly operation, not a scalar applied to clip-space geometry. Pan moves the ground target. Unit hit testing is screen-space against the same projected world anchors used by the visible scene.

## Terrain height foundation

The first terrain slice is intentionally narrow and final-shape compatible:

1. `medieval-core::TacticalTerrain::HeightFoundationV1` owns the deterministic 8×8 elevation and cell-boundary contract.
2. `medieval-renderer` makes one drawn surface of those cells, `Ground`: a cell has its core height around its middle and eases into its neighbour's across their border, and river cells get a bed and banks. It is presentation only. Rules ask `TacticalTerrain`, never `Ground`.
3. The terrain mesh, soldiers, interaction anchors, marks and buildings all stand on `Ground`.
4. `Camera3d` looks at the elevated terrain target and intersects viewport rays against that same surface, so an order lands where the player sees the pointer touch the land.
5. Browser and native adapters remain unchanged; neither learns terrain math or projection math.

Terrain picking walks the ray to the drawn surface and then halves the last step until it is exact. It uses a 1 mm tolerance only at the battlefield's edges, so projected battlefield-edge points do not disappear through floating-point roundoff.

Deployment legality is also core-owned. `medieval-core` deterministically defines the attacker and defender back-third deployment zones and `TacticalBattle::deploy` rejects initial units outside their side's zone; the [deployment phase](#deployment-phase) then holds whole formation footprints to those zones. Renderers consume those exact zones and may visualize their inner boundaries, but they do not decide legal setup positions. Arbitrary `TacticalBattle::new` construction remains available for deterministic mid-battle fixtures and replay/state reconstruction where deployment-phase validation is not applicable.

Forest cover is the first tactical terrain modifier. `ForestMovementV2` owns six deterministic forest cells. A unit that starts a simulation tick in a forest cell receives half of its normal movement budget for that tick, rounded up; the same rule is applied to normal, pursuit, and routed movement. `TacticalBattle` serializes the terrain profile so replay semantics stay explicit, while legacy battle documents that predate the field default to `HeightFoundationV1`, which remains height-only. The renderer plants trees in the exact forest cells (see Plants), but those trees do not own collision or movement rules. Forests currently do not modify combat, morale, line-of-sight, or deployment legality, and elevation itself remains gameplay-neutral.

## Next vertical slices

The next work should deepen the same architecture rather than add another compatibility layer:

1. Add rivers as the next core-owned terrain feature, with crossing legality/effects defined before renderer decoration.
2. Derive chokepoints from explicit movement/pathing legality rather than renderer geometry.
3. Add explicit orbit/rotation input using the existing yaw/pitch camera state.
4. Add formation facing so soldier geometry and movement direction can become meaningful in 3D.
5. Soldiers and scenery have asset-tooling-backed meshes and animation with instancing and levels of detail ([Battle art](#battle-art)).

Terrain height and forest cover are authoritative through the explicit deterministic `TacticalTerrain` interface. Hills remain gameplay-neutral; any future hill, river, combat, or line-of-sight effects must land as separate core rules rather than renderer behavior.

## Acceptance rules

A tactical rendering change is structurally acceptable only when:

- authoritative game state remains in `medieval-core`;
- render snapshots are world-space and renderer-owned;
- browser and desktop consume the same Rust renderer and semantic commands;
- browser controls have end-to-end acceptance that drives real pointer/keyboard events through JavaScript, WASM, and Rust-owned control/battle state without calling control commands directly from the test;
- GPU projection, unit picking, and order placement derive from the same camera geometry;
- no player command depends on a visual approximation that disagrees with the camera;
- depth and 3D geometry are first-class, not optional demo modes;
- terrain generation/query semantics live in `medieval-core`; the renderer may own only projection/picking geometry and must not duplicate the deterministic terrain algorithm;
- terrain/presentation concerns do not leak floating-point GPU types into deterministic core state.
## Campaign battle results

`TacticalBattle::campaign_result()` produces the versioned `TacticalBattleResult`
only after a campaign-seeded battle finishes. New seeds retain canonical rosters
for each source army. Tactical units retain that army ID and their initial
strength, including every chunk of a large roster, so survivors and losses are
attributed directly to the army that supplied them. Results retain the seed,
terminal winner/reason/tick, per-army and per-kind counts, and a settlement capture
when the siege objective ends the battle. Applying those results to campaign
state remains a separate core operation.

Every count conserves `initial = survivors + casualties`. Routed and escaped
counts are subsets of survivors and can overlap; pursuit casualties are a subset
of total casualties. `validate`, `from_json`, and `to_json` reject unsupported
result versions, inconsistent source rosters, and nonconserving counts. Generation
also checks that deployed initial strength matches every source roster.

Older seeds and battle records remain loadable. Newly deploying an older seed
with one source army can attach exact provenance. Aggregated older seeds with
multiple sources, and older battle records without unit provenance, cannot
produce a campaign result: the core returns `MissingArmyProvenance` rather than
inventing a division of losses. These compatibility paths preserve old battles'
composition and replay semantics.

## Campaign casualty reconciliation

`CampaignState::reconcile_tactical_casualties` checks the completed result against
its pending battle, current turn, target battlefield profile, factions, army
identities, and original per-kind rosters before committing any change. It applies
exact survivor counts to each source army and removes only destroyed sources.
The result is retained as `pending_tactical_result`; the matching pending battle
stays blocked until the strategic capture/retreat operation finishes it.

An identical retry validates the recorded projection and changes nothing.
Conflicting results, source changes, or drift after reconciliation fail before
mutation. Autoresolve and new tactical deployment reject an already reconciled
pending battle, so another casualty calculation cannot replace its outcome.
Campaign saves validate this intermediate phase, including a destroyed attacker,
and historical saves without the optional result retain their existing behavior.

Campaign saves containing these semantics use schema version 2. The reader accepts
version 1 only for unreconciled historical state and upgrades it before the next
write. A version-1 document claiming reconciled casualties is rejected. Older
readers therefore reject a version-2 save instead of ignoring the recorded result
and autoresolving an already-reduced army again.

## Strategic tactical outcomes

`CampaignState::apply_tactical_battle_result` commits casualty reconciliation and
strategic consequences atomically. Field battles and sieges on the versioned
fortification profiles (see `docs/PROVINCE-DEFINITIONS.md`) follow the existing
campaign rule: an attacker victory captures
the target province and moves its surviving attacking army there. Capture cancels
the former owner's recruitment in that province. Losing survivors retreat to a
friendly neighbor of the battle province, preferring the attacker's entry province
when legal and otherwise choosing the lowest stable province ID. This choice is
independent of province, army, and adjacency storage order.

A force with no friendly retreat destination surrenders and is removed. Its exact
survivor roster is recorded separately from tactical casualties, preserving the
accounting boundary between battlefield losses and strategic surrender. A draw
preserves ownership, returns surviving attackers through the same legality check,
and leaves defending survivors in their province.

The matching pending battle and intermediate result clear once. A persisted
`TacticalCampaignReport` retains the tactical result, capture, retreats, surrender
rosters, and campaign winner queried after all consequences. An identical replay
returns that report without applying casualties, moving armies, or adding another
report/log entry. Historical report validation does not depend on armies still
existing in later turns. Tactical outcomes are written only in save schema 2.

## Pending battle durability

Campaign save schema 2 preserves the pre-battle boundary through pending battle
identity, campaign army rosters and province battlefield context. Loading rebuilds
exactly the same source-aware tactical seed; schema 1 pending saves migrate to 2.
Save validation rejects illegal hostile-movement provenance, incompatible staged
results and future completed reports before replacing the live session.

Hostile movement persists its pending candidate before making it live. Fight and
Auto-resolve persist their completed campaign candidate through the same save
boundary. Browser storage failures restore the previous Rust save; desktop writes
complete before committing the candidate session. Leaving an unfinished tactical
session keeps the pre-battle save, so loading offers either choice again. This
boundary intentionally does not serialize a running renderer or mid-battle state.

## Versioned troop stats

`UnitCombatProfile` records a `UnitStatsVersion` and authoritative troop kind.
`unitStatsV1` defines integer attack, defense, armor and formation-resistance
factors with a 1,000 base, initial morale, movement in millimeters per tick,
charge impact, and optional missile damage/range/ammunition. Levy, spearmen,
archers and knights each have an explicit core-owned entry. Missile ammunition
counts volleys; charge impact, ammunition and formation resistance reserve the
vocabulary for their later stateful mechanics rather than adding passive charges
or ammunition depletion in this foundation.

New campaign deployment selects V1. Initialization applies its morale, movement
and attack range. Simultaneous casualty resolution composes existing frontage,
fatigue, morale and terrain with attack divided by defense plus armor; ranged
resistance uses base defense 1,000 plus armor. All scaling uses deterministic
integer arithmetic and the existing minimum casualty rule.

Tactical units serialize their profile. Historical records missing it retain
legacy behavior, including their explicit movement/range and optional kind
metadata. Unknown profile versions fail deserialization. The profile owns the
kind when present. Browser status and render snapshots project core stat values
without maintaining another stat table or computing combat in presentation code.

V1 ranged damage retains thousandths through the casualty divisor, then carries
fractional damage per attacker/target pair across combat pulses. This makes armor
observable in the default ten-file formations without rounding every shot up to
one casualty. The carry is bounded below 1,000 and serialized for replay. Historical
combat without stat profiles keeps its existing minimum-one-casualty behavior.


Formation facing is an optional canonical integer direction owned by the core.
New campaign units and newly built sandbox formations face their opposing side;
historical records without facing retain their previous contact behavior. Actual
formed movement updates facing, and a typed rotation order changes it explicitly.
The core classifies incoming contact using integer dot and cross products: the
front and rear include their 45-degree boundaries; intervening directions are
flanks. Melee contact receives a bounded flank or rear advantage scaled by the
defender's formation resistance, capped at a 75% bonus. Ranged damage is unchanged.
Renderer gold markers project that core direction; browser status projects the
core contact arc without calculating gameplay angles.

## Directional troop matchups

Explicit V1 profiles compose troop interactions with the existing integer melee
pipeline, after morale, fatigue, terrain, frontage, armor and contact direction.
Spearmen facing cavalry in their front arc deal 1,750/1,000 of their normal melee
impact; cavalry attacking a spearman front deals 600/1,000. Knights attacking levy
or archers from a flank or rear deal another 1,250/1,000, composed with the bounded
contact bonus. Facing boundaries use the same core classifier as other contact.
These are formation interactions, independent of faction, IDs and storage order;
kind metadata without a combat profile cannot activate them. Historical missing
facing receives neutral matchup factors. Missile damage continues to compose the
core armor divisor with terrain cover, including fractional volley carry. Charge
momentum remains a separate subsequent mechanic rather than a passive matchup.

Profiled melee preserves thousandths through all factors and carries the remaining
fraction per attacker/defender pair, bounded below 1,000 and serialized. Thus
frontal spear resistance also matters at the default ten-file campaign frontage
instead of every weak contact being rounded up to one casualty. Historical combat
without profiles retains that minimum-casualty rule.

## Cavalry charge transitions

New profiled knights begin `ready`. Engaging a formed enemy advances through
`approaching` to `charging` after 4,000 mm of uninterrupted movement on open ground,
with the target in the facing front cone and no pathing detour or intercepting
formation. Run-up uses integer displacement, conservatively taking the larger
coordinate change for diagonal travel, and saturates at the threshold.

Arrival records `contact` momentum. Only a full run-up adds the profile's bounded
charge impact to that engagement target's next simultaneous melee pulse. Frontal
profiled spearmen suppress the added impact while retaining the normal matchup
counter. Short approaches receive no charge bonus. The pulse consumes contact and
starts 40 ticks of `recovering`; stopping, turning, changing formation or target,
cover, detours and interception interrupt momentum. Repeating the same engagement
order does not restart momentum or recovery. Core serialization and browser status
retain charge state; historical records lacking it do not acquire charge bonuses.

## Cavalry presentation

Core `Knights` are the only cavalry classification the renderer reads. They are drawn as
horsemen ([Soldiers](#soldiers)): rider and horse are one figure on one skeleton. The horse
walks, trots, canters or gallops by the speed the unit really has, and the lances go down while
core has the unit approach or charge. Horsemen stand wider apart than core's slots for men on
foot, about the same middle and as wide for their depth; charge truth stays in core.

## Siege gate assault

A siege gate has core-owned integrity (`SiegeBattleState::gate_integrity`,
serialized as `gateIntegrity`) out of `SIEGE_GATE_MAX_INTEGRITY` (1,000, the
same thousandths scale as capture progress). Sieges recorded without the field
load with an intact gate; a gate recorded as destroyed loads with zero.

`TacticalBattle::issue_gate_attack_order(unit_id)` is the semantic attack-gate
order. It is legal only for a formed attacker unit while the gate is closed; a
defender, an open or destroyed gate, a field battle and a finished battle are
rejected without changing the battle. Like an engagement order the unit
approaches from any distance, to the gate's center line just outside the gate on
its own side of the wall, and holds within reach
(`COMBAT_CONTACT_DISTANCE_MM` of the gate footprint). A move, engagement,
withdrawal, rout or destruction replaces the order. A unit pressed against the
gate under any other order never damages it.

On each combat pulse every formed attacker unit holding the order within reach
deals its profile's gate damage: 100 for a palisade (one unit breaches it in
10 s) and 50 for stone walls (20 s). Like capture it counts units, not soldiers.
Integrity only falls, and on the pulse it reaches zero the gate becomes
`SiegeGateState::Destroyed`, which is traversable through the existing siege
pathing contract (`is_passable_at`, `movement_waypoint`); every gate-attack
order then ends. The opponent planner gives an attacking unit whose nearest
enemy is behind a closed gate the same order; defenders never target their own
gate. The renderer keeps projecting `gate_traversable`, and the HUD shows the
order as `attackGate`.

## Siege walls and towers

Walls are core-owned barriers for movement and melee. A wall position is never
a legal destination and formed units on opposite sides of the wall line do not
fight in melee or pursue through it, even across the 1 m palisade (thinner than
`COMBAT_CONTACT_DISTANCE_MM`) (`SiegeBattleState::wall_separates`). They meet
only where the line between them crosses the wall line inside an open or
destroyed gate or a placed ladder cell (see "Siege ladders"); a closed gate
separates them too and is attacked through the gate assault order instead. A melee unit
whose engagement target stands across a wall keeps following the siege path
toward the gate instead of holding against the wall. Missiles still fly over
walls, and an archer pressed against the wall is not in melee contact, so it
keeps firing.

A siege tower is *staffed* while at least one formed defender unit stands inside
its footprint circle, the same position count the capture point uses; attackers
never staff it. On each authoritative combat pulse a staffed tower fires one
volley at the nearest formed attacker unit within `SiegeProfile::tower_range_mm`
of the tower center (ties broken by unit id). The volley uses the stat-profile
ranged rule with the tower as the shooter: the profile's volley frontage at
base missile damage, elevation from the tower to the target, the target's
ground cover and the target's armor, with fractional damage carried per tower
and target (`towerDamageCredit`, omitted while empty, so older saves load
unchanged). Losses are capped per tower per pulse, flow through the normal
casualty, morale and rout application, never hit defenders, and never spend the
staffing unit's ammunition or fatigue it.

| Profile | Range | Volley frontage | Cap per pulse |
| --- | --- | --- | --- |
| `PalisadeV1` | 20 m | 12 slots (≈1 unarmored soldier per pulse) | 2 |
| `StoneWallsV1` | 30 m | 24 slots (≈2 unarmored soldiers per pulse) | 3 |

For comparison, a 10-file V1 archer line fires 10 slots up to 25 m. Tower
activity is derived from authoritative unit state, so it needs no stored state:
`TacticalBattle::siege_tower_activity()` returns one `SiegeTowerActivity`
(`staffed`, `target_unit_id`) per layout tower, or `None` outside a siege. The
renderer copies `staffed` into `RenderSiegeTower::active`; presentation never
reads the tower range or casualty rules.

## Siege ladders

Scaling ladders are the one wall-access mechanic (#125). They are not an
engine entity: every formed attacker foot unit carries one ladder per battle;
mounted `Knights` and defenders never place or climb ladders
(`TacticalUnit::can_use_ladders`).

`TacticalBattle::issue_ladder_order(unit_id, at)` is legal only in a running
siege, for an eligible formed unit that has not placed its ladder, with `at`
inside a wall segment (never the gate, open ground or outside the battlefield)
and the ladder foot on the unit's side passable. Like the gate-attack order the
unit approaches from any distance to that foot and a move, engagement, gate
attack, withdrawal, rout or destruction replaces the order. Rejected orders
(`LadderUnavailable`, `InvalidLadderPosition` and the shared errors) change
nothing. The ladder exists from the tick the unit stands on the foot; it is
never destroyed or removed.

A ladder opens one cell (`SiegeLadder::area`): the full wall thickness across
and 3 m along the wall centered on `at` (`SIEGE_LADDER_HALF_SPAN_MM`, capped at
a quarter of the gate span so it stays narrower than the gate), shifted to stay
inside its wall segment. Only units that can use ladders stand in it; it is
still never a move destination, and a destination on a ladder is approached at
its foot. While the gate is not traversable, an eligible unit whose path
crosses the wall routes to the nearer foot of the nearest ladder (ties by
placement order), steps onto the ladder edge, crosses the wall thickness at
`thickness / SiegeProfile::ladder_climb_ticks()` mm per tick (at least 1) and
continues from the far foot. Climbing is position-only state, so a save made
mid-climb continues exactly.

| Profile | `ladder_climb_ticks` | Wall thickness (100 m field) | Ticks on the ladder |
| --- | --- | --- | --- |
| `PalisadeV1` | 60 (3 s) | 1 m | 63 |
| `StoneWallsV1` | 100 (5 s) | 2 m | 101 |

A walking V1 foot unit crosses the same thickness in about a second. The climb
takes at least `ladder_climb_ticks` whenever the wall is at least that many
millimetres thick (every V1 profile on a battlefield 10 m wide or more).

Defenders contest a ladder in two ways. Melee is allowed where the line
between two units crosses the wall line inside a ladder cell (exact rational
comparison, independent of argument order); the wall elsewhere still
separates. A formed defender within `COMBAT_CONTACT_DISTANCE_MM` of the inner
(east) foot *holds* the ladder: climbers stop at the top edge of the wall and
no attacker leaves the ladder onto the defenders' side until the top is clear.
Holding is derived from the unit state at the start of each movement phase, so
it needs no stored state. `TacticalBattle::siege_ladders()` returns the
`SiegeLadder` read model (`area`, `held_by_defender`) in placement order, or
`None` outside a siege. Placed ladders serialize as `siegeLadders` and a pending
order as the unit's `ladderOrder`, both omitted while empty, so battles without
ladders keep the exact pre-ladder document. Presentation never reads the climb
time rule; `RenderSiegeSnapshot::ladders` copies each placed ladder's area and the
renderer leans ladders there. Opponent-AI ladder use (#128) is a follow-up, and
withdrawal still needs a traversable gate.

## Siege engines

Siege depth 5 (#126) adds a battering ram and one ranged engine, a catapult
(`SiegeEngineKind::{BatteringRam, Catapult}`). Like ladders, engines are not
free entities: each is crewed by one existing attacker unit, stands wherever
its crew stands, moves only with the crew's ordinary movement and is used only
through orders issued to the crew.

**Availability is explicit.** Only
`TacticalBattle::deploy_siege_with_engines(battlefield, units, location,
profile, Vec<SiegeEngineSetup>)` assigns engines. A crew must be a formed
attacker foot unit (never a defender or mounted `Knights`) and one unit crews
at most one engine; an unknown crew is `UnitNotFound` and every other invalid
setup is `SiegeEngineUnavailable(crew)`. An empty setup is exactly
`deploy_siege_with_profile`, and every other construction path (sandbox
`deploy_siege*`, campaign seeds) has no engines. Choosing equipment in the
browser or sandbox UI is a follow-up. Engine crews do not climb ladders
(`LadderUnavailable`, and they never route over placed ladders).

**Battering ram.** `issue_ram_order(unit)` is the gate-attack order for the
formed crew of a ram (`SiegeEngineUnavailable` for any other unit, then the
usual gate-attack legality: closed gate, attacker, running battle). The crew
approaches from any distance and on every combat pulse within
`SIEGE_GATE_ATTACK_DISTANCE_MM` deals `SiegeProfile::ram_damage_per_pulse`
instead of the unit gate damage; a ram crew under a plain gate-attack order
also brings its ram. The order ends with the gate, a move or engagement order,
rout or destruction, exactly like a gate assault.

**Catapult.** `issue_siege_engine_fire_order(unit, SiegeEngineTarget)` holds
the crew in place and fires at the closed gate (aimed at its center) or a
formed enemy unit. It is legal only for the formed crew of a catapult with
stones left (`SiegeEngineUnavailable` otherwise), against a closed gate
(`SiegeGateNotClosed`) or a formed enemy (`UnitNotFound`,
`InvalidSiegeEngineTarget`), within
`CATAPULT_MIN_RANGE_MM..=CATAPULT_MAX_RANGE_MM` of the crew (Euclidean,
inclusive; `SiegeEngineTargetOutOfRange`). Walls never block the indirect
shot. On each combat pulse a formed crew first reloads one pulse; a loaded
catapult then fires if its order is still valid and the target in range, spends
one stone, records `last_shot_tick` and waits exactly `CATAPULT_RELOAD_PULSES`
pulses. Engines start loaded, so the first shot lands on the first pulse after
the order. A gate hit removes exactly `SiegeProfile::catapult_gate_damage_per_shot`
(gate and ram damage of one pulse add up; the gate is destroyed on the pulse
integrity reaches zero). A unit hit reuses the tower volley rule with the crew
as shooter (`CATAPULT_SHOT_FRONTAGE` = 60 frontage slots, elevation, ground
cover and armor, `RANGED_CASUALTY_DIVISOR`), removes at least one soldier and
joins the pulse's shared casualty and morale resolution. A move, engagement,
gate-attack or ladder order, rout, withdrawal or destruction of the crew, a gate
that is no longer closed or a target that is no longer formed ends the fire
order; an empty catapult neither fires nor accepts orders. Rejected orders
change nothing.

| Rule | `PalisadeV1` | `StoneWallsV1` |
| --- | --- | --- |
| Unit `gate_damage_per_pulse` | 100 (10 pulses) | 50 (20 pulses) |
| `ram_damage_per_pulse` | 250 (4 pulses) | 125 (8 pulses) |
| `catapult_gate_damage_per_shot` | 200 (5 stones) | 100 (10 stones) |

| Catapult constant | Value |
| --- | --- |
| `CATAPULT_MIN_RANGE_MM` | 30 000 (30 m) |
| `CATAPULT_MAX_RANGE_MM` | 150 000 (150 m, beyond tower and archer reach) |
| `CATAPULT_RELOAD_PULSES` | 5 (5 s between shots) |
| `CATAPULT_AMMUNITION` | 12 stones (enough for either gate) |
| Unit hit on an unarmored target | 5 soldiers |

A ram is the fast close breach that exposes its crew at the gate; the catapult
is the slow stand-off option (a stone gate in 46 s from out of tower range).

**Read model and persistence.** `TacticalBattle::siege_engines()` returns
`SiegeEngineStatus { kind, crew_unit_id, position, ammunition (None for a ram),
pulses_until_loaded, last_shot_tick }` in setup order, or `None` outside a
siege. Engine state serializes as `siegeEngines` and a pending fire order as
the unit's `siegeEngineFire`, both omitted while empty, so battles without
engines keep the exact pre-engine document; a save made mid-reload continues
identically. Loading clamps stones and reload to the rule bounds and drops
engines from field battles. The renderer copies the read model into
`BattleRenderSnapshot::siege_engines` (`RenderSiegeEngine { kind, position,
ammunition, last_shot_tick }`) and draws the ram, whose beam swings while it stands
at a closed gate, and a trebuchet for the catapult, whose arm throws at
`last_shot_tick` and is wound down before the next shot; presentation never reads the
range, reload, ammunition or damage rules. Tower integrity, engine destruction
by enemy fire, opponent-AI engine use and the browser setup UI are out of scope.

## Staged siege objectives

Siege depth 6 (#127) lets one siege hold several capture points. Every siege
profile owns an ordered list of capture objectives, outer to inner, and
`TacticalBattle::siege_objectives()` returns it as `SiegeObjectiveStatus {
center, radius_mm, progress, capturing_side, captured_by, unlocked }`, or
`None` outside a siege. Like the tower, ladder and engine read models it is
derived from core state; presentation only projects it.

**Profiles.** `PalisadeV1` and `StoneWallsV1` are single-point profiles: one
objective, always unlocked, equal to `layout.capture_point` with the `capture`
state. Their layout and save documents and their capture timeline are exactly
the pre-#127 ones (the new fields below are omitted for them), so older saves
load and resume unchanged. Profiles are never changed in place, so the
multi-objective layout is a new profile, `SiegeProfile::StagedKeepV1`
(serialized `stagedKeepV1`): the `StoneWallsV1` wall, gate, towers and rules
with three objectives on the defender side at 62 %, 76 % and 90 % of the
battlefield width on the center line (outer bailey, inner bailey, keep), each
with the usual radius (a twentieth of the shorter side). The geometry
serializes as `layout.stagedObjectives` and the per-objective state as
`objectiveCaptures`.

**Rules.**

- *Ordered unlock.* Only the first objective starts unlocked. A later
  objective unlocks when the attacker captures the objective before it; until
  then it accrues nothing for either side. Only attacker captures unlock: a
  defender who captures (or holds) an earlier objective never unlocks the next
  one. Because a captured objective stays captured, a defender capture of an
  earlier objective closes the capture path for good, and the battle is then
  decided by rout or withdrawal.
- *Per-objective capture is the existing rule.* Once per combat pulse, formed
  units of exactly one side inside the active objective (the first one the
  attacker has not captured) gain `SIEGE_CAPTURE_PROGRESS_PER_PULSE` for that
  side, restarting from zero when the holding side changes. A contested
  objective (formed units of both sides inside) is left exactly unchanged, so
  contested capture fails closed. A captured objective stays captured, even
  when the enemy reoccupies it.
- *Victory only from the final objective.* Capturing an earlier objective
  never finishes the battle. A started battle finishes with
  `TacticalFinishReason::SiegeCapture` on the pulse the final objective is
  captured, won by its captor. With one objective this is exactly the
  single-point rule.

**Legacy fields.** For `StagedKeepV1`, `layout.capturePoint` is the final
objective (the keep, which decides the battle), and `capture` mirrors the
active objective: the first one the attacker has not captured, or the final
one once all have fallen. `SiegeBattleState::active_objective()` returns that
objective; the renderer projects it as `RenderSiegeSnapshot::capture` and every
objective, in core order, as `RenderSiegeSnapshot::objectives` (a read-only,
iterable and indexable `RenderSiegeObjectives` of `RenderSiegeCapture`, each
with `unlocked`), drawing one marker per objective. Victory and
settlement-capture provenance read the final objective
(`final_objective_captured_by`), never the mirror.

**Presentation.** The sandbox status carries `siegeObjectives` straight from
`siege_objectives()`, and the battle HUD lists them in `#siege-objectives`
(locked, open, capturing with progress, or captured by a side) when a siege has
more than one objective. Presentation never reads the capture rate, contention
or unlock rules.

**Offering.** `StagedKeepV1` is not in `SiegeProfile::ALL` and no campaign
fortification level maps to it (`for_fortification_level` still returns only
palisade or stone walls), so sandbox and campaign offerings are unchanged; it is
reachable through `deploy_siege_with_profile` and saved battles. Mapping a
campaign fortification level to it, a browser profile selector with a
Playwright journey, and opponent-AI objective planning are follow-ups.

**Decisions on the points #127 left open.**

- *Geometry and count:* three objectives (outer bailey, inner bailey, keep)
  at 62 %, 76 % and 90 % of the width on the center line, behind the
  `StoneWallsV1` wall; every other siege rule (gate, towers, ladders, ram,
  catapult) is the stone-wall one.
- *Defender captures:* only attacker captures unlock; a defender capture of an
  earlier objective is permanent and keeps every later objective locked, and
  it never finishes the battle.
- *Legacy fields:* `capturePoint` is the keep, `capture` mirrors the active
  objective; neither decides victory for a staged profile.
- *Opponent AI:* unchanged; it does not plan around objectives yet.
- *Campaign mapping:* none; fortification levels still map to palisade and
  stone walls only.
- *`SiegeProfile::ALL`:* `StagedKeepV1` is not in it.
- *Browser selector and Playwright journey:* not added; the HUD list appears
  only for a siege with more than one objective, so current journeys are
  unchanged.

## Finite missile ammunition

New V1 missile formations initialize the core profile's volley budget (30 for
archers). An authoritative combat pulse spends exactly one volley only when the
formed unit fires at a valid formed enemy in range and is not in melee. Fractional
damage still consumes its volley; selection, orders, paused frames, invalid targets,
out-of-range movement and melee do not. Zero ammunition suppresses ranged firing
and reduces engagement stopping distance to melee range, so exhausted archers can
close and fight with their existing melee stats. Ammunition cannot underflow.

Remaining ammunition serializes with the tactical unit and replay. Historical
records lacking it retain previous unlimited firing, including legacy sandbox
fixtures. Render snapshots and browser status project remaining volleys; the unit
row displays the count or exhaustion without deciding firing eligibility.

Played source-aware results aggregate initial and remaining volleys per source
army and troop kind, including chunked formations. Validation checks the canonical
profile budget and remaining <= initial. Result/save records without the optional
resource field remain readable. Campaign boundary saves preserve recorded tactical
ammunition; recruitment and future battle deployment initialize a fresh tactical
budget rather than treating arrows as a strategic campaign inventory.

### Precise formation orders

`FormationOrder` is a core-owned, serializable semantic command. Rotation halts
travel and engagement; quarter turns use exact integer facing vectors. A
move-and-face order turns along its actual travel direction, then applies the
requested facing on arrival. Omitting that facing preserves the facing held when
the order was issued. The queued arrival facing survives serialization and is
cleared by a replacement movement, engagement, withdrawal, or routing order.

Requested frontage resolves to a line with whole one-metre files, rounded down
and capped at the surviving soldier count. Widths below one metre are rejected.
The existing formation footprint must fit the battlefield and avoid impassable
terrain, siege walls, and a closed gate at the current and requested positions.
Facing determines combat arcs and the gold direction markers; footprint geometry
uses the existing file/rank axes. Every multi-unit command is validated on a core
candidate and committed atomically. Browser and native adapters submit these
commands through shared tactical controls: Q/E turns, Shift + right-click moves
with the current facing on arrival, and the frontage request supplies a width.

### Battle art

The soldiers are this repository's own kit ([`kits/`](../kits/README.md)); the land and the castle come from
releases that other games use too, of [kit-nature](https://github.com/moenarch-games/kit-nature) and
[kit-places](https://github.com/moenarch-games/kit-places). The renderer keeps its own pipelines and reads the kits itself (`art.rs`: a plain tar of glTF
scenes with KTX2 textures), instead of moving onto `render-engine` like the owner's other games:

- this document gives `medieval-renderer` the battle's GPU work, and the browser acceptance plays it on a
  software WebGPU adapter, where the page draws a frame in a quarter of a second and `render-engine` needs
  a second or more;
- a mass battle needs one thing above all, many cheap posed soldiers in few draws, and the renderer's
  instancing with a table of baked poses does that;
- the readers are 700 lines, and the browser build stays at 1.2 MB compressed.

Each shared kit is pinned on one numbered build in `assets/kits/<release>.pin.json`, and
`scripts/fetch-kits.sh` fetches them into `target/kits/`. `scripts/battle-kits.json` lists the scenes of each
pack, and `node scripts/stage-battle-kits.mjs` writes `web/battle-kits/<pack>.tar`, without the
largest texture level: the camera never comes close enough to show it. A kit that was published anew
arrives as a pull request of Renovate that moves its pin, and CI builds the game with it.

| Pack (`ArtPack`) | Holds | Size | Loaded |
| --- | --- | ---: | --- |
| `field` | ground scans, trees, pines, bushes, rocks | 4.6 MB | with the page, while the player chooses an army |
| `castle` | limestone masonry, gate, trebuchet, ram | 2.2 MB | when a battle has a siege |
| `army` | the soldiers with their movements | 3.1 MB | with the page |

The packs are files beside the page, not part of the WebAssembly. `GpuBattleRenderer::missing_art` names
the packs a snapshot needs; the browser page fetches them, the desktop window takes them from the bundled
pages, and `GpuBattleRenderer::load` reads them. A pack that does not load is reported to the player and
leaves the battle playable without those pieces; without soldiers, banners and marks still show the units.

`scenery` lays the pieces out from the snapshot. What stands still is laid once and again only when the
battlefield, the fortifications or the gate's destruction change; engines, gate leaves and banners follow
every frame.

- **Walls** are laid block by block on the core segments, in courses that step with the ground, with a
  battered foot, a string course and merlons. The kit's plain blocks are windows of one masonry, so a
  block's variant follows from its course and place. `PalisadeV1` gets sharpened logs and watchtowers.
- **The gate** has two leaves that swing open when core opens it. Below 75 % of `gate_integrity` the
  panels in the middle are split, below 40 % broken; a destroyed gate leaves its timber on the ground.
- **Objectives** have a ring on the ground that fills with core's progress and a standard in the arms of
  the side that takes them.

`RenderQuality::for_adapter` picks what a device draws with: four samples a pixel, a 4096-texel shadow map
fitted to the ground the camera sees and 760 plants around the field, or on a software adapter one sample,
no shadows and plain shading of the same scene.

`cargo run --release -p medieval-renderer --example battle_capture -- <directory>` draws review pictures
without a window, and `-- --bench` measures the largest scenarios.

### Soldiers

The `battle-army` kit has a levy, a spearman, an archer and a mounted knight, each with three levels of
detail (about 1,000, 340 and 180 triangles on foot, twice that mounted) and 15 clips. `figures.rs` reads
them and bakes every clip at 30 poses a second into one table; the vertex shader looks a soldier's joints
up in it, so a posed soldier is 64 bytes of instance data and one draw covers a figure, a level and a
material however many there are. The kit's white liveries take the side's tinctures and device in the
shader.

`crowd.rs` keeps one man for every soldier core counts. Core knows units, not men, so what a man does is
presentation and never read back:

- He keeps the place core's formation gives him, at his own pace and never in step, and walks, runs or
  rides by the speed he really has. Clips play up to 1.7 times as fast as recorded; a unit that is faster
  slides a little.
- When core takes soldiers away, the men nearest the enemy fall, one of four ways, and the men behind
  them step up. Bodies stay for two and a half minutes of battle, at most 6,000.
- In a mêlée he looks for the nearest enemy, up to 13 m from his place, faces him, strikes, and flinches
  when struck. Nobody walks through anybody, so two units that core has in one place meet in a line; only
  charging horsemen ride through men on foot. Archers shoot while core has their unit shoot.
- He passes a wall only through an open gate or up a ladder that core has placed, stands beside an engine
  and not in it, flees when his unit is routed and cheers when his side has won.

The crowd runs on the battle's clock: a paused battle stands still. Formation outlines, picking and facing
marks use core's formation, not the men. A selected unit's men are tinted.

A figure is drawn at the level its height in the picture asks for, those outside the view are left out,
and shadows use the next coarser level. A software adapter gets the coarsest level everywhere.

Measured on 2026-12-29 with `battle_capture -- --bench` on an RTX 3060 Ti at 1920 × 1080, snapshot,
crowd and drawing of a frame together:

| Scenario | Soldiers | CPU | Frame, median | Frame, p95 |
| --- | ---: | ---: | ---: | ---: |
| largest, near | 7,680 | 1.0 ms | 3.0 ms | 3.6 ms |
| largest, whole field | 7,680 | 1.2 ms | 4.2 ms | 4.7 ms |
| dense melee | 3,328 | 0.7 ms | 3.4 ms | 5.5 ms |

What a crowd shares and what each frame takes (`GpuBattleRenderer::soldier_cost`):

| | One soldier | One formation | Largest scenario, whole field |
| --- | ---: | ---: | ---: |
| In view | 1 | 110 | 6,384 |
| Meshes, poses and textures, shared | 10.2 MB | 10.2 MB | 10.2 MB |
| Draws | 1 | 1 | 1 |
| Triangles | 1,036 | 113,960 | 1,078,896 |
| Instances written each frame | 64 B | 7 KB | 409 KB |

### Marks on the ground

`marks.rs` paints what the player must read: the selected formations' outline, their destination, the
way every formation faces, the deployment zones while deploying, and the siege objectives. Marks lie on
the drawn surface and get wider with the camera's distance.

### Battlefield surface geometry

`TerrainMesh` is one indexed grid on `Ground`: 100 squares along each side of the battlefield and thirteen
wider rings around it, which rise into hills. The river's water is a mesh of its own that knows its depth.
Camera rays, orders and soldier elevation use the same `Ground`; cover and passability continue to use
`TacticalTerrain`.

`ground.wgsl` paints it with asset-tooling's scans: grass and straw in broad patches, bare earth, rock
where it is steep, forest floor, the trodden road with its ruts and the gravel of the river, the last
three from a cover map of the core cells (`cover_map`).

The GPU prepares terrain once per battlefield and terrain value; unit movement and selection updates do
not upload it again. The fixed geometry budget is 16,384 vertices / 768 KiB per battlefield, independent
of soldier count. Fixtures cover Mountain Pass, Forest Clearing, and River Ford, including non-divisible
dimensions and agreement with the core heights in the middle of every cell.

Run `cargo run -p medieval-renderer --example terrain_fixtures --release` to record
vertex counts, bytes, and mean preparation time across 1,000 preparations per
location. `npm run test:e2e:controls` includes screenshots, the geometry budget,
and physical picking/order checks for all three locations alongside tactical
control acceptance.

### Plants

`scenery/plants.rs` grows a wood in each core forest cell: nine trees and a few bushes, more in deeper
cells. Placement, kind, size and tint come from a fixed hash of the cell and slot, so the same terrain and
battlefield always produce the same forest. Plants stay inside their cell, carry no collision, and are
never read back: cover, movement and ranged modifiers keep coming from `TacticalTerrain`. The groves
around the battlefield come from the same hash and stay off it.

### Lighting and weather profiles

`crates/medieval-renderer/assets/atmosphere/atmosphere.json` defines the
renderer-owned atmosphere profiles `clear`, `overcast`, `rain`, `dawn` and
`dusk`: sun direction, colour and intensity, ambient light, sky gradient and
sun glow, distance fog, and optional rain particles. The sun casts shadows. `medieval-core` never sees
a profile, so weather is gameplay-neutral; any future weather rule needs its
own core issue.

Each battlefield location names a default profile in the manifest (Mountain
Pass `clear`, Forest Clearing `overcast`, River Ford `dawn`). A scenario
overrides it with `RenderViewState::with_atmosphere`; the browser sandbox
exposes this as the "Weather & light" selector and `?atmosphere=<id>`, and
reports the active profile as `status().atmosphere`. Rain draws 900 streaks
around the camera target whose positions depend only on the profile, camera
and battle tick.

`AtmospherePackage::fixtures()` is the deterministic visual fixture metadata,
checked in at `crates/medieval-renderer/tests/fixtures/atmosphere-fixtures.json`.
Regenerate it after editing the manifest with
`cargo run -p medieval-renderer --example atmosphere_fixtures`.
`e2e/terrain-presentation.spec.mjs` covers every profile in the browser with
screenshots and confirms ticks and units are unchanged; the native preview test
checks each location's default.

### Battle VFX

The combat pulse records every volley, tower volley and catapult stone it
resolves as a `RangedShot` (tick, kind, side, shooter and target positions at
pulse start, and whether the target is the gate), readable through
`TacticalBattle::ranged_shots`. The list is replaced each pulse and is a read
model only: no rule reads it back, and a battle without it resolves the next
pulse identically.

`crates/medieval-renderer/src/vfx.rs` turns one render snapshot into
presentation-only effects:

- **Projectiles.** Each recorded shot flies after its pulse: arrows along a
  ballistic arc for 12 ticks (released over 3 ticks, landing within 3.5 m of
  the recorded target point) with a dust puff on landing; catapult stones fly
  14 ticks from the drawn arm and burst into a flash, debris (splinters at the
  gate) and a dust cloud. Every shot ends before the next pulse.
- **Combat and movement.** Mutually or one-way engaged pairs within the core
  contact distance raise dust along their front, with weapon flashes just after
  each pulse. Moving and
  routed units trail dust, heavier for knights.
- **Siege damage.** Core gate integrity drives explicit stages: below 75 %
  splinters at the attacked face and cracks on the closed gate, below 40 % a
  smoke column, and a destroyed gate adds rubble across the gap. An opened gate
  is not damage.

Effects read only the snapshot, so they cannot create casualties, block
movement or mutate core state. Each upload frustum-culls whole effects, picks a
level of detail from distance (under 60 m full, under 150 m reduced, beyond
that a minimal form or nothing for foot dust), and admits effects by priority
(siege damage, projectiles, combat, dust; nearer first) until the
`VfxBudget` is spent. `VfxBudget::FULL` (1,536 instances) is the default;
`REDUCED` (384) and `OFF` are available through
`GpuBattleRenderer::set_vfx_budget` for performance pressure, and
`GpuBattleRenderer::vfx_stats` reports culled, dropped and drawn effects.

### Battle audio

`crates/medieval-renderer/src/audio.rs` projects one render snapshot into a
`BattleAudioFrame`: a bounded list of voices, each with a stable id, a
`BattleSound`, an `AudioCategory`, a gain (`0..=1`) and a stereo pan from the
camera. It reads the same core-reported state as the VFX and nothing else:

- **Ambience.** A wind bed always, plus a rain bed under a rain atmosphere
  profile. Deployment, finished battles and a paused sandbox play ambience only.
- **Beds.** Moving formations play `march` (knights and charging cavalry
  `gallop`), units in core melee contact play `melee` at the contact point and
  routed units play `rout`. Beds of one sound are merged per 40 m cluster cell,
  weighted by soldiers (full intensity at 160 soldiers, square-root scaled), and
  keep their id while the merged group stays in the cell.
- **One-shots.** Each recorded `RangedShot` plays its release (`volley` or
  `catapultLaunch`) within 6 ticks of its pulse and its landing (`arrowImpact`
  or `stoneImpact`) after the VFX flight time; cavalry in charge `Contact` plays
  `chargeImpact`.

Gain falls off beyond 60 m from the camera eye. Voices under 0.02 are dropped,
at most two beds of one sound compete, and `AudioBudget::DEFAULT` admits the 8
loudest beds and 6 loudest one-shots, so soldier count never implies voices.

The browser sandbox reads `battle_sandbox_audio_frame()` every animation frame;
the desktop main webview polls the `native_battle_audio_frame` command every
100 ms while the battle window runs. Both play frames through
`web/battle-audio.js`, which synthesizes every sound procedurally into Web Audio
buffers (no audio asset to fetch or license) and routes voices through master,
`ambience`, `effects`, `music` and `interface` gains for the settings work. The
player starts after the first user gesture, the battle HUD has a Sound on/off
toggle, and any audio failure is silence: no audio path reports back to the
battle or stops the frame loop.

### Group movement and queued attack-move

`GroupMovementOrder` uses the selected units' integer centroid as its destination
anchor. Stable unit-ID ordering and relative offsets preserve mixed formations'
layout. Queued orders use the last planned destination for each unit, preserving
that layout even while units are moving at different speeds. Coincident legacy
positions get deterministic grid slots with one-metre spacing around the widest
and deepest selected footprint. Full-footprint validation applies to every
resolved destination; one rejection leaves the entire group unchanged.

Each unit carries at most 16 pending `MovementWaypoint`s, excluding its current
order. Pending waypoints and movement mode survive serialization. Normal orders,
engagement, Stop, rotation, withdrawal, routing, and destruction clear the queue
as appropriate. Formation changes also validate pending destinations. Ctrl +
right-click appends a waypoint. F or the Attack-move button arms the next ground
order; Ctrl can append that attack-move waypoint too. A successfully issued
movement order consumes the arming state, and Stop or losing selection clears it.

Attack-move acquires only formed enemy units within the greater of five metres
and the unit's effective attack range. It chooses the nearest by squared integer
distance, breaking ties by unit ID, and keeps that target while it remains formed
and inside that radius. The original destination remains authoritative while
combat interrupts travel. When the target is defeated, routed, or leaves the
radius, acquisition runs again and travel resumes. Reaching the destination ends
attack-move and allows the next waypoint to start. Explicit engagement retains
its existing pursuit semantics.
