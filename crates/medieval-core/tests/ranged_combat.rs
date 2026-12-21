use medieval_core::{
    BattlePoint, BattleSide, FlatBattlefield, Formation, RangedShot, RangedShotKind,
    TACTICAL_TICKS_PER_SECOND, TacticalBattle, TacticalUnit,
};

fn unit(id: &str, side: BattleSide, position: BattlePoint, formation: Formation) -> TacticalUnit {
    TacticalUnit::new(id, side, 80, position, formation, 1_200)
}

fn soldiers(battle: &TacticalBattle, unit_id: &str) -> u16 {
    battle
        .units()
        .iter()
        .find(|unit| unit.id() == unit_id)
        .expect("test unit must exist")
        .soldiers()
}

#[test]
fn deserialization_rejects_attack_ranges_outside_core_bounds() {
    let battle = TacticalBattle::new(
        FlatBattlefield::new(50_000, 50_000),
        vec![
            unit(
                "archers",
                BattleSide::Attacker,
                BattlePoint::new(10_000, 25_000),
                Formation::Line { files: 24 },
            )
            .with_attack_range_mm(20_000),
        ],
    )
    .unwrap();
    let encoded = serde_json::to_value(&battle).unwrap();
    let below_contact_distance = 1_499;
    let above_physics_limit = u32::try_from(i32::MAX).unwrap() + 1;

    for invalid_range in [below_contact_distance, above_physics_limit] {
        let mut invalid = encoded.clone();
        invalid["units"][0]["attackRangeMm"] = serde_json::json!(invalid_range);
        assert!(serde_json::from_value::<TacticalBattle>(invalid).is_err());
    }
}

#[test]
fn volleys_are_recorded_per_pulse_without_feeding_back_into_rules() {
    let mut battle = TacticalBattle::new(
        FlatBattlefield::new(50_000, 50_000),
        vec![
            unit(
                "archers",
                BattleSide::Attacker,
                BattlePoint::new(10_000, 25_000),
                Formation::Line { files: 24 },
            )
            .with_attack_range_mm(20_000),
            unit(
                "target",
                BattleSide::Defender,
                BattlePoint::new(25_000, 25_000),
                Formation::Line { files: 20 },
            ),
        ],
    )
    .unwrap();
    assert!(battle.ranged_shots().is_empty());
    battle.issue_engagement_order("archers", "target").unwrap();
    battle.advance_ticks(TACTICAL_TICKS_PER_SECOND);

    assert_eq!(
        battle.ranged_shots(),
        [RangedShot {
            tick: u64::from(TACTICAL_TICKS_PER_SECOND),
            kind: RangedShotKind::Volley,
            side: BattleSide::Attacker,
            from: BattlePoint::new(10_000, 25_000),
            to: BattlePoint::new(25_000, 25_000),
            at_gate: false,
        }]
    );

    // The record round-trips, and a battle without it resolves the next
    // pulse identically apart from the record itself.
    let encoded = serde_json::to_value(&battle).unwrap();
    assert_eq!(
        serde_json::from_value::<TacticalBattle>(encoded.clone()).unwrap(),
        battle
    );
    let mut stripped = encoded;
    stripped.as_object_mut().unwrap().remove("rangedShots");
    let mut without_record = serde_json::from_value::<TacticalBattle>(stripped).unwrap();
    battle.advance_ticks(TACTICAL_TICKS_PER_SECOND);
    without_record.advance_ticks(TACTICAL_TICKS_PER_SECOND);
    assert_eq!(without_record, battle);
    assert_eq!(battle.ranged_shots()[0].tick, battle.tick());
}

#[test]
fn ranged_unit_does_not_fire_while_another_enemy_is_in_melee_contact() {
    let mut battle = TacticalBattle::new(
        FlatBattlefield::new(50_000, 50_000),
        vec![
            unit(
                "archers",
                BattleSide::Attacker,
                BattlePoint::new(10_000, 25_000),
                Formation::Line { files: 24 },
            )
            .with_attack_range_mm(20_000),
            unit(
                "ranged-target",
                BattleSide::Defender,
                BattlePoint::new(25_000, 25_000),
                Formation::Line { files: 20 },
            ),
            unit(
                "melee-attacker",
                BattleSide::Defender,
                BattlePoint::new(11_000, 25_000),
                Formation::Line { files: 20 },
            ),
        ],
    )
    .unwrap();

    battle
        .issue_engagement_order("archers", "ranged-target")
        .unwrap();
    battle
        .issue_engagement_order("melee-attacker", "archers")
        .unwrap();
    battle.advance_ticks(TACTICAL_TICKS_PER_SECOND);

    assert_eq!(soldiers(&battle, "ranged-target"), 80);
    assert!(soldiers(&battle, "archers") < 80 || soldiers(&battle, "melee-attacker") < 80);
}
