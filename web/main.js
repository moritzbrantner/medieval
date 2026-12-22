import { openCampaignBattle } from "./native-battle.js";
import { renderDiplomacy } from "./diplomacy.js";

const invoke = window.__TAURI__?.core?.invoke;
const views = {
  menu: document.querySelector("#menu-view"),
  campaign: document.querySelector("#campaign-view"),
  online: document.querySelector("#online-view"),
};

const map = document.querySelector("#campaign-map");
const summary = document.querySelector("#turn-summary");
const detail = document.querySelector("#province-detail");
const chronicle = document.querySelector("#chronicle");
const courtDetail = document.querySelector("#court-detail");
const pendingBattle = document.querySelector("#pending-battle");
const pendingBattleDetail = document.querySelector("#pending-battle-detail");
const battleReport = document.querySelector("#battle-report");
const battleReportDetail = document.querySelector("#battle-report-detail");
const battleSeedInput = document.querySelector("#battle-seed");
const resolveBattleButton = document.querySelector("#resolve-battle");
const fightBattleButton = document.querySelector("#fight-battle");
const campaignBattleDialog = document.querySelector("#campaign-battle-dialog");
const campaignBattleFrame = document.querySelector("#campaign-battle-frame");
const exitCampaignBattleButton = document.querySelector("#exit-campaign-battle");
const campaignOutcome = document.querySelector("#campaign-outcome");
const campaignOutcomeDetail = document.querySelector("#campaign-outcome-detail");
const playerFactionSelect = document.querySelector("#player-faction");
const saveCampaignButton = document.querySelector("#save-campaign");
const loadCampaignButton = document.querySelector("#load-campaign");
const saveStatus = document.querySelector("#save-status");
const errorBox = document.querySelector("#error");
const diplomacyDetail = document.querySelector("#diplomacy-detail");
const endTurnButton = document.querySelector("#end-turn");
const newCampaignButton = document.querySelector("#new-campaign");
const campaignButton = document.querySelector("#open-campaign");
const onlineButton = document.querySelector("#open-online");

let campaign;
let playerFaction;
let campaignWinner;
let economy;
let selectedProvinceId;
let selectedArmyId;
let legalDestinationIds = [];
let recruitmentOptions = [];
let recruitmentProvinceId;
let settlementOption;
let taxation;
let construction;
let commanders = [];
let court;
let recruitmentRequestId = 0;
let pendingSiegeKey;
let pendingSiegeProfile = null;
let pendingSiegeEpoch = 0;
let campaignBusy = false;
let diplomacy;

function showView(name) {
  for (const [viewName, element] of Object.entries(views)) {
    element.hidden = viewName !== name;
  }
  errorBox.hidden = true;
}

function factionName(id) {
  return campaign.factions.find((faction) => faction.id === id)?.name ?? id;
}

function activeFaction() {
  return campaign.factions.find((faction) => faction.id === campaign.activeFaction);
}

function provinceName(id) {
  return campaign.provinces.find((province) => province.id === id)?.name ?? id;
}

function armyInProvince(provinceId) {
  return campaign.armies.filter((army) => army.province === provinceId);
}

function rosterText(roster) {
  return `${roster.levy} levy · ${roster.spearmen} spearmen · ${roster.archers} archers · ${roster.knights} knights`;
}

function renderSummary() {
  const faction = activeFaction();
  const battleSuffix = campaign.pendingBattle ? " · Battle pending" : "";
  const treasury = faction ? ` · ${faction.treasury} gold` : "";
  const turnOwner = campaignWinner
    ? " · Campaign complete"
    : campaign.activeFaction === playerFaction
      ? " · Your turn"
      : " · Opponent turn";
  summary.textContent = `${campaign.year} · Turn ${campaign.turn} · ${faction?.name ?? campaign.activeFaction}${treasury}${battleSuffix}${turnOwner}${forecastText()}`;
}

function forecastText() {
  const forecast = economy?.forecast;
  if (!forecast || campaignWinner) return "";
  const replenish = forecast.replenishmentCost ? `, −${forecast.replenishmentCost} replenishment` : "";
  const deserters = forecast.desertions.reduce((total, line) => total + line.deserters, 0);
  const desertion = forecast.upkeepUnpaid
    ? ` · Unpaid upkeep ${forecast.upkeepUnpaid}: ${deserters} soldiers will desert`
    : "";
  return ` · Next turn: +${forecast.income} income, −${forecast.upkeepPaid} upkeep${replenish} → ${forecast.treasuryAfter} gold${desertion}`;
}

const economySection = document.querySelector("#economy");
const economyDetail = document.querySelector("#economy-detail");

function economyRow(label, amount, title, lines = []) {
  const head = document.createElement(lines.length ? "summary" : "div");
  head.className = "economy-row";
  head.title = title;
  const name = document.createElement("span");
  name.textContent = label;
  const value = document.createElement("strong");
  value.textContent = amount;
  head.append(name, value);
  if (!lines.length) return head;

  const details = document.createElement("details");
  details.className = "economy-drilldown";
  const list = document.createElement("ul");
  for (const text of lines) {
    const item = document.createElement("li");
    item.textContent = text;
    list.append(item);
  }
  details.append(head, list);
  return details;
}

function turnLabel(turn) {
  return turn <= economy.forecast.turn ? `turn ${turn} (next turn)` : `turn ${turn}`;
}

function renderEconomy() {
  economySection.hidden = !economy || Boolean(campaignWinner);
  economyDetail.replaceChildren();
  if (economySection.hidden) return;

  const { forecast } = economy;
  const rows = [
    economyRow("Now", `${economy.treasury} gold`, "Gold in the treasury now."),
    economyRow(
      "Income",
      `+${forecast.income}`,
      `Provincial income credited at the start of turn ${forecast.turn}, including construction that completes then.`,
      economy.incomeSources.map((source) =>
        `${provinceName(source.provinceId)} ${source.income}: wealth ${source.wealthIncome} + settlement ${source.settlementBonus} + buildings ${source.buildingBonus}, taxed at ${source.incomePercent}%`),
    ),
    economyRow(
      "Upkeep",
      `−${forecast.upkeepPaid}`,
      `Army upkeep owed: ${forecast.upkeepDue} gold, paid from the treasury after income.`,
      forecast.upkeep.map((line) => `${line.armyId}: ${line.soldiers} ${line.unit} · ${line.upkeep}`),
    ),
  ];
  if (forecast.upkeepUnpaid) {
    const desertion = economyRow(
      "Unpaid upkeep",
      `${forecast.upkeepUnpaid}`,
      "Upkeep the treasury cannot cover; every formation loses soldiers to desertion.",
      [
        ...forecast.desertions.map((line) => `${line.armyId}: ${line.deserters} ${line.unit} desert, ${line.remaining} remain`),
        ...forecast.disbandedArmies.map((armyId) => `${armyId} disbands`),
      ],
    );
    desertion.classList.add("economy-warning");
    rows.push(desertion);
  }
  if (forecast.replenishmentCost) {
    rows.push(economyRow(
      "Replenishment",
      `−${forecast.replenishmentCost}`,
      "Depleted formations in friendly provinces refill towards their establishment.",
      forecast.replenishment.map((line) => `${line.armyId}: +${line.soldiers} ${line.unit} · ${line.cost}`),
    ));
  }
  const projected = economyRow(
    `Turn ${forecast.turn}`,
    `${forecast.treasuryAfter} gold`,
    "Projected treasury after next turn's income, upkeep and replenishment.",
  );
  projected.classList.add("economy-total");
  rows.push(projected);

  const committed = document.createElement("p");
  committed.className = "economy-subhead";
  committed.textContent = "Committed (already paid)";
  rows.push(committed);
  rows.push(economyRow(
    "Construction",
    `${economy.constructionCommitted}`,
    "Gold already spent on buildings and settlement upgrades still under way.",
    economy.construction.map((line) => `${line.label} in ${provinceName(line.provinceId)} · ${line.cost} · ready ${turnLabel(line.readyOnTurn)}`),
  ));
  rows.push(economyRow(
    "Recruitment",
    economy.recruitmentUpkeep
      ? `${economy.recruitmentCommitted} · +${economy.recruitmentUpkeep}/turn`
      : `${economy.recruitmentCommitted}`,
    "Gold already spent on recruits still training, and the upkeep they will owe once they arrive.",
    economy.recruitment.map((line) => `${line.soldiers} ${line.label} in ${provinceName(line.provinceId)} · ${line.cost} · ready ${turnLabel(line.readyOnTurn)} · upkeep ${line.upkeep}`),
  ));

  economyDetail.append(...rows);
}

function renderCampaignOutcome() {
  campaignOutcome.hidden = !campaignWinner;
  campaignOutcomeDetail.replaceChildren();
  if (!campaignWinner) return;

  const title = document.createElement("strong");
  const copy = document.createElement("p");
  if (campaignWinner === playerFaction) {
    title.textContent = "Victory";
    copy.textContent = `${factionName(campaignWinner)} has conquered the campaign.`;
  } else {
    title.textContent = "Defeat";
    copy.textContent = `${factionName(campaignWinner)} has defeated your faction.`;
  }
  campaignOutcomeDetail.append(title, copy);
}

function renderRecruitment(province) {
  const section = document.createElement("section");
  section.className = "recruitment";

  const eyebrow = document.createElement("p");
  eyebrow.className = "eyebrow";
  eyebrow.textContent = "Recruitment";
  section.append(eyebrow);

  const queuedOrders = (campaign.recruitmentQueue ?? []).filter(
    (order) => order.provinceId === province.id,
  );
  for (const order of queuedOrders) {
    const queued = document.createElement("p");
    queued.className = "recruitment-queued";
    queued.textContent = `${order.soldiers} ${order.label} queued · ready on turn ${order.readyOnTurn}`;
    section.append(queued);
  }

  if (campaignWinner) {
    const finished = document.createElement("p");
    finished.className = "recruitment-note";
    finished.textContent = "The campaign is complete; no further recruitment orders are accepted.";
    section.append(finished);
    detail.append(section);
    return;
  }

  if (recruitmentProvinceId !== province.id) {
    const loading = document.createElement("p");
    loading.className = "recruitment-note";
    loading.textContent = "Loading Rust recruitment options…";
    section.append(loading);
    detail.append(section);
    return;
  }

  const options = document.createElement("div");
  options.className = "recruitment-options";

  for (const option of recruitmentOptions) {
    const row = document.createElement("div");
    row.className = "recruitment-option";

    const button = document.createElement("button");
    button.type = "button";
    button.disabled = campaignBusy || !option.available;
    button.textContent = `${option.label} · ${option.soldiers} · ${option.cost} gold`;
    button.addEventListener("click", () => queueRecruitment(province.id, option.unit));

    row.append(button);
    if (option.unlocked) {
      const pool = document.createElement("small");
      pool.className = "recruitment-pool";
      pool.textContent = `Pool ${option.pool}/${option.poolCapacity} batches · unlocked by ${option.unlockLabel}`;
      row.append(pool);
    }
    if (option.reason) {
      const reason = document.createElement("small");
      reason.textContent = option.reason;
      row.append(reason);
    }
    options.append(row);
  }

  section.append(options);
  detail.append(section);
}

function renderSettlement(province) {
  const section = document.createElement("section");
  section.className = "recruitment settlement";

  const eyebrow = document.createElement("p");
  eyebrow.className = "eyebrow";
  eyebrow.textContent = "Settlement";
  section.append(eyebrow);

  if (recruitmentProvinceId !== province.id || !settlementOption) {
    const loading = document.createElement("p");
    loading.className = "settlement-note";
    loading.textContent = campaignWinner
      ? "The campaign is complete; no further settlement upgrades are accepted."
      : "Loading Rust settlement state…";
    section.append(loading);
    detail.append(section);
    return;
  }

  const { current, target, queued } = settlementOption;
  const level = document.createElement("p");
  level.className = "settlement-note";
  level.textContent = `${current.label} · +${current.incomeBonus} gold income · ${current.buildingSlots} building slot${current.buildingSlots === 1 ? "" : "s"}`;
  section.append(level);

  if (queued) {
    const pending = document.createElement("p");
    pending.className = "settlement-queued";
    pending.textContent = `Upgrading · ready on turn ${queued.readyOnTurn}`;
    section.append(pending);
  }

  if (target) {
    const row = document.createElement("div");
    row.className = "recruitment-option";
    const button = document.createElement("button");
    button.type = "button";
    button.disabled = campaignBusy || !settlementOption.available;
    const rounds = target.upgrade.rounds;
    button.textContent = `Upgrade to ${target.label} · ${target.upgrade.cost} gold · ${rounds} round${rounds === 1 ? "" : "s"}, ready on turn ${settlementOption.readyOnTurn} · wealth ${target.upgrade.minimumWealth}+`;
    button.addEventListener("click", () => queueSettlementUpgrade(province.id));
    row.append(button);
    if (settlementOption.reason) {
      const reason = document.createElement("small");
      reason.textContent = settlementOption.reason;
      row.append(reason);
    }
    section.append(row);
  } else if (settlementOption.reason) {
    const reason = document.createElement("p");
    reason.className = "settlement-note";
    reason.textContent = settlementOption.reason;
    section.append(reason);
  }

  detail.append(section);
}

function signed(value) {
  return value > 0 ? `+${value}` : `${value}`;
}

function renderTaxation(province) {
  const section = document.createElement("section");
  section.className = "recruitment taxation";

  const eyebrow = document.createElement("p");
  eyebrow.className = "eyebrow";
  eyebrow.textContent = "Taxation";
  section.append(eyebrow);

  if (recruitmentProvinceId !== province.id || !taxation) {
    const loading = document.createElement("p");
    loading.className = "settlement-note";
    loading.textContent = campaignWinner
      ? "The campaign is complete; tax policy is final."
      : "Loading Rust taxation state…";
    section.append(loading);
    detail.append(section);
    return;
  }

  const { current, income } = taxation;
  const summary = document.createElement("p");
  summary.className = "settlement-note";
  summary.textContent = `${current.label} · ${income.income} gold per turn (${income.incomePercent}% of ${income.untaxed}) · ${signed(current.publicOrder)} public order`;
  section.append(summary);

  const breakdown = document.createElement("p");
  breakdown.className = "settlement-note";
  breakdown.textContent = `Untaxed: wealth ${income.wealthIncome} + settlement ${income.settlementBonus} + buildings ${income.buildingBonus}`;
  section.append(breakdown);

  const options = document.createElement("div");
  options.className = "recruitment-options";
  for (const option of taxation.options) {
    const row = document.createElement("div");
    row.className = "recruitment-option";
    const button = document.createElement("button");
    button.type = "button";
    button.disabled = campaignBusy || option.selected || !taxation.available;
    button.setAttribute("aria-pressed", String(option.selected));
    button.textContent = `${option.spec.label} · ${option.projectedIncome} gold (${signed(option.incomeChange)}) · ${signed(option.spec.publicOrder)} public order`;
    button.addEventListener("click", () => setTaxPolicy(province.id, option.spec.policy));
    row.append(button);
    options.append(row);
  }
  section.append(options);

  if (taxation.reason) {
    const reason = document.createElement("p");
    reason.className = "settlement-note";
    reason.textContent = taxation.reason;
    section.append(reason);
  }

  detail.append(section);
}

function renderBuildings(province) {
  const section = document.createElement("section");
  section.className = "recruitment buildings";

  const eyebrow = document.createElement("p");
  eyebrow.className = "eyebrow";
  eyebrow.textContent = "Buildings";
  section.append(eyebrow);

  if (recruitmentProvinceId !== province.id || !construction) {
    const loading = document.createElement("p");
    loading.className = "settlement-note";
    loading.textContent = campaignWinner
      ? "The campaign is complete; no further construction is accepted."
      : "Loading Rust construction options…";
    section.append(loading);
    detail.append(section);
    return;
  }

  const slots = document.createElement("p");
  slots.className = "settlement-note";
  slots.textContent = `${construction.usedSlots} of ${construction.buildingSlots} building slot${construction.buildingSlots === 1 ? "" : "s"} used`;
  section.append(slots);

  if (construction.queued) {
    const option = construction.options.find((item) => item.building === construction.queued.building);
    const pending = document.createElement("p");
    pending.className = "settlement-queued";
    pending.textContent = `Building ${option?.target?.label ?? option?.label ?? construction.queued.building} · ready on turn ${construction.queued.readyOnTurn}`;
    section.append(pending);
  }

  const options = document.createElement("div");
  options.className = "recruitment-options";
  for (const option of construction.options) {
    const row = document.createElement("div");
    row.className = "recruitment-option";

    const status = document.createElement("small");
    const standing = option.current ? `${option.current.label} (level ${option.currentLevel})` : "Not built";
    const income = option.current?.incomeBonus ? ` · +${option.current.incomeBonus} gold income` : "";
    status.textContent = `${option.label} · ${option.category} · ${standing}${income}. ${option.role}`;
    row.append(status);

    if (option.target) {
      const button = document.createElement("button");
      button.type = "button";
      button.disabled = campaignBusy || !option.available;
      const rounds = option.target.rounds;
      const targetIncome = option.target.incomeBonus ? ` · +${option.target.incomeBonus} income` : "";
      button.textContent = `Build ${option.target.label} · ${option.target.cost} gold · ${rounds} round${rounds === 1 ? "" : "s"}, ready on turn ${option.readyOnTurn}${targetIncome}`;
      button.addEventListener("click", () => queueConstruction(province.id, option.building));
      row.append(button);
    }
    if (option.reason) {
      const reason = document.createElement("small");
      reason.textContent = option.reason;
      row.append(reason);
    }
    options.append(row);
  }
  section.append(options);
  detail.append(section);
}

// Every number and explanation here is a Rust CommanderProfile field.
function renderCommander(armyId) {
  const profile = commanders.find((item) => item.armyId === armyId);
  if (!profile) return null;
  const block = document.createElement("div");
  block.className = "commander";

  const headline = document.createElement("p");
  const progress = profile.nextLevelExperience == null
    ? `${profile.experience} XP, highest level`
    : `${profile.experience}/${profile.nextLevelExperience} XP`;
  headline.textContent = `Commander ${profile.name} · command ${profile.effectiveCommand} · level ${profile.level} (${progress})`;

  const sources = document.createElement("p");
  sources.className = "army-status";
  sources.textContent = `Command: ${profile.commandSources
    .map((source, index) => `${source.label} ${index > 0 && source.points > 0 ? "+" : ""}${source.points}`)
    .join(", ")}`;

  const record = document.createElement("p");
  record.className = "army-status";
  record.textContent = `${profile.record.battles} battles · ${profile.record.victories} victories · ${profile.record.defeats} defeats`;
  block.append(headline, sources, record);

  if (profile.traits.length) {
    const traits = document.createElement("ul");
    traits.className = "commander-traits";
    for (const trait of profile.traits) {
      const item = document.createElement("li");
      item.textContent = `${trait.name}: ${trait.effect}. ${trait.source}.`;
      item.title = trait.description;
      traits.append(item);
    }
    block.append(traits);
  }
  return block;
}

function renderProvinceDetail() {
  const province = campaign.provinces.find((item) => item.id === selectedProvinceId);
  detail.replaceChildren();

  if (!province) {
    detail.textContent = "Select a province on the map.";
    return;
  }

  const title = document.createElement("h2");
  title.textContent = province.name;

  const owner = document.createElement("p");
  owner.textContent = `Ruled by ${factionName(province.owner)}. Wealth ${province.wealth}.`;

  const neighbors = document.createElement("p");
  const neighborNames = province.neighbors.map(provinceName).join(", ");
  neighbors.textContent = `Borders: ${neighborNames || "none"}.`;

  detail.append(title, owner, neighbors);

  for (const army of armyInProvince(province.id)) {
    const armyCard = document.createElement("div");
    armyCard.className = "army";

    const armyText = document.createElement("p");
    armyText.textContent = `${factionName(army.owner)} army: ${army.levy} levy · ${army.spearmen} spearmen · ${army.archers} archers · ${army.knights} knights`;

    const movementStatus = document.createElement("p");
    movementStatus.className = "army-status";
    movementStatus.textContent = army.movedThisTurn ? "Movement spent this turn." : "Movement available if Rust permits it.";

    const selectArmyButton = document.createElement("button");
    selectArmyButton.type = "button";
    selectArmyButton.className = "army-select";
    selectArmyButton.disabled = campaignBusy || Boolean(campaignWinner) || army.owner !== playerFaction;
    selectArmyButton.textContent = army.owner !== playerFaction
      ? "Opponent army"
      : army.id === selectedArmyId
        ? "Army selected"
        : "Issue movement order";
    selectArmyButton.addEventListener("click", () => selectArmy(army.id));

    armyCard.append(armyText, movementStatus);
    const commander = renderCommander(army.id);
    if (commander) armyCard.append(commander);
    armyCard.append(selectArmyButton);
    detail.append(armyCard);
  }

  if (selectedArmyId) {
    const orderHint = document.createElement("p");
    orderHint.className = "order-hint";
    orderHint.textContent = legalDestinationIds.length
      ? "Rust has marked the highlighted provinces as legal destinations."
      : "Rust returned no legal destinations for the selected army.";
    detail.append(orderHint);
  }

  renderSettlement(province);
  renderTaxation(province);
  renderBuildings(province);
  renderRecruitment(province);
}

function renderMap() {
  map.replaceChildren();

  for (const province of campaign.provinces) {
    const isLegalDestination = legalDestinationIds.includes(province.id);
    const button = document.createElement("button");
    button.type = "button";
    button.className = `province owner-${province.owner}${isLegalDestination ? " legal-destination" : ""}`;
    button.dataset.province = province.id;
    button.disabled = campaignBusy;
    button.setAttribute("aria-pressed", String(province.id === selectedProvinceId));

    const name = document.createElement("strong");
    name.textContent = province.name;

    const owner = document.createElement("span");
    owner.textContent = factionName(province.owner);

    const armies = armyInProvince(province.id);
    const force = document.createElement("small");
    force.textContent = armies.length === 0 ? "No field army" : `${armies.length} field army`;

    button.append(name, owner, force);
    if (isLegalDestination) {
      const legal = document.createElement("small");
      legal.className = "legal-label";
      legal.textContent = "Legal move";
      button.append(legal);
    }

    button.addEventListener("click", async () => {
      if (campaignBusy) return;
      if (selectedArmyId && isLegalDestination) {
        await moveSelectedArmy(province.id);
        return;
      }

      selectedProvinceId = province.id;
      clearMovementSelection();
      await refreshRecruitmentOptions();
      renderCampaign();
    });
    map.append(button);
  }
}

function renderPendingBattle() {
  const battle = campaign.pendingBattle;
  pendingBattle.hidden = !battle;
  pendingBattleDetail.replaceChildren();

  if (!battle) return;

  const text = document.createElement("p");
  text.textContent = `${factionName(battle.attackerFaction)} has marched from ${provinceName(battle.fromProvince)} into ${provinceName(battle.targetProvince)}, held by ${factionName(battle.defenderFaction)}.`;

  const note = document.createElement("p");
  note.className = "battle-note";
  note.textContent = campaign.pendingTacticalResult
    ? "Your battle is complete. Apply its outcome to continue the campaign."
    : "Lead your army into battle, or choose a seed for Auto-resolve. Unfinished battles return to this choice.";
  fightBattleButton.textContent = campaign.pendingTacticalResult ? "Apply battle outcome" : "Fight";

  pendingBattleDetail.append(text, note);
  if (campaign.pendingTacticalResult) return;
  // Whether this is a siege comes from the Rust battle seed, which derives the
  // fortification profile from the province's walls and definition.
  const key = pendingBattleKey(battle);
  if (pendingSiegeKey !== key) {
    refreshPendingSiegeProfile(key);
    return;
  }
  if (pendingSiegeProfile) {
    const siege = document.createElement("p");
    siege.className = "battle-note";
    siege.dataset.siegeLimitation = "closed-gate";
    siege.dataset.siegeProfile = pendingSiegeProfile;
    siege.textContent = `${provinceName(battle.targetProvince)} is fortified and its gate stays closed: assaults cannot breach it yet, so a played siege can only be withdrawn. Auto-resolve decides the siege.`;
    pendingBattleDetail.append(siege);
  }
}

// A replaced campaign may repeat the same battle identity with other walls.
function resetPendingSiegeProfile() {
  pendingSiegeEpoch += 1;
  pendingSiegeKey = undefined;
  pendingSiegeProfile = null;
}

function pendingBattleKey(battle) {
  return `${campaign.turn}:${battle.attackerArmyId}:${battle.fromProvince}:${battle.targetProvince}`;
}

async function refreshPendingSiegeProfile(key) {
  const epoch = pendingSiegeEpoch;
  let seed;
  try {
    seed = await invoke("pending_tactical_battle_seed");
  } catch {
    return;
  }
  const battle = campaign.pendingBattle;
  if (
    epoch !== pendingSiegeEpoch ||
    !battle ||
    campaign.pendingTacticalResult ||
    pendingBattleKey(battle) !== key
  ) return;
  const profile = seed.battlefieldProfile;
  pendingSiegeProfile = profile?.kind === "siege" ? profile.fortification : null;
  pendingSiegeKey = key;
  renderPendingBattle();
}

function renderBattleReport() {
  const tactical = campaign.tacticalBattleReports?.at(-1);
  if (tactical) {
    battleReport.hidden = false;
    battleReportDetail.replaceChildren();
    const winner = tactical.result.winner;
    const seed = tactical.result.seed;
    const headline = document.createElement("strong");
    headline.textContent = winner
      ? `${factionName(seed[winner].factionId)} won at ${provinceName(seed.targetProvince)}.`
      : `The battle at ${provinceName(seed.targetProvince)} ended in a draw.`;
    battleReportDetail.append(headline);
    const mode = document.createElement("p");
    mode.textContent = tactical.result.autoResolveSeed == null
      ? "Fought on the battlefield." : `Auto-resolve · seed ${tactical.result.autoResolveSeed}`;
    battleReportDetail.append(mode);
    const kinds = { levy: "Levy", spearmen: "Spearmen", archers: "Archers", knights: "Knights" };
    for (const army of tactical.result.armies) {
      const row = document.createElement("p");
      row.textContent = `${army.sourceArmyId}: ${army.units.map((unit) => `${kinds[unit.kind]} ${unit.survivingSoldiers} remain, ${unit.casualties} lost`).join(" · ")}`;
      battleReportDetail.append(row);
    }
    const consequence = document.createElement("p");
    consequence.textContent = tactical.capturedProvince
      ? `${provinceName(tactical.capturedProvince)} captured.` : "Province ownership unchanged.";
    battleReportDetail.append(consequence);
    for (const retreat of tactical.retreats) {
      const row = document.createElement("p");
      row.textContent = `${retreat.sourceArmyId} retreated to ${provinceName(retreat.toProvince)}.`;
      battleReportDetail.append(row);
    }
    for (const surrender of tactical.surrenders) {
      const row = document.createElement("p");
      row.textContent = `${surrender.sourceArmyId} surrendered; no friendly retreat was available.`;
      battleReportDetail.append(row);
    }
    for (const outcome of tactical.commanders ?? []) {
      const row = document.createElement("p");
      const traits = outcome.newTraits?.length ? ` New traits: ${outcome.newTraits.join(", ")}.` : "";
      row.textContent = outcome.fate === "killed"
        ? `${outcome.commanderName} fell in battle after ${outcome.casualtyPercent}% losses.`
        : outcome.fate === "captured"
          ? `${outcome.commanderName} was captured with his army.`
          : `${outcome.commanderName} gained ${outcome.experienceGained} experience (level ${outcome.level}).${traits}`;
      battleReportDetail.append(row);
    }
    return;
  }
  const report = campaign.battleReports?.at(-1);
  battleReport.hidden = !report;
  battleReportDetail.replaceChildren();

  if (!report) return;

  const headline = document.createElement("strong");
  headline.textContent = report.outcome === "attackerVictory"
    ? `${factionName(report.attackerFaction)} won at ${provinceName(report.targetProvince)}.`
    : `${factionName(report.defenderFaction)} held ${provinceName(report.targetProvince)}.`;

  const seed = document.createElement("p");
  seed.textContent = `Seed ${report.seed} · defender modifier ${report.defenderModifierPercent}% · scores ${report.attackerScore} / ${report.defenderScore}`;

  const attacker = document.createElement("p");
  attacker.textContent = `Attacker: ${rosterText(report.attackerBefore)} → ${rosterText(report.attackerAfter)} · ${report.attackerCasualtyPercent}% casualty rule`;

  const defender = document.createElement("p");
  defender.textContent = `Defender: ${rosterText(report.defenderBefore)} → ${rosterText(report.defenderAfter)} · ${report.defenderCasualtyPercent}% casualty rule`;

  const result = document.createElement("p");
  result.textContent = report.captured
    ? `Province captured.${report.defenderRetreatProvince ? ` Defenders retreated to ${provinceName(report.defenderRetreatProvince)}.` : " No defender retreat was available."}`
    : "Province remained with the defender.";

  battleReportDetail.append(headline, seed, attacker, defender, result);
}

function courtCharacterText(character) {
  const place = character.armyId
    ? `leads ${character.armyId} in ${provinceName(character.province)}`
    : "at court";
  return `${character.name} · command ${character.effectiveCommand} · ${place}`;
}

function courtButton(label, disabled, onClick) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "secondary";
  button.textContent = label;
  button.disabled = disabled;
  button.addEventListener("click", onClick);
  return button;
}

function renderCourt() {
  courtDetail.replaceChildren();
  if (!court) {
    courtDetail.textContent = "Loading Rust court state…";
    return;
  }
  const locked = campaignBusy
    || Boolean(campaignWinner)
    || Boolean(campaign.pendingBattle)
    || campaign.activeFaction !== playerFaction;

  const ruler = document.createElement("p");
  ruler.textContent = court.ruler
    ? `Ruler: ${courtCharacterText(court.ruler)}`
    : "The throne is empty.";
  courtDetail.append(ruler);

  if (court.crisis) {
    const { crisis } = court;
    const warning = document.createElement("p");
    warning.className = "court-crisis";
    warning.textContent = `Succession crisis since turn ${crisis.startedTurn}: the lords withhold levies. `
      + (crisis.claimants.length
        ? `The strongest claimant is crowned unopposed in ${crisis.turnsRemaining} of your turns, or back one now for ${crisis.settlementCost} gold.`
        : `With no claimant left, a regent takes power in ${crisis.turnsRemaining} of your turns.`);
    courtDetail.append(warning);
    const list = document.createElement("ul");
    list.className = "court-list";
    for (const claimant of crisis.claimants) {
      const item = document.createElement("li");
      item.append(
        courtCharacterText(claimant),
        " ",
        courtButton("Back claimant", locked, () => runCourtCommand("resolve_succession_crisis", { claimantId: claimant.id })),
      );
      list.append(item);
    }
    courtDetail.append(list);
    return;
  }

  const heirs = document.createElement("ol");
  heirs.className = "court-list";
  for (const heir of court.heirs) {
    const item = document.createElement("li");
    item.textContent = `Heir: ${courtCharacterText(heir)}`;
    heirs.append(item);
  }
  if (!court.heirs.length) {
    const item = document.createElement("li");
    item.textContent = "No heir: the ruler's death would start a succession crisis.";
    heirs.append(item);
  }
  courtDetail.append(heirs);

  if (court.heirCandidates.length) {
    const candidates = document.createElement("ul");
    candidates.className = "court-list";
    for (const candidate of court.heirCandidates) {
      const item = document.createElement("li");
      item.append(
        courtCharacterText(candidate),
        " ",
        courtButton("Name first heir", locked, () => runCourtCommand("designate_heir", { characterId: candidate.id })),
      );
      candidates.append(item);
    }
    courtDetail.append(candidates);
  }
}

async function refreshCourt() {
  court = invoke && campaign && playerFaction
    ? await invoke("faction_court", { factionId: playerFaction })
    : undefined;
}

async function runCourtCommand(command, args) {
  if (!invoke || campaignWinner || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke(command, args);
    await refreshCampaignWinner();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

function renderChronicle() {
  chronicle.replaceChildren();
  for (const entry of [...campaign.log].reverse().slice(0, 8)) {
    const item = document.createElement("li");
    item.textContent = entry;
    chronicle.append(item);
  }
}

function renderDiplomacyPanel() {
  renderDiplomacy(diplomacyDetail, diplomacy, {
    busy: campaignBusy || Boolean(campaignWinner),
    factionName,
    onCommand: runDiplomaticCommand,
  });
}

async function refreshDiplomacy() {
  diplomacy = invoke && campaign ? await invoke("faction_diplomacy") : undefined;
}

async function runDiplomaticCommand(command) {
  if (!invoke || campaignWinner || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("diplomatic_command", { command });
    await refreshCampaignWinner();
    clearMovementSelection();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

function syncCampaignActions() {
  endTurnButton.disabled = campaignBusy
    || Boolean(campaign?.pendingBattle)
    || Boolean(campaignWinner)
    || campaign?.activeFaction !== playerFaction;
  fightBattleButton.disabled = campaignBusy || !campaign?.pendingBattle || Boolean(campaignWinner);
  resolveBattleButton.disabled = campaignBusy || !campaign?.pendingBattle || Boolean(campaignWinner) || Boolean(campaign?.pendingTacticalResult);
  battleSeedInput.disabled = campaignBusy || !campaign?.pendingBattle || Boolean(campaignWinner) || Boolean(campaign?.pendingTacticalResult);
  newCampaignButton.disabled = campaignBusy;
  playerFactionSelect.disabled = campaignBusy;
  saveCampaignButton.disabled = campaignBusy || !campaign || !invoke;
  loadCampaignButton.disabled = campaignBusy || !invoke;
}

function renderCampaign() {
  renderSummary();
  renderEconomy();
  renderCampaignOutcome();
  renderMap();
  renderProvinceDetail();
  renderPendingBattle();
  renderBattleReport();
  renderCourt();
  renderChronicle();
  renderDiplomacyPanel();
  syncCampaignActions();
}

function reportError(error) {
  errorBox.hidden = false;
  errorBox.textContent = String(error);
}

function setSaveStatus(message) {
  saveStatus.textContent = message;
}

function setCampaignBusy(busy) {
  campaignBusy = busy;
  if (busy) recruitmentRequestId += 1;
  views.campaign.setAttribute("aria-busy", String(busy));
  if (campaign) renderCampaign();
  else syncCampaignActions();
}

function clearMovementSelection() {
  selectedArmyId = undefined;
  legalDestinationIds = [];
}

async function refreshCampaignWinner() {
  campaignWinner = invoke ? await invoke("campaign_winner") : undefined;
  await refreshEconomy();
  await refreshDiplomacy();
}

async function refreshEconomy() {
  economy = invoke && campaign && !campaignWinner
    ? await invoke("economy_overview")
    : undefined;
}

async function refreshRecruitmentOptions() {
  await refreshCourt();
  const requestId = ++recruitmentRequestId;
  if (!invoke || !campaign || !selectedProvinceId || campaignWinner) {
    recruitmentOptions = [];
    recruitmentProvinceId = undefined;
    settlementOption = undefined;
    taxation = undefined;
    construction = undefined;
    commanders = [];
    return;
  }

  const requestedProvinceId = selectedProvinceId;
  const [options, settlement, taxes, buildings, leaders] = await Promise.all([
    invoke("recruitment_options", {
      provinceId: requestedProvinceId,
    }),
    invoke("settlement_upgrade_option", { provinceId: requestedProvinceId }),
    invoke("province_taxation", { provinceId: requestedProvinceId }),
    invoke("construction_options", { provinceId: requestedProvinceId }),
    invoke("province_commanders", { provinceId: requestedProvinceId }),
  ]);
  if (
    requestId !== recruitmentRequestId ||
    requestedProvinceId !== selectedProvinceId
  ) {
    return;
  }

  recruitmentOptions = options;
  settlementOption = settlement;
  taxation = taxes;
  construction = buildings;
  commanders = leaders;
  recruitmentProvinceId = requestedProvinceId;
}

async function ensureCampaignLoaded() {
  if (campaign) return;
  if (!invoke) {
    throw new Error("Campaign mode uses the Rust game core through Tauri. Run the app with `cargo tauri dev`.");
  }

  [campaign, playerFaction, campaignWinner] = await Promise.all([
    invoke("campaign_state"),
    invoke("campaign_player_faction"),
    invoke("campaign_winner"),
  ]);
  playerFactionSelect.value = playerFaction;
  selectedProvinceId = campaign.provinces.find((province) => province.owner === playerFaction)?.id
    ?? campaign.provinces[0]?.id;
  await Promise.all([refreshRecruitmentOptions(), refreshEconomy(), refreshDiplomacy()]);
  renderCampaign();
}

async function selectArmy(armyId) {
  if (!invoke || campaignWinner || campaignBusy) return;

  errorBox.hidden = true;
  try {
    legalDestinationIds = await invoke("legal_army_destinations", { armyId });
    selectedArmyId = armyId;
    const army = campaign.armies.find((item) => item.id === armyId);
    selectedProvinceId = army?.province ?? selectedProvinceId;
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    clearMovementSelection();
    renderCampaign();
    reportError(error);
  }
}

async function moveSelectedArmy(destination) {
  if (!invoke || !selectedArmyId || campaignWinner || campaignBusy) return;

  const armyId = selectedArmyId;
  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("move_army", { armyId, destination });
    if (campaign.pendingBattle) setSaveStatus("Pending battle autosaved. Fight or Auto-resolve can resume after loading.");
    await refreshCampaignWinner();
    selectedProvinceId = destination;
    clearMovementSelection();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function queueRecruitment(provinceId, unit) {
  if (!invoke || campaignWinner || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("queue_recruitment", { provinceId, unit });
    await refreshCampaignWinner();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function queueConstruction(provinceId, building) {
  if (!invoke || campaignWinner || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("queue_construction", { provinceId, building });
    await refreshCampaignWinner();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function queueSettlementUpgrade(provinceId) {
  if (!invoke || campaignWinner || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("queue_settlement_upgrade", { provinceId });
    await refreshCampaignWinner();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function setTaxPolicy(provinceId, policy) {
  if (!invoke || campaignWinner || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("set_tax_policy", { provinceId, policy });
    await refreshCampaignWinner();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

function openBrowserCampaignBattle(seed) {
  return new Promise((resolve) => {
    let finished = false;
    function finish(document) {
      if (finished) return;
      finished = true;
      window.removeEventListener("message", receive);
      exitCampaignBattleButton.removeEventListener("click", exit);
      campaignBattleDialog.removeEventListener("cancel", exit);
      campaignBattleDialog.close();
      campaignBattleFrame.removeAttribute("src");
      resolve(document);
    }
    function exit(event) {
      event?.preventDefault();
      finish(null);
    }
    function receive(event) {
      if (event.origin !== window.location.origin || event.source !== campaignBattleFrame.contentWindow) return;
      if (event.data?.kind === "medieval-campaign-battle-ready") {
        campaignBattleFrame.contentWindow.postMessage({ kind: "medieval-campaign-battle-start", seed }, window.location.origin);
      } else if (event.data?.kind === "medieval-campaign-battle-finished" && typeof event.data.document === "string") {
        finish(event.data.document);
      } else if (event.data?.kind === "medieval-campaign-battle-exit") {
        finish(null);
      }
    }
    window.addEventListener("message", receive);
    exitCampaignBattleButton.addEventListener("click", exit);
    campaignBattleDialog.addEventListener("cancel", exit);
    const url = new URL("battle.html", window.location.href);
    url.searchParams.set("campaign", "1");
    campaignBattleFrame.src = url.href;
    campaignBattleDialog.showModal();
  });
}

async function fightPendingBattle() {
  if (!invoke || !campaign?.pendingBattle || campaignWinner || campaignBusy) return;
  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    if (campaign.pendingTacticalResult) {
      campaign = await invoke("finish_reconciled_tactical_battle");
    } else {
      const seed = await invoke("pending_tactical_battle_seed");
      const document = window.__MEDIEVAL_RUNTIME__ === "wasm"
        ? await openBrowserCampaignBattle(seed)
        : await openCampaignBattle(seed);
      if (document === null) return;
      campaign = await invoke("apply_tactical_battle_result", { document });
    }
    setSaveStatus("Battle outcome autosaved.");
    await refreshCampaignWinner();
    const report = campaign.tacticalBattleReports?.at(-1);
    if (report) selectedProvinceId = report.result.seed.targetProvince;
    clearMovementSelection();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function resolvePendingBattle() {
  if (!invoke || !campaign?.pendingBattle || campaignWinner || campaignBusy) return;

  const seed = Number(battleSeedInput.value);
  if (!Number.isSafeInteger(seed) || seed < 0) {
    reportError("Battle seed must be a non-negative safe integer.");
    return;
  }

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("resolve_pending_battle", { seed });
    setSaveStatus("Battle outcome autosaved.");
    await refreshCampaignWinner();
    const report = campaign.battleReports?.at(-1);
    if (report) selectedProvinceId = report.targetProvince;
    clearMovementSelection();
    await refreshRecruitmentOptions();
    renderCampaign();
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function saveCampaign() {
  if (!invoke || !campaign || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    await invoke("save_campaign");
    setSaveStatus(`Saved ${campaign.year}, turn ${campaign.turn}.`);
  } catch (error) {
    setSaveStatus("Save failed.");
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function loadCampaign() {
  if (!invoke || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("load_campaign");
    resetPendingSiegeProfile();
    [playerFaction, campaignWinner] = await Promise.all([
      invoke("campaign_player_faction"),
      invoke("campaign_winner"),
    ]);
    playerFactionSelect.value = playerFaction;
    clearMovementSelection();
    selectedProvinceId = campaign.provinces.find((province) => province.owner === playerFaction)?.id
      ?? campaign.provinces[0]?.id;
    await Promise.all([refreshRecruitmentOptions(), refreshEconomy(), refreshDiplomacy()]);
    renderCampaign();
    setSaveStatus(`Loaded ${campaign.year}, turn ${campaign.turn}.`);
  } catch (error) {
    setSaveStatus("Load failed; current campaign kept unchanged.");
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function endPlayerTurn() {
  if (!invoke || campaignWinner || campaign?.pendingBattle || campaignBusy) return;

  const seed = campaign.turn;
  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("end_player_turn", { seed });
    await refreshCampaignWinner();
    clearMovementSelection();
    if (!campaign.provinces.some((province) => province.id === selectedProvinceId)) {
      selectedProvinceId = campaign.provinces[0]?.id;
    }
    await refreshRecruitmentOptions();
    renderCampaign();
    setSaveStatus(`Autosaved ${campaign.year}, turn ${campaign.turn}.`);
  } catch (error) {
    setSaveStatus("Turn did not commit because its autosave did not complete.");
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

async function startNewCampaign() {
  if (!invoke || campaignBusy) return;

  const requestedFaction = playerFactionSelect.value;
  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke("start_new_campaign", { playerFaction: requestedFaction });
    resetPendingSiegeProfile();
    playerFaction = requestedFaction;
    campaignWinner = undefined;
    clearMovementSelection();
    selectedProvinceId = campaign.provinces.find((province) => province.owner === playerFaction)?.id
      ?? campaign.provinces[0]?.id;
    await refreshCampaignWinner();
    await refreshRecruitmentOptions();
    renderCampaign();
    setSaveStatus("New campaign started; save manually or end the turn to autosave.");
  } catch (error) {
    reportError(error);
  } finally {
    setCampaignBusy(false);
  }
}

campaignButton.addEventListener("click", async () => {
  showView("campaign");
  try {
    await ensureCampaignLoaded();
  } catch (error) {
    reportError(error);
  }
});

onlineButton.addEventListener("click", () => showView("online"));
for (const button of document.querySelectorAll("[data-back-to-menu]")) {
  button.addEventListener("click", () => showView("menu"));
}

fightBattleButton.addEventListener("click", fightPendingBattle);
resolveBattleButton.addEventListener("click", resolvePendingBattle);
saveCampaignButton.addEventListener("click", saveCampaign);
loadCampaignButton.addEventListener("click", loadCampaign);
endTurnButton.addEventListener("click", endPlayerTurn);
newCampaignButton.addEventListener("click", startNewCampaign);

showView("menu");