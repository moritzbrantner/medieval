//! Ranged shots resolved by the latest combat pulse, kept for presentation.

use serde::{Deserialize, Serialize};

use super::{BattlePoint, BattleSide};

/// What fired a [`RangedShot`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RangedShotKind {
    /// A missile unit's volley at its engagement target.
    Volley,
    /// A staffed siege tower's volley at the nearest attacker in range.
    TowerVolley,
    /// A catapult stone at a unit or the gate.
    CatapultStone,
}

/// One ranged shot the core resolved on combat pulse `tick`.
///
/// The combat pulse records every volley and stone it resolves, from the
/// shooter's position to the target's position at the start of the pulse.
/// The list is replaced each pulse; it is a read model only, so nothing in
/// the rules reads it back.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangedShot {
    pub tick: u64,
    pub kind: RangedShotKind,
    pub side: BattleSide,
    pub from: BattlePoint,
    pub to: BattlePoint,
    /// The target is the siege gate rather than a unit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_gate: bool,
}
