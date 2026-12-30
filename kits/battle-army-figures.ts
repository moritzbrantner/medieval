// The soldiers of a mass battle (kits/battle-army.md): which movements each kind has, made of the humanoid kit's recordings,
// and the mounted one, whose rider and horse share one skeleton so that a game draws a horseman as it draws a man on foot.
import type { Document, Mesh, Primitive } from "asset-tooling/gltf.ts";
import { add, copyPose, cross, denseClip, dot, length, lerp, nlerp, qinv, qmul, qunit, restPoseOf, rigOf, rotate, scale, sub, turnBetween, unit, worldOf, writeClip, type DenseClip, type Pose, type Q4, type Rig, type V3 } from "asset-tooling/skeletal-clip.ts";

export const FOOT_SOLDIERS = ["levy", "spearman", "archer"] as const;
export const ARMY = [...FOOT_SOLDIERS, "knight"] as const;
export type FootSoldier = (typeof FOOT_SOLDIERS)[number];
export type Soldier = (typeof ARMY)[number];
export const ARMY_LEVELS = 3;
/** The clips of the humanoid kit the build reads, picked by kits/pick-battle-army-motions.ts. */
export const ARMY_MOTIONS = "kits/sources/motions.glb";
/** The detailed soldiers, dressed by crusader's art/figures/army.py. */
export const ARMY_DRESSED = "kits/sources/dressed.glb";
/** The animal animation kit's horse out of its release, with the clips a horseman needs. */
export const ARMY_HORSE = "kits/sources/horse.glb";

/** Joints a clip can lend to another one: the named one and all below it. */
type Limb = "spine_02" | "clavicle_l" | "clavicle_r";
/** `base` with the limbs of other clips laid over it; `at` holds the lent clip at that second instead of running it. */
export type ClipSpec = { base: string; over?: { clip: string; from: readonly Limb[]; at?: number }[]; then?: string[]; loop?: boolean };

const both = ["spine_02"] as const, right = ["clavicle_r"] as const, left = ["clavicle_l"] as const;
const falls = { death: { base: "Death_Back" }, death2: { base: "Death_Fwd" }, death3: { base: "Death_Spin" }, death4: { base: "Death01" } } as const satisfies Record<string, ClipSpec>;
const guard = { clip: "Shield_Guard_Mid_Loop", from: left, at: 0.5 }, low = { clip: "Shield_Guard_Low_Loop", from: left, at: 0.5 };
const carried = { clip: "Spear_Idle_Loop", from: right, at: 0.5 }, levelled = { clip: "Spear_Guard_Loop", from: right, at: 0.5 };

/** Every kind answers to the same names, so a game picks a clip by what a soldier does. */
export const FOOT_CLIPS: Readonly<Record<FootSoldier, Readonly<Record<string, ClipSpec>>>> = {
  levy: {
    idle: { base: "Spear_Idle_Loop", loop: true },
    idle2: { base: "Idle_Variant_Shift", over: [{ clip: "Spear_Idle_Loop", from: right, at: 0.5 }], loop: true },
    ready: { base: "Spear_Guard_Loop", loop: true },
    walk: { base: "Walk_Easy_Loop", over: [{ clip: "Spear_Idle_Loop", from: right, at: 0.5 }], loop: true },
    run: { base: "Run_Easy_Loop", over: [{ clip: "Spear_Guard_Loop", from: both, at: 0.5 }], loop: true },
    attack: { base: "Spear_Thrust_A" }, attack2: { base: "Spear_Thrust_B" }, hit: { base: "Hit_Upper_Front" }, ...falls,
    rout: { base: "Run_Panic_Loop", loop: true }, cheer: { base: "Emote_Cheer", loop: true }, climb: { base: "Ladder_Up_Loop", loop: true },
  },
  spearman: {
    idle: { base: "Spear_Idle_Loop", over: [low], loop: true },
    idle2: { base: "Idle_Variant_Shift", over: [low, carried], loop: true },
    ready: { base: "Spear_Guard_Loop", over: [guard], loop: true },
    walk: { base: "Walk_Easy_Loop", over: [low, carried], loop: true },
    run: { base: "Run_Easy_Loop", over: [guard, levelled], loop: true },
    attack: { base: "Spear_Thrust_A", over: [guard] }, attack2: { base: "Spear_Thrust_B", over: [guard] }, hit: { base: "Shield_Block_Impact" }, ...falls,
    rout: { base: "Run_Panic_Loop", loop: true }, cheer: { base: "Emote_Cheer", over: [low], loop: true }, climb: { base: "Ladder_Up_Loop", loop: true },
  },
  archer: {
    idle: { base: "Bow_Idle_Loop", loop: true },
    idle2: { base: "Idle_Variant_Shift", over: [{ clip: "Bow_Idle_Loop", from: left, at: 0.5 }], loop: true },
    ready: { base: "Bow_Guard_Loop", loop: true },
    walk: { base: "Walk_Easy_Loop", over: [{ clip: "Bow_Idle_Loop", from: left, at: 0.5 }], loop: true },
    run: { base: "Run_Easy_Loop", over: [{ clip: "Bow_Idle_Loop", from: left, at: 0.5 }], loop: true },
    shoot: { base: "Bow_Draw", then: ["Bow_Release", "Bow_Recovery"] },
    attack: { base: "Bow_Bash_A" }, attack2: { base: "Bow_Bash_B" }, hit: { base: "Hit_Upper_Front" }, ...falls,
    rout: { base: "Run_Panic_Loop", loop: true }, cheer: { base: "Emote_Cheer", loop: true }, climb: { base: "Ladder_Up_Loop", loop: true },
  },
};
/** A horseman's movement: the horse's clip, the rider's seat in it, what the rider's arms do and how far down the lance points, in degrees. */
export const RIDE_CLIPS: Readonly<Record<string, { horse: string; seat: string; over: { clip: string; from: readonly Limb[]; at?: number }[]; loop?: boolean; aim?: number }>> = {
  idle: { horse: "Idle", seat: "Ride_Idle_Loop", over: [low, carried], loop: true },
  idle2: { horse: "LookAround", seat: "Ride_Idle_Loop", over: [low, carried], loop: true },
  walk: { horse: "Walk", seat: "Ride_Walk_Loop", over: [low, carried], loop: true },
  trot: { horse: "Trot", seat: "Ride_Trot_Loop", over: [low, carried], loop: true },
  canter: { horse: "Canter", seat: "Ride_Canter_Loop", over: [low, carried], loop: true },
  run: { horse: "Gallop", seat: "Ride_Gallop_Loop", over: [low, carried], loop: true },
  charge: { horse: "Gallop", seat: "Ride_Gallop_Loop", over: [guard, levelled], loop: true, aim: 6 },
  ready: { horse: "Idle", seat: "Ride_Idle_Loop", over: [guard, levelled], loop: true, aim: 4 },
  attack: { horse: "WalkStart", seat: "Ride_Idle_Loop", over: [guard, { clip: "Spear_Thrust_A", from: right }], aim: 14 },
  attack2: { horse: "Kick", seat: "Ride_Idle_Loop", over: [guard, { clip: "Spear_Thrust_B", from: right }], aim: 20 },
  hit: { horse: "HitLeft", seat: "Ride_Idle_Loop", over: [guard, levelled], aim: -8 },
  death: { horse: "Death", seat: "Ride_Idle_Loop", over: [{ clip: "Death_Back", from: both }] },
  death2: { horse: "Death", seat: "Ride_Idle_Loop", over: [{ clip: "Death_Spin", from: both }] },
  rout: { horse: "Flee", seat: "Ride_Gallop_Loop", over: [low, carried], loop: true },
  cheer: { horse: "Idle", seat: "Ride_Idle_Loop", over: [low, { clip: "Emote_Cheer", from: right }], loop: true },
};

/** The humanoid kit's clips the soldiers are made of. */
export const armySourceClips = (): string[] => [...new Set([
  ...Object.values(FOOT_CLIPS).flatMap((clips) => Object.values(clips).flatMap(({ base, over = [], then = [] }) => [base, ...then, ...over.map(({ clip }) => clip)])),
  ...Object.values(RIDE_CLIPS).flatMap(({ seat, over }) => [seat, ...over.map(({ clip }) => clip)]),
])].sort();

const below = (rig: Rig, from: readonly string[]) => {
  const inside = new Set<number>();
  rig.names.forEach((name, j) => { if (from.includes(name) || inside.has(rig.parent[j]!)) inside.add(j); });
  return inside;
};
const frameAt = (clip: DenseClip, frame: number, loop: boolean) => clip.poses[loop ? frame % Math.max(1, clip.poses.length - 1) : Math.min(frame, clip.poses.length - 1)]!;

/** A soldier's clip on the humanoid kit's own skeleton. */
export function composeClip(rig: Rig, read: (name: string) => DenseClip, spec: Pick<ClipSpec, "base" | "over" | "then">, name: string): DenseClip {
  const base = read(spec.base), poses = base.poses.map(copyPose), turns = new Set(base.turns);
  for (const next of spec.then ?? []) {
    // The kit's bow clips follow one another from the pose the last one ends in.
    poses.push(...read(next).poses.slice(1).map(copyPose));
  }
  for (const { clip, from, at } of spec.over ?? []) {
    const lent = read(clip), joints = below(rig, from), runs = clip.endsWith("_Loop");
    poses.forEach((pose, k) => {
      const other = at === undefined ? frameAt(lent, k, runs) : lent.poses[Math.min(lent.poses.length - 1, Math.round(at * lent.rate))]!;
      for (const j of joints) { pose.r[j] = [...other.r[j]!] as Q4; turns.add(j); }
    });
  }
  return { name, rate: base.rate, poses, turns, moves: base.moves };
}

// ---------------------------------------------------------------- the horseman

/** Point the lance in the right hand ahead and `degrees` down, however the rider leans. */
export function aimLance(rig: Rig, clip: DenseClip, level: DenseClip, degrees: number): DenseClip {
  const hand = rig.index.get("hand_r")!, half = (degrees * Math.PI) / 360, held = qmul([Math.sin(half), 0, 0, Math.cos(half)], worldOf(rig, level.poses[0]!).r[hand]!);
  return { ...clip, turns: new Set([...clip.turns, hand]), poses: clip.poses.map((pose) => {
    const out = copyPose(pose);
    out.r[hand] = qunit(qmul(qinv(worldOf(rig, pose).r[rig.parent[hand]!]!), held));
    return out;
  }) };
}

type Triangles = { at: V3[]; faces: [number, number, number][]; joints: number[][]; weights: number[][] };
/** A skinned primitive's triangles. */
export function readTriangles(primitive: Primitive): Triangles {
  const rows = (name: string) => { const accessor = primitive.getAttribute(name)!; return Array.from({ length: accessor.getCount() }, (_, k) => accessor.getElement(k, []) as number[]); };
  const index = [...primitive.getIndices()!.getArray()!];
  return { at: rows("POSITION") as V3[], joints: rows("JOINTS_0"), weights: rows("WEIGHTS_0"), faces: Array.from({ length: index.length / 3 }, (_, k) => index.slice(k * 3, k * 3 + 3) as [number, number, number]) };
}
/** How far along `direction` a ray last leaves the triangles. */
function leave({ at, faces }: Triangles, origin: V3, direction: V3): number | undefined {
  let far: number | undefined;
  for (const [i, j, k] of faces) {
    const a = at[i]!, u = sub(at[j]!, a), v = sub(at[k]!, a), p = cross(direction, v), d = dot(u, p);
    if (Math.abs(d) < 1e-12) continue;
    const t = sub(origin, a), s = dot(t, p) / d, q = cross(t, u), r = dot(direction, q) / d, distance = dot(v, q) / d;
    if (s >= 0 && r >= 0 && s + r <= 1 && distance > 0 && (far === undefined || distance > far)) far = distance;
  }
  return far;
}

export type Cloth = { at: V3[]; faces: [number, number, number][]; arms: [number, number][]; joints: [number, number][][] };
/** The caparison: from the withers to the tail over the horse's back, down either flank and hanging from its widest line. */
export function caparison(horse: Triangles, joints: readonly string[], [along, over, hang]: readonly [number, number, number]): Cloth {
  const cloth: Cloth = { at: [], faces: [], arms: [], joints: [] }, trunk = new Set(["Body", "Spine", "Chest", "Neck"].map((name) => joints.indexOf(name)));
  const [rear, front] = [-0.9, 0.5], axis = 1.12, wide = 1.45, hem = 0.62;
  const weigh = (at: V3) => {
    // Of the nearest places on the trunk, never a leg's.
    const near = horse.at.map((p, k) => ({ k, d: length(sub(p, at)) })).filter(({ k }) => horse.joints[k]!.some((j, n) => trunk.has(j) && horse.weights[k]![n]! > 0.4)).sort((a, b) => a.d - b.d).slice(0, 3);
    const sum = new Map<number, number>();
    for (const { k, d } of near) horse.joints[k]!.forEach((j, n) => { if (trunk.has(j) && horse.weights[k]![n]! > 0) sum.set(j, (sum.get(j) ?? 0) + horse.weights[k]![n]! / (d + 0.02)); });
    const whole = [...sum.values()].reduce((a, b) => a + b, 0);
    return [...sum].sort((a, b) => b[1] - a[1]).slice(0, 4).map(([j, w]) => [j, w / whole] as [number, number]);
  };
  const columns = 2 * (over + hang) + 1;
  for (let i = 0; i <= along; i += 1) {
    const z = rear + (front - rear) * (i / along), rows: V3[] = [];
    for (const side of [-1, 1]) {
      const half: V3[] = [];
      for (let k = side < 0 ? 0 : 1; k <= over; k += 1) {
        const angle = (k / over) * wide, direction: V3 = [side * Math.sin(angle), Math.cos(angle), 0];
        const reach = leave(horse, [0, axis, z], direction);
        if (reach === undefined) throw new Error(`the horse has no flank at ${z}`);
        half.push(add([0, axis, z], scale(direction, Math.min(reach, 0.42) + 0.045)));
      }
      const edge = half.at(-1)!;
      for (let k = 1; k <= hang; k += 1) {
        const t = k / hang, ripple = 0.018 * Math.sin(z * 21 + side) * t;
        half.push([edge[0] + side * (0.035 * t + ripple), edge[1] + (hem - edge[1]) * t, z + 0.02 * t * Math.sign(z)]);
      }
      if (side < 0) rows.push(...half.reverse()); else rows.push(...half);
    }
    for (const [k, at] of rows.entries()) {
      cloth.at.push(at);
      const side = k < columns / 2 - 0.5 ? 1 - i / along : i / along;
      cloth.arms.push([0.08 + 0.84 * side, Math.min(1, Math.max(0, (1.5 - at[1]) / (1.5 - hem)))]);
      cloth.joints.push(weigh(at));
    }
  }
  for (let i = 0; i < along; i += 1) for (let k = 0; k < columns - 1; k += 1) {
    const a = i * columns + k, b = a + 1, c = a + columns, d = c + 1;
    const out = sub(lerp(cloth.at[a]!, cloth.at[d]!, 0.5), [0, axis, lerp(cloth.at[a]!, cloth.at[d]!, 0.5)[2]]);
    const facing = dot(cross(sub(cloth.at[b]!, cloth.at[a]!), sub(cloth.at[c]!, cloth.at[a]!)), out) > 0;
    cloth.faces.push(...(facing ? [[a, b, c], [b, d, c]] : [[a, c, b], [b, c, d]]) as [number, number, number][]);
  }
  return cloth;
}

/** Vertex normals of a cloth, by area. */
export function clothNormals({ at, faces }: Cloth): V3[] {
  const sums = at.map((): V3 => [0, 0, 0]);
  for (const [a, b, c] of faces) { const n = cross(sub(at[b]!, at[a]!), sub(at[c]!, at[a]!)); for (const k of [a, b, c]) sums[k] = add(sums[k]!, n); }
  return sums.map(unit);
}

/** Where the rider's hips sit on the horse at rest. */
export function seatOn(horse: Triangles): V3 {
  const z = 0.02, back = leave(horse, [0, 1, z], [0, 1, 0]);
  if (back === undefined) throw new Error("the horse has no back");
  return [0, 1 + back + 0.075, z];
}

/**
 * A horseman's clip on the shared skeleton: the horse's own, and under the joint that carries the saddle the rider's, over the
 * same span. The rider's clips are made for a seat, their hips at the origin.
 */
export function rideClip({ rig, horse, rider, seat, saddle }: { rig: Rig; horse: Rig; rider: Rig; seat: V3; saddle: string }, animal: DenseClip, man: DenseClip, name: string): DenseClip {
  const carrier = horse.index.get(saddle)!, rest = worldOf(horse, restPoseOf(horse)), under = restPoseOf(rig), last = animal.poses.length - 1;
  const inverse = qinv(rest.r[carrier]!), spot = rotate(inverse, sub(seat, rest.p[carrier]!)), hips = rider.index.get("pelvis")!, root = rig.index.get("rider")!;
  const poses: Pose[] = animal.poses.map((pose, k) => {
    const out = copyPose(under), f = (k / last) * (man.poses.length - 1), from = man.poses[Math.floor(f)]!, to = man.poses[Math.min(man.poses.length - 1, Math.floor(f) + 1)]!;
    horse.names.forEach((joint, j) => { const at = rig.index.get(joint)!; out.r[at] = pose.r[j]!; out.t[at] = pose.t[j]!; });
    rider.names.forEach((joint, j) => {
      if (joint === "root") return;
      const at = rig.index.get(joint)!;
      out.r[at] = nlerp(from.r[j]!, to.r[j]!, f % 1); out.t[at] = rider.translation[j]!;
    });
    // The hips at the seat, unturned but for what the clip does.
    out.t[rig.index.get("pelvis")!] = lerp(from.t[hips]!, to.t[hips]!, f % 1);
    out.r[root] = qunit(inverse); out.t[root] = spot;
    return out;
  });
  return { name, rate: animal.rate, poses, turns: new Set(rig.names.keys()), moves: new Set([...horse.names.map((joint) => rig.index.get(joint)!), rig.index.get("pelvis")!, root]) };
}
export { denseClip, rigOf, writeClip, turnBetween };
export type { Document, Mesh };
