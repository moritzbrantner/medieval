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

use medieval_core::{BattlePoint, BattleSide, CavalryChargeState, Facing};
use three_d_animation::{
    AnimationClip, AnimationTrack, Interpolation, Joint, Keyframe, KeyframeTrack, LoopMode, Mat4,
    Quat, Skeleton, Transform, TransformNode, world_matrices,
};
use three_d_core::Vec3;

use crate::{RenderSoldierEvent, RenderUnitInstance, terrain::GroundHeights};

pub(crate) const JOINT_PELVIS: usize = 0;
pub(crate) const JOINT_TORSO: usize = 1;
pub(crate) const JOINT_LEFT_LEG: usize = 2;
pub(crate) const JOINT_RIGHT_LEG: usize = 3;
pub(crate) const JOINT_LEFT_ARM: usize = 4;
pub(crate) const JOINT_RIGHT_ARM: usize = 5;
pub(crate) const JOINT_COUNT: usize = 6;

/// How the six rigid joints are read for one packaged character.
///
/// A `Mount` is a horse with its rider: the pelvis joint carries the horse
/// body, the leg joints its hind legs, the arm joints its forelegs, and the
/// torso joint the whole seated rider pivoting on the saddle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BodyPlan {
    Humanoid,
    Mount,
}

impl BodyPlan {
    const fn parents(self) -> [Option<usize>; JOINT_COUNT] {
        let limb_parent = match self {
            Self::Humanoid => JOINT_TORSO,
            Self::Mount => JOINT_PELVIS,
        };
        [
            None,
            Some(JOINT_PELVIS),
            Some(JOINT_PELVIS),
            Some(JOINT_PELVIS),
            Some(limb_parent),
            Some(limb_parent),
        ]
    }

    /// Joint for a packaged mesh part group; weapons ride on the hand that
    /// holds them, and a mount's rider parts ride on the rider joint.
    pub(crate) fn joint_for_group(self, group: &str) -> Option<usize> {
        Some(match (self, group) {
            (
                Self::Humanoid,
                "torso" | "armored-torso" | "head" | "helmet" | "quiver" | "left-pauldron"
                | "right-pauldron",
            ) => JOINT_TORSO,
            (Self::Humanoid, "left-leg") => JOINT_LEFT_LEG,
            (Self::Humanoid, "right-leg") => JOINT_RIGHT_LEG,
            (Self::Humanoid, "left-arm" | "shield") => JOINT_LEFT_ARM,
            (Self::Humanoid, "right-arm" | "spear" | "sword" | "bow-stave" | "bow-string") => {
                JOINT_RIGHT_ARM
            }
            (
                Self::Mount,
                "barrel" | "caparison" | "neck" | "mane" | "muzzle" | "tail" | "saddle",
            ) => JOINT_PELVIS,
            (Self::Mount, "hind-left-leg" | "hind-left-hoof") => JOINT_LEFT_LEG,
            (Self::Mount, "hind-right-leg" | "hind-right-hoof") => JOINT_RIGHT_LEG,
            (Self::Mount, "fore-left-leg" | "fore-left-hoof") => JOINT_LEFT_ARM,
            (Self::Mount, "fore-right-leg" | "fore-right-hoof") => JOINT_RIGHT_ARM,
            (Self::Mount, "lance" | "pennon") => JOINT_TORSO,
            (Self::Mount, rider) if rider.starts_with("rider-") => JOINT_TORSO,
            _ => return None,
        })
    }

    /// The limb joint whose pivot this group's bounds place, if any.
    pub(crate) fn limb_for_group(self, group: &str) -> Option<usize> {
        Some(match (self, group) {
            (Self::Humanoid, "left-leg") | (Self::Mount, "hind-left-leg") => JOINT_LEFT_LEG,
            (Self::Humanoid, "right-leg") | (Self::Mount, "hind-right-leg") => JOINT_RIGHT_LEG,
            (Self::Humanoid, "left-arm") | (Self::Mount, "fore-left-leg") => JOINT_LEFT_ARM,
            (Self::Humanoid, "right-arm") | (Self::Mount, "fore-right-leg") => JOINT_RIGHT_ARM,
            _ => return None,
        })
    }
}

/// Sampled phases per animation clip in the GPU pose palette.
pub(crate) const POSE_PHASES: usize = 16;
/// `vec4` entries in one pose palette uniform block. WebGL2 guarantees only
/// 16 KiB per uniform block, so the palette spans [`POSE_PALETTE_BLOCKS`]
/// blocks of five clips each.
pub(crate) const POSE_PALETTE_VEC4S: usize = 5 * POSE_PHASES * JOINT_COUNT * 2;
pub(crate) const POSE_PALETTE_BLOCKS: usize =
    (AnimationState::ALL.len() * POSE_PHASES * JOINT_COUNT * 2).div_ceil(POSE_PALETTE_VEC4S);

/// Gait thresholds and cycle lengths. Presentation tuning only.
const RUN_SPEED_MM_PER_TICK: u32 = 150;
const WALK_STRIDE_MM: f32 = 1_400.0;
const RUN_STRIDE_MM: f32 = 2_000.0;
const IDLE_CYCLE_TICKS: f32 = 60.0;
const TURN_CYCLE_TICKS: f32 = 12.0;
/// Combat stance cycle lengths (20 ticks per second).
const READY_CYCLE_TICKS: f32 = 50.0;
const ATTACK_CYCLE_TICKS: f32 = 24.0;
const DEFEND_CYCLE_TICKS: f32 = 40.0;
/// One-shot reaction lengths: a hit flinch, the fall, and how long a fallen
/// soldier stays visible after the core reported the death.
pub(crate) const HIT_TICKS: u64 = 10;
pub(crate) const DEATH_TICKS: u64 = 24;
pub(crate) const FALLEN_VISIBLE_TICKS: u64 = 200;
/// Share of the death clip spent falling; the rest holds the lying pose.
const DEATH_FALL_SHARE: f32 = 0.8;
/// Mount gait: leg swing relative to infantry stride, rider lean relative to
/// infantry torso lean, and hip drop (share of leg length) of a fallen horse.
const MOUNT_STRIDE_SHARE: f32 = 0.75;
const MOUNT_RIDER_LEAN_SHARE: f32 = 0.8;
const MOUNT_DEATH_SINK: f32 = 0.67;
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

/// Every presentation animation clip. Locomotion clips loop on the march
/// cadence; combat stances loop on their own cycle; `Hit` and `Death` are
/// one-shot reactions to core-owned soldier events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnimationState {
    Idle,
    Walk,
    Run,
    Turn,
    Routed,
    Ready,
    Attack,
    Defend,
    Hit,
    Death,
}

impl AnimationState {
    pub(crate) const ALL: [Self; 10] = [
        Self::Idle,
        Self::Walk,
        Self::Run,
        Self::Turn,
        Self::Routed,
        Self::Ready,
        Self::Attack,
        Self::Defend,
        Self::Hit,
        Self::Death,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Idle => 0,
            Self::Walk => 1,
            Self::Run => 2,
            Self::Turn => 3,
            Self::Routed => 4,
            Self::Ready => 5,
            Self::Attack => 6,
            Self::Defend => 7,
            Self::Hit => 8,
            Self::Death => 9,
        }
    }

    const fn gait(self) -> Option<GaitCurves> {
        Some(match self {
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
            _ => return None,
        })
    }

    /// Joint angles at clip time `t` in `[0, 1)`. Negative arm pitch raises
    /// an arm forward; positive torso pitch leans forward.
    fn pose(self, t: f32) -> PoseAngles {
        let angle = t * TAU;
        if let Some(curves) = self.gait() {
            return PoseAngles {
                torso_pitch: curves.torso_lean + curves.torso_sway * (2.0 * angle).cos(),
                torso_yaw: curves.torso_twist * angle.sin(),
                legs: [
                    curves.leg_swing * angle.sin(),
                    -curves.leg_swing * angle.sin(),
                ],
                arms: [
                    -curves.arms_raised - curves.arm_swing * angle.sin(),
                    -curves.arms_raised + curves.arm_swing * angle.sin(),
                ],
                ..PoseAngles::REST
            };
        }
        match self {
            // Weapon and shield up, staggered feet, slow breathing sway.
            Self::Ready => PoseAngles {
                torso_pitch: 0.08 + 0.02 * angle.cos(),
                legs: [0.12, -0.12],
                arms: [-0.55, -0.75 - 0.05 * angle.sin()],
                ..PoseAngles::REST
            },
            // Wind up, thrust or swing forward from the shoulder, recover.
            Self::Attack => {
                let strike = 0.5 - 0.5 * angle.cos();
                PoseAngles {
                    torso_pitch: 0.08 + 0.15 * strike,
                    torso_yaw: 0.25 * strike - 0.1,
                    legs: [0.1 + 0.15 * strike, -0.15],
                    arms: [-0.7, -0.4 - 1.0 * strike],
                    ..PoseAngles::REST
                }
            }
            // Braced behind a raised shield.
            Self::Defend => PoseAngles {
                torso_pitch: 0.15 + 0.03 * angle.sin(),
                torso_yaw: -0.1,
                legs: [0.25, -0.2],
                arms: [-1.25 + 0.05 * angle.sin(), -0.5],
                ..PoseAngles::REST
            },
            // Knocked back, then recovering.
            Self::Hit => {
                let recoil = (t * std::f32::consts::PI).sin();
                PoseAngles {
                    torso_pitch: -0.35 * recoil,
                    torso_yaw: 0.15 * recoil,
                    legs: [0.12 * recoil, -0.12 * recoil],
                    arms: [-0.3 - 0.4 * recoil, -0.3 - 0.5 * recoil],
                    ..PoseAngles::REST
                }
            }
            // Fall backwards onto the ground and stay there.
            Self::Death => {
                let x = (t / DEATH_FALL_SHARE).min(1.0);
                let fall = x * x * (3.0 - 2.0 * x);
                PoseAngles {
                    pelvis_pitch: -1.45 * fall,
                    pelvis_sink: 0.72 * fall,
                    torso_pitch: -0.1 * fall,
                    legs: [0.1 * fall, -0.05 * fall],
                    arms: [-0.2 * fall, -0.3 * fall],
                    ..PoseAngles::REST
                }
            }
            _ => unreachable!("locomotion clips use gait curves"),
        }
    }

    /// Mount clip at time `t`: `legs` are the hind legs, `arms` the forelegs,
    /// and the torso channel leans the seated rider. Locomotion is a diagonal
    /// trot; charge pace and stances follow the same state semantics as
    /// infantry, but charge truth stays in core.
    fn mount_pose(self, t: f32) -> PoseAngles {
        let angle = t * TAU;
        if let Some(curves) = self.gait() {
            // Hind-left moves with fore-right, hind-right with fore-left.
            let swing = curves.leg_swing * MOUNT_STRIDE_SHARE * angle.sin();
            return PoseAngles {
                torso_pitch: curves.torso_lean * MOUNT_RIDER_LEAN_SHARE
                    + curves.torso_sway * (2.0 * angle).cos(),
                torso_yaw: curves.torso_twist * angle.sin(),
                legs: [swing, -swing],
                arms: [-swing, swing],
                ..PoseAngles::REST
            };
        }
        match self {
            // Collected and alert; the rider sits upright.
            Self::Ready => PoseAngles {
                torso_pitch: 0.05 + 0.02 * angle.cos(),
                legs: [0.08, -0.08],
                arms: [-0.1, 0.05],
                ..PoseAngles::REST
            },
            // The rider strikes from the saddle while the horse paws forward.
            Self::Attack => {
                let strike = 0.5 - 0.5 * angle.cos();
                PoseAngles {
                    pelvis_pitch: -0.08 * strike,
                    torso_pitch: 0.05 + 0.3 * strike,
                    torso_yaw: 0.3 * strike - 0.1,
                    legs: [0.05, -0.05],
                    arms: [-0.6 * strike, 0.1],
                    ..PoseAngles::REST
                }
            }
            // Braced: forelegs planted forward, rider sitting back.
            Self::Defend => PoseAngles {
                torso_pitch: -0.1 + 0.02 * angle.sin(),
                torso_yaw: -0.15,
                legs: [0.1, 0.1],
                arms: [-0.15, -0.15],
                ..PoseAngles::REST
            },
            // The horse shies up and the rider rocks back, then both recover.
            Self::Hit => {
                let recoil = (t * std::f32::consts::PI).sin();
                PoseAngles {
                    pelvis_pitch: -0.12 * recoil,
                    torso_pitch: -0.3 * recoil,
                    torso_yaw: 0.15 * recoil,
                    arms: [-0.3 * recoil, -0.2 * recoil],
                    ..PoseAngles::REST
                }
            }
            // Horse and rider roll onto their side and stay down.
            Self::Death => {
                let x = (t / DEATH_FALL_SHARE).min(1.0);
                let fall = x * x * (3.0 - 2.0 * x);
                PoseAngles {
                    pelvis_roll: 1.45 * fall,
                    pelvis_sink: MOUNT_DEATH_SINK * fall,
                    torso_pitch: -0.2 * fall,
                    legs: [0.3 * fall, -0.2 * fall],
                    arms: [-0.3 * fall, 0.2 * fall],
                    ..PoseAngles::REST
                }
            }
            _ => unreachable!("locomotion clips use gait curves"),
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

/// Joint rotations of one clip sample, in radians.
#[derive(Clone, Copy)]
struct PoseAngles {
    /// Whole-body pitch about the hip.
    pelvis_pitch: f32,
    /// Whole-body roll about the front axis (mounts falling onto their side).
    pelvis_roll: f32,
    /// Hip lowered by this share of the leg length, on top of the drop that
    /// keeps the planted sole on the ground.
    pelvis_sink: f32,
    torso_pitch: f32,
    torso_yaw: f32,
    legs: [f32; 2],
    arms: [f32; 2],
}

impl PoseAngles {
    const REST: Self = Self {
        pelvis_pitch: 0.0,
        pelvis_roll: 0.0,
        pelvis_sink: 0.0,
        torso_pitch: 0.0,
        torso_yaw: 0.0,
        legs: [0.0; 2],
        arms: [0.0; 2],
    };
}

/// Rigid-part humanoid rig built from the packaged mesh part groups.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SoldierRig {
    plan: BodyPlan,
    skeleton: Skeleton,
    pivots: [[f32; 3]; JOINT_COUNT],
    leg_length_mm: f32,
    /// Bind-space sole centers of the left and right foot.
    feet: [[f32; 3]; 2],
}

/// Axis-aligned bounds of the limb groups that place the rig pivots, indexed
/// by joint, plus a mount's bind-space saddle seat for its rider joint.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LimbBounds {
    pub(crate) joints: [Option<([f32; 3], [f32; 3])>; JOINT_COUNT],
    pub(crate) seat: Option<[f32; 3]>,
}

impl SoldierRig {
    pub(crate) fn from_limb_bounds(
        archetype: &str,
        plan: BodyPlan,
        limbs: LimbBounds,
    ) -> Result<Self, String> {
        let require = |joint: usize, part: &str| {
            limbs.joints[joint].ok_or_else(|| format!("{archetype} rig is missing its {part} part"))
        };
        let left_leg = require(JOINT_LEFT_LEG, "left leg")?;
        let right_leg = require(JOINT_RIGHT_LEG, "right leg")?;
        let left_arm = require(JOINT_LEFT_ARM, "left arm or foreleg")?;
        let right_arm = require(JOINT_RIGHT_ARM, "right arm or foreleg")?;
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
        let torso = match plan {
            BodyPlan::Humanoid => [0.0, hip_mm, 0.0],
            BodyPlan::Mount => limbs
                .seat
                .ok_or_else(|| format!("{archetype} mount rig is missing its rider seat"))?,
        };
        let pivots = [
            [0.0, hip_mm, 0.0],
            torso,
            [center_x(left_leg), hip_mm, center_z(left_leg)],
            [center_x(right_leg), hip_mm, center_z(right_leg)],
            shoulder(left_arm),
            shoulder(right_arm),
        ];
        let joints = plan
            .parents()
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
            plan,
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
        let parent = self.plan.parents()[joint].map_or([0.0; 3], |parent| self.pivots[parent]);
        Vec3::new(
            pivot[0] - parent[0],
            pivot[1] - parent[1],
            pivot[2] - parent[2],
        )
    }

    /// One clip per animation state, authored as `three-d-animation`
    /// keyframe tracks with one key per palette phase.
    pub(crate) fn animation_clip(&self, state: AnimationState) -> AnimationClip {
        const KEYS: usize = POSE_PHASES;
        let poses: Vec<(f32, PoseAngles)> = (0..=KEYS)
            .map(|key| {
                let time = key as f32 / KEYS as f32;
                let pose = match self.plan {
                    BodyPlan::Humanoid => state.pose(time),
                    BodyPlan::Mount => state.mount_pose(time),
                };
                (time, pose)
            })
            .collect();
        let rotation = |node, value: &dyn Fn(&PoseAngles) -> Quat| AnimationTrack::Rotation {
            node,
            track: KeyframeTrack::new(
                poses
                    .iter()
                    .map(|(time, pose)| Keyframe {
                        time: *time,
                        value: value(pose),
                    })
                    .collect(),
                Interpolation::Linear,
            )
            .expect("ordered pose keyframes"),
        };
        let pitch = |radians: f32| Quat::from_euler_xyz(radians, 0.0, 0.0);
        let leg_length = self.leg_length_mm;
        let hip = self.bind_local(JOINT_PELVIS);
        // A rigid leg swung by `angle` raises its sole by L(1 - cos angle);
        // dropping the pelvis by the smaller swing keeps that sole planted
        // and never pushes the other one into the ground.
        let pelvis_frames = poses
            .iter()
            .map(|(time, pose)| {
                let planted = pose.legs[0].abs().min(pose.legs[1].abs());
                let drop = leg_length * (1.0 - planted.cos() + pose.pelvis_sink);
                Keyframe {
                    time: *time,
                    value: Vec3::new(hip.x, hip.y - drop, hip.z),
                }
            })
            .collect();
        let tracks = vec![
            AnimationTrack::Translation {
                node: JOINT_PELVIS,
                track: KeyframeTrack::new(pelvis_frames, Interpolation::Linear)
                    .expect("ordered pelvis keyframes"),
            },
            rotation(JOINT_PELVIS, &|pose| {
                Quat::from_euler_xyz(pose.pelvis_pitch, 0.0, pose.pelvis_roll)
            }),
            rotation(JOINT_TORSO, &|pose| {
                Quat::from_euler_xyz(pose.torso_pitch, pose.torso_yaw, 0.0)
            }),
            rotation(JOINT_LEFT_LEG, &|pose| pitch(pose.legs[0])),
            rotation(JOINT_RIGHT_LEG, &|pose| pitch(pose.legs[1])),
            rotation(JOINT_LEFT_ARM, &|pose| pitch(pose.arms[0])),
            rotation(JOINT_RIGHT_ARM, &|pose| pitch(pose.arms[1])),
        ];
        AnimationClip::new(format!("{state:?}"), tracks)
            .expect("animation clip has tracks")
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
        let nodes: Vec<TransformNode> = self
            .plan
            .parents()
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

    /// The fixed GPU pose palette: state × phase × joint, split into
    /// WebGL2-sized uniform blocks.
    pub(crate) fn pose_palette(&self) -> [PosePaletteUniform; POSE_PALETTE_BLOCKS] {
        let mut blocks = [PosePaletteUniform {
            entries: [[0.0; 4]; POSE_PALETTE_VEC4S],
        }; POSE_PALETTE_BLOCKS];
        for state in AnimationState::ALL {
            let clip = self.animation_clip(state);
            for phase in 0..POSE_PHASES {
                let skin = self.sample_skin(&clip, phase as f32 / POSE_PHASES as f32);
                for (joint, rigid) in skin.iter().enumerate() {
                    let index = (pose_index(state, phase) as usize * JOINT_COUNT + joint) * 2;
                    let block = &mut blocks[index / POSE_PALETTE_VEC4S].entries;
                    let index = index % POSE_PALETTE_VEC4S;
                    block[index] = rigid.rotation;
                    block[index + 1] = [
                        rigid.translation[0],
                        rigid.translation[1],
                        rigid.translation[2],
                        0.0,
                    ];
                }
            }
        }
        blocks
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

pub(crate) const fn pose_index(state: AnimationState, phase: usize) -> u32 {
    (state.index() * POSE_PHASES + phase) as u32
}

/// Gait and body heading of a unit, derived only from its captured snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UnitGait {
    pub(crate) locomotion: AnimationState,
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

/// Where an engaged unit is still closing on its core engagement target: core
/// moves it toward the target until the target is within its attack range.
pub(crate) fn engagement_approach(
    unit: &RenderUnitInstance,
    target: &RenderUnitInstance,
) -> Option<BattlePoint> {
    let dx = f64::from(target.position.x_mm) - f64::from(unit.position.x_mm);
    let dy = f64::from(target.position.y_mm) - f64::from(unit.position.y_mm);
    (dx.hypot(dy) > f64::from(unit.attack_range_mm)).then_some(target.position)
}

/// Gait toward the core destination or, failing that, the engagement approach.
pub(crate) fn unit_gait(unit: &RenderUnitInstance, approach: Option<BattlePoint>) -> UnitGait {
    let side_heading = match unit.side {
        BattleSide::Attacker => [1.0, 0.0],
        BattleSide::Defender => [-1.0, 0.0],
    };
    let facing = unit.facing.map(facing_vector);
    let travel = unit
        .destination
        .or(approach)
        .and_then(|destination| bearing(unit.position, destination));
    if unit.routed {
        let away = facing.unwrap_or(side_heading);
        return UnitGait {
            locomotion: AnimationState::Routed,
            heading: travel.unwrap_or([-away[0], -away[1]]),
        };
    }
    let Some(travel) = travel else {
        return UnitGait {
            locomotion: AnimationState::Idle,
            heading: facing.unwrap_or(side_heading),
        };
    };
    let charging = matches!(
        unit.charge_state,
        Some(CavalryChargeState::Approaching { .. } | CavalryChargeState::Charging { .. })
    );
    let locomotion = match facing {
        Some(facing) if facing[0] * travel[0] + facing[1] * travel[1] < TURN_MIN_ANGLE_COS => {
            AnimationState::Turn
        }
        _ if charging || unit.speed_mm_per_tick >= RUN_SPEED_MM_PER_TICK => AnimationState::Run,
        _ => AnimationState::Walk,
    };
    // Core turns facing toward the next path step while marching, so facing is
    // the better heading for a moving unit that has one.
    let heading = match (locomotion, facing) {
        (AnimationState::Turn, _) | (_, None) => travel,
        (_, Some(facing)) => facing,
    };
    UnitGait {
        locomotion,
        heading,
    }
}

/// Deterministic per-soldier value in `[0, 1)` from unit id hash and rank slot.
fn soldier_hash01(id_hash: u32, soldier: usize) -> f32 {
    let hash = fnv1a(id_hash, (soldier as u32).to_le_bytes());
    (hash >> 8) as f32 / (1_u32 << 24) as f32
}

const FNV_OFFSET: u32 = 0x811c_9dc5;

fn fnv1a(hash: u32, bytes: impl IntoIterator<Item = u8>) -> u32 {
    bytes.into_iter().fold(hash, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// Cycle phase in `[0, 1)` for one soldier of a looping clip at a core tick.
/// One-shot clips are timed from their core event instead.
pub(crate) fn soldier_phase(
    unit: &RenderUnitInstance,
    id_hash: u32,
    state: AnimationState,
    tick: u64,
    soldier: usize,
) -> f32 {
    let ticks = (tick % 1_000_000) as f32;
    let speed = unit.speed_mm_per_tick.max(1) as f32;
    let (cycles, jitter) = match state {
        AnimationState::Idle => (ticks / IDLE_CYCLE_TICKS, 1.0),
        AnimationState::Turn => (ticks / TURN_CYCLE_TICKS, 1.0),
        AnimationState::Walk => (ticks * speed / WALK_STRIDE_MM, MARCH_PHASE_JITTER),
        AnimationState::Run => (ticks * speed / RUN_STRIDE_MM, MARCH_PHASE_JITTER),
        AnimationState::Routed => (ticks * speed / RUN_STRIDE_MM, 1.0),
        AnimationState::Ready => (ticks / READY_CYCLE_TICKS, 1.0),
        AnimationState::Attack => (ticks / ATTACK_CYCLE_TICKS, 1.0),
        AnimationState::Defend => (ticks / DEFEND_CYCLE_TICKS, 1.0),
        AnimationState::Hit | AnimationState::Death => (0.0, 0.0),
    };
    (cycles + jitter * soldier_hash01(id_hash, soldier)).fract()
}

/// A unit's part in a melee or missile exchange, from core engagement state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CombatStance {
    None,
    /// The unit holds a core engagement target.
    Attacking,
    /// Without a target of its own, the unit is the target of an enemy.
    Defending,
}

pub(crate) fn combat_stance(unit: &RenderUnitInstance, targeted_by_enemy: bool) -> CombatStance {
    if unit.engagement_target.is_some() {
        CombatStance::Attacking
    } else if targeted_by_enemy {
        CombatStance::Defending
    } else {
        CombatStance::None
    }
}

/// Per-unit animation inputs, computed once per snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UnitAnimation {
    pub(crate) gait: UnitGait,
    pub(crate) stance: CombatStance,
    /// Hash state of the unit id, shared by its soldiers' phase offsets.
    id_hash: u32,
}

pub(crate) fn unit_animation(
    unit: &RenderUnitInstance,
    stance: CombatStance,
    approach: Option<BattlePoint>,
) -> UnitAnimation {
    UnitAnimation {
        gait: unit_gait(unit, approach),
        stance,
        id_hash: fnv1a(FNV_OFFSET, unit.unit_id.bytes()),
    }
}

/// Clip and phase for one living soldier at a core tick. This is a pure
/// function of the snapshot, so replay, seeking and rapid state changes land
/// on the same bounded pose and never accumulate transition state.
///
/// Precedence: a core-reported hit, then locomotion (including rout), then
/// the unit's combat stance. Animation never decides whether a hit happens.
pub(crate) fn soldier_animation(
    unit: &RenderUnitInstance,
    animation: UnitAnimation,
    tick: u64,
    soldier: usize,
) -> (AnimationState, f32) {
    let hit = unit
        .soldier_events
        .iter()
        .filter_map(|event| match *event {
            RenderSoldierEvent::Hit {
                tick: hit_tick,
                soldier: struck,
            } if usize::from(struck) == soldier
                && hit_tick <= tick
                && tick - hit_tick < HIT_TICKS =>
            {
                Some(hit_tick)
            }
            _ => None,
        })
        .max();
    if let Some(hit_tick) = hit {
        return (
            AnimationState::Hit,
            (tick - hit_tick) as f32 / HIT_TICKS as f32,
        );
    }
    let state = match (animation.gait.locomotion, animation.stance) {
        (AnimationState::Idle, CombatStance::Attacking | CombatStance::Defending) => {
            // The core frontage slots fight; the ranks behind them wait ready.
            let front = soldier < usize::from(unit.frontage_slots);
            match (front, animation.stance) {
                (false, _) => AnimationState::Ready,
                (true, CombatStance::Attacking) => AnimationState::Attack,
                (true, _) => AnimationState::Defend,
            }
        }
        (locomotion, _) => locomotion,
    };
    (
        state,
        soldier_phase(unit, animation.id_hash, state, tick, soldier),
    )
}

/// Fallen soldiers still visible at `tick`: world center and death-clip
/// phase. They come only from core-reported deaths and are drawn apart from
/// the living formation slots, so the dead never rejoin formation presentation.
pub(crate) fn fallen_soldiers(
    unit: &RenderUnitInstance,
    tick: u64,
) -> impl Iterator<Item = ([f32; 3], f32)> + '_ {
    unit.soldier_events
        .iter()
        .filter_map(move |event| match *event {
            RenderSoldierEvent::Death {
                tick: death_tick,
                center_mm,
            } if death_tick <= tick && tick - death_tick < FALLEN_VISIBLE_TICKS => {
                let last_phase = (POSE_PHASES - 1) as f32 / POSE_PHASES as f32;
                let fall = (tick - death_tick) as f32 / DEATH_TICKS as f32;
                Some((center_mm, fall.min(last_phase)))
            }
            _ => None,
        })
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

/// What every soldier of one unit shares when standing on the terrain: the
/// ground, the rig, the heading, and the body axes on level ground.
pub(crate) struct UnitFooting<'a> {
    ground: &'a GroundHeights,
    rig: &'a SoldierRig,
    heading: [f32; 2],
    level_axes: [[f32; 3]; 3],
    /// No terrain sample of a soldier lies farther than this from its center.
    reach_mm: f32,
}

impl<'a> UnitFooting<'a> {
    pub(crate) fn new(ground: &'a GroundHeights, rig: &'a SoldierRig, heading: [f32; 2]) -> Self {
        let sole_reach = rig
            .feet
            .iter()
            .map(|foot| foot[0].abs() + foot[2].abs())
            .fold(0.0, f32::max);
        Self {
            ground,
            rig,
            heading,
            level_axes: body_axes(heading, [0.0; 2]),
            reach_mm: SLOPE_SAMPLE_MM.max(sole_reach) + 1.0,
        }
    }
}

/// Body basis for a heading on ground with the given x and z height gradient:
/// the body leans part of the way toward the terrain normal, bounded to a
/// small tilt.
fn body_axes(heading: [f32; 2], gradient: [f32; 2]) -> [[f32; 3]; 3] {
    let front = [heading[0], 0.0, heading[1]];
    let right = [heading[1], 0.0, -heading[0]];
    let max_lean = MAX_SLOPE_TILT_RADIANS.tan();
    let [lean_x, lean_z] =
        gradient.map(|gradient| (-gradient * SLOPE_ALIGNMENT).clamp(-max_lean, max_lean));
    let up = normalize([lean_x, 1.0, lean_z]);
    let axis_x = normalize(cross(up, front));
    let axis_x = if axis_x[0] * right[0] + axis_x[2] * right[2] < 0.0 {
        scale(axis_x, -1.0)
    } else {
        axis_x
    };
    let axis_z = normalize(cross(axis_x, up));
    [axis_x, up, axis_z]
}

/// Terrain contact and body orientation for one soldier. Heights come from
/// the core-owned `TacticalTerrain` contract and are used for presentation only.
pub(crate) fn present_soldier(
    footing: &UnitFooting<'_>,
    state: AnimationState,
    center: [f32; 3],
    phase: f32,
) -> SoldierPresentation {
    let [x, _, z] = center;
    let phase_bucket = ((phase * POSE_PHASES as f32) as usize).min(POSE_PHASES - 1);
    let pose_index = pose_index(state, phase_bucket);
    // Most soldiers stand inside one terrain cell, where every sample below
    // would read the same height.
    if let Some(height) = footing.ground.level_around(x, z, footing.reach_mm) {
        return SoldierPresentation {
            origin: [x, height, z],
            axes: footing.level_axes,
            foot_lift_mm: [0.0; 2],
            pose_index,
        };
    }
    let ground = |x: f32, z: f32| footing.ground.at(x, z);
    let gradient_x =
        (ground(x + SLOPE_SAMPLE_MM, z) - ground(x - SLOPE_SAMPLE_MM, z)) / (2.0 * SLOPE_SAMPLE_MM);
    let gradient_z =
        (ground(x, z + SLOPE_SAMPLE_MM) - ground(x, z - SLOPE_SAMPLE_MM)) / (2.0 * SLOPE_SAMPLE_MM);
    let axes = body_axes(footing.heading, [gradient_x, gradient_z]);
    let [axis_x, _, axis_z] = axes;

    // Foot planting and pelvis correction against the terrain under each sole.
    let sole_ground = footing.rig.feet.map(|foot| {
        let world_x = x + axis_x[0] * foot[0] + axis_z[0] * foot[2];
        let world_z = z + axis_x[2] * foot[0] + axis_z[2] * foot[2];
        ground(world_x, world_z)
    });
    let high = sole_ground[0].max(sole_ground[1]);
    let low = sole_ground[0].min(sole_ground[1]);
    let base = low.max(high - MAX_FOOT_LIFT_MM);
    let foot_lift_mm = sole_ground.map(|height| (height - base).clamp(0.0, MAX_FOOT_LIFT_MM));
    SoldierPresentation {
        origin: [x, base, z],
        axes,
        foot_lift_mm,
        pose_index,
    }
}

#[cfg(test)]
mod tests {
    use medieval_core::{
        BattlefieldLocation, FlatBattlefield, Formation, MovementOrder, TacticalBattle,
        TacticalUnit, UnitKind,
    };

    use super::*;
    use crate::{BattleRenderSnapshot, RenderViewState, character_assets::CharacterAssetPack};

    fn phase_of(
        unit: &RenderUnitInstance,
        state: AnimationState,
        tick: u64,
        soldier: usize,
    ) -> f32 {
        let id_hash = unit_animation(unit, CombatStance::None, None).id_hash;
        soldier_phase(unit, id_hash, state, tick, soldier)
    }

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
        assert_eq!(
            BodyPlan::Humanoid.joint_for_group("spear"),
            Some(JOINT_RIGHT_ARM)
        );
        assert_eq!(
            BodyPlan::Humanoid.joint_for_group("shield"),
            Some(JOINT_LEFT_ARM)
        );
        assert_eq!(BodyPlan::Humanoid.joint_for_group("cape"), None);
    }

    #[test]
    fn idle_bind_phase_is_the_rest_pose() {
        let rig = rig();
        let clip = rig.animation_clip(AnimationState::Idle);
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
    fn standing_clips_keep_the_soles_on_the_ground() {
        let rig = rig();
        for locomotion in AnimationState::ALL {
            if locomotion == AnimationState::Death {
                continue;
            }
            let clip = rig.animation_clip(locomotion);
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
                AnimationState::Idle => assert!(swung < 1.0),
                AnimationState::Turn => assert!(swung > 100.0),
                AnimationState::Walk | AnimationState::Run | AnimationState::Routed => {
                    assert!(swung > 500.0, "{locomotion:?} stride {swung}");
                }
                // Combat stances and reactions keep a staggered footing.
                _ => assert!(swung < 400.0, "{locomotion:?} stance {swung}"),
            }
        }
    }

    #[test]
    fn combat_clips_raise_weapons_and_shields() {
        let rig = rig();
        let hand_height = |state, phase: usize, joint: usize, arm: usize| {
            let clip = rig.animation_clip(state);
            let skin = rig.sample_skin(&clip, phase as f32 / POSE_PHASES as f32);
            // Arm tip: the shoulder pivot dropped by the leg length.
            let shoulder = rig.pivots[JOINT_LEFT_ARM + arm];
            skin[joint].apply([shoulder[0], shoulder[1] - rig.leg_length_mm(), shoulder[2]])
        };
        let idle_hand = hand_height(AnimationState::Idle, 0, JOINT_RIGHT_ARM, 1);
        // The attack swings the weapon hand forward and up mid-cycle.
        let strike = hand_height(AnimationState::Attack, POSE_PHASES / 2, JOINT_RIGHT_ARM, 1);
        let wind_up = hand_height(AnimationState::Attack, 0, JOINT_RIGHT_ARM, 1);
        assert!(strike[2] > wind_up[2] + 200.0, "{strike:?} vs {wind_up:?}");
        assert!(strike[1] > idle_hand[1] + 300.0);
        // Defending soldiers hold the shield hand high in front.
        let shield = hand_height(AnimationState::Defend, 0, JOINT_LEFT_ARM, 0);
        let idle_shield = hand_height(AnimationState::Idle, 0, JOINT_LEFT_ARM, 0);
        assert!(shield[1] > idle_shield[1] + 300.0 && shield[2] > 300.0);
        // A hit knocks the torso back mid-reaction and recovers at its end.
        let torso_top = |phase: usize| {
            let clip = rig.animation_clip(AnimationState::Hit);
            let skin = rig.sample_skin(&clip, phase as f32 / POSE_PHASES as f32);
            skin[JOINT_TORSO].apply([0.0, rig.leg_length_mm() * 2.0, 0.0])
        };
        assert!(torso_top(POSE_PHASES / 2)[2] < torso_top(0)[2] - 100.0);
    }

    #[test]
    fn mounts_trot_on_diagonal_pairs_and_fall_onto_their_side() {
        let rig = CharacterAssetPack::load().unwrap().cavalry.rig;
        assert_eq!(rig.plan, BodyPlan::Mount);
        // Hooves: hind soles from the rig, fore soles below the shoulders.
        let hooves = |state, phase: usize| {
            let clip = rig.animation_clip(state);
            let skin = rig.sample_skin(&clip, phase as f32 / POSE_PHASES as f32);
            let fore = |joint: usize| {
                let [x, _, z] = rig.pivots[joint];
                skin[joint].apply([x, 0.0, z])
            };
            [
                skin[JOINT_LEFT_LEG].apply(rig.feet[0]),
                skin[JOINT_RIGHT_LEG].apply(rig.feet[1]),
                fore(JOINT_LEFT_ARM),
                fore(JOINT_RIGHT_ARM),
            ]
        };
        for state in [
            AnimationState::Idle,
            AnimationState::Walk,
            AnimationState::Run,
        ] {
            for phase in 0..POSE_PHASES {
                let [hind_left, hind_right, fore_left, fore_right] = hooves(state, phase);
                let lowest = hind_left[1].min(hind_right[1]);
                assert!(lowest.abs() < 12.0, "{state:?} {phase}: {lowest}");
                // Diagonal pairs (hind-left + fore-right) swing together.
                let hind = hind_left[2] - hind_right[2];
                let fore = fore_right[2] - fore_left[2];
                assert!(
                    (hind - fore).abs() <= 0.15 * hind.abs() + 1.0,
                    "{state:?} {phase}: {hind} vs {fore}"
                );
            }
        }
        let quarter = POSE_PHASES / 4;
        let [hind_left, hind_right, ..] = hooves(AnimationState::Run, quarter);
        assert!((hind_left[2] - hind_right[2]).abs() > 500.0);
        // The rider (torso joint) leans forward at the charge.
        let rider_head = |state| {
            let clip = rig.animation_clip(state);
            let skin = rig.sample_skin(&clip, 0.0);
            let seat = rig.pivots[JOINT_TORSO];
            skin[JOINT_TORSO].apply([seat[0], seat[1] + 900.0, seat[2]])
        };
        assert!(rider_head(AnimationState::Run)[2] > rider_head(AnimationState::Idle)[2] + 100.0);
        // Dead mounts roll onto their side: the saddle ends low and to one side.
        let clip = rig.animation_clip(AnimationState::Death);
        let skin = rig.sample_skin(&clip, (POSE_PHASES - 1) as f32 / POSE_PHASES as f32);
        let saddle = skin[JOINT_PELVIS].apply(rig.pivots[JOINT_TORSO]);
        assert!(saddle[1] < 700.0 && saddle[1] > 0.0, "{saddle:?}");
        assert!(saddle[0].abs() > 400.0, "{saddle:?}");
    }

    #[test]
    fn death_clip_falls_and_holds_the_body_on_the_ground() {
        let rig = rig();
        let clip = rig.animation_clip(AnimationState::Death);
        let hip_height = |phase: usize| {
            let skin = rig.sample_skin(&clip, phase as f32 / POSE_PHASES as f32);
            skin[JOINT_PELVIS].apply(rig.pivots[JOINT_PELVIS])[1]
        };
        assert!((hip_height(0) - rig.leg_length_mm()).abs() < 1.0);
        let lying = rig.sample_skin(&clip, (POSE_PHASES - 1) as f32 / POSE_PHASES as f32);
        let head = lying[JOINT_TORSO].apply([0.0, rig.leg_length_mm() * 2.0, 0.0]);
        let soles = [
            lying[JOINT_LEFT_LEG].apply(rig.feet[0]),
            lying[JOINT_RIGHT_LEG].apply(rig.feet[1]),
        ];
        assert!(hip_height(POSE_PHASES - 1) < 250.0);
        // Lying on the back: head behind, feet in front, nothing under ground.
        assert!(head[1] < 300.0 && head[2] < -500.0, "{head:?}");
        for sole in soles {
            assert!(
                sole[1] > -1.0 && sole[1] < 300.0 && sole[2] > 400.0,
                "{sole:?}"
            );
        }
        // The fall is monotonic and the last phases hold the lying pose.
        let heights: Vec<f32> = (0..POSE_PHASES).map(hip_height).collect();
        assert!(heights.windows(2).all(|pair| pair[1] <= pair[0] + 1e-3));
        assert!((heights[POSE_PHASES - 1] - heights[POSE_PHASES - 2]).abs() < 1e-3);
    }

    #[test]
    fn pose_palette_blocks_fit_webgl2_uniform_blocks() {
        assert!(std::mem::size_of::<PosePaletteUniform>() <= 16_384);
        let palette = rig().pose_palette();
        assert!(palette.iter().all(|block| {
            block
                .entries
                .iter()
                .flatten()
                .all(|value| value.is_finite())
        }));
    }

    #[test]
    fn gait_is_derived_from_snapshot_orders() {
        let mut battle = battle_at(
            BattlefieldLocation::ForestClearing,
            BattlePoint::new(20_000, 50_000),
        )
        .start();
        let idle = unit(&battle);
        assert_eq!(unit_gait(&idle, None).locomotion, AnimationState::Idle);
        assert_eq!(unit_gait(&idle, None).heading, [1.0, 0.0]);

        battle
            .issue_move_order(MovementOrder {
                unit_id: "spears".to_owned(),
                destination: BattlePoint::new(30_000, 50_000),
            })
            .unwrap();
        let ordered = unit(&battle);
        assert_eq!(unit_gait(&ordered, None).locomotion, AnimationState::Walk);
        assert_eq!(unit_gait(&ordered, None).heading, [1.0, 0.0]);

        let mut fast = ordered.clone();
        fast.speed_mm_per_tick = 175;
        assert_eq!(unit_gait(&fast, None).locomotion, AnimationState::Run);

        let mut wheeling = ordered.clone();
        wheeling.facing = Facing::new(-1, 0);
        assert_eq!(unit_gait(&wheeling, None).locomotion, AnimationState::Turn);
        assert_eq!(unit_gait(&wheeling, None).heading, [1.0, 0.0]);

        let mut routed = idle.clone();
        routed.routed = true;
        assert_eq!(unit_gait(&routed, None).locomotion, AnimationState::Routed);
        assert_eq!(unit_gait(&routed, None).heading, [-1.0, 0.0]);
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
        let gait = unit_gait(unit, None);
        for (index, center) in unit.soldier_centers_mm.iter().enumerate() {
            let phase = phase_of(unit, gait.locomotion, snapshot.tick, index);
            let presentation = present_soldier(
                &UnitFooting::new(
                    &GroundHeights::new(snapshot.terrain, snapshot.battlefield),
                    &rig,
                    gait.heading,
                ),
                gait.locomotion,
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
            .map(|index| phase_of(&unit, AnimationState::Idle, 7, index))
            .collect();
        assert_eq!(
            phases,
            (0..10)
                .map(|index| phase_of(&unit, AnimationState::Idle, 7, index))
                .collect::<Vec<_>>()
        );
        assert!(phases.iter().all(|phase| (0.0..1.0).contains(phase)));
        assert!(
            phases
                .windows(2)
                .any(|pair| (pair[0] - pair[1]).abs() > 0.05)
        );
        // Marching cadence follows core speed: one walk stride per 1.4 m.
        let walk = |tick| phase_of(&unit, AnimationState::Walk, tick, 0);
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
            for locomotion in AnimationState::ALL {
                let gait = UnitGait {
                    locomotion,
                    heading: [0.6, 0.8],
                };
                for (index, center) in unit.soldier_centers_mm.iter().enumerate() {
                    let phase = phase_of(&unit, locomotion, 3, index);
                    let presentation = present_soldier(
                        &UnitFooting::new(
                            &GroundHeights::new(battle.terrain(), battle.battlefield()),
                            &rig,
                            gait.heading,
                        ),
                        gait.locomotion,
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

    fn states(unit: &RenderUnitInstance, stance: CombatStance, tick: u64) -> Vec<AnimationState> {
        let animation = unit_animation(unit, stance, None);
        (0..unit.soldier_centers_mm.len())
            .map(|soldier| soldier_animation(unit, animation, tick, soldier).0)
            .collect()
    }

    #[test]
    fn engagement_state_maps_to_combat_stances() {
        let battle = battle_at(
            BattlefieldLocation::ForestClearing,
            BattlePoint::new(20_000, 50_000),
        );
        let mut spears = unit(&battle);
        let frontage = usize::from(spears.frontage_slots);
        assert!(frontage > 0 && frontage < spears.soldier_centers_mm.len());

        assert_eq!(combat_stance(&spears, false), CombatStance::None);
        assert!(
            states(&spears, CombatStance::None, 5)
                .iter()
                .all(|state| *state == AnimationState::Idle)
        );

        // Defending: the core frontage braces, the ranks behind wait ready.
        let stance = combat_stance(&spears, true);
        assert_eq!(stance, CombatStance::Defending);
        let defending = states(&spears, stance, 5);
        assert!(
            defending[..frontage]
                .iter()
                .all(|s| *s == AnimationState::Defend)
        );
        assert!(
            defending[frontage..]
                .iter()
                .all(|s| *s == AnimationState::Ready)
        );

        // Attacking: a core engagement target takes precedence over being targeted.
        spears.engagement_target = Some("defenders".to_owned());
        let stance = combat_stance(&spears, true);
        assert_eq!(stance, CombatStance::Attacking);
        let attacking = states(&spears, stance, 5);
        assert!(
            attacking[..frontage]
                .iter()
                .all(|s| *s == AnimationState::Attack)
        );
        assert!(
            attacking[frontage..]
                .iter()
                .all(|s| *s == AnimationState::Ready)
        );

        // Locomotion wins over a stance: closing in walks, a rout flees.
        let mut closing = spears.clone();
        closing.destination = Some(BattlePoint::new(40_000, 50_000));
        assert!(
            states(&closing, stance, 5)
                .iter()
                .all(|state| *state == AnimationState::Walk)
        );
        let mut routed = spears.clone();
        routed.routed = true;
        assert!(
            states(&routed, stance, 5)
                .iter()
                .all(|state| *state == AnimationState::Routed)
        );
    }

    #[test]
    fn core_hit_events_drive_bounded_deterministic_reactions() {
        let battle = battle_at(
            BattlefieldLocation::ForestClearing,
            BattlePoint::new(20_000, 50_000),
        );
        let mut spears = unit(&battle);
        spears.engagement_target = Some("defenders".to_owned());
        spears.soldier_events = vec![
            RenderSoldierEvent::Hit {
                tick: 100,
                soldier: 2,
            },
            // A later event of the same soldier restarts the reaction.
            RenderSoldierEvent::Hit {
                tick: 105,
                soldier: 2,
            },
            // Events beyond the captured tick are ignored (replay seeking).
            RenderSoldierEvent::Hit {
                tick: 500,
                soldier: 3,
            },
        ];
        let animation = unit_animation(&spears, CombatStance::Attacking, None);
        let at = |tick, soldier| soldier_animation(&spears, animation, tick, soldier);

        assert_eq!(at(99, 2).0, AnimationState::Attack);
        assert_eq!(at(100, 2), (AnimationState::Hit, 0.0));
        assert_eq!(at(104, 2), (AnimationState::Hit, 0.4));
        assert_eq!(at(105, 2), (AnimationState::Hit, 0.0));
        assert_eq!(at(105 + HIT_TICKS - 1, 2).0, AnimationState::Hit);
        assert_eq!(at(105 + HIT_TICKS, 2).0, AnimationState::Attack);
        // Only the struck soldier reacts; animation picks no other victim.
        assert_eq!(at(104, 1).0, AnimationState::Attack);
        assert_eq!(at(104, 3).0, AnimationState::Attack);
        // Hits interrupt locomotion too, and every phase stays in range.
        let mut routed = spears.clone();
        routed.routed = true;
        let routed_animation = unit_animation(&routed, CombatStance::Attacking, None);
        assert_eq!(
            soldier_animation(&routed, routed_animation, 101, 2).0,
            AnimationState::Hit
        );
        // Rapid state flips and replays map every tick to the same bounded pose.
        for tick in 0..600 {
            for soldier in 0..spears.soldier_centers_mm.len() {
                let (state, phase) = at(tick, soldier);
                assert_eq!((state, phase), at(tick, soldier));
                assert!((0.0..1.0).contains(&phase), "{state:?} {phase}");
            }
        }
    }

    #[test]
    fn core_deaths_fall_outside_the_formation_and_expire() {
        let battle = battle_at(
            BattlefieldLocation::ForestClearing,
            BattlePoint::new(20_000, 50_000),
        );
        let mut spears = unit(&battle);
        let living = spears.soldier_centers_mm.len();
        let center_mm = [21_000.0, 900.0, 47_000.0];
        spears.soldier_events = vec![RenderSoldierEvent::Death {
            tick: 50,
            center_mm,
        }];
        assert_eq!(fallen_soldiers(&spears, 49).count(), 0);
        assert_eq!(
            fallen_soldiers(&spears, 50).collect::<Vec<_>>(),
            vec![(center_mm, 0.0)]
        );
        // The fall plays over DEATH_TICKS, then holds the lying pose.
        let (_, falling) = fallen_soldiers(&spears, 50 + DEATH_TICKS / 2)
            .next()
            .unwrap();
        assert!((falling - 0.5).abs() < 1e-6);
        let last_phase = (POSE_PHASES - 1) as f32 / POSE_PHASES as f32;
        for tick in [50 + DEATH_TICKS, 50 + FALLEN_VISIBLE_TICKS - 1] {
            assert_eq!(fallen_soldiers(&spears, tick).next().unwrap().1, last_phase);
        }
        assert_eq!(
            fallen_soldiers(&spears, 50 + FALLEN_VISIBLE_TICKS).count(),
            0
        );
        // The dead never occupy or animate a living formation slot.
        assert_eq!(spears.soldier_centers_mm.len(), living);
        assert!(
            states(&spears, CombatStance::None, 60)
                .iter()
                .all(|state| *state == AnimationState::Idle)
        );
    }
}
