//! One desktop battle: core state, the player's controls and the tick clock.

use std::time::{Duration, Instant};

use medieval_controls::{TacticalControlRequest, TacticalControls};
use medieval_core::{
    BattlePoint, BattleSide, BattlefieldLocation, FlatBattlefield, Formation,
    TACTICAL_TICKS_PER_SECOND, TacticalBattle, TacticalBattleState, TacticalUnit,
};
use medieval_renderer::BattleRenderSnapshot;

use super::input::DesktopInputState;

pub(super) struct NativeBattleSession {
    pub(super) battle: TacticalBattle,
    pub(super) controls: TacticalControls,
    pub(super) player_side: BattleSide,
    pub(super) input: DesktopInputState,
    pub(super) last_tick_at: Option<Instant>,
    pub(super) tick_remainder: Duration,
}

impl NativeBattleSession {
    pub(super) fn advance_to(&mut self, now: Instant) {
        let Some(previous) = self.last_tick_at.replace(now) else {
            return;
        };
        if self.battle.state() == TacticalBattleState::Deployment {
            // No tick runs before the start, and the time spent deploying is
            // not owed to the simulation afterwards.
            self.tick_remainder = Duration::ZERO;
            return;
        }
        self.tick_remainder = self
            .tick_remainder
            .saturating_add(now.saturating_duration_since(previous))
            .min(Duration::from_secs(1));
        let tick_nanos = 1_000_000_000 / u64::from(TACTICAL_TICKS_PER_SECOND);
        let ticks = u32::try_from(self.tick_remainder.as_nanos() / u128::from(tick_nanos))
            .expect("a one-second frame interval fits in u32 ticks");
        self.tick_remainder -= Duration::from_nanos(u64::from(ticks) * tick_nanos);
        if self.battle.campaign_seed().is_some() {
            self.battle
                .advance_ticks_against_opponent(ticks, BattleSide::Defender)
                .expect("core opponent planning uses only valid active units");
        } else {
            self.battle.advance_ticks(ticks);
        }
        self.controls.sync_with_battle(&self.battle);
    }

    pub(super) fn snapshot(&self) -> BattleRenderSnapshot {
        BattleRenderSnapshot::project(&self.battle, &self.controls.render_view(&self.battle))
    }
}

pub(super) fn sample_session(location: BattlefieldLocation) -> NativeBattleSession {
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let battle = TacticalBattle::deploy_at_location(
        battlefield,
        vec![
            TacticalUnit::new(
                "attacker-spears",
                BattleSide::Attacker,
                80,
                BattlePoint::new(16_000, 50_000),
                Formation::Line { files: 20 },
                1_000,
            )
            .with_unit_kind(medieval_core::UnitKind::Spearmen),
            TacticalUnit::new(
                "defender-spears",
                BattleSide::Defender,
                80,
                BattlePoint::new(84_000, 50_000),
                Formation::Column { files: 16 },
                1_000,
            )
            .with_unit_kind(medieval_core::UnitKind::Spearmen),
        ],
        location,
    )
    .expect("native renderer sample battle is valid")
    .into_deployment()
    .expect("native renderer sample layout is legally deployed");
    let player_side = BattleSide::Attacker;
    let mut controls = TacticalControls::new(&battle, player_side);
    controls
        .apply_request(
            &mut battle.clone(),
            TacticalControlRequest {
                kind: "selectReplace".to_owned(),
                unit_ids: Some(vec!["attacker-spears".to_owned()]),
                ..TacticalControlRequest::default()
            },
        )
        .expect("sample attacker is controllable");
    controls
        .apply_request(
            &mut battle.clone(),
            TacticalControlRequest {
                kind: "setOrderPreview".to_owned(),
                active: Some(true),
                ..TacticalControlRequest::default()
            },
        )
        .expect("sample order preview is valid");

    NativeBattleSession {
        battle,
        controls,
        player_side,
        input: DesktopInputState::default(),
        last_tick_at: None,
        tick_remainder: Duration::ZERO,
    }
}

#[cfg(test)]
fn sample_snapshot() -> BattleRenderSnapshot {
    sample_session(BattlefieldLocation::MountainPass).snapshot()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_preview_snapshot_is_projected_from_medieval_core_and_controls() {
        let snapshot = sample_snapshot();

        assert_eq!(snapshot.tick, 0);
        assert_eq!(snapshot.units.len(), 2);
        assert_eq!(snapshot.units[0].unit_id, "attacker-spears");
        assert!(snapshot.units[0].selected);
        assert!(snapshot.units[0].order_preview);
        assert_eq!(snapshot.units[1].unit_id, "defender-spears");
    }

    #[test]
    fn native_preview_uses_the_selected_core_battlefield() {
        let snapshot = sample_session(BattlefieldLocation::RiverFord).snapshot();

        assert_eq!(snapshot.terrain.location(), BattlefieldLocation::RiverFord);
        assert!(!snapshot.river_cells.is_empty());
    }

    #[test]
    fn native_preview_presents_the_battlefield_default_atmosphere() {
        let package = medieval_renderer::AtmospherePackage::packaged();
        for location in BattlefieldLocation::ALL {
            let snapshot = sample_session(location).snapshot();
            assert_eq!(snapshot.atmosphere, package.default_for(location));
        }
    }

    #[test]
    fn native_session_reprojects_changed_rust_control_state() {
        let mut session = sample_session(BattlefieldLocation::MountainPass);
        let battle_before = session.battle.clone();
        let before = session.snapshot();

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
        session
            .controls
            .apply_request(
                &mut session.battle,
                TacticalControlRequest {
                    kind: "panCamera".to_owned(),
                    delta_x_mm: Some(5_000.0),
                    delta_y_mm: Some(0.0),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
        let after = session.snapshot();

        assert_eq!(session.battle, battle_before);
        assert_ne!(before.camera, after.camera);
        assert!(before.units[0].selected);
        assert!(!after.units[0].selected);
    }

    #[test]
    fn native_campaign_clock_assigns_defender_orders() {
        let mut campaign = medieval_core::new_campaign();
        campaign.move_army("england-main", "paris").unwrap();
        let battle = TacticalBattle::from_campaign_seed(
            FlatBattlefield::new(120_000, 80_000),
            campaign.pending_tactical_battle_seed().unwrap(),
        )
        .unwrap();
        let mut session = NativeBattleSession {
            controls: TacticalControls::new(&battle, BattleSide::Attacker),
            battle,
            player_side: BattleSide::Attacker,
            input: DesktopInputState::default(),
            last_tick_at: None,
            tick_remainder: Duration::ZERO,
        };
        let start = Instant::now();
        session.advance_to(start);
        session.advance_to(start + Duration::from_secs(1));
        assert!(
            session
                .battle
                .units()
                .iter()
                .filter(|unit| unit.side() == BattleSide::Defender)
                .all(|unit| unit.engagement_target().is_some())
        );
    }

    #[test]
    fn native_campaign_battles_do_not_depend_on_frame_timing() {
        let mut campaign = medieval_core::new_campaign();
        campaign.move_army("england-main", "paris").unwrap();
        let seed = campaign.pending_tactical_battle_seed().unwrap();
        let play = |frame: Duration| {
            let mut battle = TacticalBattle::from_campaign_seed(
                FlatBattlefield::new(120_000, 80_000),
                seed.clone(),
            )
            .unwrap();
            // Send every attacker across the field so the nearest enemy, and
            // with it the opponent's plan, keeps changing.
            let attackers: Vec<_> = battle
                .units()
                .iter()
                .filter(|unit| unit.side() == BattleSide::Attacker)
                .map(|unit| unit.id().to_owned())
                .collect();
            let target = battle
                .units()
                .iter()
                .find(|unit| unit.side() == BattleSide::Defender)
                .unwrap()
                .id()
                .to_owned();
            for id in attackers {
                battle.issue_engagement_order(&id, &target).unwrap();
            }
            let mut session = NativeBattleSession {
                controls: TacticalControls::new(&battle, BattleSide::Attacker),
                battle,
                player_side: BattleSide::Attacker,
                input: DesktopInputState::default(),
                last_tick_at: None,
                tick_remainder: Duration::ZERO,
            };
            let start = Instant::now();
            let end = Duration::from_secs(63);
            let mut at = Duration::ZERO;
            while at < end {
                session.advance_to(start + at);
                at += frame;
            }
            session.advance_to(start + end);
            session.battle
        };
        let smooth = play(Duration::from_millis(50));
        for slow in [350, 700, 900] {
            assert_eq!(
                play(Duration::from_millis(slow)),
                smooth,
                "{slow} ms frames"
            );
        }
    }

    #[test]
    fn native_campaign_knights_render_through_the_cavalry_package() {
        let mut campaign = medieval_core::new_campaign();
        campaign.move_army("england-main", "paris").unwrap();
        let battle = TacticalBattle::from_campaign_seed(
            FlatBattlefield::new(120_000, 80_000),
            campaign.pending_tactical_battle_seed().unwrap(),
        )
        .unwrap();
        let session = NativeBattleSession {
            controls: TacticalControls::new(&battle, BattleSide::Attacker),
            battle,
            player_side: BattleSide::Attacker,
            input: DesktopInputState::default(),
            last_tick_at: None,
            tick_remainder: Duration::ZERO,
        };
        let snapshot = session.snapshot();
        assert!(
            snapshot.units.iter().any(|unit| unit.unit_kind
                == Some(medieval_core::UnitKind::Knights)
                && !unit.soldier_centers_mm.is_empty()),
            "the campaign battle fields a knight formation"
        );
        assert_eq!(
            medieval_renderer::CavalryPackage::packaged(),
            medieval_renderer::CavalryPackage::HorseAndRider
        );
    }

    fn start_battle(session: &mut NativeBattleSession) {
        session
            .controls
            .apply_request(
                &mut session.battle,
                TacticalControlRequest {
                    kind: "startBattle".to_owned(),
                    ..TacticalControlRequest::default()
                },
            )
            .unwrap();
    }

    #[test]
    fn native_battles_open_in_deployment_and_start_once_through_shared_controls() {
        let mut session = sample_session(BattlefieldLocation::ForestClearing);
        assert_eq!(session.battle.state(), TacticalBattleState::Deployment);
        let start = Instant::now();
        session.advance_to(start);
        session.advance_to(start + Duration::from_secs(1));
        assert_eq!(session.battle.tick(), 0, "no tick runs during deployment");
        assert_eq!(session.tick_remainder, Duration::ZERO);

        start_battle(&mut session);
        assert_eq!(session.battle.state(), TacticalBattleState::Running);
        assert!(
            session
                .controls
                .apply_request(
                    &mut session.battle,
                    TacticalControlRequest {
                        kind: "startBattle".to_owned(),
                        ..TacticalControlRequest::default()
                    },
                )
                .is_err(),
            "a second start is refused"
        );
        session.advance_to(start + Duration::from_millis(1_100));
        assert_eq!(session.battle.tick(), 2, "deployment time is not replayed");
    }

    #[test]
    fn native_campaign_battle_opens_in_a_legal_deployment() {
        let mut campaign = medieval_core::new_campaign();
        campaign.move_army("england-main", "paris").unwrap();
        let battle = TacticalBattle::from_campaign_seed(
            FlatBattlefield::new(120_000, 80_000),
            campaign.pending_tactical_battle_seed().unwrap(),
        )
        .unwrap()
        .into_deployment()
        .unwrap();
        let mut session = NativeBattleSession {
            controls: TacticalControls::new(&battle, BattleSide::Attacker),
            battle,
            player_side: BattleSide::Attacker,
            input: DesktopInputState::default(),
            last_tick_at: None,
            tick_remainder: Duration::ZERO,
        };
        let start = Instant::now();
        session.advance_to(start);
        session.advance_to(start + Duration::from_secs(1));
        assert_eq!(session.battle.tick(), 0);
        assert!(
            session
                .battle
                .units()
                .iter()
                .all(|unit| unit.engagement_target().is_none())
        );
        start_battle(&mut session);
        session.advance_to(start + Duration::from_secs(2));
        assert!(
            session
                .battle
                .units()
                .iter()
                .filter(|unit| unit.side() == BattleSide::Defender)
                .all(|unit| unit.engagement_target().is_some())
        );
    }

    #[test]
    fn native_clock_preserves_fractional_ticks() {
        let mut session = sample_session(BattlefieldLocation::MountainPass);
        start_battle(&mut session);
        let start = Instant::now();
        session.advance_to(start);
        assert_eq!(session.battle.tick(), 0);
        session.advance_to(start + Duration::from_millis(125));
        assert_eq!(session.battle.tick(), 2);
        session.advance_to(start + Duration::from_millis(150));
        assert_eq!(session.battle.tick(), 3);
        assert_eq!(session.tick_remainder, Duration::ZERO);
    }
}
