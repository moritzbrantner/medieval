//! What a player can do in a tactical battle, independent of the surface: the
//! camera, the selection, control groups and the semantic requests that become
//! core orders. The browser battle and the desktop battle window both drive
//! this crate; they only translate physical input into its requests.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use medieval_core::{
    BattlePoint, BattleSide, Facing, FormationOrder, GroupMovementOrder, MovementMode,
    MovementOrder, TacticalBattle, TacticalBattleState,
};
use medieval_renderer::{Camera3d, RenderViewState};
use serde::Deserialize;

const CONTROL_GROUP_COUNT: u8 = 10;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Replace,
    Add,
    Toggle,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TacticalControlRequest {
    pub kind: String,
    pub unit_ids: Option<Vec<String>>,
    pub group: Option<u8>,
    pub additive: Option<bool>,
    pub active: Option<bool>,
    pub delta_x_mm: Option<f32>,
    pub delta_y_mm: Option<f32>,
    pub factor: Option<f32>,
    pub x_mm: Option<u32>,
    pub y_mm: Option<u32>,
    pub target_unit_id: Option<String>,
    pub facing: Option<Facing>,
    pub quarter_turns: Option<i8>,
    pub width_mm: Option<u32>,
    pub queued: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
enum TacticalControlIntent {
    FitCamera,
    PanCamera {
        delta_x_mm: f32,
        delta_z_mm: f32,
    },
    ZoomCamera {
        factor: f32,
    },
    SelectUnits {
        unit_ids: Vec<String>,
        mode: SelectionMode,
    },
    ClearSelection,
    AssignControlGroup {
        group: u8,
    },
    RecallControlGroup {
        group: u8,
        additive: bool,
    },
    SetOrderPreview {
        active: bool,
    },
    MoveSelected {
        destination: BattlePoint,
        queued: bool,
        mode: MovementMode,
    },
    ArmAttackMove,
    EngageSelected {
        target_unit_id: String,
    },
    RotateSelected {
        facing: Facing,
    },
    TurnSelected {
        quarter_turns: i8,
    },
    MoveAndFaceSelected {
        destination: BattlePoint,
        facing: Option<Facing>,
    },
    FrontageSelected {
        width_mm: u32,
    },
    StopSelected,
    Withdraw,
    DeploySelected {
        position: BattlePoint,
    },
    StartBattle,
}

impl TacticalControlRequest {
    fn into_intent(self) -> Result<TacticalControlIntent, TacticalControlError> {
        let kind = self.kind;
        match kind.as_str() {
            "withdraw" => Ok(TacticalControlIntent::Withdraw),
            "deploySelected" => Ok(TacticalControlIntent::DeploySelected {
                position: BattlePoint::new(
                    required(self.x_mm, &kind, "xMm")?,
                    required(self.y_mm, &kind, "yMm")?,
                ),
            }),
            "startBattle" => Ok(TacticalControlIntent::StartBattle),
            "fitCamera" => Ok(TacticalControlIntent::FitCamera),
            "panCamera" => Ok(TacticalControlIntent::PanCamera {
                delta_x_mm: required(self.delta_x_mm, &kind, "deltaXMm")?,
                delta_z_mm: required(self.delta_y_mm, &kind, "deltaYMm")?,
            }),
            "zoomCamera" => Ok(TacticalControlIntent::ZoomCamera {
                factor: required(self.factor, &kind, "factor")?,
            }),
            "selectReplace" => Ok(TacticalControlIntent::SelectUnits {
                unit_ids: required(self.unit_ids, &kind, "unitIds")?,
                mode: SelectionMode::Replace,
            }),
            "selectAdd" => Ok(TacticalControlIntent::SelectUnits {
                unit_ids: required(self.unit_ids, &kind, "unitIds")?,
                mode: SelectionMode::Add,
            }),
            "selectToggle" => Ok(TacticalControlIntent::SelectUnits {
                unit_ids: required(self.unit_ids, &kind, "unitIds")?,
                mode: SelectionMode::Toggle,
            }),
            "clearSelection" => Ok(TacticalControlIntent::ClearSelection),
            "assignControlGroup" => Ok(TacticalControlIntent::AssignControlGroup {
                group: required(self.group, &kind, "group")?,
            }),
            "recallControlGroup" => Ok(TacticalControlIntent::RecallControlGroup {
                group: required(self.group, &kind, "group")?,
                additive: self.additive.unwrap_or(false),
            }),
            "setOrderPreview" => Ok(TacticalControlIntent::SetOrderPreview {
                active: required(self.active, &kind, "active")?,
            }),
            "armAttackMove" => Ok(TacticalControlIntent::ArmAttackMove),
            "moveSelected" | "attackMoveSelected" => Ok(TacticalControlIntent::MoveSelected {
                queued: self.queued.unwrap_or(false),
                mode: if kind == "attackMoveSelected" {
                    MovementMode::AttackMove
                } else {
                    MovementMode::March
                },
                destination: BattlePoint::new(
                    required(self.x_mm, &kind, "xMm")?,
                    required(self.y_mm, &kind, "yMm")?,
                ),
            }),
            "engageSelected" => Ok(TacticalControlIntent::EngageSelected {
                target_unit_id: required(self.target_unit_id, &kind, "targetUnitId")?,
            }),
            "rotateSelected" => Ok(TacticalControlIntent::RotateSelected {
                facing: required(self.facing, &kind, "facing")?,
            }),
            "turnSelected" => Ok(TacticalControlIntent::TurnSelected {
                quarter_turns: required(self.quarter_turns, &kind, "quarterTurns")?,
            }),
            "frontageSelected" => Ok(TacticalControlIntent::FrontageSelected {
                width_mm: required(self.width_mm, &kind, "widthMm")?,
            }),
            "moveAndFaceSelected" => Ok(TacticalControlIntent::MoveAndFaceSelected {
                destination: BattlePoint::new(
                    required(self.x_mm, &kind, "xMm")?,
                    required(self.y_mm, &kind, "yMm")?,
                ),
                facing: self.facing,
            }),
            "stopSelected" => Ok(TacticalControlIntent::StopSelected),
            _ => Err(TacticalControlError::UnknownIntent(kind)),
        }
    }
}

fn required<T>(
    value: Option<T>,
    intent: &str,
    argument: &'static str,
) -> Result<T, TacticalControlError> {
    value.ok_or_else(|| TacticalControlError::MissingArgument {
        intent: intent.to_owned(),
        argument,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TacticalControlError {
    InvalidCameraDelta,
    InvalidZoomFactor,
    InvalidControlGroup(u8),
    UnknownUnit(String),
    UncontrollableUnit(String),
    NoUnitsSelected,
    RuleRejected(String),
    MissingArgument {
        intent: String,
        argument: &'static str,
    },
    UnknownIntent(String),
}

impl fmt::Display for TacticalControlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCameraDelta => write!(formatter, "camera pan must be finite"),
            Self::InvalidZoomFactor => {
                write!(formatter, "camera zoom factor must be finite and positive")
            }
            Self::InvalidControlGroup(group) => {
                write!(formatter, "control group {group} must be between 0 and 9")
            }
            Self::UnknownUnit(unit_id) => write!(formatter, "unknown tactical unit {unit_id}"),
            Self::UncontrollableUnit(unit_id) => {
                write!(
                    formatter,
                    "tactical unit {unit_id} is not controllable by this player"
                )
            }
            Self::NoUnitsSelected => write!(formatter, "no tactical units are selected"),
            Self::RuleRejected(error) => {
                write!(formatter, "tactical rules rejected the command: {error}")
            }
            Self::MissingArgument { intent, argument } => {
                write!(formatter, "tactical control {intent} requires {argument}")
            }
            Self::UnknownIntent(intent) => write!(formatter, "unknown tactical control {intent}"),
        }
    }
}

impl std::error::Error for TacticalControlError {}

#[derive(Clone, Debug, PartialEq)]
pub struct TacticalControls {
    player_side: BattleSide,
    camera: Camera3d,
    selected_units: BTreeSet<String>,
    control_groups: BTreeMap<u8, BTreeSet<String>>,
    order_preview: bool,
    attack_move_armed: bool,
}

impl TacticalControls {
    #[must_use]
    pub fn new(battle: &TacticalBattle, player_side: BattleSide) -> Self {
        Self {
            player_side,
            camera: if battle.siege_snapshot().is_some() {
                Camera3d::fit(battle.battlefield())
            } else {
                Camera3d::frame_armies(
                    battle.battlefield(),
                    battle.units().iter().map(|unit| unit.position()),
                )
            },
            selected_units: BTreeSet::new(),
            control_groups: BTreeMap::new(),
            order_preview: false,
            attack_move_armed: false,
        }
    }

    #[cfg(test)]
    #[must_use]
    pub const fn camera(&self) -> Camera3d {
        self.camera
    }

    pub fn apply_request(
        &mut self,
        battle: &mut TacticalBattle,
        request: TacticalControlRequest,
    ) -> Result<(), TacticalControlError> {
        let intent = request.into_intent()?;
        match intent {
            TacticalControlIntent::FitCamera => {
                self.camera = Camera3d::fit(battle.battlefield());
                Ok(())
            }
            TacticalControlIntent::PanCamera {
                delta_x_mm,
                delta_z_mm,
            } => self.pan_camera(battle, delta_x_mm, delta_z_mm),
            TacticalControlIntent::ZoomCamera { factor } => self.zoom_camera(battle, factor),
            TacticalControlIntent::SelectUnits { unit_ids, mode } => {
                self.select_units(battle, unit_ids, mode)
            }
            TacticalControlIntent::ClearSelection => {
                self.clear_selection();
                Ok(())
            }
            TacticalControlIntent::AssignControlGroup { group } => self.assign_control_group(group),
            TacticalControlIntent::RecallControlGroup { group, additive } => {
                self.recall_control_group(battle, group, additive)
            }
            TacticalControlIntent::SetOrderPreview { active } => {
                self.order_preview = active && !self.selected_units.is_empty();
                Ok(())
            }
            TacticalControlIntent::ArmAttackMove => {
                self.sync_with_battle(battle);
                self.ensure_selection()?;
                self.attack_move_armed = true;
                Ok(())
            }
            // During deployment a plain move places the selection instead, so
            // every surface's ordinary right click repositions formations.
            TacticalControlIntent::MoveSelected {
                destination,
                queued: false,
                mode: MovementMode::March,
            } if battle.state() == TacticalBattleState::Deployment => {
                self.deploy_selected(battle, destination)
            }
            TacticalControlIntent::MoveSelected {
                destination,
                queued,
                mode,
            } => self.move_selected(battle, destination, queued, mode),
            TacticalControlIntent::DeploySelected { position } => {
                self.deploy_selected(battle, position)
            }
            TacticalControlIntent::StartBattle => battle
                .begin_battle()
                .map_err(|error| TacticalControlError::RuleRejected(error.to_string())),
            TacticalControlIntent::EngageSelected { target_unit_id } => {
                self.engage_selected(battle, &target_unit_id)
            }
            TacticalControlIntent::RotateSelected { facing } => self
                .formation_selected(battle, |unit_id| FormationOrder::Rotate { unit_id, facing }),
            TacticalControlIntent::TurnSelected { quarter_turns } => {
                self.formation_selected(battle, |unit_id| FormationOrder::Turn {
                    unit_id,
                    quarter_turns,
                })
            }
            TacticalControlIntent::FrontageSelected { width_mm } => {
                self.formation_selected(battle, |unit_id| FormationOrder::Frontage {
                    unit_id,
                    width_mm,
                })
            }
            TacticalControlIntent::MoveAndFaceSelected {
                destination,
                facing,
            } => self.formation_selected(battle, |unit_id| FormationOrder::MoveAndFace {
                unit_id,
                destination,
                facing,
            }),
            TacticalControlIntent::StopSelected => self.stop_selected(battle),
            TacticalControlIntent::Withdraw => {
                battle
                    .withdraw(self.player_side)
                    .map_err(|error| TacticalControlError::RuleRejected(error.to_string()))?;
                self.sync_with_battle(battle);
                Ok(())
            }
        }
    }

    fn pan_camera(
        &mut self,
        battle: &TacticalBattle,
        delta_x_mm: f32,
        delta_z_mm: f32,
    ) -> Result<(), TacticalControlError> {
        if !delta_x_mm.is_finite() || !delta_z_mm.is_finite() {
            return Err(TacticalControlError::InvalidCameraDelta);
        }
        self.camera
            .pan_ground(battle.battlefield(), delta_x_mm, delta_z_mm);
        Ok(())
    }

    fn zoom_camera(
        &mut self,
        battle: &TacticalBattle,
        factor: f32,
    ) -> Result<(), TacticalControlError> {
        if !factor.is_finite() || factor <= 0.0 {
            return Err(TacticalControlError::InvalidZoomFactor);
        }
        self.camera.dolly(battle.battlefield(), factor);
        Ok(())
    }

    fn select_units<I, S>(
        &mut self,
        battle: &TacticalBattle,
        unit_ids: I,
        mode: SelectionMode,
    ) -> Result<(), TacticalControlError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let requested = self.validate_selection(battle, unit_ids)?;
        match mode {
            SelectionMode::Replace => self.selected_units = requested,
            SelectionMode::Add => self.selected_units.extend(requested),
            SelectionMode::Toggle => {
                for unit_id in requested {
                    if !self.selected_units.remove(&unit_id) {
                        self.selected_units.insert(unit_id);
                    }
                }
            }
        }
        if self.selected_units.is_empty() {
            self.order_preview = false;
            self.attack_move_armed = false;
        }
        Ok(())
    }

    fn clear_selection(&mut self) {
        self.attack_move_armed = false;
        self.selected_units.clear();
        self.order_preview = false;
    }

    fn assign_control_group(&mut self, group: u8) -> Result<(), TacticalControlError> {
        Self::validate_control_group(group)?;
        self.control_groups
            .insert(group, self.selected_units.clone());
        Ok(())
    }

    fn recall_control_group(
        &mut self,
        battle: &TacticalBattle,
        group: u8,
        additive: bool,
    ) -> Result<(), TacticalControlError> {
        Self::validate_control_group(group)?;
        let recalled = self
            .control_groups
            .get(&group)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|unit_id| Self::is_controllable(battle, self.player_side, unit_id))
            .collect::<BTreeSet<_>>();
        self.control_groups.insert(group, recalled.clone());
        if additive {
            self.selected_units.extend(recalled);
        } else {
            self.selected_units = recalled;
        }
        if self.selected_units.is_empty() {
            self.order_preview = false;
            self.attack_move_armed = false;
        }
        Ok(())
    }

    fn formation_selected(
        &mut self,
        battle: &mut TacticalBattle,
        command: impl Fn(String) -> FormationOrder,
    ) -> Result<(), TacticalControlError> {
        self.sync_with_battle(battle);
        self.ensure_selection()?;
        let orders = self
            .selected_units
            .iter()
            .cloned()
            .map(command)
            .collect::<Vec<_>>();
        battle
            .issue_formation_orders(&orders)
            .map_err(|error| TacticalControlError::RuleRejected(error.to_string()))?;
        self.order_preview = false;
        Ok(())
    }

    /// Places the selection instantly through the core deployment API. One
    /// formation lands exactly on `position`; several keep their relative
    /// anchor offsets around their anchor centroid, which lands on `position`.
    /// The core validates the resulting layout atomically.
    fn deploy_selected(
        &mut self,
        battle: &mut TacticalBattle,
        position: BattlePoint,
    ) -> Result<(), TacticalControlError> {
        self.sync_with_battle(battle);
        self.ensure_selection()?;
        let rejected = |error: medieval_core::TacticalError| {
            TacticalControlError::RuleRejected(error.to_string())
        };
        if let [unit_id] = self.selected_units.iter().collect::<Vec<_>>()[..] {
            battle
                .deploy_formation(unit_id, position)
                .map_err(rejected)?;
        } else {
            let anchors = self
                .selected_units
                .iter()
                .map(|unit_id| {
                    let anchor = battle
                        .units()
                        .iter()
                        .find(|unit| unit.id() == unit_id)
                        .expect("selected units are synchronized before deployment")
                        .position();
                    (
                        unit_id.as_str(),
                        i64::from(anchor.x_mm),
                        i64::from(anchor.y_mm),
                    )
                })
                .collect::<Vec<_>>();
            let count = i64::try_from(anchors.len()).expect("a selection fits in i64");
            let centre_x = anchors
                .iter()
                .map(|(_, x, _)| x)
                .sum::<i64>()
                .div_euclid(count);
            let centre_y = anchors
                .iter()
                .map(|(_, _, y)| y)
                .sum::<i64>()
                .div_euclid(count);
            // An anchor that would fall off the field is clamped to its edge,
            // where its footprint is necessarily outside the zone: the core
            // then rejects the placement as it would any other.
            let clamp = |value: i64| u32::try_from(value.max(0)).unwrap_or(u32::MAX);
            let placements = anchors
                .iter()
                .map(|(unit_id, x, y)| {
                    (
                        *unit_id,
                        BattlePoint::new(
                            clamp(i64::from(position.x_mm) + x - centre_x),
                            clamp(i64::from(position.y_mm) + y - centre_y),
                        ),
                    )
                })
                .collect::<Vec<_>>();
            battle.deploy_formations(&placements).map_err(rejected)?;
        }
        self.attack_move_armed = false;
        self.order_preview = false;
        Ok(())
    }

    fn move_selected(
        &mut self,
        battle: &mut TacticalBattle,
        destination: BattlePoint,
        queued: bool,
        mode: MovementMode,
    ) -> Result<(), TacticalControlError> {
        self.sync_with_battle(battle);
        self.ensure_selection()?;
        battle
            .issue_group_movement(GroupMovementOrder {
                unit_ids: self.selected_units.iter().cloned().collect(),
                destination,
                mode,
                queued,
            })
            .map_err(|error| TacticalControlError::RuleRejected(error.to_string()))?;
        self.attack_move_armed = false;
        self.order_preview = false;
        Ok(())
    }

    fn engage_selected(
        &mut self,
        battle: &mut TacticalBattle,
        target_unit_id: &str,
    ) -> Result<(), TacticalControlError> {
        self.sync_with_battle(battle);
        self.ensure_selection()?;
        let mut next = battle.clone();
        for unit_id in &self.selected_units {
            next.issue_engagement_order(unit_id, target_unit_id)
                .map_err(|error| TacticalControlError::RuleRejected(error.to_string()))?;
        }
        *battle = next;
        self.order_preview = false;
        Ok(())
    }

    fn stop_selected(&mut self, battle: &mut TacticalBattle) -> Result<(), TacticalControlError> {
        self.sync_with_battle(battle);
        self.ensure_selection()?;
        let mut next = battle.clone();
        for unit_id in &self.selected_units {
            let position = next
                .units()
                .iter()
                .find(|unit| unit.id() == unit_id)
                .expect("selected units are synchronized before issuing stop orders")
                .position();
            next.issue_move_order(MovementOrder {
                unit_id: unit_id.clone(),
                destination: position,
            })
            .map_err(|error| TacticalControlError::RuleRejected(error.to_string()))?;
        }
        *battle = next;
        self.attack_move_armed = false;
        self.order_preview = false;
        Ok(())
    }

    /// Drops units that can no longer receive orders from the selection and the
    /// control groups. Only ticks take a unit out of the player's hands on
    /// their own, so a surface calls this after every advance and before it
    /// projects the view.
    pub fn sync_with_battle(&mut self, battle: &TacticalBattle) {
        let player_side = self.player_side;
        self.selected_units
            .retain(|unit_id| Self::is_controllable(battle, player_side, unit_id));
        for group in self.control_groups.values_mut() {
            group.retain(|unit_id| Self::is_controllable(battle, player_side, unit_id));
        }
        if self.selected_units.is_empty() {
            self.order_preview = false;
            self.attack_move_armed = false;
        }
    }

    #[must_use]
    pub const fn attack_move_armed(&self) -> bool {
        self.attack_move_armed
    }

    /// Non-empty control groups in ascending group order.
    #[must_use]
    pub fn control_groups(&self) -> Vec<(u8, Vec<String>)> {
        self.control_groups
            .iter()
            .filter(|(_, unit_ids)| !unit_ids.is_empty())
            .map(|(group, unit_ids)| (*group, unit_ids.iter().cloned().collect()))
            .collect()
    }

    /// The order a click on open ground gives the selection: an armed attack
    /// move first, Shift to move and face, otherwise a plain move. Control
    /// queues the move as a waypoint.
    #[must_use]
    pub fn ground_order(
        &self,
        destination: BattlePoint,
        shift: bool,
        control: bool,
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

    #[must_use]
    pub fn render_view(&self, battle: &TacticalBattle) -> RenderViewState {
        let mut view = RenderViewState::fit(battle.battlefield());
        view.camera = self.camera;
        for unit_id in &self.selected_units {
            view = view.with_selected(unit_id.clone());
            if self.order_preview {
                view = view.with_order_preview(unit_id.clone());
            }
        }
        view
    }

    #[cfg(test)]
    pub fn selected_unit_ids(&self) -> impl Iterator<Item = &str> {
        self.selected_units.iter().map(String::as_str)
    }

    fn validate_selection<I, S>(
        &self,
        battle: &TacticalBattle,
        unit_ids: I,
    ) -> Result<BTreeSet<String>, TacticalControlError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut requested = BTreeSet::new();
        for unit_id in unit_ids {
            let unit_id = unit_id.as_ref();
            let unit = battle
                .units()
                .iter()
                .find(|unit| unit.id() == unit_id)
                .ok_or_else(|| TacticalControlError::UnknownUnit(unit_id.to_owned()))?;
            if unit.side() != self.player_side || !unit.can_receive_orders() {
                return Err(TacticalControlError::UncontrollableUnit(unit_id.to_owned()));
            }
            requested.insert(unit_id.to_owned());
        }
        Ok(requested)
    }

    const fn validate_control_group(group: u8) -> Result<(), TacticalControlError> {
        if group < CONTROL_GROUP_COUNT {
            Ok(())
        } else {
            Err(TacticalControlError::InvalidControlGroup(group))
        }
    }

    fn ensure_selection(&self) -> Result<(), TacticalControlError> {
        if self.selected_units.is_empty() {
            Err(TacticalControlError::NoUnitsSelected)
        } else {
            Ok(())
        }
    }

    fn is_controllable(battle: &TacticalBattle, player_side: BattleSide, unit_id: &str) -> bool {
        battle.units().iter().any(|unit| {
            unit.id() == unit_id && unit.side() == player_side && unit.can_receive_orders()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use medieval_core::{FlatBattlefield, Formation, TACTICAL_TICKS_PER_SECOND, TacticalUnit};

    fn unit(id: &str, side: BattleSide, x_mm: u32) -> TacticalUnit {
        TacticalUnit::new(
            id,
            side,
            80,
            BattlePoint::new(x_mm, 50_000),
            Formation::Line { files: 20 },
            1_000,
        )
    }

    fn sample_battle() -> TacticalBattle {
        TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit("attacker-a", BattleSide::Attacker, 20_000),
                unit("attacker-b", BattleSide::Attacker, 30_000),
                unit("defender", BattleSide::Defender, 70_000),
            ],
        )
        .unwrap()
    }

    #[test]
    fn formation_requests_are_atomic_across_the_selected_units() {
        let mut battle = sample_battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "selectReplace".into(),
                    unit_ids: Some(vec!["attacker-a".into(), "attacker-b".into()]),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "turnSelected".into(),
                    quarter_turns: Some(-1),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        for unit in battle
            .units()
            .iter()
            .filter(|unit| unit.side() == BattleSide::Attacker)
        {
            assert_eq!(unit.facing().unwrap().direction(), [0, -1]);
        }
        // 45 metres fits the second unit but crosses the first unit's field edge.
        let before = battle.clone();
        let controls_before = controls.clone();
        assert!(
            controls
                .apply_request(
                    &mut battle,
                    TacticalControlRequest {
                        kind: "frontageSelected".into(),
                        width_mm: Some(45_000),
                        ..TacticalControlRequest::default()
                    }
                )
                .is_err()
        );
        assert_eq!(battle, before);
        assert_eq!(controls, controls_before);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "frontageSelected".into(),
                    width_mm: Some(10_000),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        assert!(
            battle
                .units()
                .iter()
                .filter(|unit| unit.side() == BattleSide::Attacker)
                .all(|unit| unit.formation() == Formation::Line { files: 10 })
        );
    }

    #[test]
    fn selection_and_camera_intents_share_perspective_camera_state() {
        let mut battle = sample_battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "selectReplace".to_owned(),
                    unit_ids: Some(vec!["attacker-a".to_owned()]),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "panCamera".to_owned(),
                    delta_x_mm: Some(5_000.0),
                    delta_y_mm: Some(0.0),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        assert_eq!(
            controls.selected_unit_ids().collect::<Vec<_>>(),
            vec!["attacker-a"]
        );
        assert_eq!(controls.camera().target_x_mm(), 50_000.0);
    }

    #[test]
    fn camera_pan_and_dolly_are_bounded_and_atomic_on_invalid_input() {
        let mut battle = sample_battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "panCamera".to_owned(),
                    delta_x_mm: Some(1_000_000.0),
                    delta_y_mm: Some(-1_000_000.0),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        assert_eq!(controls.camera().target_x_mm(), 100_000.0);
        assert_eq!(controls.camera().target_z_mm(), 0.0);
        let fit_distance = controls.camera().distance_mm();
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "zoomCamera".to_owned(),
                    factor: Some(100.0),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        assert!(controls.camera().distance_mm() < fit_distance);
        let before = controls.camera();
        assert_eq!(
            controls
                .apply_request(
                    &mut battle,
                    TacticalControlRequest {
                        kind: "zoomCamera".to_owned(),
                        factor: Some(f32::NAN),
                        ..TacticalControlRequest::default()
                    },
                )
                .unwrap_err(),
            TacticalControlError::InvalidZoomFactor
        );
        assert_eq!(controls.camera(), before);
    }

    #[test]
    fn multi_unit_orders_remain_transactional_and_core_validated() {
        let mut battle = sample_battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "selectReplace".to_owned(),
                    unit_ids: Some(vec!["attacker-a".to_owned(), "attacker-b".to_owned()]),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        let destination = BattlePoint::new(60_000, 60_000);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "moveSelected".to_owned(),
                    x_mm: Some(destination.x_mm),
                    y_mm: Some(destination.y_mm),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        for unit_id in ["attacker-a", "attacker-b"] {
            assert_eq!(
                battle
                    .units()
                    .iter()
                    .find(|unit| unit.id() == unit_id)
                    .unwrap()
                    .destination(),
                Some(BattlePoint::new(
                    if unit_id == "attacker-a" {
                        55_000
                    } else {
                        65_000
                    },
                    60_000
                ))
            );
        }
        let before = battle.clone();
        assert!(
            controls
                .apply_request(
                    &mut battle,
                    TacticalControlRequest {
                        kind: "moveSelected".to_owned(),
                        x_mm: Some(100_001),
                        y_mm: Some(50_000),
                        ..TacticalControlRequest::default()
                    },
                )
                .is_err()
        );
        assert_eq!(battle, before);
    }

    #[test]
    fn control_groups_and_autonomous_routing_reconcile_selection() {
        let mut battle = TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                TacticalUnit::new(
                    "formed",
                    BattleSide::Attacker,
                    80,
                    BattlePoint::new(20_000, 20_000),
                    Formation::Line { files: 20 },
                    1_000,
                ),
                TacticalUnit::new(
                    "routing",
                    BattleSide::Attacker,
                    80,
                    BattlePoint::new(49_500, 50_000),
                    Formation::Line { files: 1 },
                    1_000,
                ),
                TacticalUnit::new(
                    "defender",
                    BattleSide::Defender,
                    80,
                    BattlePoint::new(50_500, 50_000),
                    Formation::Line { files: 80 },
                    1_000,
                ),
            ],
        )
        .unwrap();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "selectReplace".to_owned(),
                    unit_ids: Some(vec!["formed".to_owned(), "routing".to_owned()]),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "assignControlGroup".to_owned(),
                    group: Some(1),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        battle
            .issue_engagement_order("defender", "routing")
            .unwrap();
        battle.advance_ticks(6 * TACTICAL_TICKS_PER_SECOND);
        assert!(
            battle
                .units()
                .iter()
                .find(|unit| unit.id() == "routing")
                .unwrap()
                .is_routed()
        );
        controls.sync_with_battle(&battle);
        assert_eq!(
            controls.selected_unit_ids().collect::<Vec<_>>(),
            vec!["formed"]
        );
        assert_eq!(controls.control_groups(), [(1, vec!["formed".to_owned()])]);
        controls.clear_selection();
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "recallControlGroup".to_owned(),
                    group: Some(1),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        assert_eq!(
            controls.selected_unit_ids().collect::<Vec<_>>(),
            vec!["formed"]
        );
    }

    #[test]
    fn ground_orders_follow_the_armed_attack_move_and_the_modifiers() {
        let mut battle = sample_battle();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        let point = BattlePoint::new(40_000, 30_000);
        for (shift, control, kind) in [
            (false, false, "moveSelected"),
            (true, false, "moveAndFaceSelected"),
            (false, true, "moveSelected"),
            (true, true, "moveSelected"),
        ] {
            let request = controls.ground_order(point, shift, control);
            assert_eq!(
                (request.kind.as_str(), request.queued),
                (kind, Some(control))
            );
            assert_eq!((request.x_mm, request.y_mm), (Some(40_000), Some(30_000)));
        }
        for request in [
            TacticalControlRequest {
                kind: "selectReplace".to_owned(),
                unit_ids: Some(vec!["attacker-a".to_owned()]),
                ..TacticalControlRequest::default()
            },
            TacticalControlRequest {
                kind: "armAttackMove".to_owned(),
                ..TacticalControlRequest::default()
            },
        ] {
            controls.apply_request(&mut battle, request).unwrap();
        }
        assert_eq!(
            controls.ground_order(point, true, false).kind,
            "attackMoveSelected"
        );
    }

    #[test]
    fn render_view_carries_selection_without_mutating_battle() {
        let mut battle = sample_battle();
        let before = battle.clone();
        let mut controls = TacticalControls::new(&battle, BattleSide::Attacker);
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "selectReplace".to_owned(),
                    unit_ids: Some(vec!["attacker-a".to_owned()]),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        controls
            .apply_request(
                &mut battle,
                TacticalControlRequest {
                    kind: "setOrderPreview".to_owned(),
                    active: Some(true),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        let snapshot = medieval_renderer::BattleRenderSnapshot::capture(
            &battle,
            &controls.render_view(&battle),
        );
        let selected = snapshot
            .units
            .iter()
            .find(|unit| unit.unit_id == "attacker-a")
            .unwrap();
        assert_eq!(battle, before);
        assert!(selected.selected);
        assert!(selected.order_preview);
    }
}
