use medieval_core::{
    CampaignError, CampaignSave, CampaignState, DiplomacyError, DiplomaticCommand,
    DiplomaticStatus, MAX_PEACE_TRIBUTE, ProposalTerms, new_campaign,
};

fn treasury(campaign: &CampaignState, faction: &str) -> u32 {
    campaign
        .factions
        .iter()
        .find(|candidate| candidate.id == faction)
        .unwrap()
        .treasury
}

fn status(campaign: &CampaignState) -> DiplomaticStatus {
    campaign.diplomatic_status("england", "france").unwrap()
}

/// England offers peace on its turn and the turn passes to France.
fn peace_offered(tribute: u32) -> (CampaignState, u32) {
    let mut campaign = new_campaign();
    let id = campaign
        .propose_diplomacy("france", ProposalTerms::Peace { tribute })
        .unwrap();
    campaign.end_turn().unwrap();
    assert_eq!(campaign.active_faction, "france");
    (campaign, id)
}

fn at_peace() -> CampaignState {
    let (mut campaign, id) = peace_offered(0);
    campaign.respond_to_proposal(id, true).unwrap();
    campaign.end_turn().unwrap();
    assert_eq!(campaign.active_faction, "england");
    campaign
}

#[test]
fn campaigns_start_with_every_pair_publicly_at_war() {
    let campaign = new_campaign();
    assert_eq!(status(&campaign), DiplomaticStatus::War);
    let england = campaign.faction_diplomacy("england").unwrap();
    let france = campaign.faction_diplomacy("france").unwrap();
    assert_eq!(england.relations, france.relations);
    assert_eq!(england.relations, campaign.public_relations());
    assert_eq!(campaign.public_relations().len(), 1);
    let counterpart = &england.counterparts[0];
    assert!(counterpart.can_propose_peace && !counterpart.can_propose_alliance);
    assert!(!counterpart.can_declare_war);
    // France is not acting, so it may not issue commands.
    assert!(!france.counterparts[0].can_propose_peace);
    assert!(france.counterparts[0].reason.is_some());
}

#[test]
fn proposals_are_private_and_change_nothing_public_until_accepted() {
    let (mut campaign, id) = peace_offered(200);
    let public_before = campaign.public_relations().to_vec();
    let log_before = campaign.log.clone();
    assert_eq!(status(&campaign), DiplomaticStatus::War);

    let france = campaign.faction_diplomacy("france").unwrap();
    assert_eq!(france.incoming.len(), 1);
    assert!(france.outgoing.is_empty());
    let england = campaign.faction_diplomacy("england").unwrap();
    assert_eq!(england.outgoing.len(), 1);
    assert!(england.incoming.is_empty());

    let public = serde_json::to_string(campaign.public_relations()).unwrap();
    assert!(!public.contains("tribute") && !public.contains("terms"));
    assert!(!public.contains("treasury") && !public.contains("army"));

    // Rejection removes the offer without any public trace.
    campaign.respond_to_proposal(id, false).unwrap();
    assert_eq!(campaign.public_relations(), public_before.as_slice());
    assert_eq!(campaign.log, log_before);
    assert!(
        campaign
            .faction_diplomacy("france")
            .unwrap()
            .incoming
            .is_empty()
    );
}

#[test]
fn accepting_peace_commits_once_and_pays_bounded_tribute() {
    let (mut campaign, id) = peace_offered(200);
    let england_gold = treasury(&campaign, "england");
    let france_gold = treasury(&campaign, "france");
    let log_len = campaign.log.len();

    campaign
        .apply_diplomatic_command(DiplomaticCommand::Respond {
            proposal_id: id,
            accept: true,
        })
        .unwrap();
    assert_eq!(status(&campaign), DiplomaticStatus::Peace);
    assert_eq!(campaign.public_relations()[0].since_turn, campaign.turn);
    assert_eq!(treasury(&campaign, "england"), england_gold - 200);
    assert_eq!(treasury(&campaign, "france"), france_gold + 200);
    assert_eq!(campaign.log.len(), log_len + 1);
    assert!(campaign.log.last().unwrap().contains("make peace"));
    assert!(campaign.diplomacy.proposals.is_empty());

    // The same proposal cannot be accepted twice.
    assert_eq!(
        campaign.respond_to_proposal(id, true),
        Err(CampaignError::Diplomacy(DiplomacyError::ProposalNotFound(
            id
        )))
    );
}

#[test]
fn proposal_legality_is_owned_by_core() {
    let mut campaign = new_campaign();
    assert!(matches!(
        campaign.propose_diplomacy("france", ProposalTerms::Alliance),
        Err(CampaignError::Diplomacy(
            DiplomacyError::TermsNotAvailable { .. }
        ))
    ));
    assert!(matches!(
        campaign.propose_diplomacy(
            "france",
            ProposalTerms::Peace {
                tribute: MAX_PEACE_TRIBUTE + 1
            }
        ),
        Err(CampaignError::Diplomacy(
            DiplomacyError::TributeTooHigh { .. }
        ))
    ));
    assert!(matches!(
        campaign.propose_diplomacy("england", ProposalTerms::Peace { tribute: 0 }),
        Err(CampaignError::Diplomacy(DiplomacyError::SameFaction))
    ));
    assert!(matches!(
        campaign.declare_war("france"),
        Err(CampaignError::Diplomacy(
            DiplomacyError::AlreadyAtWar { .. }
        ))
    ));

    let id = campaign
        .propose_diplomacy("france", ProposalTerms::Peace { tribute: 0 })
        .unwrap();
    assert!(matches!(
        campaign.propose_diplomacy("france", ProposalTerms::Peace { tribute: 0 }),
        Err(CampaignError::Diplomacy(
            DiplomacyError::ProposalOutstanding { .. }
        ))
    ));
    // Only the recipient answers, and only the author withdraws.
    assert!(matches!(
        campaign.respond_to_proposal(id, true),
        Err(CampaignError::Diplomacy(
            DiplomacyError::NotProposalRecipient(_)
        ))
    ));
    campaign.end_turn().unwrap();
    assert!(matches!(
        campaign.withdraw_proposal(id),
        Err(CampaignError::Diplomacy(DiplomacyError::NotProposalAuthor(
            _
        )))
    ));
    campaign.end_turn().unwrap();
    campaign.withdraw_proposal(id).unwrap();
    assert!(campaign.diplomacy.proposals.is_empty());
}

#[test]
fn movement_into_foreign_lands_requires_war() {
    let mut campaign = at_peace();
    let destinations = campaign.legal_destinations("england-main").unwrap();
    assert!(destinations.iter().all(|destination| {
        campaign
            .provinces
            .iter()
            .any(|province| province.id == *destination && province.owner == "england")
    }));
    let france_border = campaign
        .provinces
        .iter()
        .find(|province| {
            province.owner == "france" && province.neighbors.contains(&"normandy".to_owned())
        })
        .unwrap()
        .id
        .clone();
    assert!(matches!(
        campaign.move_army("england-main", &france_border),
        Err(CampaignError::Diplomacy(DiplomacyError::NotAtWar { .. }))
    ));
    assert!(campaign.pending_battle.is_none());

    // Alliance on top of peace keeps borders closed.
    let id = campaign
        .propose_diplomacy("france", ProposalTerms::Alliance)
        .unwrap();
    campaign.end_turn().unwrap();
    campaign.respond_to_proposal(id, true).unwrap();
    assert_eq!(status(&campaign), DiplomaticStatus::Alliance);
    // The AI faction never attacks a faction it is not at war with.
    for seed in 0..8 {
        let mut ai = campaign.clone();
        ai.play_ai_turn("england", seed).unwrap();
        assert!(ai.pending_battle.is_none());
        assert!(ai.battle_reports.len() == campaign.battle_reports.len());
    }
    campaign.end_turn().unwrap();

    campaign.declare_war("france").unwrap();
    assert_eq!(status(&campaign), DiplomaticStatus::War);
    assert!(campaign.log.last().unwrap().contains("breaks its alliance"));
    assert!(
        campaign
            .legal_destinations("england-main")
            .unwrap()
            .contains(&france_border)
    );
    campaign.move_army("england-main", &france_border).unwrap();
    assert!(campaign.pending_battle.is_some());
    assert!(matches!(
        campaign.propose_diplomacy("france", ProposalTerms::Peace { tribute: 0 }),
        Err(CampaignError::BattlePending)
    ));
}

#[test]
fn declaring_war_lapses_outstanding_proposals() {
    let mut campaign = at_peace();
    campaign
        .propose_diplomacy("france", ProposalTerms::Alliance)
        .unwrap();
    campaign.declare_war("france").unwrap();
    assert!(campaign.diplomacy.proposals.is_empty());
}

#[test]
fn diplomacy_survives_save_reload_and_replays_deterministically() {
    let script = |campaign: &mut CampaignState| {
        let id = campaign
            .propose_diplomacy("france", ProposalTerms::Peace { tribute: 100 })
            .unwrap();
        campaign.end_turn().unwrap();
        campaign.respond_to_proposal(id, true).unwrap();
        campaign.end_turn().unwrap();
        campaign
            .propose_diplomacy("france", ProposalTerms::Alliance)
            .unwrap();
    };
    let mut first = new_campaign();
    let mut second = new_campaign();
    script(&mut first);
    script(&mut second);
    assert_eq!(first, second);

    let json = CampaignSave::from_campaign(first.clone(), "england")
        .unwrap()
        .to_json()
        .unwrap();
    let loaded = CampaignSave::from_json(&json).unwrap().campaign;
    assert_eq!(loaded, first);
    assert_eq!(loaded.public_relations(), first.public_relations());
    // Reloading does not replay any treaty change into the chronicle.
    assert_eq!(loaded.log, first.log);
    assert_eq!(
        loaded.faction_diplomacy("france").unwrap().incoming,
        first.diplomacy.proposals
    );
}

#[test]
fn pre_diplomacy_saves_load_at_war_and_cannot_smuggle_diplomacy() {
    let save = CampaignSave::from_campaign(at_peace(), "england").unwrap();
    let mut document = serde_json::to_value(&save).unwrap();
    document["schemaVersion"] = serde_json::json!(9);
    assert!(CampaignSave::from_json(&document.to_string()).is_err());

    document["campaign"]
        .as_object_mut()
        .unwrap()
        .remove("diplomacy");
    let migrated = CampaignSave::from_json(&document.to_string()).unwrap();
    assert_eq!(status(&migrated.campaign), DiplomaticStatus::War);
    assert!(migrated.campaign.diplomacy.proposals.is_empty());

    document["schemaVersion"] = serde_json::json!(medieval_core::CAMPAIGN_SAVE_SCHEMA_VERSION);
    assert!(CampaignSave::from_json(&document.to_string()).is_err());
}

#[test]
fn saves_reject_illegal_diplomatic_state() {
    let save = CampaignSave::from_campaign(new_campaign(), "england").unwrap();
    let document = serde_json::to_value(&save).unwrap();

    let mut missing_pair = document.clone();
    missing_pair["campaign"]["diplomacy"]["relations"] = serde_json::json!([]);
    assert!(CampaignSave::from_json(&missing_pair.to_string()).is_err());

    // An alliance proposal is only legal between factions at peace.
    let mut illegal_terms = document.clone();
    illegal_terms["campaign"]["diplomacy"]["proposals"] = serde_json::json!([{
        "id": 1, "from": "england", "to": "france",
        "terms": { "kind": "alliance" }, "proposedOnTurn": 1
    }]);
    illegal_terms["campaign"]["diplomacy"]["nextProposalId"] = serde_json::json!(2);
    assert!(CampaignSave::from_json(&illegal_terms.to_string()).is_err());

    // A battle cannot be pending between factions at peace.
    let mut campaign = new_campaign();
    let france_border = campaign
        .provinces
        .iter()
        .find(|province| {
            province.owner == "france" && province.neighbors.contains(&"normandy".to_owned())
        })
        .unwrap()
        .id
        .clone();
    campaign.move_army("england-main", &france_border).unwrap();
    let mut peaceful_battle =
        serde_json::to_value(CampaignSave::from_campaign(campaign, "england").unwrap()).unwrap();
    peaceful_battle["campaign"]["diplomacy"]["relations"][0]["status"] = serde_json::json!("peace");
    assert!(CampaignSave::from_json(&peaceful_battle.to_string()).is_err());
}
