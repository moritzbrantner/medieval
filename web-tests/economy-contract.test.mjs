import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import { readCampaignPage } from "./support/campaign-page.mjs";

const script = await readCampaignPage();
const economy = await readFile(new URL("../web/economy.js", import.meta.url), "utf8");

test("recruitment options and rejection reasons come from Rust", () => {
  assert.match(
    script,
    /invoke\("recruitment_options", \{\s*provinceId: requestedProvinceId,?\s*\}\)/,
  );
  assert.match(script, /const requestedProvinceId = selectedProvinceId/);
  assert.match(script, /const requestId = \+\+provinceRequestId/);
  assert.match(
    script,
    /requestId !== provinceRequestId \|\|\s*requestedProvinceId !== selectedProvinceId/,
  );
  assert.match(script, /button\.disabled = campaignBusy \|\| !option\.available/);
  assert.match(script, /reason\.textContent = option\.reason/);
  assert.doesNotMatch(script, /unitCosts|recruitmentCosts|costByUnit/);
});

test("queueing recruitment sends an intent rather than mutating treasury or armies", () => {
  assert.match(
    script,
    /runCampaignCommand\("queue_recruitment", \{ provinceId, unit \}\)/,
  );
  assert.doesNotMatch(script, /\.treasury\s*[-+]?=/);
  assert.doesNotMatch(script, /\.levy\s*[-+]?=/);
  assert.doesNotMatch(script, /\.spearmen\s*[-+]?=/);
  assert.doesNotMatch(script, /\.archers\s*[-+]?=/);
  assert.doesNotMatch(script, /\.knights\s*[-+]?=/);
});

test("unit unlocks and recruitment pools are projected from Rust", () => {
  assert.match(script, /option\.unlocked/);
  assert.match(script, /option\.pool\}\/\$\{option\.poolCapacity\}/);
  assert.match(script, /option\.unlockLabel/);
  assert.doesNotMatch(script, /recruitmentPool\s*[-+]?=(?!=)|poolCapacity\s*[-+]?=(?!=)/);
  assert.doesNotMatch(script, /unitUnlocks|unlockByUnit|requiresBarracks/);
});

test("recruitment completion timing is projected from campaign state", () => {
  assert.match(script, /campaign\.recruitmentQueue/);
  assert.match(script, /order\.readyOnTurn/);
  assert.doesNotMatch(script, /readyOnTurn\s*=/);
});

test("settlement levels, effects, and upgrade rules come from Rust", () => {
  assert.match(
    script,
    /invoke\("settlement_upgrade_option", \{ provinceId: requestedProvinceId \}\)/,
  );
  assert.match(script, /runCampaignCommand\("queue_settlement_upgrade", \{ provinceId \}\)/);
  assert.match(script, /button\.disabled = campaignBusy \|\| !settlementOption\.available/);
  assert.match(script, /reason\.textContent = settlementOption\.reason/);
  assert.match(script, /current\.incomeBonus/);
  assert.match(script, /target\.upgrade\.cost/);
  assert.match(script, /target\.upgrade\.rounds/);
  assert.match(script, /settlementOption\.readyOnTurn/);
  assert.doesNotMatch(script, /settlementLevel\s*=(?!=)|incomeBonus\s*[-+]?=(?!=)|buildingSlots\s*[-+]?=(?!=)/);
  assert.doesNotMatch(script, /upgradeCosts|levelCosts|costByLevel/);
});

test("buildings, prerequisites, and construction rules come from Rust", () => {
  assert.match(
    script,
    /invoke\("construction_options", \{ provinceId: requestedProvinceId \}\)/,
  );
  assert.match(script, /runCampaignCommand\("queue_construction", \{ provinceId, building \}\)/);
  assert.match(script, /button\.disabled = campaignBusy \|\| !option\.available/);
  assert.match(script, /construction\.buildingSlots/);
  assert.match(script, /option\.target\.cost/);
  assert.match(script, /option\.readyOnTurn/);
  assert.doesNotMatch(script, /\.buildings\s*(=(?!=)|\.push)|usedSlots\s*[-+]?=(?!=)|currentLevel\s*[-+]?=(?!=)/);
  assert.doesNotMatch(script, /buildingCosts|costByBuilding|prerequisites/);
});

test("treasury forecast, upkeep, and desertion are projected from Rust", () => {
  assert.match(script, /invoke\("economy_overview"\)/);
  assert.match(script, /forecast\.upkeepPaid/);
  assert.match(script, /forecast\.upkeepUnpaid/);
  assert.match(script, /forecast\.treasuryAfter/);
  assert.doesNotMatch(script, /batchUpkeep|upkeepByUnit|upkeepRates/);
});

test("treasury breakdown and commitments come from the Rust economy overview", () => {
  assert.match(script, /economy\.treasury\b/);
  assert.match(script, /economy\.incomeSources/);
  assert.match(script, /economy\.constructionCommitted/);
  assert.match(script, /economy\.recruitmentCommitted/);
  assert.match(script, /economy\.recruitmentUpkeep/);
  // Every legal campaign command refreshes the overview with the campaign.
  const refreshes = script.match(/await refreshCampaign\(/g) ?? [];
  assert.ok(refreshes.length >= 6);
  assert.match(script, /async function refreshCampaign\(select\) \{\s*await refreshCampaignWinner\(\);/);
  assert.match(script, /async function refreshCampaignWinner\(\) \{[^}]*await refreshEconomy\(\);/);
  // No economic arithmetic in JavaScript: no sums, reductions, or rate tables
  // over income, upkeep, or commitments.
  const economyCode = economy.slice(economy.indexOf("function renderEconomy("));
  assert.doesNotMatch(economyCode, /\.reduce\(|[+\-*]=|\b(cost|upkeep|income|treasury\w*)\s*[+\-*/]\s*\w/i);
});

test("siege presentation follows the Rust battle seed, not province fields", () => {
  assert.match(script, /invoke\("pending_tactical_battle_seed"\)/);
  assert.match(script, /profile\?\.kind === "siege" \? profile\.fortification : null/);
  assert.doesNotMatch(script, /battlefield\?\.fortified/);
  assert.match(script, /invoke\("load_campaign"\);\n\s*resetPendingSiegeProfile\(\);/);
  assert.match(script, /invoke\("start_new_campaign"[^\n]*\n\s*resetPendingSiegeProfile\(\);/);
  assert.doesNotMatch(script, /Walls[^\n]*siege|palisadeV1|stoneWallsV1/);
});

test("tax policy, income breakdown, and projections come from Rust", () => {
  assert.match(script, /invoke\("province_taxation", \{ provinceId: requestedProvinceId \}\)/);
  assert.match(script, /runCampaignCommand\("set_tax_policy", \{ provinceId, policy \}\)/);
  assert.match(script, /button\.disabled = campaignBusy \|\| option\.selected \|\| !taxation\.available/);
  assert.match(script, /reason\.textContent = taxation\.reason/);
  assert.match(script, /option\.projectedIncome/);
  assert.match(script, /option\.incomeChange/);
  assert.match(script, /option\.spec\.publicOrder/);
  assert.match(script, /income\.wealthIncome/);
  assert.doesNotMatch(script, /taxPolicy\s*=(?!=)|incomePercent\s*[-+*\/]?=(?!=)|projectedIncome\s*[-+*\/]?=(?!=)/);
  assert.doesNotMatch(script, /\*\s*income\.incomePercent|incomePercent\s*\/\s*100/);
});
