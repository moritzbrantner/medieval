//! How men get past the castle wall.

use glam::Vec2;

use crate::BattleRenderSnapshot;

/// The castle wall as men pass it: through the gate or over ladders.
#[derive(Clone, Debug, Default)]
pub(super) struct Wall {
    /// Its faces along x.
    pub(super) faces: [f32; 2],
    openings: Vec<Opening>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Opening {
    /// Its sides along the depth.
    sides: [f32; 2],
    /// Metres a ladder climbs, or none through a gate.
    pub(super) height: Option<f32>,
}

impl Wall {
    pub(super) fn of(snapshot: &BattleRenderSnapshot) -> Option<Self> {
        let siege = snapshot.siege.as_ref()?;
        let metres = |mm: u32| mm as f32 / 1_000.0;
        let wall = siege.wall_segments[0];
        let mut openings = Vec::new();
        if siege.gate_traversable {
            openings.push(Opening {
                sides: [metres(siege.gate.min_y_mm), metres(siege.gate.max_y_mm)],
                height: None,
            });
        }
        for ladder in &siege.ladders {
            openings.push(Opening {
                sides: [metres(ladder.min_y_mm), metres(ladder.max_y_mm)],
                height: Some(if siege.palisade { 3.6 } else { 5.2 }),
            });
        }
        Some(Self {
            faces: [metres(wall.min_x_mm), metres(wall.max_x_mm)],
            openings,
        })
    }

    /// `to` or, where that is masonry, the wall's face he came from.
    pub(super) fn stop(&self, from: Vec2, to: Vec2) -> Vec2 {
        let [near, far] = self.faces;
        let open = |y: f32| {
            self.openings
                .iter()
                .any(|opening| y > opening.sides[0] && y < opening.sides[1])
        };
        if to.x <= near || to.x >= far || open(to.y) {
            to
        } else if open(from.y) && from.x > near && from.x < far {
            Vec2::new(to.x, from.y)
        } else {
            Vec2::new(
                if from.x < (near + far) / 2.0 {
                    near
                } else {
                    far
                },
                to.y,
            )
        }
    }

    /// Where a man goes next on his way, and the opening he goes through.
    pub(super) fn way(&self, at: Vec2, goal: Vec2, own: f32) -> (Vec2, Option<Opening>) {
        const CLEAR: f32 = 0.7;
        let [near, far] = self.faces;
        let side = |x: f32| {
            if x < near - 0.05 {
                -1
            } else if x > far + 0.05 {
                1
            } else {
                0
            }
        };
        let (here, there) = (side(at.x), side(goal.x));
        let beyond = |side: i32| {
            if side < 0 { near - CLEAR } else { far + CLEAR }
        };
        if here != 0 && here == there {
            return (goal, None);
        }
        let through = |opening: &Opening| {
            let [low, high] = opening.sides;
            let edge = 0.6_f32.min((high - low) / 2.0);
            low + edge + (high - low - 2.0 * edge) * own
        };
        let Some(opening) = self.openings.iter().min_by(|a, b| {
            (through(a) - at.y)
                .abs()
                .total_cmp(&(through(b) - at.y).abs())
        }) else {
            // No way through: he stays on his side.
            return (
                Vec2::new(beyond(if here == 0 { -1 } else { here }), goal.y),
                None,
            );
        };
        let lane = through(opening);
        if here == 0 {
            // In the passage: on, or back if his place is where he came from.
            let to = if there == 0 {
                if goal.x - near < far - goal.x { -1 } else { 1 }
            } else {
                there
            };
            return (Vec2::new(beyond(to), lane), Some(*opening));
        }
        if there == 0 {
            // His place is in the wall itself.
            return (Vec2::new(beyond(here), goal.y), None);
        }
        let foot = Vec2::new(beyond(here), lane);
        if (at.y - lane).abs() < 0.5 && (at.x - foot.x).abs() < 0.6 {
            (Vec2::new(beyond(there), lane), Some(*opening))
        } else {
            (foot, None)
        }
    }
}
