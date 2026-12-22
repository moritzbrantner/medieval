use medieval_core::{
    CampaignError, CampaignSave, CampaignState, CommanderFate, Court, SUCCESSION_CRISIS_TURNS,
    SUCCESSION_SETTLEMENT_COST, SuccessionCrisis, UnitKind,
};

fn contested() -> CampaignState {
    let mut campaign = medieval_core::new_campaign();
    campaign.move_army("england-main", "paris").unwrap();
    campaign
}

fn court<'a>(campaign: &'a CampaignState, faction: &str) -> &'a Court {
    &campaign
        .factions
        .iter()
        .find(|candidate| candidate.id == faction)
        .unwrap()
        .court
}

fn court_mut<'a>(campaign: &'a mut CampaignState, faction: &str) -> &'a mut Court {
    &mut campaign
        .factions
        .iter_mut()
        .find(|candidate| candidate.id == faction)
        .unwrap()
        .court
}

/// First auto-resolve seed in which a ruler falls; returns his faction.
fn ruler_falls(setup: impl Fn(&mut CampaignState)) -> (u64, String, CampaignState) {
    for seed in 0..500 {
        let mut campaign = contested();
        setup(&mut campaign);
        campaign.resolve_pending_battle(seed).unwrap();
        let fallen = campaign.tactical_battle_reports[0]
            .commanders
            .iter()
            .find(|outcome| outcome.fate == CommanderFate::Killed)
            .map(|outcome| outcome.commander_id.clone());
        if let Some(fallen) = fallen {
            let faction = fallen.split('-').next().unwrap().to_owned();
            return (seed, faction, campaign);
        }
    }
    panic!("no seed killed a ruler");
}

fn round_trip(campaign: &CampaignState) -> CampaignState {
    let json = CampaignSave::from_campaign(campaign.clone(), "england")
        .unwrap()
        .to_json()
        .unwrap();
    CampaignSave::from_json(&json).unwrap().campaign
}

/// Puts `faction` into a fresh crisis with no heirs and no courtiers.
fn start_crisis(campaign: &mut CampaignState, faction: &str) {
    let turn = campaign.turn;
    let court = court_mut(campaign, faction);
    court.ruler = None;
    court.heirs.clear();
    court.courtiers.clear();
    court.crisis = Some(SuccessionCrisis {
        started_turn: turn,
        own_turns_elapsed: 0,
    });
}

#[test]
fn every_faction_starts_with_an_explicit_ruler_and_line_of_succession() {
    let campaign = medieval_core::new_campaign();
    let england = campaign.faction_court("england").unwrap();
    let ruler = england.ruler.unwrap();
    assert_eq!(ruler.id, "england-commander-1");
    assert_eq!(ruler.army_id.as_deref(), Some("england-main"));
    let heirs: Vec<_> = england.heirs.iter().map(|heir| heir.id.as_str()).collect();
    assert_eq!(heirs, ["england-heir-1", "england-heir-2"]);
    assert!(england.crisis.is_none());
    let france = campaign.faction_court("france").unwrap();
    assert_eq!(france.ruler.unwrap().id, "france-commander-1");
    assert_eq!(france.heirs.len(), 2);
    assert_eq!(round_trip(&campaign), campaign);
    assert!(campaign.faction_court("atlantis").is_err());
}

#[test]
fn a_fallen_ruler_is_succeeded_by_his_first_heir_deterministically() {
    let (seed, faction, campaign) = ruler_falls(|_| {});
    let court = court(&campaign, &faction);
    assert_eq!(
        court.ruler.as_deref(),
        Some(format!("{faction}-heir-1").as_str())
    );
    assert_eq!(court.heirs, [format!("{faction}-heir-2")]);
    assert!(court.crisis.is_none());
    assert!(
        campaign
            .log
            .iter()
            .any(|entry| entry.contains("succeeds to the throne"))
    );
    // The faction keeps playing and the state survives save/load.
    assert_eq!(round_trip(&campaign), campaign);
    let mut replay = contested();
    replay.resolve_pending_battle(seed).unwrap();
    assert_eq!(replay, campaign);
}

#[test]
fn a_ruler_without_heirs_leaves_a_recoverable_succession_crisis() {
    let (_, faction, mut campaign) = ruler_falls(|campaign| {
        for faction in ["england", "france"] {
            let court = court_mut(campaign, faction);
            court.heirs.clear();
            court.courtiers.clear();
        }
    });
    let crisis = court(&campaign, &faction).crisis.clone().unwrap();
    assert_eq!(crisis.started_turn, campaign.turn);
    assert!(court(&campaign, &faction).ruler.is_none());
    assert_eq!(round_trip(&campaign), campaign);

    // Play on until the crisis faction's own turn.
    while campaign.active_faction != faction {
        campaign.end_turn().unwrap();
    }
    let profile = campaign.faction_court(&faction).unwrap();
    let crisis = profile.crisis.unwrap();
    assert!(crisis.turns_remaining <= SUCCESSION_CRISIS_TURNS);
    assert_eq!(crisis.settlement_cost, SUCCESSION_SETTLEMENT_COST);
    assert!(profile.heir_candidates.is_empty());

    // The lords withhold levies while the throne is empty.
    let province = campaign
        .provinces
        .iter()
        .find(|province| province.owner == faction)
        .unwrap()
        .id
        .clone();
    assert!(matches!(
        campaign.queue_recruitment(&province, UnitKind::Levy),
        Err(CampaignError::SuccessionCrisis(_))
    ));
    assert!(
        campaign
            .recruitment_options(&province)
            .unwrap()
            .iter()
            .all(|option| !option.available)
    );
    assert!(matches!(
        campaign.designate_heir("nobody"),
        Err(CampaignError::SuccessionCrisis(_))
    ));
    assert!(matches!(
        campaign.resolve_succession_crisis("nobody"),
        Err(CampaignError::CharacterNotFound(_))
    ));
}

#[test]
fn backing_a_claimant_costs_gold_and_ends_the_crisis() {
    let mut campaign = medieval_core::new_campaign();
    // The living commander is the only claimant once the throne is empty.
    campaign.armies[0].commander.as_mut().unwrap().id = "england-claimant".into();
    start_crisis(&mut campaign, "england");
    let claimants = campaign
        .faction_court("england")
        .unwrap()
        .crisis
        .unwrap()
        .claimants;
    assert_eq!(claimants[0].id, "england-claimant");

    let treasury = campaign.factions[0].treasury;
    campaign
        .resolve_succession_crisis("england-claimant")
        .unwrap();
    assert_eq!(
        campaign.factions[0].treasury,
        treasury - SUCCESSION_SETTLEMENT_COST
    );
    let court = court(&campaign, "england");
    assert_eq!(court.ruler.as_deref(), Some("england-claimant"));
    assert!(court.crisis.is_none());
    campaign
        .queue_recruitment("normandy", UnitKind::Levy)
        .unwrap();
    assert!(matches!(
        campaign.resolve_succession_crisis("england-claimant"),
        Err(CampaignError::NoSuccessionCrisis(_))
    ));

    let mut poor = medieval_core::new_campaign();
    start_crisis(&mut poor, "england");
    poor.factions[0].treasury = SUCCESSION_SETTLEMENT_COST - 1;
    assert!(matches!(
        poor.resolve_succession_crisis("england-commander-1"),
        Err(CampaignError::InsufficientTreasury { .. })
    ));
}

#[test]
fn an_unresolved_crisis_crowns_the_strongest_claimant_on_schedule() {
    let mut campaign = medieval_core::new_campaign();
    start_crisis(&mut campaign, "england");
    let treasury_before = campaign.factions[0].treasury;
    let mut own_turns = 0;
    while court(&campaign, "england").crisis.is_some() {
        campaign.end_turn().unwrap();
        if campaign.active_faction == "england" {
            own_turns += 1;
        }
        assert_eq!(round_trip(&campaign), campaign);
    }
    assert_eq!(own_turns, SUCCESSION_CRISIS_TURNS);
    assert_eq!(
        court(&campaign, "england").ruler.as_deref(),
        Some("england-commander-1")
    );
    // Waiting costs no gold; income still arrives.
    assert!(campaign.factions[0].treasury >= treasury_before);
}

#[test]
fn a_crisis_with_no_claimant_raises_a_regent_so_the_faction_recovers() {
    let mut campaign = medieval_core::new_campaign();
    campaign.armies[0].commander = None;
    start_crisis(&mut campaign, "england");
    assert!(
        campaign
            .faction_court("england")
            .unwrap()
            .crisis
            .unwrap()
            .claimants
            .is_empty()
    );
    while court(&campaign, "england").crisis.is_some() {
        campaign.end_turn().unwrap();
    }
    let court = court(&campaign, "england");
    let regent = court.ruler.clone().unwrap();
    assert!(regent.starts_with("england-regent"));
    assert_eq!(court.courtiers[0].id, regent);
    assert_eq!(round_trip(&campaign), campaign);
}

#[test]
fn designating_an_heir_reorders_the_line_of_succession() {
    let mut campaign = medieval_core::new_campaign();
    campaign.designate_heir("england-heir-2").unwrap();
    assert_eq!(
        court(&campaign, "england").heirs,
        ["england-heir-2", "england-heir-1"]
    );
    assert!(matches!(
        campaign.designate_heir("england-commander-1"),
        Err(CampaignError::CharacterIsRuler(_))
    ));
    assert!(matches!(
        campaign.designate_heir("france-heir-1"),
        Err(CampaignError::CharacterNotFound(_))
    ));
    let candidates: Vec<_> = campaign
        .faction_court("england")
        .unwrap()
        .heir_candidates
        .into_iter()
        .map(|character| character.id)
        .collect();
    assert_eq!(candidates, ["england-heir-1"]);
}

#[test]
fn the_ai_backs_its_strongest_claimant_when_it_can_pay() {
    let mut campaign = medieval_core::new_campaign();
    start_crisis(&mut campaign, "france");
    campaign.end_turn().unwrap();
    campaign.play_ai_turn("england", 7).unwrap();
    assert_eq!(
        court(&campaign, "france").ruler.as_deref(),
        Some("france-commander-1")
    );
}

#[test]
fn saves_reject_corrupt_courts_and_migrate_legacy_rulers() {
    let campaign = medieval_core::new_campaign();
    let reject = |mutate: &dyn Fn(&mut CampaignState)| {
        let mut corrupt = campaign.clone();
        mutate(&mut corrupt);
        CampaignSave::from_campaign(corrupt, "england").is_err()
    };
    assert!(reject(
        &|c| court_mut(c, "england").ruler = Some("ghost".into())
    ));
    assert!(reject(&|c| court_mut(c, "england").ruler = None));
    assert!(reject(&|c| court_mut(c, "england")
        .heirs
        .push("england-heir-1".into())));
    assert!(reject(&|c| court_mut(c, "england")
        .heirs
        .push("france-heir-1".into())));
    assert!(reject(&|c| {
        court_mut(c, "england").crisis = Some(SuccessionCrisis {
            started_turn: 1,
            own_turns_elapsed: 0,
        });
    }));
    assert!(reject(&|c| {
        let heir = court(c, "france").courtiers[0].clone();
        court_mut(c, "england").courtiers.push(heir);
    }));

    // A pre-court save is ruled by its strongest commander.
    let json = CampaignSave::from_campaign(campaign.clone(), "england")
        .unwrap()
        .to_json()
        .unwrap();
    let mut document: serde_json::Value = serde_json::from_str(&json).unwrap();
    document["schemaVersion"] = serde_json::json!(8);
    document["campaign"]
        .as_object_mut()
        .unwrap()
        .remove("diplomacy");
    assert!(CampaignSave::from_json(&document.to_string()).is_err());
    for faction in document["campaign"]["factions"].as_array_mut().unwrap() {
        faction.as_object_mut().unwrap().remove("court");
    }
    let migrated = CampaignSave::from_json(&document.to_string()).unwrap();
    assert_eq!(
        migrated.schema_version,
        medieval_core::CAMPAIGN_SAVE_SCHEMA_VERSION
    );
    let england = court(&migrated.campaign, "england");
    assert_eq!(england.ruler.as_deref(), Some("england-commander-1"));
    assert!(england.heirs.is_empty());
}
