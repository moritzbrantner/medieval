//! The drawn land: the battlefield's surface, the country around it, and the river's water.

use bytemuck::{Pod, Zeroable};
use medieval_core::{FlatBattlefield, TacticalGroundCover, TacticalTerrain};

use crate::terrain::{Ground, terrain_cell_bounds_mm};

/// Squares along each side of the battlefield.
const FIELD_SQUARES: usize = 100;
/// Rings of squares around it, each wider than the one before.
const RINGS: usize = 13;
/// How far the country reaches, as a share of the battlefield's longer side.
const COUNTRY_REACH: f32 = 11.0;
/// Texels along each side of the cover map.
pub(crate) const COVER_SIZE: usize = 512;
/// Half the width of the trodden road, and where its wheels run.
const ROAD_HALF_WIDTH_MM: f32 = 1_700.0;
const RUT_MM: f32 = 780.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct WaterVertex {
    pub position: [f32; 3],
    /// Depth of the water, in millimetres.
    pub depth: f32,
}

/// The land as one grid that lies on [`Ground`] and runs on beyond the battlefield, and the
/// river's surface.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainMesh {
    pub vertices: Vec<TerrainVertex>,
    pub indices: Vec<u32>,
    pub water: Vec<WaterVertex>,
    pub water_indices: Vec<u32>,
}

/// Height of the land outside the battlefield: its edge runs out into rolling hills.
pub(crate) fn surroundings_height(ground: &Ground, x: f32, z: f32) -> f32 {
    let [width, depth] = ground.span();
    let edge = ground.at(x.clamp(0.0, width), z.clamp(0.0, depth));
    let away = (x - x.clamp(0.0, width)).hypot(z - z.clamp(0.0, depth));
    if away <= 0.0 {
        return edge;
    }
    let share = (away / 90_000.0).min(1.0);
    let share = share * share * (3.0 - 2.0 * share);
    let hills = 4_200.0 * ((x * 0.000_019 + 0.6).sin() + (z * 0.000_023 + 2.1).cos())
        + 1_500.0 * (x * 0.000_061 + z * 0.000_047).sin();
    let far = (away / 400_000.0).min(1.0);
    let land = edge + (hills + 3_000.0 - edge) * share + far * far * 26_000.0;
    // The river keeps its valley on its way in and out of the battlefield.
    let aside = ground.river_aside(x);
    let open = (aside / 60_000.0).min(1.0);
    edge + (land - edge) * open * open * (3.0 - 2.0 * open)
}

fn axis(span: f32, reach: f32) -> Vec<f32> {
    let outward = |ring: usize| reach * (ring as f32 / RINGS as f32).powf(2.4) + ring as f32;
    (1..=RINGS)
        .rev()
        .map(|ring| -outward(ring))
        .chain((0..=FIELD_SQUARES).map(|square| span * square as f32 / FIELD_SQUARES as f32))
        .chain((1..=RINGS).map(|ring| span + outward(ring)))
        .collect()
}

fn grid(columns: usize, rows: usize) -> Vec<u32> {
    let mut indices = Vec::with_capacity((columns - 1) * (rows - 1) * 6);
    for row in 0..rows as u32 - 1 {
        for column in 0..columns as u32 - 1 {
            let first = row * columns as u32 + column;
            let below = first + columns as u32;
            indices.extend([first, below, below + 1, first, below + 1, first + 1]);
        }
    }
    indices
}

impl TerrainMesh {
    #[must_use]
    pub fn prepare(terrain: TacticalTerrain, field: FlatBattlefield) -> Self {
        let ground = &Ground::new(terrain, field);
        let [width, depth] = ground.span();
        let reach = COUNTRY_REACH * width.max(depth);
        let (xs, zs) = (axis(width, reach), axis(depth, reach));
        let height = &|x: f32, z: f32| surroundings_height(ground, x, z);
        let vertices = zs
            .iter()
            .flat_map(|&z| {
                xs.iter().map(move |&x| {
                    let inside = (0.0..=width).contains(&x) && (0.0..=depth).contains(&z);
                    let normal = if inside {
                        ground.normal(x, z)
                    } else {
                        let step = 1_500.0;
                        let dx = height(x + step, z) - height(x - step, z);
                        let dz = height(x, z + step) - height(x, z - step);
                        let long = (dx * dx + dz * dz + 4.0 * step * step).sqrt();
                        [-dx / long, 2.0 * step / long, -dz / long]
                    };
                    TerrainVertex {
                        position: [x, height(x, z), z],
                        normal,
                    }
                })
            })
            .collect();
        let (water, water_indices) = water(terrain, field, ground);
        Self {
            vertices,
            indices: grid(xs.len(), zs.len()),
            water,
            water_indices,
        }
    }
}

/// The river's surface over its cells, running on past the battlefield's edges.
fn water(
    terrain: TacticalTerrain,
    field: FlatBattlefield,
    ground: &Ground,
) -> (Vec<WaterVertex>, Vec<u32>) {
    const ACROSS: usize = 12;
    const ALONG: usize = 128;
    /// The water beyond the battlefield, on either side, as a share of its depth.
    const BEYOND: f32 = 4.0;
    let mut columns: Vec<u32> = terrain
        .river_cells()
        .iter()
        .map(|cell| cell.cell_x)
        .collect();
    columns.sort_unstable();
    columns.dedup();
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for column in columns {
        let Some((x0, x1, _, _)) = terrain_cell_bounds_mm(field, column, 0) else {
            continue;
        };
        let depth = ground.span()[1];
        let first = vertices.len() as u32;
        for row in 0..=ALONG {
            // Close rows on the battlefield, a few long ones beyond it.
            let share = row as f32 / ALONG as f32 * 1.125 - 0.0625;
            let on_field = share.clamp(0.0, 1.0);
            let z = depth * (on_field + (share - on_field) / 0.0625 * BEYOND);
            for step in 0..=ACROSS {
                let x = x0 as f32 + (x1 - x0) as f32 * step as f32 / ACROSS as f32;
                // Just inside the cell, so its own river is asked for.
                let margin = (x1 - x0) as f32 * 0.000_1;
                let inside = x.clamp(x0 as f32 + margin, x1 as f32 - margin);
                let surface = ground.water(inside, z);
                vertices.push(WaterVertex {
                    position: [x, surface, z],
                    depth: surface - ground.at(inside, z.clamp(0.0, depth)),
                });
            }
        }
        indices.extend(
            grid(ACROSS + 1, ALONG + 1)
                .into_iter()
                .map(|index| first + index),
        );
    }
    (vertices, indices)
}

/// What covers the battlefield, as RGBA texels over it: the road, forest floor, the river's bed,
/// and the ruts of the road.
pub(crate) fn cover_map(terrain: TacticalTerrain, field: FlatBattlefield) -> Vec<u8> {
    let ground = Ground::new(terrain, field);
    let [width, depth] = ground.span();
    let roads = road_lines(terrain, field);
    let mut texels = Vec::with_capacity(COVER_SIZE * COVER_SIZE * 4);
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let forest = |x: f32, z: f32| {
        let share = |x: f32, z: f32| {
            let cell = |value: f32, span: f32| (value / span.max(1.0) * 8.0).clamp(0.0, 7.0) as u32;
            terrain.cell_ground_cover(cell(x, width), cell(z, depth)) == TacticalGroundCover::Forest
        };
        // The wood's edge frays over a couple of metres.
        let reach = 1_600.0;
        [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (0.0, 0.0)]
            .into_iter()
            .filter(|(dx, dz)| share(x + dx * reach, z + dz * reach))
            .count() as f32
            / 5.0
    };
    for row in 0..COVER_SIZE {
        for column in 0..COVER_SIZE {
            let x = (column as f32 + 0.5) / COVER_SIZE as f32 * width;
            let z = (row as f32 + 0.5) / COVER_SIZE as f32 * depth;
            // The track wanders a little within its cells.
            let wander = 420.0 * (x * 0.000_31).sin() + 260.0 * (x * 0.000_83 + 1.0).sin();
            let away = roads
                .iter()
                .map(|line| line.distance(x, z + wander))
                .fold(f32::INFINITY, f32::min);
            let road = 1.0 - (away - ROAD_HALF_WIDTH_MM * 0.7) / (ROAD_HALF_WIDTH_MM * 0.6);
            let rut = 1.0 - ((away - RUT_MM).abs() - 90.0) / 170.0;
            let river = ground.river_at(x, z).map_or(0.0, |(_, share)| share);
            texels.extend([
                byte(road * (1.0 - river)),
                byte(forest(x, z)),
                byte(river * 1.6),
                byte(rut),
            ]);
        }
    }
    texels
}

struct Line {
    from: [f32; 2],
    to: [f32; 2],
}

impl Line {
    fn distance(&self, x: f32, z: f32) -> f32 {
        let along = [self.to[0] - self.from[0], self.to[1] - self.from[1]];
        let long = along[0] * along[0] + along[1] * along[1];
        let share = if long > 0.0 {
            (((x - self.from[0]) * along[0] + (z - self.from[1]) * along[1]) / long).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (x - self.from[0] - along[0] * share).hypot(z - self.from[1] - along[1] * share)
    }
}

/// The middle of every road cell joined to its neighbours', and to the edge of the battlefield
/// where the road leaves it.
fn road_lines(terrain: TacticalTerrain, field: FlatBattlefield) -> Vec<Line> {
    let cells = terrain.road_cells();
    let middle = |cell_x: u32, cell_z: u32| {
        terrain_cell_bounds_mm(field, cell_x, cell_z)
            .map(|(x0, x1, z0, z1)| [(x0 + x1) as f32 / 2.0, (z0 + z1) as f32 / 2.0])
    };
    let road = |cell_x: u32, cell_z: u32| {
        cells
            .iter()
            .any(|cell| cell.cell_x == cell_x && cell.cell_z == cell_z)
    };
    let mut lines = Vec::new();
    for cell in cells {
        let (x, z) = (cell.cell_x, cell.cell_z);
        let Some(from) = middle(x, z) else { continue };
        for (next_x, next_z) in [(x + 1, z), (x, z + 1)] {
            if road(next_x, next_z)
                && let Some(to) = middle(next_x, next_z)
            {
                lines.push(Line { from, to });
            }
        }
        let last = crate::terrain::TERRAIN_GRID_SIZE - 1;
        if x == 0 || x == last {
            let edge = if x == 0 { 0.0 } else { field.width_mm as f32 };
            lines.push(Line {
                from,
                to: [edge, from[1]],
            });
        }
        lines.push(Line { from, to: from });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use medieval_core::BattlefieldLocation;

    #[test]
    fn the_cover_map_follows_core_cells() {
        let field = FlatBattlefield::new(100_000, 100_000);
        for location in BattlefieldLocation::ALL {
            let terrain = TacticalTerrain::for_location(location);
            let map = cover_map(terrain, field);
            let texel = |cell: &medieval_core::TacticalTerrainCell| {
                let at = |cell: u32| ((cell as f32 + 0.5) / 8.0 * COVER_SIZE as f32) as usize;
                &map[(at(cell.cell_z) * COVER_SIZE + at(cell.cell_x)) * 4..][..4]
            };
            for cell in terrain.forest_cells() {
                assert!(texel(cell)[1] > 200, "{location:?}: {cell:?}");
            }
            for cell in terrain.river_cells() {
                assert_eq!(texel(cell)[2], 255);
            }
            for cell in terrain.road_cells() {
                if !terrain.river_cells().contains(cell) {
                    assert!(texel(cell)[0] > 200, "{location:?}: {cell:?}");
                }
            }
        }
    }
}
