import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import {
  buildBattleContentManifest,
  renderBattleContentModule,
} from "../scripts/build-battle-content-manifest.mjs";
import { BATTLE_CONTENT_FINGERPRINT, BATTLE_CONTENT_MANIFEST } from "../web/battle-content-manifest.mjs";
import {
  SeedGatedStore,
  contentProgress,
  createBattleContentStore,
  originFetcher,
  requiredBattlePaths,
  syncBattleContent,
  verifiedPaths,
} from "../web/online-battle-content.mjs";
import { MEDIEVAL_RELEASE } from "../web/online-battle-model.mjs";
import { MemoryChunkPersistence } from "../web/vendor/multiplayer-setup-service/persistent-verified-chunk-store.js";

const controller = await readFile(new URL("../web/online-battle.js", import.meta.url), "utf8");
const committedModule = await readFile(new URL("../web/battle-content-manifest.mjs", import.meta.url), "utf8");

async function servedBytes(path) {
  return new Uint8Array(await readFile(new URL(`../web/battle-content/${path}`, import.meta.url)));
}

function fakeOrigin({ corrupt = null } = {}) {
  const requests = [];
  const fetchImpl = async (url) => {
    const path = url.pathname.replace(/^\/battle-content\//, "");
    requests.push(path);
    const bytes = await servedBytes(path);
    if (path === corrupt) bytes[0] ^= 0xff;
    return new Response(bytes, { status: 200 });
  };
  return { requests, fetchFromOrigin: originFetcher("https://medieval.example/battle-content/", fetchImpl) };
}

function memoryStore(persistence = new MemoryChunkPersistence()) {
  return createBattleContentStore({ persistence });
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

test("verified chunks from a friend avoid the origin; a failing friend falls back to HTTPS", async () => {
  const store = memoryStore();
  const origin = fakeOrigin();
  const fromFriend = new Set(["characters/archer.obj", "characters/soldier.obj"]);
  await syncBattleContent({
    store,
    fetchFromOrigin: origin.fetchFromOrigin,
    downloadFromPeers: (path) => {
      if (!fromFriend.has(path)) return Promise.reject(new Error("friend does not share this file"));
      return servedBytes(path).then((bytes) => store.putChunk(path, 0, bytes));
    },
  });
  assert.deepEqual(origin.requests, ["characters/knight.obj", "characters/materials.json"]);
  assert.deepEqual(contentProgress(store).missingPaths, []);
});

test("a friend's corrupt chunk is rejected and the origin supplies the trusted bytes", async () => {
  const store = memoryStore();
  const origin = fakeOrigin();
  await syncBattleContent({
    store,
    fetchFromOrigin: origin.fetchFromOrigin,
    downloadFromPeers: async (path) => {
      const bytes = await servedBytes(path);
      bytes[0] ^= 0xff;
      await store.putChunk(path, 0, bytes);
    },
  });
  assert.deepEqual(origin.requests, requiredBattlePaths());
  assert.deepEqual(contentProgress(store).missingPaths, []);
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

test("seeding serves nothing until the player opts in and stops when battle begins", async () => {
  const store = memoryStore();
  await syncBattleContent({ store, fetchFromOrigin: fakeOrigin().fetchFromOrigin });
  const gated = new SeedGatedStore(store);
  assert.equal(gated.getChunk("characters/archer.obj", 0), null);
  assert.equal(gated.uploadedBytes, 0);

  gated.seeding = true;
  const chunk = gated.getChunk("characters/archer.obj", 0);
  assert.equal(chunk.byteLength, BATTLE_CONTENT_MANIFEST.files[0].bytes);
  assert.equal(gated.uploadedBytes, chunk.byteLength);

  gated.paused = true;
  assert.equal(gated.getChunk("characters/archer.obj", 0), null);
});

test("the controller wires opt-in seeding, relay-safe peers, HTTPS fallback, and battle-start pause", () => {
  assert.match(controller, /new ContentSeederDiscovery\(/);
  assert.match(controller, /new ContentPeerPool\(\{ session: current \}\)/);
  assert.doesNotMatch(controller, /relayPolicy/);
  assert.match(controller, /new ContentSwarmDownloader\(/);
  assert.match(controller, /contentSeedToggle\.checked = false/);
  assert.match(controller, /setSeederEnabled\(true, \{ paths \}\)/);
  assert.match(controller, /originFetcher\(contentBaseUrl\(\)\)/);
  assert.doesNotMatch(controller, /searchParams\.get\("content/);
  assert.match(controller, /pauseBulkContent\(\);\s*window\.dispatchEvent/);
  assert.match(controller, /sessionUploadBudget\(content\.session\)\.setPaused\(true\)/);
  assert.match(controller, /canStartBattle\(\{ peerConnected, localReady, localContentReady, peerReadiness \}\)/);
});
