// Presents the Rust-owned court: ruler, heirs and a succession crisis. Who may
// inherit and what a claim costs comes from `faction_court`.

function courtCharacterText(character, provinceName) {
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

export function renderCourt(container, court, { locked, provinceName, onCommand }) {
  container.replaceChildren();
  if (!court) {
    container.textContent = "Loading Rust court state…";
    return;
  }

  const ruler = document.createElement("p");
  ruler.textContent = court.ruler
    ? `Ruler: ${courtCharacterText(court.ruler, provinceName)}`
    : "The throne is empty.";
  container.append(ruler);

  if (court.crisis) {
    const { crisis } = court;
    const warning = document.createElement("p");
    warning.className = "court-crisis";
    warning.textContent = `Succession crisis since turn ${crisis.startedTurn}: the lords withhold levies. `
      + (crisis.claimants.length
        ? `The strongest claimant is crowned unopposed in ${crisis.turnsRemaining} of your turns, or back one now for ${crisis.settlementCost} gold.`
        : `With no claimant left, a regent takes power in ${crisis.turnsRemaining} of your turns.`);
    container.append(warning);
    const list = document.createElement("ul");
    list.className = "court-list";
    for (const claimant of crisis.claimants) {
      const item = document.createElement("li");
      item.append(
        courtCharacterText(claimant, provinceName),
        " ",
        courtButton("Back claimant", locked, () => onCommand("resolve_succession_crisis", { claimantId: claimant.id })),
      );
      list.append(item);
    }
    container.append(list);
    return;
  }

  const heirs = document.createElement("ol");
  heirs.className = "court-list";
  for (const heir of court.heirs) {
    const item = document.createElement("li");
    item.textContent = `Heir: ${courtCharacterText(heir, provinceName)}`;
    heirs.append(item);
  }
  if (!court.heirs.length) {
    const item = document.createElement("li");
    item.textContent = "No heir: the ruler's death would start a succession crisis.";
    heirs.append(item);
  }
  container.append(heirs);

  if (court.heirCandidates.length) {
    const candidates = document.createElement("ul");
    candidates.className = "court-list";
    for (const candidate of court.heirCandidates) {
      const item = document.createElement("li");
      item.append(
        courtCharacterText(candidate, provinceName),
        " ",
        courtButton("Name first heir", locked, () => onCommand("designate_heir", { characterId: candidate.id })),
      );
      candidates.append(item);
    }
    container.append(candidates);
  }
}
