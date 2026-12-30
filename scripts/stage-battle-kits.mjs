// Takes the kits the battle draws with and stages what it uses of them
// as web/battle-kits/<pack>.tar, for the page and for the desktop bundle.
//
//   node scripts/stage-battle-kits.mjs [--pin] [--from KIT=TAR ...]
//
// scripts/battle-kits.json names the kits and lists each pack's scenes. The game's own kit lies in this
// repository (`folder`, see kits/README.md). The others are asset-tooling releases with their SHA-256.
// They are rolling: one that was published anew fails here until its pin is moved (--pin). A pack
// holds the scenes as the kit has them, with `pack.json` naming them. `dropMips` leaves out that many
// of the largest texture levels: the battle's camera never comes close enough to show them, and they
// are three quarters of the download. `attachments` are a kit's own descriptions, put in as <name>.json.
import { createHash } from "node:crypto";
import { mkdir, readdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const pinFile = path.join(root, "scripts/battle-kits.json");
const cache = path.join(root, "target/battle-kits");
const RELEASES = "https://github.com/moritzbrantner/asset-tooling/releases/download";
const BLOCK = 512;

const plan = JSON.parse(await readFile(pinFile, "utf8"));
const pinning = process.argv.includes("--pin");
const local = new Map(
  process.argv.flatMap((word, index, words) => (words[index - 1] === "--from" ? [word.split("=")] : [])),
);

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

async function release(kit) {
  const { tar, sha256: pinned } = plan.kits[kit];
  const cached = path.join(cache, tar);
  let bytes = await readFile(local.get(kit) ?? cached).catch(() => null);
  if (!local.has(kit) && (!bytes || sha256(bytes) !== pinned)) {
    const response = await fetch(`${RELEASES}/${kit}/${tar}`, { signal: AbortSignal.timeout(180_000) });
    if (!response.ok) throw new Error(`${kit}: ${response.status} ${response.url}`);
    bytes = Buffer.from(await response.arrayBuffer());
    await mkdir(cache, { recursive: true });
    await writeFile(cached, bytes);
  }
  const found = sha256(bytes);
  if (pinning && pinned) plan.kits[kit].sha256 = found;
  else if (found !== pinned && !local.has(kit)) {
    throw new Error(`${kit}: SHA-256 ${found}, pinned ${pinned} (published anew? look at it, then run with --pin)`);
  }
  return bytes;
}

function unpack(tar) {
  const files = new Map();
  const text = (from, length) => tar.toString("utf8", from, from + length).replace(/\0.*$/s, "").trim();
  for (let at = 0; at + BLOCK <= tar.length && tar[at] !== 0; ) {
    const size = parseInt(text(at + 124, 12), 8);
    const prefix = text(at + 345, 155);
    files.set(prefix ? `${prefix}/${text(at, 100)}` : text(at, 100), tar.subarray(at + BLOCK, at + BLOCK + size));
    at += BLOCK + Math.ceil(size / BLOCK) * BLOCK;
  }
  return files;
}

function pack(files) {
  const blocks = [];
  for (const [name, bytes] of files) {
    if (Buffer.byteLength(name) > 100) throw new Error(`name too long for a tar: ${name}`);
    const header = Buffer.alloc(BLOCK);
    const octal = (value, at, length) => header.write(value.toString(8).padStart(length - 1, "0"), at);
    header.write(name, 0);
    octal(0o644, 100, 8);
    octal(0, 108, 8);
    octal(0, 116, 8);
    octal(bytes.length, 124, 12);
    octal(0, 136, 12);
    header.fill(" ", 148, 156);
    header.write("0", 156);
    header.write("ustar\x0000", 257);
    header.write(`${header.reduce((sum, byte) => sum + byte, 0).toString(8).padStart(6, "0")}\0 `, 148);
    blocks.push(header, bytes, Buffer.alloc((BLOCK - (bytes.length % BLOCK)) % BLOCK));
  }
  return Buffer.concat([...blocks, Buffer.alloc(BLOCK * 2)]);
}

// A KTX2 file without its `drop` largest levels. Levels are stored apart; ETC1S (BasisLZ) also
// lists every level's slices in the global data, after the codebooks' header.
function dropMips(file, drop) {
  const u32 = (at) => file.readUInt32LE(at);
  const u64 = (at) => Number(file.readBigUInt64LE(at));
  const levels = u32(40);
  const scheme = u32(44);
  const gone = Math.min(drop, levels - 1);
  if (gone === 0) return file;
  const HEAD = 80;
  const IMAGE_DESCRIPTION = 20;
  const index = Array.from({ length: levels }, (_, level) => ({
    offset: u64(HEAD + level * 24),
    length: u64(HEAD + level * 24 + 8),
    raw: file.readBigUInt64LE(HEAD + level * 24 + 16),
  })).slice(gone);
  const part = (offset, length) => file.subarray(offset, offset + length);
  const descriptor = part(u32(48), u32(52));
  const pairs = part(u32(56), u32(60));
  let global = part(u64(64), u64(72));
  if (scheme === 1) {
    global = Buffer.concat([global.subarray(0, 20), global.subarray(20 + gone * IMAGE_DESCRIPTION)]);
  }
  const head = Buffer.from(file.subarray(0, HEAD + index.length * 24));
  head.writeUInt32LE(Math.max(1, u32(20) >> gone), 20);
  head.writeUInt32LE(Math.max(1, u32(24) >> gone), 24);
  head.writeUInt32LE(index.length, 40);
  const chunks = [head];
  let at = head.length;
  const put = (bytes, alignment) => {
    const padding = (alignment - (at % alignment)) % alignment;
    chunks.push(Buffer.alloc(padding), bytes);
    const start = at + padding;
    at = start + bytes.length;
    return start;
  };
  head.writeUInt32LE(put(descriptor, 4), 48);
  head.writeUInt32LE(pairs.length ? put(pairs, 4) : 0, 56);
  head.writeBigUInt64LE(BigInt(global.length ? put(global, 8) : 0), 64);
  head.writeBigUInt64LE(BigInt(global.length), 72);
  // Smallest level first, as the format asks for.
  for (const [level, { offset, length, raw }] of [...index.entries()].reverse()) {
    head.writeBigUInt64LE(BigInt(put(part(offset, length), 16)), HEAD + level * 24);
    head.writeBigUInt64LE(BigInt(length), HEAD + level * 24 + 8);
    head.writeBigUInt64LE(raw, HEAD + level * 24 + 16);
  }
  return Buffer.concat(chunks);
}

async function own(folder) {
  const files = new Map();
  for (const entry of await readdir(path.join(root, folder), { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const file = path.join(entry.parentPath, entry.name);
    files.set(path.relative(path.join(root, folder), file).split(path.sep).join("/"), await readFile(file));
  }
  return files;
}

const kits = new Map();
for (const [kit, { folder }] of Object.entries(plan.kits)) {
  kits.set(kit, folder && !local.has(kit) ? await own(folder) : unpack(await release(kit)));
}
if (pinning) await writeFile(pinFile, `${JSON.stringify(plan, null, 2)}\n`);

const out = path.join(root, "web/battle-kits");
await mkdir(out, { recursive: true });
for (const [name, groups] of Object.entries(plan.packs)) {
  const files = new Map();
  const scenes = {};
  for (const { kit, scenes: keys, dropMips: drop, attachments = [] } of groups) {
    const kitFiles = kits.get(kit);
    if (attachments.length > 0) {
      const { assets } = JSON.parse(kitFiles.get("manifest.json").toString("utf8"));
      const known = assets.flatMap((asset) => asset.attachments ?? []);
      for (const name of attachments) {
        const file = known.find((attachment) => attachment.name === name);
        if (!file) throw new Error(`${kit} has no ${name}`);
        files.set(`${name}.json`, kitFiles.get(file.path));
      }
    }
    for (const key of keys) {
      const file = `scenes/${key}.gltf`;
      const scene = kitFiles.get(file);
      if (!scene) throw new Error(`${kit} has no ${key}`);
      scenes[key] = file;
      const json = JSON.parse(scene.toString("utf8"));
      // The kits name a KTX2 image in its extension only; glTF readers want the plain field too.
      for (const texture of json.textures ?? []) texture.source ??= texture.extensions?.KHR_texture_basisu?.source;
      files.set(file, Buffer.from(JSON.stringify(json)));
      for (const { uri } of [...(json.buffers ?? []), ...(json.images ?? [])]) {
        const resource = path.posix.join(path.posix.dirname(file), uri);
        const bytes = kitFiles.get(resource);
        if (!bytes) throw new Error(`${key} misses ${resource}`);
        files.set(resource, resource.endsWith(".ktx2") ? dropMips(bytes, drop ?? 0) : bytes);
      }
    }
  }
  const tar = pack([["pack.json", Buffer.from(JSON.stringify({ scenes }))], ...files]);
  await writeFile(path.join(out, `${name}.tar`), tar);
  console.log(`web/battle-kits/${name}.tar: ${files.size} files, ${(tar.length / 1e6).toFixed(2)} MB`);
}
