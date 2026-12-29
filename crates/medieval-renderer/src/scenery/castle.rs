//! Walls, towers and the gate, laid of the siege castle kit's blocks where core has them.
//!
//! The kit's blocks are 1.2 × 0.6 × 0.6 m, and the plain ones are windows of one masonry, so a
//! block's variant follows from its course and its place along the wall.

use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{Mat4, Quat, Vec3};
use medieval_core::SIEGE_GATE_MAX_INTEGRITY;

use super::{banner, chance, placed};
use crate::{
    RenderSiegeArea, RenderSiegeCapture, RenderSiegeSnapshot, RenderSiegeTower,
    gpu::{
        models::{Batches, Catalog, ModelInstance},
        shapes,
    },
    heraldry::side_index,
    terrain::Ground,
    terrain_mesh::surroundings_height,
};

pub(super) const STRETCHER: &str = "siege-castle.kit.limestone.stretcher/default";
pub(super) const STRETCHER_PLINTH: &str = "siege-castle.kit.limestone.stretcher-plinth/default";
pub(super) const STRETCHER_STRING: &str = "siege-castle.kit.limestone.stretcher-string/default";
pub(super) const HEADER: &str = "siege-castle.kit.limestone.header/default";
pub(super) const MERLON: &str = "siege-castle.kit.limestone.merlon/default";
pub(super) const FRAGMENT: &str = "siege-castle.kit.limestone.fragment/default";
pub(super) const VOUSSOIR: &str = "siege-castle.kit.limestone.voussoir-12/default";
pub(super) const VOUSSOIR_PLINTH: &str = "siege-castle.kit.limestone.voussoir-12-plinth/default";
pub(super) const VOUSSOIR_STRING: &str = "siege-castle.kit.limestone.voussoir-12-string/default";
pub(super) const DOOR: &str = "siege-castle.kit.timber.door/default";
pub(super) const DOOR_SPLIT: &str = "siege-castle.kit.timber.door-split/default";
pub(super) const DOOR_BROKEN: &str = "siege-castle.kit.timber.door-broken/default";
pub(super) const BEAM: &str = "siege-castle.kit.timber.bar/default";
pub(super) const DECK: &str = "siege-castle.kit.timber.deck-r12/default";
pub(super) const SPLINTER: &str = "siege-castle.kit.timber.fragment/default";

/// The kit's grid.
const COURSE_MM: f32 = 600.0;
const BLOCK_MM: f32 = 1_200.0;
/// From the ground to the wall walk.
const WALL_HEIGHT_MM: f32 = 5_400.0;
pub(crate) const TOWER_HEIGHT_MM: f32 = 8_400.0;
/// A palisade and its watchtowers are lower.
const PALISADE_HEIGHT_MM: f32 = 3_800.0;
const WATCHTOWER_HEIGHT_MM: f32 = 6_200.0;
pub(crate) const GATE_HEIGHT_MM: f32 = 4_400.0;
/// The gate's masonry beside the opening stands this much above the wall.
const PIER_COURSES: i32 = 3;
const PIER_MM: f32 = 2_400.0;
/// A wall keeps one height over this length, then steps with the ground.
const BAY_BLOCKS: usize = 4;
/// Middle of a ring of twelve voussoirs.
const RING_MM: f32 = 2_500.0;
/// How far the wall is drawn past the battlefield's edge.
const BEYOND_MM: f32 = 33_600.0;
/// Below this share of its strength the gate splits, then breaks.
const SPLIT: f32 = 0.75;
const BROKEN: f32 = 0.4;

/// How the gate stands, as far as still scenery shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GateState {
    Standing,
    Destroyed,
}

impl GateState {
    pub(crate) const fn of(siege: &RenderSiegeSnapshot) -> Self {
        if siege.gate_destroyed {
            Self::Destroyed
        } else {
            Self::Standing
        }
    }
}

pub(super) fn fortifications(
    siege: &RenderSiegeSnapshot,
    ground: &Ground,
    catalog: &Catalog,
    out: &mut Batches,
) {
    let mut mason = Mason {
        ground,
        catalog,
        out,
    };
    for (index, wall) in siege.wall_segments.into_iter().enumerate() {
        // Core's walls end with the battlefield; these run on into the country.
        let away = if index == 0 { -BEYOND_MM } else { BEYOND_MM };
        mason.beyond(wall, away, siege.palisade);
        if siege.palisade {
            mason.palisade(Run::of(wall));
        } else {
            // The first segment ends at the gate, the second begins there.
            mason.wall(Run::of(wall), Some(index == 0));
        }
    }
    for tower in siege.towers {
        if siege.palisade {
            mason.watchtower(tower);
        } else {
            mason.tower(tower.center.x_mm as f32, tower.center.y_mm as f32);
        }
    }
    mason.lintel(siege.gate, siege.palisade);
    if siege.gate_destroyed {
        mason.wreck(siege.gate, siege.palisade);
    }
    for ladder in &siege.ladders {
        mason.ladders(*ladder, siege.palisade);
    }
}

/// A stretch of wall in world millimetres, which may lie outside the battlefield.
#[derive(Clone, Copy)]
struct Run {
    x: [f32; 2],
    z: [f32; 2],
}

impl Run {
    fn of(area: RenderSiegeArea) -> Self {
        Self {
            x: [area.min_x_mm as f32, area.max_x_mm as f32],
            z: [area.min_y_mm as f32, area.max_y_mm as f32],
        }
    }
}

struct Mason<'a> {
    ground: &'a Ground,
    catalog: &'a Catalog,
    out: &'a mut Batches,
}

/// The lowest and highest ground in an area.
fn ground_range(ground: &Ground, x: [f32; 2], z: [f32; 2]) -> [f32; 2] {
    let mut range = [f32::INFINITY, f32::NEG_INFINITY];
    for along in 0..=4 {
        for x in x {
            let height = surroundings_height(ground, x, z[0] + (z[1] - z[0]) * along as f32 / 4.0);
            range = [range[0].min(height), range[1].max(height)];
        }
    }
    range
}

impl Mason<'_> {
    fn push(&mut self, name: &str, variant: usize, place: Mat4) {
        if let Some(piece) = self.catalog.variant(name, variant) {
            self.out.push(piece, ModelInstance::new(place));
        }
    }

    /// The wall `length` past a segment's outer end, with a tower to close it.
    fn beyond(&mut self, wall: RenderSiegeArea, length: f32, palisade: bool) {
        let Run { x, z } = Run::of(wall);
        let run = if length < 0.0 {
            [z[0] + length, z[0]]
        } else {
            [z[1], z[1] + length]
        };
        let run = Run { x, z: run };
        if palisade {
            self.palisade(run);
        } else {
            self.wall(run, None);
            let end = if length < 0.0 { run.z[0] } else { run.z[1] };
            self.tower((x[0] + x[1]) / 2.0, end);
        }
    }

    /// `gate_at_end` says on which end of the wall the gate is, if it is at one.
    fn wall(&mut self, Run { x, z }: Run, gate_at_end: Option<bool>) {
        let length = z[1] - z[0];
        if length < BLOCK_MM {
            return;
        }
        let blocks = (length / BLOCK_MM).round().max(1.0) as usize;
        let block = length / blocks as f32;
        let stretch = block / BLOCK_MM;
        let pier_blocks = (PIER_MM / block).round() as usize;
        let is_pier = |column: usize| match gate_at_end {
            Some(true) => column + pier_blocks >= blocks,
            Some(false) => column < pier_blocks,
            None => false,
        };
        let faces = [
            (x[0] + 300.0, -FRAC_PI_2, 1.0),
            (x[1] - 300.0, FRAC_PI_2, -1.0),
        ];
        let bays = blocks.div_ceil(BAY_BLOCKS);
        for bay in 0..bays {
            let first = bay * BAY_BLOCKS;
            let last = (first + BAY_BLOCKS).min(blocks);
            let span = [z[0] + first as f32 * block, z[0] + last as f32 * block];
            let [low, high] = ground_range(self.ground, x, span);
            let bottom = (low / COURSE_MM).floor() as i32 - 1;
            let foot = (high / COURSE_MM).floor() as i32;
            let walk = ((high + WALL_HEIGHT_MM) / COURSE_MM).round() as i32;
            for column in first..last {
                let pier = is_pier(column);
                let top = walk + if pier { PIER_COURSES } else { 0 };
                let middle = z[0] + (column as f32 + 0.5) * block;
                for course in bottom..top {
                    let y = (course as f32 + 0.5) * COURSE_MM;
                    // A running bond: every other course is moved by half a block.
                    let shifted = course.rem_euclid(2) == 1 && column + 1 < last;
                    let z_block = middle + if shifted { block / 2.0 } else { 0.0 };
                    for (x_face, yaw, right) in faces {
                        let along = (z_block * right / COURSE_MM).floor() as i32;
                        let window = course.rem_euclid(4) * 4 + (along.div_euclid(2)).rem_euclid(4);
                        let (name, window) = if course == foot {
                            (STRETCHER_PLINTH, 0)
                        } else if course == top - 1 {
                            (STRETCHER_STRING, 0)
                        } else {
                            (STRETCHER, window as usize)
                        };
                        self.push(
                            name,
                            window,
                            placed(
                                Vec3::new(x_face, y, z_block),
                                yaw,
                                Vec3::new(stretch, 1.0, 1.0),
                            ),
                        );
                    }
                }
                // The walk between the two faces.
                let depth = (x[1] - x[0] - 1_200.0).max(100.0) / BLOCK_MM;
                for half in [-0.25, 0.25] {
                    self.push(
                        HEADER,
                        column * 2 + usize::from(half > 0.0),
                        placed(
                            Vec3::new(
                                (x[0] + x[1]) / 2.0,
                                (top as f32 - 0.5) * COURSE_MM - 20.0,
                                middle + half * block,
                            ),
                            -FRAC_PI_2,
                            Vec3::new(stretch, 1.0, depth * 1.02),
                        ),
                    );
                }
                self.parapet(x, middle, top, stretch, column, pier);
            }
            // The wall's end at the gate.
            for (at_gate, column, side) in [
                (gate_at_end == Some(true), last, 1.0),
                (gate_at_end == Some(false), first, -1.0),
            ] {
                let edge = if side > 0.0 { blocks } else { 0 };
                if !at_gate || column != edge {
                    continue;
                }
                let z_end = z[0] + column as f32 * block - side * 300.0;
                for course in bottom..walk + PIER_COURSES {
                    self.push(
                        STRETCHER,
                        (course.rem_euclid(4) * 4) as usize,
                        placed(
                            Vec3::new(
                                (x[0] + x[1]) / 2.0,
                                (course as f32 + 0.5) * COURSE_MM,
                                z_end,
                            ),
                            if side > 0.0 { 0.0 } else { TAU / 2.0 },
                            Vec3::new((x[1] - x[0]) / BLOCK_MM * 0.998, 1.0, 1.0),
                        ),
                    );
                }
            }
        }
    }

    /// A breastwork towards the besiegers with a merlon on every other block.
    fn parapet(
        &mut self,
        x: [f32; 2],
        z: f32,
        top: i32,
        stretch: f32,
        column: usize,
        both_sides: bool,
    ) {
        let base = top as f32 * COURSE_MM;
        let mut row = |x: f32, yaw: f32| {
            self.push(
                MERLON,
                column,
                placed(
                    Vec3::new(x, base + 200.0, z),
                    yaw,
                    Vec3::new(stretch, 0.45, 1.0),
                ),
            );
            if column.is_multiple_of(2) {
                self.push(
                    MERLON,
                    column / 2,
                    placed(
                        Vec3::new(x, base + 830.0, z),
                        yaw,
                        Vec3::new(stretch * 0.92, 0.98, 1.0),
                    ),
                );
            }
        };
        row(x[0] + 200.0, -FRAC_PI_2);
        if both_sides {
            row(x[1] - 200.0, FRAC_PI_2);
        }
    }

    fn tower(&mut self, x: f32, z: f32) {
        let reach = RING_MM + 400.0;
        let [low, high] = ground_range(self.ground, [x - reach, x + reach], [z - reach, z + reach]);
        let bottom = (low / COURSE_MM).floor() as i32 - 1;
        let foot = (high / COURSE_MM).floor() as i32;
        let top = ((high + TOWER_HEIGHT_MM) / COURSE_MM).round() as i32;
        let around = |angle: f32, radius: f32| {
            Vec3::new(x + angle.cos() * radius, 0.0, z + angle.sin() * radius)
        };
        for course in bottom..top {
            for stone in 0..12 {
                let turn = stone as f32 + if course.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
                let angle = turn / 12.0 * TAU;
                let (name, window) = if course == foot {
                    (VOUSSOIR_PLINTH, 0)
                } else if course == top - 1 {
                    (VOUSSOIR_STRING, 0)
                } else {
                    (VOUSSOIR, (course.rem_euclid(4) * 2) as usize + stone % 2)
                };
                self.push(
                    name,
                    window,
                    placed(
                        around(angle, RING_MM) + Vec3::Y * (course as f32 + 0.5) * COURSE_MM,
                        FRAC_PI_2 - angle,
                        Vec3::ONE,
                    ),
                );
            }
        }
        let deck = (top as f32 - 0.6) * COURSE_MM;
        self.push(
            DECK,
            0,
            placed(Vec3::new(x, deck, z), 0.3, Vec3::new(1.35, 1.0, 1.35)),
        );
        for merlon in 0..8 {
            let angle = (merlon as f32 + 0.5) / 8.0 * TAU;
            self.push(
                MERLON,
                merlon,
                placed(
                    around(angle, RING_MM + 60.0) + Vec3::Y * (top as f32 * COURSE_MM + 440.0),
                    FRAC_PI_2 - angle,
                    Vec3::ONE,
                ),
            );
        }
    }

    fn stake(&mut self, at: Vec3, height: f32, thick: f32, seed: u64) {
        let tone = 0.85 + 0.4 * chance(seed, 1);
        if let Some(stake) = self
            .catalog
            .variant(shapes::STAKE, (chance(seed, 2) * 2.0) as usize)
        {
            let lean = Quat::from_rotation_x((chance(seed, 3) - 0.5) * 0.05)
                * Quat::from_rotation_z((chance(seed, 4) - 0.5) * 0.05)
                * Quat::from_rotation_y(chance(seed, 5) * TAU);
            self.out.push(
                stake,
                ModelInstance::new(Mat4::from_scale_rotation_translation(
                    Vec3::new(thick, height, thick),
                    lean,
                    at,
                ))
                .tinted([tone, tone * 0.98, tone * 0.93]),
            );
        }
    }

    /// Sharpened logs side by side, with a walk of planks behind them.
    fn palisade(&mut self, run: Run) {
        const LOG_MM: f32 = 330.0;
        let x = run.x[0] + 220.0;
        let z = run.z;
        let logs = ((z[1] - z[0]) / LOG_MM).round().max(1.0) as usize;
        let step = (z[1] - z[0]) / logs as f32;
        for log in 0..logs {
            let seed = (u64::from(z[0].to_bits()) << 20) | log as u64;
            let z = z[0] + (log as f32 + 0.5) * step;
            let sunk = 500.0;
            let height = PALISADE_HEIGHT_MM + sunk + (chance(seed, 9) - 0.5) * 380.0;
            self.stake(
                Vec3::new(x, surroundings_height(self.ground, x, z) - sunk, z),
                height,
                step * 1.08,
                seed,
            );
        }
        let inner = run.x[1] - 200.0;
        let bays = ((z[1] - z[0]) / 2_900.0).ceil().max(1.0) as usize;
        let bay = (z[1] - z[0]) / bays as f32;
        for number in 0..bays {
            let middle = z[0] + (number as f32 + 0.5) * bay;
            let walk =
                surroundings_height(self.ground, inner, middle) + PALISADE_HEIGHT_MM - 1_300.0;
            for plank in 0..3 {
                self.push(
                    BEAM,
                    0,
                    placed(
                        Vec3::new(x + 330.0 + plank as f32 * 200.0, walk, middle),
                        FRAC_PI_2,
                        Vec3::new(bay / 2_900.0, 0.5, 1.0),
                    ),
                );
            }
            let post = z[0] + number as f32 * bay + 150.0;
            let foot = surroundings_height(self.ground, inner, post) - 300.0;
            self.stake(
                Vec3::new(inner, foot, post),
                walk - foot,
                190.0,
                number as u64 + 77,
            );
        }
    }

    /// Four posts, a deck and a breastwork of logs.
    fn watchtower(&mut self, tower: RenderSiegeTower) {
        let (x, z) = (tower.center.x_mm as f32, tower.center.y_mm as f32);
        let half = 1_250.0;
        let base = self.ground.at(x, z);
        let deck = base + WATCHTOWER_HEIGHT_MM - 1_100.0;
        for (corner, (sx, sz)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .into_iter()
            .enumerate()
        {
            let at = Vec3::new(x + sx * half, base - 500.0, z + sz * half);
            self.stake(at, WATCHTOWER_HEIGHT_MM + 900.0, 300.0, corner as u64 + 400);
        }
        self.push(
            DECK,
            0,
            placed(Vec3::new(x, deck, z), 0.0, Vec3::new(0.86, 1.0, 0.86)),
        );
        for (side, yaw) in [(-1.0, 0.0), (1.0, 0.0), (-1.0, FRAC_PI_2), (1.0, FRAC_PI_2)] {
            let away = if yaw == 0.0 {
                Vec3::Z * side * half
            } else {
                Vec3::X * side * half
            };
            for rail in 0..4 {
                let at = Vec3::new(x, deck + 180.0 + rail as f32 * 240.0, z) + away;
                self.push(BEAM, 0, placed(at, yaw, Vec3::new(0.95, 1.05, 0.7)));
            }
            // Braces below.
            for lean in [-0.62_f32, 0.62] {
                let at = Vec3::new(x, base + 2_300.0, z) + away;
                let turn = Quat::from_rotation_y(yaw) * Quat::from_rotation_z(lean);
                self.push(
                    BEAM,
                    0,
                    Mat4::from_scale_rotation_translation(
                        Vec3::new(1.12, 0.6, 0.7) * 1_000.0,
                        turn,
                        at,
                    ),
                );
            }
        }
    }

    /// The timbers over the gate, from pier to pier.
    fn lintel(&mut self, gate: RenderSiegeArea, palisade: bool) {
        let (x, z, span) = gate_middle(gate);
        let foot = gate_foot(self.ground, gate);
        let height = foot + GATE_HEIGHT_MM + 200.0;
        let long = (span + 1_400.0) / 2_900.0;
        let width = (gate.max_x_mm - gate.min_x_mm) as f32;
        for across in [-0.5, 0.0, 0.5] {
            let at = Vec3::new(x + across * (width - 300.0), height, z);
            self.push(BEAM, 0, placed(at, FRAC_PI_2, Vec3::new(long, 1.7, 1.5)));
        }
        if palisade {
            for side in [-1.0, 1.0] {
                let post = Vec3::new(x, foot - 500.0, z + side * (span / 2.0 + 250.0));
                self.stake(
                    post,
                    GATE_HEIGHT_MM + 1_500.0,
                    520.0,
                    900 + side as i64 as u64,
                );
            }
            return;
        }
        let planks = (span / 1_150.0).round().max(1.0) as usize;
        for plank in 0..planks {
            let along = z - span / 2.0 + (plank as f32 + 0.5) * span / planks as f32;
            self.push(
                BEAM,
                0,
                placed(
                    Vec3::new(x, height + 260.0, along),
                    0.0,
                    Vec3::new(width / 2_900.0, 0.5, span / planks as f32 / 195.0),
                ),
            );
            // A hoarding towards the besiegers.
            let tall = if plank % 2 == 0 { 7.0 } else { 6.2 };
            self.push(
                BEAM,
                0,
                placed(
                    Vec3::new(
                        gate.min_x_mm as f32 + 60.0,
                        height + 260.0 + tall * 100.0,
                        along,
                    ),
                    FRAC_PI_2,
                    Vec3::new(span / planks as f32 / 2_900.0 * 0.97, tall, 0.5),
                ),
            );
        }
    }

    /// What a destroyed gate leaves.
    fn wreck(&mut self, gate: RenderSiegeArea, palisade: bool) {
        let (x, z, span) = gate_middle(gate);
        for leaf in 0..3 {
            let seed = 60 + leaf as u64;
            let at_x = x + 600.0 + chance(seed, 1) * 2_600.0;
            let at_z = z + (leaf as f32 - 1.0) * span * 0.3;
            let lying = Quat::from_rotation_y(chance(seed, 2) * TAU)
                * Quat::from_rotation_x(-FRAC_PI_2 + 0.08);
            self.push(
                DOOR_BROKEN,
                0,
                Mat4::from_scale_rotation_translation(
                    Vec3::splat(1_100.0),
                    lying,
                    Vec3::new(at_x, self.ground.at(at_x, at_z) + 160.0, at_z),
                ),
            );
        }
        for chunk in 0..34 {
            let seed = 200 + chunk;
            let at_x = x + (chance(seed, 1) - 0.45) * 5_600.0;
            let at_z = z + (chance(seed, 2) - 0.5) * span * 1.05;
            let stone = !palisade && chance(seed, 3) < 0.4;
            let size = if stone { 110.0 } else { 130.0 } + 170.0 * chance(seed, 4);
            let shape = if stone {
                Vec3::splat(size)
            } else {
                Vec3::new(size * 2.6, size * 0.5, size * 0.55)
            };
            let turn = Quat::from_rotation_y(chance(seed, 5) * TAU)
                * Quat::from_rotation_z((chance(seed, 6) - 0.5) * 0.5);
            self.push(
                if stone { FRAGMENT } else { SPLINTER },
                chunk as usize,
                Mat4::from_scale_rotation_translation(
                    shape,
                    turn,
                    Vec3::new(at_x, self.ground.at(at_x, at_z) + size * 0.35, at_z),
                ),
            );
        }
    }

    /// Ladders side by side across a scaled stretch of wall. Core says where.
    fn ladders(&mut self, area: RenderSiegeArea, palisade: bool) {
        let Some(ladder) = self.catalog.variant(shapes::LADDER, 0) else {
            return;
        };
        let z = [area.min_y_mm as f32, area.max_y_mm as f32];
        let height = if palisade {
            PALISADE_HEIGHT_MM
        } else {
            WALL_HEIGHT_MM
        } + 1_100.0;
        for number in 0..3 {
            let z = z[0] + (z[1] - z[0]) * (number as f32 + 0.5) / 3.0;
            let foot = area.min_x_mm as f32 - height * 0.34 + 150.0;
            let size = Vec3::new(1.0, 1.0, 0.85) * height;
            self.out.push(
                ladder,
                ModelInstance::new(Mat4::from_scale_rotation_translation(
                    size,
                    Quat::from_rotation_y((chance(number + 5, 8) - 0.5) * 0.08),
                    Vec3::new(foot, self.ground.at(foot, z), z),
                ))
                .tinted([1.5, 1.4, 1.3]),
            );
        }
    }
}

fn gate_middle(gate: RenderSiegeArea) -> (f32, f32, f32) {
    (
        (gate.min_x_mm + gate.max_x_mm) as f32 / 2.0,
        (gate.min_y_mm + gate.max_y_mm) as f32 / 2.0,
        (gate.max_y_mm - gate.min_y_mm) as f32,
    )
}

fn gate_foot(ground: &Ground, gate: RenderSiegeArea) -> f32 {
    ground_range(
        ground,
        [gate.min_x_mm as f32, gate.max_x_mm as f32],
        [gate.min_y_mm as f32, gate.max_y_mm as f32],
    )[1]
}

/// The gate's two leaves, each of several planked panels, swung inwards by `open`.
pub(super) fn gate_leaves(
    siege: &RenderSiegeSnapshot,
    ground: &Ground,
    catalog: &Catalog,
    open: f32,
    out: &mut Batches,
) {
    if siege.gate_destroyed {
        return;
    }
    let (x, z, span) = gate_middle(siege.gate);
    let foot = gate_foot(ground, siege.gate);
    let strength = f32::from(siege.gate_integrity) / f32::from(SIEGE_GATE_MAX_INTEGRITY);
    let panels = (span / 2.0 / 1_600.0).round().max(1.0) as usize;
    let width = span / 2.0 / panels as f32;
    for side in [-1.0_f32, 1.0] {
        let hinge = Vec3::new(x, foot, z + side * span / 2.0);
        // Closed, a leaf reaches from its hinge to the middle; it swings towards the defenders.
        let swing = side * open * 1.45;
        for panel in 0..panels {
            let along = (panel as f32 + 0.5) * width;
            let to_middle = Quat::from_rotation_y(swing) * (Vec3::Z * -side * along);
            // The panels where the two leaves meet give way first.
            let reach = (panel + 1) as f32 / panels as f32;
            let name = if strength < BROKEN && reach > 0.6 {
                DOOR_BROKEN
            } else if strength < SPLIT && reach > 0.3 {
                DOOR_SPLIT
            } else {
                DOOR
            };
            let Some(piece) = catalog.variant(name, panel) else {
                continue;
            };
            let at = hinge + to_middle + Vec3::Y * GATE_HEIGHT_MM / 2.0;
            let place = Mat4::from_scale_rotation_translation(
                Vec3::new(width / 1_600.0, GATE_HEIGHT_MM / 3_300.0, 1.0) * 1_000.0,
                Quat::from_rotation_y(swing - FRAC_PI_2),
                at,
            );
            out.push(piece, ModelInstance::new(place));
        }
    }
    // The bar behind a closed gate.
    if open < 0.05
        && let Some(beam) = catalog.variant(BEAM, 0)
    {
        let at = Vec3::new(x + 180.0, foot + 1_700.0, z);
        out.push(
            beam,
            ModelInstance::new(placed(
                at,
                FRAC_PI_2,
                Vec3::new(span * 0.55 / 2_900.0, 1.4, 1.2),
            )),
        );
    }
}

/// The standard on an objective: undyed while nobody holds it, and raised in the arms of the side
/// that takes it, higher as core's progress grows.
pub(super) fn objective_standard(
    objective: &RenderSiegeCapture,
    ground: &Ground,
    catalog: &Catalog,
    heraldry: [u32; 2],
    out: &mut Batches,
) {
    let (x, z) = (objective.center.x_mm as f32, objective.center.y_mm as f32);
    let holder = objective.captured_by.or(objective.capturing_side);
    let share =
        f32::from(objective.progress) / f32::from(medieval_core::SIEGE_CAPTURE_MAX_PROGRESS);
    let height = match holder {
        Some(_) => 3_400.0 + 2_800.0 * share,
        None => 6_200.0,
    };
    banner(
        Vec3::new(x, ground.at(x, z), z),
        [height, 1.7],
        holder.map(|side| heraldry[side_index(side)]),
        catalog,
        out,
    );
}
