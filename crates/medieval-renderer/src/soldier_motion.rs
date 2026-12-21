//! Presentation-only procedural soldier locomotion.
//!
//! Gameplay authority stays in `medieval-core`: this module reads a captured
//! [`RenderUnitInstance`] and the core-owned [`TacticalTerrain`] and produces
//! pose indices, body orientation and foot-contact offsets for the GPU. It never
//! writes back into tactical state, so animation cannot move a unit, change its
//! formation, alter combat timing, or decide terrain legality.
//!
//! The rig, pose hierarchy and skinning follow the pinned `three-d-animation`
//! semantics (`Skeleton`, `TransformNode`, `AnimationClip`, `world_matrices`,
//! `skin_matrices`). Every locomotion clip is sampled once into a fixed pose
//! palette, so per-soldier cost is one palette index plus terrain queries.

use std::f32::consts::TAU;

use medieval_core::{
    BattlePoint, BattleSide, CavalryChargeState, Facing, FlatBattlefield, TacticalTerrain,
};
use three_d_animation::{
    AnimationClip, AnimationTrack, Interpolation, Joint, Keyframe, KeyframeTrack, LoopMode, Mat4,
    Quat, Skeleton, Transform, TransformNode, world_matrices,
};
use three_d_core::Vec3;

use crate::{RenderUnitInstance, terrain::terrain_height_mm};

pub(crate) const JOINT_PELVIS: usize = 0;
pub(crate) const JOINT_TORSO: usize = 1;
pub(crate) const JOINT_LEFT_LEG: usize = 2;
pub(crate) const JOINT_RIGHT_LEG: usize = 3;
pub(crate) const JOINT_LEFT_ARM: usize = 4;
pub(crate) const JOINT_RIGHT_ARM: usize = 5;
pub(crate) const JOINT_COUNT: usize = 6;
const JOINT_PARENTS: [Option<usize>; JOINT_COUNT] = [
    None,
    Some(JOINT_PELVIS),
    Some(JOINT_PELVIS),
    Some(JOINT_PELVIS),
    Some(JOINT_TORSO),
    Some(JOINT_TORSO),
];

/// Sampled phases per locomotion cycle in the GPU pose palette.
pub(crate) const POSE_PHASES: usize = 16;
/// Two `vec4` (rotation quaternion, translation) per joint pose.
pub(crate) const POSE_PALETTE_VEC4S: usize = Locomotion::ALL.len() * POSE_PHASES * JOINT_COUNT * 2;

/// Gait thresholds and cycle lengths. Presentation tuning only.
const RUN_SPEED_MM_PER_TICK: u32 = 150;
const WALK_STRIDE_MM: f32 = 1_400.0;
const RUN_STRIDE_MM: f32 = 2_000.0;
const IDLE_CYCLE_TICKS: f32 = 60.0;
const TURN_CYCLE_TICKS: f32 = 12.0;
/// Moving units whose facing points this far from their destination bearing
/// are wheeling onto a new heading.
const TURN_MIN_ANGLE_COS: f32 = 0.5;
/// Fraction of a cycle by which marching soldiers may fall out of step.
const MARCH_PHASE_JITTER: f32 = 0.2;
/// Highest terrain step a single foot is lifted onto; beyond it the lower
/// foot steps down instead of the soldier sinking into the higher cell.
const MAX_FOOT_LIFT_MM: f32 = 450.0;
const SLOPE_SAMPLE_MM: f32 = 600.0;
const SLOPE_ALIGNMENT: f32 = 0.5;
const MAX_SLOPE_TILT_RADIANS: f32 = 10.0 * std::f32::consts::PI / 180.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locomotion {
    Idle,
    Walk,
    Run,
    Turn,
    Routed,
}

impl Locomotion {
    pub(crate) const ALL: [Self; 5] = [Self::Idle, Self::Walk, Self::Run, Self::Turn, Self::Routed];

    const fn index(self) -> usize {
        match self {
            Self::Idle => 0,
            Self::Walk => 1,
            Self::Run => 2,
            Self::Turn => 3,
            Self::Routed => 4,
        }
    }

    const fn curves(self) -> GaitCurves {
        match self {
            Self::Idle => GaitCurves {
                leg_swing: 0.0,
                arm_swing: 0.03,
                torso_lean: 0.0,
                torso_sway: 0.025,
                torso_twist: 0.0,
                arms_raised: 0.0,
            },
            Self::Walk => GaitCurves {
                leg_swing: 0.42,
                arm_swing: 0.32,
                torso_lean: 0.05,
                torso_sway: 0.02,
                torso_twist: 0.0,
                arms_raised: 0.0,
            },
            Self::Run => GaitCurves {
                leg_swing: 0.70,
                arm_swing: 0.56,
                torso_lean: 0.21,
                torso_sway: 0.03,
                torso_twist: 0.0,
                arms_raised: 0.0,
            },
            Self::Turn => GaitCurves {
                leg_swing: 0.20,
                arm_swing: 0.10,
                torso_lean: 0.0,
                torso_sway: 0.0,
                torso_twist: 0.14,
                arms_raised: 0.0,
            },
            Self::Routed => GaitCurves {
                leg_swing: 0.73,
                arm_swing: 0.45,
                torso_lean: 0.35,
                torso_sway: 0.06,
                torso_twist: 0.0,
                arms_raised: 0.9,
            },
        }
    }
}

/// Peak joint angles in radians for one locomotion cycle.
#[derive(Clone, Copy)]
struct GaitCurves {
    leg_swing: f32,
    arm_swing: f32,
    torso_lean: f32,
    torso_sway: f32,
    torso_twist: f32,
    arms_raised: f32,
}

/// Rigid-part humanoid rig built from the packaged mesh part groups.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SoldierRig {
    skeleton: Skeleton,
    pivots: [[f32; 3]; JOINT_COUNT],
    leg_length_mm: f32,
    /// Bind-space sole centers of the left and right foot.
    feet: [[f32; 3]; 2],
}

/// Joint for a packaged mesh part group; weapons ride on the hand that holds them.
pub(crate) fn joint_for_group(group: &str) -> Option<usize> {
    Some(match group {
        "torso" | "armored-torso" | "head" | "helmet" | "quiver" | "left-pauldron"
        | "right-pauldron" => JOINT_TORSO,
        "left-leg" => JOINT_LEFT_LEG,
        "right-leg" => JOINT_RIGHT_LEG,
        "left-arm" | "shield" => JOINT_LEFT_ARM,
        "right-arm" | "spear" | "sword" | "bow-stave" | "bow-string" => JOINT_RIGHT_ARM,
        _ => return None,
    })
}

/// Axis-aligned bounds of the limb groups that place the rig pivots.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LimbBounds {
    pub(crate) left_leg: Option<([f32; 3], [f32; 3])>,
    pub(crate) right_leg: Option<([f32; 3], [f32; 3])>,
    pub(crate) left_arm: Option<([f32; 3], [f32; 3])>,
    pub(crate) right_arm: Option<([f32; 3], [f32; 3])>,
}

impl SoldierRig {
    pub(crate) fn from_limb_bounds(archetype: &str, limbs: LimbBounds) -> Result<Self, String> {
        let require = |bounds: Option<([f32; 3], [f32; 3])>, part: &str| {
            bounds.ok_or_else(|| format!("{archetype} rig is missing its {part} part"))
        };
        let left_leg = require(limbs.left_leg, "left-leg")?;
        let right_leg = require(limbs.right_leg, "right-leg")?;
        let left_arm = require(limbs.left_arm, "left-arm")?;
        let right_arm = require(limbs.right_arm, "right-arm")?;
        let hip_mm = left_leg.1[1].min(right_leg.1[1]);
        let center_x = |(min, max): ([f32; 3], [f32; 3])| (min[0] + max[0]) * 0.5;
        let center_z = |(min, max): ([f32; 3], [f32; 3])| (min[2] + max[2]) * 0.5;
        // Shoulders sit just below the top of each arm block.
        let shoulder = |bounds: ([f32; 3], [f32; 3])| {
            let (min, max) = bounds;
            [
                center_x(bounds),
                max[1] - (max[0] - min[0]) * 0.5,
                center_z(bounds),
            ]
        };
        let pivots = [
            [0.0, hip_mm, 0.0],
            [0.0, hip_mm, 0.0],
            [center_x(left_leg), hip_mm, center_z(left_leg)],
            [center_x(right_leg), hip_mm, center_z(right_leg)],
            shoulder(left_arm),
            shoulder(right_arm),
        ];
        let joints = JOINT_PARENTS
            .iter()
            .zip(pivots)
            .map(|(parent, pivot)| Joint {
                parent: *parent,
                inverse_bind: Mat4::translation(Vec3::new(-pivot[0], -pivot[1], -pivot[2])),
            })
            .collect();
        let skeleton = Skeleton::new(joints)
            .map_err(|error| format!("{archetype} rig is invalid: {error}"))?;
        Ok(Self {
            skeleton,
            pivots,
            leg_length_mm: hip_mm,
            feet: [
                [center_x(left_leg), left_leg.0[1], center_z(left_leg)],
                [center_x(right_leg), right_leg.0[1], center_z(right_leg)],
            ],
        })
    }

    pub(crate) const fn leg_length_mm(&self) -> f32 {
        self.leg_length_mm
    }

    fn bind_local(&self, joint: usize) -> Vec3 {
        let pivot = self.pivots[joint];
        let parent = JOINT_PARENTS[joint].map_or([0.0; 3], |parent| self.pivots[parent]);
        Vec3::new(
            pivot[0] - parent[0],
            pivot[1] - parent[1],
            pivot[2] - parent[2],
        )
    }

    /// One looping clip per gait, authored as `three-d-animation` keyframe tracks.
    pub(crate) fn locomotion_clip(&self, locomotion: Locomotion) -> AnimationClip {
        // One key per palette phase, so palette samples land exactly on keys.
        const KEYS: usize = POSE_PHASES;
        let curves = locomotion.curves();
        let keys = |value: &dyn Fn(f32) -> Quat| {
            let frames = (0..=KEYS)
                .map(|key| {
                    let time = key as f32 / KEYS as f32;
                    Keyframe {
                        time,
                        value: value(time * TAU),
                    }
                })
                .collect();
            KeyframeTrack::new(frames, Interpolation::Linear).expect("ordered gait keyframes")
        };
        let pitch = |radians: f32| Quat::from_euler_xyz(radians, 0.0, 0.0);
        let rotation = |node, value: &dyn Fn(f32) -> Quat| AnimationTrack::Rotation {
            node,
            track: keys(value),
        };
        let leg_length = self.leg_length_mm;
        let hip = self.bind_local(JOINT_PELVIS);
        // A rigid leg swung by `angle` raises its sole by L(1 - cos angle);
        // dropping the pelvis by that amount keeps both soles on the ground.
        let pelvis_frames = (0..=KEYS)
            .map(|key| {
                let time = key as f32 / KEYS as f32;
                let swing = curves.leg_swing * (time * TAU).sin();
                Keyframe {
                    time,
                    value: Vec3::new(hip.x, hip.y - leg_length * (1.0 - swing.cos()), hip.z),
                }
            })
            .collect();
        let tracks = vec![
            AnimationTrack::Translation {
                node: JOINT_PELVIS,
                track: KeyframeTrack::new(pelvis_frames, Interpolation::Linear)
                    .expect("ordered pelvis keyframes"),
            },
            rotation(JOINT_TORSO, &|angle| {
                Quat::from_euler_xyz(
                    curves.torso_lean + curves.torso_sway * (2.0 * angle).cos(),
                    curves.torso_twist * angle.sin(),
                    0.0,
                )
            }),
            rotation(JOINT_LEFT_LEG, &|angle| {
                pitch(curves.leg_swing * angle.sin())
            }),
            rotation(JOINT_RIGHT_LEG, &|angle| {
                pitch(-curves.leg_swing * angle.sin())
            }),
            rotation(JOINT_LEFT_ARM, &|angle| {
                pitch(-curves.arms_raised - curves.arm_swing * angle.sin())
            }),
            rotation(JOINT_RIGHT_ARM, &|angle| {
                pitch(-curves.arms_raised + curves.arm_swing * angle.sin())
            }),
        ];
        AnimationClip::new(format!("{locomotion:?}"), tracks)
            .expect("gait clip has tracks")
            .with_loop_mode(LoopMode::Repeat)
    }

    /// Skin transforms (rotation, translation) for every joint at one cycle phase.
    pub(crate) fn sample_skin(&self, clip: &AnimationClip, phase: f32) -> [RigidPose; JOINT_COUNT] {
        let mut pose: Vec<Transform> = (0..JOINT_COUNT)
            .map(|joint| Transform {
                translation: self.bind_local(joint),
                ..Transform::IDENTITY
            })
            .collect();
        clip.sample(phase * clip.duration(), &mut pose)
            .expect("gait clip targets rig joints");
        let nodes: Vec<TransformNode> = JOINT_PARENTS
            .iter()
            .zip(pose)
            .map(|(parent, local)| TransformNode {
                parent: *parent,
                local,
            })
            .collect();
        let world = world_matrices(&nodes).expect("rig parents precede children");
        let skin = self
            .skeleton
            .skin_matrices(&world)
            .expect("one world matrix per rig joint");
        std::array::from_fn(|joint| RigidPose::from_matrix(skin[joint]))
    }

    /// The fixed GPU pose palette: locomotion × phase × joint.
    pub(crate) fn pose_palette(&self) -> PosePaletteUniform {
        let mut entries = [[0.0; 4]; POSE_PALETTE_VEC4S];
        for locomotion in Locomotion::ALL {
            let clip = self.locomotion_clip(locomotion);
            for phase in 0..POSE_PHASES {
                let skin = self.sample_skin(&clip, phase as f32 / POSE_PHASES as f32);
                for (joint, rigid) in skin.iter().enumerate() {
                    let index = (pose_index(locomotion, phase) as usize * JOINT_COUNT + joint) * 2;
                    entries[index] = rigid.rotation;
                    entries[index + 1] = [
                        rigid.translation[0],
                        rigid.translation[1],
                        rigid.translation[2],
                        0.0,
                    ];
                }
            }
        }
        PosePaletteUniform { entries }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct PosePaletteUniform {
    pub(crate) entries: [[f32; 4]; POSE_PALETTE_VEC4S],
}

/// A rigid skin transform: unit quaternion `[x, y, z, w]` then translation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RigidPose {
    pub(crate) rotation: [f32; 4],
    pub(crate) translation: [f32; 3],
}

impl RigidPose {
    fn from_matrix(matrix: Mat4) -> Self {
        let m = matrix.elements;
        // Column-major: element (row, column) = m[column * 4 + row].
        let (m00, m11, m22) = (m[0], m[5], m[10]);
        let trace = m00 + m11 + m22;
        let rotation = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            [
                (m[6] - m[9]) / s,
                (m[8] - m[2]) / s,
                (m[1] - m[4]) / s,
                0.25 * s,
            ]
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            [
                0.25 * s,
                (m[4] + m[1]) / s,
                (m[8] + m[2]) / s,
                (m[6] - m[9]) / s,
            ]
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            [
                (m[4] + m[1]) / s,
                0.25 * s,
                (m[9] + m[6]) / s,
                (m[8] - m[2]) / s,
            ]
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            [
                (m[8] + m[2]) / s,
                (m[9] + m[6]) / s,
                0.25 * s,
                (m[1] - m[4]) / s,
            ]
        };
        Self {
            rotation,
            translation: [m[12], m[13], m[14]],
        }
    }

    #[cfg(test)]
    pub(crate) fn apply(self, point: [f32; 3]) -> [f32; 3] {
        let rotated = rotate(self.rotation, point);
        [
            rotated[0] + self.translation[0],
            rotated[1] + self.translation[1],
            rotated[2] + self.translation[2],
        ]
    }
}

#[cfg(test)]
fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    let c = cross(u, t);
    [
        v[0] + q[3] * t[0] + c[0],
        v[1] + q[3] * t[1] + c[1],
        v[2] + q[3] * t[2] + c[2],
    ]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn scale(v: [f32; 3], factor: f32) -> [f32; 3] {
    [v[0] * factor, v[1] * factor, v[2] * factor]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    scale(v, 1.0 / length)
}

pub(crate) const fn pose_index(locomotion: Locomotion, phase: usize) -> u32 {
    (locomotion.index() * POSE_PHASES + phase) as u32
}

/// Gait and body heading of a unit, derived only from its captured snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UnitGait {
    pub(crate) locomotion: Locomotion,
    /// Unit ground-plane heading `[x, y]` in battle space.
    pub(crate) heading: [f32; 2],
}

fn facing_vector(facing: Facing) -> [f32; 2] {
    let [x, y] = facing.direction();
    let length = (x as f32).hypot(y as f32);
    [x as f32 / length, y as f32 / length]
}

fn bearing(from: BattlePoint, to: BattlePoint) -> Option<[f32; 2]> {
    Facing::toward(from, to).map(facing_vector)
}

pub(crate) fn unit_gait(unit: &RenderUnitInstance) -> UnitGait {
    let side_heading = match unit.side {
        BattleSide::Attacker => [1.0, 0.0],
        BattleSide::Defender => [-1.0, 0.0],
    };
    let facing = unit.facing.map(facing_vector);
    let travel = unit
        .destination
        .and_then(|destination| bearing(unit.position, destination));
    if unit.routed {
        let away = facing.unwrap_or(side_heading);
        return UnitGait {
            locomotion: Locomotion::Routed,
            heading: travel.unwrap_or([-away[0], -away[1]]),
        };
    }
    let Some(travel) = travel else {
        return UnitGait {
            locomotion: Locomotion::Idle,
            heading: facing.unwrap_or(side_heading),
        };
    };
    let charging = matches!(
        unit.charge_state,
        Some(CavalryChargeState::Approaching { .. } | CavalryChargeState::Charging { .. })
    );
    let locomotion = match facing {
        Some(facing) if facing[0] * travel[0] + facing[1] * travel[1] < TURN_MIN_ANGLE_COS => {
            Locomotion::Turn
        }
        _ if charging || unit.speed_mm_per_tick >= RUN_SPEED_MM_PER_TICK => Locomotion::Run,
        _ => Locomotion::Walk,
    };
    // Core turns facing toward the next path step while marching, so facing is
    // the better heading for a moving unit that has one.
    let heading = match (locomotion, facing) {
        (Locomotion::Turn, _) | (_, None) => travel,
        (_, Some(facing)) => facing,
    };
    UnitGait {
        locomotion,
        heading,
    }
}

/// Deterministic per-soldier value in `[0, 1)` from unit id and rank slot.
fn soldier_hash01(unit_id: &str, soldier: usize) -> f32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in unit_id.bytes().chain((soldier as u32).to_le_bytes()) {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash >> 8) as f32 / (1_u32 << 24) as f32
}

/// Cycle phase in `[0, 1)` for one soldier at a core tick.
pub(crate) fn soldier_phase(
    unit: &RenderUnitInstance,
    locomotion: Locomotion,
    tick: u64,
    soldier: usize,
) -> f32 {
    let ticks = (tick % 1_000_000) as f32;
    let speed = unit.speed_mm_per_tick.max(1) as f32;
    let (cycles, jitter) = match locomotion {
        Locomotion::Idle => (ticks / IDLE_CYCLE_TICKS, 1.0),
        Locomotion::Turn => (ticks / TURN_CYCLE_TICKS, 1.0),
        Locomotion::Walk => (ticks * speed / WALK_STRIDE_MM, MARCH_PHASE_JITTER),
        Locomotion::Run => (ticks * speed / RUN_STRIDE_MM, MARCH_PHASE_JITTER),
        Locomotion::Routed => (ticks * speed / RUN_STRIDE_MM, 1.0),
    };
    (cycles + jitter * soldier_hash01(&unit.unit_id, soldier)).fract()
}

/// Per-soldier presentation transform handed to the GPU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SoldierPresentation {
    /// World-space root at the planted pelvis base (foot level).
    pub(crate) origin: [f32; 3],
    /// Body basis columns: local X (left→right), Y (up), Z (front).
    pub(crate) axes: [[f32; 3]; 3],
    /// Upward bind-space lift of the left and right sole for terrain contact.
    pub(crate) foot_lift_mm: [f32; 2],
    pub(crate) pose_index: u32,
}

/// Terrain contact and body orientation for one soldier. Heights come from
/// the core-owned `TacticalTerrain` contract and are used for presentation only.
pub(crate) fn present_soldier(
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    rig: &SoldierRig,
    gait: UnitGait,
    center: [f32; 3],
    phase: f32,
) -> SoldierPresentation {
    let ground = |x: f32, z: f32| {
        terrain_height_mm(
            terrain,
            battlefield,
            BattlePoint::new(
                x.round().clamp(0.0, battlefield.width_mm as f32) as u32,
                z.round().clamp(0.0, battlefield.depth_mm as f32) as u32,
            ),
        ) as f32
    };
    let front = [gait.heading[0], 0.0, gait.heading[1]];
    let right = [gait.heading[1], 0.0, -gait.heading[0]];
    // Slope alignment: lean the body part of the way toward the local terrain
    // normal sampled around the soldier, bounded to a small tilt.
    let [x, _, z] = center;
    let gradient_x =
        (ground(x + SLOPE_SAMPLE_MM, z) - ground(x - SLOPE_SAMPLE_MM, z)) / (2.0 * SLOPE_SAMPLE_MM);
    let gradient_z =
        (ground(x, z + SLOPE_SAMPLE_MM) - ground(x, z - SLOPE_SAMPLE_MM)) / (2.0 * SLOPE_SAMPLE_MM);
    let max_lean = MAX_SLOPE_TILT_RADIANS.tan();
    let lean_x = (-gradient_x * SLOPE_ALIGNMENT).clamp(-max_lean, max_lean);
    let lean_z = (-gradient_z * SLOPE_ALIGNMENT).clamp(-max_lean, max_lean);
    let up = normalize([lean_x, 1.0, lean_z]);
    let axis_x = normalize(cross(up, front));
    let axis_x = if axis_x[0] * right[0] + axis_x[2] * right[2] < 0.0 {
        scale(axis_x, -1.0)
    } else {
        axis_x
    };
    let axis_z = normalize(cross(axis_x, up));

    // Foot planting and pelvis correction against the terrain under each sole.
    let sole_ground = rig.feet.map(|foot| {
        let world_x = x + axis_x[0] * foot[0] + axis_z[0] * foot[2];
        let world_z = z + axis_x[2] * foot[0] + axis_z[2] * foot[2];
        ground(world_x, world_z)
    });
    let high = sole_ground[0].max(sole_ground[1]);
    let low = sole_ground[0].min(sole_ground[1]);
    let base = low.max(high - MAX_FOOT_LIFT_MM);
    let foot_lift_mm = sole_ground.map(|height| (height - base).clamp(0.0, MAX_FOOT_LIFT_MM));
    let phase_bucket = ((phase * POSE_PHASES as f32) as usize).min(POSE_PHASES - 1);
    SoldierPresentation {
        origin: [x, base, z],
        axes: [axis_x, up, axis_z],
        foot_lift_mm,
        pose_index: pose_index(gait.locomotion, phase_bucket),
    }
}

#[cfg(test)]
mod tests {
    use medieval_core::{
        BattlefieldLocation, Formation, MovementOrder, TacticalBattle, TacticalUnit, UnitKind,
    };

    use super::*;
    use crate::{BattleRenderSnapshot, RenderViewState, character_assets::CharacterAssetPack};

    fn rig() -> SoldierRig {
        CharacterAssetPack::load().unwrap().soldier.rig
    }

    fn unit(battle: &TacticalBattle) -> RenderUnitInstance {
        let view = RenderViewState::fit(battle.battlefield());
        BattleRenderSnapshot::capture(battle, &view)
            .units
            .into_iter()
            .find(|unit| unit.unit_id == "spears")
            .unwrap()
    }

    fn battle_at(location: BattlefieldLocation, position: BattlePoint) -> TacticalBattle {
        TacticalBattle::new_at_location(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                TacticalUnit::new(
                    "spears",
                    BattleSide::Attacker,
                    40,
                    position,
                    Formation::Line { files: 10 },
                    100,
                )
                .with_unit_kind(UnitKind::Spearmen),
                TacticalUnit::new(
                    "defenders",
                    BattleSide::Defender,
                    10,
                    BattlePoint::new(95_000, 95_000),
                    Formation::Line { files: 5 },
                    100,
                ),
            ],
            location,
        )
        .unwrap()
    }

    fn world_sole(presentation: SoldierPresentation, rig: &SoldierRig, foot: usize) -> [f32; 3] {
        let mut sole = rig.feet[foot];
        sole[1] += presentation.foot_lift_mm[foot];
        let [ax, ay, az] = presentation.axes;
        let o = presentation.origin;
        [
            o[0] + ax[0] * sole[0] + ay[0] * sole[1] + az[0] * sole[2],
            o[1] + ax[1] * sole[0] + ay[1] * sole[1] + az[1] * sole[2],
            o[2] + ax[2] * sole[0] + ay[2] * sole[1] + az[2] * sole[2],
        ]
    }

    fn ground(battle: &TacticalBattle, point: [f32; 3]) -> f32 {
        battle.terrain().height_mm(
            battle.battlefield(),
            BattlePoint::new(point[0].round() as u32, point[2].round() as u32),
        ) as f32
    }

    #[test]
    fn rig_follows_packaged_part_groups() {
        let rig = rig();
        assert_eq!(rig.leg_length_mm(), 700.0);
        assert_eq!(rig.pivots[JOINT_LEFT_LEG], [-140.0, 700.0, 0.0]);
        assert_eq!(rig.pivots[JOINT_RIGHT_LEG], [140.0, 700.0, 0.0]);
        assert_eq!(rig.feet, [[-140.0, 0.0, 0.0], [140.0, 0.0, 0.0]]);
        assert_eq!(joint_for_group("spear"), Some(JOINT_RIGHT_ARM));
        assert_eq!(joint_for_group("shield"), Some(JOINT_LEFT_ARM));
        assert_eq!(joint_for_group("cape"), None);
    }

    #[test]
    fn idle_bind_phase_is_the_rest_pose() {
        let rig = rig();
        let clip = rig.locomotion_clip(Locomotion::Idle);
        let skin = rig.sample_skin(&clip, 0.25);
        // Legs and pelvis do not move while idle.
        for joint in [JOINT_PELVIS, JOINT_LEFT_LEG, JOINT_RIGHT_LEG] {
            assert!(
                skin[joint].rotation[3] > 0.9999,
                "{joint}: {:?}",
                skin[joint]
            );
            assert!(
                skin[joint]
                    .translation
                    .iter()
                    .all(|value| value.abs() < 1e-3)
            );
        }
    }

    #[test]
    fn gait_cycles_keep_the_soles_on_the_ground() {
        let rig = rig();
        for locomotion in Locomotion::ALL {
            let clip = rig.locomotion_clip(locomotion);
            let mut swung = 0.0_f32;
            for phase in 0..POSE_PHASES {
                let skin = rig.sample_skin(&clip, phase as f32 / POSE_PHASES as f32);
                let soles = [
                    skin[JOINT_LEFT_LEG].apply(rig.feet[0]),
                    skin[JOINT_RIGHT_LEG].apply(rig.feet[1]),
                ];
                let lowest = soles[0][1].min(soles[1][1]);
                // Palette phases land on keyframes, so the soles stay planted.
                assert!(
                    lowest.abs() < 12.0,
                    "{locomotion:?} phase {phase}: {lowest}"
                );
                swung = swung.max((soles[0][2] - soles[1][2]).abs());
            }
            match locomotion {
                Locomotion::Idle => assert!(swung < 1.0),
                Locomotion::Turn => assert!(swung > 100.0),
                _ => assert!(swung > 500.0, "{locomotion:?} stride {swung}"),
            }
        }
    }

    #[test]
    fn pose_palette_fits_a_webgl2_uniform_block() {
        assert!(std::mem::size_of::<PosePaletteUniform>() <= 16_384);
        let palette = rig().pose_palette();
        assert!(
            palette
                .entries
                .iter()
                .flatten()
                .all(|value| value.is_finite())
        );
    }

    #[test]
    fn gait_is_derived_from_snapshot_orders() {
        let mut battle = battle_at(
            BattlefieldLocation::ForestClearing,
            BattlePoint::new(20_000, 50_000),
        )
        .start();
        let idle = unit(&battle);
        assert_eq!(unit_gait(&idle).locomotion, Locomotion::Idle);
        assert_eq!(unit_gait(&idle).heading, [1.0, 0.0]);

        battle
            .issue_move_order(MovementOrder {
                unit_id: "spears".to_owned(),
                destination: BattlePoint::new(30_000, 50_000),
            })
            .unwrap();
        let ordered = unit(&battle);
        assert_eq!(unit_gait(&ordered).locomotion, Locomotion::Walk);
        assert_eq!(unit_gait(&ordered).heading, [1.0, 0.0]);

        let mut fast = ordered.clone();
        fast.speed_mm_per_tick = 175;
        assert_eq!(unit_gait(&fast).locomotion, Locomotion::Run);

        let mut wheeling = ordered.clone();
        wheeling.facing = Facing::new(-1, 0);
        assert_eq!(unit_gait(&wheeling).locomotion, Locomotion::Turn);
        assert_eq!(unit_gait(&wheeling).heading, [1.0, 0.0]);

        let mut routed = idle.clone();
        routed.routed = true;
        assert_eq!(unit_gait(&routed).locomotion, Locomotion::Routed);
        assert_eq!(unit_gait(&routed).heading, [-1.0, 0.0]);
    }

    #[test]
    fn presentation_never_changes_tactical_state() {
        let mut battle = battle_at(
            BattlefieldLocation::MountainPass,
            BattlePoint::new(30_000, 50_000),
        )
        .start();
        battle
            .issue_move_order(MovementOrder {
                unit_id: "spears".to_owned(),
                destination: BattlePoint::new(45_000, 50_000),
            })
            .unwrap();
        let before = battle.clone();
        let snapshot =
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
        let rig = rig();
        let unit = snapshot
            .units
            .iter()
            .find(|unit| unit.unit_id == "spears")
            .unwrap();
        let gait = unit_gait(unit);
        for (index, center) in unit.soldier_centers_mm.iter().enumerate() {
            let phase = soldier_phase(unit, gait.locomotion, snapshot.tick, index);
            let presentation = present_soldier(
                snapshot.terrain,
                snapshot.battlefield,
                &rig,
                gait,
                *center,
                phase,
            );
            // Root stays on the authoritative soldier slot.
            assert_eq!(
                [presentation.origin[0], presentation.origin[2]],
                [center[0], center[2]]
            );
        }
        assert_eq!(battle, before);
        assert_eq!(
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield())),
            snapshot
        );
    }

    #[test]
    fn soldier_phases_are_deterministic_and_desynchronized_when_idle() {
        let battle = battle_at(
            BattlefieldLocation::ForestClearing,
            BattlePoint::new(20_000, 50_000),
        );
        let unit = unit(&battle);
        let phases: Vec<f32> = (0..10)
            .map(|index| soldier_phase(&unit, Locomotion::Idle, 7, index))
            .collect();
        assert_eq!(
            phases,
            (0..10)
                .map(|index| soldier_phase(&unit, Locomotion::Idle, 7, index))
                .collect::<Vec<_>>()
        );
        assert!(phases.iter().all(|phase| (0.0..1.0).contains(phase)));
        assert!(
            phases
                .windows(2)
                .any(|pair| (pair[0] - pair[1]).abs() > 0.05)
        );
        // Marching cadence follows core speed: one walk stride per 1.4 m.
        let walk = |tick| soldier_phase(&unit, Locomotion::Walk, tick, 0);
        assert!((walk(14) - walk(0)).abs() < 1e-4);
    }

    /// Representative flat, hill and forest acceptance: every soldier of a unit
    /// keeps both soles on or above the terrain, plants every sole whose step
    /// fits the foot-lift budget, and leans at most the bounded slope tilt.
    #[test]
    fn flat_hill_and_forest_soldiers_plant_their_feet() {
        let rig = rig();
        let cases = [
            // Flat: well inside one forest-clearing cell.
            (
                BattlefieldLocation::ForestClearing,
                BattlePoint::new(43_750, 43_750),
                false,
            ),
            // Hill: mountain-pass terraces cross under the formation.
            (
                BattlefieldLocation::MountainPass,
                BattlePoint::new(25_000, 50_000),
                true,
            ),
            // Forest clearing slope rings.
            (
                BattlefieldLocation::ForestClearing,
                BattlePoint::new(12_500, 30_000),
                true,
            ),
        ];
        for (location, position, expects_relief) in cases {
            let battle = battle_at(location, position);
            let unit = unit(&battle);
            let mut saw_relief = false;
            for locomotion in Locomotion::ALL {
                let gait = UnitGait {
                    locomotion,
                    heading: [0.6, 0.8],
                };
                for (index, center) in unit.soldier_centers_mm.iter().enumerate() {
                    let phase = soldier_phase(&unit, locomotion, 3, index);
                    let presentation = present_soldier(
                        battle.terrain(),
                        battle.battlefield(),
                        &rig,
                        gait,
                        *center,
                        phase,
                    );
                    assert!(presentation.axes[1][1] >= MAX_SLOPE_TILT_RADIANS.cos() - 1e-4);
                    let soles = [0, 1].map(|foot| world_sole(presentation, &rig, foot));
                    let terrain = soles.map(|sole| ground(&battle, sole));
                    let fits_lift = (terrain[0] - terrain[1]).abs() <= MAX_FOOT_LIFT_MM;
                    for foot in 0..2 {
                        let (sole, terrain) = (soles[foot][1], terrain[foot]);
                        // Tilt moves a sole by a few mm; it never sinks into a step.
                        assert!(sole >= terrain - 30.0, "{location:?}: {sole} vs {terrain}");
                        if fits_lift {
                            assert!(
                                (sole - terrain).abs() < 30.0,
                                "{location:?}: {sole} vs {terrain}"
                            );
                        }
                    }
                    saw_relief |= presentation.axes[1][1] < 0.9999
                        || presentation.foot_lift_mm.iter().any(|lift| *lift > 0.0);
                }
            }
            assert_eq!(saw_relief, expects_relief, "{location:?} at {position:?}");
        }
    }
}
