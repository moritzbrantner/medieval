// Build the soldiers of a mass battle (kits/battle-army.md):
//   ASSET_TOOLING_BLENDER=<blender> ASSET_TOOLING_KTX=<ktx> bun kits/battle-army.ts [--textures half]
// For each kind one external.blender.script@1 run lays the low levels on the detailed soldier and bakes their one atlas
// (kits/recipes/battle_army.py); kits/battle-army-figures.ts makes its movements of the humanoid kit's recordings and puts the knight
// on the animal kit's horse. Every movement is measured on the finished soldier: a foot that slides fails the build.
import path from "node:path";
import { mkdir, readFile } from "node:fs/promises";
import { NodeIO, type Document, type Material, type Node } from "asset-tooling/gltf.ts";
import { ALL_EXTENSIONS } from "asset-tooling/gltf.ts";
import { mergeDocuments, prune, simplifyPrimitive, unpartition, weldPrimitive } from "asset-tooling/gltf.ts";
import { MeshoptSimplifier } from "asset-tooling/gltf.ts";
import type { AnimationCatalogue, CatalogueClip } from "asset-tooling/animation-catalogue.ts";
import { GLTF_RESOURCES_BUNDLE_PROFILE } from "asset-tooling/asset-bundle.ts";
import { resolveAssetObject, storeAssetObject } from "asset-tooling/asset-store.ts";
import { ARMY, ARMY_DRESSED, ARMY_HORSE, ARMY_LEVELS, ARMY_MOTIONS, FOOT_CLIPS, RIDE_CLIPS, aimLance, caparison, clothNormals, composeClip, readTriangles, rideClip, seatOn, type FootSoldier, type Soldier } from "./battle-army-figures.ts";
import { TOOLING, readKitRecipe, runGameKit } from "asset-tooling/game-kit.ts";
import { runBlenderRecipe, blenderScriptSpec } from "asset-tooling/blender-recipe-run.ts";
import { canonicalJson } from "asset-tooling/canonical.ts";
import { sha256Bytes } from "asset-tooling/hash.ts";
import { exportKitBundle, ktx2Assets } from "asset-tooling/kit-bundle.ts";
import type { AssetRef } from "asset-tooling/operations.ts";
import { measureFeet } from "asset-tooling/foot-contacts.ts";
import { HUMANOID_LEGS, retargetClip } from "asset-tooling/humanoid-retarget.ts";
import { add, denseClip, qmul, restPoseOf, rigOf, rotate, worldOf, writeClip, type DenseClip, type Q4, type Rig, type V3 } from "asset-tooling/skeletal-clip.ts";
import { useSharedGenerationCache } from "asset-tooling/scripts/generation-cache.ts";

type Json = Record<string, any>;
const ROOT = path.join(import.meta.dirname, ".."), RECIPES = path.join(import.meta.dirname, "recipes");
/** What the kit may cost: materials, megabytes of textures on the graphics card and of download, and what one entry may. */
export const BUDGET = { materials: 5, textureMemoryMB: 18, downloadMB: 7, maxTriangles: 3100, maxDrawCalls: 9 };
/** The name of the kit, in the keys and the folder. */
export const ARMY_KIT = "battle-army";
export const ARMY_TAR_NAME = "battle-army.kit.tar";
export const ARMY_DESCRIPTOR = "battle-army-descriptor";
export const armyKey = (soldier: Soldier) => `${ARMY_KIT}.${soldier}`;
/** The authored inputs, byte for byte. */
export const ARMY_SOURCES = {
  [ARMY_DRESSED]: "21fac8cd1ae3b7f086fe7159f20fd8126b3af2ae2fe0752e9eceb611f1ac700d",
  [ARMY_HORSE]: "bf44d0cd3be3722ca44c3458920a610598efe64a6e8b0e7e3f69239e54b62d82",
  [ARMY_MOTIONS]: "99320f878e89d6f8f578ec6744dfc2f82c3c32f54b41ddf908d7c1ed8d136a51",
} as const;
/** Which of the humanoid sockets holds what. */
const GRIPS = { spear: "hand_r.staff", lance: "hand_r.staff", shield: "hand_l.shield", bow: "hand_l.bow" } as const;
/** A planted foot may move this far over the ground, in metres. */
export const ARMY_SLIDE = 0.03;
/** Squares of the caparison along the horse, over its back and down its side, and the share of the horse's triangles, by level. */
const CAPARISON = [[8, 4, 2], [4, 2, 1], [2, 1, 1]] as const, HORSE_SHARE = [1, 0.42, 0.2] as const;
/** The joint the saddle lies on. */
const SADDLE = "horse.Chest";
const round = (value: number, digits = 4) => Math.round(value * 10 ** digits) / 10 ** digits + 0;

async function authored(file: keyof typeof ARMY_SOURCES) {
  const bytes = new Uint8Array(await readFile(path.join(ROOT, file)));
  const sha256 = sha256Bytes(bytes);
  if (sha256 !== ARMY_SOURCES[file]) throw new Error(`${file} is ${sha256}, not the pinned ${ARMY_SOURCES[file]}`);
  return bytes;
}

const matrix = (q: Q4) => [0, 1, 2].map((row) => [0, 1, 2].map((column) => rotate(q, [0, 1, 2].map((k) => (k === column ? 1 : 0)) as V3)[row]!));

/** Where every weapon is held on a soldier with these joints, in the stance they rest in. */
async function gripsOn(motions: Rig, joints: Record<string, V3>) {
  const { sockets } = JSON.parse(await readFile(path.join(TOOLING, "assets/descriptors/humanoid.ranger.male.sockets.json"), "utf8")) as { sockets: { id: string; joint: string; translation: V3; rotation: Q4 }[] };
  const rest = worldOf(motions, restPoseOf(motions));
  return Object.fromEntries(Object.entries(GRIPS).map(([thing, id]) => {
    const socket = sockets.find((candidate) => candidate.id === id)!, turn = rest.r[motions.index.get(socket.joint)!]!;
    return [thing, { joint: socket.joint, turn: matrix(qmul(turn, socket.rotation)), at: add(joints[socket.joint]!, rotate(turn, socket.translation)) }];
  }));
}

/** The dressed soldiers' joints, which their nodes carry. */
function dressedJoints(document: Document, soldier: Soldier): Record<string, V3> {
  const node = document.getRoot().listNodes().find((candidate) => candidate.getName().startsWith(`${soldier}.`) && "joints" in candidate.getExtras());
  if (!node) throw new Error(`the dressed soldiers have no ${soldier}`);
  return JSON.parse(node.getExtras().joints as string) as Record<string, V3>;
}

type Moves = { rig: Rig; read: (name: string) => DenseClip; entries: Map<string, CatalogueClip> };
export type ArmyClip = { name: string; seconds: number; loop: boolean; metresPerSecond: number; slide?: number; strikeSeconds?: number };

/** A foot soldier's clips on his own figure. */
function marching(document: Document, soldier: FootSoldier, { rig, read, entries }: Moves): ArmyClip[] {
  const own = rigOf(document);
  return Object.entries(FOOT_CLIPS[soldier]).map(([name, spec]) => {
    const composed = composeClip(rig, read, spec, name), entry = entries.get(spec.base)!, travel = entry.travel;
    const velocity: [number, number] = travel ? [travel.direction[0] * travel.metresPerSecond, travel.direction[1] * travel.metresPerSecond] : [0, 0];
    const feet = entry.layer === "full" && entry.contacts !== undefined && !spec.then;
    const fitted = retargetClip(rig, own, composed, { loop: spec.loop ?? false, velocity, feet });
    writeClip(document, own, { ...fitted.clip, name }, { tolerance: 8e-4 });
    const strike = (entry.events as Json[] | undefined)?.find((event) => event.type === "strike")?.at as number | undefined;
    const measured = feet && travel ? measureFeet(own, fitted.clip, HUMANOID_LEGS, { loop: spec.loop ?? false, travels: true }) : undefined;
    return {
      name, seconds: round((composed.poses.length - 1) / composed.rate), loop: spec.loop ?? false, metresPerSecond: round(Math.hypot(...fitted.velocity)),
      ...(measured ? { slide: round(measured.slide) } : {}), ...(strike === undefined ? {} : { strikeSeconds: strike }),
    };
  });
}

/** Put the knight on the horse: one skeleton, a node for each level with the rider, the horse and its cloth. */
async function mounted(knight: Document, horse: Document, { rig: riderSource, read }: Moves): Promise<{ document: Document; clips: ArmyClip[]; triangles: number[]; seat: V3 }> {
  const animalRoot = horse.getRoot(), animalSkin = animalRoot.listSkins()[0]!, names = animalSkin.listJoints().map((joint) => joint.getName());
  // The horse has a head too.
  for (const joint of animalSkin.listJoints()) joint.setName(`horse.${joint.getName()}`);
  const animalRig = rigOf(horse, `horse.${names[0]!}`), primitive = animalRoot.listMeshes()[0]!.listPrimitives()[0]!, triangles = readTriangles(primitive);
  const seat = seatOn(triangles), catalogue = new Map(animalRoot.listAnimations().map((animation) => [animation.getName(), denseClip(animalRig, animation)]));
  // The node above the horse's joints turns it to face forward; the joints take that over, as they leave it.
  const first = animalSkin.listJoints()[0]!, turned = first.getParentNode()!.getWorldRotation() as Q4;
  for (const pose of [{ r: animalRig.rotation, t: animalRig.translation }, ...[...catalogue.values()].flatMap(({ poses }) => poses)]) {
    pose.r[0] = qmul(turned, pose.r[0]!); pose.t[0] = rotate(turned, pose.t[0]!);
  }
  first.setRotation(animalRig.rotation[0]!).setTranslation(animalRig.translation[0]!);
  const riderRig = rigOf(knight);

  const map = mergeDocuments(knight, horse), root = knight.getRoot();
  const buffer = root.listBuffers()[0]!;
  for (const animation of root.listAnimations()) animation.dispose();
  const node = (name: string, among: Node[] = root.listNodes()) => among.find((candidate) => candidate.getName() === name)!;
  const armature = map.get(animalSkin.listJoints()[0]!) as Node, rider = node("root");
  // The horse's joints hang on their own; the rider's root sits under the saddle's.
  armature.getParentNode()?.removeChild(armature);
  root.listScenes()[0]!.addChild(armature);
  rider.setName("rider");
  root.listScenes()[0]!.removeChild(rider);
  (map.get(animalSkin.listJoints().find((joint) => joint.getName() === SADDLE)!) as Node).addChild(rider);
  const riderSkin = root.listSkins().find((skin) => skin.listJoints().includes(rider))!, horseSkin = map.get(animalSkin) as typeof riderSkin;
  const skeleton = [...horseSkin.listJoints(), ...riderSkin.listJoints()];
  const binds = (skin: typeof riderSkin) => Array.from({ length: skin.listJoints().length }, (_, k) => skin.getInverseBindMatrices()!.getElement(k, []) as number[]);
  const both = knight.createSkin("horseman").setSkeleton(armature).setInverseBindMatrices(knight.createAccessor().setType("MAT4").setArray(new Float32Array([...binds(horseSkin), ...binds(riderSkin)].flat())).setBuffer(buffer));
  for (const joint of skeleton) both.addJoint(joint);
  const shift = horseSkin.listJoints().length, coat = (map.get(primitive.getMaterial()!) as Material).setName("battle-army-horse");
  const army = root.listMaterials().find((material) => material.getName() === "battle-army-knight")!;
  const counts: number[] = [];
  const horsePrimitive = map.get(primitive) as typeof primitive;
  await MeshoptSimplifier.ready;
  for (let level = 0; level < ARMY_LEVELS; level += 1) {
    const holder = node(`lod${level}`), mesh = holder.getMesh()!, own = mesh.listPrimitives()[0]!;
    const joints = own.getAttribute("JOINTS_0")!.getArray()!, weights = own.getAttribute("WEIGHTS_0")!.getArray()!;
    own.setAttribute("JOINTS_0", knight.createAccessor().setType("VEC4").setArray(new Uint8Array([...joints].map((j, k) => (weights[k]! > 0 ? j + shift : 0)))).setBuffer(buffer));
    const animal = knight.createPrimitive().setMaterial(coat);
    for (const semantic of ["POSITION", "NORMAL", "TEXCOORD_0", "JOINTS_0", "WEIGHTS_0"]) animal.setAttribute(semantic, horsePrimitive.getAttribute(semantic)!.clone());
    animal.setIndices(horsePrimitive.getIndices()!.clone());
    const vertices = animal.getAttribute("POSITION")!.getCount();
    animal.setAttribute("TEXCOORD_1", knight.createAccessor().setType("VEC2").setArray(new Float32Array(vertices * 2).fill(0.5)).setBuffer(buffer));
    if (HORSE_SHARE[level]! < 1) {
      weldPrimitive(animal);
      simplifyPrimitive(animal, { simplifier: MeshoptSimplifier, ratio: HORSE_SHARE[level]!, error: 0.08, lockBorder: false });
    }
    mesh.addPrimitive(animal);
    const cloth = caparison(triangles, names, CAPARISON[level]!), normals = clothNormals(cloth);
    const attribute = (type: "VEC2" | "VEC3" | "VEC4", array: Float32Array | Uint8Array) => knight.createAccessor().setType(type).setArray(array).setBuffer(buffer);
    // White cloth with the side's arms: a plain part of the shield's island.
    const island = cloth.arms.map(([u, v]): [number, number] => [(224 + 288 * (0.36 + 0.28 * u)) / 1024, (736 + 288 * (0.52 + 0.2 * v)) / 1024]);
    const four = <T>(values: readonly T[], fill: T) => Array.from({ length: 4 }, (_, k) => values[k] ?? fill);
    mesh.addPrimitive(knight.createPrimitive().setMaterial(army)
      .setAttribute("POSITION", attribute("VEC3", new Float32Array(cloth.at.flat()))).setAttribute("NORMAL", attribute("VEC3", new Float32Array(normals.flat())))
      .setAttribute("TEXCOORD_0", attribute("VEC2", new Float32Array(island.flat()))).setAttribute("TEXCOORD_1", attribute("VEC2", new Float32Array(cloth.arms.flat())))
      .setAttribute("JOINTS_0", attribute("VEC4", new Uint8Array(cloth.joints.flatMap((pairs) => four(pairs.map(([j]) => j), 0)))))
      .setAttribute("WEIGHTS_0", attribute("VEC4", new Float32Array(cloth.joints.flatMap((pairs) => four(pairs.map(([, w]) => w), 0)))))
      .setIndices(knight.createAccessor().setType("SCALAR").setArray(new Uint16Array(cloth.faces.flat())).setBuffer(buffer)));
    holder.setSkin(both);
    counts.push(mesh.listPrimitives().reduce((sum, part) => sum + part.getIndices()!.getCount() / 3, 0));
  }
  for (const other of root.listNodes()) if (other.getMesh() && !/^lod\d$/.test(other.getName())) other.dispose();
  for (const scene of root.listScenes().slice(1)) scene.dispose();
  for (const other of root.listNodes()) if (other.getName() === "animal.horse") other.dispose();

  const rig = rigOf(knight, `horse.${names[0]!}`);
  const clips = Object.entries(RIDE_CLIPS).map(([name, spec]): ArmyClip => {
    const animal = catalogue.get(spec.horse)!, seated = composeClip(riderSource, read, { base: spec.seat, over: spec.over.map((over) => over) }, name);
    // A thrust runs its own time over the horse's; a loop of the arms goes round with the stride.
    const thrust = spec.over.find(({ at, clip }) => at === undefined && !clip.endsWith("_Loop"));
    const seconds = thrust && !spec.loop && name.startsWith("attack") ? (read(thrust.clip).poses.length - 1) / 30 : (animal.poses.length - 1) / animal.rate;
    const frames = Math.round(seconds * animal.rate), beast = frames < animal.poses.length - 1 ? { ...animal, poses: animal.poses.slice(0, frames + 1) } : animal;
    const longer = thrust ? extend(seated, read(spec.seat), read(thrust.clip), riderSource, thrust.from, frames) : seated;
    const aimed = spec.aim === undefined ? longer : aimLance(riderSource, longer, read("Spear_Guard_Loop"), spec.aim);
    const own = retargetClip(riderSource, riderRig, aimed, { loop: spec.loop ?? false, keepHeight: true, feet: false }).clip;
    writeClip(knight, rig, { ...rideClip({ rig, horse: animalRig, rider: riderRig, seat, saddle: SADDLE }, beast, own, name), name }, { tolerance: 1.2e-3 });
    const speeds: Record<string, number> = { Walk: 1.5085, Trot: 3.4756, Canter: 5.0805, Gallop: 8.1509 };
    return { name, seconds: round(frames / animal.rate), loop: spec.loop ?? false, metresPerSecond: speeds[spec.horse] ?? (name === "rout" ? 8.1509 : 0) };
  });
  return { document: knight, clips, triangles: counts, seat };
}

/** The seat's clip for `frames` frames with the arms of `lent` running once over them. */
function extend(seated: DenseClip, seat: DenseClip, lent: DenseClip, rig: Rig, from: readonly string[], frames: number): DenseClip {
  const inside = new Set<number>();
  rig.names.forEach((name, j) => { if (from.includes(name) || inside.has(rig.parent[j]!)) inside.add(j); });
  const poses = Array.from({ length: frames + 1 }, (_, k) => {
    const pose = seated.poses[k % Math.max(1, seat.poses.length - 1)]!, arms = lent.poses[Math.min(k, lent.poses.length - 1)]!;
    return { t: pose.t, r: pose.r.map((turn, j) => (inside.has(j) ? arms.r[j]! : turn)) };
  });
  return { ...seated, poses };
}

export async function buildBattleArmy({ outDir, only, log = () => {} }: { outDir: string; only?: readonly string[]; log?: (line: string) => void }) {
  const root = path.resolve(outDir);
  await mkdir(root, { recursive: true });
  useSharedGenerationCache();
  const io = new NodeIO().registerExtensions(ALL_EXTENSIONS);
  const dressed = await authored(ARMY_DRESSED), script = await readKitRecipe(RECIPES, "battle_army.py");
  const dressedDocument = await io.readBinary(dressed), motions = await io.readBinary(await authored(ARMY_MOTIONS)), rig = rigOf(motions), known = new Map<string, DenseClip>();
  const catalogue = motions.getRoot().getAsset().extras as unknown as { clips: AnimationCatalogue["clips"] };
  const moves: Moves = {
    rig, entries: new Map(catalogue.clips.map((entry) => [entry.name, entry])),
    read: (name) => {
      if (!known.has(name)) {
        const animation = motions.getRoot().listAnimations().find((candidate) => candidate.getName() === name);
        if (!animation) throw new Error(`${ARMY_MOTIONS} has no ${name}: run kits/pick-battle-army-motions.ts`);
        known.set(name, denseClip(rig, animation));
      }
      return known.get(name)!;
    },
  };
  const wanted = ARMY.filter((soldier) => !only || only.includes(soldier));
  const laid = await Promise.all(wanted.map(async (soldier) => {
    log(`lay ${soldier} (external.blender.script@1 battle_army.py)`);
    const { glb, observations } = await runBlenderRecipe(root, {
      workspace: path.join(root, "parts", soldier), files: { "battle_army.py": script.bytes, "dressed.glb": Buffer.from(dressed) },
      spec: blenderScriptSpec({
        assetId: armyKey(soldier), blenderVersion: script.blenderVersion, output: `${soldier}.glb`,
        inputs: { script: { path: "battle_army.py", sha256: script.sha256 }, dressed: { path: "dressed.glb", sha256: ARMY_SOURCES[ARMY_DRESSED] } } as unknown as Parameters<typeof blenderScriptSpec>[0]["inputs"],
        arguments: { schemaVersion: 1, figure: soldier, grips: await gripsOn(rig, dressedJoints(dressedDocument, soldier)) },
      }),
    });
    return { soldier, glb, observations: observations as Json };
  }));
  log("encode the atlases");
  const encoded = await ktx2Assets(root, ARMY_KIT, laid.map(({ glb }) => glb as AssetRef));
  const soldiers: Json = {}, assets: AssetRef[] = [], documents = new Map<Soldier, Document>();
  for (const [k, { soldier, observations }] of laid.entries()) {
    log(`move ${soldier}`);
    let document = await io.readBinary(new Uint8Array(await resolveAssetObject(root, encoded[k]!))), clips: ArmyClip[], triangles = observations.triangles as number[], seat: V3 | undefined;
    if (soldier === "knight") ({ document, clips, triangles, seat } = await mounted(document, await io.readBinary(await authored(ARMY_HORSE)), moves));
    else clips = marching(document, soldier, moves);
    // The side's arms show where the atlas' alpha is full.
    for (const material of document.getRoot().listMaterials()) if (material.getName() !== "battle-army-horse") material.setExtras({ arms: true });
    await document.transform(prune({ keepExtras: true, keepAttributes: true, keepLeaves: true }), unpartition());
    const worst = Math.max(0, ...clips.map(({ slide }) => slide ?? 0));
    if (worst > ARMY_SLIDE) throw new Error(`${soldier}: a planted foot slides ${worst} m`);
    documents.set(soldier, document);
    assets.push((await storeAssetObject(root, { bytes: Buffer.from(await io.writeBinary(document)), kind: "scene", mediaType: "model/gltf-binary" })).asset);
    soldiers[soldier] = { key: armyKey(soldier), triangles, joints: document.getRoot().listSkins()[0]!.listJoints().length, clips, ...(seat ? { seat: seat.map((v) => round(v)) } : {}) };
    log(`${soldier}: ${triangles.join(", ")} triangles, ${clips.length} clips`);
  }
  const descriptor = {
    schema: "battle-army-descriptor-v1", units: "metre", up: "+Y", facing: "+Z", handedness: "right", origin: "on the ground below the figure at rest", collision: "none", stateAuthority: "consumer",
    levels: ["lod0", "lod1", "lod2"], arms: "TEXCOORD_1 lays the side's arms, the base colour's alpha is 1 where they show", soldiers,
  };
  const attachment = (await storeAssetObject(root, { bytes: Buffer.from(`${canonicalJson(descriptor as never)}\n`), kind: ARMY_DESCRIPTOR, mediaType: "application/json" })).asset;
  const packed = await exportKitBundle(root, {
    tarName: ARMY_TAR_NAME, log,
    invocation: {
      parameters: { profile: GLTF_RESOURCES_BUNDLE_PROFILE, assets: wanted.map((soldier, k) => ({ key: armyKey(soldier), variant: "default", ...(k === 0 ? { attachments: [{ name: ARMY_DESCRIPTOR }] } : {}) })) },
      inputs: { assets, attachments: [attachment] },
    },
  });
  return {
    ...packed, descriptor: descriptor as Json, documents,
    lineage: {
      release: ARMY_KIT, recipe: { script: "kits/recipes/battle_army.py", sha256: script.sha256, blenderVersion: script.blenderVersion }, sources: ARMY_SOURCES,
      provenance: "soldiers: MakeHuman base mesh and skin (CC0) dressed by first-party recipes; horse: the animal animation kit, after Quaternius (CC0); movements: the humanoid animation kit (CMU motion capture, free to use; Universal Animation Library, CC0) and the animal kit's own",
      soldiers: Object.fromEntries(Object.entries(soldiers).map(([name, { triangles, joints }]: [string, any]) => [name, { triangles, joints }])),
    },
  };
}

if (import.meta.main) await runGameKit({ repository: ROOT, name: ARMY_KIT, budget: BUDGET, build: buildBattleArmy });
