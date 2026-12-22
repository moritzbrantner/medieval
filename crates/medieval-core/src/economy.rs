//! Strategic finances for one faction: the current treasury, the projected next
//! owner-turn economy step, and gold already committed to construction and
//! recruitment.
//!
//! Every number is produced here from the authoritative campaign state so the
//! UI never repeats economic arithmetic. Construction, settlement upgrades and
//! recruitment are paid when queued, so commitments are already out of the
//! treasury; they are listed to explain where the gold went and what arrives.

use serde::Serialize;

use crate::{
    CampaignError, CampaignState, ProvinceIncome, TreasuryForecast, UnitKind,
    buildings::building_level_label,
};

/// A construction or settlement upgrade the faction has already paid for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConstructionCommitment {
    pub province_id: String,
    /// What completes, e.g. `"Farmland"` or `"Town"`.
    pub label: String,
    pub cost: u32,
    pub ready_on_turn: u32,
}

/// A recruitment order the faction has already paid for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecruitmentCommitment {
    pub province_id: String,
    pub unit: UnitKind,
    pub label: String,
    pub soldiers: u16,
    pub cost: u32,
    pub ready_on_turn: u32,
    /// Upkeep the recruits will owe every owner turn once they have arrived.
    pub upkeep: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EconomyOverview {
    pub faction_id: String,
    pub treasury: u32,
    /// The next owner-turn economy step for this faction.
    pub forecast: TreasuryForecast,
    /// Per-province income on the forecast turn; sums to `forecast.income`.
    pub income_sources: Vec<ProvinceIncome>,
    /// Queued construction and settlement upgrades, earliest first.
    pub construction: Vec<ConstructionCommitment>,
    pub construction_committed: u32,
    /// Queued recruitment, earliest first.
    pub recruitment: Vec<RecruitmentCommitment>,
    pub recruitment_committed: u32,
    /// Upkeep added per owner turn once every queued recruit has arrived.
    pub recruitment_upkeep: u32,
}

impl CampaignState {
    /// The faction's finances: treasury, next-turn forecast with per-province
    /// income, and paid-for construction and recruitment still in progress.
    pub fn economy_overview(&self, faction_id: &str) -> Result<EconomyOverview, CampaignError> {
        let treasury = self.faction(faction_id)?.treasury;
        let (projected, forecast) = self.project_turn_start(faction_id)?;
        let income_sources = projected
            .provinces
            .iter()
            .filter(|province| province.owner == faction_id)
            .map(crate::Province::income)
            .collect();

        let mut construction: Vec<ConstructionCommitment> = self
            .settlement_upgrades
            .iter()
            .filter(|order| order.faction_id == faction_id)
            .map(|order| ConstructionCommitment {
                province_id: order.province_id.clone(),
                label: order.target_level.label().to_owned(),
                cost: order.cost,
                ready_on_turn: order.ready_on_turn,
            })
            .chain(
                self.construction_queue
                    .iter()
                    .filter(|order| order.faction_id == faction_id)
                    .map(|order| ConstructionCommitment {
                        province_id: order.province_id.clone(),
                        label: building_level_label(order.building, order.target_level),
                        cost: order.cost,
                        ready_on_turn: order.ready_on_turn,
                    }),
            )
            .collect();
        construction.sort_by_key(|commitment| commitment.ready_on_turn);

        let mut recruitment: Vec<RecruitmentCommitment> = self
            .recruitment_queue
            .iter()
            .filter(|order| order.faction_id == faction_id)
            .map(|order| RecruitmentCommitment {
                province_id: order.province_id.clone(),
                unit: order.unit,
                label: order.label.clone(),
                soldiers: order.soldiers,
                cost: order.cost,
                ready_on_turn: order.ready_on_turn,
                upkeep: order.unit.upkeep_for(order.soldiers),
            })
            .collect();
        recruitment.sort_by_key(|commitment| commitment.ready_on_turn);

        Ok(EconomyOverview {
            faction_id: faction_id.to_owned(),
            treasury,
            forecast,
            income_sources,
            construction_committed: sum(construction.iter().map(|line| line.cost)),
            construction,
            recruitment_committed: sum(recruitment.iter().map(|line| line.cost)),
            recruitment_upkeep: sum(recruitment.iter().map(|line| line.upkeep)),
            recruitment,
        })
    }
}

fn sum(values: impl Iterator<Item = u32>) -> u32 {
    values.fold(0, u32::saturating_add)
}

#[cfg(test)]
mod tests {
    use crate::{BuildingId, UnitKind, new_campaign};

    #[test]
    fn overview_matches_the_forecast_and_lists_paid_commitments() {
        let mut campaign = new_campaign();
        campaign
            .queue_construction("wessex", BuildingId::Farms)
            .unwrap();
        campaign.queue_settlement_upgrade("normandy").unwrap();
        campaign
            .queue_recruitment("normandy", UnitKind::Levy)
            .unwrap();

        let overview = campaign.economy_overview("england").unwrap();
        assert_eq!(overview.treasury, campaign.factions[0].treasury);
        assert_eq!(
            overview.forecast,
            campaign.treasury_forecast("england").unwrap()
        );
        assert_eq!(
            overview
                .income_sources
                .iter()
                .map(|line| line.income)
                .sum::<u32>(),
            overview.forecast.income
        );

        let farms = overview
            .construction
            .iter()
            .find(|line| line.province_id == "wessex")
            .unwrap();
        assert_eq!((farms.cost, farms.ready_on_turn), (250, 3));
        assert_eq!(
            overview.construction_committed,
            overview
                .construction
                .iter()
                .map(|line| line.cost)
                .sum::<u32>()
        );

        assert_eq!(overview.recruitment.len(), 1);
        let levy = &overview.recruitment[0];
        assert_eq!((levy.soldiers, levy.cost, levy.upkeep), (40, 120, 20));
        assert_eq!(overview.recruitment_committed, 120);
        assert_eq!(overview.recruitment_upkeep, 20);

        // Other factions' orders never appear.
        let france = campaign.economy_overview("france").unwrap();
        assert!(france.construction.is_empty() && france.recruitment.is_empty());
    }

    #[test]
    fn income_sources_include_construction_completing_on_the_forecast_turn() {
        let mut campaign = new_campaign();
        campaign
            .queue_construction("wessex", BuildingId::Farms)
            .unwrap();
        let before = campaign.economy_overview("england").unwrap();
        campaign.end_turn().unwrap();
        campaign.end_turn().unwrap();
        // England's turn 3 completed the farms; its next forecast (turn 5)
        // keeps them, and the turn-3 overview already projected them.
        let wessex = |overview: &super::EconomyOverview| {
            overview
                .income_sources
                .iter()
                .find(|line| line.province_id == "wessex")
                .unwrap()
                .building_bonus
        };
        assert!(wessex(&before) > 0);
        let after = campaign.economy_overview("england").unwrap();
        assert_eq!(wessex(&after), wessex(&before));
        assert!(after.construction.is_empty());
    }
}
