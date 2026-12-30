// The battle army (kits/battle-army.md): the build itself stops at a sliding foot, so what is asked here is what a game that draws
// thousands relies on. The build runs with ASSET_TOOLING_BLENDER only.
import test from "node:test";
import assert from "node:assert/strict";
import os from "node:os";
import path from "node:path";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { verifyAssetBundleTar } from "asset-tooling/asset-bundle-pack.ts";
import { GLTF_RESOURCES_BUNDLE_PROFILE, verifyAssetBundle } from "asset-tooling/asset-bundle.ts";
import { ARMY, FOOT_CLIPS, FOOT_SOLDIERS, RIDE_CLIPS } from "../battle-army-figures.ts";
import { denseClip, rigOf, worldOf } from "asset-tooling/skeletal-clip.ts";
import { BUDGET, armyKey, buildBattleArmy } from "../battle-army.ts";
import { kitBudget, kitBudgetViolations, kitCost } from "asset-tooling/game-kit.ts";

test("every soldier answers to the clip names a game picks by what the soldier does", () => {
  const shared = ["attack", "attack2", "cheer", "death", "death2", "hit", "idle", "idle2", "ready", "rout", "run", "walk"];
  for (const clips of [...FOOT_SOLDIERS.map((soldier) => FOOT_CLIPS[soldier]), RIDE_CLIPS]) assert.deepEqual(shared.filter((name) => !(name in clips)), []);
});

test("the recipe builds a verified kit of soldiers that stand, ride and point their lances ahead", {
  skip: process.env.ASSET_TOOLING_BLENDER ? false : "set ASSET_TOOLING_BLENDER to a Blender (snap Blender: TMPDIR under $HOME)", timeout: 1_000_000,
}, async () => {
  const outDir = await mkdtemp(path.join(os.tmpdir(), "battle-army-"));
  try {
    const built = await buildBattleArmy({ outDir });
    await verifyAssetBundleTar(await readFile(built.tar), { sha256: built.tarSha256, ref: built.exportRef });
    const { manifest } = await verifyAssetBundle(built.bundleDir, built.exportRef, { profile: GLTF_RESOURCES_BUNDLE_PROFILE });
    assert.deepEqual(manifest.assets.map((entry) => entry.key).sort(), ARMY.map(armyKey).sort());
    assert.deepEqual(kitBudgetViolations(await kitCost(built.bundleDir), kitBudget(BUDGET)), []);
    for (const soldier of ARMY) {
      const root = built.documents.get(soldier)!.getRoot(), drawn = root.listNodes().filter((node) => node.getMesh());
      assert.deepEqual(drawn.map((node) => node.getName()).sort(), ["lod0", "lod1", "lod2"]);
      assert.equal(new Set(drawn.map((node) => node.getSkin())).size, 1, `${soldier}: one skeleton for every level`);
      const armed = root.listMaterials().filter((material) => material.getExtras().arms);
      assert.deepEqual(armed.map((material) => material.getName()), [`battle-army-${soldier}`]);
    }

    // The rider looks where the horse goes, sits on its back and holds the lance level in the charge.
    const document = built.documents.get("knight")!, rig = rigOf(document, "horse.Body"), at = (name: string) => rig.index.get(name)!;
    const charge = denseClip(rig, document.getRoot().listAnimations().find((animation) => animation.getName() === "charge")!);
    for (const pose of charge.poses) {
      const { p } = worldOf(rig, pose);
      assert.ok(p[at("horse.Head")]![2] > 0.4, "the horse looks along +Z");
      assert.ok(p[at("hand_l")]![2] > p[at("clavicle_l")]![2], "the rider's shield is in front of the rider");
      assert.ok(p[at("pelvis")]![1] > 1.2 && p[at("Head")]![1] > p[at("horse.Head")]![1], "the rider sits upon the horse");
    }
  } finally {
    await rm(outDir, { recursive: true, force: true });
  }
});
