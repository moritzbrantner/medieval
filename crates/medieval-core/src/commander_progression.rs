//! Commander experience, traits and battle death.
//!
//! Every campaign battle — fought tactically or auto-resolved — ends through
//! the same tactical result, and commander progression is applied exactly
//! once, when that result's casualties are committed:
//!
//! - **Death:** a commander falls when his army is wiped out, or when his
//!   side did not win and his army lost at least
//!   [`COMMANDER_DEATH_CASUALTY_PERCENT`] percent of its soldiers. A surviving
//!   army continues without a commander. A commander whose army later
//!   surrenders (no friendly retreat) is captured and leaves the campaign with
//!   it.
//! - **Experience:** a surviving commander gains [`EXPERIENCE_PER_BATTLE`],
//!   plus [`EXPERIENCE_PER_VICTORY`] for a win and [`EXPERIENCE_PER_CAPTURE`]
//!   when his attack takes the province. Each threshold in
//!   [`EXPERIENCE_LEVEL_THRESHOLDS`] is one level, and each level adds one
//!   effective command point.
//! - **Traits:** the packaged catalog (`data/commander-traits-v1.json`)
//!   defines each trait's trigger (a service-record count) and its effect (a
//!   command bonus, or an auto-resolve score bonus under a condition). A
//!   commander earns every trait whose trigger his record meets; traits are
//!   permanent.

use std::{collections::BTreeSet, sync::OnceLock};

use serde::{Deserialize, Serialize};

use crate::{
    Army, BattleSide, CampaignError, CampaignState, CommandRating, Commander, MAX_COMMAND_RATING,
    TacticalArmyResult, TacticalBattleResult, UnitKind,
};

/// Schema version of the packaged commander trait catalog.
pub const COMMANDER_TRAIT_SCHEMA_VERSION: u32 = 1;
const DEFAULT_TRAITS: &str = include_str!("../data/commander-traits-v1.json");

/// Experience for surviving any battle.
pub const EXPERIENCE_PER_BATTLE: u32 = 20;
/// Additional experience for a victory.
pub const EXPERIENCE_PER_VICTORY: u32 = 30;
/// Additional experience when the commander's attack captures the province.
pub const EXPERIENCE_PER_CAPTURE: u32 = 20;
/// Total experience needed for levels 1, 2 and 3; each level is +1 command.
pub const EXPERIENCE_LEVEL_THRESHOLDS: [u32; 3] = [100, 250, 450];
/// A commander on a side that did not win falls when his army loses at least
/// this share of its soldiers.
pub const COMMANDER_DEATH_CASUALTY_PERCENT: u64 = 75;
/// An army fights as a cavalry force when knights are at least this share of
/// its soldiers.
pub const CAVALRY_SHARE_PERCENT: u64 = 20;

/// Battle counts that trait triggers read.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CommanderRecord {
    pub battles: u32,
    pub victories: u32,
    pub attack_victories: u32,
    pub defense_victories: u32,
    /// Victories won while the commander's army was a cavalry force.
    pub cavalry_victories: u32,
    pub defeats: u32,
}

impl CommanderRecord {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    #[must_use]
    pub const fn stat(&self, stat: RecordStat) -> u32 {
        match stat {
            RecordStat::Battles => self.battles,
            RecordStat::Victories => self.victories,
            RecordStat::AttackVictories => self.attack_victories,
            RecordStat::DefenseVictories => self.defense_victories,
            RecordStat::CavalryVictories => self.cavalry_victories,
            RecordStat::Defeats => self.defeats,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordStat {
    Battles,
    Victories,
    AttackVictories,
    DefenseVictories,
    CavalryVictories,
    Defeats,
}

impl RecordStat {
    const fn describe(self) -> &'static str {
        match self {
            Self::Battles => "battles survived",
            Self::Victories => "victories",
            Self::AttackVictories => "victories as attacker",
            Self::DefenseVictories => "victories as defender",
            Self::CavalryVictories => "victories leading a cavalry force",
            Self::Defeats => "defeats survived",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TraitCategory {
    Attack,
    Defense,
    Cavalry,
    Morale,
    Administration,
    Loyalty,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TraitTrigger {
    pub stat: RecordStat,
    pub at_least: u32,
}

impl TraitTrigger {
    #[must_use]
    pub const fn is_met(&self, record: &CommanderRecord) -> bool {
        record.stat(self.stat) >= self.at_least
    }

    #[must_use]
    pub fn describe(&self) -> String {
        format!("Earned at {} {}", self.at_least, self.stat.describe())
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TraitCondition {
    Attacking,
    Defending,
    /// Knights are at least [`CAVALRY_SHARE_PERCENT`] of the army.
    CavalryShare,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TraitEffect {
    /// Adds to effective command (auto-resolve and tactical morale).
    CommandBonus { points: i8 },
    /// Raises the side's auto-resolve score when the condition holds.
    AutoResolvePercent { percent: u8, when: TraitCondition },
}

impl TraitEffect {
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::CommandBonus { points } => format!("{points:+} command"),
            Self::AutoResolvePercent { percent, when } => {
                let condition = match when {
                    TraitCondition::Attacking => "when attacking".to_owned(),
                    TraitCondition::Defending => "when defending".to_owned(),
                    TraitCondition::CavalryShare => {
                        format!("when knights are at least {CAVALRY_SHARE_PERCENT}% of the army")
                    }
                };
                format!("+{percent}% auto-resolve score {condition}")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommanderTraitDefinition {
    pub id: String,
    pub name: String,
    pub category: TraitCategory,
    pub description: String,
    pub trigger: TraitTrigger,
    pub effect: TraitEffect,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CommanderTraitDocument {
    schema_version: u32,
    traits: Vec<CommanderTraitDefinition>,
}

fn parse_trait_catalog(json: &str) -> Result<Vec<CommanderTraitDefinition>, String> {
    let document: CommanderTraitDocument =
        serde_json::from_str(json).map_err(|error| error.to_string())?;
    if document.schema_version != COMMANDER_TRAIT_SCHEMA_VERSION {
        return Err(format!(
            "unsupported commander trait schema version {}",
            document.schema_version
        ));
    }
    let mut ids = BTreeSet::new();
    for definition in &document.traits {
        if definition.id.is_empty() || !ids.insert(definition.id.as_str()) {
            return Err(format!("duplicate or empty trait id {:?}", definition.id));
        }
        if definition.name.is_empty() || definition.trigger.at_least == 0 {
            return Err(format!(
                "trait {} needs a name and a trigger",
                definition.id
            ));
        }
        let in_range = match definition.effect {
            TraitEffect::CommandBonus { points } => {
                points != 0 && points.unsigned_abs() <= MAX_COMMAND_RATING
            }
            TraitEffect::AutoResolvePercent { percent, .. } => (1..=50).contains(&percent),
        };
        if !in_range {
            return Err(format!(
                "trait {} has an out-of-range effect",
                definition.id
            ));
        }
    }
    Ok(document.traits)
}

/// The packaged commander trait catalog, in trigger evaluation order.
#[must_use]
pub fn commander_traits() -> &'static [CommanderTraitDefinition] {
    static TRAITS: OnceLock<Vec<CommanderTraitDefinition>> = OnceLock::new();
    TRAITS.get_or_init(|| {
        parse_trait_catalog(DEFAULT_TRAITS).expect("packaged commander traits must be valid")
    })
}

#[must_use]
pub fn commander_trait(id: &str) -> Option<&'static CommanderTraitDefinition> {
    commander_traits()
        .iter()
        .find(|definition| definition.id == id)
}

impl Commander {
    /// Experience level: the number of thresholds reached.
    #[must_use]
    pub fn level(&self) -> u8 {
        EXPERIENCE_LEVEL_THRESHOLDS
            .iter()
            .filter(|threshold| self.experience >= **threshold)
            .count() as u8
    }

    /// Total experience needed for the next level, if any remains.
    #[must_use]
    pub fn next_level_experience(&self) -> Option<u32> {
        EXPERIENCE_LEVEL_THRESHOLDS
            .iter()
            .copied()
            .find(|threshold| self.experience < *threshold)
    }

    fn trait_definitions(&self) -> impl Iterator<Item = &'static CommanderTraitDefinition> + '_ {
        self.traits.iter().filter_map(|id| commander_trait(id))
    }

    fn trait_command_points(&self) -> i16 {
        self.trait_definitions()
            .map(|definition| match definition.effect {
                TraitEffect::CommandBonus { points } => i16::from(points),
                TraitEffect::AutoResolvePercent { .. } => 0,
            })
            .sum()
    }

    /// Base command plus levels and trait command bonuses, clamped to
    /// `0..=MAX_COMMAND_RATING`. This is the rating every command rule uses.
    #[must_use]
    pub fn effective_command(&self) -> CommandRating {
        let total =
            i16::from(self.command.get()) + i16::from(self.level()) + self.trait_command_points();
        let clamped = total.clamp(0, i16::from(MAX_COMMAND_RATING));
        CommandRating::new(u8::try_from(clamped).unwrap_or_default()).unwrap_or_default()
    }

    /// Auto-resolve score bonus from traits, in percent, for this commander
    /// fighting on `side` with `army`.
    #[must_use]
    pub fn auto_resolve_trait_percent(&self, side: BattleSide, army: &Army) -> u32 {
        let cavalry = is_cavalry_force(army.levy, army.spearmen, army.archers, army.knights);
        self.trait_definitions()
            .map(|definition| match definition.effect {
                TraitEffect::AutoResolvePercent { percent, when } => {
                    let applies = match when {
                        TraitCondition::Attacking => side == BattleSide::Attacker,
                        TraitCondition::Defending => side == BattleSide::Defender,
                        TraitCondition::CavalryShare => cavalry,
                    };
                    if applies { u32::from(percent) } else { 0 }
                }
                TraitEffect::CommandBonus { .. } => 0,
            })
            .sum()
    }

    pub(crate) fn validate_progression(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        for id in &self.traits {
            let definition =
                commander_trait(id).ok_or_else(|| format!("unknown commander trait {id}"))?;
            if !seen.insert(id.as_str()) {
                return Err(format!("commander {} holds trait {id} twice", self.id));
            }
            if !definition.trigger.is_met(&self.record) {
                return Err(format!(
                    "commander {} holds trait {id} without meeting its trigger",
                    self.id
                ));
            }
        }
        let record = &self.record;
        if record.victories + record.defeats > record.battles
            || record.attack_victories + record.defense_victories != record.victories
            || record.cavalry_victories > record.victories
        {
            return Err(format!("commander {} has an inconsistent record", self.id));
        }
        Ok(())
    }
}

fn is_cavalry_force(levy: u16, spearmen: u16, archers: u16, knights: u16) -> bool {
    let total = u64::from(levy) + u64::from(spearmen) + u64::from(archers) + u64::from(knights);
    total > 0 && u64::from(knights) * 100 >= total * CAVALRY_SHARE_PERCENT
}

/// The command a side fights under in auto-resolve: its best commander's
/// effective rating (first army wins ties) and that commander's trait bonus.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SideCommand {
    pub command: CommandRating,
    pub trait_percent: u32,
}

impl SideCommand {
    pub(crate) fn for_armies(armies: &[Army], indices: &[usize], side: BattleSide) -> Self {
        let mut best: Option<(&Army, &Commander)> = None;
        for army in indices.iter().map(|index| &armies[*index]) {
            if let Some(commander) = &army.commander
                && best.is_none_or(|(_, current)| {
                    commander.effective_command() > current.effective_command()
                })
            {
                best = Some((army, commander));
            }
        }
        best.map_or_else(Self::default, |(army, commander)| Self {
            command: commander.effective_command(),
            trait_percent: commander.auto_resolve_trait_percent(side, army),
        })
    }

    pub(crate) fn apply_to_score(self, rolled: u64) -> u64 {
        self.command
            .apply_to_score(rolled)
            .saturating_mul(u64::from(100 + self.trait_percent))
            / 100
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommanderFate {
    Survived,
    Killed,
    /// The commander's army surrendered with him.
    Captured,
}

/// What one battle did to one commander.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommanderBattleOutcome {
    pub army_id: String,
    pub commander_id: String,
    pub commander_name: String,
    pub side: BattleSide,
    pub fate: CommanderFate,
    /// Share of the army's soldiers lost, rounded down.
    pub casualty_percent: u32,
    pub experience_gained: u32,
    pub experience: u32,
    pub level: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_traits: Vec<String>,
}

fn army_soldiers(source: &TacticalArmyResult) -> (u64, u64) {
    source
        .units
        .iter()
        .fold((0, 0), |(initial, surviving), unit| {
            (
                initial + unit.initial_soldiers,
                surviving + unit.surviving_soldiers,
            )
        })
}

fn casualty_percent(source: &TacticalArmyResult) -> u64 {
    let (initial, surviving) = army_soldiers(source);
    ((initial - surviving.min(initial)) * 100)
        .checked_div(initial)
        .unwrap_or(0)
}

/// The deterministic battle-death rule, before any surrender.
#[must_use]
pub fn commander_battle_fate(
    source: &TacticalArmyResult,
    winner: Option<BattleSide>,
) -> CommanderFate {
    let (initial, surviving) = army_soldiers(source);
    let wiped_out = initial > 0 && surviving == 0;
    let heavy_loss =
        winner != Some(source.side) && casualty_percent(source) >= COMMANDER_DEATH_CASUALTY_PERCENT;
    if wiped_out || heavy_loss {
        CommanderFate::Killed
    } else {
        CommanderFate::Survived
    }
}

fn source_is_cavalry_force(source: &TacticalArmyResult) -> bool {
    let initial = |kind: UnitKind| {
        let soldiers: u64 = source
            .units
            .iter()
            .filter(|unit| unit.kind == kind)
            .map(|unit| unit.initial_soldiers)
            .sum();
        u16::try_from(soldiers).unwrap_or(u16::MAX)
    };
    is_cavalry_force(
        initial(UnitKind::Levy),
        initial(UnitKind::Spearmen),
        initial(UnitKind::Archers),
        initial(UnitKind::Knights),
    )
}

impl CampaignState {
    /// Applies death, experience, record and traits for every commander in
    /// `result`, while the armies still hold their commanders.
    pub(crate) fn progress_commanders(
        &mut self,
        result: &TacticalBattleResult,
    ) -> Vec<CommanderBattleOutcome> {
        let turn = self.turn;
        let mut outcomes = Vec::new();
        let mut log = Vec::new();
        for source in &result.armies {
            let Some(army) = self
                .armies
                .iter_mut()
                .find(|army| army.id == source.source_army_id)
            else {
                continue;
            };
            let Some(commander) = army.commander.as_mut() else {
                continue;
            };
            let fate = commander_battle_fate(source, result.winner);
            let victory = result.winner == Some(source.side);
            let mut gained = 0;
            let mut new_traits = Vec::new();
            if fate == CommanderFate::Survived {
                let level_before = commander.level();
                let record = &mut commander.record;
                record.battles += 1;
                gained = EXPERIENCE_PER_BATTLE;
                if victory {
                    record.victories += 1;
                    gained += EXPERIENCE_PER_VICTORY;
                    match source.side {
                        BattleSide::Attacker => {
                            record.attack_victories += 1;
                            // An attacking victory always takes the province.
                            gained += EXPERIENCE_PER_CAPTURE;
                        }
                        BattleSide::Defender => record.defense_victories += 1,
                    }
                    if source_is_cavalry_force(source) {
                        record.cavalry_victories += 1;
                    }
                } else if result.winner.is_some() {
                    record.defeats += 1;
                }
                commander.experience = commander.experience.saturating_add(gained);
                for definition in commander_traits() {
                    if !commander.traits.contains(&definition.id)
                        && definition.trigger.is_met(&commander.record)
                    {
                        commander.traits.push(definition.id.clone());
                        new_traits.push(definition.id.clone());
                        log.push(format!(
                            "Turn {turn}: {} earns the trait {}.",
                            commander.name, definition.name
                        ));
                    }
                }
                if commander.level() > level_before {
                    log.push(format!(
                        "Turn {turn}: {} reaches experience level {}.",
                        commander.name,
                        commander.level()
                    ));
                }
            } else {
                log.push(format!(
                    "Turn {turn}: {} falls in battle at {}.",
                    commander.name, result.seed.target_province
                ));
            }
            outcomes.push(CommanderBattleOutcome {
                army_id: army.id.clone(),
                commander_id: commander.id.clone(),
                commander_name: commander.name.clone(),
                side: source.side,
                fate,
                casualty_percent: u32::try_from(casualty_percent(source)).unwrap_or(100),
                experience_gained: gained,
                experience: commander.experience,
                level: commander.level(),
                new_traits,
            });
            if fate == CommanderFate::Killed {
                army.commander = None;
            }
        }
        self.log.extend(log);
        outcomes
    }

    /// Explains every commander leading an army in `province_id` from
    /// authoritative state and the packaged trait catalog.
    pub fn province_commanders(
        &self,
        province_id: &str,
    ) -> Result<Vec<CommanderProfile>, CampaignError> {
        if !self
            .provinces
            .iter()
            .any(|province| province.id == province_id)
        {
            return Err(CampaignError::ProvinceNotFound(province_id.to_owned()));
        }
        Ok(self
            .armies
            .iter()
            .filter(|army| army.province == province_id)
            .filter_map(|army| {
                army.commander
                    .as_ref()
                    .map(|commander| CommanderProfile::new(army, commander))
            })
            .collect())
    }
}

pub(crate) fn validate_outcomes(
    result: &TacticalBattleResult,
    outcomes: &[CommanderBattleOutcome],
    surrendered: &BTreeSet<&str>,
) -> bool {
    let mut seen = BTreeSet::new();
    outcomes.iter().all(|outcome| {
        let Some(source) = result
            .armies
            .iter()
            .find(|army| army.source_army_id == outcome.army_id)
        else {
            return false;
        };
        let expected = match commander_battle_fate(source, result.winner) {
            CommanderFate::Survived if surrendered.contains(outcome.army_id.as_str()) => {
                CommanderFate::Captured
            }
            fate => fate,
        };
        seen.insert(outcome.army_id.as_str())
            && outcome.side == source.side
            && outcome.fate == expected
            && u64::from(outcome.casualty_percent) == casualty_percent(source)
    })
}

/// Saves before schema 8 cannot carry commander progression.
pub(crate) fn has_progression_data(campaign: &CampaignState) -> bool {
    campaign.armies.iter().any(|army| {
        army.commander.as_ref().is_some_and(|commander| {
            commander.experience > 0 || !commander.record.is_empty() || !commander.traits.is_empty()
        })
    }) || !campaign.pending_commander_outcomes.is_empty()
        || campaign
            .tactical_battle_reports
            .iter()
            .any(|report| !report.commanders.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandSource {
    pub label: String,
    pub points: i8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommanderTraitProfile {
    pub id: String,
    pub name: String,
    pub category: TraitCategory,
    pub description: String,
    /// Why the commander holds this trait.
    pub source: String,
    pub effect: String,
}

/// A commander explained for the UI: every number is derived in Rust.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommanderProfile {
    pub army_id: String,
    pub owner: String,
    pub commander_id: String,
    pub name: String,
    pub effective_command: CommandRating,
    /// Contributions before clamping to `0..=MAX_COMMAND_RATING`.
    pub command_sources: Vec<CommandSource>,
    pub experience: u32,
    pub level: u8,
    pub next_level_experience: Option<u32>,
    pub record: CommanderRecord,
    pub traits: Vec<CommanderTraitProfile>,
}

impl CommanderProfile {
    fn new(army: &Army, commander: &Commander) -> Self {
        let mut command_sources = vec![CommandSource {
            label: "Base command".into(),
            points: i8::try_from(commander.command.get()).unwrap_or(i8::MAX),
        }];
        if commander.level() > 0 {
            command_sources.push(CommandSource {
                label: format!("Experience level {}", commander.level()),
                points: i8::try_from(commander.level()).unwrap_or(i8::MAX),
            });
        }
        let mut traits = Vec::new();
        for definition in commander.trait_definitions() {
            if let TraitEffect::CommandBonus { points } = definition.effect {
                command_sources.push(CommandSource {
                    label: definition.name.clone(),
                    points,
                });
            }
            traits.push(CommanderTraitProfile {
                id: definition.id.clone(),
                name: definition.name.clone(),
                category: definition.category,
                description: definition.description.clone(),
                source: definition.trigger.describe(),
                effect: definition.effect.describe(),
            });
        }
        Self {
            army_id: army.id.clone(),
            owner: army.owner.clone(),
            commander_id: commander.id.clone(),
            name: commander.name.clone(),
            effective_command: commander.effective_command(),
            command_sources,
            experience: commander.experience,
            level: commander.level(),
            next_level_experience: commander.next_level_experience(),
            record: commander.record,
            traits,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_catalog_is_valid_and_covers_required_categories() {
        let categories: BTreeSet<_> = commander_traits()
            .iter()
            .map(|definition| format!("{:?}", definition.category))
            .collect();
        for category in ["Attack", "Defense", "Cavalry", "Morale"] {
            assert!(categories.contains(category), "missing {category}");
        }
    }

    #[test]
    fn catalog_rejects_duplicates_and_out_of_range_effects() {
        let duplicate = DEFAULT_TRAITS.replace("\"steadfast\"", "\"aggressive\"");
        assert!(parse_trait_catalog(&duplicate).is_err());
        let huge = DEFAULT_TRAITS.replace("\"percent\": 8", "\"percent\": 90");
        assert!(parse_trait_catalog(&huge).is_err());
        let version = DEFAULT_TRAITS.replace("\"schemaVersion\": 1", "\"schemaVersion\": 2");
        assert!(parse_trait_catalog(&version).is_err());
    }

    #[test]
    fn levels_and_traits_shape_effective_command_within_bounds() {
        let mut commander = Commander {
            command: CommandRating::new(3).unwrap(),
            ..Commander::default()
        };
        assert_eq!(commander.level(), 0);
        assert_eq!(commander.next_level_experience(), Some(100));
        commander.experience = 250;
        assert_eq!(commander.level(), 2);
        assert_eq!(commander.effective_command().get(), MAX_COMMAND_RATING);
        commander.experience = 100;
        commander.traits.push("shaken".into());
        assert_eq!(commander.effective_command().get(), 3);
        commander.command = CommandRating::ZERO;
        commander.experience = 0;
        assert_eq!(commander.effective_command().get(), 0);
    }
}
