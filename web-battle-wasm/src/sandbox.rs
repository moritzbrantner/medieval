//! One battle on one canvas: simulation clock, player input and drawing.

use std::collections::BTreeSet;

use medieval_controls::{TacticalControlRequest, TacticalControls};
use medieval_core::{
    BattleSide, BattlefieldLocation, Formation, SIEGE_CAPTURE_MAX_PROGRESS,
    TACTICAL_TICKS_PER_SECOND, TacticalBattle, TacticalBattleState,
};
use medieval_renderer::{
    AtmosphereFixture, AtmosphereProfile, BattleRenderSnapshot, GpuBattleRenderer,
};
use web_sys::HtmlCanvasElement;

use crate::{
    muster::{SandboxArmySelection, sample_battle},
    picking::{battlefield_point, pick_unit, validate_viewport},
    speed::SimulationSpeed,
    status::{
        CameraStatus, CavalryStatus, ControlGroupStatus, SandboxStatus, UnitStatus,
        formation_status, side_name, unit_order_status,
    },
};

const MAX_FRAME_DELTA_MS: f64 = 250.0;
const PLAYER_SIDE: BattleSide = BattleSide::Attacker;
const OPPONENT_SIDE: BattleSide = BattleSide::Defender;
const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.055,
    g: 0.047,
    b: 0.035,
    a: 1.0,
};

pub(crate) struct PointerModifiers {
    pub(crate) shift: bool,
    pub(crate) control: bool,
}

pub(crate) struct BrowserSandbox {
    pub(crate) canvas: HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: GpuBattleRenderer,
    pub(crate) battle: TacticalBattle,
    controls: TacticalControls,
    last_frame_ms: Option<f64>,
    tick_accumulator: f64,
    pub(crate) paused: bool,
    pub(crate) speed: SimulationSpeed,
    initial_army: SandboxArmySelection,
    initial_campaign_seed: Option<medieval_core::TacticalBattleSeed>,
    /// Scenario atmosphere override; `None` presents the battlefield default.
    pub(crate) atmosphere_override: Option<&'static AtmosphereProfile>,
}

impl BrowserSandbox {
    pub(crate) async fn new(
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

        let battle = match &campaign_seed {
            Some(seed) => TacticalBattle::open_campaign_battle(seed.clone())
                .map_err(|error| error.to_string())?,
            None => sample_battle(initial_army, location)?,
        };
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
            paused: false,
            speed: SimulationSpeed::default(),
            initial_army,
            initial_campaign_seed: campaign_seed,
            atmosphere_override: None,
        };
        sandbox.render()?;
        Ok(sandbox)
    }

    pub(crate) fn reset(&mut self) -> Result<(), String> {
        self.reset_at_location(self.battle.terrain().location())
    }

    pub(crate) fn reset_at_location(
        &mut self,
        location: BattlefieldLocation,
    ) -> Result<(), String> {
        if self.initial_campaign_seed.is_some() {
            return Err("campaign battles cannot reset or change their battlefield".to_owned());
        }
        let battle = sample_battle(self.initial_army, location)?;
        self.controls = TacticalControls::new(&battle, PLAYER_SIDE);
        self.battle = battle;
        self.last_frame_ms = None;
        self.tick_accumulator = 0.0;
        self.paused = false;
        self.render()
    }

    pub(crate) fn frame(&mut self, timestamp_ms: f64) -> Result<(), String> {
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
                advance(&mut self.battle, &mut self.controls, scheduled_ticks)?;
                if self.outcome().is_some() {
                    self.paused = true;
                }
            }
        }
        self.render()
    }

    pub(crate) fn apply_control(&mut self, request: TacticalControlRequest) -> Result<(), String> {
        let deploying = self.battle.state() == TacticalBattleState::Deployment;
        self.controls
            .apply_request(&mut self.battle, request)
            .map_err(|error| error.to_string())?;
        if deploying && self.battle.state() == TacticalBattleState::Running {
            // Start battle: the opponent plans its first orders on the
            // deployed tick-0 layout, and the 1x schedule starts fresh.
            self.battle
                .plan_opponent_orders(OPPONENT_SIDE)
                .map_err(|error| error.to_string())?;
            self.tick_accumulator = 0.0;
            self.last_frame_ms = None;
        }
        self.render()
    }

    pub(crate) fn pointer(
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
                    self.controls.ground_order(point, shift, control)
                } else {
                    return Ok(());
                };
                self.apply_control(request)?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn set_selected_formation(&mut self, kind: &str) -> Result<(), String> {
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

    pub(crate) fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.last_frame_ms = None;
    }

    pub(crate) fn set_speed(&mut self, speed: SimulationSpeed) {
        self.speed = speed;
    }

    pub(crate) fn snapshot(&self) -> BattleRenderSnapshot {
        let mut view = self.controls.render_view(&self.battle);
        if let Some(profile) = self.atmosphere_override {
            view = view.with_atmosphere(profile);
        }
        BattleRenderSnapshot::capture(&self.battle, &view)
    }

    pub(crate) fn outcome(&self) -> Option<&'static str> {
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

    pub(crate) fn status_json(&self) -> Result<String, String> {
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
                .control_groups()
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

    pub(crate) fn render(&mut self) -> Result<(), String> {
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

/// Runs `ticks` fixed simulation ticks against the planned opponent and drops
/// units they took out of the player's hands from the selection.
fn advance(
    battle: &mut TacticalBattle,
    controls: &mut TacticalControls,
    ticks: u32,
) -> Result<(), String> {
    battle
        .advance_ticks_against_opponent(ticks, OPPONENT_SIDE)
        .map_err(|error| error.to_string())?;
    controls.sync_with_battle(battle);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::muster::sample_battle;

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
            reference.begin_battle().unwrap();
            let mut batched = reference.clone();
            let mut controls = TacticalControls::new(&reference, PLAYER_SIDE);
            for _ in 0..90 {
                advance(&mut reference, &mut controls, 1).unwrap();
            }
            for _ in 0..30 {
                advance(&mut batched, &mut controls, 3).unwrap();
            }
            assert_eq!(batched.tick(), reference.tick());
            assert_eq!(batched, reference, "{location:?}");
        }
    }
}
