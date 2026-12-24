import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import { readRustModule } from "./support/rust-source.mjs";

const [
  html,
  index,
  script,
  launcher,
  wasmRust,
  nativeBattle,
  controls,
  pages,
  tacticalCore,
  terrainCore,
  rendererScene,
] = await Promise.all([
  readFile(new URL("../web/battle.html", import.meta.url), "utf8"),
  readFile(new URL("../web/index.html", import.meta.url), "utf8"),
  readFile(new URL("../web/battle-sandbox.js", import.meta.url), "utf8"),
  readFile(new URL("../web/native-battle.js", import.meta.url), "utf8"),
  readRustModule("web-battle-wasm/src/"),
  readRustModule("src-tauri/src/native_battle.rs", "src-tauri/src/native_battle/"),
  readRustModule("crates/medieval-controls/src/"),
  readFile(new URL("../.github/workflows/pages.yml", import.meta.url), "utf8"),
  readRustModule("crates/medieval-core/src/tactical.rs", "crates/medieval-core/src/tactical/"),
  readFile(new URL("../crates/medieval-core/src/terrain.rs", import.meta.url), "utf8"),
  readFile(new URL("../crates/medieval-renderer/src/scene.rs", import.meta.url), "utf8"),
]);

test("Pages exposes a focused single-player tactical sandbox", () => {
  assert.match(index, /id="open-battle-sandbox"/);
  assert.match(index, />Battle Sandbox</);
  assert.match(launcher, /battleSandboxButton\?\.addEventListener\("click", \(\) =>/);
  assert.match(launcher, /new URL\("battle\.html", window\.location\.href\)/);
  assert.match(html, /<canvas[\s\S]*id="battle-canvas"/);
  assert.match(html, /id="pause-battle"/);
  assert.match(html, /id="stop-units"/);
  assert.match(html, /id="fit-camera"/);
  assert.match(html, /id="reset-battle"/);
  assert.match(html, /id="army-setup"/);
  assert.match(html, /id="army-options"/);
  assert.match(html, /id="start-sandbox-battle"/);
  assert.match(html, /id="battle-stage"[\s\S]*hidden/);
  assert.match(html, /id="battle-location"/);
  assert.match(index, /id="sandbox-battle-location"/);
  assert.match(index, /id="online-battle-location"/);
  assert.match(script, /battle_sandbox_start_at_location/);
  assert.match(script, /battle_sandbox_set_location/);
  assert.match(launcher, /searchParams\.set\("location", location\)/);
  assert.match(html, /type="module" src="battle-sandbox\.js"/);
});

test("pre-battle army selection is quoted and validated by Rust", () => {
  assert.match(script, /battle_sandbox_quote_army/);
  assert.match(script, /battle_sandbox_start_at_location\(\s*canvas\.id,\s*JSON\.stringify\(armySelection\),\s*locationSelect\.value,?\s*\)/);
  assert.match(wasmRust, /SANDBOX_ARMY_BUDGET: u32 = 1_500/);
  assert.match(wasmRust, /MAX_SANDBOX_BATTALIONS: u32 = 12/);
  assert.match(wasmRust, /unit\.recruitment_cost\(\)/);
  assert.match(wasmRust, /validate_army_selection/);
  assert.match(wasmRust, /fn player_units\(/);
  assert.doesNotMatch(script, /unitCosts|costByUnit|recruitmentCosts/);
});

test("battle startup failures survive army quote refreshes", () => {
  assert.match(script, /function refreshArmyQuote\(\{ preserveError = false \} = \{\}\)/);
  assert.match(script, /reportError\(error\);\s*refreshArmyQuote\(\{ preserveError: true \}\)/);
});

test("browser input is adaptation only while tactical state remains Rust-owned", () => {
  assert.match(script, /medieval_web_battle\.js/);
  assert.match(script, /battle_sandbox_start/);
  assert.match(script, /battle_sandbox_frame/);
  assert.match(script, /battle_sandbox_pointer/);
  assert.match(script, /battle_sandbox_control/);
  assert.doesNotMatch(script, /advance_ticks|TacticalBattle|issue_move_order|issue_engagement_order/);
  assert.doesNotMatch(script, /casualt(?:y|ies).*[-+*/]|morale.*[-+*/]|fatigue.*[-+*/]/i);
  assert.doesNotMatch(script, /movement_waypoint|cell_is_passable|river_crossing_cells/);
});

test("browser sandbox renders through wgpu and advances the real tactical core", () => {
  assert.match(wasmRust, /SurfaceTarget::Canvas/);
  assert.match(wasmRust, /GpuBattleRenderer/);
  assert.match(wasmRust, /TACTICAL_TICKS_PER_SECOND/);
  assert.match(wasmRust, /\.advance_ticks_against_opponent\(ticks, OPPONENT_SIDE\)/);
  assert.match(tacticalCore, /fn advance_ticks_against_opponent\([\s\S]*self\.advance_ticks\(batch\)/);
  assert.match(wasmRust, /TacticalControls/);
  assert.match(wasmRust, /TacticalBattle::deploy/);
  assert.match(wasmRust, /deployment_zones/);
  assert.match(wasmRust, /terrain\.forest_cells\(\)/);
  assert.match(wasmRust, /terrain\.river_cells\(\)/);
  assert.match(wasmRust, /terrain\.river_crossing_cells\(\)/);
  assert.match(wasmRust, /terrain\.height_mm\(battlefield, position\)/);
  assert.match(wasmRust, /terrain\.ground_cover_at\(battlefield, position\)/);
  assert.match(wasmRust, /\.ranged_target_damage_factor_milli\(battlefield, position\)/);
  assert.match(wasmRust, /terrain\.elevation_damage_factor_milli/);
  assert.match(wasmRust, /const OPPONENT_SIDE: BattleSide = BattleSide::Defender/);
  assert.match(wasmRust, /plan_opponent_orders\(OPPONENT_SIDE\)/);
  assert.match(wasmRust, /battle_sandbox_start/);
  assert.match(wasmRust, /battle_sandbox_pointer/);
});

test("battlefield choice stays core-owned while browser and renderer only adapt it", () => {
  assert.match(terrainCore, /enum BattlefieldLocation/);
  assert.match(terrainCore, /MountainPass/);
  assert.match(terrainCore, /ForestClearing/);
  assert.match(terrainCore, /RiverFord/);
  assert.match(tacticalCore, /deploy_at_location/);
  assert.match(rendererScene, /pub terrain: TacticalTerrain/);
  assert.doesNotMatch(script, /FOREST_CLEARING_CELLS|RIVER_FORD_FOREST_CELLS|mountain_height_mm/);
});

test("river legality and chokepoint routing stay core-owned while the renderer only projects cells", () => {
  assert.match(terrainCore, /RiverCrossingsV3/);
  assert.match(terrainCore, /fn cell_is_passable/);
  assert.match(terrainCore, /fn movement_waypoint/);
  assert.match(terrainCore, /river_crossing_cells/);
  assert.match(tacticalCore, /DestinationImpassable/);
  assert.match(tacticalCore, /\.movement_waypoint\(self\.battlefield/);
  assert.match(rendererScene, /river_cells: Vec<TacticalTerrainCell>/);
  assert.match(rendererScene, /river_crossing_cells: Vec<TacticalTerrainCell>/);
  assert.doesNotMatch(rendererScene, /fn movement_waypoint|fn cell_is_passable/);
});

test("terrain combat modifiers stay Rust-owned while browser status only projects them", () => {
  assert.match(terrainCore, /CombatTerrainV4/);
  assert.match(terrainCore, /fn elevation_damage_factor_milli/);
  assert.match(terrainCore, /fn ranged_target_damage_factor_milli/);
  assert.match(tacticalCore, /terrain_adjusted_frontage/);
  assert.doesNotMatch(script, /FOREST_RANGED_DAMAGE_FACTOR|COMBAT_FACTOR_BASE|elevation_damage_factor/);
});

test("native and browser runtimes consume one tactical control implementation", () => {
  assert.match(controls, /pub struct TacticalControls/);
  for (const adapter of [nativeBattle, wasmRust]) {
    assert.match(adapter, /use medieval_controls::\{[^}]*TacticalControls/);
    assert.doesNotMatch(adapter, /struct TacticalControls|enum TacticalControlIntent/);
  }
});

test("opponent planning on fixed ticks stays core-owned on both surfaces", () => {
  for (const adapter of [nativeBattle, wasmRust]) {
    assert.match(adapter, /\.advance_ticks_against_opponent\(/);
    assert.doesNotMatch(adapter, /REPLAN|plan_interval|is_multiple_of/);
  }
});

test("both surfaces reconcile autonomous routing before exposing selection", () => {
  // Ticks are the only way a unit leaves the player's hands on its own.
  for (const adapter of [nativeBattle, wasmRust]) {
    assert.match(adapter, /\.advance_ticks_against_opponent\([\s\S]{0,300}\.sync_with_battle\(/);
  }
});

test("Pages creates browser bindings from the tactical WASM artifact", () => {
  assert.match(pages, /web-battle-wasm\/Cargo\.toml/);
  assert.match(pages, /install-verified-wasm-cli@[0-9a-f]{40}/);
  assert.match(pages, /tool: wasm-bindgen\n\s+version: "0\.2\.130"/);
  assert.match(pages, /medieval_web_battle\.wasm/);
  assert.match(pages, /--target web/);
  assert.match(pages, /--out-name medieval_web_battle/);
});

test("weather selector offers exactly the packaged renderer atmosphere profiles", async () => {
  const manifest = JSON.parse(
    await readFile(new URL("../crates/medieval-renderer/assets/atmosphere/atmosphere.json", import.meta.url), "utf8"),
  );
  const select = html.match(/<select id="battle-atmosphere"[\s\S]*?<\/select>/)?.[0] ?? "";
  const options = [...select.matchAll(/<option value="([^"]+)"/g)].map((match) => match[1]);
  assert.deepEqual(options, ["auto", ...manifest.profiles.map((profile) => profile.id)]);
  assert.match(script, /battle_sandbox_set_atmosphere/);
  assert.match(wasmRust, /pub fn battle_sandbox_set_atmosphere/);
  assert.doesNotMatch(terrainCore, /atmosphere|weather/i, "weather stays out of core rules");
});
