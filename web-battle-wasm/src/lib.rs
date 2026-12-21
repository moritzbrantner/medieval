use std::{cell::RefCell, cmp::Ordering, collections::BTreeSet};

use medieval_core::{
    BattlePoint, BattleSide, BattlefieldLocation, DeploymentZone, FlatBattlefield, Formation,
    MovementMode, SIEGE_CAPTURE_MAX_PROGRESS, SiegeObjectiveStatus, TACTICAL_TICKS_PER_SECOND,
    TacticalBattle, TacticalBattleState, TacticalGroundCover, TacticalTerrainCell,
    TacticalTerrainProfile, TacticalUnit, UnitKind,
};
use medieval_renderer::{
    AtmosphereFixture, AtmospherePackage, AtmosphereProfile, AudioBudget, BattleAudioFrame,
    BattleRenderSnapshot, GpuBattleRenderer,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::HtmlCanvasElement;

mod controls;
use controls::{TacticalControlRequest, TacticalControls};

const MAX_FRAME_DELTA_MS: f64 = 250.0;
/// Tick budget per frame at 1×; the scheduler scales it with the simulation
/// speed so a fast speed is not silently capped back towards 1×.
const MAX_TICKS_PER_FRAME: u32 = 5;
const PLAYER_SIDE: BattleSide = BattleSide::Attacker;
const OPPONENT_SIDE: BattleSide = BattleSide::Defender;
const OPPONENT_REPLAN_TICKS: u64 = TACTICAL_TICKS_PER_SECOND as u64;
const PICK_PADDING_PX: f64 = 14.0;
const PICK_FALLBACK_RADIUS_PX: f64 = 44.0;
const ARCHER_RANGE_MM: u32 = 25_000;
const CAMERA_PAN_MM: f32 = 5_000.0;
const SANDBOX_ARMY_BUDGET: u32 = 1_500;
const MAX_SANDBOX_BATTALIONS: u32 = 12;
/// Sandbox player rows: anchors on one line, each footprint fully inside the
/// attacker zone (the widest battalion, 30 levy files, spans 1–31 m), the
/// first footprint starting 8 m from the near edge and a 3 m gap between
/// neighbouring footprints, so every legal muster opens legally deployed.
const PLAYER_DEPLOYMENT_X_MM: u32 = 16_000;
const PLAYER_DEPLOYMENT_FIRST_EDGE_MM: i64 = 8_000;
const PLAYER_DEPLOYMENT_ROW_GAP_MM: i64 = 3_000;
const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.055,
    g: 0.047,
    b: 0.035,
    a: 1.0,
};

thread_local! {
    static SANDBOX: RefCell<Option<BrowserSandbox>> = const { RefCell::new(None) };
}

/// Documented single-player simulation speeds. Speed (like pause) only changes
/// how many fixed ticks the frame scheduler runs for a span of wall time; every
/// tick still runs the same core rules, so simulation truth at a tick is the
/// same at every speed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SimulationSpeed {
    Half,
    #[default]
    Normal,
    Double,
    Quadruple,
}

impl SimulationSpeed {
    const ALL: [Self; 4] = [Self::Half, Self::Normal, Self::Double, Self::Quadruple];

    const fn multiplier(self) -> f64 {
        match self {
            Self::Half => 0.5,
            Self::Normal => 1.0,
            Self::Double => 2.0,
            Self::Quadruple => 4.0,
        }
    }

    fn from_multiplier(multiplier: f64) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|speed| speed.multiplier() == multiplier)
            .ok_or_else(|| format!("unsupported simulation speed {multiplier}; use 0.5, 1, 2 or 4"))
    }

    /// Ticks the scheduler may run in one frame at this speed.
    fn max_ticks_per_frame(self) -> u32 {
        (f64::from(MAX_TICKS_PER_FRAME) * self.multiplier()).ceil() as u32
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SandboxArmySelection {
    levy: u16,
    spearmen: u16,
    archers: u16,
    knights: u16,
}

impl SandboxArmySelection {
    fn entries(self) -> [(UnitKind, u16); 4] {
        [
            (UnitKind::Levy, self.levy),
            (UnitKind::Spearmen, self.spearmen),
            (UnitKind::Archers, self.archers),
            (UnitKind::Knights, self.knights),
        ]
    }

    fn battalion_count(self) -> u32 {
        self.entries()
            .into_iter()
            .map(|(_, count)| u32::from(count))
            .sum()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArmySetupUnit {
    unit: UnitKind,
    label: &'static str,
    cost: u32,
    selected: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArmySetupQuote {
    budget: u32,
    spent: u32,
    remaining: u32,
    battalions: u32,
    max_battalions: u32,
    can_start: bool,
    reason: Option<&'static str>,
    units: Vec<ArmySetupUnit>,
}

fn army_setup_quote(selection: SandboxArmySelection) -> ArmySetupQuote {
    let battalions = selection.battalion_count();
    let mut spent = 0_u32;
    let mut units = Vec::with_capacity(4);
    for (unit, selected) in selection.entries() {
        let cost = unit.recruitment_cost();
        spent = spent.saturating_add(cost.saturating_mul(u32::from(selected)));
        units.push(ArmySetupUnit {
            unit,
            label: unit.label(),
            cost,
            selected,
        });
    }
    let reason = if battalions == 0 {
        Some("Choose at least one battalion.")
    } else if battalions > MAX_SANDBOX_BATTALIONS {
        Some("The field command can coordinate at most 12 battalions.")
    } else if spent > SANDBOX_ARMY_BUDGET {
        Some("This army exceeds the available muster budget.")
    } else {
        None
    };
    ArmySetupQuote {
        budget: SANDBOX_ARMY_BUDGET,
        spent,
        remaining: SANDBOX_ARMY_BUDGET.saturating_sub(spent),
        battalions,
        max_battalions: MAX_SANDBOX_BATTALIONS,
        can_start: reason.is_none(),
        reason,
        units,
    }
}

fn validate_army_selection(selection: SandboxArmySelection) -> Result<(), String> {
    let quote = army_setup_quote(selection);
    if quote.can_start {
        Ok(())
    } else {
        Err(quote
            .reason
            .unwrap_or("the selected army is not valid")
            .to_owned())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SandboxStatus {
    tick: u64,
    terrain_vertices: u32,
    cavalry: CavalryStatus,
    battle_state: TacticalBattleState,
    paused: bool,
    speed_multiplier: f64,
    player_side: BattleSide,
    opponent_side: BattleSide,
    can_withdraw: bool,
    outcome: Option<&'static str>,
    selected_units: Vec<String>,
    control_groups: Vec<ControlGroupStatus>,
    attack_move_armed: bool,
    deployment_zones: [DeploymentZone; 2],
    battlefield_location: BattlefieldLocation,
    terrain_profile: TacticalTerrainProfile,
    /// Renderer-owned presentation profile; gameplay-neutral.
    atmosphere: AtmosphereFixture,
    /// Whether a scenario override replaces the battlefield default.
    atmosphere_overridden: bool,
    forest_cells: Vec<TacticalTerrainCell>,
    river_cells: Vec<TacticalTerrainCell>,
    river_crossing_cells: Vec<TacticalTerrainCell>,
    /// Presentation-only core road cells.
    road_cells: Vec<TacticalTerrainCell>,
    siege: Option<serde_json::Value>,
    /// Core `TacticalBattle::siege_objectives`, outer to inner; the HUD only
    /// renders it.
    siege_objectives: Option<Vec<SiegeObjectiveStatus>>,
    siege_capture_max_progress: u16,
    camera: CameraStatus,
    units: Vec<UnitStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ControlGroupStatus {
    group: u8,
    unit_ids: Vec<String>,
}

/// The order a unit is currently carrying out, derived from core unit state.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitOrderStatus {
    kind: &'static str,
    target_unit_id: Option<String>,
}

fn unit_order_status(unit: &TacticalUnit) -> UnitOrderStatus {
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CavalryStatus {
    package: &'static str,
    instances: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CameraStatus {
    target_x_mm: f32,
    target_z_mm: f32,
    distance_mm: f32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewportPoint {
    x_px: f64,
    y_px: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitStatus {
    id: String,
    /// The core `FormationFootprint` the deployment rule checks; the page
    /// never computes it.
    footprint: medieval_core::FormationFootprint,
    side: &'static str,
    soldiers: u16,
    unit_kind: Option<UnitKind>,
    source_army_id: Option<String>,
    combat_stats: Option<medieval_core::UnitStats>,
    ammunition: Option<u16>,
    facing: Option<medieval_core::Facing>,
    charge: Option<medieval_core::CavalryChargeState>,
    engagement_arc: Option<medieval_core::CombatArc>,
    morale: u16,
    fatigue: u16,
    formation: &'static str,
    formation_files: u16,
    attack_range_mm: u32,
    routed: bool,
    destroyed: bool,
    withdrawing: bool,
    escaped: bool,
    pursuit_casualties: u16,
    selected: bool,
    engagement_target: Option<String>,
    destination: Option<BattlePoint>,
    movement_mode: medieval_core::MovementMode,
    order: UnitOrderStatus,
    queued_movements: Vec<medieval_core::MovementWaypoint>,
    x_mm: u32,
    y_mm: u32,
    terrain_elevation_mm: u32,
    ground_cover: TacticalGroundCover,
    ranged_target_damage_factor_milli: u32,
    engagement_elevation_damage_factor_milli: Option<u32>,
}

struct PointerModifiers {
    shift: bool,
    control: bool,
}

struct BrowserSandbox {
    canvas: HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: GpuBattleRenderer,
    battle: TacticalBattle,
    controls: TacticalControls,
    last_frame_ms: Option<f64>,
    tick_accumulator: f64,
    last_opponent_plan_tick: u64,
    paused: bool,
    speed: SimulationSpeed,
    initial_army: SandboxArmySelection,
    initial_campaign_seed: Option<medieval_core::TacticalBattleSeed>,
    /// Scenario atmosphere override; `None` presents the battlefield default.
    atmosphere_override: Option<&'static AtmosphereProfile>,
}

impl BrowserSandbox {
    async fn new(
        canvas: HtmlCanvasElement,
        initial_army: SandboxArmySelection,
        location: BattlefieldLocation,
        campaign_seed: Option<medieval_core::TacticalBattleSeed>,
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let surface: wgpu::Surface<'static> = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
            .map_err(|error| format!("could not create WebGPU canvas surface: {error}"))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|error| format!("could not select a WebGPU adapter: {error}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Medieval browser tactical device"),
                ..Default::default()
            })
            .await
            .map_err(|error| format!("could not create the WebGPU device: {error}"))?;
        let width = canvas.width().max(1);
        let height = canvas.height().max(1);
        let config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| {
                "selected WebGPU adapter cannot present to the battle canvas".to_owned()
            })?;
        surface.configure(&device, &config);

        let mut battle = match &campaign_seed {
            Some(seed) => TacticalBattle::from_campaign_seed(
                FlatBattlefield::new(120_000, 80_000),
                seed.clone(),
            )
            .and_then(TacticalBattle::into_deployment)
            .map_err(|error| error.to_string())?,
            None => sample_battle(initial_army, location)?,
        };
        drive_opponent(&mut battle)?;
        let controls = TacticalControls::new(&battle, PLAYER_SIDE);
        let snapshot = BattleRenderSnapshot::capture(&battle, &controls.render_view(&battle));
        let mut renderer = GpuBattleRenderer::new(&device, config.format);
        renderer.upload_snapshot(&device, &queue, &snapshot);
        let mut sandbox = Self {
            canvas,
            surface,
            device,
            queue,
            config,
            renderer,
            battle,
            controls,
            last_frame_ms: None,
            tick_accumulator: 0.0,
            last_opponent_plan_tick: 0,
            paused: false,
            speed: SimulationSpeed::default(),
            initial_army,
            initial_campaign_seed: campaign_seed,
            atmosphere_override: None,
        };
        sandbox.render()?;
        Ok(sandbox)
    }

    fn reset(&mut self) -> Result<(), String> {
        self.reset_at_location(self.battle.terrain().location())
    }

    fn reset_at_location(&mut self, location: BattlefieldLocation) -> Result<(), String> {
        if self.initial_campaign_seed.is_some() {
            return Err("campaign battles cannot reset or change their battlefield".to_owned());
        }
        let mut battle = sample_battle(self.initial_army, location)?;
        drive_opponent(&mut battle)?;
        self.controls = TacticalControls::new(&battle, PLAYER_SIDE);
        self.battle = battle;
        self.last_frame_ms = None;
        self.tick_accumulator = 0.0;
        self.last_opponent_plan_tick = 0;
        self.paused = false;
        self.render()
    }

    fn frame(&mut self, timestamp_ms: f64) -> Result<(), String> {
        if !timestamp_ms.is_finite() {
            return Err("animation timestamp must be finite".to_owned());
        }
        let previous = self.last_frame_ms.replace(timestamp_ms);
        if self.battle.state() == TacticalBattleState::Deployment {
            // The core runs no tick before the start; wall time spent
            // deploying is not owed to the simulation afterwards.
            self.tick_accumulator = 0.0;
        } else if !self.paused
            && let Some(previous) = previous
        {
            let elapsed_ms = (timestamp_ms - previous).clamp(0.0, MAX_FRAME_DELTA_MS);
            self.tick_accumulator += elapsed_ms * f64::from(TACTICAL_TICKS_PER_SECOND) / 1_000.0
                * self.speed.multiplier();
            let scheduled_ticks =
                (self.tick_accumulator.floor() as u32).min(self.speed.max_ticks_per_frame());
            if scheduled_ticks > 0 {
                self.tick_accumulator -= f64::from(scheduled_ticks);
                run_ticks(
                    &mut self.battle,
                    &mut self.last_opponent_plan_tick,
                    scheduled_ticks,
                )?;
                if self.outcome().is_some() {
                    self.paused = true;
                }
            }
        }
        self.render()
    }

    fn apply_control(&mut self, request: TacticalControlRequest) -> Result<(), String> {
        let deploying = self.battle.state() == TacticalBattleState::Deployment;
        self.controls
            .apply_request(&mut self.battle, request)
            .map_err(|error| error.to_string())?;
        if deploying && self.battle.state() == TacticalBattleState::Running {
            // Start battle: the opponent plans its first orders on the
            // deployed tick-0 layout, and the 1x schedule starts fresh.
            drive_opponent(&mut self.battle)?;
            self.last_opponent_plan_tick = self.battle.tick();
            self.tick_accumulator = 0.0;
            self.last_frame_ms = None;
        }
        self.render()
    }

    fn pointer(
        &mut self,
        button: u16,
        x_px: f64,
        y_px: f64,
        width_px: f64,
        height_px: f64,
        modifiers: PointerModifiers,
    ) -> Result<(), String> {
        let PointerModifiers { shift, control } = modifiers;
        validate_viewport(x_px, y_px, width_px, height_px)?;
        let mut snapshot = self.snapshot();
        let selected = snapshot.units.iter().any(|unit| unit.selected);
        let pick_side = if button == 2 {
            BattleSide::Defender
        } else {
            BattleSide::Attacker
        };
        snapshot.units.retain(|rendered| {
            self.battle.units().iter().any(|unit| {
                unit.id() == rendered.unit_id
                    && unit.side() == pick_side
                    && unit.can_receive_orders()
            })
        });
        let picked = pick_unit(&snapshot, x_px, y_px, width_px, height_px);
        match button {
            0 => {
                let selectable = picked.as_deref().and_then(|unit_id| {
                    self.battle.units().iter().find(|unit| {
                        unit.id() == unit_id
                            && unit.side() == BattleSide::Attacker
                            && unit.can_receive_orders()
                    })
                });
                let request = if let Some(unit) = selectable {
                    TacticalControlRequest {
                        kind: if shift {
                            "selectToggle"
                        } else {
                            "selectReplace"
                        }
                        .to_owned(),
                        unit_ids: Some(vec![unit.id().to_owned()]),
                        ..TacticalControlRequest::default()
                    }
                } else {
                    TacticalControlRequest {
                        kind: "clearSelection".to_owned(),
                        ..TacticalControlRequest::default()
                    }
                };
                self.apply_control(request)?;
            }
            2 if selected => {
                let enemy = picked
                    .as_deref()
                    .filter(|_| !shift && !control && !self.controls.attack_move_armed())
                    .and_then(|unit_id| {
                        self.battle.units().iter().find(|unit| {
                            unit.id() == unit_id
                                && unit.side() == BattleSide::Defender
                                && unit.can_receive_orders()
                        })
                    });
                let request = if let Some(unit) = enemy {
                    TacticalControlRequest {
                        kind: "engageSelected".to_owned(),
                        target_unit_id: Some(unit.id().to_owned()),
                        ..TacticalControlRequest::default()
                    }
                } else if let Some(point) =
                    battlefield_point(&snapshot, x_px, y_px, width_px, height_px)
                {
                    TacticalControlRequest {
                        kind: if self.controls.attack_move_armed() {
                            "attackMoveSelected"
                        } else if shift && !control {
                            "moveAndFaceSelected"
                        } else {
                            "moveSelected"
                        }
                        .to_owned(),
                        queued: Some(control),
                        x_mm: Some(point.x_mm),
                        y_mm: Some(point.y_mm),
                        ..TacticalControlRequest::default()
                    }
                } else {
                    return Ok(());
                };
                self.apply_control(request)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn set_selected_formation(&mut self, kind: &str) -> Result<(), String> {
        let line = match kind {
            "line" => true,
            "column" => false,
            _ => return Err(format!("unknown formation {kind}")),
        };
        let selected = self
            .snapshot()
            .units
            .into_iter()
            .filter(|unit| unit.selected)
            .map(|unit| unit.unit_id)
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Err("no tactical units are selected".to_owned());
        }

        let mut next = self.battle.clone();
        for unit_id in selected {
            let files = next
                .units()
                .iter()
                .find(|unit| unit.id() == unit_id)
                .map(|unit| match unit.formation() {
                    Formation::Line { files } | Formation::Column { files } => files,
                })
                .ok_or_else(|| format!("selected tactical unit {unit_id} no longer exists"))?;
            let formation = if line {
                Formation::Line { files }
            } else {
                Formation::Column { files }
            };
            next.issue_formation_order(&unit_id, formation)
                .map_err(|error| error.to_string())?;
        }
        self.battle = next;
        self.render()
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.last_frame_ms = None;
    }

    fn set_speed(&mut self, speed: SimulationSpeed) {
        self.speed = speed;
    }

    fn snapshot(&self) -> BattleRenderSnapshot {
        let mut view = self.controls.render_view(&self.battle);
        if let Some(profile) = self.atmosphere_override {
            view = view.with_atmosphere(profile);
        }
        BattleRenderSnapshot::capture(&self.battle, &view)
    }

    fn outcome(&self) -> Option<&'static str> {
        match self.battle.state() {
            TacticalBattleState::Deployment | TacticalBattleState::Running => None,
            TacticalBattleState::Finished {
                winner: Some(BattleSide::Attacker),
                ..
            } => Some("playerVictory"),
            TacticalBattleState::Finished {
                winner: Some(BattleSide::Defender),
                ..
            } => Some("playerDefeat"),
            TacticalBattleState::Finished { winner: None, .. } => Some("draw"),
        }
    }

    fn status_json(&self) -> Result<String, String> {
        let snapshot = self.snapshot();
        let selected = snapshot
            .units
            .iter()
            .filter(|unit| unit.selected)
            .map(|unit| unit.unit_id.as_str())
            .collect::<BTreeSet<_>>();
        let terrain = self.battle.terrain();
        let battlefield = self.battle.battlefield();
        let units = self
            .battle
            .units()
            .iter()
            .map(|unit| {
                let (formation, formation_files) = formation_status(unit.formation());
                let position = unit.position();
                let engagement_elevation_damage_factor_milli = unit
                    .engagement_target()
                    .and_then(|target_id| {
                        self.battle
                            .units()
                            .iter()
                            .find(|target| target.id() == target_id)
                    })
                    .map(|target| {
                        terrain.elevation_damage_factor_milli(
                            battlefield,
                            position,
                            target.position(),
                        )
                    });
                UnitStatus {
                    id: unit.id().to_owned(),
                    footprint: unit.formation_footprint(),
                    side: side_name(unit.side()),
                    soldiers: unit.soldiers(),
                    unit_kind: unit.unit_kind(),
                    source_army_id: unit
                        .campaign_provenance()
                        .map(|provenance| provenance.source_army_id.clone()),
                    combat_stats: unit.stats(),
                    ammunition: unit.ammunition(),
                    facing: unit.facing(),
                    charge: unit.charge_state(),
                    engagement_arc: unit
                        .engagement_target()
                        .and_then(|id| self.battle.units().iter().find(|target| target.id() == id))
                        .and_then(|target| target.incoming_arc(unit.position())),
                    morale: unit.morale(),
                    fatigue: unit.fatigue(),
                    formation,
                    formation_files,
                    attack_range_mm: unit.attack_range_mm(),
                    routed: unit.is_routed(),
                    destroyed: unit.is_destroyed(),
                    withdrawing: unit.is_withdrawing(),
                    escaped: unit.is_escaped(),
                    pursuit_casualties: unit.pursuit_casualties(),
                    selected: selected.contains(unit.id()),
                    engagement_target: unit.engagement_target().map(str::to_owned),
                    destination: unit.destination(),
                    movement_mode: unit.movement_mode(),
                    order: unit_order_status(unit),
                    queued_movements: unit.queued_movements().to_vec(),
                    x_mm: position.x_mm,
                    y_mm: position.y_mm,
                    terrain_elevation_mm: terrain.height_mm(battlefield, position),
                    ground_cover: terrain.ground_cover_at(battlefield, position),
                    ranged_target_damage_factor_milli: terrain
                        .ranged_target_damage_factor_milli(battlefield, position),
                    engagement_elevation_damage_factor_milli,
                }
            })
            .collect();
        let siege = self
            .battle
            .siege_snapshot()
            .map(|siege| serde_json::to_value(siege).expect("core siege snapshot is serializable"));
        serde_json::to_string(&SandboxStatus {
            tick: self.battle.tick(),
            terrain_vertices: self.renderer.terrain_vertex_count(),
            cavalry: CavalryStatus {
                package: self.renderer.cavalry_package().id(),
                instances: self.renderer.cavalry_instance_count(),
            },
            battle_state: self.battle.state(),
            paused: self.paused,
            speed_multiplier: self.speed.multiplier(),
            player_side: PLAYER_SIDE,
            opponent_side: OPPONENT_SIDE,
            can_withdraw: self.battle.can_withdraw(PLAYER_SIDE),
            outcome: self.outcome(),
            selected_units: selected.into_iter().map(str::to_owned).collect(),
            control_groups: self
                .controls
                .control_groups(&self.battle)
                .into_iter()
                .map(|(group, unit_ids)| ControlGroupStatus { group, unit_ids })
                .collect(),
            attack_move_armed: self.controls.attack_move_armed(),
            deployment_zones: self.battle.deployment_zones(),
            battlefield_location: terrain.location(),
            terrain_profile: terrain.profile(),
            atmosphere: AtmosphereFixture::of(snapshot.atmosphere),
            atmosphere_overridden: self.atmosphere_override.is_some(),
            forest_cells: terrain.forest_cells().to_vec(),
            river_cells: terrain.river_cells().to_vec(),
            river_crossing_cells: terrain.river_crossing_cells().to_vec(),
            road_cells: terrain.road_cells().to_vec(),
            siege,
            siege_objectives: self.battle.siege_objectives(),
            siege_capture_max_progress: SIEGE_CAPTURE_MAX_PROGRESS,
            camera: CameraStatus {
                target_x_mm: snapshot.camera.target_x_mm(),
                target_z_mm: snapshot.camera.target_z_mm(),
                distance_mm: snapshot.camera.distance_mm(),
            },
            units,
        })
        .map_err(|error| error.to_string())
    }

    fn render(&mut self) -> Result<(), String> {
        let width = self.canvas.width().max(1);
        let height = self.canvas.height().max(1);
        if self.config.width != width || self.config.height != height {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
        let snapshot = self.snapshot();
        self.renderer
            .upload_snapshot(&self.device, &self.queue, &snapshot);
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => {
                self.present(frame);
                Ok(())
            }
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.present(frame);
                self.surface.configure(&self.device, &self.config);
                Ok(())
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => Ok(()),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                Ok(())
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                Err("WebGPU rejected the tactical canvas frame as invalid".to_owned())
            }
        }
    }

    fn present(&self, frame: wgpu::SurfaceTexture) {
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Medieval browser tactical frame encoder"),
            });
        self.renderer.render(&mut encoder, &view, CLEAR_COLOR);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
    }
}

fn sample_battle(
    selection: SandboxArmySelection,
    location: BattlefieldLocation,
) -> Result<TacticalBattle, String> {
    validate_army_selection(selection)?;
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let mut units = player_units(selection);
    units.extend(opponent_units());
    match location {
        BattlefieldLocation::MountainPass => {
            TacticalBattle::deploy_siege_at_location(battlefield, units, location)
        }
        BattlefieldLocation::ForestClearing | BattlefieldLocation::RiverFord => {
            TacticalBattle::deploy_at_location(battlefield, units, location)
        }
    }
    .and_then(TacticalBattle::into_deployment)
    .map_err(|error| error.to_string())
}

/// Stacks the muster front to back along the deployment line: each row's
/// core footprint starts a fixed gap after the previous one ends.
fn player_units(selection: SandboxArmySelection) -> Vec<TacticalUnit> {
    let mut units = Vec::new();
    let mut next_edge_mm = PLAYER_DEPLOYMENT_FIRST_EDGE_MM;
    for (kind, count) in selection.entries() {
        for index in 0..count {
            let at = |y_mm| {
                if index == 0 {
                    canonical_player_unit(kind, y_mm)
                } else {
                    None
                }
                .unwrap_or_else(|| extra_player_unit(kind, index, y_mm))
            };
            // Built at y = 0, the footprint reports its extent below and
            // above the anchor directly.
            let extent = at(0).formation_footprint();
            let y_mm = next_edge_mm - extent.min_y_mm;
            next_edge_mm = y_mm + extent.max_y_mm + PLAYER_DEPLOYMENT_ROW_GAP_MM;
            units.push(at(
                u32::try_from(y_mm).expect("sandbox rows lie on the battlefield")
            ));
        }
    }
    units
}

fn canonical_player_unit(kind: UnitKind, y_mm: u32) -> Option<TacticalUnit> {
    match kind {
        UnitKind::Levy => None,
        UnitKind::Spearmen => Some(unit(
            "attacker-spears",
            UnitKind::Spearmen,
            BattleSide::Attacker,
            110,
            PLAYER_DEPLOYMENT_X_MM,
            y_mm,
            Formation::Line { files: 28 },
            450,
        )),
        UnitKind::Archers => Some(
            unit(
                "attacker-archers",
                UnitKind::Archers,
                BattleSide::Attacker,
                80,
                PLAYER_DEPLOYMENT_X_MM,
                y_mm,
                Formation::Line { files: 24 },
                420,
            )
            .with_attack_range_mm(ARCHER_RANGE_MM),
        ),
        UnitKind::Knights => Some(unit(
            "attacker-knights",
            UnitKind::Knights,
            BattleSide::Attacker,
            44,
            PLAYER_DEPLOYMENT_X_MM,
            y_mm,
            Formation::Column { files: 12 },
            850,
        )),
    }
}

fn extra_player_unit(kind: UnitKind, index: u16, y_mm: u32) -> TacticalUnit {
    let slug = match kind {
        UnitKind::Levy => "levy",
        UnitKind::Spearmen => "spears",
        UnitKind::Archers => "archers",
        UnitKind::Knights => "knights",
    };
    let id = if index == 0 {
        format!("attacker-{slug}")
    } else {
        format!("attacker-{slug}-{}", index + 1)
    };
    let (soldiers, formation, speed_mm_per_tick) = match kind {
        UnitKind::Levy => (120, Formation::Line { files: 30 }, 380),
        UnitKind::Spearmen => (110, Formation::Line { files: 28 }, 450),
        UnitKind::Archers => (80, Formation::Line { files: 24 }, 420),
        UnitKind::Knights => (44, Formation::Column { files: 12 }, 850),
    };
    let unit = unit(
        &id,
        kind,
        BattleSide::Attacker,
        soldiers,
        PLAYER_DEPLOYMENT_X_MM,
        y_mm,
        formation,
        speed_mm_per_tick,
    );
    if kind == UnitKind::Archers {
        unit.with_attack_range_mm(ARCHER_RANGE_MM)
    } else {
        unit
    }
}

fn opponent_units() -> Vec<TacticalUnit> {
    vec![
        unit(
            "defender-spears",
            UnitKind::Spearmen,
            BattleSide::Defender,
            110,
            83_000,
            24_000,
            Formation::Line { files: 28 },
            430,
        ),
        unit(
            "defender-archers",
            UnitKind::Archers,
            BattleSide::Defender,
            80,
            84_000,
            50_000,
            Formation::Line { files: 24 },
            400,
        )
        .with_attack_range_mm(ARCHER_RANGE_MM),
        unit(
            "defender-knights",
            UnitKind::Knights,
            BattleSide::Defender,
            44,
            80_000,
            76_000,
            Formation::Column { files: 12 },
            800,
        ),
    ]
}

fn unit(
    id: &str,
    unit_kind: UnitKind,
    side: BattleSide,
    soldiers: u16,
    x_mm: u32,
    y_mm: u32,
    formation: Formation,
    speed_mm_per_tick: u32,
) -> TacticalUnit {
    TacticalUnit::new(
        id,
        side,
        soldiers,
        BattlePoint::new(x_mm, y_mm),
        formation,
        speed_mm_per_tick,
    )
    .with_unit_kind(unit_kind)
    .with_facing(match side {
        BattleSide::Attacker => medieval_core::Facing::east(),
        BattleSide::Defender => medieval_core::Facing::west(),
    })
}

/// Runs `ticks` fixed simulation ticks. Batches are split at opponent
/// replanning boundaries so the same tick sees the same opponent orders no
/// matter how the frame scheduler grouped ticks into frames.
fn run_ticks(
    battle: &mut TacticalBattle,
    last_opponent_plan_tick: &mut u64,
    ticks: u32,
) -> Result<(), String> {
    let mut remaining = ticks;
    while remaining > 0 && battle.state() == TacticalBattleState::Running {
        let until_replan = (*last_opponent_plan_tick + OPPONENT_REPLAN_TICKS)
            .saturating_sub(battle.tick())
            .max(1);
        let pending_ticks = remaining.min(u32::try_from(until_replan).unwrap_or(u32::MAX));
        battle.advance_ticks(pending_ticks);
        remaining -= pending_ticks;
        if battle.state() == TacticalBattleState::Running
            && battle.tick().saturating_sub(*last_opponent_plan_tick) >= OPPONENT_REPLAN_TICKS
        {
            drive_opponent(battle)?;
            *last_opponent_plan_tick = battle.tick();
        }
    }
    Ok(())
}

fn drive_opponent(battle: &mut TacticalBattle) -> Result<(), String> {
    battle
        .plan_opponent_orders(BattleSide::Defender)
        .map_err(|error| error.to_string())
}

fn validate_viewport(x: f64, y: f64, width: f64, height: f64) -> Result<(), String> {
    if [x, y, width, height].iter().any(|value| !value.is_finite()) || width <= 0.0 || height <= 0.0
    {
        return Err("pointer viewport must contain finite positive dimensions".to_owned());
    }
    Ok(())
}

fn projected_pixel(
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

fn pick_unit(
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

fn battlefield_point(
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

const fn side_name(side: BattleSide) -> &'static str {
    match side {
        BattleSide::Attacker => "player",
        BattleSide::Defender => "opponent",
    }
}

const fn formation_status(formation: Formation) -> (&'static str, u16) {
    match formation {
        Formation::Line { files } => ("line", files),
        Formation::Column { files } => ("column", files),
    }
}

fn status_result(sandbox: &BrowserSandbox) -> Result<String, JsValue> {
    sandbox.status_json().map_err(js_error)
}

fn with_sandbox<T>(
    operation: impl FnOnce(&mut BrowserSandbox) -> Result<T, String>,
) -> Result<T, JsValue> {
    SANDBOX.with(|slot| {
        let mut slot = slot.borrow_mut();
        let sandbox = slot
            .as_mut()
            .ok_or_else(|| js_error("battle sandbox has not been initialized"))?;
        operation(sandbox).map_err(js_error)
    })
}

fn js_error(error: impl ToString) -> JsValue {
    JsValue::from_str(&error.to_string())
}

fn parse_army_selection(selection_json: &str) -> Result<SandboxArmySelection, JsValue> {
    serde_json::from_str(selection_json)
        .map_err(|error| js_error(format!("invalid army selection: {error}")))
}

fn parse_location(value: &str) -> Result<BattlefieldLocation, JsValue> {
    BattlefieldLocation::from_id(value)
        .ok_or_else(|| js_error(format!("unknown battlefield location {value}")))
}

#[wasm_bindgen]
pub fn battle_sandbox_quote_army(selection_json: &str) -> Result<String, JsValue> {
    let selection = parse_army_selection(selection_json)?;
    serde_json::to_string(&army_setup_quote(selection)).map_err(js_error)
}

async fn start_sandbox(
    canvas_id: String,
    selection_json: String,
    location: BattlefieldLocation,
    campaign_seed: Option<medieval_core::TacticalBattleSeed>,
) -> Result<String, JsValue> {
    let window = web_sys::window().ok_or_else(|| js_error("browser window is unavailable"))?;
    let document = window
        .document()
        .ok_or_else(|| js_error("browser document is unavailable"))?;
    let canvas = document
        .get_element_by_id(&canvas_id)
        .ok_or_else(|| js_error(format!("battle canvas #{canvas_id} does not exist")))?
        .dyn_into::<HtmlCanvasElement>()
        .map_err(|_| js_error(format!("element #{canvas_id} is not a canvas")))?;
    let selection = parse_army_selection(&selection_json)?;
    let sandbox = BrowserSandbox::new(canvas, selection, location, campaign_seed)
        .await
        .map_err(js_error)?;
    let status = sandbox.status_json().map_err(js_error)?;
    SANDBOX.with(|slot| *slot.borrow_mut() = Some(sandbox));
    Ok(status)
}

#[wasm_bindgen]
pub async fn battle_sandbox_start(
    canvas_id: String,
    selection_json: String,
) -> Result<String, JsValue> {
    start_sandbox(
        canvas_id,
        selection_json,
        BattlefieldLocation::MountainPass,
        None,
    )
    .await
}

#[wasm_bindgen]
pub async fn battle_sandbox_start_at_location(
    canvas_id: String,
    selection_json: String,
    location: String,
) -> Result<String, JsValue> {
    start_sandbox(canvas_id, selection_json, parse_location(&location)?, None).await
}

#[wasm_bindgen]
pub async fn battle_sandbox_start_campaign(
    canvas_id: String,
    seed_json: String,
) -> Result<String, JsValue> {
    let seed: medieval_core::TacticalBattleSeed =
        serde_json::from_str(&seed_json).map_err(js_error)?;
    // The sandbox muster is bypassed: campaign composition and profile come
    // exclusively from the retained seed and the core deployment constructor.
    start_sandbox(
        canvas_id,
        serde_json::to_string(&SandboxArmySelection {
            levy: 0,
            spearmen: 0,
            archers: 0,
            knights: 0,
        })
        .map_err(js_error)?,
        BattlefieldLocation::MountainPass,
        Some(seed),
    )
    .await
}

#[wasm_bindgen]
pub fn battle_sandbox_campaign_result() -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox
            .battle
            .campaign_result()
            .map_err(|error| error.to_string())?
            .to_json()
            .map_err(|error| error.to_string())
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_frame(timestamp_ms: f64) -> Result<(), JsValue> {
    with_sandbox(|sandbox| sandbox.frame(timestamp_ms))
}

#[wasm_bindgen]
pub fn battle_sandbox_pointer(
    button: u16,
    x_px: f64,
    y_px: f64,
    width_px: f64,
    height_px: f64,
    shift: bool,
    control: bool,
) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.pointer(
            button,
            x_px,
            y_px,
            width_px,
            height_px,
            PointerModifiers { shift, control },
        )?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_unit_viewport(
    unit_id: &str,
    width_px: f64,
    height_px: f64,
) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        validate_viewport(0.0, 0.0, width_px, height_px)?;
        let snapshot = sandbox.snapshot();
        let unit = snapshot
            .units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .ok_or_else(|| format!("unit {unit_id} is not visible"))?;
        let (x_px, y_px) =
            projected_pixel(&snapshot, unit.interaction_anchor_mm(), width_px, height_px)
                .ok_or_else(|| format!("unit {unit_id} does not project into the viewport"))?;
        serde_json::to_string(&ViewportPoint { x_px, y_px }).map_err(|error| error.to_string())
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_ground_viewport(
    x_mm: u32,
    y_mm: u32,
    width_px: f64,
    height_px: f64,
) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        validate_viewport(0.0, 0.0, width_px, height_px)?;
        let snapshot = sandbox.snapshot();
        if x_mm > snapshot.battlefield.width_mm || y_mm > snapshot.battlefield.depth_mm {
            return Err("projected ground point must be inside the battlefield".to_owned());
        }
        let [x_px, y_px] = snapshot
            .camera
            .project_ground_point_on_terrain(
                snapshot.battlefield,
                snapshot.terrain,
                BattlePoint::new(x_mm, y_mm),
                width_px as f32,
                height_px as f32,
            )
            .ok_or_else(|| "ground point does not project into the viewport".to_owned())?;
        serde_json::to_string(&ViewportPoint {
            x_px: f64::from(x_px),
            y_px: f64::from(y_px),
        })
        .map_err(|error| error.to_string())
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_control(request_json: &str) -> Result<String, JsValue> {
    let request: TacticalControlRequest = serde_json::from_str(request_json)
        .map_err(|error| js_error(format!("invalid tactical control request: {error}")))?;
    with_sandbox(|sandbox| {
        sandbox.apply_control(request)?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_set_formation(kind: &str) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.set_selected_formation(kind)?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_status() -> Result<String, JsValue> {
    SANDBOX.with(|slot| {
        let slot = slot.borrow();
        let sandbox = slot
            .as_ref()
            .ok_or_else(|| js_error("battle sandbox has not been initialized"))?;
        status_result(sandbox)
    })
}

/// The presentation-only battlefield audio voices of the current frame.
/// Pause plays ambience only. Reading it never changes the battle.
#[wasm_bindgen]
pub fn battle_sandbox_audio_frame() -> Result<String, JsValue> {
    SANDBOX.with(|slot| {
        let slot = slot.borrow();
        let sandbox = slot
            .as_ref()
            .ok_or_else(|| js_error("battle sandbox has not been initialized"))?;
        let frame =
            BattleAudioFrame::project(&sandbox.snapshot(), !sandbox.paused, AudioBudget::DEFAULT);
        serde_json::to_string(&frame).map_err(js_error)
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_reset() -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.reset()?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_set_location(location: &str) -> Result<String, JsValue> {
    let location = parse_location(location)?;
    with_sandbox(|sandbox| {
        sandbox.reset_at_location(location)?;
        sandbox.status_json()
    })
}

/// Selects a packaged atmosphere profile for the current scenario, or the
/// battlefield location's default for `"auto"`. Presentation only: the battle
/// is neither reset nor changed.
#[wasm_bindgen]
pub fn battle_sandbox_set_atmosphere(profile_id: &str) -> Result<String, JsValue> {
    let profile = match profile_id {
        "auto" => None,
        id => Some(
            AtmospherePackage::packaged()
                .profile(id)
                .ok_or_else(|| js_error(format!("unknown atmosphere profile {id}")))?,
        ),
    };
    with_sandbox(|sandbox| {
        sandbox.atmosphere_override = profile;
        sandbox.render()?;
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_set_paused(paused: bool) -> Result<String, JsValue> {
    with_sandbox(|sandbox| {
        sandbox.set_paused(paused);
        sandbox.status_json()
    })
}

/// Selects a documented simulation speed (0.5, 1, 2 or 4). Speed only changes
/// tick scheduling in [`BrowserSandbox::frame`].
#[wasm_bindgen]
pub fn battle_sandbox_set_speed(multiplier: f64) -> Result<String, JsValue> {
    let speed = SimulationSpeed::from_multiplier(multiplier).map_err(js_error)?;
    with_sandbox(|sandbox| {
        sandbox.set_speed(speed);
        sandbox.status_json()
    })
}

#[wasm_bindgen]
pub fn battle_sandbox_pan(direction: &str) -> Result<String, JsValue> {
    let (delta_x_mm, delta_y_mm) = match direction {
        "left" => (-CAMERA_PAN_MM, 0.0),
        "right" => (CAMERA_PAN_MM, 0.0),
        "up" => (0.0, -CAMERA_PAN_MM),
        "down" => (0.0, CAMERA_PAN_MM),
        _ => return Err(js_error(format!("unknown camera direction {direction}"))),
    };
    battle_sandbox_control(
        &serde_json::json!({
            "kind": "panCamera",
            "deltaXMm": delta_x_mm,
            "deltaYMm": delta_y_mm,
        })
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mustered_armies_deploy_at_every_battlefield_location() {
        let selections = [
            SandboxArmySelection {
                levy: MAX_SANDBOX_BATTALIONS as u16,
                spearmen: 0,
                archers: 0,
                knights: 0,
            },
            SandboxArmySelection {
                levy: 0,
                spearmen: 1,
                archers: 1,
                knights: 1,
            },
        ];
        for location in BattlefieldLocation::ALL {
            for selection in selections {
                let battle = sample_battle(selection, location)
                    .unwrap_or_else(|error| panic!("{location:?} rejected {selection:?}: {error}"));
                assert_eq!(battle.terrain().location(), location);
            }
        }
    }

    #[test]
    fn only_documented_simulation_speeds_are_accepted() {
        for (multiplier, speed) in [
            (0.5, SimulationSpeed::Half),
            (1.0, SimulationSpeed::Normal),
            (2.0, SimulationSpeed::Double),
            (4.0, SimulationSpeed::Quadruple),
        ] {
            assert_eq!(SimulationSpeed::from_multiplier(multiplier), Ok(speed));
        }
        for multiplier in [0.0, 3.0, 8.0, f64::NAN, -1.0] {
            assert!(SimulationSpeed::from_multiplier(multiplier).is_err());
        }
        assert_eq!(SimulationSpeed::default().multiplier(), 1.0);
        assert_eq!(SimulationSpeed::Quadruple.max_ticks_per_frame(), 20);
        assert_eq!(SimulationSpeed::Half.max_ticks_per_frame(), 3);
    }

    #[test]
    fn tick_batching_does_not_change_simulation_truth() {
        let selection = SandboxArmySelection {
            levy: 0,
            spearmen: 1,
            archers: 1,
            knights: 1,
        };
        for location in BattlefieldLocation::ALL {
            let mut reference = sample_battle(selection, location).unwrap();
            drive_opponent(&mut reference).unwrap();
            let mut batched = reference.clone();
            let (mut reference_plan, mut batched_plan) = (0, 0);
            for _ in 0..90 {
                run_ticks(&mut reference, &mut reference_plan, 1).unwrap();
            }
            for _ in 0..30 {
                run_ticks(&mut batched, &mut batched_plan, 3).unwrap();
            }
            assert_eq!(batched.tick(), reference.tick());
            assert_eq!(batched, reference, "{location:?}");
        }
    }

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

    #[test]
    fn maximum_wide_battalions_get_distinct_legal_rows() {
        let units = player_units(SandboxArmySelection {
            levy: MAX_SANDBOX_BATTALIONS as u16,
            spearmen: 0,
            archers: 0,
            knights: 0,
        });

        assert_eq!(units.len(), MAX_SANDBOX_BATTALIONS as usize);
        for unit in &units {
            assert_eq!(unit.position().x_mm, PLAYER_DEPLOYMENT_X_MM);
            assert!(unit.formation_footprint().max_y_mm < 100_000);
        }
        for pair in units.windows(2) {
            assert_eq!(
                pair[1].formation_footprint().min_y_mm - pair[0].formation_footprint().max_y_mm,
                PLAYER_DEPLOYMENT_ROW_GAP_MM
            );
        }
    }

    #[test]
    fn every_affordable_muster_opens_in_a_legal_deployment() {
        let costs = [
            UnitKind::Levy,
            UnitKind::Spearmen,
            UnitKind::Archers,
            UnitKind::Knights,
        ]
        .map(UnitKind::recruitment_cost);
        let max = MAX_SANDBOX_BATTALIONS as u16;
        for levy in 0..=max {
            for spearmen in 0..=max - levy {
                for archers in 0..=max - levy - spearmen {
                    for knights in 0..=max - levy - spearmen - archers {
                        let selection = SandboxArmySelection {
                            levy,
                            spearmen,
                            archers,
                            knights,
                        };
                        let spent: u32 = selection
                            .entries()
                            .iter()
                            .zip(costs)
                            .map(|((_, count), cost)| u32::from(*count) * cost)
                            .sum();
                        if selection.battalion_count() == 0 || spent > SANDBOX_ARMY_BUDGET {
                            continue;
                        }
                        for location in BattlefieldLocation::ALL {
                            let battle =
                                sample_battle(selection, location).unwrap_or_else(|error| {
                                    panic!("{location:?} rejected {selection:?}: {error}")
                                });
                            assert_eq!(battle.state(), TacticalBattleState::Deployment);
                        }
                    }
                }
            }
        }
    }
}
