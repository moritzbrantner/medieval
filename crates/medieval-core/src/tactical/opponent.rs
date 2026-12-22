//! The deterministic tactical opponent.
//!
//! The opponent issues only the ordinary semantic orders a player issues, so
//! the core's order legality applies unchanged. Every decision reads the
//! battle as it stands at the start of planning, so the plan does not depend
//! on the order units are stored in, and a unit already holding the chosen
//! order is left untouched (replanning never interrupts a charge or a climb
//! just to restate the same order).
//!
//! Outside a siege each formed unit engages its nearest active enemy. In a
//! siege the attacker and the defender follow the siege plans below; both
//! replan from the current gate state and the active capture objective, so a
//! destroyed gate or a captured objective changes the plan at the next call.

use super::{
    BattlePoint, BattleSide, COMBAT_CONTACT_DISTANCE_MM, TacticalBattle, TacticalBattleState,
    TacticalError, TacticalUnit,
};
use crate::deployment::siege::{
    SIEGE_GATE_MAX_INTEGRITY, SiegeBattleState, SiegeCapturePoint, SiegeObjectiveStatus,
    ladder_foot,
};
use crate::siege_engine::{
    CATAPULT_MAX_RANGE_MM, CATAPULT_MIN_RANGE_MM, SiegeEngineKind, SiegeEngineTarget,
};

impl TacticalBattle {
    /// Plans and issues the opponent's orders for `side`. Finished battles and
    /// withdrawing forces retain their authoritative state.
    ///
    /// Outside a siege every formed unit engages its nearest active enemy,
    /// ties broken by unit id.
    ///
    /// Siege attacker, per formed unit:
    /// - a loaded catapult crew fires at the closed gate when it is in range,
    ///   otherwise at the nearest formed enemy in range; with the gate closed
    ///   and out of range it moves to a firing position in front of the gate;
    /// - a ram crew rams the closed gate;
    /// - ranged units engage their nearest enemy (walls do not stop missiles);
    /// - melee units inside (the gate open or destroyed, or already on or past
    ///   the wall) engage the nearest defender contesting the active
    ///   objective, or else move onto it;
    /// - melee units outside a closed gate take the shortest approach: climb
    ///   a placed ladder, place their own one ladder where its foot is open
    ///   ground, or assault the gate (always, for units that cannot climb).
    ///
    /// Siege defender:
    /// - ranged units engage the nearest attacker inside the walls, otherwise
    ///   the nearest attacker within their range, otherwise hold;
    /// - melee units first engage attackers inside the walls, then man the
    ///   critical access points in priority order (each placed ladder's top,
    ///   the gate once it is breached, opened or under assault, the active
    ///   objective), each taken by the nearest free unit; any remaining unit
    ///   engages the nearest intruder, else holds the inner gate while it is
    ///   breached or opened, else the active objective.
    pub fn plan_opponent_orders(&mut self, side: BattleSide) -> Result<(), TacticalError> {
        if !matches!(self.state(), TacticalBattleState::Running) {
            return Ok(());
        }
        let orders = match (self.siege, side) {
            (None, _) => self.plan_field_orders(side),
            (Some(siege), BattleSide::Attacker) => self.plan_siege_attack(siege),
            (Some(siege), BattleSide::Defender) => self.plan_siege_defense(siege),
        };
        for (unit_id, order) in orders {
            match order {
                OpponentOrder::Engage(target) => self.issue_engagement_order(&unit_id, &target)?,
                OpponentOrder::AttackGate => self.issue_gate_attack_order(&unit_id)?,
                OpponentOrder::Ram => self.issue_ram_order(&unit_id)?,
                OpponentOrder::Ladder(at) => self.issue_ladder_order(&unit_id, at)?,
                OpponentOrder::Fire(target) => {
                    self.issue_siege_engine_fire_order(&unit_id, target)?;
                }
                OpponentOrder::Move(destination) => {
                    self.issue_move_order(crate::MovementOrder {
                        unit_id: unit_id.clone(),
                        destination,
                    })?;
                }
            }
        }
        Ok(())
    }

    fn plan_field_orders(&self, side: BattleSide) -> Vec<(String, OpponentOrder)> {
        let enemies = self.active_enemies(side);
        self.formed_units(side)
            .filter_map(|unit| {
                let target = nearest(unit.position(), enemies.iter().copied())?;
                self.changed(unit, OpponentOrder::Engage(target.id().to_owned()))
            })
            .collect()
    }

    fn plan_siege_attack(&self, siege: SiegeBattleState) -> Vec<(String, OpponentOrder)> {
        let enemies = self.active_enemies(BattleSide::Attacker);
        let objective = siege.active_objective();
        let area = capture_area(&objective);
        let contesters: Vec<_> = enemies
            .iter()
            .copied()
            .filter(|enemy| enemy.can_receive_orders() && area.contains(enemy.position()))
            .collect();
        let gate = siege.layout.gate;
        let gate_closed = !siege.gate_state.is_traversable();
        self.formed_units(BattleSide::Attacker)
            .filter_map(|unit| {
                let loaded_catapult = self.siege_engine_of(unit.id()).is_some_and(|engine| {
                    engine.kind == SiegeEngineKind::Catapult && engine.ammunition.unwrap_or(0) > 0
                });
                let order = if loaded_catapult {
                    self.catapult_order(siege, unit, &enemies)?
                } else if gate_closed
                    && self.has_siege_engine(unit.id(), SiegeEngineKind::BatteringRam)
                {
                    OpponentOrder::Ram
                } else if is_ranged(unit) {
                    OpponentOrder::Engage(
                        nearest(unit.position(), enemies.iter().copied())?
                            .id()
                            .to_owned(),
                    )
                } else if !gate_closed || unit.position().x_mm >= gate.min_x_mm {
                    if let Some(target) = nearest(unit.position(), contesters.iter().copied()) {
                        OpponentOrder::Engage(target.id().to_owned())
                    } else if area.contains(unit.position()) && unit.destination().is_none() {
                        return None;
                    } else {
                        OpponentOrder::Move(objective.center)
                    }
                } else {
                    self.breach_order(siege, unit, objective.center)
                };
                self.changed(unit, order)
            })
            .collect()
    }

    fn plan_siege_defense(&self, siege: SiegeBattleState) -> Vec<(String, OpponentOrder)> {
        let gate = siege.layout.gate;
        let gate_open = siege.gate_state.is_traversable();
        let mut intruders: Vec<_> = self
            .formed_units(BattleSide::Attacker)
            .filter(|attacker| {
                attacker.position().x_mm > gate.max_x_mm
                    || (gate_open && gate.contains(attacker.position()))
            })
            .collect();
        intruders.sort_by(|left, right| left.id().cmp(right.id()));
        let enemies = self.active_enemies(BattleSide::Defender);
        let mut orders = Vec::new();

        let (ranged, mut free): (Vec<_>, Vec<_>) = self
            .formed_units(BattleSide::Defender)
            .partition(|unit| is_ranged(unit));
        for unit in ranged {
            let order = nearest(unit.position(), intruders.iter().copied())
                .or_else(|| {
                    nearest(
                        unit.position(),
                        enemies.iter().copied().filter(|enemy| {
                            distance_squared(unit.position(), enemy.position())
                                <= square(unit.attack_range_mm())
                        }),
                    )
                })
                .map_or(OpponentOrder::Move(unit.position()), |target| {
                    OpponentOrder::Engage(target.id().to_owned())
                });
            orders.extend(self.changed(unit, order));
        }

        // Melee defenders: intruders first, then the access points.
        let gate_post = BattlePoint::new(gate.max_x_mm.saturating_add(1), gate.center().y_mm);
        let gate_threatened = gate_open
            || siege.gate_integrity < SIEGE_GATE_MAX_INTEGRITY
            || self
                .formed_units(BattleSide::Attacker)
                .any(TacticalUnit::is_attacking_gate);
        let objective = siege.active_objective().center;
        let mut posts: Vec<OpponentOrder> = intruders
            .iter()
            .map(|intruder| OpponentOrder::Engage(intruder.id().to_owned()))
            .collect();
        posts.extend(
            self.siege_ladders
                .iter()
                .map(|ladder| OpponentOrder::Move(ladder.inner_foot())),
        );
        if gate_threatened {
            posts.push(OpponentOrder::Move(gate_post));
        }
        posts.push(OpponentOrder::Move(objective));
        for post in posts {
            let point = match &post {
                OpponentOrder::Engage(id) => intruders
                    .iter()
                    .find(|unit| unit.id() == id)
                    .unwrap()
                    .position(),
                OpponentOrder::Move(point) => *point,
                _ => unreachable!("defender posts are engagements and moves"),
            };
            let Some(index) = nearest_index(point, &free) else {
                break;
            };
            let unit = free.swap_remove(index);
            orders.extend(self.changed(unit, post));
        }
        // Id order keeps the plan independent of storage order.
        free.sort_by(|left, right| left.id().cmp(right.id()));
        for unit in free {
            let order = nearest(unit.position(), intruders.iter().copied()).map_or_else(
                || OpponentOrder::Move(if gate_open { gate_post } else { objective }),
                |target| OpponentOrder::Engage(target.id().to_owned()),
            );
            orders.extend(self.changed(unit, order));
        }
        orders
    }

    /// A loaded catapult crew's order, or `None` to hold.
    fn catapult_order(
        &self,
        siege: SiegeBattleState,
        crew: &TacticalUnit,
        enemies: &[&TacticalUnit],
    ) -> Option<OpponentOrder> {
        let gate = siege.layout.gate.center();
        let gate_closed = !siege.gate_state.is_traversable();
        if gate_closed && within_catapult_range(crew.position(), gate) {
            return Some(OpponentOrder::Fire(SiegeEngineTarget::Gate));
        }
        if let Some(target) = nearest(
            crew.position(),
            enemies.iter().copied().filter(|enemy| {
                enemy.can_receive_orders()
                    && within_catapult_range(crew.position(), enemy.position())
            }),
        ) {
            return Some(OpponentOrder::Fire(SiegeEngineTarget::Unit(
                target.id().to_owned(),
            )));
        }
        if !gate_closed {
            return None;
        }
        // Midway through the range band, straight out from the gate.
        let standoff = CATAPULT_MIN_RANGE_MM + (CATAPULT_MAX_RANGE_MM - CATAPULT_MIN_RANGE_MM) / 2;
        let position = BattlePoint::new(gate.x_mm.saturating_sub(standoff), gate.y_mm);
        (self.battlefield.contains(position) && self.is_passable_at(position))
            .then_some(OpponentOrder::Move(position))
    }

    /// How a melee attacker outside the walls gets past the closed gate, by
    /// the shortest approach: climbing a placed ladder (then heading for the
    /// objective, which the movement routes over the nearest ladder), placing
    /// its own ladder, or assaulting the gate. Ties go to the gate.
    fn breach_order(
        &self,
        siege: SiegeBattleState,
        unit: &TacticalUnit,
        objective: BattlePoint,
    ) -> OpponentOrder {
        let from = unit.position();
        let gate_approach = distance_squared(from, siege.gate_attack_position(from));
        if !self.climbs_ladders(unit) {
            return OpponentOrder::AttackGate;
        }
        let placed_approach = self
            .siege_ladders
            .iter()
            .map(|ladder| distance_squared(from, ladder_foot(ladder.area, from)))
            .min();
        if placed_approach.is_some_and(|approach| approach < gate_approach) {
            return OpponentOrder::Move(objective);
        }
        self.ladder_point(siege, unit)
            .filter(|at| {
                siege.ladder_area(*at).is_some_and(|area| {
                    distance_squared(from, ladder_foot(area, from)) < gate_approach
                })
            })
            .map_or(OpponentOrder::AttackGate, OpponentOrder::Ladder)
    }

    /// Where `unit` places its ladder: the wall point nearest along the wall
    /// to the unit's own row (ties toward the lower row), sampled every
    /// [`LADDER_SCAN_STEP_MM`] over both wall segments, whose foot on the
    /// unit's side is open ground (a river bank, for one, is not). `None`
    /// when the unit may not place a ladder or no wall point qualifies.
    fn ladder_point(&self, siege: SiegeBattleState, unit: &TacticalUnit) -> Option<BattlePoint> {
        if !self.climbs_ladders(unit)
            || !siege.supports_ladders()
            || self
                .siege_ladders
                .iter()
                .any(|ladder| ladder.placed_by == unit.id())
        {
            return None;
        }
        let wall_x = siege.layout.gate.center().x_mm;
        let row = unit.position().y_mm;
        let mut rows: Vec<u32> = siege
            .layout
            .wall_segments
            .iter()
            .flat_map(|segment| {
                (segment.min_y_mm..=segment.max_y_mm)
                    .step_by(LADDER_SCAN_STEP_MM as usize)
                    .chain([row.clamp(segment.min_y_mm, segment.max_y_mm)])
            })
            .collect();
        rows.sort_by_key(|y| (y.abs_diff(row), *y));
        rows.into_iter()
            .map(|y| BattlePoint::new(wall_x, y))
            .find(|at| {
                siege.ladder_area(*at).is_some_and(|area| {
                    let foot = ladder_foot(area, unit.position());
                    self.battlefield.contains(foot) && self.is_passable_at(foot)
                })
            })
    }

    fn formed_units(&self, side: BattleSide) -> impl Iterator<Item = &TacticalUnit> {
        self.units
            .iter()
            .filter(move |unit| unit.side() == side && unit.can_receive_orders())
    }

    /// Enemies a unit of `side` may engage: formed or withdrawing.
    fn active_enemies(&self, side: BattleSide) -> Vec<&TacticalUnit> {
        self.units
            .iter()
            .filter(|unit| {
                unit.side() != side && (unit.can_receive_orders() || unit.is_withdrawing())
            })
            .collect()
    }

    /// `Some((unit, order))` unless `unit` already holds `order`.
    fn changed(
        &self,
        unit: &TacticalUnit,
        order: OpponentOrder,
    ) -> Option<(String, OpponentOrder)> {
        let held = match &order {
            OpponentOrder::Engage(target) => unit.engagement_target() == Some(target.as_str()),
            OpponentOrder::AttackGate | OpponentOrder::Ram => unit.is_attacking_gate(),
            OpponentOrder::Ladder(_) => unit.ladder_order().is_some(),
            OpponentOrder::Fire(target) => unit.siege_engine_fire_target() == Some(target),
            OpponentOrder::Move(point) => {
                unit.destination() == Some(*point)
                    || (unit.position() == *point
                        && unit.destination().is_none()
                        && unit.engagement_target().is_none()
                        && !unit.is_attacking_gate()
                        && unit.ladder_order().is_none()
                        && unit.siege_engine_fire_target().is_none())
            }
        };
        (!held).then(|| (unit.id().to_owned(), order))
    }
}

/// Spacing of the wall points the attacker considers for a ladder.
const LADDER_SCAN_STEP_MM: u32 = 1_000;

enum OpponentOrder {
    Engage(String),
    AttackGate,
    Ram,
    Ladder(BattlePoint),
    Fire(SiegeEngineTarget),
    Move(BattlePoint),
}

fn is_ranged(unit: &TacticalUnit) -> bool {
    unit.attack_range_mm() > COMBAT_CONTACT_DISTANCE_MM
}

fn capture_area(objective: &SiegeObjectiveStatus) -> SiegeCapturePoint {
    SiegeCapturePoint {
        center: objective.center,
        radius_mm: objective.radius_mm,
    }
}

fn within_catapult_range(from: BattlePoint, to: BattlePoint) -> bool {
    let distance = distance_squared(from, to);
    square(CATAPULT_MIN_RANGE_MM) <= distance && distance <= square(CATAPULT_MAX_RANGE_MM)
}

/// The nearest of `candidates` to `from`, ties broken by unit id.
fn nearest<'a>(
    from: BattlePoint,
    candidates: impl Iterator<Item = &'a TacticalUnit>,
) -> Option<&'a TacticalUnit> {
    candidates.min_by(|left, right| {
        distance_squared(from, left.position())
            .cmp(&distance_squared(from, right.position()))
            .then_with(|| left.id().cmp(right.id()))
    })
}

fn nearest_index(to: BattlePoint, units: &[&TacticalUnit]) -> Option<usize> {
    units
        .iter()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            distance_squared(to, left.position())
                .cmp(&distance_squared(to, right.position()))
                .then_with(|| left.id().cmp(right.id()))
        })
        .map(|(index, _)| index)
}

fn distance_squared(left: BattlePoint, right: BattlePoint) -> u128 {
    let dx = u128::from(left.x_mm.abs_diff(right.x_mm));
    let dy = u128::from(left.y_mm.abs_diff(right.y_mm));
    dx * dx + dy * dy
}

const fn square(value: u32) -> u128 {
    (value as u128) * (value as u128)
}
