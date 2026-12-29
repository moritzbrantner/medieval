//! The crowd as instances: who is in view, how fine he is drawn, and his pose.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use medieval_core::BattleSide;

use super::{Crowd, Doing, LYING, SINKING};
use crate::{
    camera::Frustum,
    figures::{Figure, LEVELS},
    heraldry::side_index,
    terrain::Ground,
};

/// One drawn soldier, or horseman with his horse.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct SoldierInstance {
    /// World millimetres and the turn of his front from +z.
    pub(crate) place: [f32; 4],
    /// Rows of the pose table: the pose, the one he comes from and how much of it still shows; and
    /// his size.
    pub(crate) pose: [f32; 4],
    /// Heraldry code, marks (1 selected, 2 order preview, 4 routed) and two numbers of his own.
    pub(crate) look: [f32; 4],
    /// The ground's slope under him, and whether poses between the table's are worth it.
    pub(crate) lean: [f32; 4],
}

/// Instances by figure and level.
#[derive(Clone, Debug, Default)]
pub(crate) struct SoldierBatches(pub(crate) [[Vec<SoldierInstance>; LEVELS]; 4]);

impl SoldierBatches {
    fn clear(&mut self) {
        self.0.iter_mut().flatten().for_each(Vec::clear);
    }
}

/// How the crowd is looked at.
pub(crate) struct View<'a> {
    pub(crate) ground: &'a Ground,
    pub(crate) frustum: &'a Frustum,
    pub(crate) tan_half_fov: f32,
    pub(crate) heraldry: [u32; 2],
    /// The finest level drawn.
    pub(crate) finest: usize,
}

/// A figure this much of the picture's height or more is drawn at the first level, or the second.
const LEVEL_SHARES: [f32; 2] = [0.065, 0.022];

struct Drawn {
    at: Vec2,
    lift: f32,
    heading: f32,
    figure: Figure,
    side: BattleSide,
    marks: u32,
    own: f32,
    doing: Doing,
    lies: bool,
}

impl Crowd {
    pub(crate) fn draw(&self, view: &View<'_>, out: &mut SoldierBatches) {
        out.clear();
        for squad in &self.squads {
            for man in &squad.men {
                self.put(
                    view,
                    &Drawn {
                        at: man.at,
                        lift: man.lift,
                        heading: man.heading,
                        figure: squad.figure,
                        side: squad.side,
                        marks: squad.marks,
                        own: man.own,
                        doing: man.doing,
                        lies: false,
                    },
                    out,
                );
            }
        }
        for body in &self.fallen {
            let sunk = ((body.age - (LYING - SINKING)) / SINKING).clamp(0.0, 1.0);
            self.put(
                view,
                &Drawn {
                    at: body.at,
                    lift: -0.6 * sunk,
                    heading: body.heading,
                    figure: body.figure,
                    side: body.side,
                    marks: 0,
                    own: body.own,
                    doing: body.doing,
                    lies: true,
                },
                out,
            );
        }
    }

    fn put(&self, view: &View<'_>, man: &Drawn, out: &mut SoldierBatches) {
        let mounted = man.figure.mounted();
        let (x, z) = (man.at.x * 1_000.0, man.at.y * 1_000.0);
        let y = view.ground.at(x, z) + man.lift * 1_000.0;
        // Room for the shadows of those just outside.
        let Some(distance) = view.frustum.visible_distance([x, y + 1_000.0, z], 5_000.0) else {
            return;
        };
        let tall = if mounted { 2.5 } else { 1.8 };
        let share = tall * 500.0 / ((distance + 5_000.0) * view.tan_half_fov).max(1.0);
        let level = LEVEL_SHARES
            .iter()
            .position(|&least| share >= least)
            .unwrap_or(LEVELS - 1)
            .max(view.finest);
        let fine = level == 0;
        let clip = self.clips.of(man.figure, man.doing.act);
        let row = man.doing.row(clip);
        let slope = if mounted || man.lies {
            let [nx, ny, nz] = view.ground.normal(x, z);
            [nx / ny, nz / ny]
        } else {
            [0.0; 2]
        };
        let fade = man.doing.fade / super::FADE;
        out.0[man.figure as usize][level].push(SoldierInstance {
            place: [x, y, z, man.heading],
            pose: [
                if fine { row } else { row.round() },
                man.doing.from.round(),
                // Far away a change of pose is not seen to jump.
                if level < LEVELS - 1 {
                    fade * fade * (3.0 - 2.0 * fade)
                } else {
                    0.0
                },
                0.95 + 0.1 * man.own,
            ],
            look: [
                view.heraldry[side_index(man.side)] as f32,
                man.marks as f32,
                (man.own * 13.7).fract(),
                (man.own * 57.3).fract(),
            ],
            lean: [slope[0], slope[1], f32::from(u8::from(fine)), 0.0],
        });
    }

    /// How many men do `act` now.
    #[cfg(test)]
    pub(super) fn doing(&self, act: crate::figures::Act) -> usize {
        self.squads
            .iter()
            .flat_map(|squad| &squad.men)
            .filter(|man| man.doing.act == act)
            .count()
    }
}
