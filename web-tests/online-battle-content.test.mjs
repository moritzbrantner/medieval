import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import {
  buildBattleContentManifest,
  renderBattleContentModule,
} from "../scripts/build-battle-content-manifest.mjs";
import { BATTLE_CONTENT_FINGERPRINT, BATTLE_CONTENT_MANIFEST } from "../web/battle-content-manifest.mjs";
import {
  BattleFileSharing,
  battleContentSharingEnabled,
  contentProgress,
  createBattleContentStore,
  originFetcher,
  requiredBattlePaths,
  syncBattleContent,
  verifiedPaths,
} from "../web/online-battle-content.mjs";
import { MEDIEVAL_RELEASE, canStartBattle } from "../web/online-battle-model.mjs";
import { MemoryChunkPersistence } from "../web/vendor/multiplayer-setup-service/persistent-verified-chunk-store.js";

const controller = await readFile(new URL("../web/online-battle.js", import.meta.url), "utf8");
const committedModule = await readFile(new URL("../web/battle-content-manifest.mjs", import.meta.url), "utf8");
const TOTAL_BYTES = BATTLE_CONTENT_MANIFEST.files.reduce((sum, file) => sum + file.bytes, 0);

async function servedBytes(path) {
  return new Uint8Array(await readFile(new URL(`../web/battle-content/${path}`, import.meta.url)));
}

function fakeOrigin({ corrupt = null, fail = false } = {}) {
  const requests = [];
  const fetchImpl = async (url) => {
    const path = url.pathname.replace(/^\/battle-content\//, "");
    requests.push(path);
    if (fail) return new Response("unavailable", { status: 503 });
    const bytes = await servedBytes(path);
    if (path === corrupt) bytes[0] ^= 0xff;
    return new Response(bytes, { status: 200 });
  };
  return { requests, fetchFromOrigin: originFetcher("https://medieval.example/battle-content/", fetchImpl) };
}

function memoryStore(persistence = new MemoryChunkPersistence()) {
  return createBattleContentStore({ persistence });
}

async function verifiedStore() {
  const store = memoryStore();
  await syncBattleContent({ store, fetchFromOrigin: fakeOrigin().fetchFromOrigin });
  return store;
}

/**
 * Deterministic in-memory stand-in for two LobbySessions with content sharing: the
 * reliable and content DataChannels deliver in order on the next macrotask.
 */
class FakeSession extends EventTarget {
  constructor(participantId) {
    super();
    this.participantId = participantId;
    this.contentSharing = true;
    this.remote = null;
    this.connected = false;
    this.tamperChunk = null;
    this.dropContent = false;
  }

  contentPeerIds() {
    return this.connected ? [this.remote.participantId] : [];
  }

  sendReliable(peerId, data) {
    this.#requirePeer(peerId);
    const message = structuredClone(data);
    setImmediate(() => this.#deliver("reliable", message));
  }

  async sendContent(peerId, data) {
    this.#requirePeer(peerId);
    if (this.dropContent) return;
    let message = data;
    if (message instanceof ArrayBuffer && this.tamperChunk) {
      const bytes = new Uint8Array(message.slice(0));
      bytes[12] ^= 0xff; // first payload byte after the chunk frame header
      message = bytes.buffer;
    }
    setImmediate(() => this.#deliver("content", message));
  }

  #deliver(type, data) {
    if (!this.connected) return;
    this.remote.dispatchEvent(new CustomEvent(type, { detail: { peerId: this.participantId, data } }));
  }

  #requirePeer(peerId) {
    if (!this.connected || peerId !== this.remote.participantId) throw new Error(`Peer ${peerId} is not ready`);
  }
}

function connectedPair() {
  const host = new FakeSession("host");
  const guest = new FakeSession("guest");
  host.remote = guest;
  guest.remote = host;
  host.connected = true;
  guest.connected = true;
  return { host, guest };
}

function disconnect({ host, guest }) {
  host.connected = false;
  guest.connected = false;
  host.dispatchEvent(new CustomEvent("participant-disconnected", { detail: { participantId: guest.participantId } }));
  guest.dispatchEvent(new CustomEvent("participant-disconnected", { detail: { participantId: host.participantId } }));
}

test("the trusted manifest ships with the release and matches the served battle assets", async () => {
  assert.equal(committedModule, renderBattleContentModule(await buildBattleContentManifest()));
  assert.deepEqual(requiredBattlePaths(), [
    "characters/archer.obj",
    "characters/knight.obj",
    "characters/materials.json",
    "characters/soldier.obj",
  ]);
  assert.equal(BATTLE_CONTENT_MANIFEST.game.version, `${MEDIEVAL_RELEASE}+content.${BATTLE_CONTENT_FINGERPRINT.slice(0, 16)}`);
  assert.ok(BATTLE_CONTENT_MANIFEST.files.every((file) => file.role === "asset"));
  assert.equal(battleContentSharingEnabled(), true);
});

test("missing content downloads over HTTPS and verifies before the local gate opens", async () => {
  const store = memoryStore();
  const origin = fakeOrigin();
  const phases = [];
  const progress = await syncBattleContent({
    store,
    fetchFromOrigin: origin.fetchFromOrigin,
    onProgress: (event) => phases.push(event),
  });

  assert.deepEqual(origin.requests, requiredBattlePaths());
  assert.equal(progress.verifiedBytes, progress.totalBytes);
  assert.deepEqual(progress.missingPaths, []);
  assert.equal(phases[0].phase, "checking");
  assert.equal(phases[0].verifiedBytes, 0);
  assert.equal(phases.at(-1).phase, "verified");
  for (let index = 1; index < phases.length; index += 1) {
    assert.ok(phases[index].verifiedBytes >= phases[index - 1].verifiedBytes);
  }
});

test("corrupt bytes from the origin fail closed and leave the file unverified", async () => {
  const store = memoryStore();
  const origin = fakeOrigin({ corrupt: "characters/knight.obj" });
  await assert.rejects(syncBattleContent({ store, fetchFromOrigin: origin.fetchFromOrigin }), /hash mismatch/);
  assert.equal(store.missingChunks("characters/knight.obj").length, 1);
  assert.equal(verifiedPaths(store).includes("characters/knight.obj"), false);
});

test("GameFiles requests a friend's verified files, projects transfer progress, and skips the origin", async () => {
  const pair = connectedPair();
  const seeder = new BattleFileSharing({ session: pair.host, store: await verifiedStore() });
  seeder.seeding = true;
  const store = memoryStore();
  const requester = new BattleFileSharing({ session: pair.guest, store });
  const origin = fakeOrigin();
  const phases = [];
  const transfers = [];
  try {
    await syncBattleContent({
      store,
      fetchFromOrigin: origin.fetchFromOrigin,
      downloadFromPeers: (path, { onTransferProgress }) =>
        requester.download(path, {
          onTransferProgress: (detail) => {
            transfers.push(detail);
            onTransferProgress(detail);
          },
        }),
      onProgress: (event) => phases.push(event),
    });

    assert.deepEqual(origin.requests, []);
    assert.deepEqual(contentProgress(store).missingPaths, []);
    assert.deepEqual([...new Set(transfers.map((detail) => detail.path))], requiredBattlePaths());
    assert.ok(transfers.every((detail) => detail.peerId === "host" && detail.receivedChunks <= detail.totalChunks));
    assert.ok(phases.some((event) => event.phase === "downloading" && event.source === "friend"));
    assert.ok(phases.every((event) => event.source !== "server"));
    for (let index = 1; index < phases.length; index += 1) {
      assert.ok(phases[index].verifiedBytes >= phases[index - 1].verifiedBytes);
    }
    assert.equal(phases.at(-1).verifiedBytes, TOTAL_BYTES);
    assert.equal(seeder.uploadedBytes, TOTAL_BYTES);
    assert.equal(requester.pendingRequests(), 0);
  } finally {
    seeder.close();
    requester.close();
  }
});

test("a friend who has not opted in serves nothing and the origin supplies every file", async () => {
  const pair = connectedPair();
  const friend = new BattleFileSharing({ session: pair.host, store: await verifiedStore() });
  const store = memoryStore();
  const requester = new BattleFileSharing({ session: pair.guest, store });
  try {
    await assert.rejects(requester.download("characters/archer.obj"), /rejected: unavailable/);
    const origin = fakeOrigin();
    await syncBattleContent({
      store,
      fetchFromOrigin: origin.fetchFromOrigin,
      downloadFromPeers: (path, options) => requester.download(path, options),
    });
    assert.deepEqual(origin.requests, requiredBattlePaths());
    assert.equal(friend.uploadedBytes, 0);
  } finally {
    friend.close();
    requester.close();
  }
});

test("a friend's unverified files are never served even after opting in", async () => {
  const pair = connectedPair();
  const friend = new BattleFileSharing({ session: pair.host, store: memoryStore() });
  friend.seeding = true;
  const requester = new BattleFileSharing({ session: pair.guest, store: memoryStore() });
  try {
    await assert.rejects(requester.download("characters/knight.obj"), /rejected: unavailable/);
    assert.equal(friend.uploadedBytes, 0);
  } finally {
    friend.close();
    requester.close();
  }
});

test("corrupt bytes from a friend fail closed against Medieval's manifest and fall back to HTTPS", async () => {
  const pair = connectedPair();
  pair.host.tamperChunk = true;
  const seeder = new BattleFileSharing({ session: pair.host, store: await verifiedStore() });
  seeder.seeding = true;
  const store = memoryStore();
  const requester = new BattleFileSharing({ session: pair.guest, store });
  try {
    await assert.rejects(requester.download("characters/materials.json"), /hash mismatch|does not match/i);
    assert.equal(store.missingChunks("characters/materials.json").length, 1);
    assert.equal(requester.pendingRequests(), 0);

    const origin = fakeOrigin();
    await syncBattleContent({
      store,
      fetchFromOrigin: origin.fetchFromOrigin,
      downloadFromPeers: (path, options) => requester.download(path, options),
    });
    assert.deepEqual(origin.requests, requiredBattlePaths());
    assert.deepEqual(contentProgress(store).missingPaths, []);
  } finally {
    seeder.close();
    requester.close();
  }
});

test("a disconnect during a friend request clears pending state and keeps the battle gate locked", async () => {
  const pair = connectedPair();
  pair.host.dropContent = true;
  const seeder = new BattleFileSharing({ session: pair.host, store: await verifiedStore() });
  seeder.seeding = true;
  const store = memoryStore();
  const requester = new BattleFileSharing({ session: pair.guest, store, channelWaitMs: 10 });
  try {
    const download = requester.download("characters/archer.obj");
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.equal(requester.pendingRequests(), 1);
    disconnect(pair);
    await assert.rejects(download, /disconnected/);
    assert.equal(requester.pendingRequests(), 0);

    let localContentReady = false;
    await assert.rejects(
      syncBattleContent({
        store,
        fetchFromOrigin: fakeOrigin({ fail: true }).fetchFromOrigin,
        downloadFromPeers: (path, options) => requester.download(path, options),
      }).then(() => {
        localContentReady = true;
      }),
      /failed with 503/,
    );
    assert.equal(localContentReady, false);
    assert.equal(
      canStartBattle({ peerConnected: true, localReady: true, localContentReady, peerReadiness: null }),
      false,
    );
  } finally {
    seeder.close();
    requester.close();
  }
});

test("a friend that never answers times out, clears pending state, and falls back to HTTPS", async () => {
  const pair = connectedPair();
  const store = memoryStore();
  const requester = new BattleFileSharing({ session: pair.guest, store, requestTimeoutMs: 15 });
  try {
    await assert.rejects(requester.download("characters/soldier.obj"), /timed out/);
    assert.equal(requester.pendingRequests(), 0);
    const origin = fakeOrigin();
    await syncBattleContent({
      store,
      fetchFromOrigin: origin.fetchFromOrigin,
      downloadFromPeers: (path, options) => requester.download(path, options),
    });
    assert.deepEqual(origin.requests, requiredBattlePaths());
  } finally {
    requester.close();
  }
});

test("without a friend content channel the request falls back after the channel wait", async () => {
  const session = new FakeSession("solo");
  const requester = new BattleFileSharing({ session, store: memoryStore(), channelWaitMs: 10 });
  try {
    await assert.rejects(requester.download("characters/archer.obj"), /No friend content channel/);
  } finally {
    requester.close();
  }
});

test("closing for battle stops serving and rejects in-flight requests", async () => {
  const pair = connectedPair();
  pair.host.dropContent = true;
  const seeder = new BattleFileSharing({ session: pair.host, store: await verifiedStore() });
  seeder.seeding = true;
  const requester = new BattleFileSharing({ session: pair.guest, store: memoryStore() });
  const download = requester.download("characters/archer.obj");
  await new Promise((resolve) => setTimeout(resolve, 10));
  seeder.close();
  requester.close();
  assert.equal(seeder.seeding, false);
  await assert.rejects(download, /closed/);
  assert.equal(requester.pendingRequests(), 0);
  await assert.rejects(requester.download("characters/archer.obj"), /closed/);
});

test("battle file sharing requires a content-sharing session", () => {
  const session = new FakeSession("local");
  session.contentSharing = false;
  assert.throws(() => new BattleFileSharing({ session, store: memoryStore() }), /contentSharing enabled/);
});

test("the persistent cache is release/content scoped and evicts corrupt entries", async () => {
  const persistence = new MemoryChunkPersistence();
  const first = memoryStore(persistence);
  await syncBattleContent({ store: first, fetchFromOrigin: fakeOrigin().fetchFromOrigin });

  const namespace = `${BATTLE_CONTENT_MANIFEST.game.id}\0${BATTLE_CONTENT_MANIFEST.game.version}`;
  const entries = await persistence.list(namespace);
  assert.equal(entries.length, requiredBattlePaths().length);
  const corrupt = entries.find((entry) => entry.path === "characters/materials.json");
  const bytes = new Uint8Array(corrupt.bytes);
  bytes[0] ^= 0xff;
  await persistence.put(namespace, corrupt.path, corrupt.index, bytes);

  const second = memoryStore(persistence);
  assert.deepEqual(await second.ready, { accepted: entries.length - 1, rejected: 1 });
  const origin = fakeOrigin();
  await syncBattleContent({ store: second, fetchFromOrigin: origin.fetchFromOrigin });
  assert.deepEqual(origin.requests, ["characters/materials.json"]);
});

test("the controller wires GameFiles sharing, opt-in serving, HTTPS fallback, and battle-start pause", () => {
  assert.match(controller, /new BattleFileSharing\(\{ session: current, store \}\)/);
  assert.match(controller, /if \(current\.contentSharing\)/);
  assert.match(controller, /contentSharing: battleContentSharingEnabled\(\)/);
  assert.match(controller, /contentSeedToggle\.checked = false/);
  assert.match(controller, /content\.sharing\.seeding = contentSeedToggle\.checked && !content\.paused/);
  assert.match(controller, /entry\.sharing\?\.download\(path, options\) \?\? null/);
  assert.match(controller, /originFetcher\(contentBaseUrl\(\)\)/);
  assert.doesNotMatch(controller, /searchParams\.get\("content/);
  assert.match(controller, /pauseBulkContent\(\);\s*window\.dispatchEvent/);
  assert.match(controller, /content\.sharing\?\.close\(\)/);
  assert.match(controller, /canStartBattle\(\{ peerConnected, localReady, localContentReady, peerReadiness \}\)/);
});
