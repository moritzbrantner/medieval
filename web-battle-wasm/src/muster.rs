//! The sandbox muster: what an army may cost, and where it deploys.

use medieval_core::{
    BattlePoint, BattleSide, BattlefieldLocation, FlatBattlefield, Formation, TacticalBattle,
    TacticalUnit, UnitKind,
};
use serde::{Deserialize, Serialize};

const ARCHER_RANGE_MM: u32 = 25_000;
const SANDBOX_ARMY_BUDGET: u32 = 1_500;
const MAX_SANDBOX_BATTALIONS: u32 = 12;
/// Sandbox player rows: anchors on one line, each footprint fully inside the
/// attacker zone (the widest battalion, 30 levy files, spans 1–31 m), the
/// first footprint starting 8 m from the near edge and a 3 m gap between
/// neighbouring footprints, so every legal muster opens legally deployed.
const PLAYER_DEPLOYMENT_X_MM: u32 = 16_000;
const PLAYER_DEPLOYMENT_FIRST_EDGE_MM: i64 = 8_000;
const PLAYER_DEPLOYMENT_ROW_GAP_MM: i64 = 3_000;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SandboxArmySelection {
    pub(crate) levy: u16,
    pub(crate) spearmen: u16,
    pub(crate) archers: u16,
    pub(crate) knights: u16,
}

impl SandboxArmySelection {
    fn entries(self) -> [(UnitKind, u16); 4] {
        [
            (UnitKind::Levy, self.levy),
            (UnitKind::Spearmen, self.spearmen),
            (UnitKind::Archers, self.archers),
            (UnitKind::Knights, self.knights),
        ]
    }

    fn battalion_count(self) -> u32 {
        self.entries()
            .into_iter()
            .map(|(_, count)| u32::from(count))
            .sum()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArmySetupUnit {
    unit: UnitKind,
    label: &'static str,
    cost: u32,
    selected: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ArmySetupQuote {
    budget: u32,
    spent: u32,
    remaining: u32,
    battalions: u32,
    max_battalions: u32,
    can_start: bool,
    reason: Option<&'static str>,
    units: Vec<ArmySetupUnit>,
}

pub(crate) fn army_setup_quote(selection: SandboxArmySelection) -> ArmySetupQuote {
    let battalions = selection.battalion_count();
    let mut spent = 0_u32;
    let mut units = Vec::with_capacity(4);
    for (unit, selected) in selection.entries() {
        let cost = unit.recruitment_cost();
        spent = spent.saturating_add(cost.saturating_mul(u32::from(selected)));
        units.push(ArmySetupUnit {
            unit,
            label: unit.label(),
            cost,
            selected,
        });
    }
    let reason = if battalions == 0 {
        Some("Choose at least one battalion.")
    } else if battalions > MAX_SANDBOX_BATTALIONS {
        Some("The field command can coordinate at most 12 battalions.")
    } else if spent > SANDBOX_ARMY_BUDGET {
        Some("This army exceeds the available muster budget.")
    } else {
        None
    };
    ArmySetupQuote {
        budget: SANDBOX_ARMY_BUDGET,
        spent,
        remaining: SANDBOX_ARMY_BUDGET.saturating_sub(spent),
        battalions,
        max_battalions: MAX_SANDBOX_BATTALIONS,
        can_start: reason.is_none(),
        reason,
        units,
    }
}

fn validate_army_selection(selection: SandboxArmySelection) -> Result<(), String> {
    let quote = army_setup_quote(selection);
    if quote.can_start {
        Ok(())
    } else {
        Err(quote
            .reason
            .unwrap_or("the selected army is not valid")
            .to_owned())
    }
}

pub(crate) fn sample_battle(
    selection: SandboxArmySelection,
    location: BattlefieldLocation,
) -> Result<TacticalBattle, String> {
    validate_army_selection(selection)?;
    let battlefield = FlatBattlefield::new(100_000, 100_000);
    let mut units = player_units(selection);
    units.extend(opponent_units());
    match location {
        BattlefieldLocation::MountainPass => {
            TacticalBattle::deploy_siege_at_location(battlefield, units, location)
        }
        BattlefieldLocation::ForestClearing | BattlefieldLocation::RiverFord => {
            TacticalBattle::deploy_at_location(battlefield, units, location)
        }
    }
    .and_then(TacticalBattle::into_deployment)
    .map_err(|error| error.to_string())
}

/// Stacks the muster front to back along the deployment line: each row's
/// core footprint starts a fixed gap after the previous one ends.
fn player_units(selection: SandboxArmySelection) -> Vec<TacticalUnit> {
    let mut units = Vec::new();
    let mut next_edge_mm = PLAYER_DEPLOYMENT_FIRST_EDGE_MM;
    for (kind, count) in selection.entries() {
        for index in 0..count {
            let at = |y_mm| {
                if index == 0 {
                    canonical_player_unit(kind, y_mm)
                } else {
                    None
                }
                .unwrap_or_else(|| extra_player_unit(kind, index, y_mm))
            };
            // Built at y = 0, the footprint reports its extent below and
            // above the anchor directly.
            let extent = at(0).formation_footprint();
            let y_mm = next_edge_mm - extent.min_y_mm;
            next_edge_mm = y_mm + extent.max_y_mm + PLAYER_DEPLOYMENT_ROW_GAP_MM;
            units.push(at(
                u32::try_from(y_mm).expect("sandbox rows lie on the battlefield")
            ));
        }
    }
    units
}

fn canonical_player_unit(kind: UnitKind, y_mm: u32) -> Option<TacticalUnit> {
    match kind {
        UnitKind::Levy => None,
        UnitKind::Spearmen => Some(unit(
            "attacker-spears",
            UnitKind::Spearmen,
            BattleSide::Attacker,
            110,
            PLAYER_DEPLOYMENT_X_MM,
            y_mm,
            Formation::Line { files: 28 },
            450,
        )),
        UnitKind::Archers => Some(
            unit(
                "attacker-archers",
                UnitKind::Archers,
                BattleSide::Attacker,
                80,
                PLAYER_DEPLOYMENT_X_MM,
                y_mm,
                Formation::Line { files: 24 },
                420,
            )
            .with_attack_range_mm(ARCHER_RANGE_MM),
        ),
        UnitKind::Knights => Some(unit(
            "attacker-knights",
            UnitKind::Knights,
            BattleSide::Attacker,
            44,
            PLAYER_DEPLOYMENT_X_MM,
            y_mm,
            Formation::Column { files: 12 },
            850,
        )),
    }
}

fn extra_player_unit(kind: UnitKind, index: u16, y_mm: u32) -> TacticalUnit {
    let slug = match kind {
        UnitKind::Levy => "levy",
        UnitKind::Spearmen => "spears",
        UnitKind::Archers => "archers",
        UnitKind::Knights => "knights",
    };
    let id = if index == 0 {
        format!("attacker-{slug}")
    } else {
        format!("attacker-{slug}-{}", index + 1)
    };
    let (soldiers, formation, speed_mm_per_tick) = match kind {
        UnitKind::Levy => (120, Formation::Line { files: 30 }, 380),
        UnitKind::Spearmen => (110, Formation::Line { files: 28 }, 450),
        UnitKind::Archers => (80, Formation::Line { files: 24 }, 420),
        UnitKind::Knights => (44, Formation::Column { files: 12 }, 850),
    };
    let unit = unit(
        &id,
        kind,
        BattleSide::Attacker,
        soldiers,
        PLAYER_DEPLOYMENT_X_MM,
        y_mm,
        formation,
        speed_mm_per_tick,
    );
    if kind == UnitKind::Archers {
        unit.with_attack_range_mm(ARCHER_RANGE_MM)
    } else {
        unit
    }
}

fn opponent_units() -> Vec<TacticalUnit> {
    vec![
        unit(
            "defender-spears",
            UnitKind::Spearmen,
            BattleSide::Defender,
            110,
            83_000,
            24_000,
            Formation::Line { files: 28 },
            430,
        ),
        unit(
            "defender-archers",
            UnitKind::Archers,
            BattleSide::Defender,
            80,
            84_000,
            50_000,
            Formation::Line { files: 24 },
            400,
        )
        .with_attack_range_mm(ARCHER_RANGE_MM),
        unit(
            "defender-knights",
            UnitKind::Knights,
            BattleSide::Defender,
            44,
            80_000,
            76_000,
            Formation::Column { files: 12 },
            800,
        ),
    ]
}

pub(crate) fn unit(
    id: &str,
    unit_kind: UnitKind,
    side: BattleSide,
    soldiers: u16,
    x_mm: u32,
    y_mm: u32,
    formation: Formation,
    speed_mm_per_tick: u32,
) -> TacticalUnit {
    TacticalUnit::new(
        id,
        side,
        soldiers,
        BattlePoint::new(x_mm, y_mm),
        formation,
        speed_mm_per_tick,
    )
    .with_unit_kind(unit_kind)
    .with_facing(match side {
        BattleSide::Attacker => medieval_core::Facing::east(),
        BattleSide::Defender => medieval_core::Facing::west(),
    })
}

#[cfg(test)]
mod tests {
    use medieval_core::TacticalBattleState;

    use super::*;

    #[test]
    fn mustered_armies_deploy_at_every_battlefield_location() {
        let selections = [
            SandboxArmySelection {
                levy: MAX_SANDBOX_BATTALIONS as u16,
                spearmen: 0,
                archers: 0,
                knights: 0,
            },
            SandboxArmySelection {
                levy: 0,
                spearmen: 1,
                archers: 1,
                knights: 1,
            },
        ];
        for location in BattlefieldLocation::ALL {
            for selection in selections {
                let battle = sample_battle(selection, location)
                    .unwrap_or_else(|error| panic!("{location:?} rejected {selection:?}: {error}"));
                assert_eq!(battle.terrain().location(), location);
            }
        }
    }

    #[test]
    fn maximum_wide_battalions_get_distinct_legal_rows() {
        let units = player_units(SandboxArmySelection {
            levy: MAX_SANDBOX_BATTALIONS as u16,
            spearmen: 0,
            archers: 0,
            knights: 0,
        });

        assert_eq!(units.len(), MAX_SANDBOX_BATTALIONS as usize);
        for unit in &units {
            assert_eq!(unit.position().x_mm, PLAYER_DEPLOYMENT_X_MM);
            assert!(unit.formation_footprint().max_y_mm < 100_000);
        }
        for pair in units.windows(2) {
            assert_eq!(
                pair[1].formation_footprint().min_y_mm - pair[0].formation_footprint().max_y_mm,
                PLAYER_DEPLOYMENT_ROW_GAP_MM
            );
        }
    }

    #[test]
    fn every_affordable_muster_opens_in_a_legal_deployment() {
        let costs = [
            UnitKind::Levy,
            UnitKind::Spearmen,
            UnitKind::Archers,
            UnitKind::Knights,
        ]
        .map(UnitKind::recruitment_cost);
        let max = MAX_SANDBOX_BATTALIONS as u16;
        for levy in 0..=max {
            for spearmen in 0..=max - levy {
                for archers in 0..=max - levy - spearmen {
                    for knights in 0..=max - levy - spearmen - archers {
                        let selection = SandboxArmySelection {
                            levy,
                            spearmen,
                            archers,
                            knights,
                        };
                        let spent: u32 = selection
                            .entries()
                            .iter()
                            .zip(costs)
                            .map(|((_, count), cost)| u32::from(*count) * cost)
                            .sum();
                        if selection.battalion_count() == 0 || spent > SANDBOX_ARMY_BUDGET {
                            continue;
                        }
                        for location in BattlefieldLocation::ALL {
                            let battle =
                                sample_battle(selection, location).unwrap_or_else(|error| {
                                    panic!("{location:?} rejected {selection:?}: {error}")
                                });
                            assert_eq!(battle.state(), TacticalBattleState::Deployment);
                        }
                    }
                }
            }
        }
    }
}
