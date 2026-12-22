use medieval_core::{BattlePoint, FlatBattlefield, TACTICAL_TERRAIN_GRID_SIZE, TacticalTerrain};

pub(crate) const TERRAIN_GRID_SIZE: u32 = TACTICAL_TERRAIN_GRID_SIZE;
#[cfg(test)]
pub(crate) const TERRAIN_BASE_DEPTH_MM: f32 = 200.0;

#[must_use]
pub(crate) fn terrain_height_mm(
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    point: BattlePoint,
) -> u32 {
    terrain.height_mm(battlefield, point)
}

#[must_use]
pub(crate) fn terrain_cell_height_mm(
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    cell_x: u32,
    cell_z: u32,
) -> u32 {
    terrain.cell_height_mm(battlefield, cell_x, cell_z)
}

#[must_use]
pub(crate) fn terrain_cell_bounds_mm(
    battlefield: FlatBattlefield,
    cell_x: u32,
    cell_z: u32,
) -> Option<(u32, u32, u32, u32)> {
    TacticalTerrain::battlefield_foundation().cell_bounds_mm(battlefield, cell_x, cell_z)
}

/// Core cell heights and bounds of one battlefield, looked up once per
/// snapshot, for the many ground samples every soldier needs each frame.
/// [`Self::at`] equals [`terrain_height_mm`] at the nearest millimetre.
pub(crate) struct GroundHeights {
    /// Smallest world coordinate that rounds into cells `1..` on each axis.
    starts_x: [f64; TERRAIN_GRID_SIZE as usize - 1],
    starts_z: [f64; TERRAIN_GRID_SIZE as usize - 1],
    /// Heights by cell z, then cell x.
    heights: [[f32; TERRAIN_GRID_SIZE as usize]; TERRAIN_GRID_SIZE as usize],
}

impl GroundHeights {
    #[must_use]
    pub(crate) fn new(terrain: TacticalTerrain, battlefield: FlatBattlefield) -> Self {
        // Rounding is half away from zero, so a cell starts half a unit early.
        let start = |bound: u32| f64::from(bound) - 0.5;
        let bounds = |cell_x, cell_z| {
            terrain_cell_bounds_mm(battlefield, cell_x, cell_z).unwrap_or_default()
        };
        Self {
            starts_x: std::array::from_fn(|index| start(bounds(index as u32 + 1, 0).0)),
            starts_z: std::array::from_fn(|index| start(bounds(0, index as u32 + 1).2)),
            heights: std::array::from_fn(|cell_z| {
                std::array::from_fn(|cell_x| {
                    terrain_cell_height_mm(terrain, battlefield, cell_x as u32, cell_z as u32)
                        as f32
                })
            }),
        }
    }

    /// Ground height under a world point; points past an edge use the edge.
    #[must_use]
    pub(crate) fn at(&self, x: f32, z: f32) -> f32 {
        self.heights[Self::cell(&self.starts_z, z)][Self::cell(&self.starts_x, x)]
    }

    /// The one height every point within `reach` of `x` and of `z` has, or
    /// `None` when that square touches more than one cell.
    #[must_use]
    pub(crate) fn level_around(&self, x: f32, z: f32, reach: f32) -> Option<f32> {
        let single = |starts, coordinate: f32| {
            let cell = Self::cell(starts, coordinate - reach);
            (cell == Self::cell(starts, coordinate + reach)).then_some(cell)
        };
        Some(self.heights[single(&self.starts_z, z)?][single(&self.starts_x, x)?])
    }

    fn cell(starts: &[f64; TERRAIN_GRID_SIZE as usize - 1], coordinate: f32) -> usize {
        let coordinate = f64::from(coordinate.max(0.0));
        starts
            .iter()
            .map(|start| usize::from(coordinate >= *start))
            .sum()
    }
}

#[cfg(test)]
#[must_use]
pub(crate) fn terrain_cell_world_bounds(
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    cell_x: u32,
    cell_z: u32,
) -> Option<([f32; 3], [f32; 3])> {
    let (x0, x1, z0, z1) = terrain_cell_bounds_mm(battlefield, cell_x, cell_z)?;
    if x1 <= x0 || z1 <= z0 {
        return None;
    }
    Some((
        [x0 as f32, -TERRAIN_BASE_DEPTH_MM, z0 as f32],
        [
            x1 as f32,
            terrain_cell_height_mm(terrain, battlefield, cell_x, cell_z) as f32,
            z1 as f32,
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_adapter_matches_the_core_terrain_contract() {
        let battlefield = FlatBattlefield::new(100_003, 80_005);
        let point = BattlePoint::new(12_500, 40_002);
        let core = TacticalTerrain::battlefield_foundation();
        assert_eq!(
            terrain_height_mm(core, battlefield, point),
            core.height_mm(battlefield, point)
        );
        assert_eq!(
            terrain_cell_bounds_mm(battlefield, 1, 4),
            core.cell_bounds_mm(battlefield, 1, 4)
        );
        assert_eq!(
            terrain_cell_height_mm(core, battlefield, 1, 4),
            core.cell_height_mm(battlefield, 1, 4)
        );
    }

    #[test]
    fn ground_heights_match_core_heights_at_every_rounded_point() {
        for battlefield in [
            FlatBattlefield::new(100_003, 80_005),
            FlatBattlefield::new(120_000, 80_000),
            FlatBattlefield::new(5, 11),
            FlatBattlefield::new(0, 80_000),
        ] {
            let (width, depth) = (battlefield.width_mm as f32, battlefield.depth_mm as f32);
            for location in medieval_core::BattlefieldLocation::ALL {
                let terrain = TacticalTerrain::for_location(location);
                let ground = GroundHeights::new(terrain, battlefield);
                for cell in 0..=TERRAIN_GRID_SIZE {
                    // Around every cell boundary, including both field edges.
                    let share = cell as f32 / TERRAIN_GRID_SIZE as f32;
                    for offset in [-900.0, -1.0, -0.75, -0.5, -0.25, 0.0, 0.25, 0.5, 1.0, 900.0] {
                        let (x, z) = (width * share + offset, depth * share + offset);
                        for (x, z) in [(x, z), (x, depth * 0.55), (width * 0.55, z)] {
                            let point = BattlePoint::new(
                                x.round().clamp(0.0, width) as u32,
                                z.round().clamp(0.0, depth) as u32,
                            );
                            assert_eq!(
                                ground.at(x, z),
                                terrain_height_mm(terrain, battlefield, point) as f32,
                                "{location:?} {battlefield:?} at {x}, {z}"
                            );
                            if let Some(level) = ground.level_around(x, z, 600.0) {
                                for (dx, dz) in [(-600.0, 600.0), (600.0, -600.0), (0.0, 0.0)] {
                                    assert_eq!(ground.at(x + dx, z + dz), level);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn world_bounds_match_the_rendered_cell_volume() {
        let battlefield = FlatBattlefield::new(100_000, 80_000);
        let terrain = TacticalTerrain::battlefield_foundation();
        let (minimum, maximum) = terrain_cell_world_bounds(terrain, battlefield, 4, 4).unwrap();
        assert_eq!(minimum, [50_000.0, -TERRAIN_BASE_DEPTH_MM, 40_000.0]);
        assert_eq!(maximum[0], 62_500.0);
        assert_eq!(maximum[2], 50_000.0);
        assert_eq!(
            maximum[1],
            terrain_cell_height_mm(terrain, battlefield, 4, 4) as f32
        );
    }
}
