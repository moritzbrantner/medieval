// Take the clips the battle army needs out of an unpacked humanoid animation kit into the one file its build reads
// (kits/battle-army.md), so that build needs neither the network nor the kit's own hours:
//   gh release download humanoid-animations -p '*.kit.tar' && tar xf humanoid-animations.kit.tar -C <directory>
//   bun kits/pick-battle-army-motions.ts --kit <directory>
// Run it again when `kits/battle-army-figures.ts` names another clip or the kit's clips got better, and commit the file
// with the new `ARMY_SOURCES` hash it prints.
import path from "node:path";
import { mkdir, writeFile } from "node:fs/promises";
import { Logger, NodeIO } from "asset-tooling/gltf.ts";
import { cloneDocument } from "asset-tooling/gltf.ts";
import { ARMY_MOTIONS, armySourceClips } from "./battle-army-figures.ts";
import { sha256Bytes } from "asset-tooling/hash.ts";
import { openAnimationKit } from "asset-tooling/humanoid-animation-fit.ts";
import { denseClip, rigOf, writeClip } from "asset-tooling/skeletal-clip.ts";
import { skeletonDocument } from "asset-tooling/scripts/build-humanoid-animations.ts";
import { compactClips } from "asset-tooling/scripts/pack-downloads.ts";

/** The soldiers' hands are fists. */
const FINGERS = /^(index|middle|ring|pinky|thumb)_/;

if (import.meta.main) {
  const at = process.argv.indexOf("--kit");
  if (at < 0) { console.error("Usage: bun kits/pick-battle-army-motions.ts --kit <unpacked humanoid-animations.kit.tar>"); process.exit(2); }
  const kit = await openAnimationKit(path.resolve(process.argv[at + 1]!)), names = armySourceClips(), entries = [];
  const first = await kit.clip(names[0]!, "male"), out = cloneDocument(skeletonDocument(first.document)).setLogger(new Logger(Logger.Verbosity.WARN)), rig = rigOf(out);
  for (const name of names) {
    const { entry, document } = await kit.clip(name, "male"), from = rigOf(document);
    const clip = denseClip(from, document.getRoot().listAnimations().find((animation) => animation.getName() === name)!);
    writeClip(out, rig, { ...clip, turns: new Set([...clip.turns].filter((j) => !FINGERS.test(rig.names[j]!))) }, { tolerance: 2e-4 });
    entries.push(entry);
  }
  await compactClips(out);
  out.getRoot().getAsset().extras = { kit: kit.catalogue.kit, clips: entries, sources: kit.catalogue.sources };
  const bytes = await new NodeIO().writeBinary(out), file = path.resolve(import.meta.dir, "..", ARMY_MOTIONS);
  await mkdir(path.dirname(file), { recursive: true });
  await writeFile(file, bytes);
  console.log(JSON.stringify({ file: ARMY_MOTIONS, clips: names.length, bytes: bytes.byteLength, sha256: sha256Bytes(bytes) }, null, 2));
}
