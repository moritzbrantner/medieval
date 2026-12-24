import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import { readCampaignPage } from "./support/campaign-page.mjs";

const script = await readCampaignPage();
const runtime = await readFile(new URL("../web/wasm-runtime.js", import.meta.url), "utf8");

test("rulers, heirs and succession crises come from Rust", () => {
  assert.match(script, /invoke\("faction_court", \{ factionId: playerFaction \}\)/);
  assert.match(script, /crisis\.claimants/);
  assert.match(script, /crisis\.turnsRemaining/);
  assert.match(script, /court\.heirCandidates/);
  for (const command of ["faction_court", "resolve_succession_crisis", "designate_heir"]) {
    assert.match(runtime, new RegExp(`case "${command}":`));
  }
  assert.doesNotMatch(script, /heirs\.(push|shift|splice|unshift)|SUCCESSION_/);
});
