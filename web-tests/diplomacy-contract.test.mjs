import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import { readCampaignPage } from "./support/campaign-page.mjs";

const script = await readCampaignPage();
const panel = await readFile(new URL("../web/diplomacy.js", import.meta.url), "utf8");
const runtime = await readFile(new URL("../web/wasm-runtime.js", import.meta.url), "utf8");
const html = await readFile(new URL("../web/index.html", import.meta.url), "utf8");
const tauri = await readFile(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");

test("diplomacy is read from the viewer-scoped Rust projection", () => {
  assert.match(script, /invoke\("faction_diplomacy"\)/);
  assert.match(runtime, /case "faction_diplomacy":/);
  assert.match(tauri, /faction_diplomacy\(&session\.player_faction\)/);
  assert.match(html, /id="diplomacy-detail"/);
  // Only the viewer's own proposals are rendered; nothing reads the full
  // canonical proposal list from campaign state.
  assert.match(panel, /view\.incoming/);
  assert.match(panel, /view\.outgoing/);
  assert.doesNotMatch(`${script}\n${panel}`, /campaign\.diplomacy|diplomacy\.proposals/);
});

test("diplomatic legality comes from Rust and the UI only sends intents", () => {
  assert.match(script, /runCampaignCommand\("diplomatic_command", \{ command \}/);
  assert.match(runtime, /case "diplomatic_command":/);
  assert.match(panel, /counterpart\.canProposePeace/);
  assert.match(panel, /counterpart\.canProposeAlliance/);
  assert.match(panel, /counterpart\.canDeclareWar/);
  assert.match(panel, /counterpart\.reason/);
  for (const kind of ["propose", "declareWar", "respond", "withdraw"]) {
    assert.match(panel, new RegExp(`kind: "${kind}"`));
  }
  assert.doesNotMatch(panel, /(relation|counterpart)\.status\s*=(?!=)|\.treasury\s*[-+]?=(?!=)/);
  assert.doesNotMatch(panel, /MAX_PEACE_TRIBUTE|maxTribute\s*=(?!=)/);
});
