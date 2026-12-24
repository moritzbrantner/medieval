//! Projects a battle snapshot onto the instances the renderer draws.

use medieval_core::UnitKind;

use super::{
    character::{CAVALRY_ARCHETYPE, GpuCharacterInstance},
    material::{
        CLOSED_GATE_MATERIAL, FACING_MATERIAL, RAIN_MATERIAL, TIMBER_MATERIAL, WALL_MATERIAL,
    },
    world_instance::{GpuWorldInstance, SIEGE_GATE_OPEN_HEIGHT_MM, SIEGE_WALL_HEIGHT_MM},
};
use crate::{
    BattleRenderSnapshot, VegetationLayer, VegetationStats,
    heraldry::{HeraldryPackage, side_index},
    soldier_motion::{
        AnimationState, SoldierRig, UnitFooting, combat_stance, engagement_approach,
        fallen_soldiers, present_soldier, soldier_animation, unit_animation,
    },
    terrain::{GroundHeights, TERRAIN_GRID_SIZE},
    vfx::{VfxBudget, VfxStats, select_battle_vfx},
};

#[derive(Default)]
pub(super) struct GpuSceneInstances {
    pub(super) world: Vec<GpuWorldInstance>,
    pub(super) characters: [Vec<GpuCharacterInstance>; 3],
    pub(super) vegetation: VegetationStats,
    pub(super) vfx: VfxStats,
}

/// Rebuilds `instances` from `snapshot`, keeping its buffers: they reach
/// megabytes in large battles and are refilled every frame.
pub(super) fn gpu_instances(
    snapshot: &BattleRenderSnapshot,
    rigs: &[SoldierRig; 3],
    heraldry: &HeraldryPackage,
    vegetation: &VegetationLayer,
    viewport_aspect: f32,
    vfx_budget: VfxBudget,
    instances: &mut GpuSceneInstances,
) {
    let GpuSceneInstances {
        world,
        characters,
        vegetation: vegetation_stats,
        vfx: vfx_stats,
    } = instances;
    world.clear();
    characters.iter_mut().for_each(Vec::clear);
    let heraldry_codes = heraldry.side_codes(&snapshot.side_presentation);
    let deployment_capacity = (2 * TERRAIN_GRID_SIZE) as usize;
    let forest_capacity = vegetation.max_instances();
    let river_capacity = snapshot.river_cells.len()
        + 2 * snapshot.road_cells.len()
        + 4 * snapshot.river_crossing_cells.len();
    let soldier_capacity = snapshot
        .units
        .iter()
        .map(|unit| unit.soldier_centers_mm.len())
        .sum::<usize>();
    let siege_capacity = snapshot.siege.as_ref().map_or(0, |siege| {
        (siege.wall_segments.len() + 1) * (TERRAIN_GRID_SIZE * TERRAIN_GRID_SIZE) as usize
            + siege.towers.len()
            + siege.objectives.len()
    });
    world.reserve(
        1 + deployment_capacity
            + forest_capacity
            + river_capacity
            + siege_capacity
            + soldier_capacity
            + 2 * snapshot.units.len()
            + snapshot.atmosphere.precipitation_streaks() as usize
            + vfx_budget.max_instances as usize,
    );
    world.push(GpuWorldInstance::landscape_apron(snapshot.battlefield));
    for cell in &snapshot.river_cells {
        let crossing = snapshot.river_crossing_cells.contains(cell);
        if let Some(river) =
            GpuWorldInstance::river_cell(snapshot.terrain, *cell, snapshot.battlefield, crossing)
        {
            world.push(river);
        }
    }
    // Trees decorate core forest cells; cover and movement stay core rules.
    *vegetation_stats = vegetation.select_into(snapshot.camera, viewport_aspect, world);
    // Roads and ford stakes only decorate core profile data; passability
    // and movement stay core rules.
    for cell in &snapshot.road_cells {
        if !snapshot.river_cells.contains(cell) {
            world.extend(GpuWorldInstance::road_cell(
                snapshot.terrain,
                *cell,
                snapshot.battlefield,
                &snapshot.road_cells,
            ));
        }
    }
    for cell in &snapshot.river_crossing_cells {
        world.extend(GpuWorldInstance::ford_markers(
            snapshot.terrain,
            *cell,
            snapshot.battlefield,
            &snapshot.river_crossing_cells,
        ));
    }
    for zone in snapshot.deployment_zones {
        for cell_z in 0..TERRAIN_GRID_SIZE {
            if let Some(marker) = GpuWorldInstance::deployment_boundary_segment(
                snapshot.terrain,
                zone,
                snapshot.battlefield,
                cell_z,
            ) {
                world.push(marker);
            }
        }
    }

    if let Some(siege) = &snapshot.siege {
        for wall in siege.wall_segments {
            world.extend(GpuWorldInstance::siege_area_segments(
                snapshot.terrain,
                wall,
                snapshot.battlefield,
                SIEGE_WALL_HEIGHT_MM,
                WALL_MATERIAL,
            ));
        }
        world.extend(GpuWorldInstance::siege_area_segments(
            snapshot.terrain,
            siege.gate,
            snapshot.battlefield,
            if siege.gate_traversable {
                SIEGE_GATE_OPEN_HEIGHT_MM
            } else {
                SIEGE_WALL_HEIGHT_MM
            },
            if siege.gate_traversable {
                TIMBER_MATERIAL
            } else {
                CLOSED_GATE_MATERIAL
            },
        ));
        world.extend(siege.towers.into_iter().map(|tower| {
            GpuWorldInstance::siege_tower(snapshot.terrain, tower, snapshot.battlefield)
        }));
        // One marker per core objective; a single-point siege has exactly
        // its capture point.
        world.extend(siege.objectives.iter().map(|objective| {
            GpuWorldInstance::siege_capture(snapshot.terrain, *objective, snapshot.battlefield)
        }));
    }

    // Siege engines are drawn where core places their crews. A catapult raises
    // its arm briefly after a core-recorded shot; that effect is decoration.
    for engine in &snapshot.siege_engines {
        world.extend(GpuWorldInstance::siege_engine(
            snapshot.terrain,
            *engine,
            snapshot.battlefield,
            snapshot.tick,
        ));
    }

    // Facing is supplied by the core. Floating point only places visible markers.
    for unit in &snapshot.units {
        if !unit.routed {
            world.extend(GpuWorldInstance::unit_banner(
                unit,
                heraldry_codes[side_index(unit.side)],
            ));
        }
        world.extend(
            unit.soldier_centers_mm
                .iter()
                .copied()
                .map(GpuWorldInstance::soldier_shadow),
        );
        if let Some(facing) = unit.facing {
            let [x, y] = facing.direction();
            let length = (x as f32).hypot(y as f32);
            let direction = [x as f32 / length, y as f32 / length];
            let anchor = unit.interaction_anchor_mm();
            for (distance, radius) in [(1_800.0, 160.0), (2_400.0, 160.0), (3_000.0, 340.0)] {
                world.push(GpuWorldInstance {
                    center_material: [
                        anchor[0] + direction[0] * distance,
                        unit.terrain_elevation_mm + 120.0,
                        anchor[2] + direction[1] * distance,
                        FACING_MATERIAL,
                    ],
                    half_extent_routed: [radius, 80.0, radius, 0.0],
                    visual: [0.0; 4],
                });
            }
        }
    }

    let ground = GroundHeights::new(snapshot.terrain, snapshot.battlefield);
    for unit in &snapshot.units {
        // Core unit kind is the only classification input for the archetype.
        let archetype = match unit.unit_kind {
            Some(UnitKind::Archers) => 1,
            Some(UnitKind::Knights) => CAVALRY_ARCHETYPE,
            Some(UnitKind::Levy | UnitKind::Spearmen) | None => 0,
        };
        // Stances follow core engagement targets; a unit still closing on its
        // target marches toward it instead.
        let targeted = snapshot.units.iter().any(|enemy| {
            enemy.side != unit.side
                && enemy.engagement_target.as_deref() == Some(&unit.unit_id)
                && engagement_approach(enemy, unit).is_none()
        });
        let approach = unit.engagement_target.as_deref().and_then(|target_id| {
            snapshot
                .units
                .iter()
                .find(|target| target.unit_id == target_id)
                .and_then(|target| engagement_approach(unit, target))
        });
        let animation = unit_animation(unit, combat_stance(unit, targeted), approach);
        let footing = UnitFooting::new(&ground, &rigs[archetype], animation.gait.heading);
        let present = |state, center, phase| present_soldier(&footing, state, center, phase);
        characters[archetype].extend(unit.soldier_centers_mm.iter().enumerate().map(
            |(index, center)| {
                let (state, phase) = soldier_animation(unit, animation, snapshot.tick, index);
                GpuCharacterInstance::new(
                    present(state, *center, phase),
                    unit.side,
                    heraldry_codes[side_index(unit.side)],
                    unit.routed,
                    unit.selected,
                    unit.order_preview,
                )
            },
        ));
        characters[archetype].extend(fallen_soldiers(unit, snapshot.tick).map(
            |(center, phase)| {
                GpuCharacterInstance::new(
                    present(AnimationState::Death, center, phase),
                    unit.side,
                    heraldry_codes[side_index(unit.side)],
                    false,
                    false,
                    false,
                )
            },
        ));
    }

    // Weather particles: renderer-owned presentation streaks around the
    // camera target, animated by the battle tick. No core rule sees them.
    world.extend(
        snapshot
            .atmosphere
            .precipitation_streak_boxes(snapshot.camera, snapshot.tick)
            .map(|(center, half_extent)| GpuWorldInstance {
                center_material: [center[0], center[1], center[2], RAIN_MATERIAL],
                half_extent_routed: [half_extent[0], half_extent[1], half_extent[2], 0.0],
                visual: [0.0; 4],
            }),
    );

    // Battle VFX only project core-reported shots, contacts, movement and
    // gate integrity; they never feed back into core rules.
    *vfx_stats = select_battle_vfx(snapshot, viewport_aspect, vfx_budget, world);
}
