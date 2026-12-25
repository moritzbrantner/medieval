//! What a click on the battle means: which unit lies under the pointer, how the
//! modifier keys change the selection, and which order a right click gives.

use medieval_core::{BattlePoint, TacticalBattle, TacticalUnit};
use medieval_renderer::{BattleRenderSnapshot, RenderUnitInstance};
use serde::Deserialize;

use crate::{TacticalControlRequest, TacticalControls};

const PICK_PADDING_PX: f64 = 14.0;
const PICK_FALLBACK_RADIUS_PX: f64 = 44.0;

/// `control` is also the Command key on a Mac.
#[derive(Copy, Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PointerModifiers {
    pub shift: bool,
    pub control: bool,
}

/// A pointer position in a viewport, both in pixels.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PointerPosition {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PointerPosition {
    /// Moves a position outside the viewport to its edge.
    ///
    /// # Errors
    ///
    /// Refuses values that are not finite and an empty viewport.
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Result<Self, String> {
        if [x, y, width, height].iter().any(|value| !value.is_finite())
            || width <= 0.0
            || height <= 0.0
        {
            return Err(
                "tactical pointer coordinates must be finite with a positive viewport".to_owned(),
            );
        }
        Ok(Self {
            x: x.clamp(0.0, width),
            y: y.clamp(0.0, height),
            width,
            height,
        })
    }

    fn distance_squared(self, [x, y]: [f64; 2]) -> f64 {
        let (dx, dy) = (x - self.x, y - self.y);
        dx * dx + dy * dy
    }
}

/// Where a point of the battle appears in a viewport of this size.
#[must_use]
pub fn project_to_viewport(
    snapshot: &BattleRenderSnapshot,
    world_position_mm: [f32; 3],
    width_px: f64,
    height_px: f64,
) -> Option<[f64; 2]> {
    snapshot
        .camera
        .project_world_point_on_terrain(
            snapshot.battlefield,
            snapshot.terrain,
            world_position_mm,
            width_px as f32,
            height_px as f32,
        )
        .map(|point| point.map(f64::from))
}

impl TacticalControls {
    /// A click with the primary button selects the player's unit under the
    /// pointer. `None` leaves everything as it is.
    #[must_use]
    pub fn primary_click(
        &self,
        battle: &TacticalBattle,
        at: PointerPosition,
        modifiers: PointerModifiers,
    ) -> Option<TacticalControlRequest> {
        let picked = self.pick_unit(battle, at, |unit| self.is_selectable(unit));
        selection_request(picked.into_iter().collect(), modifiers)
    }

    /// Dragging the primary button selects the player's units in the rectangle.
    #[must_use]
    pub fn primary_drag(
        &self,
        battle: &TacticalBattle,
        from: PointerPosition,
        to: PointerPosition,
        modifiers: PointerModifiers,
    ) -> Option<TacticalControlRequest> {
        let snapshot = self.snapshot(battle);
        let columns = from.x.min(to.x)..=from.x.max(to.x);
        let rows = from.y.min(to.y)..=from.y.max(to.y);
        let units = units(battle, &snapshot, |unit| self.is_selectable(unit))
            .filter(|rendered| {
                project_to_viewport(
                    &snapshot,
                    rendered.interaction_anchor_mm(),
                    to.width,
                    to.height,
                )
                .is_some_and(|[x, y]| columns.contains(&x) && rows.contains(&y))
            })
            .map(|rendered| rendered.unit_id.clone())
            .collect();
        selection_request(units, modifiers)
    }

    /// A click with the secondary button orders the selection: engage the enemy
    /// under the pointer, otherwise move to the ground there. A modifier or an
    /// armed attack move always means the ground.
    #[must_use]
    pub fn secondary_click(
        &self,
        battle: &TacticalBattle,
        at: PointerPosition,
        modifiers: PointerModifiers,
    ) -> Option<TacticalControlRequest> {
        if self.selected_units.is_empty() {
            return None;
        }
        if modifiers == PointerModifiers::default()
            && !self.attack_move_armed
            && let Some(target) = self.pick_unit(battle, at, |unit| {
                unit.side() != self.player_side && !unit.is_destroyed() && !unit.is_escaped()
            })
        {
            return Some(TacticalControlRequest {
                kind: "engageSelected".to_owned(),
                target_unit_id: Some(target),
                ..TacticalControlRequest::default()
            });
        }
        self.camera
            .ground_point_from_viewport_on_terrain(
                battle.battlefield(),
                battle.terrain(),
                at.x as f32,
                at.y as f32,
                at.width as f32,
                at.height as f32,
            )
            .map(|destination| self.ground_order(destination, modifiers))
    }

    /// An armed attack move first, Shift to move and face, otherwise a plain
    /// move. Control queues the move as a waypoint.
    fn ground_order(
        &self,
        destination: BattlePoint,
        PointerModifiers { shift, control }: PointerModifiers,
    ) -> TacticalControlRequest {
        TacticalControlRequest {
            kind: if self.attack_move_armed {
                "attackMoveSelected"
            } else if shift && !control {
                "moveAndFaceSelected"
            } else {
                "moveSelected"
            }
            .to_owned(),
            queued: Some(control),
            x_mm: Some(destination.x_mm),
            y_mm: Some(destination.y_mm),
            ..TacticalControlRequest::default()
        }
    }

    fn is_selectable(&self, unit: &TacticalUnit) -> bool {
        unit.side() == self.player_side && unit.can_receive_orders()
    }

    fn snapshot(&self, battle: &TacticalBattle) -> BattleRenderSnapshot {
        BattleRenderSnapshot::capture(battle, &self.render_view(battle))
    }

    /// The nearest eligible unit whose formation, or the area around its
    /// anchor, contains the pointer.
    fn pick_unit(
        &self,
        battle: &TacticalBattle,
        at: PointerPosition,
        eligible: impl Fn(&TacticalUnit) -> bool,
    ) -> Option<String> {
        let snapshot = self.snapshot(battle);
        units(battle, &snapshot, eligible)
            .filter_map(|unit| {
                pointer_distance_squared(&snapshot, unit, at)
                    .map(|distance| (distance, unit.unit_id.as_str()))
            })
            .min_by(|left, right| left.0.total_cmp(&right.0).then_with(|| left.1.cmp(right.1)))
            .map(|(_, unit_id)| unit_id.to_owned())
    }
}

/// Control toggles, Shift adds, no modifier replaces. A click that hits nothing
/// clears the selection only without a modifier.
fn selection_request(
    unit_ids: Vec<String>,
    modifiers: PointerModifiers,
) -> Option<TacticalControlRequest> {
    let kind = if modifiers.control {
        "selectToggle"
    } else if modifiers.shift {
        "selectAdd"
    } else {
        "selectReplace"
    };
    if unit_ids.is_empty() {
        return (modifiers == PointerModifiers::default()).then(|| TacticalControlRequest {
            kind: "clearSelection".to_owned(),
            ..TacticalControlRequest::default()
        });
    }
    Some(TacticalControlRequest {
        kind: kind.to_owned(),
        unit_ids: Some(unit_ids),
        ..TacticalControlRequest::default()
    })
}

fn units<'a>(
    battle: &'a TacticalBattle,
    snapshot: &'a BattleRenderSnapshot,
    eligible: impl Fn(&TacticalUnit) -> bool + 'a,
) -> impl Iterator<Item = &'a RenderUnitInstance> {
    snapshot.units.iter().filter(move |rendered| {
        battle
            .units()
            .iter()
            .any(|unit| unit.id() == rendered.unit_id && eligible(unit))
    })
}

fn pointer_distance_squared(
    snapshot: &BattleRenderSnapshot,
    unit: &RenderUnitInstance,
    at: PointerPosition,
) -> Option<f64> {
    let project = |point| project_to_viewport(snapshot, point, at.width, at.height);
    let anchor_distance = at.distance_squared(project(unit.interaction_anchor_mm())?);

    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    let mut nearest_soldier_distance = f64::INFINITY;
    for soldier in unit.soldier_centers_mm.iter().copied().filter_map(project) {
        for axis in 0..2 {
            min[axis] = min[axis].min(soldier[axis]);
            max[axis] = max[axis].max(soldier[axis]);
        }
        nearest_soldier_distance = nearest_soldier_distance.min(at.distance_squared(soldier));
    }

    // Without a visible soldier the bounds are inverted and contain nothing.
    let inside_formation = [at.x, at.y].iter().enumerate().all(|(axis, value)| {
        (min[axis] - PICK_PADDING_PX..=max[axis] + PICK_PADDING_PX).contains(value)
    });
    if inside_formation {
        Some(nearest_soldier_distance.min(anchor_distance))
    } else {
        (anchor_distance <= PICK_FALLBACK_RADIUS_PX * PICK_FALLBACK_RADIUS_PX)
            .then_some(anchor_distance)
    }
}

#[cfg(test)]
mod tests {
    use medieval_core::{BattleSide, FlatBattlefield, Formation};

    use super::*;

    const PLAIN: PointerModifiers = PointerModifiers {
        shift: false,
        control: false,
    };
    const SHIFT: PointerModifiers = PointerModifiers {
        shift: true,
        control: false,
    };
    const CONTROL: PointerModifiers = PointerModifiers {
        shift: false,
        control: true,
    };
    const BOTH: PointerModifiers = PointerModifiers {
        shift: true,
        control: true,
    };

    fn battle() -> TacticalBattle {
        let unit = |id: &str, side, x_mm, y_mm| {
            TacticalUnit::new(
                id,
                side,
                80,
                BattlePoint::new(x_mm, y_mm),
                Formation::Line { files: 20 },
                1_000,
            )
        };
        TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit("attacker-a", BattleSide::Attacker, 30_000, 50_000),
                unit("attacker-b", BattleSide::Attacker, 45_000, 60_000),
                unit("defender", BattleSide::Defender, 70_000, 50_000),
            ],
        )
        .unwrap()
    }

    fn over_unit(
        battle: &TacticalBattle,
        controls: &TacticalControls,
        unit_id: &str,
    ) -> PointerPosition {
        let snapshot = controls.snapshot(battle);
        let unit = snapshot
            .units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .unwrap();
        let [x, y] =
            project_to_viewport(&snapshot, unit.interaction_anchor_mm(), 1_000.0, 1_000.0).unwrap();
        PointerPosition::new(x, y, 1_000.0, 1_000.0).unwrap()
    }

    fn over_ground(
        battle: &TacticalBattle,
        controls: &TacticalControls,
        point: BattlePoint,
    ) -> PointerPosition {
        let [x, y] = controls
            .camera
            .project_ground_point_on_terrain(
                battle.battlefield(),
                battle.terrain(),
                point,
                1_000.0,
                1_000.0,
            )
            .unwrap();
        PointerPosition::new(f64::from(x), f64::from(y), 1_000.0, 1_000.0).unwrap()
    }

    fn click(
        battle: &mut TacticalBattle,
        controls: &mut TacticalControls,
        at: PointerPosition,
        modifiers: PointerModifiers,
    ) -> Vec<String> {
        if let Some(request) = controls.primary_click(battle, at, modifiers) {
            controls.apply_request(battle, request).unwrap();
        }
        controls.selected_unit_ids().map(str::to_owned).collect()
    }

    #[test]
    fn shift_adds_control_toggles_and_only_a_plain_click_on_nothing_clears() {
        let mut battle = battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        let a = over_unit(&battle, &controls, "attacker-a");
        let b = over_unit(&battle, &controls, "attacker-b");
        let nothing = over_ground(&battle, &controls, BattlePoint::new(55_000, 20_000));
        for (at, modifiers, selected) in [
            (a, PLAIN, vec!["attacker-a"]),
            (b, SHIFT, vec!["attacker-a", "attacker-b"]),
            (b, SHIFT, vec!["attacker-a", "attacker-b"]),
            (b, CONTROL, vec!["attacker-a"]),
            (b, CONTROL, vec!["attacker-a", "attacker-b"]),
            (nothing, SHIFT, vec!["attacker-a", "attacker-b"]),
            (nothing, CONTROL, vec!["attacker-a", "attacker-b"]),
            (b, PLAIN, vec!["attacker-b"]),
            (nothing, PLAIN, vec![]),
        ] {
            assert_eq!(
                click(&mut battle, &mut controls, at, modifiers),
                selected,
                "{at:?} {modifiers:?}"
            );
        }
    }

    #[test]
    fn a_click_never_selects_an_enemy() {
        let mut battle = battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        let defender = over_unit(&battle, &controls, "defender");
        assert!(click(&mut battle, &mut controls, defender, PLAIN).is_empty());
    }

    #[test]
    fn a_right_click_engages_the_enemy_and_a_modifier_means_the_ground() {
        let mut battle = battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        let defender = over_unit(&battle, &controls, "defender");
        assert_eq!(controls.secondary_click(&battle, defender, PLAIN), None);

        let a = over_unit(&battle, &controls, "attacker-a");
        click(&mut battle, &mut controls, a, PLAIN);
        let request = controls.secondary_click(&battle, defender, PLAIN).unwrap();
        assert_eq!(request.kind, "engageSelected");
        assert_eq!(request.target_unit_id.as_deref(), Some("defender"));
        for (modifiers, kind) in [(SHIFT, "moveAndFaceSelected"), (CONTROL, "moveSelected")] {
            let request = controls
                .secondary_click(&battle, defender, modifiers)
                .unwrap();
            assert_eq!(request.kind, kind);
        }
    }

    #[test]
    fn ground_orders_follow_the_armed_attack_move_and_the_modifiers() {
        let mut battle = battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        let a = over_unit(&battle, &controls, "attacker-a");
        click(&mut battle, &mut controls, a, PLAIN);
        let point = BattlePoint::new(42_000, 38_000);
        for (modifiers, kind) in [
            (PLAIN, "moveSelected"),
            (SHIFT, "moveAndFaceSelected"),
            (CONTROL, "moveSelected"),
            (BOTH, "moveSelected"),
        ] {
            let at = over_ground(&battle, &controls, point);
            let request = controls.secondary_click(&battle, at, modifiers).unwrap();
            assert_eq!(
                (request.kind.as_str(), request.queued),
                (kind, Some(modifiers.control))
            );
            assert_eq!(
                (request.x_mm, request.y_mm),
                (Some(point.x_mm), Some(point.y_mm))
            );
        }
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "armAttackMove".to_owned(),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        assert_eq!(
            controls.ground_order(point, SHIFT).kind,
            "attackMoveSelected"
        );
    }
}
