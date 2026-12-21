import { BATTLE_CONTENT_FINGERPRINT, BATTLE_CONTENT_MANIFEST } from "./battle-content-manifest.mjs";
import {
  PEER_SEED_GRACE_MS,
  SeedGatedStore,
  createBattleContentStore,
  formatBytes,
  originFetcher,
  syncBattleContent,
  verifiedPaths,
} from "./online-battle-content.mjs";
import { ContentChunkExchange } from "./vendor/multiplayer-setup-service/content-chunk-exchange.js";
import { ContentPeerPool } from "./vendor/multiplayer-setup-service/content-peer-pool.js";
import { ContentSeederDiscovery } from "./vendor/multiplayer-setup-service/content-seeder-discovery.js";
import { ContentSwarmDownloader } from "./vendor/multiplayer-setup-service/content-swarm-downloader.js";
import { sessionUploadBudget } from "./vendor/multiplayer-setup-service/content-upload-budget.js";
import { GameCommands } from "./vendor/multiplayer-setup-service/game-commands.js";
import { LobbySession } from "./vendor/multiplayer-setup-service/lobby-session.js";
import {
  BATTLE_LOCATIONS,
  MEDIEVAL_BATTLE_PROTOCOL,
  MEDIEVAL_READINESS_COMMAND,
  MEDIEVAL_RELEASE,
  ONLINE_BATTLE_STATES,
  battleLocationFromUrl,
  buildInviteUrl,
  canStartBattle,
  createReadinessMessage,
  inspectReadinessMessage,
  lobbyCodeFromUrl,
  normalizeBattleLocation,
  normalizeLobbyCode,
} from "./online-battle-model.mjs";

const DEFAULT_SETUP_API = "http://127.0.0.1:8787";
const stateSet = new Set(ONLINE_BATTLE_STATES);
const commandChannels = new WeakMap();

const hostButton = document.querySelector("#host-battle");
const joinButton = document.querySelector("#join-battle");
const lobbyCodeInput = document.querySelector("#lobby-code");
const inviteDetails = document.querySelector("#lobby-invite");
const displayCode = document.querySelector("#lobby-display-code");
const inviteLink = document.querySelector("#invite-link");
const copyInviteButton = document.querySelector("#copy-invite");
const copyNotice = document.querySelector("#copy-notice");
const leaveButton = document.querySelector("#leave-lobby");
const startButton = document.querySelector("#start-battle");
const statusBox = document.querySelector("#online-status");
const statusLabel = document.querySelector("#online-status-label");
const statusTitle = document.querySelector("#online-status-title");
const statusDetail = document.querySelector("#online-status-detail");
const localRelease = document.querySelector("#local-release");
const peerRelease = document.querySelector("#peer-release");
const battleGateNote = document.querySelector("#battle-gate-note");
const battleLocationSelect = document.querySelector("#online-battle-location");
const contentBox = document.querySelector("#battle-content");
const contentLocal = document.querySelector("#content-local");
const contentProgressBar = document.querySelector("#content-progress");
const contentPeer = document.querySelector("#content-peer");
const contentUpload = document.querySelector("#content-upload");
const contentSeedToggle = document.querySelector("#content-seed");

const stateCopy = {
  idle: ["Idle", "Host a private battle or join a friend's invite."],
  creating: ["Creating lobby", "Requesting a private two-player lobby."],
  joining: ["Joining lobby", "Claiming your own private participant capability."],
  connecting: ["Connecting", "Establishing the direct WebRTC peer link."],
  "peer-connected": ["Peer connected", "The reliable direct channel is open."],
  "release-check": ["Release check", "Comparing Medieval release and battle-protocol compatibility."],
  ready: ["Both ready", "Both players report a compatible release and verified battle content."],
  recovery: ["Recovery", "Reusing the current participant identity while signaling or ICE recovers."],
  failure: ["Failure", "The private battle setup could not continue."],
};

let session = null;
let commands = null;
let currentPeerId = null;
let localReady = false;
let readinessSendPending = false;
let peerReadiness = null;
let currentState = "idle";
let intentionalClose = false;
let contentStore = null;
let content = null;
let localContentReady = false;

function configuredMultiplayer() {
  const configured = window.__MEDIEVAL_MULTIPLAYER__;
  return configured && typeof configured === "object" ? configured : {};
}

function setupApiBase() {
  const queryOverride = new URLSearchParams(window.location.search).get("setupApi");
  return queryOverride || configuredMultiplayer().apiBase || DEFAULT_SETUP_API;
}

function configuredIceServers(name) {
  const value = configuredMultiplayer()[name];
  return Array.isArray(value) ? value : [];
}

// Operator configuration only: invites, lobby state, and peers never choose the content origin.
function contentBaseUrl() {
  const configured = configuredMultiplayer().contentBaseUrl;
  return typeof configured === "string" && configured
    ? configured
    : new URL("battle-content/", window.location.href).href;
}

function battleContentStore() {
  contentStore ??= createBattleContentStore();
  return contentStore;
}

function renderContentProgress(progress) {
  contentProgressBar.max = Math.max(progress.totalBytes, 1);
  contentProgressBar.value = progress.verifiedBytes;
  const amount = `${formatBytes(progress.verifiedBytes)} / ${formatBytes(progress.totalBytes)} verified`;
  if (progress.phase === "checking") {
    contentBox.dataset.state = "checking";
    contentLocal.textContent = `Checking assets · ${amount}`;
  } else if (progress.phase === "verified") {
    contentBox.dataset.state = "verified";
    contentLocal.textContent = `Local ready · ${BATTLE_CONTENT_MANIFEST.files.length} files verified`;
  } else {
    contentBox.dataset.state = "downloading";
    const source = progress.source === "friend" ? "trying your friend's copy" : "from the Medieval server";
    contentLocal.textContent = `Downloading verified files ${source} · ${amount}`;
  }
}

function renderUpload() {
  if (!content) {
    contentUpload.textContent = contentSeedToggle.checked ? "On when a lobby is active" : "Off";
    return;
  }
  if (content.gated.paused) {
    contentUpload.textContent = `Paused for battle · ${formatBytes(content.gated.uploadedBytes)} shared`;
    return;
  }
  contentUpload.textContent = content.gated.seeding
    ? `On · ${formatBytes(content.gated.uploadedBytes)} shared with your friend`
    : "Off";
}

function renderPeerContent(readiness) {
  if (!readiness?.recognized || !readiness.compatible) {
    contentPeer.textContent = "Waiting for friend…";
    return;
  }
  contentPeer.textContent = readiness.contentReady ? "Friend ready · files verified" : "Friend is still verifying files…";
}

// Seeding is opt-in: only verified files are advertised and served, and only after the toggle.
function applySeeding() {
  if (!content) {
    renderUpload();
    return;
  }
  const paths = contentSeedToggle.checked && !content.gated.paused ? verifiedPaths(battleContentStore()) : [];
  content.gated.seeding = paths.length > 0;
  try {
    if (paths.length > 0) content.discovery?.setSeederEnabled(true, { paths });
    else content.discovery?.setSeederEnabled(false);
  } catch {
    // Advertisement is best-effort; the friend falls back to HTTPS.
  }
  renderUpload();
}

function waitForSeeder(entry, path) {
  if (entry.discovery.seedersForPath(path).length > 0) return Promise.resolve(true);
  return new Promise((resolve) => {
    const finish = (found) => {
      clearTimeout(timer);
      entry.discovery.removeEventListener("change", onChange);
      resolve(found);
    };
    const onChange = () => {
      if (entry.discovery.seedersForPath(path).length > 0) finish(true);
    };
    const timer = setTimeout(() => finish(false), PEER_SEED_GRACE_MS);
    entry.discovery.addEventListener("change", onChange);
  });
}

function downloadFromPeers(entry, path) {
  if (!entry.swarm) return null;
  return waitForSeeder(entry, path).then((found) => {
    if (!found || entry.cancelled) throw new Error(`No friend shares ${path}`);
    return entry.swarm.download(path);
  });
}

function startBattleContent(current) {
  if (content?.session === current) return;
  stopBattleContent();
  const store = battleContentStore();
  const entry = {
    session: current,
    gated: new SeedGatedStore(store),
    cancelled: false,
    discovery: null,
    pool: null,
    exchange: null,
    swarm: null,
  };
  try {
    entry.discovery = new ContentSeederDiscovery({ session: current, manifest: BATTLE_CONTENT_MANIFEST });
    // The pool's default relay policy denies bulk content over TURN relays.
    entry.pool = new ContentPeerPool({ session: current });
    entry.exchange = new ContentChunkExchange({
      transport: entry.pool,
      manifest: BATTLE_CONTENT_MANIFEST,
      store: entry.gated,
    });
    entry.swarm = new ContentSwarmDownloader({
      manifest: BATTLE_CONTENT_MANIFEST,
      discovery: entry.discovery,
      peerPool: entry.pool,
      exchange: entry.exchange,
      store,
    });
  } catch {
    // Without a content peer path the HTTPS origin still provides every file.
    entry.swarm = null;
  }
  entry.gated.onUpload = () => {
    if (content === entry) renderUpload();
  };
  content = entry;
  localContentReady = false;
  applySeeding();

  syncBattleContent({
    store,
    downloadFromPeers: (path) => downloadFromPeers(entry, path),
    fetchFromOrigin: originFetcher(contentBaseUrl()),
    onProgress: (progress) => {
      if (content === entry) renderContentProgress(progress);
    },
    isCancelled: () => entry.cancelled,
  }).then(
    () => {
      if (content !== entry) return;
      localContentReady = true;
      applySeeding();
      announceReadiness();
      updateStartGate();
    },
    (error) => {
      if (content !== entry || entry.cancelled) return;
      localContentReady = false;
      contentBox.dataset.state = "failed";
      contentLocal.textContent = `Battle files could not be verified: ${error instanceof Error ? error.message : String(error)}`;
      updateStartGate();
    },
  );
}

function pauseBulkContent() {
  if (!content) return;
  content.gated.paused = true;
  content.gated.seeding = false;
  sessionUploadBudget(content.session).setPaused(true);
  content.swarm?.close();
  content.exchange?.close();
  try {
    content.discovery?.setSeederEnabled(false);
  } catch {
    // The battle is starting; a stale advertisement only leads to rejected requests.
  }
  content.pool?.close();
  renderUpload();
}

function stopBattleContent() {
  const entry = content;
  content = null;
  localContentReady = false;
  if (entry) {
    entry.cancelled = true;
    entry.swarm?.close();
    entry.exchange?.close();
    entry.discovery?.close();
    entry.pool?.close();
  }
  contentBox.dataset.state = "idle";
  contentLocal.textContent = "Checked when a lobby opens";
  contentProgressBar.value = 0;
  contentPeer.textContent = "Waiting for friend…";
  renderUpload();
}

function setState(state, detail) {
  if (!stateSet.has(state)) throw new Error(`Unknown Online Battle state: ${state}`);
  currentState = state;
  const [label, title] = stateCopy[state];
  statusBox.dataset.state = state;
  statusLabel.textContent = label;
  statusTitle.textContent = title;
  statusDetail.textContent = detail ?? "";
}

function setSetupControlsDisabled(disabled) {
  hostButton.disabled = disabled;
  joinButton.disabled = disabled;
  lobbyCodeInput.disabled = disabled;
  battleLocationSelect.disabled = disabled;
}

function resetReadiness() {
  currentPeerId = null;
  localReady = false;
  readinessSendPending = false;
  peerReadiness = null;
  startButton.disabled = true;
  peerRelease.textContent = "Waiting for friend…";
  contentPeer.textContent = "Waiting for friend…";
  battleGateNote.textContent =
    "Start battle opens once both players run a compatible release and have verified every required battle file.";
}

function resetLobbyPresentation() {
  inviteDetails.hidden = true;
  displayCode.textContent = "";
  inviteLink.textContent = "";
  inviteLink.removeAttribute("href");
  copyNotice.textContent = "";
  leaveButton.disabled = true;
}

function presentLobby(code) {
  const url = buildInviteUrl(window.location.href, code, battleLocationSelect.value);
  displayCode.textContent = code;
  inviteLink.href = url;
  inviteLink.textContent = url;
  inviteDetails.hidden = false;
  leaveButton.disabled = false;
}

function renderPeerReadiness(readiness) {
  if (!readiness?.recognized || !readiness.fingerprint) {
    peerRelease.textContent = "Waiting for friend…";
    return;
  }
  const { release, battleProtocol } = readiness.fingerprint;
  const readinessLabel = readiness.ready ? "ready" : "not ready";
  peerRelease.textContent = `Medieval ${release} · battle protocol ${battleProtocol} · ${readinessLabel}`;
}

function updateStartGate() {
  const peerConnected = Boolean(
    session && currentPeerId && session.readyPeerIds().includes(currentPeerId),
  );
  const startable = canStartBattle({ peerConnected, localReady, localContentReady, peerReadiness });
  startButton.disabled = !startable;
  if (startable) {
    setState("ready", "The release and verified battle-content gate passed on both peers.");
    battleGateNote.textContent = "Both ready. Starting tactical simulation is deliberately outside this slice.";
    return;
  }
  if (peerConnected && localReady && peerReadiness?.compatible) {
    battleGateNote.textContent = !localContentReady
      ? "Waiting for your battle files to finish verifying."
      : "Local ready. Waiting for your friend to verify their battle files.";
  }
}

function sendReadiness(peerId) {
  if (!commands) throw new Error("Game command channel is not ready");
  commands.send(
    peerId,
    MEDIEVAL_READINESS_COMMAND,
    createReadinessMessage({
      ready: true,
      contentReady: localContentReady,
      battleLocation: normalizeBattleLocation(battleLocationSelect.value),
    }),
  );
}

// Re-announce readiness when local content verification finishes after the release check.
function announceReadiness() {
  if (!session || !currentPeerId || !localReady || !session.readyPeerIds().includes(currentPeerId)) return;
  try {
    sendReadiness(currentPeerId);
  } catch (error) {
    fail(error);
  }
}

function discardSession(current) {
  if (content?.session === current) stopBattleContent();
  commandChannels.get(current)?.close();
  commandChannels.delete(current);
  current.close();
  if (session === current) {
    commands = null;
    session = null;
  }
}

function closeSession({ keepInviteCode = false } = {}) {
  intentionalClose = true;
  stopBattleContent();
  if (session) {
    commandChannels.delete(session);
  }
  commands?.close();
  commands = null;
  session?.close();
  session = null;
  intentionalClose = false;
  resetReadiness();
  resetLobbyPresentation();
  setSetupControlsDisabled(false);
  if (!keepInviteCode) lobbyCodeInput.value = lobbyCodeFromUrl(window.location.href) ?? "";
  setState("idle", lobbyCodeInput.value ? "Invite loaded. Join when you are ready." : "");
}

function fail(error) {
  resetReadiness();
  setSetupControlsDisabled(false);
  setState("failure", error instanceof Error ? error.message : String(error));
}

function beginReleaseCheck(current, peerId) {
  if (current !== session || !current.readyPeerIds().includes(peerId)) return;
  const samePeer = currentPeerId === peerId;
  if (samePeer && (localReady || readinessSendPending)) {
    updateStartGate();
    return;
  }

  currentPeerId = peerId;
  localReady = false;
  readinessSendPending = true;
  if (!samePeer) peerReadiness = null;
  startButton.disabled = true;
  renderPeerReadiness(peerReadiness);
  setState("peer-connected", "Direct channels are ready; Medieval owns the compatibility decision next.");

  window.requestAnimationFrame(() => {
    if (current !== session || currentPeerId !== peerId || !current.readyPeerIds().includes(peerId)) {
      readinessSendPending = false;
      return;
    }
    setState(
      "release-check",
      `Checking Medieval ${MEDIEVAL_RELEASE} against your friend before battle readiness is accepted.`,
    );
    try {
      sendReadiness(peerId);
      localReady = true;
      readinessSendPending = false;
      if (peerReadiness?.recognized && !peerReadiness.compatible) {
        startButton.disabled = true;
        setState("failure", peerReadiness.reason);
        return;
      }
      updateStartGate();
    } catch (error) {
      readinessSendPending = false;
      fail(error);
    }
  });
}

function enterRecovery(detail) {
  if (!session || intentionalClose) return;
  resetReadiness();
  setState("recovery", detail);
}

function wireSession(current, currentCommands) {
  currentCommands.handle(MEDIEVAL_READINESS_COMMAND, (message, { peerId }) => {
    if (current !== session || currentCommands !== commands) return;
    const readiness = inspectReadinessMessage(message, {
      battleLocation: normalizeBattleLocation(battleLocationSelect.value),
    });
    if (!readiness.recognized) return;
    if (currentPeerId && peerId !== currentPeerId) return;

    currentPeerId = peerId;
    peerReadiness = readiness;
    renderPeerReadiness(readiness);
    renderPeerContent(readiness);

    if (!readiness.compatible) {
      startButton.disabled = true;
      setState("failure", readiness.reason);
      return;
    }

    setState("release-check", readiness.ready ? "Friend reports compatible readiness; checking the local gate." : "Friend is compatible but not ready.");
    updateStartGate();
  });

  currentCommands.addEventListener("error", (event) => {
    if (current !== session || currentCommands !== commands || intentionalClose) return;
    if (currentState === "recovery") {
      statusDetail.textContent = `Recovery is still in progress: ${event.detail.error.message}`;
      return;
    }
    fail(event.detail.error);
  });

  current.addEventListener("lobby", () => {
    if (current !== session) return;
    lobbyCodeInput.value = current.displayCode;
    presentLobby(current.displayCode);
    startBattleContent(current);
    setState("connecting", `Private lobby ${current.displayCode} is active. Waiting for the direct peer link.`);
  });

  current.addEventListener("roster", (event) => {
    const participants = event.detail.participants ?? [];
    if (participants.length < 2 && currentState !== "recovery") {
      setState("connecting", "Private lobby is ready. Waiting for your friend to join.");
    }
  });

  current.addEventListener("participant-connected", () => {
    setState("connecting", "Your friend joined. Establishing the direct WebRTC peer link.");
  });

  current.addEventListener("participant-disconnected", () => {
    enterRecovery("Your friend disconnected. Waiting for the same lobby participant to reconnect.");
  });

  current.addEventListener("peer-ready", (event) => beginReleaseCheck(current, event.detail.peerId));

  current.addEventListener("peer-statechange", (event) => {
    if (current !== session || intentionalClose) return;
    if (event.detail.state === "failed" || event.detail.state === "disconnected") {
      enterRecovery(`Direct peer transport is ${event.detail.state}; the existing session will recover directly or restart ICE if needed.`);
      return;
    }
    if (event.detail.state === "connected" && current.readyPeerIds().includes(event.detail.peerId)) {
      beginReleaseCheck(current, event.detail.peerId);
    }
  });

  current.addEventListener("channel-close", (event) => {
    if (current !== session || intentionalClose) return;
    if (event.detail.kind !== "reliable" && event.detail.kind !== "realtime") return;
    resetReadiness();
    setState(
      "failure",
      `Direct ${event.detail.kind} channel closed. The battle gate is locked until a healthy peer session is established again.`,
    );
  });

  current.addEventListener("peer-recovery", (event) => {
    const { action, attempt } = event.detail;
    enterRecovery(`ICE recovery ${action} attempt ${attempt} is in progress with the existing participant identity.`);
  });

  current.addEventListener("peer-recovery-exhausted", () => {
    fail(new Error("Direct peer recovery was exhausted. Create or join a fresh lobby to try again."));
  });

  current.addEventListener("signaling-closed", () => {
    enterRecovery("Lobby signaling was interrupted. LobbySession is reconnecting with the same capability.");
  });

  current.addEventListener("statechange", (event) => {
    if (current !== session || intentionalClose) return;
    const state = event.detail.state;
    if (state === "reconnect-wait" || state === "reconnect-socket-open") {
      enterRecovery("Lobby signaling is recovering without minting a new participant identity.");
      return;
    }
    if (state === "reconnect-exhausted") {
      fail(new Error("Lobby signaling reconnect attempts were exhausted."));
      return;
    }
    if (state === "signaling-connected") {
      const peerId = current.readyPeerIds()[0];
      if (peerId) beginReleaseCheck(current, peerId);
      else setState("connecting", "Lobby signaling is connected. Waiting for the direct peer link.");
    }
  });

  current.addEventListener("error", (event) => {
    if (current !== session || intentionalClose) return;
    if (currentState === "recovery") {
      statusDetail.textContent = `Recovery is still in progress: ${event.detail.error.message}`;
      return;
    }
    fail(event.detail.error);
  });
}

function createSession() {
  intentionalClose = true;
  stopBattleContent();
  if (session) {
    commandChannels.delete(session);
  }
  commands?.close();
  commands = null;
  session?.close();
  intentionalClose = false;
  resetReadiness();
  const current = new LobbySession({
    apiBase: setupApiBase(),
    topology: "mesh",
    contentSharing: true,
    iceServers: configuredIceServers("iceServers"),
    turnIceServers: configuredIceServers("turnIceServers"),
  });
  const currentCommands = new GameCommands({ session: current });
  commandChannels.set(current, currentCommands);
  session = current;
  commands = currentCommands;
  wireSession(current, currentCommands);
  return current;
}

async function hostBattle() {
  setSetupControlsDisabled(true);
  setState("creating", "Creating a private lobby for exactly two participants.");
  let current = null;
  try {
    current = createSession();
    await current.host(2);
    if (current !== session) discardSession(current);
  } catch (error) {
    if (!current) {
      fail(error);
      return;
    }
    const active = current === session;
    discardSession(current);
    if (active) fail(error);
  }
}

async function joinBattle() {
  setSetupControlsDisabled(true);
  setState("joining", "Joining the private lobby with a new participant capability owned only by this client.");
  let current = null;
  try {
    const code = normalizeLobbyCode(lobbyCodeInput.value);
    current = createSession();
    await current.join(code);
    if (current !== session) discardSession(current);
  } catch (error) {
    if (!current) {
      fail(error);
      return;
    }
    const active = current === session;
    discardSession(current);
    if (active) fail(error);
  }
}

hostButton.addEventListener("click", hostBattle);
joinButton.addEventListener("click", joinBattle);
lobbyCodeInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !joinButton.disabled) joinBattle();
});

copyInviteButton.addEventListener("click", async () => {
  if (!inviteLink.href) return;
  try {
    await navigator.clipboard.writeText(inviteLink.href);
    copyNotice.textContent = "Invite copied.";
  } catch {
    copyNotice.textContent = "Copy the invite URL shown above.";
  }
});

leaveButton.addEventListener("click", () => closeSession({ keepInviteCode: true }));

startButton.addEventListener("click", () => {
  if (startButton.disabled || !session || !currentPeerId) return;
  const allowed = canStartBattle({
    peerConnected: session.readyPeerIds().includes(currentPeerId),
    localReady,
    localContentReady,
    peerReadiness,
  });
  if (!allowed) return;
  // Gameplay outranks asset distribution: bulk content stops before the battle begins.
  pauseBulkContent();
  window.dispatchEvent(
    new CustomEvent("medieval:battle-start-requested", {
      detail: {
        lobbyId: session.lobbyId,
        peerId: currentPeerId,
        release: MEDIEVAL_RELEASE,
        battleProtocol: MEDIEVAL_BATTLE_PROTOCOL,
        contentFingerprint: BATTLE_CONTENT_FINGERPRINT,
        battleLocation: normalizeBattleLocation(battleLocationSelect.value),
      },
    }),
  );
  battleGateNote.textContent = "Start requested locally. Tactical battle transport is not implemented in this slice.";
});

for (const button of document.querySelectorAll("#online-view [data-back-to-menu]")) {
  button.addEventListener("click", () => closeSession({ keepInviteCode: true }));
}

window.addEventListener("beforeunload", () => {
  intentionalClose = true;
  commands?.close();
  session?.close();
});

contentSeedToggle.checked = false;
contentSeedToggle.addEventListener("change", applySeeding);
stopBattleContent();

localRelease.textContent = `Medieval ${MEDIEVAL_RELEASE} · battle protocol ${MEDIEVAL_BATTLE_PROTOCOL}`;
const invitedBattleLocation = battleLocationFromUrl(window.location.href);
if (invitedBattleLocation && BATTLE_LOCATIONS.includes(invitedBattleLocation)) {
  battleLocationSelect.value = invitedBattleLocation;
}
lobbyCodeInput.value = lobbyCodeFromUrl(window.location.href) ?? "";
setState("idle", lobbyCodeInput.value ? "Invite loaded. Join when you are ready." : "");
