import { openCampaignBattle } from "./native-battle.js";
import { renderBattleReport } from "./battle-report.js";
import { renderCourt } from "./court.js";
import { renderDiplomacy } from "./diplomacy.js";
import { forecastText, renderEconomy } from "./economy.js";
import { renderProvince } from "./province.js";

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
const economySection = document.querySelector("#economy");
const economyDetail = document.querySelector("#economy-detail");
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
// The Rust projections of one province: { provinceId, recruitment, settlement,
// taxation, construction, commanders }.
let provinceOptions;
let provinceRequestId = 0;
let court;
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

function renderSummary() {
  const faction = activeFaction();
  const battleSuffix = campaign.pendingBattle ? " · Battle pending" : "";
  const treasury = faction ? ` · ${faction.treasury} gold` : "";
  const turnOwner = campaignWinner
    ? " · Campaign complete"
    : campaign.activeFaction === playerFaction
      ? " · Your turn"
      : " · Opponent turn";
  summary.textContent = `${campaign.year} · Turn ${campaign.turn} · ${faction?.name ?? campaign.activeFaction}${treasury}${battleSuffix}${turnOwner}${campaignWinner ? "" : forecastText(economy)}`;
}

function renderEconomyPanel() {
  economySection.hidden = !economy || Boolean(campaignWinner);
  economyDetail.replaceChildren();
  if (!economySection.hidden) renderEconomy(economyDetail, economy, { provinceName });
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

function renderProvincePanel() {
  const province = campaign.provinces.find((item) => item.id === selectedProvinceId);
  renderProvince(detail, province, {
    campaign,
    playerFaction,
    campaignWinner,
    campaignBusy,
    selectedArmyId,
    legalDestinationIds,
    commanders: provinceOptions?.commanders ?? [],
    options: provinceOptions?.provinceId === province?.id ? provinceOptions : undefined,
    factionName,
    provinceName,
    actions: { selectArmy, queueRecruitment, queueConstruction, queueSettlementUpgrade, setTaxPolicy },
  });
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
      await refreshProvinceOptions();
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

async function refreshCourt() {
  court = invoke && campaign && playerFaction
    ? await invoke("faction_court", { factionId: playerFaction })
    : undefined;
}

function renderCourtPanel() {
  renderCourt(courtDetail, court, {
    locked: campaignBusy
      || Boolean(campaignWinner)
      || Boolean(campaign.pendingBattle)
      || campaign.activeFaction !== playerFaction,
    provinceName,
    onCommand: runCourtCommand,
  });
}

async function runCourtCommand(command, args) {
  if (!invoke || campaignWinner || campaignBusy) return;

  setCampaignBusy(true);
  errorBox.hidden = true;
  try {
    campaign = await invoke(command, args);
    await refreshCampaignWinner();
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
  renderEconomyPanel();
  renderCampaignOutcome();
  renderMap();
  renderProvincePanel();
  renderPendingBattle();
  battleReport.hidden = !renderBattleReport(battleReportDetail, campaign, { factionName, provinceName });
  renderCourtPanel();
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
  if (busy) provinceRequestId += 1;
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

async function refreshProvinceOptions() {
  await refreshCourt();
  const requestId = ++provinceRequestId;
  if (!invoke || !campaign || !selectedProvinceId || campaignWinner) {
    provinceOptions = undefined;
    return;
  }

  const requestedProvinceId = selectedProvinceId;
  const [recruitment, settlement, taxation, construction, commanders] = await Promise.all([
    invoke("recruitment_options", { provinceId: requestedProvinceId }),
    invoke("settlement_upgrade_option", { provinceId: requestedProvinceId }),
    invoke("province_taxation", { provinceId: requestedProvinceId }),
    invoke("construction_options", { provinceId: requestedProvinceId }),
    invoke("province_commanders", { provinceId: requestedProvinceId }),
  ]);
  if (
    requestId !== provinceRequestId ||
    requestedProvinceId !== selectedProvinceId
  ) {
    return;
  }

  provinceOptions = {
    provinceId: requestedProvinceId,
    recruitment,
    settlement,
    taxation,
    construction,
    commanders,
  };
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
  await Promise.all([refreshProvinceOptions(), refreshEconomy(), refreshDiplomacy()]);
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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
    await Promise.all([refreshProvinceOptions(), refreshEconomy(), refreshDiplomacy()]);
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
    await refreshProvinceOptions();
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
    await refreshProvinceOptions();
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