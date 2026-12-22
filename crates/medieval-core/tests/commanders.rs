use medieval_core::{
    Army, BattleSide, CampaignSave, CampaignState, CommandRating, Commander, FlatBattlefield,
    TacticalBattle, UnitKind,
};

fn army<'a>(campaign: &'a CampaignState, id: &str) -> &'a Army {
    campaign.armies.iter().find(|army| army.id == id).unwrap()
}

fn army_mut<'a>(campaign: &'a mut CampaignState, id: &str) -> &'a mut Army {
    campaign
        .armies
        .iter_mut()
        .find(|army| army.id == id)
        .unwrap()
}

fn rating(value: u8) -> CommandRating {
    CommandRating::new(value).unwrap()
}

#[test]
fn starting_armies_have_stable_commanders_that_survive_save_and_load() {
    let campaign = medieval_core::new_campaign();
    let england = army(&campaign, "england-main").commander.clone().unwrap();
    let france = army(&campaign, "france-main").commander.clone().unwrap();
    assert_eq!(england.id, "england-commander-1");
    assert_eq!(france.id, "france-commander-1");
    assert_eq!(england.command, france.command);

    let json = CampaignSave::from_campaign(campaign.clone(), "england")
        .unwrap()
        .to_json()
        .unwrap();
    assert!(json.contains("\"england-commander-1\""));
    let loaded = CampaignSave::from_json(&json).unwrap();
    assert_eq!(loaded.campaign, campaign);
}

#[test]
fn saves_reject_duplicate_commanders_and_out_of_range_ratings() {
    let mut campaign = medieval_core::new_campaign();
    let england = army(&campaign, "england-main").commander.clone();
    army_mut(&mut campaign, "france-main").commander = england;
    assert!(CampaignSave::from_campaign(campaign, "england").is_err());

    let json = CampaignSave::from_campaign(medieval_core::new_campaign(), "england")
        .unwrap()
        .to_json()
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value["campaign"]["armies"][0]["commander"]["command"] = serde_json::json!(9);
    assert!(CampaignSave::from_json(&value.to_string()).is_err());
}

#[test]
fn commanders_travel_with_their_army_and_keep_command_when_recruits_join() {
    let mut campaign = medieval_core::new_campaign();
    let commander = army(&campaign, "england-main").commander.clone();
    assert!(commander.is_some());

    // Recruits raised where the commanded army stands join it under its
    // existing commander; recruits raised elsewhere form an uncommanded army.
    campaign
        .queue_recruitment("normandy", UnitKind::Archers)
        .unwrap();
    campaign
        .queue_recruitment("wessex", UnitKind::Levy)
        .unwrap();
    campaign.end_turn().unwrap();
    campaign.end_turn().unwrap();
    assert_eq!(army(&campaign, "england-main").archers, 60);
    assert_eq!(army(&campaign, "england-main").commander, commander);
    let raised = campaign
        .armies
        .iter()
        .find(|army| army.owner == "england" && army.province == "wessex")
        .unwrap();
    assert!(raised.commander.is_none());

    campaign.move_army("england-main", "wessex").unwrap();
    assert_eq!(army(&campaign, "england-main").province, "wessex");
    assert_eq!(army(&campaign, "england-main").commander, commander);
}

fn contested(attacker: u8, defender: u8) -> CampaignState {
    let mut campaign = medieval_core::new_campaign();
    for (id, value) in [("england-main", attacker), ("france-main", defender)] {
        army_mut(&mut campaign, id)
            .commander
            .as_mut()
            .unwrap()
            .command = rating(value);
    }
    campaign.move_army("england-main", "paris").unwrap();
    campaign
}

#[test]
fn auto_resolve_scales_each_side_by_its_commander_deterministically() {
    let seed = 7;
    let baseline = contested(0, 0).resolve_pending_battle(seed).unwrap();
    let commanded = contested(5, 2).resolve_pending_battle(seed).unwrap();
    assert_eq!(commanded.attacker_command, rating(5));
    assert_eq!(commanded.defender_command, rating(2));
    // Five points of command are +20% on the attacker's rolled score.
    assert_eq!(
        commanded.attacker_score,
        baseline.attacker_score * 120 / 100
    );
    assert!(commanded.defender_score > baseline.defender_score);
    assert_eq!(
        contested(5, 2).resolve_pending_battle(seed).unwrap(),
        commanded
    );
}

#[test]
fn defending_stacks_fight_under_their_best_commander_not_a_sum() {
    let mut stacked = contested(0, 2);
    stacked.armies.push(Army {
        id: "france-reserve".into(),
        owner: "france".into(),
        province: "paris".into(),
        levy: 0,
        spearmen: 0,
        archers: 0,
        knights: 0,
        moved_this_turn: false,
        establishment: Default::default(),
        commander: Some(Commander {
            id: "france-commander-2".into(),
            name: "Reserve Captain".into(),
            command: rating(4),
            ..Commander::default()
        }),
    });
    let report = stacked.resolve_pending_battle(11).unwrap();
    assert_eq!(report.defender_command, rating(4));
}

#[test]
fn tactical_units_inherit_their_armys_command_and_lose_less_morale() {
    let deploy = |defender: u8| {
        let mut campaign = contested(3, defender);
        // An open field battle, so both sides close to melee on their own.
        for province in &mut campaign.provinces {
            province.battlefield.fortified = false;
        }
        let seed = campaign.pending_tactical_battle_seed().unwrap();
        let defender_seed = seed.defender.source_armies.as_ref().unwrap();
        assert_eq!(defender_seed[0].command, rating(defender));
        let battle =
            TacticalBattle::from_campaign_seed(FlatBattlefield::new(120_000, 80_000), seed)
                .unwrap();
        // Put both sides in contact so casualties start on the first ticks.
        let mut document = serde_json::to_value(battle).unwrap();
        for unit in document["units"].as_array_mut().unwrap() {
            let x = if unit["side"] == "attacker" {
                10_000
            } else {
                10_500
            };
            unit["position"] = serde_json::json!({"xMm": x, "yMm": 10_000});
        }
        let mut battle = serde_json::from_value::<TacticalBattle>(document).unwrap();
        let ids: Vec<String> = battle
            .units()
            .iter()
            .map(|unit| unit.id().to_owned())
            .collect();
        for id in &ids {
            let target = if id.contains("attacker") {
                id.replace("attacker", "defender")
            } else {
                id.replace("defender", "attacker")
            };
            battle.issue_engagement_order(id, &target).unwrap();
        }
        battle
    };
    let mut steady = deploy(5);
    let mut shaken = deploy(0);
    for unit in steady.units() {
        let expected = if unit.side() == BattleSide::Defender {
            rating(5)
        } else {
            rating(3)
        };
        assert_eq!(unit.campaign_provenance().unwrap().command, expected);
    }

    // At the first tick the defenders' morale differs, the casualties are
    // still identical and only the commander's influence separates them.
    let mut compared = false;
    for _ in 0..10_000 {
        steady.advance_ticks(1);
        shaken.advance_ticks(1);
        let defenders: Vec<_> = steady
            .units()
            .iter()
            .zip(shaken.units())
            .filter(|(unit, _)| unit.side() == BattleSide::Defender)
            .collect();
        if defenders.iter().any(|(a, b)| a.morale() != b.morale()) {
            for (steady, shaken) in defenders {
                assert_eq!(steady.soldiers(), shaken.soldiers());
                assert!(steady.morale() >= shaken.morale());
            }
            compared = true;
            break;
        }
    }
    assert!(compared, "defenders never took a morale shock");
}
