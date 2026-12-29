//! Projects a battle snapshot onto the soldiers and effects the renderer draws.

use medieval_core::UnitKind;

use super::{
    character::{CAVALRY_ARCHETYPE, GpuCharacterInstance},
    material::{RAIN_MATERIAL, is_puff},
    world_instance::GpuWorldInstance,
};
use crate::{
    BattleRenderSnapshot,
    heraldry::side_index,
    soldier_motion::{
        AnimationState, SoldierRig, UnitFooting, combat_stance, engagement_approach,
        fallen_soldiers, present_soldier, soldier_animation, unit_animation,
    },
    terrain::Ground,
    vfx::{VfxBudget, VfxStats, select_battle_vfx},
};

#[derive(Default)]
pub(super) struct GpuSceneInstances {
    pub(super) boxes: Vec<GpuWorldInstance>,
    pub(super) puffs: Vec<GpuWorldInstance>,
    pub(super) characters: [Vec<GpuCharacterInstance>; 3],
    pub(super) vfx: VfxStats,
}

/// Rebuilds `instances` from `snapshot`, keeping its buffers: they reach
/// megabytes in large battles and are refilled every frame.
pub(super) fn gpu_instances(
    snapshot: &BattleRenderSnapshot,
    ground: &Ground,
    rigs: &[SoldierRig; 3],
    heraldry_codes: [u32; 2],
    viewport_aspect: f32,
    vfx_budget: VfxBudget,
    instances: &mut GpuSceneInstances,
) {
    let GpuSceneInstances {
        boxes,
        puffs,
        characters,
        vfx: vfx_stats,
    } = instances;
    boxes.clear();
    puffs.clear();
    characters.iter_mut().for_each(Vec::clear);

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
        let footing = UnitFooting::new(ground, &rigs[archetype], animation.gait.heading);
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
    boxes.extend(
        snapshot
            .atmosphere
            .precipitation_streak_boxes(snapshot.camera, snapshot.tick)
            .map(|(center, half_extent)| GpuWorldInstance {
                center_material: [center[0], center[1], center[2], RAIN_MATERIAL],
                half_extent_opacity: [half_extent[0], half_extent[1], half_extent[2], 1.0],
                turn: [0.0; 4],
            }),
    );

    // Battle VFX only project core-reported shots, contacts, movement and
    // gate integrity; they never feed back into core rules.
    let first = boxes.len();
    *vfx_stats = select_battle_vfx(snapshot, viewport_aspect, vfx_budget, boxes);
    let mut kept = first;
    for index in first..boxes.len() {
        let effect = boxes[index];
        if is_puff(effect.center_material[3]) {
            puffs.push(effect);
        } else {
            boxes[kept] = effect;
            kept += 1;
        }
    }
    boxes.truncate(kept);
}
