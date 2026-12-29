use medieval_core::{BattlePoint, FlatBattlefield, TACTICAL_TERRAIN_GRID_SIZE, TacticalTerrain};

pub(crate) const TERRAIN_GRID_SIZE: u32 = TACTICAL_TERRAIN_GRID_SIZE;

#[must_use]
pub(crate) fn terrain_cell_bounds_mm(
    battlefield: FlatBattlefield,
    cell_x: u32,
    cell_z: u32,
) -> Option<(u32, u32, u32, u32)> {
    TacticalTerrain::battlefield_foundation().cell_bounds_mm(battlefield, cell_x, cell_z)
}

/// How far a cell's own height reaches from its middle, as a share of the cell: the slope to the
/// next cell lies between the two reaches.
const PLATEAU: f32 = 0.22;
/// How much of a river cell each bank takes.
const BANK: f32 = 0.24;
/// The river's surface below its banks, and its bed below the surface.
const WATER_BELOW_BANK_MM: f32 = 380.0;
const CHANNEL_DEPTH_MM: f32 = 1_300.0;
const FORD_DEPTH_MM: f32 = 130.0;

const GRID: usize = TERRAIN_GRID_SIZE as usize;

/// The ground the player sees: the one surface that soldiers stand on, picking hits and the
/// terrain mesh draws.
///
/// Core gives every cell one height. Here that height holds around the cell's middle and eases
/// into the neighbour's across their border, so a battlefield has slopes instead of steps, and
/// rivers get a bed and banks. Rules keep asking [`TacticalTerrain`]; this only presents it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ground {
    span: [f32; 2],
    /// By cell z, then cell x.
    heights: [[f32; GRID]; GRID],
    /// Depth of the river bed below the water in river cells, zero elsewhere.
    river: [[f32; GRID]; GRID],
}

/// Two neighbouring cells along an axis and the share of the second at a point.
#[derive(Clone, Copy)]
struct Between {
    first: usize,
    second: usize,
    share: f32,
}

fn ease(share: f32) -> f32 {
    let share = share.clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

impl Ground {
    #[must_use]
    pub(crate) fn new(terrain: TacticalTerrain, battlefield: FlatBattlefield) -> Self {
        let cells = |of: &dyn Fn(u32, u32) -> f32| {
            std::array::from_fn(|z| std::array::from_fn(|x| of(x as u32, z as u32)))
        };
        let holds = |cells: &[medieval_core::TacticalTerrainCell], x, z| {
            cells
                .iter()
                .any(|cell| cell.cell_x == x && cell.cell_z == z)
        };
        Self {
            span: [battlefield.width_mm as f32, battlefield.depth_mm as f32],
            heights: cells(&|x, z| terrain.cell_height_mm(battlefield, x, z) as f32),
            river: cells(&|x, z| {
                if holds(terrain.river_crossing_cells(), x, z) {
                    FORD_DEPTH_MM
                } else if holds(terrain.river_cells(), x, z) {
                    CHANNEL_DEPTH_MM
                } else {
                    0.0
                }
            }),
        }
    }

    /// Width and depth of the battlefield.
    #[must_use]
    pub(crate) const fn span(&self) -> [f32; 2] {
        self.span
    }

    /// Ground height under a world point; points past an edge use the edge.
    #[must_use]
    pub(crate) fn at(&self, x: f32, z: f32) -> f32 {
        let bank = self.bank(x, z);
        match self.river_at(x, z) {
            Some((depth, share)) => bank + (self.water(x, z) - depth - bank) * share,
            None => bank,
        }
    }

    /// No ground is higher.
    #[must_use]
    pub(crate) fn highest(&self) -> f32 {
        self.heights
            .iter()
            .flatten()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// The river's surface near a point of the river.
    #[must_use]
    pub(crate) fn water(&self, x: f32, z: f32) -> f32 {
        let [width, _] = self.span;
        let cell = width / GRID as f32;
        let west = (x / cell).floor().clamp(0.0, GRID as f32 - 1.0) * cell;
        [west, west + cell / 2.0, west + cell]
            .map(|x| self.bank(x, z))
            .into_iter()
            .fold(f32::INFINITY, f32::min)
            - WATER_BELOW_BANK_MM
    }

    /// The bed's depth at a point of a river cell and how far the banks have given way to it.
    #[must_use]
    pub(crate) fn river_at(&self, x: f32, z: f32) -> Option<(f32, f32)> {
        let [width, _] = self.span;
        if width <= 0.0 {
            return None;
        }
        let across = (x / width * GRID as f32).clamp(0.0, GRID as f32 - 0.000_1);
        let cell_x = across as usize;
        let along = self.between(1, z);
        let depths = [
            self.river[along.first][cell_x],
            self.river[along.second][cell_x],
        ];
        let depth = depths[0] + (depths[1] - depths[0]) * along.share;
        if depth <= 0.0 {
            return None;
        }
        let from_edge = (across - cell_x as f32).min(1.0 - (across - cell_x as f32));
        Some((depth, ease(from_edge / BANK)))
    }

    /// How far a point lies to the side of the river, wherever along it; endless without one.
    #[must_use]
    pub(crate) fn river_aside(&self, x: f32) -> f32 {
        let cell = self.span[0] / GRID as f32;
        (0..GRID)
            .filter(|column| self.river.iter().any(|row| row[*column] > 0.0))
            .map(|column| {
                let west = column as f32 * cell;
                (west - x).max(x - west - cell).max(0.0)
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// Upward unit normal of the surface.
    #[must_use]
    pub(crate) fn normal(&self, x: f32, z: f32) -> [f32; 3] {
        const STEP: f32 = 200.0;
        let dx = (self.at(x + STEP, z) - self.at(x - STEP, z)) / (2.0 * STEP);
        let dz = (self.at(x, z + STEP) - self.at(x, z - STEP)) / (2.0 * STEP);
        let length = (dx * dx + dz * dz + 1.0).sqrt();
        [-dx / length, 1.0 / length, -dz / length]
    }

    /// The core heights without river beds.
    fn bank(&self, x: f32, z: f32) -> f32 {
        let (x, z) = (self.between(0, x), self.between(1, z));
        let row = |cell_z: usize| {
            let row = &self.heights[cell_z];
            row[x.first] + (row[x.second] - row[x.first]) * x.share
        };
        let first = row(z.first);
        first + (row(z.second) - first) * z.share
    }

    fn between(&self, axis: usize, coordinate: f32) -> Between {
        let span = self.span[axis];
        if span <= 0.0 {
            return Between {
                first: 0,
                second: 0,
                share: 0.0,
            };
        }
        let last = GRID as f32 - 1.0;
        let middle = (coordinate / span * GRID as f32 - 0.5).clamp(0.0, last);
        let first = middle.floor().min(last - 1.0);
        Between {
            first: first as usize,
            second: first as usize + 1,
            share: ease((middle - first - PLATEAU) / (1.0 - 2.0 * PLATEAU)),
        }
    }
}

/// [`Ground::at`] for one look-up.
#[must_use]
pub(crate) fn ground_height_mm(
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    point: BattlePoint,
) -> f32 {
    Ground::new(terrain, battlefield).at(point.x_mm as f32, point.y_mm as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use medieval_core::BattlefieldLocation;

    #[test]
    fn the_middle_of_every_cell_has_its_core_height() {
        for battlefield in [
            FlatBattlefield::new(100_003, 80_005),
            FlatBattlefield::new(120_000, 80_000),
        ] {
            for location in BattlefieldLocation::ALL {
                let terrain = TacticalTerrain::for_location(location);
                let ground = Ground::new(terrain, battlefield);
                for cell_x in 0..TERRAIN_GRID_SIZE {
                    for cell_z in 0..TERRAIN_GRID_SIZE {
                        let (x0, x1, z0, z1) =
                            terrain_cell_bounds_mm(battlefield, cell_x, cell_z).unwrap();
                        let (x, z) = ((x0 + x1) / 2, (z0 + z1) / 2);
                        let core = terrain.height_mm(battlefield, BattlePoint::new(x, z)) as f32;
                        assert_eq!(ground.bank(x as f32, z as f32), core, "{location:?}");
                        let river = terrain
                            .river_cells()
                            .iter()
                            .any(|cell| cell.cell_x == cell_x && cell.cell_z == cell_z);
                        let seen = ground.at(x as f32, z as f32);
                        if river {
                            assert!(seen < core && seen < ground.water(x as f32, z as f32));
                        } else {
                            assert_eq!(seen, core);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_ground_has_no_steps() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        for location in BattlefieldLocation::ALL {
            let ground = Ground::new(TacticalTerrain::for_location(location), battlefield);
            for at in 0..2_000 {
                let along = at as f32 * 50.0;
                for across in [3_000.0, 41_000.0, 43_750.0, 50_000.0, 97_000.0] {
                    let step = (ground.at(along + 50.0, across) - ground.at(along, across)).abs();
                    assert!(step < 60.0, "{location:?}: {step} mm at {along}, {across}");
                    let step = (ground.at(across, along + 50.0) - ground.at(across, along)).abs();
                    assert!(step < 60.0, "{location:?}: {step} mm at {across}, {along}");
                }
            }
        }
    }

    #[test]
    fn a_ford_can_be_waded_and_the_channel_cannot() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let terrain = TacticalTerrain::for_location(BattlefieldLocation::RiverFord);
        let ground = Ground::new(terrain, battlefield);
        let depth = |cell: &medieval_core::TacticalTerrainCell| {
            let (x0, x1, z0, z1) =
                terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z).unwrap();
            let (x, z) = ((x0 + x1) as f32 / 2.0, (z0 + z1) as f32 / 2.0);
            ground.water(x, z) - ground.at(x, z)
        };
        for cell in terrain.river_cells() {
            if terrain.river_crossing_cells().contains(cell) {
                assert!(depth(cell) < 300.0);
            } else {
                assert!(depth(cell) > 1_000.0);
            }
        }
    }
}
