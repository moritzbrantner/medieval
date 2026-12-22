//! Core-owned bilateral diplomacy: war, peace and alliance between every pair
//! of factions, and explicit proposal/response commands that change them.
//!
//! Committed relations are public: every faction, human or AI, reads the same
//! [`DiplomaticRelation`] graph through [`CampaignState::public_relations`].
//! Proposals are private to their two parties: they only appear in the
//! viewer-scoped [`CampaignState::faction_diplomacy`] projection of the
//! proposer or the recipient, never change a public relation and never write
//! to the campaign log. A relation changes only when a declaration of war or
//! an accepted proposal is committed, and that commit is logged exactly once.
//! Movement into another faction's province is only legal at war.

use std::{collections::HashSet, fmt};

use serde::{Deserialize, Serialize};

use crate::{CampaignError, CampaignState, Faction};

/// Most gold a faction may offer as tribute with one peace proposal.
pub const MAX_PEACE_TRIBUTE: u32 = 500;

/// Committed bilateral relation between two factions.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiplomaticStatus {
    War,
    Peace,
    Alliance,
}

impl DiplomaticStatus {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::War => "War",
            Self::Peace => "Peace",
            Self::Alliance => "Alliance",
        }
    }
}

/// Public, committed relation of one unordered faction pair. The pair is
/// stored in ascending id order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiplomaticRelation {
    pub factions: [String; 2],
    pub status: DiplomaticStatus,
    /// Turn the current status was committed; campaign start is turn 1.
    pub since_turn: u32,
}

impl DiplomaticRelation {
    fn is_between(&self, first: &str, second: &str) -> bool {
        self.factions == pair(first, second)
    }
}

/// Terms a faction offers another; each is only legal from one status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProposalTerms {
    /// End a war. The proposer pays `tribute` gold to the recipient when the
    /// peace is accepted, bounded by [`MAX_PEACE_TRIBUTE`].
    Peace { tribute: u32 },
    /// Turn a peace into an alliance.
    Alliance,
}

impl ProposalTerms {
    /// Status the pair must hold for these terms to be proposed or accepted.
    #[must_use]
    pub const fn required_status(&self) -> DiplomaticStatus {
        match self {
            Self::Peace { .. } => DiplomaticStatus::War,
            Self::Alliance => DiplomaticStatus::Peace,
        }
    }

    /// Status the pair holds once these terms are accepted.
    #[must_use]
    pub const fn resulting_status(&self) -> DiplomaticStatus {
        match self {
            Self::Peace { .. } => DiplomaticStatus::Peace,
            Self::Alliance => DiplomaticStatus::Alliance,
        }
    }

    const fn tribute(&self) -> u32 {
        match self {
            Self::Peace { tribute } => *tribute,
            Self::Alliance => 0,
        }
    }
}

/// Outstanding private offer from one faction to another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiplomaticProposal {
    pub id: u32,
    pub from: String,
    pub to: String,
    pub terms: ProposalTerms,
    pub proposed_on_turn: u32,
}

/// Authoritative diplomatic state: every faction pair's committed relation
/// and the outstanding proposals, at most one per pair.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diplomacy {
    pub relations: Vec<DiplomaticRelation>,
    pub proposals: Vec<DiplomaticProposal>,
    pub next_proposal_id: u32,
}

impl Diplomacy {
    /// Every pair of `factions` at war since turn 1, with no proposals. This
    /// is the starting state and the state saves from before diplomacy load
    /// with.
    #[must_use]
    pub fn all_at_war(factions: &[Faction]) -> Self {
        let mut relations = Vec::new();
        for (index, first) in factions.iter().enumerate() {
            for second in &factions[index + 1..] {
                relations.push(DiplomaticRelation {
                    factions: pair(&first.id, &second.id),
                    status: DiplomaticStatus::War,
                    since_turn: 1,
                });
            }
        }
        relations.sort_by(|left, right| left.factions.cmp(&right.factions));
        Self {
            relations,
            proposals: Vec::new(),
            next_proposal_id: 1,
        }
    }

    /// Checks that every faction pair holds exactly one relation, in
    /// canonical order, and every proposal is legal for its pair.
    pub fn validate(&self, factions: &[Faction], turn: u32) -> Result<(), String> {
        let expected = Self::all_at_war(factions);
        let pairs: Vec<&[String; 2]> = self.relations.iter().map(|r| &r.factions).collect();
        let expected_pairs: Vec<&[String; 2]> =
            expected.relations.iter().map(|r| &r.factions).collect();
        if pairs != expected_pairs {
            return Err(
                "diplomatic relations must list every faction pair exactly once in id order".into(),
            );
        }
        for relation in &self.relations {
            if relation.since_turn == 0 || relation.since_turn > turn {
                return Err(format!(
                    "relation between {} and {} has invalid turn {}",
                    relation.factions[0], relation.factions[1], relation.since_turn
                ));
            }
        }
        let mut ids = HashSet::new();
        let mut proposal_pairs = HashSet::new();
        for proposal in &self.proposals {
            if !ids.insert(proposal.id) || proposal.id == 0 || proposal.id >= self.next_proposal_id
            {
                return Err(format!(
                    "diplomatic proposal {} has an invalid id",
                    proposal.id
                ));
            }
            let Some(relation) = self
                .relations
                .iter()
                .find(|relation| relation.is_between(&proposal.from, &proposal.to))
            else {
                return Err(format!(
                    "diplomatic proposal {} references an unknown faction pair",
                    proposal.id
                ));
            };
            if proposal.from == proposal.to
                || !proposal_pairs.insert(pair(&proposal.from, &proposal.to))
            {
                return Err(format!(
                    "diplomatic proposal {} duplicates an outstanding offer",
                    proposal.id
                ));
            }
            if relation.status != proposal.terms.required_status()
                || proposal.terms.tribute() > MAX_PEACE_TRIBUTE
                || proposal.proposed_on_turn == 0
                || proposal.proposed_on_turn > turn
            {
                return Err(format!(
                    "diplomatic proposal {} is not legal for its faction pair",
                    proposal.id
                ));
            }
        }
        Ok(())
    }

    fn relation_mut(&mut self, first: &str, second: &str) -> Option<&mut DiplomaticRelation> {
        self.relations
            .iter_mut()
            .find(|relation| relation.is_between(first, second))
    }

    fn remove_proposals_between(&mut self, first: &str, second: &str) {
        let key = pair(first, second);
        self.proposals
            .retain(|proposal| pair(&proposal.from, &proposal.to) != key);
    }
}

/// One explicit diplomatic intent of the active faction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DiplomaticCommand {
    #[serde(rename_all = "camelCase")]
    DeclareWar { target: String },
    #[serde(rename_all = "camelCase")]
    Propose {
        target: String,
        terms: ProposalTerms,
    },
    #[serde(rename_all = "camelCase")]
    Respond { proposal_id: u32, accept: bool },
    #[serde(rename_all = "camelCase")]
    Withdraw { proposal_id: u32 },
}

/// Why a diplomatic command was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiplomacyError {
    SameFaction,
    NotAtWar {
        faction: String,
        target: String,
    },
    AlreadyAtWar {
        faction: String,
        target: String,
    },
    TermsNotAvailable {
        status: DiplomaticStatus,
        terms: ProposalTerms,
    },
    ProposalOutstanding {
        faction: String,
        target: String,
    },
    TributeTooHigh {
        tribute: u32,
    },
    ProposalNotFound(u32),
    NotProposalRecipient(u32),
    NotProposalAuthor(u32),
    NotActiveFaction {
        faction: String,
    },
}

impl fmt::Display for DiplomacyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SameFaction => write!(formatter, "a faction cannot treat with itself"),
            Self::NotAtWar { faction, target } => write!(
                formatter,
                "{faction} is not at war with {target}; declare war before entering its lands"
            ),
            Self::AlreadyAtWar { faction, target } => {
                write!(formatter, "{faction} is already at war with {target}")
            }
            Self::TermsNotAvailable { status, terms } => write!(
                formatter,
                "{} terms require {}, but the relation is {}",
                terms.resulting_status().label().to_lowercase(),
                terms.required_status().label().to_lowercase(),
                status.label().to_lowercase()
            ),
            Self::ProposalOutstanding { faction, target } => write!(
                formatter,
                "a proposal between {faction} and {target} is already awaiting an answer"
            ),
            Self::TributeTooHigh { tribute } => write!(
                formatter,
                "tribute of {tribute} gold exceeds the {MAX_PEACE_TRIBUTE} gold limit"
            ),
            Self::ProposalNotFound(id) => {
                write!(formatter, "diplomatic proposal {id} does not exist")
            }
            Self::NotProposalRecipient(id) => {
                write!(
                    formatter,
                    "only the recipient may answer diplomatic proposal {id}"
                )
            }
            Self::NotProposalAuthor(id) => {
                write!(
                    formatter,
                    "only the proposer may withdraw diplomatic proposal {id}"
                )
            }
            Self::NotActiveFaction { faction } => write!(
                formatter,
                "diplomacy is only possible on {faction}'s own turn"
            ),
        }
    }
}

impl From<DiplomacyError> for CampaignError {
    fn from(error: DiplomacyError) -> Self {
        Self::Diplomacy(error)
    }
}

/// What the viewer may legally do towards one other faction right now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CounterpartDiplomacy {
    pub faction: String,
    pub status: DiplomaticStatus,
    pub since_turn: u32,
    pub can_declare_war: bool,
    pub can_propose_peace: bool,
    pub can_propose_alliance: bool,
    /// Most tribute the viewer can offer with a peace proposal now.
    pub max_tribute: u32,
    /// Why no proposal is possible, when that is the case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Viewer-scoped diplomacy: the public relation graph plus only the private
/// proposals the viewer is party to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FactionDiplomacy {
    pub viewer: String,
    pub relations: Vec<DiplomaticRelation>,
    pub counterparts: Vec<CounterpartDiplomacy>,
    pub incoming: Vec<DiplomaticProposal>,
    pub outgoing: Vec<DiplomaticProposal>,
}

impl CampaignState {
    /// Committed relation between two distinct factions.
    pub fn diplomatic_status(
        &self,
        first: &str,
        second: &str,
    ) -> Result<DiplomaticStatus, CampaignError> {
        self.faction(first)?;
        self.faction(second)?;
        if first == second {
            return Err(DiplomacyError::SameFaction.into());
        }
        self.diplomacy
            .relations
            .iter()
            .find(|relation| relation.is_between(first, second))
            .map(|relation| relation.status)
            .ok_or_else(|| CampaignError::FactionNotFound(second.to_owned()))
    }

    /// Whether `faction` may enter provinces owned by `owner`: its own, or
    /// those of a faction it is at war with.
    pub(crate) fn may_enter(&self, faction: &str, owner: &str) -> bool {
        faction == owner
            || self
                .diplomatic_status(faction, owner)
                .is_ok_and(|status| status == DiplomaticStatus::War)
    }

    /// The public committed relation graph every faction may read. Contains
    /// no proposal, treasury or military information.
    #[must_use]
    pub fn public_relations(&self) -> &[DiplomaticRelation] {
        &self.diplomacy.relations
    }

    /// Diplomacy as `viewer` may see it: every public relation, the commands
    /// it may legally issue now, and only the proposals it sent or received.
    pub fn faction_diplomacy(&self, viewer: &str) -> Result<FactionDiplomacy, CampaignError> {
        let viewer_faction = self.faction(viewer)?;
        let acting = self.diplomacy_turn_check(viewer).err();
        let counterparts = self
            .factions
            .iter()
            .filter(|faction| faction.id != viewer)
            .map(|faction| {
                let relation = self
                    .diplomacy
                    .relations
                    .iter()
                    .find(|relation| relation.is_between(viewer, &faction.id))
                    .ok_or_else(|| CampaignError::FactionNotFound(faction.id.clone()))?;
                let outstanding = self.outstanding_between(viewer, &faction.id);
                let reason = acting.as_ref().map(ToString::to_string).or_else(|| {
                    outstanding.then(|| {
                        DiplomacyError::ProposalOutstanding {
                            faction: viewer_faction.name.clone(),
                            target: faction.name.clone(),
                        }
                        .to_string()
                    })
                });
                let can_act = acting.is_none();
                let can_propose = can_act && !outstanding;
                Ok(CounterpartDiplomacy {
                    faction: faction.id.clone(),
                    status: relation.status,
                    since_turn: relation.since_turn,
                    can_declare_war: can_act && relation.status != DiplomaticStatus::War,
                    can_propose_peace: can_propose && relation.status == DiplomaticStatus::War,
                    can_propose_alliance: can_propose && relation.status == DiplomaticStatus::Peace,
                    max_tribute: viewer_faction.treasury.min(MAX_PEACE_TRIBUTE),
                    reason,
                })
            })
            .collect::<Result<Vec<_>, CampaignError>>()?;
        let party = |pick: fn(&DiplomaticProposal) -> &str| {
            self.diplomacy
                .proposals
                .iter()
                .filter(|proposal| pick(proposal) == viewer)
                .cloned()
                .collect::<Vec<_>>()
        };
        Ok(FactionDiplomacy {
            viewer: viewer.to_owned(),
            relations: self.diplomacy.relations.clone(),
            counterparts,
            incoming: party(|proposal| &proposal.to),
            outgoing: party(|proposal| &proposal.from),
        })
    }

    /// Applies one diplomatic command for the active faction.
    pub fn apply_diplomatic_command(
        &mut self,
        command: DiplomaticCommand,
    ) -> Result<(), CampaignError> {
        match command {
            DiplomaticCommand::DeclareWar { target } => self.declare_war(&target),
            DiplomaticCommand::Propose { target, terms } => {
                self.propose_diplomacy(&target, terms).map(|_| ())
            }
            DiplomaticCommand::Respond {
                proposal_id,
                accept,
            } => self.respond_to_proposal(proposal_id, accept),
            DiplomaticCommand::Withdraw { proposal_id } => self.withdraw_proposal(proposal_id),
        }
    }

    /// The active faction ends its peace or alliance with `target`. Any
    /// outstanding proposal between them lapses.
    pub fn declare_war(&mut self, target: &str) -> Result<(), CampaignError> {
        let faction = self.active_faction.clone();
        self.diplomacy_turn_check(&faction)?;
        let status = self.diplomatic_status(&faction, target)?;
        if status == DiplomaticStatus::War {
            return Err(DiplomacyError::AlreadyAtWar {
                faction: self.faction_name(&faction),
                target: self.faction_name(target),
            }
            .into());
        }
        self.commit_relation(&faction, target, DiplomaticStatus::War);
        let verb = if status == DiplomaticStatus::Alliance {
            "breaks its alliance and declares war on"
        } else {
            "declares war on"
        };
        self.log.push(format!(
            "Turn {}: {} {verb} {}.",
            self.turn,
            self.faction_name(&faction),
            self.faction_name(target)
        ));
        Ok(())
    }

    /// The active faction privately offers `terms` to `target`; returns the
    /// proposal id. Nothing public changes until the recipient accepts.
    pub fn propose_diplomacy(
        &mut self,
        target: &str,
        terms: ProposalTerms,
    ) -> Result<u32, CampaignError> {
        let faction = self.active_faction.clone();
        self.diplomacy_turn_check(&faction)?;
        let status = self.diplomatic_status(&faction, target)?;
        if status != terms.required_status() {
            return Err(DiplomacyError::TermsNotAvailable { status, terms }.into());
        }
        if self.outstanding_between(&faction, target) {
            return Err(DiplomacyError::ProposalOutstanding {
                faction: self.faction_name(&faction),
                target: self.faction_name(target),
            }
            .into());
        }
        self.check_tribute(&faction, terms.tribute())?;
        let id = self.diplomacy.next_proposal_id.max(1);
        self.diplomacy.next_proposal_id = id + 1;
        self.diplomacy.proposals.push(DiplomaticProposal {
            id,
            from: faction,
            to: target.to_owned(),
            terms,
            proposed_on_turn: self.turn,
        });
        Ok(id)
    }

    /// The active faction answers a proposal addressed to it. Accepting
    /// re-checks the terms, pays any tribute and commits the new relation;
    /// rejecting only removes the proposal.
    pub fn respond_to_proposal(&mut self, id: u32, accept: bool) -> Result<(), CampaignError> {
        let faction = self.active_faction.clone();
        self.diplomacy_turn_check(&faction)?;
        let proposal = self.proposal(id)?.clone();
        if proposal.to != faction {
            return Err(DiplomacyError::NotProposalRecipient(id).into());
        }
        if !accept {
            self.diplomacy
                .proposals
                .retain(|candidate| candidate.id != id);
            return Ok(());
        }
        let status = self.diplomatic_status(&proposal.from, &proposal.to)?;
        if status != proposal.terms.required_status() {
            return Err(DiplomacyError::TermsNotAvailable {
                status,
                terms: proposal.terms,
            }
            .into());
        }
        let tribute = proposal.terms.tribute();
        self.check_tribute(&proposal.from, tribute)?;
        if tribute > 0 {
            for faction in &mut self.factions {
                if faction.id == proposal.from {
                    faction.treasury -= tribute;
                } else if faction.id == proposal.to {
                    faction.treasury = faction.treasury.saturating_add(tribute);
                }
            }
        }
        self.commit_relation(
            &proposal.from,
            &proposal.to,
            proposal.terms.resulting_status(),
        );
        let (from, to) = (
            self.faction_name(&proposal.from),
            self.faction_name(&proposal.to),
        );
        let entry = match proposal.terms {
            ProposalTerms::Peace { tribute: 0 } => format!("{from} and {to} make peace."),
            ProposalTerms::Peace { tribute } => {
                format!("{from} and {to} make peace; {from} pays {tribute} gold in tribute.")
            }
            ProposalTerms::Alliance => format!("{from} and {to} form an alliance."),
        };
        self.log.push(format!("Turn {}: {entry}", self.turn));
        Ok(())
    }

    /// The active faction withdraws a proposal it made.
    pub fn withdraw_proposal(&mut self, id: u32) -> Result<(), CampaignError> {
        let faction = self.active_faction.clone();
        self.diplomacy_turn_check(&faction)?;
        if self.proposal(id)?.from != faction {
            return Err(DiplomacyError::NotProposalAuthor(id).into());
        }
        self.diplomacy
            .proposals
            .retain(|candidate| candidate.id != id);
        Ok(())
    }

    fn diplomacy_turn_check(&self, faction: &str) -> Result<(), CampaignError> {
        if self.pending_battle.is_some() {
            return Err(CampaignError::BattlePending);
        }
        if self.active_faction != faction {
            return Err(DiplomacyError::NotActiveFaction {
                faction: self.faction_name(faction),
            }
            .into());
        }
        Ok(())
    }

    fn check_tribute(&self, faction: &str, tribute: u32) -> Result<(), CampaignError> {
        if tribute > MAX_PEACE_TRIBUTE {
            return Err(DiplomacyError::TributeTooHigh { tribute }.into());
        }
        let treasury = self.faction(faction)?.treasury;
        if tribute > treasury {
            return Err(CampaignError::InsufficientTreasury {
                faction: faction.to_owned(),
                cost: tribute,
                treasury,
            });
        }
        Ok(())
    }

    fn outstanding_between(&self, first: &str, second: &str) -> bool {
        let key = pair(first, second);
        self.diplomacy
            .proposals
            .iter()
            .any(|proposal| pair(&proposal.from, &proposal.to) == key)
    }

    fn proposal(&self, id: u32) -> Result<&DiplomaticProposal, CampaignError> {
        self.diplomacy
            .proposals
            .iter()
            .find(|proposal| proposal.id == id)
            .ok_or_else(|| DiplomacyError::ProposalNotFound(id).into())
    }

    fn commit_relation(&mut self, first: &str, second: &str, status: DiplomaticStatus) {
        let turn = self.turn;
        if let Some(relation) = self.diplomacy.relation_mut(first, second) {
            relation.status = status;
            relation.since_turn = turn;
        }
        self.diplomacy.remove_proposals_between(first, second);
    }
}

fn pair(first: &str, second: &str) -> [String; 2] {
    if first <= second {
        [first.to_owned(), second.to_owned()]
    } else {
        [second.to_owned(), first.to_owned()]
    }
}
