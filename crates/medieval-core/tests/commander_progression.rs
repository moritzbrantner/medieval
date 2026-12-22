use medieval_core::{
    Army, BattleOutcome, CampaignSave, CampaignState, CommandRating, CommanderFate,
    EXPERIENCE_PER_BATTLE, EXPERIENCE_PER_CAPTURE, EXPERIENCE_PER_VICTORY, FlatBattlefield,
    TacticalBattle, TacticalBattleState,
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

fn contested() -> CampaignState {
    let mut campaign = medieval_core::new_campaign();
    campaign.move_army("england-main", "paris").unwrap();
    campaign
}

/// First auto-resolve seed whose report satisfies `accept`.
fn resolve_where(
    setup: impl Fn(&mut CampaignState),
    accept: impl Fn(&CampaignState, &medieval_core::BattleReport) -> bool,
) -> (u64, CampaignState) {
    for seed in 0..500 {
        let mut campaign = contested();
        setup(&mut campaign);
        let report = campaign.resolve_pending_battle(seed).unwrap();
        if accept(&campaign, &report) {
            return (seed, campaign);
        }
    }
    panic!("no seed produced the wanted battle");
}

#[test]
fn surviving_commanders_gain_documented_experience_deterministically() {
    let (seed, campaign) = resolve_where(
        |_| {},
        |campaign, report| {
            report.outcome == BattleOutcome::AttackerVictory
                && campaign.tactical_battle_reports[0]
                    .commanders
                    .iter()
                    .all(|outcome| outcome.fate == CommanderFate::Survived)
        },
    );
    let report = &campaign.tactical_battle_reports[0];
    let england = report
        .commanders
        .iter()
        .find(|outcome| outcome.commander_id == "england-commander-1")
        .unwrap();
    assert_eq!(
        england.experience_gained,
        EXPERIENCE_PER_BATTLE + EXPERIENCE_PER_VICTORY + EXPERIENCE_PER_CAPTURE
    );
    let hugh = army(&campaign, "england-main").commander.as_ref().unwrap();
    assert_eq!(hugh.experience, england.experience);
    assert_eq!(hugh.record.attack_victories, 1);
    assert_eq!(hugh.record.battles, 1);

    let gautier = report
        .commanders
        .iter()
        .find(|outcome| outcome.commander_id == "france-commander-1")
        .unwrap();
    assert_eq!(gautier.experience_gained, EXPERIENCE_PER_BATTLE);
    let defender = campaign
        .armies
        .iter()
        .find_map(|army| {
            army.commander
                .as_ref()
                .filter(|c| c.id == gautier.commander_id)
        })
        .unwrap();
    assert_eq!(defender.record.defeats, 1);

    // Same state and seed replay to the same commanders.
    let mut replay = contested();
    replay.resolve_pending_battle(seed).unwrap();
    assert_eq!(replay, campaign);
}

#[test]
fn heavy_losses_on_the_losing_side_kill_the_commander() {
    let (_, campaign) = resolve_where(
        |_| {},
        |campaign, _| {
            campaign.tactical_battle_reports[0]
                .commanders
                .iter()
                .any(|outcome| outcome.fate == CommanderFate::Killed)
        },
    );
    let report = &campaign.tactical_battle_reports[0];
    let fallen = report
        .commanders
        .iter()
        .find(|outcome| outcome.fate == CommanderFate::Killed)
        .unwrap();
    assert!(u64::from(fallen.casualty_percent) >= medieval_core::COMMANDER_DEATH_CASUALTY_PERCENT);
    assert_ne!(report.result.winner, Some(fallen.side));
    assert_eq!(fallen.experience_gained, 0);
    // The army fights on without him.
    let survivor = army(&campaign, &fallen.army_id);
    assert!(survivor.commander.is_none());
    assert!(
        campaign
            .log
            .iter()
            .any(|entry| entry.contains(&fallen.commander_name) && entry.contains("falls"))
    );
}

#[test]
fn record_triggers_traits_and_traits_change_auto_resolve() {
    let veteran = |campaign: &mut CampaignState| {
        let commander = army_mut(campaign, "england-main")
            .commander
            .as_mut()
            .unwrap();
        commander.record.battles = 1;
        commander.record.victories = 1;
        commander.record.attack_victories = 1;
    };
    let (seed, campaign) = resolve_where(veteran, |_, report| {
        report.outcome == BattleOutcome::AttackerVictory
    });
    let hugh = army(&campaign, "england-main").commander.as_ref().unwrap();
    assert_eq!(hugh.traits, vec!["aggressive".to_owned()]);
    assert_eq!(
        campaign.tactical_battle_reports[0].commanders[0].new_traits,
        vec!["aggressive".to_owned()]
    );

    // The trait's +8% applies only to the trait holder's attack.
    let mut plain = contested();
    let baseline = plain.resolve_pending_battle(seed).unwrap();
    let mut aggressive = contested();
    {
        let commander = army_mut(&mut aggressive, "england-main")
            .commander
            .as_mut()
            .unwrap();
        commander.record.battles = 2;
        commander.record.victories = 2;
        commander.record.attack_victories = 2;
        commander.traits.push("aggressive".into());
    }
    let boosted = aggressive.resolve_pending_battle(seed).unwrap();
    assert_eq!(boosted.attacker_trait_percent, 8);
    assert_eq!(boosted.defender_trait_percent, 0);
    assert_eq!(boosted.attacker_score, baseline.attacker_score * 108 / 100);
}

#[test]
fn experience_levels_raise_effective_command_in_every_rule() {
    let mut campaign = contested();
    let commander = army_mut(&mut campaign, "england-main")
        .commander
        .as_mut()
        .unwrap();
    commander.experience = 250;
    assert_eq!(commander.level(), 2);
    assert_eq!(commander.command, CommandRating::new(3).unwrap());
    assert_eq!(
        army(&campaign, "england-main").command_rating(),
        CommandRating::new(5).unwrap()
    );
    let seed = campaign.pending_tactical_battle_seed().unwrap();
    assert_eq!(
        seed.attacker.source_armies.as_ref().unwrap()[0].command,
        CommandRating::new(5).unwrap()
    );
    let report = campaign.resolve_pending_battle(3).unwrap();
    assert_eq!(report.attacker_command, CommandRating::new(5).unwrap());
}

#[test]
fn profiles_explain_command_sources_and_trait_triggers() {
    let mut campaign = medieval_core::new_campaign();
    let commander = army_mut(&mut campaign, "england-main")
        .commander
        .as_mut()
        .unwrap();
    commander.experience = 120;
    commander.record.battles = 3;
    commander.record.defeats = 2;
    commander.traits.push("shaken".into());

    let profiles = campaign.province_commanders("normandy").unwrap();
    assert_eq!(profiles.len(), 1);
    let profile = &profiles[0];
    assert_eq!(profile.level, 1);
    assert_eq!(profile.next_level_experience, Some(250));
    let points: Vec<_> = profile
        .command_sources
        .iter()
        .map(|source| (source.label.as_str(), source.points))
        .collect();
    assert_eq!(
        points,
        vec![
            ("Base command", 3),
            ("Experience level 1", 1),
            ("Shaken", -1)
        ]
    );
    assert_eq!(profile.effective_command, CommandRating::new(3).unwrap());
    assert_eq!(profile.traits[0].source, "Earned at 2 defeats survived");
    assert_eq!(profile.traits[0].effect, "-1 command");
    assert!(campaign.province_commanders("atlantis").is_err());
}

#[test]
fn saves_version_commander_progression() {
    let (_, campaign) = resolve_where(|_| {}, |_, _| true);
    let json = CampaignSave::from_campaign(campaign.clone(), "england")
        .unwrap()
        .to_json()
        .unwrap();
    assert_eq!(CampaignSave::from_json(&json).unwrap().campaign, campaign);

    // Older versions cannot carry progression.
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value["schemaVersion"] = serde_json::json!(7);
    value["campaign"]
        .as_object_mut()
        .unwrap()
        .remove("diplomacy");
    assert!(CampaignSave::from_json(&value.to_string()).is_err());

    // A pre-progression save loads with unproven commanders.
    let fresh = CampaignSave::from_campaign(medieval_core::new_campaign(), "england")
        .unwrap()
        .to_json()
        .unwrap();
    let mut v6: serde_json::Value = serde_json::from_str(&fresh).unwrap();
    v6["schemaVersion"] = serde_json::json!(6);
    remove_courts(&mut v6);
    v6["campaign"].as_object_mut().unwrap().remove("diplomacy");
    for army in v6["campaign"]["armies"].as_array_mut().unwrap() {
        army.as_object_mut().unwrap().remove("establishment");
    }
    assert!(CampaignSave::from_json(&v6.to_string()).is_ok());
    let mut old: serde_json::Value = serde_json::from_str(&fresh).unwrap();
    old["schemaVersion"] = serde_json::json!(7);
    remove_courts(&mut old);
    old["campaign"].as_object_mut().unwrap().remove("diplomacy");
    let loaded = CampaignSave::from_json(&old.to_string()).unwrap();
    assert_eq!(
        loaded.schema_version,
        medieval_core::CAMPAIGN_SAVE_SCHEMA_VERSION
    );
    assert_eq!(
        army(&loaded.campaign, "england-main")
            .commander
            .as_ref()
            .unwrap()
            .experience,
        0
    );

    // Traits must be known and earned.
    for tampered in ["imaginary", "aggressive"] {
        let mut value: serde_json::Value = serde_json::from_str(&fresh).unwrap();
        value["campaign"]["armies"][0]["commander"]["traits"] = serde_json::json!([tampered]);
        assert!(CampaignSave::from_json(&value.to_string()).is_err());
    }
}

#[test]
fn staged_tactical_battles_keep_commander_outcomes_across_save_and_load() {
    let mut campaign = contested();
    let mut document = serde_json::to_value(
        TacticalBattle::from_campaign_seed(
            FlatBattlefield::new(120_000, 80_000),
            campaign.pending_tactical_battle_seed().unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    for unit in document["units"].as_array_mut().unwrap() {
        if unit["side"] == "defender" {
            unit["soldiers"] = serde_json::json!(0);
            unit["state"] = serde_json::json!("destroyed");
        }
    }
    let mut battle: TacticalBattle = serde_json::from_value(document).unwrap();
    battle.advance_ticks(5_000);
    assert!(matches!(
        battle.state(),
        TacticalBattleState::Finished { .. }
    ));
    let result = battle.campaign_result().unwrap();

    campaign.reconcile_tactical_casualties(&result).unwrap();
    assert_eq!(campaign.pending_commander_outcomes.len(), 2);
    let json = CampaignSave::from_campaign(campaign, "england")
        .unwrap()
        .to_json()
        .unwrap();
    let mut loaded = CampaignSave::from_json(&json).unwrap().campaign;
    let report = loaded.finish_reconciled_tactical_battle().unwrap();
    assert!(loaded.pending_commander_outcomes.is_empty());
    let fates: Vec<_> = report
        .commanders
        .iter()
        .map(|outcome| (outcome.commander_id.as_str(), outcome.fate))
        .collect();
    assert_eq!(
        fates,
        vec![
            ("england-commander-1", CommanderFate::Survived),
            ("france-commander-1", CommanderFate::Killed),
        ]
    );
    // Replaying the finished result returns the same report.
    assert_eq!(
        loaded.apply_tactical_battle_result(&result).unwrap(),
        report
    );
}

fn remove_courts(document: &mut serde_json::Value) {
    for faction in document["campaign"]["factions"].as_array_mut().unwrap() {
        faction.as_object_mut().unwrap().remove("court");
    }
}
