//! The battering ram and the catapult (drawn as a trebuchet), at work where core has their crews.

use std::f32::consts::FRAC_PI_2;

use glam::{Mat4, Quat, Vec3};
use medieval_core::SiegeEngineKind;

use crate::{
    BattleRenderSnapshot, RenderSiegeEngine,
    gpu::models::{Batches, Catalog, ModelInstance},
    terrain::Ground,
};

const RAM_FRAME: &str = "siege-castle.kit.ram.frame/default";
const RAM_BEAM: &str = "siege-castle.kit.ram.beam/default";
const RAM_WHEEL: &str = "siege-castle.kit.ram.wheel/default";
const FRAME: &str = "siege-castle.kit.trebuchet.frame/default";
const ARM: &str = "siege-castle.kit.trebuchet.arm/default";
const CHEST: &str = "siege-castle.kit.trebuchet.chest/default";
const POUCH: &str = "siege-castle.kit.trebuchet.pouch/default";
const STONE: &str = "siege-castle.kit.limestone.fragment/default";

/// Engines stand this far behind the middle of their crew, towards the besiegers' side.
pub(crate) const ENGINE_CREW_OFFSET_MM: f32 = 3_200.0;
/// Where a stone leaves the trebuchet, above the ground.
pub(crate) const CATAPULT_RELEASE_HEIGHT_MM: f32 = 9_600.0;

/// The kit's trebuchet is a great one; this is the crew's of a field army.
const TREBUCHET_SCALE: f32 = 0.8;
/// Metres in the kit's frame: the axle's height and the arm on either side of it.
const AXLE: f32 = 6.0;
const LONG_ARM: f32 = 7.6;
const SHORT_ARM: f32 = 2.0;
/// The arm's turn at rest, tip down, and upright after a shot.
const COCKED: f32 = 0.72;
const UPRIGHT: f32 = -FRAC_PI_2;
/// Ticks a shot's swing takes, and when the crew has wound the arm down again.
const SWING_TICKS: f32 = 7.0;
const WOUND_TICKS: f32 = 92.0;
/// The beam hangs from the ram's roof and strikes once a combat pulse.
const BEAM_HEIGHT: f32 = 1.35;
const BEAM_AHEAD: f32 = 0.7;
const STROKE: f32 = 0.95;
const PULSE_TICKS: f32 = 20.0;
const WHEEL_RADIUS: f32 = 0.42;
const WHEELS: [(f32, f32); 4] = [(-1.44, -1.9), (1.44, -1.9), (-1.44, 1.9), (1.44, 1.9)];
/// A ram this close to the gate is at work on it.
const RAMMING_MM: f32 = 6_000.0;

pub(super) fn engine(
    engine: &RenderSiegeEngine,
    snapshot: &BattleRenderSnapshot,
    ground: &Ground,
    catalog: &Catalog,
    out: &mut Batches,
) {
    let x = engine.position.x_mm as f32 - ENGINE_CREW_OFFSET_MM;
    let z = engine.position.y_mm as f32;
    let foot = Vec3::new(x, ground.at(x, z), z);
    let ticks = snapshot.tick as f32 + snapshot.tick_share;
    let mut put = |name: &str, place: Mat4| {
        if let Some(piece) = catalog.variant(name, 0) {
            out.push(piece, ModelInstance::new(place));
        }
    };
    match engine.kind {
        SiegeEngineKind::BatteringRam => {
            // The kit's ram looks along +Z, the gate lies towards +X.
            let frame = Mat4::from_scale_rotation_translation(
                Vec3::splat(1_000.0),
                Quat::from_rotation_y(FRAC_PI_2),
                foot,
            );
            put(RAM_FRAME, frame);
            let ramming = snapshot.siege.as_ref().is_some_and(|siege| {
                !siege.gate_traversable
                    && (siege.gate.min_x_mm as f32 - engine.position.x_mm as f32).abs() < RAMMING_MM
            });
            let stroke = if ramming { ram_stroke(ticks) } else { 0.0 };
            put(
                RAM_BEAM,
                frame
                    * Mat4::from_translation(Vec3::new(
                        0.0,
                        BEAM_HEIGHT + stroke.abs() * 0.16,
                        BEAM_AHEAD + stroke,
                    )),
            );
            let rolled = x / 1_000.0 / WHEEL_RADIUS;
            for (side, along) in WHEELS {
                put(
                    RAM_WHEEL,
                    frame
                        * Mat4::from_translation(Vec3::new(side, WHEEL_RADIUS, along))
                        * Mat4::from_rotation_x(rolled),
                );
            }
        }
        SiegeEngineKind::Catapult => {
            // The trebuchet throws towards its -Z.
            let frame = Mat4::from_scale_rotation_translation(
                Vec3::splat(1_000.0 * TREBUCHET_SCALE),
                Quat::from_rotation_y(-FRAC_PI_2),
                foot,
            );
            put(FRAME, frame);
            let age = engine
                .last_shot_tick
                .map_or(f32::INFINITY, |shot| (ticks - shot as f32).max(0.0));
            let turn = arm_turn(age);
            let axle = frame * Mat4::from_translation(Vec3::Y * AXLE);
            let arm = axle * Mat4::from_rotation_x(turn);
            put(
                ARM,
                arm * Mat4::from_translation(Vec3::Z * (LONG_ARM - SHORT_ARM) / 2.0),
            );
            let hook = Quat::from_rotation_x(turn) * (Vec3::NEG_Z * SHORT_ARM);
            put(CHEST, axle * Mat4::from_translation(hook - Vec3::Y * 1.05));
            if age > WOUND_TICKS && engine.ammunition != Some(0) {
                let tip = Vec3::Y * AXLE + Quat::from_rotation_x(turn) * (Vec3::Z * LONG_ARM);
                let lies = Vec3::new(0.0, 0.42, tip.z - 1.9);
                put(
                    POUCH,
                    frame
                        * Mat4::from_scale_rotation_translation(
                            Vec3::splat(0.42),
                            Quat::IDENTITY,
                            lies,
                        ),
                );
                put(
                    STONE,
                    frame
                        * Mat4::from_scale_rotation_translation(
                            Vec3::splat(0.3),
                            Quat::from_rotation_y(0.7),
                            lies + Vec3::Y * 0.28,
                        ),
                );
            }
        }
    }
}

/// Drawn back slowly, then thrown forward; it meets the gate on the pulse.
fn ram_stroke(ticks: f32) -> f32 {
    let share = ticks.rem_euclid(PULSE_TICKS) / PULSE_TICKS;
    if share < 0.12 {
        // Rebound.
        STROKE * (1.0 - share / 0.12 * 0.6)
    } else if share < 0.78 {
        let back = (share - 0.12) / 0.66;
        STROKE * 0.4 - STROKE * 1.4 * (back * back * (3.0 - 2.0 * back))
    } else {
        let forth = (share - 0.78) / 0.22;
        -STROKE + 2.0 * STROKE * forth * forth
    }
}

/// The arm's turn about its axle, `age` ticks after a shot.
fn arm_turn(age: f32) -> f32 {
    if age < SWING_TICKS {
        let share = age / SWING_TICKS;
        return COCKED + (UPRIGHT - 0.55 - COCKED) * share * share;
    }
    if age > WOUND_TICKS {
        return COCKED;
    }
    let since = age - SWING_TICKS;
    // It rocks out over the chest's weight, then the crew winds it down.
    let rocking = -0.55 * (since * 0.42).cos() * (-since * 0.11).exp();
    let wound = ((age - 34.0) / (WOUND_TICKS - 34.0)).clamp(0.0, 1.0);
    UPRIGHT + rocking + (COCKED - UPRIGHT) * wound * wound * (3.0 - 2.0 * wound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arm_swings_on_a_shot_and_is_wound_down_before_the_next() {
        assert_eq!(arm_turn(f32::INFINITY), COCKED);
        assert!(arm_turn(SWING_TICKS) < UPRIGHT);
        assert!((arm_turn(SWING_TICKS - 0.01) - arm_turn(SWING_TICKS)).abs() < 0.05);
        assert!((arm_turn(WOUND_TICKS - 0.01) - COCKED).abs() < 0.05);
        // Shots are five seconds apart at the closest (docs/BATTLE-ARCHITECTURE.md, siege engines).
        assert_eq!(arm_turn(PULSE_TICKS * 5.0), COCKED);
    }

    #[test]
    fn the_beam_meets_the_gate_on_the_pulse_and_never_jumps() {
        assert!((ram_stroke(0.0) - STROKE).abs() < 0.01);
        for step in 0..400 {
            let at = step as f32 * 0.1;
            assert!((ram_stroke(at + 0.1) - ram_stroke(at)).abs() < 0.2, "{at}");
        }
    }
}
