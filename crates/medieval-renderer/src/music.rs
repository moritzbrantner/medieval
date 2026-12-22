//! Presentation-only battle music intensity.
//!
//! [`BattleMusic::derive`] maps one [`BattleRenderSnapshot`] to one of a small,
//! fixed set of intensity states. It reads only state the core already
//! reported (battle phase, melee engagement, cavalry charge contact, routing
//! and surviving soldiers) and never feeds anything back into
//! `medieval-core`. The adapters' player owns every transition: when to
//! follow a change, how long to hold an intensity and how to crossfade.

use medieval_core::{BattleSide, CavalryChargeState, TacticalBattleState};
use serde::Serialize;

use crate::{BattleRenderSnapshot, vfx::melee_partner};

/// Battle music intensity, from calmest to the decisive phase, plus the
/// aftermath once the battle is over.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BattleMusic {
    /// Deployment: armies are drawn up, nothing has started.
    #[default]
    Prelude,
    /// The battle runs but no formation is in melee contact.
    Advance,
    /// At least one formation is in melee contact or a charge strikes home.
    Engaged,
    /// One side is breaking: at least half of its remaining soldiers are
    /// routed, or it has no soldiers left.
    Decisive,
    /// The battle is finished.
    Aftermath,
}

impl BattleMusic {
    pub const ALL: [Self; 5] = [
        Self::Prelude,
        Self::Advance,
        Self::Engaged,
        Self::Decisive,
        Self::Aftermath,
    ];

    /// The intensity `snapshot` implies. Pausing does not change it: the
    /// adapter keeps the current intensity playing while the battle is held.
    #[must_use]
    pub fn derive(snapshot: &BattleRenderSnapshot) -> Self {
        match snapshot.battle_state {
            TacticalBattleState::Deployment => Self::Prelude,
            TacticalBattleState::Finished { .. } => Self::Aftermath,
            TacticalBattleState::Running if is_decisive(snapshot) => Self::Decisive,
            TacticalBattleState::Running if is_engaged(snapshot) => Self::Engaged,
            TacticalBattleState::Running => Self::Advance,
        }
    }
}

fn is_engaged(snapshot: &BattleRenderSnapshot) -> bool {
    snapshot.units.iter().any(|unit| {
        unit.soldiers > 0
            && (matches!(unit.charge_state, Some(CavalryChargeState::Contact { .. }))
                || melee_partner(snapshot, unit).is_some())
    })
}

fn is_decisive(snapshot: &BattleRenderSnapshot) -> bool {
    let mut soldiers = [0_u32; 2];
    let mut routed = [0_u32; 2];
    let mut fielded = [false; 2];
    for unit in &snapshot.units {
        let side = usize::from(unit.side == BattleSide::Defender);
        fielded[side] = true;
        soldiers[side] += u32::from(unit.soldiers);
        if unit.routed {
            routed[side] += u32::from(unit.soldiers);
        }
    }
    (0..2).any(|side| fielded[side] && (soldiers[side] == 0 || routed[side] * 2 >= soldiers[side]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RenderViewState;
    use medieval_core::{
        BattlePoint, BattlefieldLocation, FlatBattlefield, Formation, TacticalBattle,
        TacticalFinishReason, TacticalUnit,
    };

    fn unit(id: &str, side: BattleSide, x: u32) -> TacticalUnit {
        TacticalUnit::new(
            id,
            side,
            40,
            BattlePoint::new(x, 40_000),
            Formation::Line { files: 10 },
            1_200,
        )
    }

    fn battle(defender_x: u32) -> TacticalBattle {
        TacticalBattle::new_at_location(
            FlatBattlefield::new(120_000, 80_000),
            vec![
                unit("a1", BattleSide::Attacker, 60_000),
                unit("a2", BattleSide::Attacker, 20_000),
                unit("d1", BattleSide::Defender, defender_x),
                unit("d2", BattleSide::Defender, 110_000),
            ],
            BattlefieldLocation::ForestClearing,
        )
        .unwrap()
    }

    fn snapshot(battle: &TacticalBattle) -> BattleRenderSnapshot {
        BattleRenderSnapshot::capture(battle, &RenderViewState::fit(battle.battlefield()))
    }

    #[test]
    fn phases_follow_core_battle_state() {
        let distant = battle(100_000);
        let mut deploying = snapshot(&distant);
        deploying.battle_state = TacticalBattleState::Deployment;
        assert_eq!(BattleMusic::derive(&deploying), BattleMusic::Prelude);
        assert_eq!(
            BattleMusic::derive(&snapshot(&distant)),
            BattleMusic::Advance
        );

        let mut finished = snapshot(&distant);
        finished.battle_state = TacticalBattleState::Finished {
            winner: Some(BattleSide::Attacker),
            finishing_tick: 10,
            reason: TacticalFinishReason::ForceDefeated,
        };
        assert_eq!(BattleMusic::derive(&finished), BattleMusic::Aftermath);
    }

    #[test]
    fn melee_contact_escalates_and_a_breaking_side_is_decisive() {
        let mut contact = battle(61_000);
        contact.issue_engagement_order("a1", "d1").unwrap();
        let engaged = snapshot(&contact);
        assert_eq!(BattleMusic::derive(&engaged), BattleMusic::Engaged);

        let mut one_routed = engaged.clone();
        one_routed
            .units
            .iter_mut()
            .find(|unit| unit.unit_id == "d2")
            .unwrap()
            .routed = true;
        assert_eq!(
            BattleMusic::derive(&one_routed),
            BattleMusic::Decisive,
            "half of the defenders' soldiers are routed"
        );

        let mut destroyed = engaged;
        for unit in &mut destroyed.units {
            if unit.side == BattleSide::Defender {
                unit.soldiers = 0;
            }
        }
        assert_eq!(BattleMusic::derive(&destroyed), BattleMusic::Decisive);
    }

    #[test]
    fn intensities_are_ordered_and_serialize_for_the_player() {
        assert!(BattleMusic::ALL.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            serde_json::to_string(&BattleMusic::Aftermath).unwrap(),
            "\"aftermath\""
        );
    }
}
