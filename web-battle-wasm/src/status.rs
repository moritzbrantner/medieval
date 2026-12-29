//! The status the battle page receives as JSON after every call.

use medieval_core::{
    BattlePoint, BattleSide, BattlefieldLocation, DeploymentZone, Formation, MovementMode,
    SiegeObjectiveStatus, TacticalBattleState, TacticalGroundCover, TacticalTerrainCell,
    TacticalTerrainProfile, TacticalUnit, UnitKind,
};
use medieval_renderer::AtmosphereFixture;
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SandboxStatus {
    pub(crate) tick: u64,
    pub(crate) terrain_vertices: u32,
    pub(crate) soldiers: SoldiersStatus,
    pub(crate) battle_state: TacticalBattleState,
    pub(crate) paused: bool,
    pub(crate) speed_multiplier: f64,
    pub(crate) player_side: BattleSide,
    pub(crate) opponent_side: BattleSide,
    pub(crate) can_withdraw: bool,
    pub(crate) outcome: Option<&'static str>,
    pub(crate) selected_units: Vec<String>,
    pub(crate) control_groups: Vec<ControlGroupStatus>,
    pub(crate) attack_move_armed: bool,
    pub(crate) deployment_zones: [DeploymentZone; 2],
    pub(crate) battlefield_location: BattlefieldLocation,
    pub(crate) terrain_profile: TacticalTerrainProfile,
    /// Renderer-owned presentation profile; gameplay-neutral.
    pub(crate) atmosphere: AtmosphereFixture,
    /// Whether a scenario override replaces the battlefield default.
    pub(crate) atmosphere_overridden: bool,
    pub(crate) forest_cells: Vec<TacticalTerrainCell>,
    pub(crate) river_cells: Vec<TacticalTerrainCell>,
    pub(crate) river_crossing_cells: Vec<TacticalTerrainCell>,
    /// Presentation-only core road cells.
    pub(crate) road_cells: Vec<TacticalTerrainCell>,
    pub(crate) siege: Option<serde_json::Value>,
    /// Core `TacticalBattle::siege_objectives`, outer to inner; the HUD only
    /// renders it.
    pub(crate) siege_objectives: Option<Vec<SiegeObjectiveStatus>>,
    pub(crate) siege_capture_max_progress: u16,
    pub(crate) camera: CameraStatus,
    pub(crate) units: Vec<UnitStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ControlGroupStatus {
    pub(crate) group: u8,
    pub(crate) unit_ids: Vec<String>,
}

/// The order a unit is currently carrying out, derived from core unit state.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnitOrderStatus {
    pub(crate) kind: &'static str,
    pub(crate) target_unit_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SoldiersStatus {
    pub(crate) living: u32,
    pub(crate) mounted: u32,
    pub(crate) fallen: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CameraStatus {
    pub(crate) target_x_mm: f32,
    pub(crate) target_z_mm: f32,
    pub(crate) distance_mm: f32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewportPoint {
    pub(crate) x_px: f64,
    pub(crate) y_px: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnitStatus {
    pub(crate) id: String,
    /// The core `FormationFootprint` the deployment rule checks; the page
    /// never computes it.
    pub(crate) footprint: medieval_core::FormationFootprint,
    pub(crate) side: &'static str,
    pub(crate) soldiers: u16,
    pub(crate) unit_kind: Option<UnitKind>,
    pub(crate) source_army_id: Option<String>,
    pub(crate) combat_stats: Option<medieval_core::UnitStats>,
    pub(crate) ammunition: Option<u16>,
    pub(crate) facing: Option<medieval_core::Facing>,
    pub(crate) charge: Option<medieval_core::CavalryChargeState>,
    pub(crate) engagement_arc: Option<medieval_core::CombatArc>,
    pub(crate) morale: u16,
    pub(crate) fatigue: u16,
    pub(crate) formation: &'static str,
    pub(crate) formation_files: u16,
    pub(crate) attack_range_mm: u32,
    pub(crate) routed: bool,
    pub(crate) destroyed: bool,
    pub(crate) withdrawing: bool,
    pub(crate) escaped: bool,
    pub(crate) pursuit_casualties: u16,
    pub(crate) selected: bool,
    pub(crate) engagement_target: Option<String>,
    pub(crate) destination: Option<BattlePoint>,
    pub(crate) movement_mode: medieval_core::MovementMode,
    pub(crate) order: UnitOrderStatus,
    pub(crate) queued_movements: Vec<medieval_core::MovementWaypoint>,
    pub(crate) x_mm: u32,
    pub(crate) y_mm: u32,
    pub(crate) terrain_elevation_mm: u32,
    pub(crate) ground_cover: TacticalGroundCover,
    pub(crate) ranged_target_damage_factor_milli: u32,
    pub(crate) engagement_elevation_damage_factor_milli: Option<u32>,
}

pub(crate) fn unit_order_status(unit: &TacticalUnit) -> UnitOrderStatus {
    let kind = if unit.is_destroyed() {
        "destroyed"
    } else if unit.is_escaped() {
        "escaped"
    } else if unit.is_withdrawing() {
        "withdraw"
    } else if unit.is_routed() {
        "rout"
    } else if unit.engagement_target().is_some() {
        "engage"
    } else if unit.is_attacking_gate() {
        "attackGate"
    } else if unit.destination().is_some() {
        match unit.movement_mode() {
            MovementMode::AttackMove => "attackMove",
            MovementMode::March => "move",
        }
    } else {
        "hold"
    };
    UnitOrderStatus {
        kind,
        target_unit_id: (kind == "engage")
            .then(|| unit.engagement_target().map(str::to_owned))
            .flatten(),
    }
}

pub(crate) const fn side_name(side: BattleSide) -> &'static str {
    match side {
        BattleSide::Attacker => "player",
        BattleSide::Defender => "opponent",
    }
}

pub(crate) const fn formation_status(formation: Formation) -> (&'static str, u16) {
    match formation {
        Formation::Line { files } => ("line", files),
        Formation::Column { files } => ("column", files),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::muster::{SandboxArmySelection, sample_battle};
    use medieval_core::TacticalBattle;

    #[test]
    fn unit_orders_follow_core_unit_state() {
        let mut battle = sample_battle(
            SandboxArmySelection {
                levy: 0,
                spearmen: 1,
                archers: 0,
                knights: 0,
            },
            BattlefieldLocation::ForestClearing,
        )
        .unwrap();
        let order = |battle: &TacticalBattle| {
            unit_order_status(
                battle
                    .units()
                    .iter()
                    .find(|unit| unit.id() == "attacker-spears")
                    .unwrap(),
            )
        };
        assert_eq!(order(&battle).kind, "hold");
        battle.begin_battle().unwrap();
        battle
            .issue_move_order(medieval_core::MovementOrder {
                unit_id: "attacker-spears".to_owned(),
                destination: BattlePoint::new(30_000, 30_000),
            })
            .unwrap();
        assert_eq!(order(&battle).kind, "move");
        battle
            .issue_engagement_order("attacker-spears", "defender-spears")
            .unwrap();
        assert_eq!(
            order(&battle),
            UnitOrderStatus {
                kind: "engage",
                target_unit_id: Some("defender-spears".to_owned()),
            }
        );
    }
}
