// Presents one province: its armies and commanders, settlement, taxes,
// buildings and recruitment. Costs, unlocks and refusals are Rust projections;
// orders go back through `view.actions`.

function renderRecruitment(detail, province, { campaign, campaignWinner, campaignBusy, options: loaded, actions }) {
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

  if (!loaded) {
    const loading = document.createElement("p");
    loading.className = "recruitment-note";
    loading.textContent = "Loading Rust recruitment options…";
    section.append(loading);
    detail.append(section);
    return;
  }

  const options = document.createElement("div");
  options.className = "recruitment-options";

  for (const option of loaded.recruitment) {
    const row = document.createElement("div");
    row.className = "recruitment-option";

    const button = document.createElement("button");
    button.type = "button";
    button.disabled = campaignBusy || !option.available;
    button.textContent = `${option.label} · ${option.soldiers} · ${option.cost} gold`;
    button.addEventListener("click", () => actions.queueRecruitment(province.id, option.unit));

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

function renderSettlement(detail, province, { campaignWinner, campaignBusy, options: loaded, actions }) {
  const settlementOption = loaded?.settlement;
  const section = document.createElement("section");
  section.className = "recruitment settlement";

  const eyebrow = document.createElement("p");
  eyebrow.className = "eyebrow";
  eyebrow.textContent = "Settlement";
  section.append(eyebrow);

  if (!settlementOption) {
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
    button.addEventListener("click", () => actions.queueSettlementUpgrade(province.id));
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

function renderTaxation(detail, province, { campaignWinner, campaignBusy, options: loaded, actions }) {
  const taxation = loaded?.taxation;
  const section = document.createElement("section");
  section.className = "recruitment taxation";

  const eyebrow = document.createElement("p");
  eyebrow.className = "eyebrow";
  eyebrow.textContent = "Taxation";
  section.append(eyebrow);

  if (!taxation) {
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
    button.addEventListener("click", () => actions.setTaxPolicy(province.id, option.spec.policy));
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

function renderBuildings(detail, province, { campaignWinner, campaignBusy, options: loaded, actions }) {
  const construction = loaded?.construction;
  const section = document.createElement("section");
  section.className = "recruitment buildings";

  const eyebrow = document.createElement("p");
  eyebrow.className = "eyebrow";
  eyebrow.textContent = "Buildings";
  section.append(eyebrow);

  if (!construction) {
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
      button.addEventListener("click", () => actions.queueConstruction(province.id, option.building));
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
function renderCommander(armyId, commanders) {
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

/**
 * Shows one province with its armies and every order it accepts. `view.options`
 * holds the Rust projections of this province, undefined until they arrive.
 */
export function renderProvince(detail, province, view) {
  const {
    campaign, playerFaction, campaignWinner, campaignBusy, commanders,
    selectedArmyId, legalDestinationIds, factionName, provinceName, actions,
  } = view;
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

  for (const army of campaign.armies.filter((item) => item.province === province.id)) {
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
    selectArmyButton.addEventListener("click", () => actions.selectArmy(army.id));

    armyCard.append(armyText, movementStatus);
    const commander = renderCommander(army.id, commanders);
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

  renderSettlement(detail, province, view);
  renderTaxation(detail, province, view);
  renderBuildings(detail, province, view);
  renderRecruitment(detail, province, view);
}
