import { BATTLE_CONTENT_MANIFEST } from "./battle-content-manifest.mjs";
import { validateTrustedManifest } from "./vendor/multiplayer-setup-service/content-verification.js";
import {
  IndexedDbChunkPersistence,
  MemoryChunkPersistence,
  PersistentVerifiedChunkStore,
} from "./vendor/multiplayer-setup-service/persistent-verified-chunk-store.js";

export const CONTENT_STATES = Object.freeze(["idle", "checking", "downloading", "verified", "failed"]);

// How long a missing file waits for a friend's seed advertisement before using HTTPS.
export const PEER_SEED_GRACE_MS = 1_500;
// Durable verified-cache budget for Online Battle content.
export const BATTLE_CONTENT_CACHE_BYTES = 64 * 1024 * 1024;

export function requiredBattlePaths(manifest = BATTLE_CONTENT_MANIFEST) {
  validateTrustedManifest(manifest);
  return manifest.files.map((file) => file.path);
}

export function createBattleContentStore({
  manifest = BATTLE_CONTENT_MANIFEST,
  persistence = globalThis.indexedDB ? new IndexedDbChunkPersistence() : new MemoryChunkPersistence(),
  maxBytes = BATTLE_CONTENT_CACHE_BYTES,
} = {}) {
  return new PersistentVerifiedChunkStore({ manifest, persistence, maxBytes });
}

/**
 * The store handed to the peer chunk exchange. Received chunks still go through the
 * verified store; serving chunks to a peer happens only after the player opted in.
 */
export class SeedGatedStore {
  constructor(store) {
    this.store = store;
    this.seeding = false;
    this.paused = false;
    this.uploadedBytes = 0;
    this.onUpload = null;
  }

  putChunk(path, index, value) {
    return this.store.putChunk(path, index, value);
  }

  getChunk(path, index) {
    if (!this.seeding || this.paused) return null;
    const chunk = this.store.getChunk(path, index);
    if (chunk) {
      this.uploadedBytes += chunk.byteLength;
      this.onUpload?.(this.uploadedBytes);
    }
    return chunk;
  }
}

/** Progress derived only from chunks that passed local verification. */
export function contentProgress(store, manifest = BATTLE_CONTENT_MANIFEST) {
  let verifiedChunks = 0;
  let totalChunks = 0;
  let verifiedBytes = 0;
  let totalBytes = 0;
  const missingPaths = [];
  for (const file of manifest.files) {
    const missing = new Set(store.missingChunks(file.path));
    const count = file.chunks.sha256.length;
    totalChunks += count;
    totalBytes += file.bytes;
    for (let index = 0; index < count; index += 1) {
      if (missing.has(index)) continue;
      verifiedChunks += 1;
      verifiedBytes += Math.min(file.chunks.bytes, file.bytes - index * file.chunks.bytes);
    }
    if (missing.size > 0) missingPaths.push(file.path);
  }
  return { verifiedChunks, totalChunks, verifiedBytes, totalBytes, missingPaths };
}

export function verifiedPaths(store, manifest = BATTLE_CONTENT_MANIFEST) {
  return manifest.files.filter((file) => store.missingChunks(file.path).length === 0).map((file) => file.path);
}

export function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

export function originFetcher(baseUrl, fetchImpl = globalThis.fetch) {
  const base = new URL(baseUrl);
  return async (path) => {
    const response = await fetchImpl(new URL(path, base), { credentials: "omit", redirect: "error" });
    if (!response.ok) throw new Error(`Battle content request for ${path} failed with ${response.status}`);
    return new Uint8Array(await response.arrayBuffer());
  };
}

/**
 * Bring every required battle file into the verified store.
 *
 * `downloadFromPeers(path)` returns a promise for a swarm download, or null when no
 * friend advertises the file. Peer failures fall back to the HTTPS origin. Every byte
 * is verified against the trusted manifest before it counts, and the gate opens only
 * after whole-file verification of the complete set.
 */
export async function syncBattleContent({
  store,
  manifest = BATTLE_CONTENT_MANIFEST,
  downloadFromPeers = () => null,
  fetchFromOrigin,
  onProgress = () => {},
  isCancelled = () => false,
}) {
  await store.ready;
  onProgress({ phase: "checking", source: null, ...contentProgress(store, manifest) });

  for (const file of manifest.files) {
    if (isCancelled()) throw new Error("Battle content sync was cancelled");
    if (store.missingChunks(file.path).length === 0) continue;

    let source = "friend";
    const peerDownload = downloadFromPeers(file.path);
    if (peerDownload) {
      onProgress({ phase: "downloading", source, ...contentProgress(store, manifest) });
      try {
        await peerDownload;
      } catch {
        // Peers are an optimization; the HTTPS origin remains authoritative for bytes.
      }
    }
    if (isCancelled()) throw new Error("Battle content sync was cancelled");
    if (store.missingChunks(file.path).length > 0) {
      source = "server";
      onProgress({ phase: "downloading", source, ...contentProgress(store, manifest) });
      await store.putFile(file.path, await fetchFromOrigin(file.path));
    }
    onProgress({ phase: "downloading", source, ...contentProgress(store, manifest) });
  }

  for (const file of manifest.files) {
    await store.assembleFile(file.path);
  }
  const progress = contentProgress(store, manifest);
  onProgress({ phase: "verified", source: null, ...progress });
  return progress;
}
