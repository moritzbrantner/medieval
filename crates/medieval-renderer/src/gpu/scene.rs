//! Projects a battle snapshot onto the effects the renderer draws.

use super::{
    material::{RAIN_MATERIAL, is_puff},
    world_instance::GpuWorldInstance,
};
use crate::{
    BattleRenderSnapshot,
    vfx::{VfxBudget, VfxStats, select_battle_vfx},
};

#[derive(Default)]
pub(super) struct GpuSceneInstances {
    pub(super) boxes: Vec<GpuWorldInstance>,
    pub(super) puffs: Vec<GpuWorldInstance>,
    pub(super) vfx: VfxStats,
}

/// Rebuilds `instances` from `snapshot`, keeping its buffers: they reach
/// megabytes in large battles and are refilled every frame.
pub(super) fn gpu_instances(
    snapshot: &BattleRenderSnapshot,
    viewport_aspect: f32,
    vfx_budget: VfxBudget,
    instances: &mut GpuSceneInstances,
) {
    let GpuSceneInstances {
        boxes,
        puffs,
        vfx: vfx_stats,
    } = instances;
    boxes.clear();
    puffs.clear();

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
