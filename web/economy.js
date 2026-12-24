// Presents the Rust-owned treasury forecast. Every amount comes from
// `economy_overview`; this module only lays the lines out.

/** The turn summary's forecast, empty while there is none. */
export function forecastText(economy) {
  const forecast = economy?.forecast;
  if (!forecast) return "";
  const replenish = forecast.replenishmentCost ? `, −${forecast.replenishmentCost} replenishment` : "";
  const deserters = forecast.desertions.reduce((total, line) => total + line.deserters, 0);
  const desertion = forecast.upkeepUnpaid
    ? ` · Unpaid upkeep ${forecast.upkeepUnpaid}: ${deserters} soldiers will desert`
    : "";
  return ` · Next turn: +${forecast.income} income, −${forecast.upkeepPaid} upkeep${replenish} → ${forecast.treasuryAfter} gold${desertion}`;
}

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

function turnLabel(turn, nextTurn) {
  return turn <= nextTurn ? `turn ${turn} (next turn)` : `turn ${turn}`;
}

export function renderEconomy(container, economy, { provinceName }) {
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
    economy.construction.map((line) => `${line.label} in ${provinceName(line.provinceId)} · ${line.cost} · ready ${turnLabel(line.readyOnTurn, forecast.turn)}`),
  ));
  rows.push(economyRow(
    "Recruitment",
    economy.recruitmentUpkeep
      ? `${economy.recruitmentCommitted} · +${economy.recruitmentUpkeep}/turn`
      : `${economy.recruitmentCommitted}`,
    "Gold already spent on recruits still training, and the upkeep they will owe once they arrive.",
    economy.recruitment.map((line) => `${line.soldiers} ${line.label} in ${provinceName(line.provinceId)} · ${line.cost} · ready ${turnLabel(line.readyOnTurn, forecast.turn)} · upkeep ${line.upkeep}`),
  ));

  container.replaceChildren(...rows);
}
