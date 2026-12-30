// The battle army's scenes as GLBs with PNG images, which Blender can read (kits/battle-army.md):
//   ASSET_TOOLING_KTX=<ktx> bun kits/battle-army-png.ts <unpacked battle-army.kit.tar> <directory>
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { NodeIO } from "asset-tooling/gltf.ts";
import { ALL_EXTENSIONS } from "asset-tooling/gltf.ts";
import { ARMY } from "./battle-army-figures.ts";
import { armyKey } from "./battle-army.ts";

if (import.meta.main) {
  const [kit, out] = process.argv.slice(2);
  if (!kit || !out) { console.error("Usage: bun kits/battle-army-png.ts <unpacked battle-army.kit.tar> <directory>"); process.exit(2); }
  const ktx = process.env.ASSET_TOOLING_KTX ?? "ktx", io = new NodeIO().registerExtensions(ALL_EXTENSIONS), work = await mkdtemp(path.join(os.tmpdir(), "battle-army-"));
  await mkdir(out, { recursive: true });
  for (const soldier of ARMY) {
    const document = await io.read(path.join(kit, "scenes", armyKey(soldier), "default.gltf")), from = path.join(work, "image.ktx2"), to = path.join(work, "image.png");
    for (const texture of document.getRoot().listTextures()) if (texture.getMimeType() === "image/ktx2") {
      await writeFile(from, texture.getImage()!);
      execFileSync(ktx, ["extract", "--transcode", "rgba8", from, to]);
      texture.setImage(new Uint8Array(await readFile(to))).setMimeType("image/png");
    }
    for (const extension of document.getRoot().listExtensionsUsed()) if (extension.extensionName === "KHR_texture_basisu") extension.dispose();
    await writeFile(path.join(out, `${soldier}.glb`), await io.writeBinary(document));
  }
  await rm(work, { recursive: true, force: true });
}
