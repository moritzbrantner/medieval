// Presents the last battle's Rust-owned report. Outcomes, casualties and
// commander fates are core results; nothing here is calculated.

const UNIT_NAMES = { levy: "Levy", spearmen: "Spearmen", archers: "Archers", knights: "Knights" };

function rosterText(roster) {
  return `${roster.levy} levy · ${roster.spearmen} spearmen · ${roster.archers} archers · ${roster.knights} knights`;
}

function renderTacticalReport(container, tactical, { factionName, provinceName }) {
  const winner = tactical.result.winner;
  const seed = tactical.result.seed;
  const headline = document.createElement("strong");
  headline.textContent = winner
    ? `${factionName(seed[winner].factionId)} won at ${provinceName(seed.targetProvince)}.`
    : `The battle at ${provinceName(seed.targetProvince)} ended in a draw.`;
  container.append(headline);
  const mode = document.createElement("p");
  mode.textContent = tactical.result.autoResolveSeed == null
    ? "Fought on the battlefield." : `Auto-resolve · seed ${tactical.result.autoResolveSeed}`;
  container.append(mode);
  for (const army of tactical.result.armies) {
    const row = document.createElement("p");
    row.textContent = `${army.sourceArmyId}: ${army.units.map((unit) => `${UNIT_NAMES[unit.kind]} ${unit.survivingSoldiers} remain, ${unit.casualties} lost`).join(" · ")}`;
    container.append(row);
  }
  const consequence = document.createElement("p");
  consequence.textContent = tactical.capturedProvince
    ? `${provinceName(tactical.capturedProvince)} captured.` : "Province ownership unchanged.";
  container.append(consequence);
  for (const retreat of tactical.retreats) {
    const row = document.createElement("p");
    row.textContent = `${retreat.sourceArmyId} retreated to ${provinceName(retreat.toProvince)}.`;
    container.append(row);
  }
  for (const surrender of tactical.surrenders) {
    const row = document.createElement("p");
    row.textContent = `${surrender.sourceArmyId} surrendered; no friendly retreat was available.`;
    container.append(row);
  }
  for (const outcome of tactical.commanders ?? []) {
    const row = document.createElement("p");
    const traits = outcome.newTraits?.length ? ` New traits: ${outcome.newTraits.join(", ")}.` : "";
    row.textContent = outcome.fate === "killed"
      ? `${outcome.commanderName} fell in battle after ${outcome.casualtyPercent}% losses.`
      : outcome.fate === "captured"
        ? `${outcome.commanderName} was captured with his army.`
        : `${outcome.commanderName} gained ${outcome.experienceGained} experience (level ${outcome.level}).${traits}`;
    container.append(row);
  }
}

function renderCampaignReport(container, report, { factionName, provinceName }) {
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

  container.append(headline, seed, attacker, defender, result);
}

/** Shows the last battle and returns whether there was one. */
export function renderBattleReport(container, campaign, names) {
  container.replaceChildren();
  const tactical = campaign.tacticalBattleReports?.at(-1);
  if (tactical) {
    renderTacticalReport(container, tactical, names);
    return true;
  }
  const report = campaign.battleReports?.at(-1);
  if (report) renderCampaignReport(container, report, names);
  return Boolean(report);
}
