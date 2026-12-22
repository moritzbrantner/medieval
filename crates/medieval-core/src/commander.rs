//! Core-owned army commanders and their bounded command influence.
//!
//! A commander is a persistent character attached to exactly one army. The
//! army carries it through movement, recruitment reinforcement, retreats and
//! captures; a commander is removed together with an army that is destroyed or
//! surrenders. Command influence is one explicit rating in
//! `0..=MAX_COMMAND_RATING` and affects exactly two documented rules:
//!
//! - **Campaign auto-resolve:** each side's rolled score gains
//!   [`AUTO_RESOLVE_PERCENT_PER_COMMAND`] percent per rating point of its best
//!   commander (before the defender's terrain modifier).
//! - **Tactical morale:** casualty morale shock on a unit raised from a
//!   commanded army shrinks by [`MORALE_SHOCK_REDUCTION_PERCENT_PER_COMMAND`]
//!   percent per rating point of that army's commander.
//!
//! Both rules use the commander's *effective* command: the base rating plus
//! experience levels and trait command bonuses, clamped to the valid range.
//! Progression, traits and battle death live in `commander_progression`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::CommanderRecord;

/// Highest command rating a commander can hold.
pub const MAX_COMMAND_RATING: u8 = 5;
/// Auto-resolve score bonus per command rating point, in percent.
pub const AUTO_RESOLVE_PERCENT_PER_COMMAND: u32 = 4;
/// Tactical casualty morale-shock reduction per command rating point, in percent.
pub const MORALE_SHOCK_REDUCTION_PERCENT_PER_COMMAND: u32 = 6;

/// A command rating validated to `0..=MAX_COMMAND_RATING`.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(try_from = "u8", into = "u8")]
pub struct CommandRating(u8);

impl CommandRating {
    pub const ZERO: Self = Self(0);

    /// Returns `None` when `value` exceeds [`MAX_COMMAND_RATING`].
    #[must_use]
    pub const fn new(value: u8) -> Option<Self> {
        if value <= MAX_COMMAND_RATING {
            Some(Self(value))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.0 == 0
    }

    /// Auto-resolve score bonus granted by this rating, in percent.
    #[must_use]
    pub const fn auto_resolve_bonus_percent(self) -> u32 {
        self.0 as u32 * AUTO_RESOLVE_PERCENT_PER_COMMAND
    }

    /// Scales a rolled auto-resolve score by this rating's bonus.
    #[must_use]
    pub fn apply_to_score(self, score: u64) -> u64 {
        score.saturating_mul(u64::from(100 + self.auto_resolve_bonus_percent())) / 100
    }

    /// Reduces a tactical casualty morale shock by this rating's influence.
    #[must_use]
    pub fn apply_to_morale_shock(self, shock: u16) -> u16 {
        let kept = 100 - u32::from(self.0) * MORALE_SHOCK_REDUCTION_PERCENT_PER_COMMAND;
        u16::try_from(u32::from(shock) * kept / 100).unwrap_or(shock)
    }
}

impl TryFrom<u8> for CommandRating {
    type Error = CommandRatingOutOfRange;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::new(value).ok_or(CommandRatingOutOfRange(value))
    }
}

impl From<CommandRating> for u8 {
    fn from(rating: CommandRating) -> Self {
        rating.0
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CommandRatingOutOfRange(pub u8);

impl fmt::Display for CommandRatingOutOfRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "command rating {} exceeds the maximum of {MAX_COMMAND_RATING}",
            self.0
        )
    }
}

/// A persistent character leading one army. `id` is stable across saves,
/// movement and reinforcement and unique within a campaign.
///
/// `command` is the base rating; experience levels and traits adjust it (see
/// [`Commander::effective_command`]). Commanders from saves before schema 8
/// load with no experience, service record or traits.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Commander {
    pub id: String,
    pub name: String,
    pub command: CommandRating,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub experience: u32,
    #[serde(default, skip_serializing_if = "CommanderRecord::is_empty")]
    pub record: CommanderRecord,
    /// Earned trait ids from the packaged trait catalog, in the order earned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traits: Vec<String>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratings_above_the_maximum_are_rejected() {
        assert!(CommandRating::new(MAX_COMMAND_RATING).is_some());
        assert!(CommandRating::new(MAX_COMMAND_RATING + 1).is_none());
        assert!(serde_json::from_str::<CommandRating>("6").is_err());
        assert_eq!(
            serde_json::from_str::<CommandRating>("3").unwrap(),
            CommandRating::new(3).unwrap()
        );
    }

    #[test]
    fn influence_is_bounded_and_monotonic() {
        let none = CommandRating::ZERO;
        let best = CommandRating::new(MAX_COMMAND_RATING).unwrap();
        assert_eq!(none.apply_to_score(1_000), 1_000);
        assert_eq!(best.apply_to_score(1_000), 1_200);
        assert_eq!(none.apply_to_morale_shock(100), 100);
        assert_eq!(best.apply_to_morale_shock(100), 70);
        for value in 0..MAX_COMMAND_RATING {
            let low = CommandRating::new(value).unwrap();
            let high = CommandRating::new(value + 1).unwrap();
            assert!(high.apply_to_score(10_000) > low.apply_to_score(10_000));
            assert!(high.apply_to_morale_shock(500) < low.apply_to_morale_shock(500));
        }
    }
}
