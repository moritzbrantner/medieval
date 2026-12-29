use std::collections::BTreeSet;

use medieval_core::{
    BattlePoint, BattleSide, DeploymentZone, Facing, FactionPresentation, FlatBattlefield,
    Formation, RangedShot, SiegeArea, SiegeEngineKind, SiegeObjectiveStatus, SiegeProfile,
    TacticalBattle, TacticalBattleState, TacticalTerrain, TacticalTerrainCell, UnitKind,
};

use crate::{AtmospherePackage, AtmosphereProfile, Camera3d, terrain::Ground};

const SOLDIER_SPACING_MM: f32 = 900.0;
/// A horse's room along its way and beside the next one. Core gives horsemen the slots of men on
/// foot; they are drawn wider about the same middle.
const HORSE_SPACING_MM: [f32; 2] = [2_600.0, 1_250.0];
const SOLDIER_CENTER_Y_MM: f32 = 900.0;

#[derive(Clone, Debug, PartialEq)]
pub struct RenderViewState {
    pub camera: Camera3d,
    selected_units: BTreeSet<String>,
    order_preview_units: BTreeSet<String>,
    /// Scenario override of the battlefield's default atmosphere profile.
    atmosphere: Option<&'static AtmosphereProfile>,
    tick_share: f32,
}

impl RenderViewState {
    #[must_use]
    pub fn fit(battlefield: FlatBattlefield) -> Self {
        Self {
            camera: Camera3d::fit(battlefield),
            selected_units: BTreeSet::new(),
            order_preview_units: BTreeSet::new(),
            atmosphere: None,
            tick_share: 0.0,
        }
    }

    /// How much of the next tick has passed, for motion that is smoother than core's ticks.
    /// Presentation only: the battle stands at its last tick.
    #[must_use]
    pub const fn with_tick_share(mut self, share: f32) -> Self {
        self.tick_share = share.clamp(0.0, 1.0);
        self
    }

    /// Presents `profile` instead of the battlefield location's default.
    /// Presentation only: the battle is unaffected.
    #[must_use]
    pub const fn with_atmosphere(mut self, profile: &'static AtmosphereProfile) -> Self {
        self.atmosphere = Some(profile);
        self
    }

    #[must_use]
    pub fn with_selected(mut self, unit_id: impl Into<String>) -> Self {
        self.selected_units.insert(unit_id.into());
        self
    }

    #[must_use]
    pub fn with_order_preview(mut self, unit_id: impl Into<String>) -> Self {
        self.order_preview_units.insert(unit_id.into());
        self
    }

    #[must_use]
    pub fn is_selected(&self, unit_id: &str) -> bool {
        self.selected_units.contains(unit_id)
    }

    #[must_use]
    pub fn has_order_preview(&self, unit_id: &str) -> bool {
        self.order_preview_units.contains(unit_id)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RenderSiegeArea {
    pub min_x_mm: u32,
    pub max_x_mm: u32,
    pub min_y_mm: u32,
    pub max_y_mm: u32,
}

impl RenderSiegeArea {
    #[must_use]
    pub const fn center(self) -> BattlePoint {
        BattlePoint::new(
            self.min_x_mm + (self.max_x_mm - self.min_x_mm) / 2,
            self.min_y_mm + (self.max_y_mm - self.min_y_mm) / 2,
        )
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RenderSiegeTower {
    pub center: BattlePoint,
    pub radius_mm: u32,
    /// Copied from core `SiegeTowerActivity::staffed`; presentation never
    /// decides tower targets or casualties.
    pub active: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RenderSiegeCapture {
    pub center: BattlePoint,
    pub radius_mm: u32,
    pub progress: u16,
    pub capturing_side: Option<BattleSide>,
    pub captured_by: Option<BattleSide>,
    /// Copied from core `SiegeObjectiveStatus::unlocked`.
    pub unlocked: bool,
}

impl From<SiegeObjectiveStatus> for RenderSiegeCapture {
    fn from(objective: SiegeObjectiveStatus) -> Self {
        Self {
            center: objective.center,
            radius_mm: objective.radius_mm,
            progress: objective.progress,
            capturing_side: objective.capturing_side,
            captured_by: objective.captured_by,
            unlocked: objective.unlocked,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderSiegeSnapshot {
    pub wall_segments: [RenderSiegeArea; 2],
    pub gate: RenderSiegeArea,
    pub gate_traversable: bool,
    /// Core gate integrity out of [`medieval_core::SIEGE_GATE_MAX_INTEGRITY`]
    /// and whether the gate is destroyed; siege VFX only project them.
    pub gate_integrity: u16,
    pub gate_destroyed: bool,
    /// Core's palisade profile: walls of timber instead of stone.
    pub palisade: bool,
    /// Where core has a scaling ladder open the wall.
    pub ladders: Vec<RenderSiegeArea>,
    pub towers: [RenderSiegeTower; 4],
    /// The active objective (core `SiegeBattleState::active_objective`):
    /// the single capture point of a one-objective profile.
    pub capture: RenderSiegeCapture,
    /// Every core objective in core order (outer to inner), copied from
    /// `TacticalBattle::siege_objectives`; presentation never decides
    /// capture, unlocking or victory.
    pub objectives: RenderSiegeObjectives,
}

/// The ordered siege objectives of a render snapshot, copied from core
/// `TacticalBattle::siege_objectives` (outer to inner). Read-only: iterate or
/// index it; presentation never adds, removes or reorders objectives.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderSiegeObjectives(Vec<RenderSiegeCapture>);

impl RenderSiegeObjectives {
    /// The objectives in core order.
    pub fn iter(&self) -> std::slice::Iter<'_, RenderSiegeCapture> {
        self.0.iter()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<RenderSiegeCapture> for RenderSiegeObjectives {
    fn from_iter<I: IntoIterator<Item = RenderSiegeCapture>>(objectives: I) -> Self {
        Self(objectives.into_iter().collect())
    }
}

impl std::ops::Index<usize> for RenderSiegeObjectives {
    type Output = RenderSiegeCapture;

    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

impl<'a> IntoIterator for &'a RenderSiegeObjectives {
    type Item = &'a RenderSiegeCapture;
    type IntoIter = std::slice::Iter<'a, RenderSiegeCapture>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// One siege engine, copied from core `SiegeEngineStatus` in core order.
/// Presentation never decides range, reload, ammunition or damage; shot
/// trajectories and effects are decoration keyed on `last_shot_tick`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RenderSiegeEngine {
    pub kind: SiegeEngineKind,
    pub position: BattlePoint,
    pub ammunition: Option<u16>,
    pub last_shot_tick: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderUnitInstance {
    pub unit_id: String,
    pub side: BattleSide,
    pub unit_kind: Option<UnitKind>,
    pub combat_stats: Option<medieval_core::UnitStats>,
    pub ammunition: Option<u16>,
    pub facing: Option<medieval_core::Facing>,
    pub position: BattlePoint,
    /// Core movement destination; presentation reads it only to pick a gait.
    pub destination: Option<BattlePoint>,
    pub speed_mm_per_tick: u32,
    pub charge_state: Option<medieval_core::CavalryChargeState>,
    pub formation: Formation,
    pub soldiers: u16,
    pub frontage_slots: u16,
    pub morale: u16,
    pub fatigue: u16,
    pub routed: bool,
    pub selected: bool,
    pub order_preview: bool,
    pub terrain_elevation_mm: f32,
    /// Renderer world-space centers: ground X → world X, elevation → world Y,
    /// ground Y → world Z.
    pub soldier_centers_mm: Vec<[f32; 3]>,
    /// Core engagement target and attack range; presentation reads them only
    /// to pick a combat stance or the approach gait.
    pub engagement_target: Option<String>,
    pub attack_range_mm: u32,
}

impl RenderUnitInstance {
    #[must_use]
    pub fn interaction_anchor_mm(&self) -> [f32; 3] {
        [
            self.position.x_mm as f32,
            self.terrain_elevation_mm + SOLDIER_CENTER_Y_MM,
            self.position.y_mm as f32,
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BattleRenderSnapshot {
    pub tick: u64,
    /// Share of the next tick that has passed; only effects and motion read it.
    pub tick_share: f32,
    pub battle_state: TacticalBattleState,
    pub battlefield: FlatBattlefield,
    pub deployment_zones: [DeploymentZone; 2],
    pub terrain: TacticalTerrain,
    pub forest_cells: Vec<TacticalTerrainCell>,
    pub river_cells: Vec<TacticalTerrainCell>,
    pub river_crossing_cells: Vec<TacticalTerrainCell>,
    /// Presentation-only core road cells; never consulted for legality.
    pub road_cells: Vec<TacticalTerrainCell>,
    pub siege: Option<RenderSiegeSnapshot>,
    /// Siege engines in core order; empty outside a siege or without engines.
    pub siege_engines: Vec<RenderSiegeEngine>,
    /// Volleys and catapult stones of the latest core combat pulse. Battle
    /// VFX animate them; they never decide hits, casualties or damage.
    pub ranged_shots: Vec<RangedShot>,
    /// Attacker then defender faction presentation IDs from the core faction
    /// definitions; `None` outside a campaign battle or for a faction without
    /// presentation. Display only: the renderer never infers allegiance from it.
    pub side_presentation: [Option<FactionPresentation>; 2],
    pub camera: Camera3d,
    /// Renderer-owned lighting, sky, fog and precipitation presentation.
    /// Never read by core rules.
    pub atmosphere: &'static AtmosphereProfile,
    pub units: Vec<RenderUnitInstance>,
}

impl BattleRenderSnapshot {
    /// Captures authoritative battle state into renderer-owned world space.
    /// No pixel, clip-space, or platform-specific input data is stored here.
    #[must_use]
    pub fn capture(battle: &TacticalBattle, view: &RenderViewState) -> Self {
        let battlefield = battle.battlefield();
        let terrain = battle.terrain();
        let ground = Ground::new(terrain, battlefield);
        let units = battle
            .units()
            .iter()
            .filter(|unit| !unit.is_destroyed() && !unit.is_escaped())
            .map(|unit| {
                let terrain_elevation_mm =
                    ground.at(unit.position().x_mm as f32, unit.position().y_mm as f32);
                RenderUnitInstance {
                    unit_id: unit.id().to_owned(),
                    side: unit.side(),
                    unit_kind: unit.unit_kind(),
                    combat_stats: unit.stats(),
                    ammunition: unit.ammunition(),
                    facing: unit.facing(),
                    position: unit.position(),
                    destination: unit.destination(),
                    speed_mm_per_tick: unit.speed_mm_per_tick(),
                    charge_state: unit.charge_state(),
                    formation: unit.formation(),
                    soldiers: unit.soldiers(),
                    frontage_slots: unit.frontage_slots(),
                    morale: unit.morale(),
                    fatigue: unit.fatigue(),
                    routed: unit.is_routed(),
                    selected: view.is_selected(unit.id()),
                    order_preview: view.has_order_preview(unit.id()),
                    terrain_elevation_mm,
                    soldier_centers_mm: soldier_centers(
                        &ground,
                        unit.position(),
                        unit.soldiers(),
                        unit.frontage_slots(),
                        horses_along(unit.unit_kind(), unit.facing()),
                    ),
                    engagement_target: unit.engagement_target().map(str::to_owned),
                    attack_range_mm: unit.attack_range_mm(),
                }
            })
            .collect();
        let siege = battle.siege_snapshot().map(|siege| RenderSiegeSnapshot {
            wall_segments: siege.layout.wall_segments.map(render_area),
            gate: render_area(siege.layout.gate),
            gate_traversable: siege.gate_state.is_traversable(),
            gate_integrity: siege.gate_integrity,
            gate_destroyed: siege.gate_integrity == 0,
            palisade: siege.profile == SiegeProfile::PalisadeV1,
            ladders: battle
                .siege_ladders()
                .unwrap_or_default()
                .into_iter()
                .map(|ladder| render_area(ladder.area))
                .collect(),
            towers: {
                let activity = battle.siege_tower_activity().unwrap_or_default();
                std::array::from_fn(|index| {
                    let tower = siege.layout.towers[index];
                    RenderSiegeTower {
                        center: tower.center,
                        radius_mm: tower.radius_mm,
                        active: activity.get(index).is_some_and(|tower| tower.staffed),
                    }
                })
            },
            capture: RenderSiegeCapture::from(siege.active_objective()),
            objectives: battle
                .siege_objectives()
                .unwrap_or_default()
                .into_iter()
                .map(RenderSiegeCapture::from)
                .collect(),
        });
        let siege_engines = battle
            .siege_engines()
            .unwrap_or_default()
            .into_iter()
            .map(|engine| RenderSiegeEngine {
                kind: engine.kind,
                position: engine.position,
                ammunition: engine.ammunition,
                last_shot_tick: engine.last_shot_tick,
            })
            .collect();
        Self {
            tick: battle.tick(),
            tick_share: view.tick_share,
            battle_state: battle.state(),
            battlefield,
            deployment_zones: battle.deployment_zones(),
            terrain,
            forest_cells: battle.terrain().forest_cells().to_vec(),
            river_cells: battle.terrain().river_cells().to_vec(),
            river_crossing_cells: battle.terrain().river_crossing_cells().to_vec(),
            road_cells: battle.terrain().road_cells().to_vec(),
            siege,
            siege_engines,
            ranged_shots: battle.ranged_shots().to_vec(),
            side_presentation: [BattleSide::Attacker, BattleSide::Defender].map(|side| {
                battle
                    .side_faction_id(side)
                    .and_then(medieval_core::faction_presentation)
                    .cloned()
            }),
            camera: view.camera,
            atmosphere: view
                .atmosphere
                .unwrap_or_else(|| AtmospherePackage::packaged().default_for(terrain.location())),
            units,
        }
    }

    /// Projects core battle truth into the world-space render domain. This is
    /// intentionally a synonym for `capture`; screen projection remains on
    /// `Camera3d` and the GPU pipeline.
    #[must_use]
    pub fn project(battle: &TacticalBattle, view: &RenderViewState) -> Self {
        Self::capture(battle, view)
    }
}

const fn render_area(area: SiegeArea) -> RenderSiegeArea {
    RenderSiegeArea {
        min_x_mm: area.min_x_mm,
        max_x_mm: area.max_x_mm,
        min_y_mm: area.min_y_mm,
        max_y_mm: area.max_y_mm,
    }
}

/// Which way a formation's horses stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HorsesAlong {
    X,
    Depth,
}

fn horses_along(kind: Option<UnitKind>, facing: Option<Facing>) -> Option<HorsesAlong> {
    (kind == Some(UnitKind::Knights)).then(|| match facing.map(Facing::direction) {
        Some([x, y]) if y.abs() > x.abs() => HorsesAlong::Depth,
        _ => HorsesAlong::X,
    })
}

fn soldier_centers(
    ground: &Ground,
    position: BattlePoint,
    soldiers: u16,
    frontage_slots: u16,
    horses: Option<HorsesAlong>,
) -> Vec<[f32; 3]> {
    let count = usize::from(soldiers);
    let mut frontage = usize::from(frontage_slots.max(1).min(soldiers.max(1)));
    let mut spacing = [SOLDIER_SPACING_MM; 2];
    if let Some(along) = horses {
        let [long, wide] = HORSE_SPACING_MM;
        spacing = match along {
            HorsesAlong::X => [long, wide],
            HorsesAlong::Depth => [wide, long],
        };
        // As wide for its depth as core's formation.
        let shape = frontage as f32 / count.div_ceil(frontage).max(1) as f32;
        let files = (count as f32 * shape * spacing[1] / spacing[0]).sqrt();
        frontage = (files.round() as usize).clamp(1, count.max(1));
    }
    let ranks = count.div_ceil(frontage).max(1);
    let center_file = (frontage.saturating_sub(1)) as f32 / 2.0;
    let center_rank = (ranks.saturating_sub(1)) as f32 / 2.0;
    (0..count)
        .map(|index| {
            let file = index % frontage;
            let rank = index / frontage;
            let x = position.x_mm as f32 + (file as f32 - center_file) * spacing[0];
            let z = position.y_mm as f32 + (rank as f32 - center_rank) * spacing[1];
            [x, ground.at(x, z) + SOLDIER_CENTER_Y_MM, z]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use medieval_core::TacticalUnit;

    fn battle() -> TacticalBattle {
        TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                80,
                BattlePoint::new(50_000, 50_000),
                Formation::Line { files: 20 },
                1_000,
            )],
        )
        .unwrap()
    }

    #[test]
    fn capture_is_world_space_and_deterministic() {
        let battle = battle();
        let view = RenderViewState::fit(battle.battlefield()).with_selected("attacker");
        let first = BattleRenderSnapshot::capture(&battle, &view);
        let second = BattleRenderSnapshot::capture(&battle, &view);
        assert_eq!(first, second);
        assert_eq!(first, BattleRenderSnapshot::project(&battle, &view));
        assert_eq!(first.deployment_zones, battle.deployment_zones());
        assert_eq!(first.terrain, battle.terrain());
        assert_eq!(first.forest_cells, battle.terrain().forest_cells().to_vec());
        assert_eq!(first.river_cells, battle.terrain().river_cells().to_vec());
        assert_eq!(
            first.river_crossing_cells,
            battle.terrain().river_crossing_cells().to_vec()
        );
        assert_eq!(first.road_cells, battle.terrain().road_cells().to_vec());
        assert!(first.siege.is_none());
        assert_eq!(first.units[0].soldier_centers_mm.len(), 80);
        assert!(
            first.units[0]
                .soldier_centers_mm
                .iter()
                .flat_map(|center| center.iter())
                .all(|value| value.is_finite())
        );
        assert!(first.units[0].terrain_elevation_mm > 0.0);
        assert_eq!(
            first.units[0].interaction_anchor_mm(),
            [
                50_000.0,
                first.units[0].terrain_elevation_mm + SOLDIER_CENTER_Y_MM,
                50_000.0,
            ]
        );
        assert!(first.units[0].selected);
    }

    #[test]
    fn siege_projection_comes_only_from_core_snapshot() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let mut battle = TacticalBattle::deploy_siege(
            battlefield,
            vec![
                TacticalUnit::new(
                    "attacker",
                    BattleSide::Attacker,
                    20,
                    BattlePoint::new(20_000, 50_000),
                    Formation::Line { files: 10 },
                    1_000,
                ),
                TacticalUnit::new(
                    "defender",
                    BattleSide::Defender,
                    20,
                    BattlePoint::new(80_000, 50_000),
                    Formation::Line { files: 10 },
                    1_000,
                ),
            ],
        )
        .unwrap();
        let view = RenderViewState::fit(battlefield);
        let closed = BattleRenderSnapshot::capture(&battle, &view)
            .siege
            .expect("siege battle projects siege state");
        assert_eq!(closed.wall_segments.len(), 2);
        assert_eq!(
            closed.gate,
            RenderSiegeArea {
                min_x_mm: 49_000,
                max_x_mm: 51_000,
                min_y_mm: 45_000,
                max_y_mm: 55_000,
            }
        );
        assert_eq!(closed.towers.len(), 4);
        assert_eq!(closed.capture.center, BattlePoint::new(80_000, 50_000));
        assert_eq!(closed.capture.progress, 0);
        assert!(!closed.gate_traversable);

        battle.open_siege_gate().unwrap();
        let open = BattleRenderSnapshot::capture(&battle, &view)
            .siege
            .expect("open siege still projects state");
        assert!(open.gate_traversable);
        assert_eq!(open.wall_segments, closed.wall_segments);
        assert_eq!(open.towers, closed.towers);
    }

    #[test]
    fn camera_changes_do_not_rewrite_world_geometry() {
        let battle = battle();
        let fit = RenderViewState::fit(battle.battlefield());
        let mut moved = fit.clone();
        moved.camera.pan_ground(battle.battlefield(), 5_000.0, 0.0);
        moved.camera.dolly(battle.battlefield(), 2.0);
        assert_eq!(
            BattleRenderSnapshot::capture(&battle, &fit).units[0].soldier_centers_mm,
            BattleRenderSnapshot::capture(&battle, &moved).units[0].soldier_centers_mm
        );
    }

    #[test]
    fn soldier_centers_follow_the_terrain_surface() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let terrain = TacticalTerrain::battlefield_foundation();
        let centers = soldier_centers(
            &Ground::new(terrain, battlefield),
            BattlePoint::new(50_000, 50_000),
            1,
            1,
            None,
        );
        assert_eq!(centers.len(), 1);
        assert_eq!(
            centers[0][1],
            Ground::new(terrain, battlefield).at(50_000.0, 50_000.0) + SOLDIER_CENTER_Y_MM
        );
    }
}
