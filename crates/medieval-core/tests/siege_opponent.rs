//! Acceptance for #128: the deterministic opponent plays sieges on either
//! side through the ordinary semantic orders.
//!
//! Fixtures: a closed gate (rams, ladders, gate assault, catapult fire and the
//! defender manning the threatened gate), a breached gate (both sides replan),
//! a contested objective (both sides fight for the capture area) and a staged
//! objective change (the attacker moves on to the next objective).

use medieval_core::{
    BattlePoint, BattleSide, BattlefieldLocation, FlatBattlefield, Formation, SiegeEngineKind,
    SiegeEngineSetup, SiegeEngineTarget, SiegeProfile, TACTICAL_TICKS_PER_SECOND, TacticalBattle,
    TacticalBattleState, TacticalUnit, UnitKind,
};
use serde_json::Value;

const FIELD: FlatBattlefield = FlatBattlefield::new(100_000, 100_000);
const ARCHER_RANGE_MM: u32 = 25_000;

fn unit(id: &str, side: BattleSide, x: u32, y: u32) -> TacticalUnit {
    TacticalUnit::new(
        id,
        side,
        100,
        BattlePoint::new(x, y),
        Formation::Line { files: 10 },
        1_000,
    )
}

fn units() -> Vec<TacticalUnit> {
    vec![
        unit("archers", BattleSide::Attacker, 10_000, 80_000).with_attack_range_mm(ARCHER_RANGE_MM),
        unit("foot", BattleSide::Attacker, 30_000, 20_000),
        unit("knights", BattleSide::Attacker, 30_000, 60_000).with_unit_kind(UnitKind::Knights),
        unit("ram-crew", BattleSide::Attacker, 30_000, 50_000),
        unit("catapult-crew", BattleSide::Attacker, 10_000, 20_000),
        unit("garrison-a", BattleSide::Defender, 70_000, 30_000),
        unit("garrison-b", BattleSide::Defender, 70_000, 70_000),
        unit("defender-archers", BattleSide::Defender, 90_000, 50_000)
            .with_attack_range_mm(ARCHER_RANGE_MM),
    ]
}

/// A siege on a 100 m square with a ram and a catapult. Stone walls: wall
/// x 49–51 m, gate y 45–55 m, single objective at (80 m, 50 m). The default
/// fixture is the forest clearing, with open ground in front of the wall.
fn siege_with(
    units: Vec<TacticalUnit>,
    location: BattlefieldLocation,
    profile: SiegeProfile,
) -> TacticalBattle {
    TacticalBattle::deploy_siege_with_engines(
        FIELD,
        units,
        location,
        profile,
        vec![
            SiegeEngineSetup {
                kind: SiegeEngineKind::BatteringRam,
                crew_unit_id: "ram-crew".to_owned(),
            },
            SiegeEngineSetup {
                kind: SiegeEngineKind::Catapult,
                crew_unit_id: "catapult-crew".to_owned(),
            },
        ],
    )
    .unwrap()
}

fn siege() -> TacticalBattle {
    siege_with(
        units(),
        BattlefieldLocation::ForestClearing,
        SiegeProfile::StoneWallsV1,
    )
}

fn find<'a>(battle: &'a TacticalBattle, id: &str) -> &'a TacticalUnit {
    battle.units().iter().find(|unit| unit.id() == id).unwrap()
}

fn inner_gate_post(battle: &TacticalBattle) -> BattlePoint {
    let gate = battle.siege_snapshot().unwrap().layout.gate;
    BattlePoint::new(gate.max_x_mm + 1, gate.center().y_mm)
}

fn objective_center(battle: &TacticalBattle) -> BattlePoint {
    battle.siege_snapshot().unwrap().active_objective().center
}

/// Places a unit at `point` with no pending orders, through the saved
/// document (the public persistence path).
fn place(battle: &mut TacticalBattle, id: &str, point: BattlePoint) {
    let mut document = serde_json::to_value(&*battle).unwrap();
    let unit = document["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|unit| unit["id"] == id)
        .expect("fixture unit exists");
    unit["position"] = serde_json::to_value(point).unwrap();
    unit["destination"] = Value::Null;
    *battle = serde_json::from_value(document).unwrap();
}

fn plan_both(battle: &mut TacticalBattle) {
    battle.plan_opponent_orders(BattleSide::Attacker).unwrap();
    battle.plan_opponent_orders(BattleSide::Defender).unwrap();
}

#[test]
fn closed_gate_attacker_chooses_legal_access_for_every_unit() {
    let mut battle = siege();
    battle.plan_opponent_orders(BattleSide::Attacker).unwrap();

    assert!(find(&battle, "ram-crew").is_attacking_gate());
    assert!(find(&battle, "knights").is_attacking_gate());
    assert_eq!(
        find(&battle, "foot").ladder_order(),
        Some(BattlePoint::new(50_000, 20_000)),
        "foot places its ladder on the nearer wall segment, level with itself"
    );
    assert!(!find(&battle, "foot").is_attacking_gate());
    assert_eq!(
        find(&battle, "catapult-crew").siege_engine_fire_target(),
        Some(&SiegeEngineTarget::Gate)
    );
    assert_eq!(
        find(&battle, "archers").engagement_target(),
        Some("garrison-b")
    );
}

#[test]
fn closed_gate_defender_mans_the_threatened_gate_and_the_objective() {
    let mut battle = siege();
    battle.plan_opponent_orders(BattleSide::Defender).unwrap();
    // No assault yet: the gate is not threatened, so the garrison holds the
    // objective.
    for id in ["garrison-a", "garrison-b"] {
        assert_eq!(
            find(&battle, id).destination(),
            Some(objective_center(&battle)),
            "{id}"
        );
    }

    battle.plan_opponent_orders(BattleSide::Attacker).unwrap();
    battle.plan_opponent_orders(BattleSide::Defender).unwrap();
    // Under assault the gate post comes first (equal distance, id order).
    assert_eq!(
        find(&battle, "garrison-a").destination(),
        Some(inner_gate_post(&battle))
    );
    assert_eq!(
        find(&battle, "garrison-b").destination(),
        Some(objective_center(&battle))
    );
    // Nothing within range: the archers hold rather than walk out.
    let archers = find(&battle, "defender-archers");
    assert_eq!(archers.engagement_target(), None);
    assert_eq!(archers.destination(), None);
}

#[test]
fn ladders_go_up_only_where_the_foot_is_open_ground() {
    // The mountain pass runs a river along the wall's outer face, crossable
    // only at two rows: the ladder goes up at the nearest of those.
    let mut battle = siege_with(
        units(),
        BattlefieldLocation::MountainPass,
        SiegeProfile::StoneWallsV1,
    );
    battle.plan_opponent_orders(BattleSide::Attacker).unwrap();
    let at = find(&battle, "foot")
        .ladder_order()
        .expect("a ladder goes up at a river crossing");
    assert_ne!(at.y_mm, 20_000, "the unit's own row is river bank");
    for _ in 0..1_200 {
        if !battle.siege_ladders().unwrap().is_empty() {
            break;
        }
        battle.advance_ticks(1);
    }
    assert_eq!(battle.siege_ladders().unwrap().len(), 1);
}

#[test]
fn a_placed_ladder_is_climbed_by_foot_and_its_top_is_held() {
    let mut battle = siege();
    battle.plan_opponent_orders(BattleSide::Attacker).unwrap();
    for _ in 0..600 {
        if battle.siege_ladders().unwrap().len() == 1 {
            break;
        }
        battle.advance_ticks(1);
    }
    let ladders = battle.siege_ladders().unwrap();
    assert_eq!(ladders.len(), 1, "the ordered ladder is placed");
    plan_both(&mut battle);
    assert_eq!(
        find(&battle, "foot").destination(),
        Some(objective_center(&battle)),
        "with a ladder up, the climber heads for the objective"
    );
    let top = BattlePoint::new(ladders[0].area.max_x_mm + 1, ladders[0].area.center().y_mm);
    assert_eq!(find(&battle, "garrison-a").destination(), Some(top));
}

#[test]
fn breached_gate_makes_both_sides_replan() {
    let mut battle = siege();
    plan_both(&mut battle);
    battle.destroy_siege_gate().unwrap();
    plan_both(&mut battle);

    let objective = objective_center(&battle);
    for id in ["foot", "knights", "ram-crew"] {
        let unit = find(&battle, id);
        assert!(!unit.is_attacking_gate(), "{id}");
        assert_eq!(unit.ladder_order(), None, "{id}");
        assert_eq!(unit.destination(), Some(objective), "{id}");
    }
    assert_eq!(
        find(&battle, "catapult-crew").siege_engine_fire_target(),
        Some(&SiegeEngineTarget::Unit("garrison-a".to_owned())),
        "with no gate left, the catapult fires at the nearest enemy in range"
    );
    assert_eq!(
        find(&battle, "garrison-a").destination(),
        Some(inner_gate_post(&battle))
    );
}

#[test]
fn contested_objective_is_fought_over_by_both_sides() {
    let mut battle = siege();
    battle.destroy_siege_gate().unwrap();
    let objective = objective_center(&battle);
    place(&mut battle, "foot", objective);
    place(
        &mut battle,
        "garrison-b",
        BattlePoint::new(objective.x_mm + 2_000, objective.y_mm),
    );
    place(&mut battle, "knights", BattlePoint::new(60_000, 20_000));
    plan_both(&mut battle);

    assert_eq!(
        find(&battle, "foot").engagement_target(),
        Some("garrison-b")
    );
    assert_eq!(
        find(&battle, "knights").engagement_target(),
        Some("garrison-b"),
        "inside the walls, attackers clear the contested objective first"
    );
    // Intruders take precedence: each gets the nearest free defender.
    assert_eq!(
        find(&battle, "garrison-b").engagement_target(),
        Some("foot")
    );
    assert_eq!(
        find(&battle, "garrison-a").engagement_target(),
        Some("knights")
    );
    assert_eq!(
        find(&battle, "defender-archers").engagement_target(),
        Some("foot")
    );
}

#[test]
fn captured_staged_objective_moves_the_attacker_on() {
    let mut battle = siege_with(
        units(),
        BattlefieldLocation::ForestClearing,
        SiegeProfile::StagedKeepV1,
    );
    battle.destroy_siege_gate().unwrap();
    battle.plan_opponent_orders(BattleSide::Attacker).unwrap();
    let objectives = battle.siege_objectives().unwrap();
    assert_eq!(
        find(&battle, "knights").destination(),
        Some(objectives[0].center)
    );

    let mut document = serde_json::to_value(&battle).unwrap();
    document["siege"]["objectiveCaptures"][0]["capturedBy"] = "attacker".into();
    document["siege"]["objectiveCaptures"][0]["progress"] = 1_000.into();
    battle = serde_json::from_value(document).unwrap();
    battle.plan_opponent_orders(BattleSide::Attacker).unwrap();
    assert_eq!(
        find(&battle, "knights").destination(),
        Some(objectives[1].center)
    );
}

#[test]
fn siege_plans_are_stable_and_idempotent() {
    let mut forward = siege();
    let mut reversed = siege_with(
        units().into_iter().rev().collect(),
        BattlefieldLocation::ForestClearing,
        SiegeProfile::StoneWallsV1,
    );
    for battle in [&mut forward, &mut reversed] {
        plan_both(battle);
    }
    let orders = |battle: &TacticalBattle| {
        let mut orders: Vec<_> = battle
            .units()
            .iter()
            .map(|unit| {
                (
                    unit.id().to_owned(),
                    unit.destination(),
                    unit.engagement_target().map(str::to_owned),
                    unit.is_attacking_gate(),
                    unit.ladder_order(),
                    unit.siege_engine_fire_target().cloned(),
                )
            })
            .collect();
        orders.sort_by(|left, right| left.0.cmp(&right.0));
        orders
    };
    assert_eq!(orders(&forward), orders(&reversed));

    let before = forward.clone();
    plan_both(&mut forward);
    assert_eq!(
        forward, before,
        "replanning an unchanged battle changes nothing"
    );
}

#[test]
fn ai_against_ai_siege_reaches_a_deterministic_finish() {
    let run = || {
        let mut battle = siege().start();
        let pulse = TACTICAL_TICKS_PER_SECOND;
        for _ in 0..30 * 60 {
            if !matches!(battle.state(), TacticalBattleState::Running) {
                break;
            }
            plan_both(&mut battle);
            battle.advance_ticks(pulse);
        }
        battle
    };
    let battle = run();
    assert!(
        matches!(battle.state(), TacticalBattleState::Finished { .. }),
        "an AI siege finishes within 30 minutes: {:?}",
        battle.state()
    );
    assert_eq!(battle, run());
}
