import { BATTLE_CONTENT_MANIFEST } from "./battle-content-manifest.mjs";
import { manifestFile, validateTrustedManifest } from "./vendor/multiplayer-setup-service/content-verification.js";
import { GameFiles } from "./vendor/multiplayer-setup-service/game-files.js";
import {
  IndexedDbChunkPersistence,
  MemoryChunkPersistence,
  PersistentVerifiedChunkStore,
} from "./vendor/multiplayer-setup-service/persistent-verified-chunk-store.js";

export const CONTENT_STATES = Object.freeze(["idle", "checking", "downloading", "verified", "failed"]);

// How long a missing file waits for the friend's content channel before using HTTPS.
export const FRIEND_CHANNEL_WAIT_MS = 1_500;
// A friend's transfer that makes no verified progress for this long falls back to HTTPS.
export const FRIEND_REQUEST_TIMEOUT_MS = 5_000;
// Durable verified-cache budget for Online Battle content.
export const BATTLE_CONTENT_CACHE_BYTES = 64 * 1024 * 1024;

export function requiredBattlePaths(manifest = BATTLE_CONTENT_MANIFEST) {
  validateTrustedManifest(manifest);
  return manifest.files.map((file) => file.path);
}

/** The lobby opts in to peer content sharing only while the verified battle-content gate has files to verify. */
export function battleContentSharingEnabled(manifest = BATTLE_CONTENT_MANIFEST) {
  return requiredBattlePaths(manifest).length > 0;
}

export function createBattleContentStore({
  manifest = BATTLE_CONTENT_MANIFEST,
  persistence = globalThis.indexedDB ? new IndexedDbChunkPersistence() : new MemoryChunkPersistence(),
  maxBytes = BATTLE_CONTENT_CACHE_BYTES,
} = {}) {
  return new PersistentVerifiedChunkStore({ manifest, persistence, maxBytes });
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
 * The Online Battle peer path for battle files, built on the upstream `GameFiles`
 * request/provide layer and its `ContentTransfer`.
 *
 * Requests go over the friend's content channel; the bytes `requestFile` resolves with
 * have passed per-chunk and whole-file verification against Medieval's own manifest.
 * The provider serves only fully verified local files, and only after the player opted
 * in to sharing. `close()` stops serving and rejects pending requests.
 */
export class BattleFileSharing extends EventTarget {
  constructor({
    session,
    store,
    manifest = BATTLE_CONTENT_MANIFEST,
    channelWaitMs = FRIEND_CHANNEL_WAIT_MS,
    requestTimeoutMs = FRIEND_REQUEST_TIMEOUT_MS,
  }) {
    super();
    this.session = session;
    this.store = store;
    this.channelWaitMs = channelWaitMs;
    this.files = new GameFiles({ session, manifest, requestTimeoutMs });
    this.seeding = false;
    this.closed = false;
    this.uploadedBytes = 0;
    this.waits = new Set();
    for (const path of requiredBattlePaths(manifest)) {
      this.files.provide(path, () => this.#serve(path));
    }
    this.files.addEventListener("sent", (event) => {
      this.uploadedBytes += manifestFile(manifest, event.detail.path).bytes;
      this.dispatchEvent(new CustomEvent("upload", { detail: { uploadedBytes: this.uploadedBytes } }));
    });
  }

  /** Request one file from the friend; resolves with manifest-verified bytes. */
  async download(path, { onTransferProgress = () => {} } = {}) {
    if (this.closed) throw new Error("Battle file sharing is closed");
    const peerId = await this.#friendWithContentChannel();
    if (!peerId || this.closed) throw new Error(`No friend content channel for ${path}`);
    const onProgress = (event) => {
      if (event.detail.peerId === peerId && event.detail.path === path) onTransferProgress(event.detail);
    };
    this.files.addEventListener("progress", onProgress);
    try {
      return await this.files.requestFile(peerId, path);
    } finally {
      this.files.removeEventListener("progress", onProgress);
    }
  }

  pendingRequests() {
    return this.files.pending.size;
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.seeding = false;
    for (const finish of [...this.waits]) finish(null);
    this.files.close();
  }

  async #serve(path) {
    if (!this.seeding || this.closed || this.store.missingChunks(path).length > 0) return null;
    return this.store.assembleFile(path);
  }

  #friendWithContentChannel() {
    const ready = () => this.session.contentPeerIds()[0] ?? null;
    const now = ready();
    if (now || this.closed) return Promise.resolve(now);
    return new Promise((resolve) => {
      const finish = (peerId) => {
        clearTimeout(timer);
        this.session.removeEventListener("content-peer-ready", onReady);
        this.waits.delete(finish);
        resolve(peerId);
      };
      const onReady = () => {
        const peerId = ready();
        if (peerId) finish(peerId);
      };
      const timer = setTimeout(() => finish(null), this.channelWaitMs);
      this.waits.add(finish);
      this.session.addEventListener("content-peer-ready", onReady);
    });
  }
}

/**
 * Bring every required battle file into the verified store.
 *
 * `downloadFromPeers(path, { onTransferProgress })` returns a promise for the file's
 * bytes from a friend, or null when there is no peer path. Peer failures fall back to
 * the HTTPS origin. Every byte is verified against the trusted manifest before it
 * counts, and the gate opens only after whole-file verification of the complete set.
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
    const report = (partialBytes = 0) => {
      const progress = contentProgress(store, manifest);
      onProgress({ phase: "downloading", source, ...progress, verifiedBytes: progress.verifiedBytes + partialBytes });
    };
    const peerDownload = downloadFromPeers(file.path, {
      // ContentTransfer verifies each chunk's hash before it reports progress.
      onTransferProgress: ({ receivedChunks }) => {
        if (!isCancelled()) report(Math.min(receivedChunks * file.chunks.bytes, file.bytes));
      },
    });
    if (peerDownload) {
      report();
      try {
        await store.putFile(file.path, await peerDownload);
      } catch {
        // Peers are an optimization; the HTTPS origin remains authoritative for bytes.
      }
    }
    if (isCancelled()) throw new Error("Battle content sync was cancelled");
    if (store.missingChunks(file.path).length > 0) {
      source = "server";
      report();
      await store.putFile(file.path, await fetchFromOrigin(file.path));
    }
    report();
  }

  for (const file of manifest.files) {
    await store.assembleFile(file.path);
  }
  const progress = contentProgress(store, manifest);
  onProgress({ phase: "verified", source: null, ...progress });
  return progress;
}
