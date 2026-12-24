//! What lies under the pointer: units and ground in viewport pixels.

use std::cmp::Ordering;

use medieval_core::BattlePoint;
use medieval_renderer::BattleRenderSnapshot;

const PICK_PADDING_PX: f64 = 14.0;
const PICK_FALLBACK_RADIUS_PX: f64 = 44.0;

pub(crate) fn validate_viewport(x: f64, y: f64, width: f64, height: f64) -> Result<(), String> {
    if [x, y, width, height].iter().any(|value| !value.is_finite()) || width <= 0.0 || height <= 0.0
    {
        return Err("pointer viewport must contain finite positive dimensions".to_owned());
    }
    Ok(())
}

pub(crate) fn projected_pixel(
    snapshot: &BattleRenderSnapshot,
    world_position_mm: [f32; 3],
    width_px: f64,
    height_px: f64,
) -> Option<(f64, f64)> {
    let [x, y] = snapshot.camera.project_world_point_on_terrain(
        snapshot.battlefield,
        snapshot.terrain,
        world_position_mm,
        width_px as f32,
        height_px as f32,
    )?;
    Some((f64::from(x), f64::from(y)))
}

pub(crate) fn pick_unit(
    snapshot: &BattleRenderSnapshot,
    x_px: f64,
    y_px: f64,
    width_px: f64,
    height_px: f64,
) -> Option<String> {
    snapshot
        .units
        .iter()
        .filter_map(|unit| {
            let (anchor_x, anchor_y) =
                projected_pixel(snapshot, unit.interaction_anchor_mm(), width_px, height_px)?;
            let anchor_dx = anchor_x - x_px;
            let anchor_dy = anchor_y - y_px;
            let anchor_distance = anchor_dx * anchor_dx + anchor_dy * anchor_dy;

            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            let mut nearest_soldier_distance = f64::INFINITY;
            let mut projected_soldiers = 0_u16;
            for center in &unit.soldier_centers_mm {
                let Some((soldier_x, soldier_y)) =
                    projected_pixel(snapshot, *center, width_px, height_px)
                else {
                    continue;
                };
                projected_soldiers = projected_soldiers.saturating_add(1);
                min_x = min_x.min(soldier_x);
                max_x = max_x.max(soldier_x);
                min_y = min_y.min(soldier_y);
                max_y = max_y.max(soldier_y);
                let dx = soldier_x - x_px;
                let dy = soldier_y - y_px;
                nearest_soldier_distance = nearest_soldier_distance.min(dx * dx + dy * dy);
            }

            let inside_formation = projected_soldiers > 0
                && x_px >= min_x - PICK_PADDING_PX
                && x_px <= max_x + PICK_PADDING_PX
                && y_px >= min_y - PICK_PADDING_PX
                && y_px <= max_y + PICK_PADDING_PX;
            let anchor_hit = anchor_distance <= PICK_FALLBACK_RADIUS_PX * PICK_FALLBACK_RADIUS_PX;
            if !inside_formation && !anchor_hit {
                return None;
            }
            let distance = if inside_formation {
                nearest_soldier_distance.min(anchor_distance)
            } else {
                anchor_distance
            };
            Some((distance, unit.unit_id.as_str()))
        })
        .min_by(|left, right| {
            left.0
                .partial_cmp(&right.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| left.1.cmp(right.1))
        })
        .map(|(_, unit_id)| unit_id.to_owned())
}

pub(crate) fn battlefield_point(
    snapshot: &BattleRenderSnapshot,
    x_px: f64,
    y_px: f64,
    width_px: f64,
    height_px: f64,
) -> Option<BattlePoint> {
    snapshot.camera.ground_point_from_viewport_on_terrain(
        snapshot.battlefield,
        snapshot.terrain,
        x_px as f32,
        y_px as f32,
        width_px as f32,
        height_px as f32,
    )
}
