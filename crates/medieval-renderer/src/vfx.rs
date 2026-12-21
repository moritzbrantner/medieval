//! Presentation-only battle VFX: volleys, catapult stones, impacts, dust and
//! siege damage.
//!
//! Every effect is a pure function of one [`BattleRenderSnapshot`], the camera
//! and a [`VfxBudget`]. Effects only read core-reported state (the latest
//! pulse's [`RangedShot`]s, engagement targets, destinations, soldier events
//! and gate integrity) and emit world instances; they never create
//! casualties, block movement, or feed anything back into `medieval-core`.
//!
//! Each frame, effects are frustum culled as a whole, assigned a level of
//! detail from their distance to the eye, and admitted in priority order
//! (siege damage, projectiles, combat, dust; nearer first) until the instance
//! budget is spent. Under pressure the cheapest-to-lose effects drop first.

use medieval_core::{
    BattlePoint, COMBAT_CONTACT_DISTANCE_MM, RangedShot, RangedShotKind, SIEGE_GATE_MAX_INTEGRITY,
    TACTICAL_TICKS_PER_SECOND, UnitKind,
};

use crate::{
    BattleRenderSnapshot, RenderSiegeArea, RenderSoldierEvent, RenderUnitInstance,
    gpu::{
        GpuWorldInstance, SIEGE_ENGINE_ARM_HEIGHT_MM, SIEGE_ENGINE_BODY_HEIGHT_MM,
        SIEGE_ENGINE_CREW_OFFSET_MM, SIEGE_TOWER_HEIGHT_MM, SIEGE_WALL_HEIGHT_MM,
    },
    terrain::terrain_height_mm,
    vegetation::Frustum,
};

/// World material IDs; must match the VFX branches in `fs_main`.
pub(crate) const ARROW_MATERIAL: f32 = 21.0;
pub(crate) const DUST_MATERIAL: f32 = 22.0;
pub(crate) const SPARK_MATERIAL: f32 = 23.0;
pub(crate) const SMOKE_MATERIAL: f32 = 24.0;
pub(crate) const RUBBLE_MATERIAL: f32 = 25.0;
pub(crate) const SPLINTER_MATERIAL: f32 = 26.0;

const PULSE_TICKS: u64 = TACTICAL_TICKS_PER_SECOND as u64;
/// Arrow flight after the core pulse resolved the volley.
const ARROW_FLIGHT_TICKS: f32 = 12.0;
/// Arrows of one volley leave over this many ticks.
const ARROW_RELEASE_SPREAD_TICKS: f32 = 3.0;
const ARROW_IMPACT_TICKS: f32 = 6.0;
const ARROW_LANDING_SPREAD_MM: f32 = 3_500.0;
const STONE_FLIGHT_TICKS: f32 = 14.0;
const HIT_EFFECT_TICKS: u64 = 6;
const DUST_CYCLE_TICKS: u64 = 16;
const SMOKE_CYCLE_TICKS: u64 = 40;
/// Gate integrity fractions where damage becomes visible and starts to smoke.
const GATE_DAMAGE_VISIBLE_FRACTION: f32 = 0.75;
const GATE_SMOKE_FRACTION: f32 = 0.4;
const SOLDIER_CENTER_Y_MM: f32 = 900.0;
const SOLDIER_SPACING_MM: f32 = 900.0;
/// Level-of-detail distances from the eye to an effect's bounding sphere.
const NEAR_MAX_DISTANCE_MM: f32 = 60_000.0;
const MID_MAX_DISTANCE_MM: f32 = 150_000.0;

/// Upper bound on VFX world instances per frame. Effects that would exceed it
/// are dropped whole, lowest priority and farthest first.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VfxBudget {
    pub max_instances: u32,
}

impl VfxBudget {
    pub const FULL: Self = Self {
        max_instances: 1_536,
    };
    pub const REDUCED: Self = Self { max_instances: 384 };
    pub const OFF: Self = Self { max_instances: 0 };
}

impl Default for VfxBudget {
    fn default() -> Self {
        Self::FULL
    }
}

/// Work done by one VFX selection.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct VfxStats {
    /// Live effects before culling.
    pub effects: u32,
    pub culled_effects: u32,
    /// Visible effects left out because the budget was spent.
    pub dropped_effects: u32,
    pub drawn_effects: u32,
    pub instances: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Lod {
    Near,
    Mid,
    Far,
}

impl Lod {
    fn pick(near: usize, mid: usize, far: usize, lod: Self) -> usize {
        match lod {
            Self::Near => near,
            Self::Mid => mid,
            Self::Far => far,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum EffectKind {
    Gate {
        area: RenderSiegeArea,
        integrity: u16,
        closed: bool,
        destroyed: bool,
    },
    Projectile(RangedShot),
    Melee {
        center: [f32; 3],
        along: [f32; 2],
        half_front: f32,
        seed: u64,
    },
    Hit {
        center: [f32; 3],
        age: u64,
        seed: u64,
    },
    Dust {
        unit: usize,
    },
}

#[derive(Copy, Clone, Debug, PartialEq)]
struct Effect {
    priority: u8,
    center: [f32; 3],
    radius: f32,
    kind: EffectKind,
}

/// Selects and emits the snapshot's battle VFX into `out`.
pub(crate) fn select_battle_vfx(
    snapshot: &BattleRenderSnapshot,
    viewport_aspect: f32,
    budget: VfxBudget,
    out: &mut Vec<GpuWorldInstance>,
) -> VfxStats {
    let effects = live_effects(snapshot);
    let projection = snapshot
        .camera
        .projection_on_terrain(snapshot.battlefield, snapshot.terrain);
    let frustum = Frustum::new(projection, viewport_aspect);
    let mut stats = VfxStats {
        effects: effects.len() as u32,
        ..VfxStats::default()
    };
    let mut visible: Vec<(u8, f32, usize)> = Vec::with_capacity(effects.len());
    for (index, effect) in effects.iter().enumerate() {
        match frustum.visible_distance(effect.center, effect.radius) {
            Some(distance) => visible.push((effect.priority, distance, index)),
            None => stats.culled_effects += 1,
        }
    }
    visible.sort_by(|left, right| {
        (left.0, left.1)
            .partial_cmp(&(right.0, right.1))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left.2.cmp(&right.2))
    });
    let start = out.len();
    let limit = budget.max_instances as usize;
    for (_, distance, index) in visible {
        let lod = if distance < NEAR_MAX_DISTANCE_MM {
            Lod::Near
        } else if distance < MID_MAX_DISTANCE_MM {
            Lod::Mid
        } else {
            Lod::Far
        };
        let before = out.len();
        emit(snapshot, effects[index], lod, out);
        if out.len() - start > limit {
            out.truncate(before);
            stats.dropped_effects += 1;
        } else if out.len() > before {
            stats.drawn_effects += 1;
        }
    }
    stats.instances = (out.len() - start) as u32;
    stats
}

/// Every effect the snapshot implies, before culling and budgeting.
fn live_effects(snapshot: &BattleRenderSnapshot) -> Vec<Effect> {
    let mut effects = Vec::new();
    let ground = |point: BattlePoint| {
        terrain_height_mm(snapshot.terrain, snapshot.battlefield, point) as f32
    };

    if let Some(siege) = &snapshot.siege
        && (siege.gate_destroyed
            || f32::from(siege.gate_integrity)
                < f32::from(SIEGE_GATE_MAX_INTEGRITY) * GATE_DAMAGE_VISIBLE_FRACTION)
    {
        let area = siege.gate;
        let center = area_center(area);
        let half_x = (area.max_x_mm - area.min_x_mm) as f32 / 2.0;
        let half_z = (area.max_y_mm - area.min_y_mm) as f32 / 2.0;
        effects.push(Effect {
            priority: 0,
            center: [center[0], ground(area_point(area)) + 4_000.0, center[1]],
            radius: half_x.hypot(half_z) + 9_000.0,
            kind: EffectKind::Gate {
                area,
                integrity: siege.gate_integrity,
                closed: !siege.gate_traversable,
                destroyed: siege.gate_destroyed,
            },
        });
    }

    for shot in &snapshot.ranged_shots {
        let age = snapshot.tick.saturating_sub(shot.tick);
        if age >= PULSE_TICKS {
            continue;
        }
        let (from, to, apex) = trajectory(snapshot, shot);
        let mid = [0, 1, 2].map(|axis| (from[axis] + to[axis]) / 2.0);
        let half_span = ((to[0] - from[0]).powi(2) + (to[2] - from[2]).powi(2)).sqrt() / 2.0;
        effects.push(Effect {
            priority: 1,
            center: [mid[0], mid[1] + apex / 2.0, mid[2]],
            radius: half_span + apex + ARROW_LANDING_SPREAD_MM + 2_000.0,
            kind: EffectKind::Projectile(*shot),
        });
    }

    for (index, unit) in snapshot.units.iter().enumerate() {
        if let Some(target) = melee_partner(snapshot, unit) {
            // One clash per engaged pair.
            let mutual = target.engagement_target.as_deref() == Some(unit.unit_id.as_str());
            if !mutual || unit.unit_id < target.unit_id {
                let dx = target.position.x_mm as f32 - unit.position.x_mm as f32;
                let dz = target.position.y_mm as f32 - unit.position.y_mm as f32;
                let length = dx.hypot(dz).max(1.0);
                let point = BattlePoint::new(
                    unit.position.x_mm / 2 + target.position.x_mm / 2,
                    unit.position.y_mm / 2 + target.position.y_mm / 2,
                );
                let half_front = (f32::from(unit.frontage_slots.min(target.frontage_slots))
                    * SOLDIER_SPACING_MM
                    / 2.0)
                    .clamp(2_000.0, 20_000.0);
                effects.push(Effect {
                    priority: 2,
                    center: [point.x_mm as f32, ground(point) + 600.0, point.y_mm as f32],
                    radius: half_front + 2_000.0,
                    kind: EffectKind::Melee {
                        center: [point.x_mm as f32, ground(point), point.y_mm as f32],
                        along: [-dz / length, dx / length],
                        half_front,
                        seed: index as u64,
                    },
                });
            }
        }

        for event in &unit.soldier_events {
            let RenderSoldierEvent::Hit { tick, soldier } = *event else {
                continue;
            };
            let age = snapshot.tick.saturating_sub(tick);
            let Some(center) = unit.soldier_centers_mm.get(usize::from(soldier)) else {
                continue;
            };
            if age < HIT_EFFECT_TICKS {
                effects.push(Effect {
                    priority: 2,
                    center: *center,
                    radius: 1_200.0,
                    kind: EffectKind::Hit {
                        center: *center,
                        age,
                        seed: tick ^ (u64::from(soldier) << 20) ^ ((index as u64) << 40),
                    },
                });
            }
        }

        if is_moving(unit) && !unit.soldier_centers_mm.is_empty() {
            let frontage = f32::from(unit.frontage_slots.max(1).min(unit.soldiers.max(1)));
            let ranks = (f32::from(unit.soldiers) / frontage).ceil();
            let radius = (frontage * SOLDIER_SPACING_MM / 2.0)
                .hypot(ranks * SOLDIER_SPACING_MM / 2.0)
                + 2_000.0;
            effects.push(Effect {
                priority: 3,
                center: [
                    unit.position.x_mm as f32,
                    unit.terrain_elevation_mm + 500.0,
                    unit.position.y_mm as f32,
                ],
                radius,
                kind: EffectKind::Dust { unit: index },
            });
        }
    }
    effects
}

/// The enemy `unit` is in core melee contact with through its engagement
/// target, using the core contact distance.
pub(crate) fn melee_partner<'a>(
    snapshot: &'a BattleRenderSnapshot,
    unit: &RenderUnitInstance,
) -> Option<&'a RenderUnitInstance> {
    if unit.routed {
        return None;
    }
    let target_id = unit.engagement_target.as_deref()?;
    let target = snapshot
        .units
        .iter()
        .find(|target| target.unit_id == target_id)?;
    let dx = f64::from(target.position.x_mm) - f64::from(unit.position.x_mm);
    let dy = f64::from(target.position.y_mm) - f64::from(unit.position.y_mm);
    (target.side != unit.side && dx.hypot(dy) <= f64::from(COMBAT_CONTACT_DISTANCE_MM))
        .then_some(target)
}

pub(crate) fn is_moving(unit: &RenderUnitInstance) -> bool {
    unit.speed_mm_per_tick > 0
        && (unit.routed
            || unit
                .destination
                .is_some_and(|destination| destination != unit.position))
}

/// Launch point, landing point and arc height of one core shot.
fn trajectory(snapshot: &BattleRenderSnapshot, shot: &RangedShot) -> ([f32; 3], [f32; 3], f32) {
    let ground = |point: BattlePoint| {
        terrain_height_mm(snapshot.terrain, snapshot.battlefield, point) as f32
    };
    let (from_x, launch_height) = match shot.kind {
        RangedShotKind::Volley => (shot.from.x_mm as f32, 1_600.0),
        RangedShotKind::TowerVolley => (shot.from.x_mm as f32, SIEGE_TOWER_HEIGHT_MM + 400.0),
        // Stones leave the drawn catapult arm, which sits behind its crew.
        RangedShotKind::CatapultStone => (
            shot.from.x_mm as f32 - SIEGE_ENGINE_CREW_OFFSET_MM,
            SIEGE_ENGINE_BODY_HEIGHT_MM + SIEGE_ENGINE_ARM_HEIGHT_MM,
        ),
    };
    let landing_height = if shot.at_gate {
        SIEGE_WALL_HEIGHT_MM / 2.0
    } else {
        300.0
    };
    let from = [
        from_x,
        ground(shot.from) + launch_height,
        shot.from.y_mm as f32,
    ];
    let to = [
        shot.to.x_mm as f32,
        ground(shot.to) + landing_height,
        shot.to.y_mm as f32,
    ];
    let span = (to[0] - from[0]).hypot(to[2] - from[2]);
    let apex = match shot.kind {
        RangedShotKind::CatapultStone => (span * 0.3).clamp(4_000.0, 30_000.0),
        RangedShotKind::Volley | RangedShotKind::TowerVolley => {
            (span * 0.18).clamp(2_000.0, 20_000.0)
        }
    };
    (from, to, apex)
}

fn emit(
    snapshot: &BattleRenderSnapshot,
    effect: Effect,
    lod: Lod,
    out: &mut Vec<GpuWorldInstance>,
) {
    match effect.kind {
        EffectKind::Gate {
            area,
            integrity,
            closed,
            destroyed,
        } => emit_gate(snapshot, area, integrity, closed, destroyed, lod, out),
        EffectKind::Projectile(shot) => emit_projectile(snapshot, &shot, lod, out),
        EffectKind::Melee {
            center,
            along,
            half_front,
            seed,
        } => emit_melee(snapshot.tick, center, along, half_front, seed, lod, out),
        EffectKind::Hit { center, age, seed } => {
            let fade = 1.0 - age as f32 / HIT_EFFECT_TICKS as f32;
            out.push(instance(center, [140.0 * fade; 3], SPARK_MATERIAL, 1.0));
            if lod != Lod::Far {
                let ground = center[1] - SOLDIER_CENTER_Y_MM;
                let jitter = hash(seed, 1) - 0.5;
                out.push(instance(
                    [center[0] + jitter * 400.0, ground + 250.0, center[2]],
                    [250.0 + 350.0 * (1.0 - fade); 3],
                    DUST_MATERIAL,
                    0.4 * fade,
                ));
            }
        }
        EffectKind::Dust { unit } => emit_dust(snapshot, &snapshot.units[unit], unit, lod, out),
    }
}

fn emit_projectile(
    snapshot: &BattleRenderSnapshot,
    shot: &RangedShot,
    lod: Lod,
    out: &mut Vec<GpuWorldInstance>,
) {
    let (from, to, apex) = trajectory(snapshot, shot);
    let age = snapshot.tick.saturating_sub(shot.tick) as f32;
    let seed = shot.tick
        ^ (u64::from(shot.from.x_mm) << 8)
        ^ (u64::from(shot.from.y_mm) << 32)
        ^ u64::from(shot.to.x_mm).rotate_left(48);
    let along_x = (to[0] - from[0]).abs() >= (to[2] - from[2]).abs();
    let point = |t: f32, offset: [f32; 2]| {
        [
            from[0] + (to[0] - from[0]) * t + offset[0] * t,
            from[1] + (to[1] - from[1]) * t + apex * 4.0 * t * (1.0 - t),
            from[2] + (to[2] - from[2]) * t + offset[1] * t,
        ]
    };

    if shot.kind == RangedShotKind::CatapultStone {
        let t = age / STONE_FLIGHT_TICKS;
        if t < 1.0 {
            out.push(instance(
                point(t, [0.0; 2]),
                [320.0; 3],
                RUBBLE_MATERIAL,
                1.0,
            ));
            return;
        }
        // Impact burst: flash, flying debris and a settling dust cloud.
        let since = age - STONE_FLIGHT_TICKS;
        let fade = (1.0 - since / (PULSE_TICKS as f32 - STONE_FLIGHT_TICKS)).max(0.0);
        if since < 2.0 {
            out.push(instance(to, [700.0; 3], SPARK_MATERIAL, 1.0));
        }
        let chunks = Lod::pick(6, 3, 1, lod);
        let material = if shot.at_gate {
            SPLINTER_MATERIAL
        } else {
            RUBBLE_MATERIAL
        };
        let seconds = since / TACTICAL_TICKS_PER_SECOND as f32;
        // Debris settles on the ground below the impact point.
        let floor = 120.0
            - if shot.at_gate {
                SIEGE_WALL_HEIGHT_MM / 2.0
            } else {
                300.0
            };
        for chunk in 0..chunks as u64 {
            let angle = hash(seed, chunk * 3) * std::f32::consts::TAU;
            let speed = 3_000.0 + hash(seed, chunk * 3 + 1) * 5_000.0;
            let rise = 2_000.0 + hash(seed, chunk * 3 + 2) * 4_000.0;
            let height = (rise * seconds - 4_900.0 * seconds * seconds).max(floor);
            out.push(instance(
                [
                    to[0] + angle.cos() * speed * seconds,
                    to[1] + height,
                    to[2] + angle.sin() * speed * seconds,
                ],
                [180.0, 120.0, 140.0],
                material,
                1.0,
            ));
        }
        out.push(instance(
            [to[0], to[1] + 400.0 + since * 60.0, to[2]],
            [900.0 + since * 220.0; 3],
            DUST_MATERIAL,
            0.5 * fade,
        ));
        return;
    }

    let arrows = Lod::pick(10, 5, 2, lod);
    for arrow in 0..arrows as u64 {
        let delay = hash(seed, arrow * 4) * ARROW_RELEASE_SPREAD_TICKS;
        let offset = [
            (hash(seed, arrow * 4 + 1) - 0.5) * 2.0 * ARROW_LANDING_SPREAD_MM,
            (hash(seed, arrow * 4 + 2) - 0.5) * 2.0 * ARROW_LANDING_SPREAD_MM,
        ];
        let t = (age - delay) / ARROW_FLIGHT_TICKS;
        if t < 0.0 {
            continue;
        }
        if t < 1.0 {
            let half = if along_x {
                [420.0, 28.0, 28.0]
            } else {
                [28.0, 28.0, 420.0]
            };
            out.push(instance(point(t, offset), half, ARROW_MATERIAL, 1.0));
            continue;
        }
        let since = age - delay - ARROW_FLIGHT_TICKS;
        if lod == Lod::Far || since >= ARROW_IMPACT_TICKS {
            continue;
        }
        // A puff where the arrow lands.
        let fade = 1.0 - since / ARROW_IMPACT_TICKS;
        let landing = point(1.0, offset);
        out.push(instance(
            [landing[0], landing[1] - 100.0 + since * 40.0, landing[2]],
            [200.0 + since * 80.0; 3],
            DUST_MATERIAL,
            0.45 * fade,
        ));
    }
}

fn emit_melee(
    tick: u64,
    center: [f32; 3],
    along: [f32; 2],
    half_front: f32,
    seed: u64,
    lod: Lod,
    out: &mut Vec<GpuWorldInstance>,
) {
    let pulse = tick / PULSE_TICKS;
    let phase = (tick % PULSE_TICKS) as f32 / PULSE_TICKS as f32;
    let puffs = Lod::pick(6, 3, 1, lod) as u64;
    for puff in 0..puffs {
        let key = seed ^ (pulse << 24);
        let across = if puffs == 1 {
            0.0
        } else {
            (hash(key, puff * 2) - 0.5) * 2.0 * half_front
        };
        let wobble = (hash(key, puff * 2 + 1) - 0.5) * 1_200.0;
        let size = if puffs == 1 { 2_000.0 } else { 450.0 } + phase * 600.0;
        out.push(instance(
            [
                center[0] + along[0] * across - along[1] * wobble,
                center[1] + 300.0 + phase * 500.0,
                center[2] + along[1] * across + along[0] * wobble,
            ],
            [size; 3],
            DUST_MATERIAL,
            0.35 * (1.0 - phase),
        ));
    }
    // Weapon clashes flash just after each core combat pulse.
    if phase < 0.2 {
        let sparks = Lod::pick(3, 1, 0, lod) as u64;
        for spark in 0..sparks {
            let across = (hash(seed ^ (pulse << 24), 100 + spark) - 0.5) * 2.0 * half_front;
            out.push(instance(
                [
                    center[0] + along[0] * across,
                    center[1] + 1_300.0,
                    center[2] + along[1] * across,
                ],
                [110.0; 3],
                SPARK_MATERIAL,
                1.0,
            ));
        }
    }
}

fn emit_dust(
    snapshot: &BattleRenderSnapshot,
    unit: &RenderUnitInstance,
    unit_index: usize,
    lod: Lod,
    out: &mut Vec<GpuWorldInstance>,
) {
    let mounted = unit.unit_kind == Some(UnitKind::Knights);
    let puffs = Lod::pick(8, 4, usize::from(mounted), lod);
    if puffs == 0 {
        return;
    }
    let scale = if mounted { 1.6 } else { 1.0 };
    let heading = unit
        .destination
        .map(|destination| {
            let dx = destination.x_mm as f32 - unit.position.x_mm as f32;
            let dz = destination.y_mm as f32 - unit.position.y_mm as f32;
            let length = dx.hypot(dz).max(1.0);
            [dx / length, dz / length]
        })
        .unwrap_or([0.0, 0.0]);
    let step = unit.soldier_centers_mm.len().div_ceil(puffs).max(1);
    for (sample, center) in unit.soldier_centers_mm.iter().step_by(step).enumerate() {
        let offset = (hash(unit_index as u64, sample as u64) * DUST_CYCLE_TICKS as f32) as u64;
        let phase = ((snapshot.tick + offset) % DUST_CYCLE_TICKS) as f32 / DUST_CYCLE_TICKS as f32;
        let ground = center[1] - SOLDIER_CENTER_Y_MM;
        out.push(instance(
            [
                center[0] - heading[0] * (400.0 + phase * 900.0),
                ground + 150.0 + phase * 500.0,
                center[2] - heading[1] * (400.0 + phase * 900.0),
            ],
            [(220.0 + phase * 520.0) * scale; 3],
            DUST_MATERIAL,
            0.3 * (1.0 - phase),
        ));
    }
}

fn emit_gate(
    snapshot: &BattleRenderSnapshot,
    area: RenderSiegeArea,
    integrity: u16,
    closed: bool,
    destroyed: bool,
    lod: Lod,
    out: &mut Vec<GpuWorldInstance>,
) {
    let damage = 1.0 - f32::from(integrity) / f32::from(SIEGE_GATE_MAX_INTEGRITY);
    let [cx, cz] = area_center(area);
    let ground = terrain_height_mm(snapshot.terrain, snapshot.battlefield, area_point(area)) as f32;
    let half_z = (area.max_y_mm - area.min_y_mm) as f32 / 2.0;
    let attacker_face = area.min_x_mm as f32;
    let seed = u64::from(area.min_x_mm) << 32 | u64::from(area.min_y_mm);

    // Splintered planks at the foot of the attacked face, more as integrity
    // falls.
    let splinters = (damage * Lod::pick(8, 4, 2, lod) as f32).ceil() as usize;
    for plank in 0..splinters as u64 {
        let x = attacker_face - 300.0 - hash(seed, plank * 2) * 1_500.0;
        let z = cz + (hash(seed, plank * 2 + 1) - 0.5) * 2.0 * half_z;
        let half = if plank % 2 == 0 {
            [500.0, 60.0, 90.0]
        } else {
            [90.0, 60.0, 500.0]
        };
        out.push(instance(
            [x, ground + 60.0, z],
            half,
            SPLINTER_MATERIAL,
            1.0,
        ));
    }

    if closed && !destroyed {
        let cracks = if damage > 1.0 - GATE_SMOKE_FRACTION {
            4
        } else {
            2
        };
        for crack in 0..Lod::pick(cracks, 2, 0, lod) as u64 {
            let y = ground + 600.0 + hash(seed, 40 + crack) * (SIEGE_WALL_HEIGHT_MM - 1_400.0);
            let z = cz + (hash(seed, 50 + crack) - 0.5) * 1.6 * half_z;
            out.push(instance(
                [attacker_face - 15.0, y, z],
                [20.0, 600.0, 70.0],
                ARROW_MATERIAL,
                1.0,
            ));
        }
    }

    if destroyed {
        for chunk in 0..Lod::pick(10, 5, 2, lod) as u64 {
            let x = cx + (hash(seed, 60 + chunk) - 0.5) * 3_000.0;
            let z = cz + (hash(seed, 80 + chunk) - 0.5) * 2.0 * half_z;
            let size = 250.0 + hash(seed, 100 + chunk) * 350.0;
            out.push(instance(
                [x, ground + size * 0.7, z],
                [size, size * 0.7, size],
                RUBBLE_MATERIAL,
                1.0,
            ));
        }
    }

    if destroyed || damage > 1.0 - GATE_SMOKE_FRACTION {
        let puffs = Lod::pick(5, 3, 1, lod) as u64;
        for puff in 0..puffs {
            let offset = puff * SMOKE_CYCLE_TICKS / puffs;
            let phase =
                ((snapshot.tick + offset) % SMOKE_CYCLE_TICKS) as f32 / SMOKE_CYCLE_TICKS as f32;
            let drift = (hash(seed, 120 + puff) - 0.5) * 1_500.0;
            out.push(instance(
                [
                    cx + drift + phase * 1_200.0,
                    ground + 1_500.0 + phase * 7_000.0,
                    cz + drift * 0.5,
                ],
                [600.0 + phase * 1_600.0; 3],
                SMOKE_MATERIAL,
                0.5 * (1.0 - phase),
            ));
        }
    }
}

fn area_center(area: RenderSiegeArea) -> [f32; 2] {
    [
        (area.min_x_mm as f32 + area.max_x_mm as f32) / 2.0,
        (area.min_y_mm as f32 + area.max_y_mm as f32) / 2.0,
    ]
}

fn area_point(area: RenderSiegeArea) -> BattlePoint {
    BattlePoint::new(
        area.min_x_mm / 2 + area.max_x_mm / 2,
        area.min_y_mm / 2 + area.max_y_mm / 2,
    )
}

/// A VFX box; `opacity` rides in `visual.z` for the translucent materials.
fn instance(
    center: [f32; 3],
    half_extent: [f32; 3],
    material: f32,
    opacity: f32,
) -> GpuWorldInstance {
    GpuWorldInstance {
        center_material: [center[0], center[1], center[2], material],
        half_extent_routed: [half_extent[0], half_extent[1], half_extent[2], 0.0],
        visual: [0.0, 0.0, opacity.clamp(0.0, 1.0), 0.0],
    }
}

/// Deterministic value in `[0, 1)` (SplitMix64).
fn hash(seed: u64, salt: u64) -> f32 {
    let mut value = seed ^ salt.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^= value >> 31;
    (value >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RenderViewState, vegetation::DEFAULT_VIEWPORT_ASPECT};
    use medieval_core::{
        BattleSide, FlatBattlefield, Formation, MovementOrder, TacticalBattle, TacticalUnit,
    };

    fn field() -> FlatBattlefield {
        FlatBattlefield::new(50_000, 50_000)
    }

    fn unit(id: &str, side: BattleSide, x: u32, y: u32) -> TacticalUnit {
        TacticalUnit::new(
            id,
            side,
            40,
            BattlePoint::new(x, y),
            Formation::Line { files: 10 },
            1_200,
        )
    }

    fn snapshot(battle: &TacticalBattle) -> BattleRenderSnapshot {
        BattleRenderSnapshot::capture(battle, &RenderViewState::fit(battle.battlefield()))
    }

    fn select(
        snapshot: &BattleRenderSnapshot,
        budget: VfxBudget,
    ) -> (Vec<GpuWorldInstance>, VfxStats) {
        let mut out = Vec::new();
        let stats = select_battle_vfx(snapshot, DEFAULT_VIEWPORT_ASPECT, budget, &mut out);
        (out, stats)
    }

    fn count(instances: &[GpuWorldInstance], material: f32) -> usize {
        instances
            .iter()
            .filter(|instance| instance.center_material[3] == material)
            .count()
    }

    fn volley_battle() -> TacticalBattle {
        let mut battle = TacticalBattle::new(
            field(),
            vec![
                unit("archers", BattleSide::Attacker, 10_000, 25_000).with_attack_range_mm(20_000),
                unit("target", BattleSide::Defender, 25_000, 25_000),
            ],
        )
        .unwrap();
        battle.issue_engagement_order("archers", "target").unwrap();
        battle
    }

    fn siege_battle() -> TacticalBattle {
        TacticalBattle::deploy_siege(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit("attacker", BattleSide::Attacker, 20_000, 20_000),
                unit("defender", BattleSide::Defender, 80_000, 20_000),
            ],
        )
        .unwrap()
    }

    #[test]
    fn idle_battles_draw_no_effects() {
        let battle = TacticalBattle::new(
            field(),
            vec![
                unit("a", BattleSide::Attacker, 10_000, 25_000),
                unit("d", BattleSide::Defender, 40_000, 25_000),
            ],
        )
        .unwrap();
        let (instances, stats) = select(&snapshot(&battle), VfxBudget::FULL);
        assert!(instances.is_empty());
        assert_eq!(stats, VfxStats::default());
    }

    #[test]
    fn volley_arrows_follow_the_core_shot_and_end_before_the_next_pulse() {
        let mut battle = volley_battle();
        battle.advance_ticks(TACTICAL_TICKS_PER_SECOND + 6);
        let before = battle.clone();
        let mid_flight = snapshot(&battle);
        let (instances, stats) = select(&mid_flight, VfxBudget::FULL);
        assert_eq!(battle, before, "effects never touch the core battle");
        assert_eq!(stats.effects, 1);
        let arrows: Vec<_> = instances
            .iter()
            .filter(|instance| instance.center_material[3] == ARROW_MATERIAL)
            .collect();
        assert!(!arrows.is_empty());
        for arrow in arrows {
            let [x, y, z, _] = arrow.center_material;
            assert!(
                (10_000.0 - ARROW_LANDING_SPREAD_MM..=25_000.0 + ARROW_LANDING_SPREAD_MM)
                    .contains(&x)
            );
            assert!(
                (25_000.0 - ARROW_LANDING_SPREAD_MM..=25_000.0 + ARROW_LANDING_SPREAD_MM)
                    .contains(&z)
            );
            assert!(y > 0.0);
            // Arrows lie along the dominant travel axis (west to east here).
            assert!(arrow.half_extent_routed[0] > arrow.half_extent_routed[2]);
        }
        assert_eq!(
            select(&mid_flight, VfxBudget::FULL).0,
            instances,
            "deterministic"
        );

        battle.advance_ticks(TACTICAL_TICKS_PER_SECOND - 7);
        let landed = snapshot(&battle);
        assert_eq!(
            landed.ranged_shots[0].tick,
            u64::from(TACTICAL_TICKS_PER_SECOND)
        );
        assert_eq!(
            count(&select(&landed, VfxBudget::FULL).0, ARROW_MATERIAL),
            0
        );
    }

    #[test]
    fn effects_outside_the_view_are_culled() {
        let mut battle = volley_battle();
        battle.advance_ticks(TACTICAL_TICKS_PER_SECOND + 6);
        let mut snapshot = snapshot(&battle);
        // Look closely at a far corner, away from the volley.
        snapshot.camera.pan_ground(
            snapshot.battlefield,
            50_000.0 - snapshot.camera.target_x_mm(),
            -snapshot.camera.target_z_mm(),
        );
        snapshot.camera.dolly(
            snapshot.battlefield,
            snapshot.camera.distance_mm() / 8_000.0,
        );
        let (instances, stats) = select(&snapshot, VfxBudget::FULL);
        assert_eq!(stats.culled_effects, 1);
        assert!(instances.is_empty());
    }

    #[test]
    fn moving_units_raise_dust_and_melee_contact_clashes_on_pulses() {
        let mut battle = TacticalBattle::new(
            field(),
            vec![
                unit("marcher", BattleSide::Attacker, 5_000, 10_000),
                unit("left", BattleSide::Attacker, 20_000, 30_000),
                unit("right", BattleSide::Defender, 21_000, 30_000),
            ],
        )
        .unwrap();
        battle
            .issue_move_order(MovementOrder {
                unit_id: "marcher".into(),
                destination: BattlePoint::new(45_000, 10_000),
            })
            .unwrap();
        battle.issue_engagement_order("left", "right").unwrap();
        battle.issue_engagement_order("right", "left").unwrap();
        battle.advance_ticks(TACTICAL_TICKS_PER_SECOND);
        let snapshot = snapshot(&battle);
        let (instances, stats) = select(&snapshot, VfxBudget::FULL);
        // Marcher dust plus one clash for the mutually engaged pair.
        assert_eq!(stats.effects, 2);
        assert!(count(&instances, DUST_MATERIAL) > 0);
        assert!(
            count(&instances, SPARK_MATERIAL) > 0,
            "clash flashes on the pulse"
        );
        for dust in instances
            .iter()
            .filter(|instance| instance.center_material[3] == DUST_MATERIAL)
        {
            assert!((0.0..=1.0).contains(&dust.visual[2]));
        }
    }

    #[test]
    fn gate_damage_stages_follow_core_integrity() {
        let mut battle = siege_battle();
        let intact = snapshot(&battle);
        assert_eq!(
            intact.siege.as_ref().unwrap().gate_integrity,
            SIEGE_GATE_MAX_INTEGRITY
        );
        assert_eq!(select(&intact, VfxBudget::FULL).1.effects, 0);

        let staged = |integrity: u16| {
            let mut damaged = intact.clone();
            damaged.siege.as_mut().unwrap().gate_integrity = integrity;
            select(&damaged, VfxBudget::FULL).0
        };
        let battered = staged(500);
        assert!(count(&battered, SPLINTER_MATERIAL) > 0);
        assert!(
            count(&battered, ARROW_MATERIAL) > 0,
            "cracks on the closed gate"
        );
        assert_eq!(count(&battered, SMOKE_MATERIAL), 0);
        let failing = staged(200);
        assert!(count(&failing, SPLINTER_MATERIAL) > count(&battered, SPLINTER_MATERIAL));
        assert!(count(&failing, SMOKE_MATERIAL) > 0);

        battle.destroy_siege_gate().unwrap();
        let destroyed = snapshot(&battle);
        assert!(destroyed.siege.as_ref().unwrap().gate_destroyed);
        let (rubble, _) = select(&destroyed, VfxBudget::FULL);
        assert!(count(&rubble, RUBBLE_MATERIAL) > 0);
        assert!(count(&rubble, SMOKE_MATERIAL) > 0);
        assert_eq!(
            count(&rubble, ARROW_MATERIAL),
            0,
            "no cracks on a broken gate"
        );

        // An opened gate is not damage.
        let mut opened = siege_battle();
        opened.open_siege_gate().unwrap();
        assert_eq!(select(&snapshot(&opened), VfxBudget::FULL).1.effects, 0);
    }

    #[test]
    fn budget_sheds_low_priority_effects_first() {
        let mut battle = siege_battle();
        battle.destroy_siege_gate().unwrap();
        let mut crowded = snapshot(&battle);
        let shot = RangedShot {
            tick: crowded.tick,
            kind: RangedShotKind::Volley,
            side: BattleSide::Attacker,
            from: BattlePoint::new(20_000, 20_000),
            to: BattlePoint::new(40_000, 20_000),
            at_gate: false,
        };
        crowded.tick += 6;
        crowded.ranged_shots = vec![shot; 1_000];

        let (full, full_stats) = select(&crowded, VfxBudget::FULL);
        assert!(full.len() <= VfxBudget::FULL.max_instances as usize);
        assert!(
            full_stats.dropped_effects > 0,
            "1,000 volleys exceed the full budget"
        );

        let (reduced, stats) = select(&crowded, VfxBudget::REDUCED);
        assert!(reduced.len() <= VfxBudget::REDUCED.max_instances as usize);
        assert!(stats.dropped_effects > full_stats.dropped_effects);
        assert!(
            count(&reduced, RUBBLE_MATERIAL) > 0,
            "siege damage is kept first"
        );
        assert_eq!(
            stats.drawn_effects + stats.dropped_effects + stats.culled_effects,
            stats.effects
        );

        let (off, off_stats) = select(&crowded, VfxBudget::OFF);
        assert!(off.is_empty());
        assert_eq!(off_stats.drawn_effects, 0);
    }
}
