//! Faction rulers, heirs and deterministic succession.
//!
//! Rulers and heirs are ordinary [`Commander`] characters: a character either
//! leads one of the faction's armies or waits at court
//! ([`Court::courtiers`]). A faction's [`Court`] names its ruler and an ordered
//! heir list by character id. A character is *living* while he leads one of
//! the faction's armies or is at its court; a commander killed in battle, or
//! captured with a surrendering army, is gone.
//!
//! Succession runs whenever battle casualties are committed:
//!
//! - **Valid succession:** when the ruler is gone, the first living heir is
//!   crowned. Dead heirs are dropped from the line.
//! - **Succession crisis:** when no heir is left, the faction enters a
//!   recoverable crisis instead of being defeated. While it lasts the faction
//!   keeps playing, but its lords withhold levies: it cannot queue
//!   recruitment. The claimants are every living character of the faction,
//!   strongest first (effective command, then experience, then id).
//! - **Resolution:** on its own turn the faction may back a claimant with
//!   [`CampaignState::resolve_succession_crisis`] for
//!   [`SUCCESSION_SETTLEMENT_COST`] gold (buying off his rivals). Otherwise,
//!   at the start of its [`SUCCESSION_CRISIS_TURNS`]-th own turn the strongest
//!   living claimant takes the throne unopposed. With no claimant at all, a
//!   regent is raised at court so the faction always recovers. Succession is
//!   never a defeat condition; defeat stays territorial.

use serde::{Deserialize, Serialize};

use crate::{CampaignError, CampaignState, CommandRating, Commander};

/// Gold needed to back a claimant before the crisis resolves itself.
pub const SUCCESSION_SETTLEMENT_COST: u32 = 250;
/// Own turns a crisis lasts before the strongest claimant is crowned.
pub const SUCCESSION_CRISIS_TURNS: u8 = 3;
/// Base command of a regent raised when no claimant is left.
const REGENT_COMMAND: CommandRating = match CommandRating::new(1) {
    Some(rating) => rating,
    None => panic!("regent command must be in range"),
};

/// A faction's ruler, line of succession and the characters at its court.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Court {
    /// Character id of the reigning ruler; `None` only during a crisis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruler: Option<String>,
    /// Ordered heir character ids; the first living heir succeeds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heirs: Vec<String>,
    /// Characters of the faction who do not lead an army.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub courtiers: Vec<Commander>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crisis: Option<SuccessionCrisis>,
}

impl Court {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// A running succession crisis: the throne is empty and no heir is left.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuccessionCrisis {
    pub started_turn: u32,
    /// Own turns of the faction that have started since the crisis began.
    pub own_turns_elapsed: u8,
}

/// A living character as the court panel shows him.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourtCharacter {
    pub id: String,
    pub name: String,
    pub effective_command: CommandRating,
    pub level: u8,
    /// Army he leads, or `None` when he is at court.
    pub army_id: Option<String>,
    pub province: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrisisProfile {
    pub started_turn: u32,
    /// Own turns left before the strongest claimant is crowned unopposed.
    pub turns_remaining: u8,
    pub settlement_cost: u32,
    /// Claimants, strongest first; empty means a regent will be raised.
    pub claimants: Vec<CourtCharacter>,
}

/// Core-computed view of a faction's court for the UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourtProfile {
    pub faction_id: String,
    pub ruler: Option<CourtCharacter>,
    pub heirs: Vec<CourtCharacter>,
    /// Living characters that may be designated first heir.
    pub heir_candidates: Vec<CourtCharacter>,
    pub crisis: Option<CrisisProfile>,
}

impl CampaignState {
    /// Every living character of `faction_id`, strongest first.
    fn living_characters(&self, faction_id: &str) -> Vec<CourtCharacter> {
        let army_characters = self
            .armies
            .iter()
            .filter(|army| army.owner == faction_id)
            .filter_map(|army| {
                army.commander
                    .as_ref()
                    .map(|commander| (commander, Some(army)))
            });
        let courtiers = self
            .factions
            .iter()
            .filter(|faction| faction.id == faction_id)
            .flat_map(|faction| faction.court.courtiers.iter())
            .map(|commander| (commander, None));
        let mut characters: Vec<(u32, CourtCharacter)> = army_characters
            .chain(courtiers)
            .map(|(commander, army)| {
                (
                    commander.experience,
                    CourtCharacter {
                        id: commander.id.clone(),
                        name: commander.name.clone(),
                        effective_command: commander.effective_command(),
                        level: commander.level(),
                        army_id: army.map(|army| army.id.clone()),
                        province: army.map(|army| army.province.clone()),
                    },
                )
            })
            .collect();
        characters.sort_by(|(left_xp, left), (right_xp, right)| {
            right
                .effective_command
                .cmp(&left.effective_command)
                .then_with(|| right_xp.cmp(left_xp))
                .then_with(|| left.id.cmp(&right.id))
        });
        characters
            .into_iter()
            .map(|(_, character)| character)
            .collect()
    }

    fn faction_index(&self, faction_id: &str) -> Result<usize, CampaignError> {
        self.factions
            .iter()
            .position(|faction| faction.id == faction_id)
            .ok_or_else(|| CampaignError::FactionNotFound(faction_id.to_owned()))
    }

    /// Crowns heirs or opens crises for every faction whose ruler is gone.
    /// Idempotent; runs whenever battle casualties are committed.
    pub(crate) fn settle_successions(&mut self) {
        for index in 0..self.factions.len() {
            let faction_id = self.factions[index].id.clone();
            let living: Vec<String> = self
                .living_characters(&faction_id)
                .into_iter()
                .map(|character| character.id)
                .collect();
            let turn = self.turn;
            let faction = &mut self.factions[index];
            let court = &mut faction.court;
            court.heirs.retain(|heir| living.contains(heir));
            if court.crisis.is_some()
                || court
                    .ruler
                    .as_ref()
                    .is_some_and(|ruler| living.contains(ruler))
            {
                continue;
            }
            if court.heirs.is_empty() {
                court.ruler = None;
                court.crisis = Some(SuccessionCrisis {
                    started_turn: turn,
                    own_turns_elapsed: 0,
                });
                let message = format!(
                    "Turn {turn}: {} has lost its ruler with no heir; a succession crisis begins.",
                    faction.name
                );
                self.log.push(message);
            } else {
                let heir = court.heirs.remove(0);
                court.ruler = Some(heir.clone());
                let faction_name = faction.name.clone();
                let name = self.character_name(&faction_id, &heir);
                self.log.push(format!(
                    "Turn {turn}: {name} succeeds to the throne of {faction_name}."
                ));
            }
        }
    }

    fn character_name(&self, faction_id: &str, character_id: &str) -> String {
        self.living_characters(faction_id)
            .into_iter()
            .find(|character| character.id == character_id)
            .map_or_else(|| character_id.to_owned(), |character| character.name)
    }

    /// Advances the active faction's crisis at the start of its own turn and
    /// crowns the strongest claimant (or a regent) when it runs out.
    pub(crate) fn advance_succession_crisis(&mut self, faction_index: usize) {
        let Some(crisis) = &mut self.factions[faction_index].court.crisis else {
            return;
        };
        crisis.own_turns_elapsed = crisis.own_turns_elapsed.saturating_add(1);
        if crisis.own_turns_elapsed < SUCCESSION_CRISIS_TURNS {
            return;
        }
        let faction_id = self.factions[faction_index].id.clone();
        if let Some(claimant) = self.living_characters(&faction_id).into_iter().next() {
            self.crown(faction_index, &claimant.id, "is crowned unopposed");
        } else {
            let faction = &mut self.factions[faction_index];
            let regent = Commander {
                id: format!("{}-regent-t{}", faction.id, self.turn),
                name: format!("Regent of {}", faction.name),
                command: REGENT_COMMAND,
                ..Commander::default()
            };
            let regent_id = regent.id.clone();
            faction.court.courtiers.push(regent);
            self.crown(faction_index, &regent_id, "takes power as regent");
        }
    }

    fn crown(&mut self, faction_index: usize, character_id: &str, verb: &str) {
        let faction_id = self.factions[faction_index].id.clone();
        let name = self.character_name(&faction_id, character_id);
        let faction = &mut self.factions[faction_index];
        faction.court.crisis = None;
        faction.court.ruler = Some(character_id.to_owned());
        faction.court.heirs.retain(|heir| heir != character_id);
        let message = format!(
            "Turn {}: {name} {verb}, ending the succession crisis in {}.",
            self.turn, faction.name
        );
        self.log.push(message);
    }

    /// Backs `claimant_id` in the active faction's succession crisis, paying
    /// [`SUCCESSION_SETTLEMENT_COST`] to end it now.
    pub fn resolve_succession_crisis(&mut self, claimant_id: &str) -> Result<(), CampaignError> {
        if self.pending_battle.is_some() {
            return Err(CampaignError::BattlePending);
        }
        let faction_id = self.active_faction.clone();
        let index = self.faction_index(&faction_id)?;
        let faction = &self.factions[index];
        if faction.court.crisis.is_none() {
            return Err(CampaignError::NoSuccessionCrisis(faction.name.clone()));
        }
        if !self
            .living_characters(&faction_id)
            .iter()
            .any(|character| character.id == claimant_id)
        {
            return Err(CampaignError::CharacterNotFound(claimant_id.to_owned()));
        }
        let treasury = self.factions[index].treasury;
        if treasury < SUCCESSION_SETTLEMENT_COST {
            return Err(CampaignError::InsufficientTreasury {
                faction: self.factions[index].name.clone(),
                cost: SUCCESSION_SETTLEMENT_COST,
                treasury,
            });
        }
        self.factions[index].treasury -= SUCCESSION_SETTLEMENT_COST;
        self.crown(
            index,
            claimant_id,
            "is crowned with the backing of the lords",
        );
        Ok(())
    }

    /// Makes a living character of the active faction its first heir.
    pub fn designate_heir(&mut self, character_id: &str) -> Result<(), CampaignError> {
        if self.pending_battle.is_some() {
            return Err(CampaignError::BattlePending);
        }
        let faction_id = self.active_faction.clone();
        let index = self.faction_index(&faction_id)?;
        let court = &self.factions[index].court;
        if court.crisis.is_some() {
            return Err(CampaignError::SuccessionCrisis(
                self.factions[index].name.clone(),
            ));
        }
        if court.ruler.as_deref() == Some(character_id) {
            return Err(CampaignError::CharacterIsRuler(character_id.to_owned()));
        }
        let name = self.character_name(&faction_id, character_id);
        if !self
            .living_characters(&faction_id)
            .iter()
            .any(|character| character.id == character_id)
        {
            return Err(CampaignError::CharacterNotFound(character_id.to_owned()));
        }
        let turn = self.turn;
        let faction = &mut self.factions[index];
        if faction.court.heirs.first().map(String::as_str) == Some(character_id) {
            return Ok(());
        }
        faction.court.heirs.retain(|heir| heir != character_id);
        faction.court.heirs.insert(0, character_id.to_owned());
        let message = format!(
            "Turn {turn}: {name} is named first heir of {}.",
            faction.name
        );
        self.log.push(message);
        Ok(())
    }

    /// Ruler, heirs and any running crisis of `faction_id`, from authoritative
    /// state.
    pub fn faction_court(&self, faction_id: &str) -> Result<CourtProfile, CampaignError> {
        let faction = self.faction(faction_id)?;
        let living = self.living_characters(faction_id);
        let find = |id: &str| living.iter().find(|character| character.id == id).cloned();
        let court = &faction.court;
        let ruler = court.ruler.as_deref().and_then(find);
        let heirs: Vec<_> = court.heirs.iter().filter_map(|id| find(id)).collect();
        let crisis = court.crisis.as_ref().map(|crisis| CrisisProfile {
            started_turn: crisis.started_turn,
            turns_remaining: SUCCESSION_CRISIS_TURNS.saturating_sub(crisis.own_turns_elapsed),
            settlement_cost: SUCCESSION_SETTLEMENT_COST,
            claimants: living.clone(),
        });
        let heir_candidates = if crisis.is_some() {
            Vec::new()
        } else {
            living
                .iter()
                .filter(|character| {
                    court.ruler.as_deref() != Some(character.id.as_str())
                        && court.heirs.first() != Some(&character.id)
                })
                .cloned()
                .collect()
        };
        Ok(CourtProfile {
            faction_id: faction_id.to_owned(),
            ruler,
            heirs,
            heir_candidates,
            crisis,
        })
    }

    /// The AI backs its strongest claimant as soon as it can pay for it.
    pub(crate) fn ai_resolve_succession(&mut self) -> Result<(), CampaignError> {
        let faction_id = self.active_faction.clone();
        let index = self.faction_index(&faction_id)?;
        if self.factions[index].court.crisis.is_none()
            || self.factions[index].treasury < SUCCESSION_SETTLEMENT_COST
        {
            return Ok(());
        }
        if let Some(claimant) = self.living_characters(&faction_id).into_iter().next() {
            self.resolve_succession_crisis(&claimant.id)?;
        }
        Ok(())
    }

    /// Commanders of armies that disband (not destroyed in battle) go home to
    /// court, so a ruler or heir is never lost to desertion.
    pub(crate) fn return_commanders_to_court(&mut self, faction_index: usize, army_ids: &[String]) {
        let returning: Vec<Commander> = self
            .armies
            .iter_mut()
            .filter(|army| army_ids.contains(&army.id))
            .filter_map(|army| army.commander.take())
            .collect();
        self.factions[faction_index]
            .court
            .courtiers
            .extend(returning);
    }

    pub(crate) fn in_succession_crisis(&self, faction_id: &str) -> bool {
        self.factions
            .iter()
            .any(|faction| faction.id == faction_id && faction.court.crisis.is_some())
    }

    /// Saves before schema 9 have no courts: the strongest living commander
    /// becomes ruler, or a regent is raised when the faction has none.
    pub(crate) fn migrate_legacy_courts(&mut self) {
        for index in 0..self.factions.len() {
            let faction_id = self.factions[index].id.clone();
            let ruler = self
                .living_characters(&faction_id)
                .into_iter()
                .next()
                .map(|character| character.id);
            let faction = &mut self.factions[index];
            faction.court.ruler = Some(ruler.unwrap_or_else(|| {
                let regent = Commander {
                    id: format!("{faction_id}-regent"),
                    name: format!("Regent of {}", faction.name),
                    command: REGENT_COMMAND,
                    ..Commander::default()
                };
                let id = regent.id.clone();
                faction.court.courtiers.push(regent);
                id
            }));
        }
    }

    /// Checks every court against the living characters of its faction.
    pub(crate) fn validate_courts(&self) -> Result<(), String> {
        for faction in &self.factions {
            let living: Vec<String> = self
                .living_characters(&faction.id)
                .into_iter()
                .map(|character| character.id)
                .collect();
            let court = &faction.court;
            match (&court.ruler, &court.crisis) {
                (Some(ruler), None) => {
                    if !living.contains(ruler) {
                        return Err(format!(
                            "faction {} ruler {ruler} is not a living character of the faction",
                            faction.id
                        ));
                    }
                }
                (None, Some(crisis)) => {
                    if crisis.started_turn > self.turn
                        || crisis.own_turns_elapsed >= SUCCESSION_CRISIS_TURNS
                    {
                        return Err(format!(
                            "faction {} has an invalid succession crisis",
                            faction.id
                        ));
                    }
                    if !court.heirs.is_empty() {
                        return Err(format!(
                            "faction {} cannot be in a succession crisis with heirs",
                            faction.id
                        ));
                    }
                }
                _ => {
                    return Err(format!(
                        "faction {} needs exactly one of a ruler or a succession crisis",
                        faction.id
                    ));
                }
            }
            for (position, heir) in court.heirs.iter().enumerate() {
                if !living.contains(heir) || court.ruler.as_ref() == Some(heir) {
                    return Err(format!(
                        "faction {} heir {heir} is not a living non-ruling character",
                        faction.id
                    ));
                }
                if court.heirs[..position].contains(heir) {
                    return Err(format!("faction {} lists heir {heir} twice", faction.id));
                }
            }
            for courtier in &court.courtiers {
                courtier.validate_progression()?;
            }
        }
        Ok(())
    }
}
