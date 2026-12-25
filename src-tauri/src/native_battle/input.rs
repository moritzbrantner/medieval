//! Turns desktop keys and pointer gestures into battle controls.

use medieval_controls::{
    PointerModifiers, PointerPosition, TacticalControlError, TacticalControlRequest,
    TacticalControls,
};
use medieval_core::TacticalBattle;
use serde::Deserialize;

mod hooks;

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub use hooks::install_browser_input_listener;
#[cfg(target_os = "linux")]
pub use hooks::install_linux_input;

const CAMERA_ZOOM_FACTOR: f32 = 1.15;
const DRAG_THRESHOLD_NORMALIZED: f64 = 0.02;

#[cfg(any(target_os = "windows", target_os = "macos", test))]
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BrowserInputEnvelope {
    pub sequence: u64,
    #[serde(flatten)]
    pub input: DesktopInput,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DesktopInput {
    KeyDown {
        code: String,
        #[serde(flatten)]
        modifiers: PointerModifiers,
    },
    PointerDown {
        button: PointerButton,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(flatten)]
        modifiers: PointerModifiers,
    },
    PointerUp {
        button: PointerButton,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(flatten)]
        modifiers: PointerModifiers,
    },
    Wheel {
        delta_y: f64,
    },
}

#[derive(Copy, Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PointerButton {
    Primary,
    Secondary,
}

#[derive(Copy, Clone, Debug, PartialEq)]
struct PointerGesture {
    button: PointerButton,
    start: PointerPosition,
    modifiers: PointerModifiers,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopInputState {
    pointer_gesture: Option<PointerGesture>,
    #[cfg(any(target_os = "windows", target_os = "macos", test))]
    next_browser_sequence: u64,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct InputOutcome {
    pub close_requested: bool,
}

impl DesktopInputState {
    pub fn reset_browser_sequence(&mut self) {
        self.pointer_gesture = None;
        #[cfg(any(target_os = "windows", target_os = "macos", test))]
        {
            self.next_browser_sequence = 1;
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos", test))]
    fn apply_browser(
        &mut self,
        battle: &mut TacticalBattle,
        controls: &mut TacticalControls,
        envelope: BrowserInputEnvelope,
    ) -> Result<InputOutcome, String> {
        if envelope.sequence != self.next_browser_sequence {
            return Err(format!(
                "desktop tactical input sequence mismatch: expected {}, received {}",
                self.next_browser_sequence, envelope.sequence
            ));
        }
        self.next_browser_sequence = self.next_browser_sequence.saturating_add(1);
        self.apply(battle, controls, envelope.input)
    }

    pub fn apply(
        &mut self,
        battle: &mut TacticalBattle,
        controls: &mut TacticalControls,
        input: DesktopInput,
    ) -> Result<InputOutcome, String> {
        match input {
            DesktopInput::KeyDown { code, modifiers } => {
                self.apply_key(battle, controls, code.as_str(), modifiers)
            }
            DesktopInput::PointerDown {
                button,
                x,
                y,
                width,
                height,
                modifiers,
            } => self.pointer_down(
                battle,
                controls,
                button,
                PointerPosition::new(x, y, width, height)?,
                modifiers,
            ),
            DesktopInput::PointerUp {
                button,
                x,
                y,
                width,
                height,
                modifiers,
            } => self.pointer_up(
                battle,
                controls,
                button,
                PointerPosition::new(x, y, width, height)?,
                modifiers,
            ),
            DesktopInput::Wheel { delta_y } => {
                if !delta_y.is_finite() {
                    return Err("desktop tactical wheel delta must be finite".to_owned());
                }
                if delta_y != 0.0 {
                    apply_control(
                        battle,
                        controls,
                        TacticalControlRequest {
                            kind: "zoomCamera".to_owned(),
                            factor: Some(if delta_y < 0.0 {
                                CAMERA_ZOOM_FACTOR
                            } else {
                                1.0 / CAMERA_ZOOM_FACTOR
                            }),
                            ..TacticalControlRequest::default()
                        },
                    )?;
                }
                Ok(InputOutcome::default())
            }
        }
    }

    fn apply_key(
        &mut self,
        battle: &mut TacticalBattle,
        controls: &mut TacticalControls,
        code: &str,
        modifiers: PointerModifiers,
    ) -> Result<InputOutcome, String> {
        if code == "Escape" {
            self.pointer_gesture = None;
            return Ok(InputOutcome {
                close_requested: true,
            });
        }

        let battlefield = battle.battlefield();
        let camera = controls.render_view(battle).camera;
        let step = camera.pan_step_mm(battlefield);
        let request = match code {
            "ArrowLeft" => Some(pan_request(-step, 0.0)),
            "ArrowRight" => Some(pan_request(step, 0.0)),
            "ArrowUp" => Some(pan_request(0.0, -step)),
            "ArrowDown" => Some(pan_request(0.0, step)),
            "Equal" | "NumpadAdd" => Some(TacticalControlRequest {
                kind: "zoomCamera".to_owned(),
                factor: Some(CAMERA_ZOOM_FACTOR),
                ..TacticalControlRequest::default()
            }),
            "Minus" | "NumpadSubtract" => Some(TacticalControlRequest {
                kind: "zoomCamera".to_owned(),
                factor: Some(1.0 / CAMERA_ZOOM_FACTOR),
                ..TacticalControlRequest::default()
            }),
            "Space" => Some(TacticalControlRequest {
                kind: "fitCamera".to_owned(),
                ..TacticalControlRequest::default()
            }),
            "KeyR" => Some(TacticalControlRequest {
                kind: "withdraw".to_owned(),
                ..TacticalControlRequest::default()
            }),
            // The minimal desktop Start control: the shared Rust start, so a
            // second press is refused exactly as in the browser.
            "Enter" | "NumpadEnter" => Some(TacticalControlRequest {
                kind: "startBattle".to_owned(),
                ..TacticalControlRequest::default()
            }),
            "KeyF" => Some(TacticalControlRequest {
                kind: "armAttackMove".to_owned(),
                ..TacticalControlRequest::default()
            }),
            "KeyQ" | "KeyE" => Some(TacticalControlRequest {
                kind: "turnSelected".to_owned(),
                quarter_turns: Some(if code == "KeyQ" { -1 } else { 1 }),
                ..TacticalControlRequest::default()
            }),
            "KeyS" => Some(TacticalControlRequest {
                kind: "stopSelected".to_owned(),
                ..TacticalControlRequest::default()
            }),
            _ => digit_from_code(code).map(|group| TacticalControlRequest {
                kind: if modifiers.control {
                    "assignControlGroup"
                } else {
                    "recallControlGroup"
                }
                .to_owned(),
                group: Some(group),
                additive: (!modifiers.control).then_some(modifiers.shift),
                ..TacticalControlRequest::default()
            }),
        };
        if let Some(request) = request {
            apply_control_ignoring_empty_selection(battle, controls, request)?;
        }
        Ok(InputOutcome::default())
    }

    fn pointer_down(
        &mut self,
        battle: &mut TacticalBattle,
        controls: &mut TacticalControls,
        button: PointerButton,
        position: PointerPosition,
        modifiers: PointerModifiers,
    ) -> Result<InputOutcome, String> {
        self.pointer_gesture = Some(PointerGesture {
            button,
            start: position,
            modifiers,
        });
        if button == PointerButton::Secondary {
            apply_control(
                battle,
                controls,
                TacticalControlRequest {
                    kind: "setOrderPreview".to_owned(),
                    active: Some(true),
                    ..TacticalControlRequest::default()
                },
            )?;
        }
        Ok(InputOutcome::default())
    }

    fn pointer_up(
        &mut self,
        battle: &mut TacticalBattle,
        controls: &mut TacticalControls,
        button: PointerButton,
        position: PointerPosition,
        modifiers: PointerModifiers,
    ) -> Result<InputOutcome, String> {
        let gesture = self.pointer_gesture.take();
        if button == PointerButton::Secondary {
            apply_control(
                battle,
                controls,
                TacticalControlRequest {
                    kind: "setOrderPreview".to_owned(),
                    active: Some(false),
                    ..TacticalControlRequest::default()
                },
            )?;
        }
        let Some(gesture) = gesture.filter(|gesture| gesture.button == button) else {
            return Ok(InputOutcome::default());
        };
        let effective_modifiers = if gesture.modifiers == modifiers {
            modifiers
        } else {
            gesture.modifiers
        };
        match button {
            PointerButton::Primary => self.finish_primary_pointer(
                battle,
                controls,
                gesture.start,
                position,
                effective_modifiers,
            )?,
            PointerButton::Secondary => {
                if let Some(request) =
                    controls.secondary_click(battle, position, effective_modifiers)
                {
                    apply_control_ignoring_empty_selection(battle, controls, request)?;
                }
            }
        }
        Ok(InputOutcome::default())
    }

    fn finish_primary_pointer(
        &mut self,
        battle: &mut TacticalBattle,
        controls: &mut TacticalControls,
        start: PointerPosition,
        end: PointerPosition,
        modifiers: PointerModifiers,
    ) -> Result<(), String> {
        let dragged = ((end.x / end.width) - (start.x / start.width))
            .abs()
            .max(((end.y / end.height) - (start.y / start.height)).abs())
            >= DRAG_THRESHOLD_NORMALIZED;
        let request = if dragged {
            controls.primary_drag(battle, start, end, modifiers)
        } else {
            controls.primary_click(battle, end, modifiers)
        };
        match request {
            Some(request) => apply_control(battle, controls, request),
            None => Ok(()),
        }
    }
}

fn pan_request(delta_x_mm: f32, delta_z_mm: f32) -> TacticalControlRequest {
    TacticalControlRequest {
        kind: "panCamera".to_owned(),
        delta_x_mm: Some(delta_x_mm),
        delta_y_mm: Some(delta_z_mm),
        ..TacticalControlRequest::default()
    }
}

fn digit_from_code(code: &str) -> Option<u8> {
    let suffix = code.strip_prefix("Digit")?;
    if suffix.len() != 1 {
        return None;
    }
    suffix.as_bytes()[0]
        .checked_sub(b'0')
        .filter(|digit| *digit <= 9)
}

fn apply_control(
    battle: &mut TacticalBattle,
    controls: &mut TacticalControls,
    request: TacticalControlRequest,
) -> Result<(), String> {
    controls
        .apply_request(battle, request)
        .map_err(|error| error.to_string())
}

fn apply_control_ignoring_empty_selection(
    battle: &mut TacticalBattle,
    controls: &mut TacticalControls,
    request: TacticalControlRequest,
) -> Result<(), String> {
    match controls.apply_request(battle, request) {
        Ok(()) | Err(TacticalControlError::NoUnitsSelected) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use medieval_core::{
        BattlePoint, BattleSide, FlatBattlefield, Formation, TacticalBattleState, TacticalUnit,
    };

    use super::{super::session::NativeBattleSession, *};

    fn unit(id: &str, side: BattleSide, x_mm: u32, y_mm: u32) -> TacticalUnit {
        TacticalUnit::new(
            id,
            side,
            80,
            BattlePoint::new(x_mm, y_mm),
            Formation::Line { files: 20 },
            1_000,
        )
    }

    fn session() -> NativeBattleSession {
        let battle = TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit("attacker-a", BattleSide::Attacker, 30_000, 50_000),
                unit("attacker-b", BattleSide::Attacker, 45_000, 60_000),
                unit("defender", BattleSide::Defender, 70_000, 50_000),
            ],
        )
        .unwrap();
        NativeBattleSession::for_player(battle)
    }

    fn pointer(x: f64, y: f64) -> PointerPosition {
        PointerPosition::new(x, y, 1_000.0, 1_000.0).unwrap()
    }

    fn pointer_for_unit(session: &NativeBattleSession, unit_id: &str) -> PointerPosition {
        let snapshot = session.snapshot();
        let rendered = snapshot
            .units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .unwrap();
        let [x, y] = snapshot
            .camera
            .project_world_point_on_terrain(
                snapshot.battlefield,
                snapshot.terrain,
                rendered.interaction_anchor_mm(),
                1_000.0,
                1_000.0,
            )
            .unwrap();
        pointer(f64::from(x), f64::from(y))
    }

    fn pointer_for_ground(session: &NativeBattleSession, point: BattlePoint) -> PointerPosition {
        let camera = session.controls.render_view(&session.battle).camera;
        let [x, y] = camera
            .project_ground_point_on_terrain(
                session.battle.battlefield(),
                session.battle.terrain(),
                point,
                1_000.0,
                1_000.0,
            )
            .unwrap();
        pointer(f64::from(x), f64::from(y))
    }

    fn click(
        input: &mut DesktopInputState,
        session: &mut NativeBattleSession,
        button: PointerButton,
        sample: PointerPosition,
    ) {
        for down in [true, false] {
            let event = if down {
                DesktopInput::PointerDown {
                    button,
                    x: sample.x,
                    y: sample.y,
                    width: sample.width,
                    height: sample.height,
                    modifiers: PointerModifiers::default(),
                }
            } else {
                DesktopInput::PointerUp {
                    button,
                    x: sample.x,
                    y: sample.y,
                    width: sample.width,
                    height: sample.height,
                    modifiers: PointerModifiers::default(),
                }
            };
            input
                .apply(&mut session.battle, &mut session.controls, event)
                .unwrap();
        }
    }

    #[test]
    fn native_turn_and_shift_move_use_shared_core_formation_orders() {
        let mut session = session();
        let mut input = DesktopInputState::default();
        let sample = pointer_for_unit(&session, "attacker-a");
        click(&mut input, &mut session, PointerButton::Primary, sample);
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::KeyDown {
                    code: "KeyQ".into(),
                    modifiers: PointerModifiers::default(),
                },
            )
            .unwrap();
        let facing = medieval_core::Facing::new(0, -1).unwrap();
        assert_eq!(
            session
                .battle
                .units()
                .iter()
                .find(|unit| unit.id() == "attacker-a")
                .unwrap()
                .facing(),
            Some(facing)
        );
        let sample = pointer_for_ground(&session, BattlePoint::new(22_000, 30_000));
        for down in [true, false] {
            let modifiers = PointerModifiers {
                shift: true,
                ..PointerModifiers::default()
            };
            let event = if down {
                DesktopInput::PointerDown {
                    button: PointerButton::Secondary,
                    x: sample.x,
                    y: sample.y,
                    width: sample.width,
                    height: sample.height,
                    modifiers,
                }
            } else {
                DesktopInput::PointerUp {
                    button: PointerButton::Secondary,
                    x: sample.x,
                    y: sample.y,
                    width: sample.width,
                    height: sample.height,
                    modifiers,
                }
            };
            input
                .apply(&mut session.battle, &mut session.controls, event)
                .unwrap();
        }
        for _ in 0..100 {
            if session
                .battle
                .units()
                .iter()
                .find(|unit| unit.id() == "attacker-a")
                .unwrap()
                .destination()
                .is_none()
            {
                break;
            }
            session.battle.advance_ticks(1);
        }
        let unit = session
            .battle
            .units()
            .iter()
            .find(|unit| unit.id() == "attacker-a")
            .unwrap();
        assert_eq!(unit.destination(), None);
        assert_eq!(unit.facing(), Some(facing));
    }

    #[test]
    fn native_attack_move_and_ctrl_waypoints_clear_on_stop() {
        let mut session = session();
        let mut input = DesktopInputState::default();
        let sample = pointer_for_unit(&session, "attacker-a");
        click(&mut input, &mut session, PointerButton::Primary, sample);
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::KeyDown {
                    code: "KeyF".into(),
                    modifiers: PointerModifiers::default(),
                },
            )
            .unwrap();
        assert!(session.controls.attack_move_armed());
        let sample = pointer_for_ground(&session, BattlePoint::new(70_000, 50_000));
        click(&mut input, &mut session, PointerButton::Secondary, sample);
        assert!(!session.controls.attack_move_armed());
        let sample = pointer_for_ground(&session, BattlePoint::new(80_000, 70_000));
        for down in [true, false] {
            let modifiers = PointerModifiers {
                control: true,
                ..PointerModifiers::default()
            };
            let event = if down {
                DesktopInput::PointerDown {
                    button: PointerButton::Secondary,
                    x: sample.x,
                    y: sample.y,
                    width: sample.width,
                    height: sample.height,
                    modifiers,
                }
            } else {
                DesktopInput::PointerUp {
                    button: PointerButton::Secondary,
                    x: sample.x,
                    y: sample.y,
                    width: sample.width,
                    height: sample.height,
                    modifiers,
                }
            };
            input
                .apply(&mut session.battle, &mut session.controls, event)
                .unwrap();
        }
        let unit = session
            .battle
            .units()
            .iter()
            .find(|unit| unit.id() == "attacker-a")
            .unwrap();
        assert_eq!(
            unit.movement_mode(),
            medieval_core::MovementMode::AttackMove
        );
        assert_eq!(unit.queued_movements().len(), 1);
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::KeyDown {
                    code: "KeyS".into(),
                    modifiers: PointerModifiers::default(),
                },
            )
            .unwrap();
        let unit = session
            .battle
            .units()
            .iter()
            .find(|unit| unit.id() == "attacker-a")
            .unwrap();
        assert_eq!(unit.destination(), None);
        assert!(unit.queued_movements().is_empty());
        assert_eq!(unit.movement_mode(), medieval_core::MovementMode::March);
    }

    #[test]
    fn click_and_drag_selection_follow_projected_unit_anchors() {
        let mut session = session();
        let mut input = DesktopInputState::default();
        let attacker_a = pointer_for_unit(&session, "attacker-a");
        click(&mut input, &mut session, PointerButton::Primary, attacker_a);
        let snapshot = session.snapshot();
        assert!(
            snapshot
                .units
                .iter()
                .find(|unit| unit.unit_id == "attacker-a")
                .unwrap()
                .selected
        );

        let first = pointer_for_unit(&session, "attacker-a");
        let second = pointer_for_unit(&session, "attacker-b");
        let start = PointerPosition::new(
            first.x.min(second.x) - 20.0,
            first.y.min(second.y) - 20.0,
            1_000.0,
            1_000.0,
        )
        .unwrap();
        let end = PointerPosition::new(
            first.x.max(second.x) + 20.0,
            first.y.max(second.y) + 20.0,
            1_000.0,
            1_000.0,
        )
        .unwrap();
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::PointerDown {
                    button: PointerButton::Primary,
                    x: start.x,
                    y: start.y,
                    width: start.width,
                    height: start.height,
                    modifiers: PointerModifiers::default(),
                },
            )
            .unwrap();
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::PointerUp {
                    button: PointerButton::Primary,
                    x: end.x,
                    y: end.y,
                    width: end.width,
                    height: end.height,
                    modifiers: PointerModifiers::default(),
                },
            )
            .unwrap();
        let snapshot = session.snapshot();
        assert!(
            snapshot
                .units
                .iter()
                .find(|unit| unit.unit_id == "attacker-a")
                .unwrap()
                .selected
        );
        assert!(
            snapshot
                .units
                .iter()
                .find(|unit| unit.unit_id == "attacker-b")
                .unwrap()
                .selected
        );
    }

    #[test]
    fn right_click_moves_or_engages_using_the_visible_projection() {
        let mut session = session();
        session
            .controls
            .apply_request(
                &mut session.battle,
                TacticalControlRequest {
                    kind: "selectReplace".to_owned(),
                    unit_ids: Some(vec!["attacker-a".to_owned()]),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        let mut input = DesktopInputState::default();
        let destination = BattlePoint::new(55_000, 45_000);
        let ground = pointer_for_ground(&session, destination);
        click(&mut input, &mut session, PointerButton::Secondary, ground);
        assert_eq!(
            session
                .battle
                .units()
                .iter()
                .find(|unit| unit.id() == "attacker-a")
                .unwrap()
                .destination(),
            Some(destination)
        );

        let defender = pointer_for_unit(&session, "defender");
        click(&mut input, &mut session, PointerButton::Secondary, defender);
        assert_eq!(
            session
                .battle
                .units()
                .iter()
                .find(|unit| unit.id() == "attacker-a")
                .unwrap()
                .engagement_target(),
            Some("defender")
        );
    }

    #[test]
    fn enter_is_the_minimal_desktop_start_control() {
        let mut session = session();
        session.battle = TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit("attacker-a", BattleSide::Attacker, 15_000, 50_000),
                unit("defender", BattleSide::Defender, 85_000, 50_000),
            ],
        )
        .unwrap()
        .into_deployment()
        .unwrap();
        let mut input = DesktopInputState::default();
        let enter = || DesktopInput::KeyDown {
            code: "Enter".to_owned(),
            modifiers: PointerModifiers::default(),
        };
        input
            .apply(&mut session.battle, &mut session.controls, enter())
            .unwrap();
        assert_eq!(session.battle.state(), TacticalBattleState::Running);
        assert_eq!(session.battle.tick(), 0);
        let started = session.battle.clone();
        assert!(
            input
                .apply(&mut session.battle, &mut session.controls, enter(),)
                .is_err(),
            "Rust refuses a second start"
        );
        assert_eq!(session.battle, started);
    }

    #[test]
    fn keyboard_camera_groups_and_escape_map_to_semantic_controls() {
        let mut session = session();
        let mut input = DesktopInputState::default();
        let before = session.controls.render_view(&session.battle).camera;
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::KeyDown {
                    code: "ArrowRight".to_owned(),
                    modifiers: PointerModifiers::default(),
                },
            )
            .unwrap();
        assert!(
            session
                .controls
                .render_view(&session.battle)
                .camera
                .target_x_mm()
                > before.target_x_mm()
        );

        session
            .controls
            .apply_request(
                &mut session.battle,
                TacticalControlRequest {
                    kind: "selectReplace".to_owned(),
                    unit_ids: Some(vec!["attacker-a".to_owned()]),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::KeyDown {
                    code: "Digit1".to_owned(),
                    modifiers: PointerModifiers {
                        control: true,
                        shift: false,
                    },
                },
            )
            .unwrap();
        session
            .controls
            .apply_request(
                &mut session.battle,
                TacticalControlRequest {
                    kind: "clearSelection".to_owned(),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        input
            .apply(
                &mut session.battle,
                &mut session.controls,
                DesktopInput::KeyDown {
                    code: "Digit1".to_owned(),
                    modifiers: PointerModifiers::default(),
                },
            )
            .unwrap();
        let snapshot = session.snapshot();
        assert!(
            snapshot
                .units
                .iter()
                .find(|unit| unit.unit_id == "attacker-a")
                .unwrap()
                .selected
        );
        assert!(
            input
                .apply(
                    &mut session.battle,
                    &mut session.controls,
                    DesktopInput::KeyDown {
                        code: "Escape".to_owned(),
                        modifiers: PointerModifiers::default(),
                    },
                )
                .unwrap()
                .close_requested
        );
    }

    #[test]
    fn browser_input_is_fail_closed_and_ordered() {
        let mut session = session();
        session.input.reset_browser_sequence();
        let first = BrowserInputEnvelope {
            sequence: 1,
            input: DesktopInput::Wheel { delta_y: -1.0 },
        };
        let skipped = BrowserInputEnvelope {
            sequence: 3,
            input: DesktopInput::Wheel { delta_y: -1.0 },
        };
        let NativeBattleSession {
            battle,
            controls,
            input,
            ..
        } = &mut session;
        input.apply_browser(battle, controls, first).unwrap();
        assert!(input.apply_browser(battle, controls, skipped).is_err());
    }
}
