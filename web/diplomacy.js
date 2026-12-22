// Presents the Rust-owned diplomacy projection. Legality, relations and
// proposal visibility all come from `faction_diplomacy`; this module only
// renders them and sends explicit commands back through `onCommand`.

const STATUS_LABELS = { war: "War", peace: "Peace", alliance: "Alliance" };

function termsText(terms) {
  if (terms.kind === "alliance") return "Alliance";
  return terms.tribute ? `Peace with ${terms.tribute} gold tribute` : "Peace";
}

function button(label, disabled, onClick, className) {
  const element = document.createElement("button");
  element.type = "button";
  element.textContent = label;
  element.disabled = disabled;
  if (className) element.className = className;
  element.addEventListener("click", onClick);
  return element;
}

function note(text) {
  const element = document.createElement("p");
  element.className = "settlement-note";
  element.textContent = text;
  return element;
}

function proposalRow(proposal, text, actions) {
  const row = document.createElement("li");
  row.className = "diplomacy-proposal";
  const label = document.createElement("span");
  label.textContent = text;
  row.append(label, ...actions);
  return row;
}

export function renderDiplomacy(container, view, { busy, factionName, onCommand }) {
  container.replaceChildren();
  if (!view) {
    container.append(note("Loading Rust diplomacy state…"));
    return;
  }

  const relations = document.createElement("ul");
  relations.className = "diplomacy-relations";
  for (const relation of view.relations) {
    const item = document.createElement("li");
    item.dataset.status = relation.status;
    const [first, second] = relation.factions.map(factionName);
    item.textContent = `${first} – ${second}: ${STATUS_LABELS[relation.status]} since turn ${relation.sinceTurn}`;
    relations.append(item);
  }
  container.append(relations);

  for (const counterpart of view.counterparts) {
    const section = document.createElement("div");
    section.className = "diplomacy-counterpart";
    const name = factionName(counterpart.faction);

    const actions = document.createElement("div");
    actions.className = "recruitment-options";
    if (counterpart.canProposePeace) {
      const tribute = document.createElement("input");
      tribute.type = "number";
      tribute.min = "0";
      tribute.step = "50";
      tribute.max = String(counterpart.maxTribute);
      tribute.value = "0";
      tribute.disabled = busy;
      tribute.setAttribute("aria-label", `Tribute offered to ${name}`);
      actions.append(
        tribute,
        button(`Offer peace to ${name}`, busy, () =>
          onCommand({
            kind: "propose",
            target: counterpart.faction,
            terms: { kind: "peace", tribute: Number(tribute.value) || 0 },
          }),
        ),
      );
    }
    if (counterpart.canProposeAlliance) {
      actions.append(
        button(`Offer alliance to ${name}`, busy, () =>
          onCommand({ kind: "propose", target: counterpart.faction, terms: { kind: "alliance" } }),
        ),
      );
    }
    if (counterpart.canDeclareWar) {
      actions.append(
        button(`Declare war on ${name}`, busy, () =>
          onCommand({ kind: "declareWar", target: counterpart.faction }), "secondary"),
      );
    }
    section.append(actions);
    if (counterpart.reason) section.append(note(counterpart.reason));
    container.append(section);
  }

  if (view.incoming.length || view.outgoing.length) {
    const proposals = document.createElement("ul");
    proposals.className = "diplomacy-proposals";
    for (const proposal of view.incoming) {
      proposals.append(
        proposalRow(proposal, `${factionName(proposal.from)} offers ${termsText(proposal.terms)}`, [
          button("Accept", busy, () => onCommand({ kind: "respond", proposalId: proposal.id, accept: true })),
          button("Reject", busy, () => onCommand({ kind: "respond", proposalId: proposal.id, accept: false }), "secondary"),
        ]),
      );
    }
    for (const proposal of view.outgoing) {
      proposals.append(
        proposalRow(proposal, `Awaiting ${factionName(proposal.to)}: ${termsText(proposal.terms)}`, [
          button("Withdraw", busy, () => onCommand({ kind: "withdraw", proposalId: proposal.id }), "secondary"),
        ]),
      );
    }
    container.append(proposals);
  }
}
