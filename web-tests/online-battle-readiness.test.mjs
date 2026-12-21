import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { GameCommands } from "../web/vendor/multiplayer-setup-service/game-commands.js";
import {
  BATTLE_LOCATIONS,
  MEDIEVAL_BATTLE_PROTOCOL,
  MEDIEVAL_READINESS_COMMAND,
  MEDIEVAL_READINESS_PROTOCOL,
  MEDIEVAL_RELEASE,
  ONLINE_BATTLE_STATES,
  battleLocationFromUrl,
  buildInviteUrl,
  canStartBattle,
  createReadinessMessage,
  inspectReadinessMessage,
  lobbyCodeFromUrl,
  normalizeBattleLocation,
} from "../web/online-battle-model.mjs";

if (typeof globalThis.CustomEvent === "undefined") {
  globalThis.CustomEvent = class CustomEvent extends Event {
    constructor(type, init = {}) {
      super(type);
      this.detail = init.detail;
    }
  };
}

const controller = await readFile(new URL("../web/online-battle.js", import.meta.url), "utf8");
const cargo = await readFile(new URL("../Cargo.toml", import.meta.url), "utf8");
const tauriConfig = JSON.parse(await readFile(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));

function gitBlobSha(content) {
  const bytes = Buffer.from(content, "utf8");
  return createHash("sha1")
    .update(`blob ${bytes.byteLength}\0`)
    .update(bytes)
    .digest("hex");
}

class LinkedSession extends EventTarget {
  constructor(participantId, hostParticipantId) {
    super();
    this.participantId = participantId;
    this.hostParticipantId = hostParticipantId;
    this.peers = new Map();
  }

  connect(peer) {
    this.peers.set(peer.participantId, peer);
  }

  sendReliable(peerId, data) {
    const peer = this.peers.get(peerId);
    if (!peer) throw new Error(`Peer ${peerId} is not ready`);
    peer.dispatchEvent(
      new CustomEvent("reliable", {
        detail: { peerId: this.participantId, data: structuredClone(data) },
      }),
    );
  }

  broadcastReliable(data, { exclude = [] } = {}) {
    const excluded = new Set(exclude);
    for (const peerId of this.peers.keys()) {
      if (!excluded.has(peerId)) this.sendReliable(peerId, data);
    }
  }
}

test("Medieval owns a release and battle-protocol readiness contract", () => {
  assert.match(cargo, new RegExp(`version = "${MEDIEVAL_RELEASE.replaceAll(".", "\\.")}"`));
  assert.equal(MEDIEVAL_BATTLE_PROTOCOL, 1);
  assert.equal(MEDIEVAL_READINESS_PROTOCOL, 3);
  assert.equal(MEDIEVAL_READINESS_COMMAND, "medieval.battle.ready");
  assert.deepEqual(BATTLE_LOCATIONS, ["mountainPass", "forestClearing", "riverFord"]);
  assert.equal(normalizeBattleLocation("riverFord"), "riverFord");
  assert.deepEqual(ONLINE_BATTLE_STATES, [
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
});

test("compatible readiness enables the battle gate only after the direct peer is connected", () => {
  const peerReadiness = inspectReadinessMessage(createReadinessMessage({ ready: true, contentReady: true }));
  const gate = { peerConnected: true, localReady: true, localContentReady: true, peerReadiness };
  assert.equal(peerReadiness.recognized, true);
  assert.equal(peerReadiness.compatible, true);
  assert.equal(peerReadiness.ready, true);
  assert.equal(peerReadiness.contentReady, true);
  assert.equal(canStartBattle(gate), true);
  assert.equal(canStartBattle({ ...gate, peerConnected: false }), false);
  assert.equal(canStartBattle({ ...gate, localReady: false }), false);
});

test("Start battle requires verified battle content on both peers", () => {
  const peerVerifying = inspectReadinessMessage(createReadinessMessage({ ready: true, contentReady: false }));
  const peerVerified = inspectReadinessMessage(createReadinessMessage({ ready: true, contentReady: true }));
  assert.equal(peerVerifying.compatible, true);
  assert.equal(
    canStartBattle({ peerConnected: true, localReady: true, localContentReady: true, peerReadiness: peerVerifying }),
    false,
  );
  assert.equal(
    canStartBattle({ peerConnected: true, localReady: true, localContentReady: false, peerReadiness: peerVerified }),
    false,
  );
});

test("a different battle content set fails closed even when the friend claims readiness", () => {
  const mismatch = inspectReadinessMessage({
    ...createReadinessMessage({ ready: true, contentReady: true }),
    contentFingerprint: "0".repeat(64),
  });
  assert.equal(mismatch.recognized, true);
  assert.equal(mismatch.compatible, false);
  assert.equal(mismatch.contentReady, false);
  assert.match(mismatch.reason, /Battle content mismatch/);
  assert.equal(
    canStartBattle({ peerConnected: true, localReady: true, localContentReady: true, peerReadiness: mismatch }),
    false,
  );
});

test("different battlefield selections fail closed before a match starts", () => {
  const mismatch = inspectReadinessMessage(
    createReadinessMessage({ battleLocation: "riverFord" }),
    { battleLocation: "forestClearing" },
  );
  assert.equal(mismatch.recognized, true);
  assert.equal(mismatch.compatible, false);
  assert.match(mismatch.reason, /Battlefield mismatch/);
});

test("readiness protocol mismatches are recognized and fail explicitly", () => {
  const mismatch = inspectReadinessMessage({
    type: "medieval-ready",
    v: MEDIEVAL_READINESS_PROTOCOL - 1,
    release: MEDIEVAL_RELEASE,
    battleProtocol: MEDIEVAL_BATTLE_PROTOCOL,
    ready: true,
  });

  assert.equal(mismatch.recognized, true);
  assert.equal(mismatch.compatible, false);
  assert.equal(mismatch.ready, false);
  assert.equal(mismatch.readinessProtocol, MEDIEVAL_READINESS_PROTOCOL - 1);
  assert.match(mismatch.reason, /Readiness protocol mismatch/);
  assert.equal(canStartBattle({ peerConnected: true, localReady: true, peerReadiness: mismatch }), false);
});

test("release or battle-protocol mismatches fail closed", () => {
  const releaseMismatch = inspectReadinessMessage({
    ...createReadinessMessage(),
    release: "9.9.9",
  });
  const protocolMismatch = inspectReadinessMessage({
    ...createReadinessMessage(),
    battleProtocol: MEDIEVAL_BATTLE_PROTOCOL + 1,
  });

  assert.equal(releaseMismatch.compatible, false);
  assert.match(releaseMismatch.reason, /Release mismatch/);
  assert.equal(protocolMismatch.compatible, false);
  assert.match(protocolMismatch.reason, /Battle protocol mismatch/);
  assert.equal(canStartBattle({ peerConnected: true, localReady: true, peerReadiness: releaseMismatch }), false);
  assert.equal(canStartBattle({ peerConnected: true, localReady: true, peerReadiness: protocolMismatch }), false);
});

test("unrecognized data-channel traffic never becomes readiness", () => {
  const result = inspectReadinessMessage({ type: "battle-command", v: 1, ready: true });
  assert.equal(result.recognized, false);
  assert.equal(canStartBattle({ peerConnected: true, localReady: true, peerReadiness: result }), false);
});

test("Medieval readiness dogfoods GameCommands while retaining Medieval validation", () => {
  const host = new LinkedSession("HOST0001", "HOST0001");
  const guest = new LinkedSession("GUEST001", "HOST0001");
  host.connect(guest);
  guest.connect(host);
  const hostCommands = new GameCommands({ session: host });
  const guestCommands = new GameCommands({ session: guest });
  let received = null;

  hostCommands.handle(MEDIEVAL_READINESS_COMMAND, (message, { peerId }) => {
    received = { peerId, readiness: inspectReadinessMessage(message) };
  });

  guestCommands.sendToHost(MEDIEVAL_READINESS_COMMAND, createReadinessMessage({ ready: true }));

  assert.equal(received.peerId, "GUEST001");
  assert.equal(received.readiness.recognized, true);
  assert.equal(received.readiness.compatible, true);
  assert.equal(received.readiness.ready, true);

  hostCommands.close();
  guestCommands.close();
});

test("match invites carry the selected battlefield without leaking private setup state", () => {
  const invite = buildInviteUrl(
    "https://example.test/medieval/?setupApi=https%3A%2F%2Fsetup.example&participantToken=secret#private",
    "0123-ABCD-EFGH",
    "riverFord",
  );
  const url = new URL(invite);

  assert.deepEqual([...url.searchParams.entries()], [
    ["lobby", "0123-ABCD-EFGH"],
    ["location", "riverFord"],
  ]);
  assert.equal(battleLocationFromUrl(invite), "riverFord");
  assert.equal(invite.includes("secret"), false);
  assert.equal(invite.includes("setupApi"), false);
});

test("invalid and legacy invite battlefield values keep Mountain Pass compatibility", () => {
  assert.equal(
    battleLocationFromUrl("https://example.test/medieval/?lobby=0123-ABCD-EFGH&location=foo"),
    null,
  );
  assert.equal(
    battleLocationFromUrl("https://example.test/medieval/?lobby=0123-ABCD-EFGH"),
    null,
  );
  assert.equal(createReadinessMessage().battleLocation, "mountainPass");
});

test("invite links contain only the public lobby identity", () => {
  const invite = buildInviteUrl(
    "https://example.test/medieval/?setupApi=https%3A%2F%2Fsetup.example&participantToken=secret&view=online#private",
    "0123-ABCD-EFGH",
  );
  const url = new URL(invite);

  assert.deepEqual([...url.searchParams.entries()], [["lobby", "0123-ABCD-EFGH"]]);
  assert.equal(url.hash, "");
  assert.equal(invite.includes("secret"), false);
  assert.equal(invite.includes("setupApi"), false);
  assert.equal(lobbyCodeFromUrl(invite), "0123-ABCD-EFGH");
});

test("the controller delegates identity/recovery to LobbySession and readiness writes to GameCommands", () => {
  assert.match(controller, /new LobbySession\(/);
  assert.match(controller, /new GameCommands\(/);
  assert.match(controller, /await current\.host\(2\)/);
  assert.match(controller, /await current\.join\(code\)/);
  assert.match(controller, /contentSharing:\s*true/);
  assert.match(controller, /readinessSendPending/);
  assert.match(controller, /battleLocationSelect/);
  assert.match(controller, /normalizeBattleLocation/);
  assert.match(controller, /commands\.send\([\s\S]*peerId,[\s\S]*MEDIEVAL_READINESS_COMMAND/);
  assert.match(controller, /currentCommands\.handle\(MEDIEVAL_READINESS_COMMAND/);
  assert.match(controller, /channel-close/);
  assert.match(controller, /peer-recovery/);
  assert.match(controller, /signaling-closed/);
  assert.doesNotMatch(controller, /participantToken/);
  assert.doesNotMatch(controller, /broadcastRealtime|sendRealtime/);
  assert.doesNotMatch(controller, /sendReliable\(/);
  assert.doesNotMatch(controller, /addEventListener\("reliable"/);
});

test("the controller preserves readiness that arrives before the local peer-ready event", () => {
  assert.match(controller, /const samePeer = currentPeerId === peerId/);
  assert.match(controller, /if \(!samePeer\) peerReadiness = null/);
  assert.match(controller, /renderPeerReadiness\(peerReadiness\)/);
});

test("the desktop CSP allows rendezvous connections while scripts stay self-hosted", () => {
  const csp = tauriConfig.app.security.csp;
  assert.match(csp, /script-src 'self'/);
  assert.match(csp, /connect-src[^;]*https:/);
  assert.match(csp, /connect-src[^;]*wss:/);
  assert.match(csp, /http:\/\/127\.0\.0\.1:8787/);
});

test("vendored multiplayer helpers are exact pinned upstream source copies", async () => {
  const pinned = {
    "lobby-session.js": "4cc08e8ee9e10e68d33a4198033d74675236760b",
    "resilient-lobby-session.js": "2a047238640bc82cfa3a9fd7108a5893e31567ef",
    "game-commands.js": "3b9c2b9c1177b128501c979da837d4b16d342c64",
    "content-verification.js": "8e7338d06b3b4c26d0067931fb959435548facab",
    "verified-chunk-store.js": "7bbfd455f717f541c5ea1f63b16b526518c4eb9b",
    "persistent-verified-chunk-store.js": "085179b164a2eda1af1cc883549edb6e23d84c74",
    "content-seeder-discovery.js": "f3857b8903f00bd16f9d29a46a4f1cd6bf969452",
    "content-peer-pool.js": "920d12e5b8316bc7ec2646386ad722a9e9f52fcf",
    "content-upload-budget.js": "5f4214fa3ed3c2a42befcfeda28ab121a382bc03",
    "content-chunk-exchange.js": "9458ea292c541e8da01ec2b5b0f41fc2c80f8df4",
    "content-swarm-downloader.js": "bad9187fb5d7538f4d527bb9a3a2ac089654add6",
  };
  for (const [file, blob] of Object.entries(pinned)) {
    const source = await readFile(new URL(`../web/vendor/multiplayer-setup-service/${file}`, import.meta.url), "utf8");
    assert.equal(gitBlobSha(source), blob, file);
  }
});
