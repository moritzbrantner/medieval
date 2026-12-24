import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import { readCampaignPage } from "./support/campaign-page.mjs";

const script = await readCampaignPage();
const runtime = await readFile(new URL("../web/wasm-runtime.js", import.meta.url), "utf8");

test("commander experience, traits, and command sources come from Rust", () => {
  assert.match(script, /invoke\("province_commanders", \{ provinceId: requestedProvinceId \}\)/);
  assert.match(runtime, /case "province_commanders":/);
  assert.match(script, /profile\.effectiveCommand/);
  assert.match(script, /profile\.commandSources/);
  assert.match(script, /trait\.effect/);
  assert.match(script, /trait\.source/);
  assert.doesNotMatch(script, /experience\s*[-+]?=(?!=)|traits\.push|EXPERIENCE_|levelThresholds/);
});

test("battle reports show Rust commander outcomes", () => {
  assert.match(script, /tactical\.commanders/);
  assert.match(script, /outcome\.fate === "killed"/);
  assert.match(script, /outcome\.experienceGained/);
});
