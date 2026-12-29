//! Marks painted on the ground: deployment zones, objectives, selection, orders and facing.
//!
//! They show core state and the player's selection; every mark lies on the drawn ground.

use bytemuck::{Pod, Zeroable};
use medieval_core::{BattleSide, TacticalBattleState};

use crate::{BattleRenderSnapshot, RenderSiegeCapture, RenderUnitInstance, terrain::Ground};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct MarkVertex {
    pub(crate) position: [f32; 3],
    pub(crate) color: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Marks {
    pub(crate) vertices: Vec<MarkVertex>,
    pub(crate) indices: Vec<u32>,
}

type Color = [f32; 4];

const SELECTED: Color = [1.0, 0.84, 0.30, 0.92];
const PREVIEW: Color = [0.95, 0.93, 0.82, 0.75];
const FACING: Color = [0.98, 0.88, 0.45, 0.85];
const NEUTRAL: Color = [0.95, 0.86, 0.58, 0.8];
const LOCKED: Color = [0.75, 0.72, 0.65, 0.35];

const fn side_color(side: BattleSide) -> Color {
    match side {
        BattleSide::Attacker => [0.93, 0.27, 0.18, 0.85],
        BattleSide::Defender => [0.27, 0.52, 0.97, 0.85],
    }
}

/// Points of a mark follow the ground at least this closely.
const DRAPE_MM: f32 = 900.0;
/// Room between a formation's outer soldiers and its outline.
const OUTLINE_ROOM_MM: f32 = 700.0;

struct Pen<'a> {
    ground: &'a Ground,
    /// Half the width of a line, wider from farther away.
    half: f32,
    marks: &'a mut Marks,
}

/// Paints the snapshot's marks, keeping the buffers of `marks`.
pub(crate) fn paint(snapshot: &BattleRenderSnapshot, ground: &Ground, marks: &mut Marks) {
    marks.vertices.clear();
    marks.indices.clear();
    let mut pen = Pen {
        ground,
        half: (snapshot.camera.distance_mm() * 0.001_1).clamp(45.0, 420.0),
        marks,
    };
    let depth = snapshot.battlefield.depth_mm as f32;
    if snapshot.battle_state == TacticalBattleState::Deployment {
        for zone in snapshot.deployment_zones {
            let x = match zone.side {
                BattleSide::Attacker => zone.max_x_mm,
                BattleSide::Defender => zone.min_x_mm,
            } as f32;
            pen.dashes([x, 0.0], [x, depth], 2_600.0, 0.62, side_color(zone.side));
        }
    }
    if let Some(siege) = &snapshot.siege {
        for objective in &siege.objectives {
            pen.objective(objective);
        }
    }
    for unit in &snapshot.units {
        pen.unit(unit);
    }
}

impl Pen<'_> {
    fn point(&mut self, x: f32, z: f32, color: Color) -> u32 {
        self.marks.vertices.push(MarkVertex {
            position: [x, self.ground.at(x, z) + 25.0, z],
            color,
        });
        self.marks.vertices.len() as u32 - 1
    }

    fn line(&mut self, from: [f32; 2], to: [f32; 2], half: f32, color: Color) {
        let along = [to[0] - from[0], to[1] - from[1]];
        let long = along[0].hypot(along[1]);
        if long <= 0.0 {
            return;
        }
        let aside = [-along[1] / long * half, along[0] / long * half];
        let steps = (long / DRAPE_MM).ceil().max(1.0) as u32;
        let mut before = None;
        for step in 0..=steps {
            let share = step as f32 / steps as f32;
            let (x, z) = (from[0] + along[0] * share, from[1] + along[1] * share);
            let left = self.point(x + aside[0], z + aside[1], color);
            let right = self.point(x - aside[0], z - aside[1], color);
            if let Some((last_left, last_right)) = before.replace((left, right)) {
                self.marks
                    .indices
                    .extend([last_left, last_right, right, last_left, right, left]);
            }
        }
    }

    fn dashes(&mut self, from: [f32; 2], to: [f32; 2], every: f32, filled: f32, color: Color) {
        let along = [to[0] - from[0], to[1] - from[1]];
        let long = along[0].hypot(along[1]);
        let count = (long / every).round().max(1.0) as u32;
        let at = |share: f32| [from[0] + along[0] * share, from[1] + along[1] * share];
        for dash in 0..count {
            let start = dash as f32 / count as f32;
            let end = (dash as f32 + filled) / count as f32;
            self.line(at(start), at(end), self.half * 1.5, color);
        }
    }

    /// The first `share` of a circle, from the north on.
    fn arc(&mut self, center: [f32; 2], radius: f32, half: f32, share: f32, color: Color) {
        let steps = ((radius * std::f32::consts::TAU / DRAPE_MM) * share)
            .ceil()
            .clamp(3.0, 96.0) as u32;
        let mut before = None;
        for step in 0..=steps {
            let angle = step as f32 / steps as f32 * share * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            let mut at =
                |radius: f32| self.point(center[0] + sin * radius, center[1] - cos * radius, color);
            let (inner, outer) = (at(radius - half), at(radius + half));
            if let Some((last_inner, last_outer)) = before.replace((inner, outer)) {
                self.marks
                    .indices
                    .extend([last_inner, last_outer, outer, last_inner, outer, inner]);
            }
        }
    }

    /// The ring soldiers must stand in, filling up in the colour of the side that takes it.
    fn objective(&mut self, objective: &RenderSiegeCapture) {
        let center = [objective.center.x_mm as f32, objective.center.y_mm as f32];
        let radius = objective.radius_mm as f32;
        let holder = objective.captured_by.or(objective.capturing_side);
        let calm = if objective.unlocked { NEUTRAL } else { LOCKED };
        self.arc(center, radius, self.half, 1.0, calm);
        if let Some(side) = holder {
            let share = f32::from(objective.progress)
                / f32::from(medieval_core::SIEGE_CAPTURE_MAX_PROGRESS);
            let share = if objective.captured_by.is_some() {
                1.0
            } else {
                share
            };
            if share > 0.0 {
                let half = self.half * 3.0;
                self.arc(center, radius - half * 1.5, half, share, side_color(side));
            }
        }
    }

    fn unit(&mut self, unit: &RenderUnitInstance) {
        let Some([min, max]) = extent(unit) else {
            return;
        };
        if unit.selected || unit.order_preview {
            let corners = [min, [max[0], min[1]], max, [min[0], max[1]]];
            for side in 0..4 {
                let (from, to) = (corners[side], corners[(side + 1) % 4]);
                if unit.selected {
                    self.line(from, to, self.half * 1.25, SELECTED);
                }
                if unit.order_preview {
                    self.dashes(from, to, 1_300.0, 0.5, PREVIEW);
                }
            }
        }
        let anchor = [unit.position.x_mm as f32, unit.position.y_mm as f32];
        if unit.selected
            && let Some(destination) = unit.destination
        {
            let to = [destination.x_mm as f32, destination.y_mm as f32];
            let color = [SELECTED[0], SELECTED[1], SELECTED[2], 0.45];
            let half = self.half;
            self.half *= 0.55;
            self.dashes(anchor, to, 2_000.0, 0.5, color);
            self.half = half;
            self.arc(to, 900.0 + half * 3.0, half, 1.0, SELECTED);
        }
        if let Some(facing) = unit.facing.filter(|_| !unit.routed) {
            let [x, y] = facing.direction();
            let long = (x as f32).hypot(y as f32);
            if long > 0.0 {
                self.chevron(anchor, [x as f32 / long, y as f32 / long], [min, max]);
            }
        }
    }

    /// An arrowhead before the formation, where core has it face.
    fn chevron(&mut self, anchor: [f32; 2], ahead: [f32; 2], [min, max]: [[f32; 2]; 2]) {
        // From the anchor to where the way ahead leaves the outline.
        let reach = |at: f32, step: f32, min: f32, max: f32| {
            if step > 0.0 {
                (max - at) / step
            } else if step < 0.0 {
                (min - at) / step
            } else {
                f32::INFINITY
            }
        };
        let edge = reach(anchor[0], ahead[0], min[0], max[0])
            .min(reach(anchor[1], ahead[1], min[1], max[1]))
            .max(0.0);
        let size = 700.0 + self.half * 7.0;
        let aside = [-ahead[1], ahead[0]];
        let at = |along: f32, across: f32| {
            [
                anchor[0] + ahead[0] * along + aside[0] * across,
                anchor[1] + ahead[1] * along + aside[1] * across,
            ]
        };
        let tip = at(edge + 500.0 + size, 0.0);
        for across in [-size, size] {
            self.line(at(edge + 500.0, across), tip, self.half * 1.9, FACING);
        }
    }
}

/// The ground a unit's soldiers cover, with a little room.
fn extent(unit: &RenderUnitInstance) -> Option<[[f32; 2]; 2]> {
    let mut centers = unit.soldier_centers_mm.iter();
    let [x, _, z] = *centers.next()?;
    let (mut min, mut max) = ([x, z], [x, z]);
    for [x, _, z] in centers {
        min = [min[0].min(*x), min[1].min(*z)];
        max = [max[0].max(*x), max[1].max(*z)];
    }
    Some([
        min.map(|edge| edge - OUTLINE_ROOM_MM),
        max.map(|edge| edge + OUTLINE_ROOM_MM),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RenderViewState;
    use medieval_core::{
        BattlePoint, Facing, FlatBattlefield, Formation, TacticalBattle, TacticalUnit,
    };

    fn painted(facing: Option<Facing>, selected: bool) -> Marks {
        let mut unit = TacticalUnit::new(
            "a",
            BattleSide::Attacker,
            12,
            BattlePoint::new(20_000, 20_000),
            Formation::Line { files: 6 },
            100,
        );
        if let Some(facing) = facing {
            unit = unit.with_facing(facing);
        }
        let battle =
            TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), vec![unit]).unwrap();
        let mut view = RenderViewState::fit(battle.battlefield());
        if selected {
            view = view.with_selected("a");
        }
        let snapshot = BattleRenderSnapshot::capture(&battle, &view);
        let ground = Ground::new(snapshot.terrain, snapshot.battlefield);
        let mut marks = Marks::default();
        paint(&snapshot, &ground, &mut marks);
        for vertex in &marks.vertices {
            let [x, y, z] = vertex.position;
            assert!((y - ground.at(x, z)).abs() < 30.0, "a mark floats");
        }
        assert!(
            marks
                .indices
                .iter()
                .all(|index| (*index as usize) < marks.vertices.len())
        );
        marks
    }

    #[test]
    fn a_selected_formation_is_outlined() {
        assert!(painted(None, false).vertices.is_empty());
        let outline = painted(None, true);
        let xs = outline.vertices.iter().map(|vertex| vertex.position[0]);
        // Six files of 0.9 m about the anchor, and room around them.
        assert!(xs.clone().fold(f32::INFINITY, f32::min) < 20_000.0 - 2_250.0);
        assert!(xs.fold(f32::NEG_INFINITY, f32::max) > 20_000.0 + 2_250.0);
    }

    #[test]
    fn facing_marks_lie_ahead_of_the_formation() {
        for (facing, side) in [(Facing::east(), 1.0), (Facing::west(), -1.0)] {
            let marks = painted(Some(facing), false);
            assert!(!marks.vertices.is_empty());
            assert!(
                marks
                    .vertices
                    .iter()
                    .all(|vertex| (vertex.position[0] - 20_000.0) * side > 2_000.0)
            );
        }
    }
}
