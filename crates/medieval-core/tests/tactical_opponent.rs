use medieval_core::{
    BattlePoint, BattleSide, FlatBattlefield, Formation, TACTICAL_TICKS_PER_SECOND, TacticalBattle,
    TacticalUnit,
};

fn battle(reverse: bool) -> TacticalBattle {
    let mut units = vec![
        TacticalUnit::new(
            "attacker-a",
            BattleSide::Attacker,
            100,
            BattlePoint::new(10_000, 20_000),
            Formation::Line { files: 10 },
            1_000,
        ),
        TacticalUnit::new(
            "attacker-z",
            BattleSide::Attacker,
            100,
            BattlePoint::new(30_000, 20_000),
            Formation::Line { files: 10 },
            1_000,
        ),
        TacticalUnit::new(
            "defender",
            BattleSide::Defender,
            100,
            BattlePoint::new(20_000, 20_000),
            Formation::Line { files: 10 },
            1_000,
        )
        .with_attack_range_mm(25_000),
    ];
    if reverse {
        units.reverse();
    }
    TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), units).unwrap()
}

#[test]
fn opponent_orders_initiate_ranged_combat_without_player_input() {
    let mut battle = battle(false);
    battle.plan_opponent_orders(BattleSide::Defender).unwrap();
    assert_eq!(
        battle
            .units()
            .iter()
            .find(|unit| unit.id() == "defender")
            .unwrap()
            .engagement_target(),
        Some("attacker-a")
    );
    battle.advance_ticks(20);
    assert!(
        battle
            .units()
            .iter()
            .find(|unit| unit.id() == "attacker-a")
            .unwrap()
            .soldiers()
            < 100
    );
}

#[test]
fn equal_distance_target_selection_is_stable_across_storage_order() {
    for reverse in [false, true] {
        let mut battle = battle(reverse);
        battle.plan_opponent_orders(BattleSide::Defender).unwrap();
        assert_eq!(
            battle
                .units()
                .iter()
                .find(|unit| unit.id() == "defender")
                .unwrap()
                .engagement_target(),
            Some("attacker-a")
        );
    }
}

#[test]
fn replanning_replaces_an_escaped_target_and_preserves_withdrawal() {
    let mut battle = battle(false);
    battle.plan_opponent_orders(BattleSide::Defender).unwrap();
    let mut document = serde_json::to_value(battle).unwrap();
    document["units"][0]["state"] = serde_json::json!({"escaped": {"routed": true}});
    let mut battle: TacticalBattle = serde_json::from_value(document).unwrap();
    battle.plan_opponent_orders(BattleSide::Defender).unwrap();
    assert_eq!(
        battle
            .units()
            .iter()
            .find(|unit| unit.id() == "defender")
            .unwrap()
            .engagement_target(),
        Some("attacker-z")
    );
    battle = battle.start();
    battle.withdraw(BattleSide::Defender).unwrap();
    let before = battle.clone();
    battle.plan_opponent_orders(BattleSide::Defender).unwrap();
    assert_eq!(battle, before);
}

/// Both surfaces advance through `advance_ticks_against_opponent`; how a
/// surface groups ticks into frames must not change what the opponent does.
#[test]
fn opponent_replanning_does_not_depend_on_tick_batches() {
    let mut campaign = medieval_core::new_campaign();
    campaign.move_army("england-main", "paris").unwrap();
    let mut battle =
        TacticalBattle::open_campaign_battle(campaign.pending_tactical_battle_seed().unwrap())
            .unwrap();
    let mut deployed = battle.clone();
    deployed
        .advance_ticks_against_opponent(5, BattleSide::Defender)
        .unwrap();
    assert_eq!(deployed, battle, "nothing moves during deployment");
    battle.begin_battle().unwrap();

    // The contract written out: plan on tick 0 and then once per second.
    let mut reference = battle.clone();
    let mut batched = battle;
    reference
        .plan_opponent_orders(BattleSide::Defender)
        .unwrap();
    for batch in [0, 1, 3, 7, 19, 20, 21, 45, 64, 120, 300] {
        batched
            .advance_ticks_against_opponent(batch, BattleSide::Defender)
            .unwrap();
        for _ in 0..batch {
            reference.advance_ticks(1);
            if reference
                .tick()
                .is_multiple_of(u64::from(TACTICAL_TICKS_PER_SECOND))
            {
                reference
                    .plan_opponent_orders(BattleSide::Defender)
                    .unwrap();
            }
        }
        assert_eq!(batched, reference, "after a batch of {batch}");
    }
    assert_eq!(batched.tick(), 600);
}
