//! Core-owned province tax policy and explainable provincial income.
//!
//! Every province carries one [`TaxPolicy`]. The [`TaxPolicySpec`] table is
//! the single source of each policy's income and public-order modifiers.
//! Changing a policy is a legal campaign command for the owning faction and
//! takes effect on that faction's next income payment. [`ProvinceIncome`]
//! breaks provincial income into its wealth, settlement, building, and tax
//! parts so the UI can explain every gold piece without its own arithmetic.

use serde::{Deserialize, Serialize};

use crate::{CampaignError, CampaignState, INCOME_PER_WEALTH, Province};

/// Province-level taxation: the player's lever between income and stability.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum TaxPolicy {
    Low,
    /// Saves from before tax policies load every province at normal taxes.
    #[default]
    Normal,
    High,
}

/// Every tax policy, from lightest to heaviest.
pub const TAX_POLICIES: [TaxPolicy; 3] = [TaxPolicy::Low, TaxPolicy::Normal, TaxPolicy::High];

/// Explicit modifiers of one tax policy.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxPolicySpec {
    pub policy: TaxPolicy,
    pub label: &'static str,
    /// Percentage of the province's untaxed income the owner collects.
    pub income_percent: u32,
    /// Per-turn public-order modifier this policy applies to the province.
    pub public_order: i32,
}

impl TaxPolicy {
    #[must_use]
    pub const fn spec(self) -> TaxPolicySpec {
        match self {
            Self::Low => TaxPolicySpec {
                policy: self,
                label: "Low taxes",
                income_percent: 80,
                public_order: 2,
            },
            Self::Normal => TaxPolicySpec {
                policy: self,
                label: "Normal taxes",
                income_percent: 100,
                public_order: 0,
            },
            Self::High => TaxPolicySpec {
                policy: self,
                label: "High taxes",
                income_percent: 125,
                public_order: -2,
            },
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        self.spec().label
    }
}

/// How one province's income per faction turn is composed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvinceIncome {
    pub province_id: String,
    /// `wealth * INCOME_PER_WEALTH`.
    pub wealth_income: u32,
    pub settlement_bonus: u32,
    pub building_bonus: u32,
    /// Sum of the parts above, before taxation.
    pub untaxed: u32,
    pub tax_policy: TaxPolicy,
    pub income_percent: u32,
    /// Gold the owner collects: `untaxed * income_percent / 100`, rounded down.
    pub income: u32,
}

/// One policy the owner could choose, with its projected consequences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxPolicyOption {
    pub spec: TaxPolicySpec,
    pub selected: bool,
    pub projected_income: u32,
    /// Projected income minus the current policy's income.
    pub income_change: i64,
}

/// The authoritative taxation view for one province.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvinceTaxation {
    pub province_id: String,
    pub current: TaxPolicySpec,
    pub income: ProvinceIncome,
    pub options: Vec<TaxPolicyOption>,
    /// Whether the active faction may change the policy now.
    pub available: bool,
    pub reason: Option<String>,
}

impl Province {
    /// This province's income per owner turn under `policy`.
    #[must_use]
    pub fn income_under(&self, policy: TaxPolicy) -> ProvinceIncome {
        let wealth_income = self.wealth.saturating_mul(INCOME_PER_WEALTH);
        let settlement_bonus = self.settlement_level.spec().income_bonus;
        let building_bonus = self.building_income_bonus();
        let untaxed = wealth_income
            .saturating_add(settlement_bonus)
            .saturating_add(building_bonus);
        let income_percent = policy.spec().income_percent;
        let income =
            u32::try_from(u64::from(untaxed) * u64::from(income_percent) / 100).unwrap_or(u32::MAX);
        ProvinceIncome {
            province_id: self.id.clone(),
            wealth_income,
            settlement_bonus,
            building_bonus,
            untaxed,
            tax_policy: policy,
            income_percent,
            income,
        }
    }

    /// This province's income per owner turn under its current policy.
    #[must_use]
    pub fn income(&self) -> ProvinceIncome {
        self.income_under(self.tax_policy)
    }
}

impl CampaignState {
    pub fn province_taxation(&self, province_id: &str) -> Result<ProvinceTaxation, CampaignError> {
        let province = self.province(province_id)?;
        let income = province.income();
        let options = TAX_POLICIES
            .iter()
            .map(|&policy| {
                let projected_income = province.income_under(policy).income;
                TaxPolicyOption {
                    spec: policy.spec(),
                    selected: policy == province.tax_policy,
                    projected_income,
                    income_change: i64::from(projected_income) - i64::from(income.income),
                }
            })
            .collect();
        let reason = self
            .tax_policy_error(province_id)
            .err()
            .map(|error| self.tax_policy_reason(&error));
        Ok(ProvinceTaxation {
            province_id: province.id.clone(),
            current: province.tax_policy.spec(),
            income,
            options,
            available: reason.is_none(),
            reason,
        })
    }

    /// Sets the tax policy of a province the active faction owns. The new
    /// policy applies from the owner's next income payment; choosing the
    /// current policy again is a no-op.
    pub fn set_tax_policy(
        &mut self,
        province_id: &str,
        policy: TaxPolicy,
    ) -> Result<(), CampaignError> {
        self.tax_policy_error(province_id)?;
        let faction_name = self.faction_name(&self.active_faction);
        let turn = self.turn;
        let province = self
            .provinces
            .iter_mut()
            .find(|province| province.id == province_id)
            .ok_or_else(|| CampaignError::ProvinceNotFound(province_id.to_owned()))?;
        if province.tax_policy == policy {
            return Ok(());
        }
        province.tax_policy = policy;
        let message = format!(
            "Turn {turn}: {faction_name} sets {} in {}.",
            policy.label().to_lowercase(),
            province.name
        );
        self.log.push(message);
        Ok(())
    }

    fn tax_policy_error(&self, province_id: &str) -> Result<(), CampaignError> {
        if self.pending_battle.is_some() {
            return Err(CampaignError::BattlePending);
        }
        let province = self.province(province_id)?;
        if province.owner != self.active_faction {
            return Err(CampaignError::ProvinceNotOwned {
                province: province.name.clone(),
                owner: province.owner.clone(),
                active_faction: self.active_faction.clone(),
            });
        }
        Ok(())
    }

    fn tax_policy_reason(&self, error: &CampaignError) -> String {
        match error {
            CampaignError::BattlePending => {
                "Resolve the pending battle before changing taxes.".to_owned()
            }
            CampaignError::ProvinceNotOwned { province, .. } => format!(
                "Only {} can set taxes during this turn, and it does not control {province}.",
                self.faction_name(&self.active_faction)
            ),
            other => format!("{other}."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CampaignSave, new_campaign};

    fn province<'a>(campaign: &'a CampaignState, id: &str) -> &'a Province {
        campaign
            .provinces
            .iter()
            .find(|province| province.id == id)
            .unwrap()
    }

    #[test]
    fn policies_trade_income_for_public_order_in_order() {
        let specs: Vec<TaxPolicySpec> = TAX_POLICIES.iter().map(|policy| policy.spec()).collect();
        assert_eq!(TaxPolicy::default().spec().income_percent, 100);
        assert_eq!(TaxPolicy::default().spec().public_order, 0);
        for pair in specs.windows(2) {
            assert!(pair[1].income_percent > pair[0].income_percent);
            assert!(pair[1].public_order < pair[0].public_order);
        }
    }

    #[test]
    fn income_breakdown_explains_the_collected_gold() {
        let mut campaign = new_campaign();
        let paris = province(&campaign, "paris").clone();
        let normal = paris.income();
        assert_eq!(normal.wealth_income, paris.wealth * INCOME_PER_WEALTH);
        assert_eq!(
            normal.untaxed,
            normal.wealth_income + normal.settlement_bonus + normal.building_bonus
        );
        assert_eq!(normal.income, normal.untaxed);

        campaign.active_faction = "france".into();
        campaign.set_tax_policy("paris", TaxPolicy::High).unwrap();
        let high = province(&campaign, "paris").income();
        assert_eq!(high.untaxed, normal.untaxed);
        assert_eq!(high.income, normal.untaxed * 125 / 100);
    }

    #[test]
    fn policy_changes_apply_to_the_next_income_payment() {
        let mut campaign = new_campaign();
        let treasury = campaign.faction("england").unwrap().treasury;
        let owned: Vec<String> = campaign
            .provinces
            .iter()
            .filter(|province| province.owner == "england")
            .map(|province| province.id.clone())
            .collect();
        for id in &owned {
            campaign.set_tax_policy(id, TaxPolicy::Low).unwrap();
        }
        // Setting taxes does not pay or refund anything immediately.
        assert_eq!(campaign.faction("england").unwrap().treasury, treasury);
        let expected: u32 = owned
            .iter()
            .map(|id| province(&campaign, id).income_under(TaxPolicy::Low).income)
            .sum();

        campaign.end_turn().unwrap();
        campaign.end_turn().unwrap();
        assert_eq!(campaign.active_faction, "england");
        // Less 340 army upkeep for England's full-strength starting army.
        assert_eq!(
            campaign.faction("england").unwrap().treasury,
            treasury + expected - 340
        );
    }

    #[test]
    fn taxation_view_projects_every_policy_from_core_data() {
        let campaign = new_campaign();
        let view = campaign.province_taxation("normandy").unwrap();
        assert!(view.available);
        assert_eq!(view.current.policy, TaxPolicy::Normal);
        assert_eq!(view.options.len(), TAX_POLICIES.len());
        let normal = &view.options[1];
        assert!(normal.selected);
        assert_eq!(normal.income_change, 0);
        assert_eq!(normal.projected_income, view.income.income);
        assert!(view.options[0].income_change < 0);
        assert!(view.options[2].income_change > 0);
    }

    #[test]
    fn only_the_active_owner_may_change_taxes_outside_battle() {
        let mut campaign = new_campaign();
        assert!(matches!(
            campaign.set_tax_policy("paris", TaxPolicy::High),
            Err(CampaignError::ProvinceNotOwned { .. })
        ));
        let view = campaign.province_taxation("paris").unwrap();
        assert!(!view.available);
        assert!(view.reason.unwrap().contains("does not control"));

        campaign.move_army("england-main", "paris").unwrap();
        assert!(campaign.pending_battle.is_some());
        assert_eq!(
            campaign.set_tax_policy("normandy", TaxPolicy::High),
            Err(CampaignError::BattlePending)
        );
    }

    #[test]
    fn tax_policy_round_trips_through_saves_and_defaults_for_old_saves() {
        let mut campaign = new_campaign();
        campaign
            .set_tax_policy("normandy", TaxPolicy::High)
            .unwrap();
        let document = CampaignSave::from_campaign(campaign.clone(), "england")
            .unwrap()
            .to_json()
            .unwrap();
        let loaded = CampaignSave::from_json(&document).unwrap();
        assert_eq!(loaded.campaign, campaign);

        let mut legacy: serde_json::Value = serde_json::from_str(&document).unwrap();
        for province in legacy["campaign"]["provinces"].as_array_mut().unwrap() {
            assert!(
                province
                    .as_object_mut()
                    .unwrap()
                    .remove("taxPolicy")
                    .is_some()
            );
        }
        let loaded = CampaignSave::from_json(&legacy.to_string()).unwrap();
        assert!(
            loaded
                .campaign
                .provinces
                .iter()
                .all(|province| province.tax_policy == TaxPolicy::Normal)
        );
    }
}
