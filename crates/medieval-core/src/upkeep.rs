//! Army upkeep, desertion and replenishment at owner turn start.
//!
//! These rules run inside the guarded owner-turn economy step (see
//! `Faction::last_economy_turn`), so save/reload or repeated turn processing
//! never charges upkeep, applies desertion or replenishes twice. Human and AI
//! factions share the same path.
//!
//! Order within the economy step: provincial income is credited, then upkeep is
//! settled, then surviving formations replenish, then queued recruits arrive.
//! Freshly recruited and replenished soldiers first pay upkeep next owner turn.
//!
//! Upkeep is owed per formation (one unit kind in one army), proportional to its
//! current strength: `ceil(soldiers * batch_upkeep / batch_soldiers)`. The
//! treasury pays what it can and never goes negative. An unpaid share turns
//! into desertion: every formation loses
//! `ceil(soldiers * unpaid * DESERTION_PERCENT_AT_FULL_SHORTFALL / (due * 100))`
//! soldiers, so any shortfall costs each formation at least one soldier and a
//! fully unpaid turn costs a quarter of every formation. Formations reduced to
//! zero are disbanded; armies without soldiers are removed.
//!
//! Replenishment tops up a surviving formation (at least one soldier) towards
//! its establishment when its army stands in a province owned by the army's
//! faction (every province carries a settlement). Each formation gains at most
//! one recruitment batch of soldiers per owner turn and is charged
//! `ceil(added * recruitment_cost / batch_soldiers)` gold. When the treasury
//! cannot cover a full batch the formation gains what it can afford.
//!
//! Armies are processed in ascending army id and unit kinds in
//! [`UNIT_KINDS`] order, which fixes log and spending order independent of
//! storage order.

use serde::{Deserialize, Serialize};

use crate::{Army, CampaignError, CampaignState, UNIT_KINDS, UnitKind};

/// Share of every formation that deserts when none of the upkeep is paid.
pub const DESERTION_PERCENT_AT_FULL_SHORTFALL: u64 = 25;

/// Legal formation strength per unit kind: the soldiers the army has raised
/// through recruitment. Replenishment never exceeds it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArmyEstablishment {
    pub levy: u16,
    pub spearmen: u16,
    pub archers: u16,
    pub knights: u16,
}

impl ArmyEstablishment {
    #[must_use]
    pub fn get(&self, unit: UnitKind) -> u16 {
        match unit {
            UnitKind::Levy => self.levy,
            UnitKind::Spearmen => self.spearmen,
            UnitKind::Archers => self.archers,
            UnitKind::Knights => self.knights,
        }
    }

    pub(crate) fn get_mut(&mut self, unit: UnitKind) -> &mut u16 {
        match unit {
            UnitKind::Levy => &mut self.levy,
            UnitKind::Spearmen => &mut self.spearmen,
            UnitKind::Archers => &mut self.archers,
            UnitKind::Knights => &mut self.knights,
        }
    }
}

impl Army {
    #[must_use]
    pub fn soldiers(&self, unit: UnitKind) -> u16 {
        match unit {
            UnitKind::Levy => self.levy,
            UnitKind::Spearmen => self.spearmen,
            UnitKind::Archers => self.archers,
            UnitKind::Knights => self.knights,
        }
    }

    pub(crate) fn soldiers_mut(&mut self, unit: UnitKind) -> &mut u16 {
        match unit {
            UnitKind::Levy => &mut self.levy,
            UnitKind::Spearmen => &mut self.spearmen,
            UnitKind::Archers => &mut self.archers,
            UnitKind::Knights => &mut self.knights,
        }
    }

    /// Establishment of a formation, never below its current strength.
    #[must_use]
    pub fn formation_strength_limit(&self, unit: UnitKind) -> u16 {
        self.establishment.get(unit).max(self.soldiers(unit))
    }

    /// Establishment matching the current strength of every formation.
    #[must_use]
    pub fn current_establishment(&self) -> ArmyEstablishment {
        ArmyEstablishment {
            levy: self.levy,
            spearmen: self.spearmen,
            archers: self.archers,
            knights: self.knights,
        }
    }

    pub(crate) fn add_recruits(&mut self, unit: UnitKind, soldiers: u16) {
        // A recruited batch joining a destroyed formation founds a new one.
        let limit = if self.soldiers(unit) == 0 {
            0
        } else {
            self.formation_strength_limit(unit)
        };
        *self.establishment.get_mut(unit) = limit.saturating_add(soldiers);
        let current = self.soldiers_mut(unit);
        *current = current.saturating_add(soldiers);
    }

    fn total_soldiers(&self) -> u32 {
        UNIT_KINDS
            .iter()
            .map(|unit| u32::from(self.soldiers(*unit)))
            .sum()
    }
}

impl UnitKind {
    /// Gold owed per owner turn by one full recruitment batch of this unit.
    #[must_use]
    pub fn batch_upkeep(self) -> u32 {
        match self {
            Self::Levy => 20,
            Self::Spearmen => 30,
            Self::Archers => 40,
            Self::Knights => 60,
        }
    }

    /// Upkeep owed by a formation of `soldiers`, rounded up.
    #[must_use]
    pub fn upkeep_for(self, soldiers: u16) -> u32 {
        let batch = u32::from(self.spec().soldiers);
        (u32::from(soldiers) * self.batch_upkeep()).div_ceil(batch)
    }

    /// Soldiers recruited in one batch.
    #[must_use]
    pub fn batch_soldiers(self) -> u16 {
        self.spec().soldiers
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormationUpkeep {
    pub army_id: String,
    pub unit: UnitKind,
    pub soldiers: u16,
    pub upkeep: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormationDesertion {
    pub army_id: String,
    pub unit: UnitKind,
    pub deserters: u16,
    pub remaining: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormationReplenishment {
    pub army_id: String,
    pub unit: UnitKind,
    pub soldiers: u16,
    pub cost: u32,
}

/// One owner-turn economy step: applied at turn start and projected ahead by
/// [`CampaignState::treasury_forecast`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreasuryForecast {
    pub faction_id: String,
    /// Owner turn the step runs on.
    pub turn: u32,
    pub treasury_before: u32,
    pub income: u32,
    pub upkeep_due: u32,
    pub upkeep_paid: u32,
    pub upkeep_unpaid: u32,
    pub upkeep: Vec<FormationUpkeep>,
    pub desertions: Vec<FormationDesertion>,
    pub disbanded_armies: Vec<String>,
    pub replenishment: Vec<FormationReplenishment>,
    pub replenishment_cost: u32,
    pub treasury_after: u32,
}

impl CampaignState {
    /// Projects the faction's next owner-turn economy step (income, upkeep,
    /// desertion, replenishment) as if nothing else changes before it.
    pub fn treasury_forecast(&self, faction_id: &str) -> Result<TreasuryForecast, CampaignError> {
        self.project_turn_start(faction_id)
            .map(|(_, forecast)| forecast)
    }

    /// Runs the faction's next owner-turn economy step on a clone and returns
    /// the projected campaign alongside the step.
    pub(crate) fn project_turn_start(
        &self,
        faction_id: &str,
    ) -> Result<(CampaignState, TreasuryForecast), CampaignError> {
        let faction_count = self.factions.len();
        let faction_index = self
            .factions
            .iter()
            .position(|faction| faction.id == faction_id)
            .ok_or_else(|| CampaignError::FactionNotFound(faction_id.to_owned()))?;
        let active_index = self
            .factions
            .iter()
            .position(|faction| faction.id == self.active_faction)
            .unwrap_or(0);
        let distance = (faction_index + faction_count - active_index) % faction_count;
        let processed = self.factions[faction_index].last_economy_turn == Some(self.turn);
        let steps = if distance == 0 && processed {
            faction_count
        } else {
            distance
        };

        let mut projected = self.clone();
        projected.turn += u32::try_from(steps).unwrap_or(u32::MAX);
        projected.active_faction = faction_id.to_owned();
        projected.pending_battle = None;
        projected.pending_tactical_result = None;
        let forecast = projected
            .apply_turn_start()?
            .ok_or_else(|| CampaignError::FactionNotFound(faction_id.to_owned()))?;
        Ok((projected, forecast))
    }

    /// Settles upkeep for the faction's armies after income has been credited.
    pub(crate) fn settle_army_upkeep(
        &mut self,
        faction_index: usize,
        forecast: &mut TreasuryForecast,
    ) {
        let faction_id = self.factions[faction_index].id.clone();
        let mut order = self.owned_army_order(&faction_id);
        order.retain(|index| self.armies[*index].total_soldiers() > 0);

        for index in &order {
            let army = &self.armies[*index];
            for unit in UNIT_KINDS {
                let soldiers = army.soldiers(unit);
                if soldiers > 0 {
                    forecast.upkeep.push(FormationUpkeep {
                        army_id: army.id.clone(),
                        unit,
                        soldiers,
                        upkeep: unit.upkeep_for(soldiers),
                    });
                }
            }
        }
        let due = forecast
            .upkeep
            .iter()
            .map(|line| line.upkeep)
            .fold(0_u32, u32::saturating_add);
        let treasury = self.factions[faction_index].treasury;
        let paid = due.min(treasury);
        let unpaid = due - paid;
        self.factions[faction_index].treasury = treasury - paid;
        forecast.upkeep_due = due;
        forecast.upkeep_paid = paid;
        forecast.upkeep_unpaid = unpaid;

        let faction_name = self.factions[faction_index].name.clone();
        if due > 0 {
            self.log.push(format!(
                "Turn {}: {} pays {} of {} gold in army upkeep.",
                self.turn, faction_name, paid, due
            ));
        }
        if unpaid == 0 {
            return;
        }

        for index in &order {
            let army = &mut self.armies[*index];
            for unit in UNIT_KINDS {
                let soldiers = army.soldiers(unit);
                if soldiers == 0 {
                    continue;
                }
                let deserters =
                    (u64::from(soldiers) * u64::from(unpaid) * DESERTION_PERCENT_AT_FULL_SHORTFALL)
                        .div_ceil(u64::from(due) * 100)
                        .min(u64::from(soldiers)) as u16;
                let remaining = soldiers - deserters;
                *army.soldiers_mut(unit) = remaining;
                if remaining == 0 {
                    *army.establishment.get_mut(unit) = 0;
                }
                forecast.desertions.push(FormationDesertion {
                    army_id: army.id.clone(),
                    unit,
                    deserters,
                    remaining,
                });
            }
        }
        let deserted: u32 = forecast
            .desertions
            .iter()
            .map(|line| u32::from(line.deserters))
            .sum();
        self.log.push(format!(
            "Turn {}: {} soldiers of {} desert over {} gold of unpaid upkeep.",
            self.turn, deserted, faction_name, unpaid
        ));

        let disbanded: Vec<String> = order
            .iter()
            .map(|index| &self.armies[*index])
            .filter(|army| army.total_soldiers() == 0)
            .map(|army| army.id.clone())
            .collect();
        for army_id in &disbanded {
            self.log.push(format!(
                "Turn {}: {} disbands after its last soldiers desert.",
                self.turn, army_id
            ));
        }
        self.return_commanders_to_court(faction_index, &disbanded);
        self.armies.retain(|army| !disbanded.contains(&army.id));
        forecast.disbanded_armies = disbanded;
    }

    /// Replenishes surviving formations standing in provinces their faction
    /// owns, at most one batch per formation per owner turn.
    pub(crate) fn replenish_armies(
        &mut self,
        faction_index: usize,
        forecast: &mut TreasuryForecast,
    ) {
        let faction_id = self.factions[faction_index].id.clone();
        for index in self.owned_army_order(&faction_id) {
            let in_own_province = self.provinces.iter().any(|province| {
                province.id == self.armies[index].province && province.owner == faction_id
            });
            if !in_own_province {
                continue;
            }
            for unit in UNIT_KINDS {
                let army = &self.armies[index];
                let soldiers = army.soldiers(unit);
                let missing = army.formation_strength_limit(unit) - soldiers;
                if soldiers == 0 || missing == 0 {
                    continue;
                }
                let batch = u64::from(unit.batch_soldiers());
                let cost_per_batch = u64::from(unit.recruitment_cost());
                let treasury = u64::from(self.factions[faction_index].treasury);
                let affordable = treasury * batch / cost_per_batch;
                let added = u64::from(missing).min(batch).min(affordable) as u16;
                if added == 0 {
                    continue;
                }
                let cost = (u64::from(added) * cost_per_batch).div_ceil(batch) as u32;
                self.factions[faction_index].treasury -= cost;
                let army = &mut self.armies[index];
                *army.soldiers_mut(unit) = soldiers + added;
                forecast.replenishment_cost += cost;
                forecast.replenishment.push(FormationReplenishment {
                    army_id: army.id.clone(),
                    unit,
                    soldiers: added,
                    cost,
                });
                self.log.push(format!(
                    "Turn {}: {} replenishes {} {} for {} gold.",
                    self.turn,
                    army.id,
                    added,
                    unit.label(),
                    cost
                ));
            }
        }
    }

    fn owned_army_order(&self, faction_id: &str) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.armies.len())
            .filter(|index| self.armies[*index].owner == faction_id)
            .collect();
        order.sort_by(|left, right| self.armies[*left].id.cmp(&self.armies[*right].id));
        order
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CampaignSave, new_campaign};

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

    fn empty_economy(campaign: &CampaignState, faction_index: usize) -> TreasuryForecast {
        TreasuryForecast {
            faction_id: campaign.factions[faction_index].id.clone(),
            turn: campaign.turn,
            treasury_before: campaign.factions[faction_index].treasury,
            income: 0,
            upkeep_due: 0,
            upkeep_paid: 0,
            upkeep_unpaid: 0,
            upkeep: Vec::new(),
            desertions: Vec::new(),
            disbanded_armies: Vec::new(),
            replenishment: Vec::new(),
            replenishment_cost: 0,
            treasury_after: 0,
        }
    }

    /// Settles England's upkeep against the given treasury.
    fn settle(campaign: &mut CampaignState, treasury: u32) -> TreasuryForecast {
        campaign.factions[0].treasury = treasury;
        let mut economy = empty_economy(campaign, 0);
        campaign.settle_army_upkeep(0, &mut economy);
        economy
    }

    fn strengths(army: &Army) -> [u16; 4] {
        UNIT_KINDS.map(|unit| army.soldiers(unit))
    }

    #[test]
    fn upkeep_scales_with_current_formation_strength() {
        assert_eq!(UnitKind::Levy.upkeep_for(40), 20);
        assert_eq!(UnitKind::Levy.upkeep_for(120), 60);
        assert_eq!(UnitKind::Spearmen.upkeep_for(80), 80);
        assert_eq!(UnitKind::Archers.upkeep_for(40), 80);
        assert_eq!(UnitKind::Knights.upkeep_for(20), 120);
        // Partial formations round up.
        assert_eq!(UnitKind::Knights.upkeep_for(1), 6);
        assert_eq!(UnitKind::Levy.upkeep_for(1), 1);
        assert_eq!(UnitKind::Levy.upkeep_for(0), 0);
    }

    #[test]
    fn full_payment_spends_upkeep_without_desertion() {
        let mut campaign = new_campaign();
        let economy = settle(&mut campaign, 1_000);
        assert_eq!(economy.upkeep_due, 340);
        assert_eq!(economy.upkeep_paid, 340);
        assert_eq!(economy.upkeep_unpaid, 0);
        assert!(economy.desertions.is_empty());
        assert_eq!(campaign.factions[0].treasury, 660);
        assert_eq!(
            strengths(army(&campaign, "england-main")),
            [120, 80, 40, 20]
        );
    }

    #[test]
    fn zero_treasury_deserts_a_quarter_of_every_formation_without_debt() {
        let mut campaign = new_campaign();
        let economy = settle(&mut campaign, 0);
        assert_eq!(economy.upkeep_paid, 0);
        assert_eq!(economy.upkeep_unpaid, 340);
        assert_eq!(campaign.factions[0].treasury, 0);
        assert_eq!(strengths(army(&campaign, "england-main")), [90, 60, 30, 15]);
        assert_eq!(economy.desertions.len(), 4);
        // France is untouched by England's shortfall.
        assert_eq!(strengths(army(&campaign, "france-main")), [120, 80, 40, 20]);
    }

    #[test]
    fn partial_shortfall_deserts_the_unpaid_share_rounded_up() {
        let mut campaign = new_campaign();
        let economy = settle(&mut campaign, 170);
        assert_eq!(economy.upkeep_paid, 170);
        assert_eq!(economy.upkeep_unpaid, 170);
        assert_eq!(campaign.factions[0].treasury, 0);
        // Half unpaid: 12.5% of each formation, rounded up.
        assert_eq!(
            strengths(army(&campaign, "england-main")),
            [105, 70, 35, 17]
        );
    }

    #[test]
    fn continued_shortfalls_disband_depleted_formations_and_armies() {
        let mut campaign = new_campaign();
        let main = army_mut(&mut campaign, "england-main");
        main.levy = 0;
        main.spearmen = 0;
        main.archers = 0;
        main.knights = 1;
        let economy = settle(&mut campaign, 0);
        assert_eq!(economy.disbanded_armies, vec!["england-main".to_owned()]);
        assert!(campaign.armies.iter().all(|army| army.id != "england-main"));

        let mut campaign = new_campaign();
        army_mut(&mut campaign, "england-main").knights = 1;
        settle(&mut campaign, 0);
        let main = army(&campaign, "england-main");
        assert_eq!(main.knights, 0);
        assert_eq!(main.establishment.knights, 0);
        assert_eq!(main.levy, 90);
    }

    #[test]
    fn multi_army_settlement_is_storage_order_independent() {
        let mut campaign = new_campaign();
        let mut second = army(&campaign, "england-main").clone();
        second.id = "england-a-second".into();
        second.levy = 40;
        campaign.armies.push(second);
        let mut reversed = campaign.clone();
        reversed.armies.reverse();

        let economy = settle(&mut campaign, 100);
        let reversed_economy = settle(&mut reversed, 100);
        assert_eq!(economy, reversed_economy);
        assert_eq!(economy.upkeep[0].army_id, "england-a-second");
        assert_eq!(economy.desertions[0].army_id, "england-a-second");
        for id in ["england-main", "england-a-second"] {
            assert_eq!(army(&campaign, id), army(&reversed, id));
        }
    }

    #[test]
    fn casualties_replenish_one_batch_per_owner_turn_in_owned_provinces() {
        let mut campaign = new_campaign();
        // Tactical casualties lower strength and leave the establishment.
        let main = army_mut(&mut campaign, "england-main");
        main.levy = 60;
        main.knights = 12;

        let forecast = campaign.treasury_forecast("england").unwrap();
        campaign.end_turn().unwrap();
        campaign.end_turn().unwrap();
        assert_eq!(campaign.active_faction, "england");

        let main = army(&campaign, "england-main");
        assert_eq!(strengths(main), [100, 80, 40, 20]);
        assert_eq!(
            forecast.replenishment,
            vec![
                FormationReplenishment {
                    army_id: "england-main".into(),
                    unit: UnitKind::Levy,
                    soldiers: 40,
                    cost: 120,
                },
                FormationReplenishment {
                    army_id: "england-main".into(),
                    unit: UnitKind::Knights,
                    soldiers: 8,
                    cost: 400,
                },
            ]
        );
        assert_eq!(
            forecast.treasury_after,
            forecast.treasury_before + forecast.income
                - forecast.upkeep_paid
                - forecast.replenishment_cost
        );
        assert_eq!(campaign.factions[0].treasury, forecast.treasury_after);

        // Repeated turn-start processing never replenishes or charges twice.
        let before = campaign.clone();
        assert_eq!(campaign.apply_turn_start().unwrap(), None);
        assert_eq!(campaign, before);

        // The next owner turn tops the levy up to its establishment only.
        campaign.end_turn().unwrap();
        campaign.end_turn().unwrap();
        assert_eq!(
            strengths(army(&campaign, "england-main")),
            [120, 80, 40, 20]
        );
    }

    #[test]
    fn replenishment_requires_an_owned_province_and_surviving_soldiers() {
        let mut campaign = new_campaign();
        let main = army_mut(&mut campaign, "england-main");
        main.levy = 60;
        main.knights = 0;
        main.province = "paris".into();
        let forecast = campaign.treasury_forecast("england").unwrap();
        assert!(forecast.replenishment.is_empty());

        army_mut(&mut campaign, "england-main").province = "normandy".into();
        let forecast = campaign.treasury_forecast("england").unwrap();
        assert_eq!(forecast.replenishment.len(), 1);
        assert_eq!(forecast.replenishment[0].unit, UnitKind::Levy);
    }

    #[test]
    fn replenishment_buys_what_the_treasury_affords() {
        let mut campaign = new_campaign();
        army_mut(&mut campaign, "england-main").knights = 10;
        let mut economy = empty_economy(&campaign, 0);
        campaign.factions[0].treasury = 230;
        campaign.replenish_armies(0, &mut economy);
        // 50 gold per knight: four knights for 200, 30 gold left over.
        assert_eq!(army(&campaign, "england-main").knights, 14);
        assert_eq!(economy.replenishment_cost, 200);
        assert_eq!(campaign.factions[0].treasury, 30);
    }

    #[test]
    fn recruits_joining_a_destroyed_formation_found_a_new_establishment() {
        let mut army = new_campaign().armies[0].clone();
        army.knights = 0;
        army.add_recruits(UnitKind::Knights, 10);
        assert_eq!(army.establishment.knights, 10);

        army.levy = 100;
        army.add_recruits(UnitKind::Levy, 40);
        assert_eq!(army.levy, 140);
        assert_eq!(army.establishment.levy, 160);
    }

    #[test]
    fn forecast_matches_the_applied_turn_and_projects_upcoming_desertion() {
        let mut campaign = new_campaign();
        let forecast = campaign.treasury_forecast("france").unwrap();
        assert_eq!(forecast.turn, 2);
        assert_eq!(forecast.upkeep_due, 340);
        campaign.end_turn().unwrap();
        assert_eq!(
            campaign.faction("france").unwrap().treasury,
            forecast.treasury_after
        );

        // France already processed turn 2, so its forecast is for turn 4.
        let next = campaign.treasury_forecast("france").unwrap();
        assert_eq!(next.turn, 4);

        let mut broke = new_campaign();
        for province in &mut broke.provinces {
            province.owner = "france".into();
        }
        broke.factions[0].treasury = 0;
        let forecast = broke.treasury_forecast("england").unwrap();
        assert_eq!(forecast.income, 0);
        assert_eq!(forecast.upkeep_unpaid, 340);
        assert_eq!(forecast.desertions.len(), 4);
        // Forecasting never mutates the campaign.
        assert_eq!(strengths(army(&broke, "england-main")), [120, 80, 40, 20]);
    }

    #[test]
    fn pre_establishment_saves_start_at_current_strength() {
        let mut campaign = new_campaign();
        army_mut(&mut campaign, "england-main").levy = 70;
        let save = CampaignSave::from_campaign(campaign, "england").unwrap();
        let mut document: serde_json::Value =
            serde_json::from_str(&save.to_json().unwrap()).unwrap();
        document["schemaVersion"] = serde_json::json!(6);
        crate::save::remove_courts(&mut document);
        document["campaign"]
            .as_object_mut()
            .unwrap()
            .remove("diplomacy");
        for army in document["campaign"]["armies"].as_array_mut().unwrap() {
            army.as_object_mut().unwrap().remove("establishment");
        }
        let migrated = CampaignSave::from_json(&document.to_string()).unwrap();
        let main = army(&migrated.campaign, "england-main");
        assert_eq!(main.establishment, main.current_establishment());
        assert_eq!(main.establishment.levy, 70);

        let reloaded = CampaignSave::from_json(&migrated.to_json().unwrap()).unwrap();
        assert_eq!(reloaded, migrated);
    }
}
