import { BATTLE_CONTENT_FINGERPRINT } from "./battle-content-manifest.mjs";

export const MEDIEVAL_RELEASE = "0.1.0";
export const MEDIEVAL_BATTLE_PROTOCOL = 1;
export const MEDIEVAL_READINESS_PROTOCOL = 3;
export const MEDIEVAL_READINESS_COMMAND = "medieval.battle.ready";
export const READINESS_MESSAGE_TYPE = "medieval-ready";
export const BATTLE_LOCATIONS = Object.freeze(["mountainPass", "forestClearing", "riverFord"]);

export const ONLINE_BATTLE_STATES = Object.freeze([
  "idle",
  "creating",
  "joining",
  "connecting",
  "peer-connected",
  "release-check",
  "ready",
  "recovery",
  "failure",
]);

export function releaseFingerprint() {
  return {
    release: MEDIEVAL_RELEASE,
    battleProtocol: MEDIEVAL_BATTLE_PROTOCOL,
  };
}

export function normalizeBattleLocation(value) {
  const location = String(value ?? "");
  if (!BATTLE_LOCATIONS.includes(location)) throw new Error(`Unknown battlefield location: ${location}`);
  return location;
}

export function createReadinessMessage({
  ready = true,
  battleLocation = "mountainPass",
  contentReady = false,
} = {}) {
  return {
    type: READINESS_MESSAGE_TYPE,
    v: MEDIEVAL_READINESS_PROTOCOL,
    ...releaseFingerprint(),
    contentFingerprint: BATTLE_CONTENT_FINGERPRINT,
    battleLocation: normalizeBattleLocation(battleLocation),
    ready: ready === true,
    contentReady: contentReady === true,
  };
}

export function inspectReadinessMessage(
  message,
  { battleLocation = "mountainPass" } = {},
) {
  const localBattleLocation = normalizeBattleLocation(battleLocation);
  if (
    !message ||
    typeof message !== "object" ||
    message.type !== READINESS_MESSAGE_TYPE
  ) {
    return {
      recognized: false,
      compatible: false,
      ready: false,
      reason: "Unexpected pre-battle readiness message",
    };
  }

  if (!Number.isSafeInteger(message.v)) {
    return {
      recognized: true,
      compatible: false,
      ready: false,
      reason: "Invalid readiness protocol version",
    };
  }

  if (message.v !== MEDIEVAL_READINESS_PROTOCOL) {
    const fingerprint =
      typeof message.release === "string" && Number.isSafeInteger(message.battleProtocol)
        ? { release: message.release, battleProtocol: message.battleProtocol }
        : undefined;
    return {
      recognized: true,
      compatible: false,
      ready: false,
      readinessProtocol: message.v,
      fingerprint,
      reason: `Readiness protocol mismatch: friend has ${message.v}, this client has ${MEDIEVAL_READINESS_PROTOCOL}`,
    };
  }

  if (
    typeof message.release !== "string" ||
    !Number.isSafeInteger(message.battleProtocol) ||
    typeof message.contentFingerprint !== "string" ||
    !BATTLE_LOCATIONS.includes(message.battleLocation) ||
    typeof message.ready !== "boolean" ||
    typeof message.contentReady !== "boolean"
  ) {
    return {
      recognized: true,
      compatible: false,
      ready: false,
      reason: "Invalid pre-battle readiness payload",
    };
  }

  if (message.release !== MEDIEVAL_RELEASE) {
    return {
      recognized: true,
      compatible: false,
      ready: message.ready,
      fingerprint: { release: message.release, battleProtocol: message.battleProtocol },
      reason: `Release mismatch: friend has ${message.release}, this client has ${MEDIEVAL_RELEASE}`,
    };
  }

  if (message.battleProtocol !== MEDIEVAL_BATTLE_PROTOCOL) {
    return {
      recognized: true,
      compatible: false,
      ready: message.ready,
      fingerprint: { release: message.release, battleProtocol: message.battleProtocol },
      reason: `Battle protocol mismatch: friend has ${message.battleProtocol}, this client has ${MEDIEVAL_BATTLE_PROTOCOL}`,
    };
  }

  if (message.contentFingerprint !== BATTLE_CONTENT_FINGERPRINT) {
    return {
      recognized: true,
      compatible: false,
      ready: message.ready,
      contentReady: false,
      fingerprint: { release: message.release, battleProtocol: message.battleProtocol },
      reason: "Battle content mismatch: your friend's build requires a different battle content set",
    };
  }

  if (message.battleLocation !== localBattleLocation) {
    return {
      recognized: true,
      compatible: false,
      ready: message.ready,
      battleLocation: message.battleLocation,
      fingerprint: { release: message.release, battleProtocol: message.battleProtocol },
      reason: `Battlefield mismatch: friend selected ${message.battleLocation}, this client selected ${localBattleLocation}`,
    };
  }

  return {
    recognized: true,
    compatible: true,
    ready: message.ready,
    contentReady: message.contentReady,
    battleLocation: message.battleLocation,
    fingerprint: { release: message.release, battleProtocol: message.battleProtocol },
    contentFingerprint: message.contentFingerprint,
    reason: null,
  };
}

export function canStartBattle({
  peerConnected = false,
  localReady = false,
  localContentReady = false,
  peerReadiness = null,
} = {}) {
  return Boolean(
    peerConnected &&
      localReady &&
      localContentReady &&
      peerReadiness?.recognized &&
      peerReadiness.compatible &&
      peerReadiness.ready &&
      peerReadiness.contentReady,
  );
}

export function normalizeLobbyCode(value) {
  const code = String(value ?? "").trim();
  if (!code) throw new Error("Enter a lobby code");
  return code;
}

export function buildInviteUrl(baseHref, lobbyCode, battleLocation = null) {
  const code = normalizeLobbyCode(lobbyCode);
  const url = new URL(baseHref);
  url.search = "";
  url.hash = "";
  url.searchParams.set("lobby", code);
  if (battleLocation !== null) {
    url.searchParams.set("location", normalizeBattleLocation(battleLocation));
  }
  return url.toString();
}

export function battleLocationFromUrl(href) {
  const value = new URL(href).searchParams.get("location");
  return value && BATTLE_LOCATIONS.includes(value) ? value : null;
}

export function lobbyCodeFromUrl(href) {
  const value = new URL(href).searchParams.get("lobby");
  return value ? normalizeLobbyCode(value) : null;
}
