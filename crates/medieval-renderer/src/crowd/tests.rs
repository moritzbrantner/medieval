use medieval_core::{
    BattlePoint, Facing, Formation, MovementOrder, TacticalBattle, TacticalUnit, UnitKind,
};

use super::*;
use crate::{RenderViewState, camera::Frustum, heraldry::HeraldryPackage, terrain::Ground};

/// Clips of plain lengths, so nothing here needs the kit.
fn clips() -> Clips {
    let mut clips = Clips::default();
    for figure in &mut clips.0 {
        for (number, clip) in figure.iter_mut().enumerate() {
            *clip = Clip {
                row: number as u32 * 100,
                seconds: 1.0,
                loops: true,
                ..Clip::default()
            };
        }
        for (act, speed) in [
            (Act::Walk, 1.3),
            (Act::Trot, 3.5),
            (Act::Canter, 5.0),
            (Act::Run, 4.5),
            (Act::Rout, 5.0),
            (Act::Charge, 8.0),
        ] {
            figure[act as usize].speed = speed;
        }
        for act in [Act::Attack, Act::Attack2, Act::Hit, Act::Shoot, Act::Death] {
            figure[act as usize].loops = false;
            figure[act as usize].strike = 0.4;
        }
    }
    clips
}

fn unit(id: &str, side: BattleSide, kind: UnitKind, soldiers: u16, x: u32, y: u32) -> TacticalUnit {
    TacticalUnit::new(
        id,
        side,
        soldiers,
        BattlePoint::new(x, y),
        Formation::Line { files: 8 },
        if kind == UnitKind::Knights { 400 } else { 200 },
    )
    .with_unit_kind(kind)
    .with_facing(if side == BattleSide::Attacker {
        Facing::east()
    } else {
        Facing::west()
    })
}

fn battle(units: Vec<TacticalUnit>) -> TacticalBattle {
    TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), units)
        .unwrap()
        .start()
}

/// Runs battle and crowd on, three frames a tick.
fn run(battle: &mut TacticalBattle, crowd: &mut Crowd, ticks: u32) -> BattleRenderSnapshot {
    let view = RenderViewState::fit(battle.battlefield());
    for _ in 0..ticks {
        battle.advance_ticks(1);
        for frame in 0..3 {
            let view = view.clone().with_tick_share(frame as f32 / 3.0);
            crowd.advance(&BattleRenderSnapshot::capture(battle, &view), 0.0);
        }
    }
    let snapshot = BattleRenderSnapshot::capture(battle, &view);
    crowd.advance(&snapshot, 0.0);
    snapshot
}

fn duel() -> TacticalBattle {
    let mut battle = battle(vec![
        unit(
            "a",
            BattleSide::Attacker,
            UnitKind::Spearmen,
            80,
            45_000,
            50_000,
        ),
        unit(
            "d",
            BattleSide::Defender,
            UnitKind::Spearmen,
            80,
            55_000,
            50_000,
        ),
    ]);
    battle.issue_engagement_order("a", "d").unwrap();
    battle.issue_engagement_order("d", "a").unwrap();
    battle
}

#[test]
fn men_march_with_their_unit_out_of_step_and_stand_in_their_places_again() {
    let mut battle = battle(vec![
        unit(
            "a",
            BattleSide::Attacker,
            UnitKind::Levy,
            40,
            20_000,
            50_000,
        ),
        unit("d", BattleSide::Defender, UnitKind::Levy, 8, 95_000, 95_000),
    ]);
    battle
        .issue_move_order(MovementOrder {
            unit_id: "a".to_owned(),
            destination: BattlePoint::new(45_000, 50_000),
        })
        .unwrap();
    let mut crowd = Crowd::new(clips());
    run(&mut battle, &mut crowd, 40);
    assert_eq!(crowd.doing(Act::Walk) + crowd.doing(Act::Run), 40);
    let men = &crowd.squads[0].men;
    // They look where they go, and no two feet meet the ground together.
    assert!(
        men.iter()
            .all(|man| (man.heading - std::f32::consts::FRAC_PI_2).abs() < 0.4)
    );
    let mut phases: Vec<_> = men.iter().map(|man| man.doing.seconds.fract()).collect();
    phases.sort_by(f32::total_cmp);
    assert!(phases[phases.len() * 3 / 4] - phases[phases.len() / 4] > 0.2);

    let snapshot = run(&mut battle, &mut crowd, 200);
    let squad = &crowd.squads[0];
    assert_eq!(crowd.doing(Act::Run) + crowd.doing(Act::Walk), 0);
    for (man, place) in squad.men.iter().zip(&snapshot.units[0].soldier_centers_mm) {
        let place = Vec2::new(place[0], place[2]) / 1_000.0;
        assert!(man.at.distance(place) < 0.8, "{} from {place}", man.at);
    }
}

#[test]
fn every_soldier_core_loses_lies_where_he_fell_and_the_ranks_close() {
    let mut battle = duel();
    let mut crowd = Crowd::new(clips());
    let snapshot = run(&mut battle, &mut crowd, 260);
    let living: usize = snapshot
        .units
        .iter()
        .map(|unit| usize::from(unit.soldiers))
        .sum();
    assert!(living < 160, "nobody fell");
    let [men, mounted, fallen] = crowd.count();
    assert_eq!([men as usize, mounted as usize], [living, 0]);
    assert_eq!(fallen as usize, 160 - living);
    assert!(crowd.fallen.iter().all(|body| matches!(
        body.doing.act,
        Act::Death | Act::Death2 | Act::Death3 | Act::Death4
    )));
    // Those left are at each other's throats, not in a drill.
    assert!(crowd.squads.iter().all(|squad| squad.contact));
    assert!(
        crowd
            .squads
            .iter()
            .flat_map(|squad| &squad.men)
            .any(|man| man.foe.is_some())
    );
}

#[test]
fn a_man_who_falls_leaves_his_place_to_the_man_behind() {
    let mut dice = Dice(7);
    let mut men: Vec<_> = (0..11)
        .map(|number| Man::new(Vec2::new(number as f32, 0.0), 0.0, &mut dice))
        .collect();
    close_ranks(&mut men, 1, 4);
    let from: Vec<_> = men.iter().map(|man| man.at.x as u32).collect();
    assert_eq!(from, [0, 5, 2, 3, 4, 9, 6, 7, 8, 10]);
}

#[test]
fn a_paused_battle_stands_still() {
    let mut battle = duel();
    let mut crowd = Crowd::new(clips());
    let snapshot = run(&mut battle, &mut crowd, 30);
    let before = format!("{:?}", crowd.squads);
    for second in 1..20 {
        crowd.advance(&snapshot, second as f32);
    }
    assert_eq!(format!("{:?}", crowd.squads), before);
}

#[test]
fn men_pass_the_wall_only_where_it_is_open() {
    let field = FlatBattlefield::new(100_000, 100_000);
    let mut battle = TacticalBattle::deploy_siege(
        field,
        vec![
            unit(
                "a",
                BattleSide::Attacker,
                UnitKind::Levy,
                80,
                30_000,
                50_000,
            ),
            unit("d", BattleSide::Defender, UnitKind::Levy, 8, 90_000, 90_000),
        ],
    )
    .unwrap()
    .start();
    battle.open_siege_gate().unwrap();
    battle
        .issue_move_order(MovementOrder {
            unit_id: "a".to_owned(),
            destination: BattlePoint::new(62_000, 50_000),
        })
        .unwrap();
    let mut crowd = Crowd::new(clips());
    let mut inside = 0;
    for _ in 0..400 {
        let snapshot = run(&mut battle, &mut crowd, 1);
        let siege = snapshot.siege.as_ref().unwrap();
        let (gate, wall) = (siege.gate, siege.wall_segments[0]);
        for man in &crowd.squads[0].men {
            let (x, y) = (man.at.x * 1_000.0, man.at.y * 1_000.0);
            if x > wall.min_x_mm as f32 && x < wall.max_x_mm as f32 {
                inside += 1;
                assert!(
                    y > gate.min_y_mm as f32 && y < gate.max_y_mm as f32,
                    "a man in the wall at {x}, {y}"
                );
            }
        }
    }
    assert!(inside > 0, "nobody went through the gate");
    assert!(crowd.squads[0].men.iter().all(|man| man.at.x > 51.0));
}

#[test]
fn core_kinds_and_factions_dress_the_men() {
    let mut units = Vec::new();
    for (number, kind) in [
        UnitKind::Levy,
        UnitKind::Spearmen,
        UnitKind::Archers,
        UnitKind::Knights,
    ]
    .into_iter()
    .enumerate()
    {
        let y = 20_000 + number as u32 * 18_000;
        // Neither the name nor the side says what a unit is.
        units.push(unit(
            &format!("knight-{number}"),
            BattleSide::Attacker,
            kind,
            6,
            30_000,
            y,
        ));
        units.push(unit(
            &format!("archer-{number}"),
            BattleSide::Defender,
            kind,
            6,
            70_000,
            y,
        ));
    }
    let battle = battle(units);
    let snapshot =
        BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
    let heraldry = HeraldryPackage::packaged()
        .unwrap()
        .side_codes(&snapshot.side_presentation);
    let mut crowd = Crowd::new(clips());
    crowd.advance(&snapshot, 0.0);
    let projection = snapshot
        .camera
        .projection_on_terrain(snapshot.battlefield, snapshot.terrain);
    let mut batches = SoldierBatches::default();
    crowd.draw(
        &View {
            ground: &Ground::new(snapshot.terrain, snapshot.battlefield),
            tan_half_fov: projection.tan_half_fov_y,
            frustum: &Frustum::new(projection, 1.6),
            heraldry,
            finest: 0,
        },
        &mut batches,
    );
    for levels in &batches.0 {
        let codes: Vec<_> = levels
            .iter()
            .flatten()
            .map(|man| man.look[0] as u32)
            .collect();
        assert_eq!(codes.len(), 12);
        for code in heraldry {
            assert_eq!(codes.iter().filter(|worn| **worn == code).count(), 6);
        }
    }
    assert_eq!(crowd.count(), [48, 12, 0]);
}
