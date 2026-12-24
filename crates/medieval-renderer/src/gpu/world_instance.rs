//! World-space boxes: everything the battlefield shader draws as an instanced
//! cube, from river cells and siege walls to banners and shadows.

use bytemuck::{Pod, Zeroable};
use medieval_core::{
    BattlePoint, BattleSide, DeploymentZone, FlatBattlefield, SiegeEngineKind, TacticalTerrain,
    TacticalTerrainCell,
};

use super::material::{
    ATTACKER_OBJECTIVE_MATERIAL, ATTACKER_ZONE_MATERIAL, BANNER_MATERIAL_BASE,
    DEFENDER_OBJECTIVE_MATERIAL, DEFENDER_ZONE_MATERIAL, FORD_MATERIAL, LANDSCAPE_MATERIAL,
    NEUTRAL_OBJECTIVE_MATERIAL, ROAD_MATERIAL, SHADOW_MATERIAL, TIMBER_MATERIAL, TOWER_MATERIAL,
    WATER_MATERIAL, WOOD_MATERIAL,
};
use crate::{
    RenderSiegeArea, RenderSiegeCapture, RenderSiegeEngine, RenderSiegeTower, RenderUnitInstance,
    terrain::{
        TERRAIN_GRID_SIZE, terrain_cell_bounds_mm, terrain_cell_height_mm, terrain_height_mm,
    },
};

const SOLDIER_CENTER_Y_MM: f32 = 900.0;
const DEPLOYMENT_BOUNDARY_HALF_WIDTH_MM: f32 = 180.0;
const DEPLOYMENT_BOUNDARY_HEIGHT_MM: f32 = 40.0;
const RIVER_SURFACE_HEIGHT_MM: f32 = 30.0;
const CROSSING_SURFACE_HEIGHT_MM: f32 = 90.0;
/// Presentation-only road strip: a cart track a little narrower than a
/// third of a terrain cell, laid just above the cell top.
const ROAD_HALF_WIDTH_MM: f32 = 1_700.0;
const ROAD_SURFACE_HEIGHT_MM: f32 = 24.0;
/// Wooden stakes marking both ends of every legal ford.
pub(super) const FORD_MARKER_HALF_WIDTH_MM: f32 = 90.0;
const FORD_MARKER_HEIGHT_MM: f32 = 1_500.0;
pub(super) const FORD_MARKER_INSET_MM: f32 = 350.0;
pub(crate) const SIEGE_WALL_HEIGHT_MM: f32 = 3_600.0;
pub(super) const SIEGE_GATE_OPEN_HEIGHT_MM: f32 = 220.0;
pub(crate) const SIEGE_TOWER_HEIGHT_MM: f32 = 5_000.0;
const SIEGE_CAPTURE_BASE_HEIGHT_MM: f32 = 180.0;
const SIEGE_CAPTURE_PROGRESS_HEIGHT_SCALE: f32 = 2.0;
/// Presentation-only siege engine proportions and shot effect duration.
pub(crate) const SIEGE_ENGINE_BODY_HEIGHT_MM: f32 = 1_400.0;
pub(crate) const SIEGE_ENGINE_ARM_HEIGHT_MM: f32 = 4_200.0;
/// Engines sit this far behind (west of) their crew's position.
pub(crate) const SIEGE_ENGINE_CREW_OFFSET_MM: f32 = 2_400.0;
const SIEGE_ENGINE_SHOT_EFFECT_TICKS: u64 = 10;
/// Presentation-only unit standard proportions.
const BANNER_POLE_HEIGHT_MM: f32 = 4_600.0;
const BANNER_POLE_HALF_WIDTH_MM: f32 = 45.0;
const BANNER_FLAG_HALF_LENGTH_MM: f32 = 650.0;
const BANNER_FLAG_HALF_HEIGHT_MM: f32 = 450.0;
const BANNER_FLAG_HALF_THICKNESS_MM: f32 = 20.0;

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuWorldInstance {
    pub(crate) center_material: [f32; 4],
    pub(crate) half_extent_routed: [f32; 4],
    pub(crate) visual: [f32; 4],
}

impl GpuWorldInstance {
    pub(super) fn deployment_boundary_segment(
        terrain: TacticalTerrain,
        zone: DeploymentZone,
        battlefield: FlatBattlefield,
        cell_z: u32,
    ) -> Option<Self> {
        let (_, _, z0, z1) = terrain_cell_bounds_mm(battlefield, 0, cell_z)?;
        if z1 <= z0 {
            return None;
        }
        let boundary_x = match zone.side {
            BattleSide::Attacker => zone.max_x_mm,
            BattleSide::Defender => zone.min_x_mm,
        };
        let center_z = z0 + (z1 - z0) / 2;
        let terrain_y =
            terrain_height_mm(terrain, battlefield, BattlePoint::new(boundary_x, center_z)) as f32;
        let half_height = DEPLOYMENT_BOUNDARY_HEIGHT_MM / 2.0;
        Some(Self {
            center_material: [
                boundary_x as f32,
                terrain_y + half_height,
                (z0 as f32 + z1 as f32) / 2.0,
                match zone.side {
                    BattleSide::Attacker => ATTACKER_ZONE_MATERIAL,
                    BattleSide::Defender => DEFENDER_ZONE_MATERIAL,
                },
            ],
            half_extent_routed: [
                DEPLOYMENT_BOUNDARY_HALF_WIDTH_MM,
                half_height,
                (z1 - z0) as f32 / 2.0,
                0.0,
            ],
            visual: [0.0; 4],
        })
    }

    /// A shallow decorative continuation behind the bounded logical terrain,
    /// so the battlefield no longer appears as a floating tile in empty space.
    pub(super) fn landscape_apron(battlefield: FlatBattlefield) -> Self {
        Self {
            center_material: [
                battlefield.width_mm as f32 / 2.0,
                -300.0,
                battlefield.depth_mm as f32 / 2.0,
                LANDSCAPE_MATERIAL,
            ],
            half_extent_routed: [
                battlefield.width_mm as f32 * 0.62,
                100.0,
                battlefield.depth_mm as f32 * 0.62,
                0.0,
            ],
            visual: [0.0; 4],
        }
    }

    /// A unit standard: a pole at the unit anchor and a flag showing the
    /// side's heraldry, streaming back from the pole along the core facing.
    pub(super) fn unit_banner(unit: &RenderUnitInstance, heraldry_code: u32) -> [Self; 2] {
        let [x, _, z] = unit.interaction_anchor_mm();
        let ground = unit.terrain_elevation_mm;
        let (dx, dz) = unit.facing.map_or((1.0, 0.0), |facing| {
            let [x, y] = facing.direction();
            (x as f32, y as f32)
        });
        // World instances are axis aligned: the flag lies along the dominant
        // facing axis, trailing behind the pole.
        let along_x = dx.abs() >= dz.abs();
        let back = if along_x { -dx.signum() } else { -dz.signum() };
        let flag_center_offset = back * (BANNER_FLAG_HALF_LENGTH_MM + BANNER_POLE_HALF_WIDTH_MM);
        let flag_y = ground + BANNER_POLE_HEIGHT_MM - BANNER_FLAG_HALF_HEIGHT_MM - 60.0;
        let (flag_x, flag_z, half_x, half_z) = if along_x {
            (
                x + flag_center_offset,
                z,
                BANNER_FLAG_HALF_LENGTH_MM,
                BANNER_FLAG_HALF_THICKNESS_MM,
            )
        } else {
            (
                x,
                z + flag_center_offset,
                BANNER_FLAG_HALF_THICKNESS_MM,
                BANNER_FLAG_HALF_LENGTH_MM,
            )
        };
        [
            Self {
                center_material: [x, ground + BANNER_POLE_HEIGHT_MM / 2.0, z, WOOD_MATERIAL],
                half_extent_routed: [
                    BANNER_POLE_HALF_WIDTH_MM,
                    BANNER_POLE_HEIGHT_MM / 2.0,
                    BANNER_POLE_HALF_WIDTH_MM,
                    0.0,
                ],
                visual: [0.0; 4],
            },
            Self {
                center_material: [
                    flag_x,
                    flag_y,
                    flag_z,
                    BANNER_MATERIAL_BASE + heraldry_code as f32,
                ],
                half_extent_routed: [half_x, BANNER_FLAG_HALF_HEIGHT_MM, half_z, 0.0],
                visual: [0.0; 4],
            },
        ]
    }

    pub(super) fn soldier_shadow(center: [f32; 3]) -> Self {
        Self {
            center_material: [
                center[0] + 230.0,
                center[1] - SOLDIER_CENTER_Y_MM + 32.0,
                center[2] + 260.0,
                SHADOW_MATERIAL,
            ],
            half_extent_routed: [330.0, 15.0, 250.0, 0.0],
            visual: [0.0; 4],
        }
    }

    pub(super) fn river_cell(
        terrain: TacticalTerrain,
        cell: TacticalTerrainCell,
        battlefield: FlatBattlefield,
        crossing: bool,
    ) -> Option<Self> {
        let (x0, x1, z0, z1) = terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z)?;
        if x1 <= x0 || z1 <= z0 {
            return None;
        }
        let terrain_y =
            terrain_cell_height_mm(terrain, battlefield, cell.cell_x, cell.cell_z) as f32;
        let height = if crossing {
            CROSSING_SURFACE_HEIGHT_MM
        } else {
            RIVER_SURFACE_HEIGHT_MM
        };
        let half_height = height / 2.0;
        Some(Self {
            center_material: [
                (x0 as f32 + x1 as f32) / 2.0,
                terrain_y + half_height,
                (z0 as f32 + z1 as f32) / 2.0,
                if crossing {
                    FORD_MATERIAL
                } else {
                    WATER_MATERIAL
                },
            ],
            half_extent_routed: [
                (x1 - x0) as f32 / 2.0,
                half_height,
                (z1 - z0) as f32 / 2.0,
                0.0,
            ],
            visual: [0.0; 4],
        })
    }

    /// Stakes at the open ends of a legal ford, so the crossing span reads
    /// from any camera angle. The span itself is core crossing data.
    pub(super) fn ford_markers(
        terrain: TacticalTerrain,
        cell: TacticalTerrainCell,
        battlefield: FlatBattlefield,
        crossings: &[TacticalTerrainCell],
    ) -> Vec<Self> {
        let Some((x0, x1, z0, z1)) = terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z)
        else {
            return Vec::new();
        };
        let ground = terrain_cell_height_mm(terrain, battlefield, cell.cell_x, cell.cell_z) as f32;
        let crossing_at = |cell_z: Option<u32>| {
            cell_z.is_some_and(|cell_z| {
                crossings.contains(&TacticalTerrainCell {
                    cell_x: cell.cell_x,
                    cell_z,
                })
            })
        };
        let mut ends = Vec::with_capacity(2);
        if !crossing_at(cell.cell_z.checked_sub(1)) {
            ends.push(z0 as f32 + FORD_MARKER_INSET_MM);
        }
        if !crossing_at(cell.cell_z.checked_add(1)) {
            ends.push(z1 as f32 - FORD_MARKER_INSET_MM);
        }
        let half_height = FORD_MARKER_HEIGHT_MM / 2.0;
        ends.into_iter()
            .flat_map(|z| {
                [
                    x0 as f32 + FORD_MARKER_INSET_MM,
                    x1 as f32 - FORD_MARKER_INSET_MM,
                ]
                .map(|x| Self {
                    center_material: [x, ground + half_height, z, WOOD_MATERIAL],
                    half_extent_routed: [
                        FORD_MARKER_HALF_WIDTH_MM,
                        half_height,
                        FORD_MARKER_HALF_WIDTH_MM,
                        0.0,
                    ],
                    visual: [0.0; 4],
                })
            })
            .collect()
    }

    /// Presentation-only road strips for one core road cell: a bar toward
    /// each connected road neighbour, or a patch for an isolated cell. River
    /// cells are skipped; the ford surface already presents the crossing.
    pub(super) fn road_cell(
        terrain: TacticalTerrain,
        cell: TacticalTerrainCell,
        battlefield: FlatBattlefield,
        roads: &[TacticalTerrainCell],
    ) -> Vec<Self> {
        let Some((x0, x1, z0, z1)) = terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z)
        else {
            return Vec::new();
        };
        if x1 <= x0 || z1 <= z0 {
            return Vec::new();
        }
        let road_at = |cell_x: Option<u32>, cell_z: Option<u32>| match (cell_x, cell_z) {
            (Some(cell_x), Some(cell_z)) => roads.contains(&TacticalTerrainCell { cell_x, cell_z }),
            _ => false,
        };
        let last = TERRAIN_GRID_SIZE - 1;
        let west_road = road_at(cell.cell_x.checked_sub(1), Some(cell.cell_z));
        let east_road = road_at(cell.cell_x.checked_add(1), Some(cell.cell_z));
        let north_road = road_at(Some(cell.cell_x), cell.cell_z.checked_sub(1));
        let south_road = road_at(Some(cell.cell_x), cell.cell_z.checked_add(1));
        // A road that reaches the battlefield edge runs straight off it.
        let west = west_road || (cell.cell_x == 0 && east_road);
        let east = east_road || (cell.cell_x == last && west_road);
        let north = north_road || (cell.cell_z == 0 && south_road);
        let south = south_road || (cell.cell_z == last && north_road);
        let center_x = (x0 as f32 + x1 as f32) / 2.0;
        let center_z = (z0 as f32 + z1 as f32) / 2.0;
        let half_width = ROAD_HALF_WIDTH_MM
            .min((x1 - x0) as f32 / 2.0)
            .min((z1 - z0) as f32 / 2.0);
        let ground = terrain_cell_height_mm(terrain, battlefield, cell.cell_x, cell.cell_z) as f32;
        let bar = |min_x: f32, max_x: f32, min_z: f32, max_z: f32| Self {
            center_material: [
                (min_x + max_x) / 2.0,
                ground + ROAD_SURFACE_HEIGHT_MM / 2.0,
                (min_z + max_z) / 2.0,
                ROAD_MATERIAL,
            ],
            half_extent_routed: [
                (max_x - min_x) / 2.0,
                ROAD_SURFACE_HEIGHT_MM / 2.0,
                (max_z - min_z) / 2.0,
                0.0,
            ],
            visual: [0.0; 4],
        };
        let mut strips = Vec::with_capacity(2);
        if west || east {
            strips.push(bar(
                if west {
                    x0 as f32
                } else {
                    center_x - half_width
                },
                if east {
                    x1 as f32
                } else {
                    center_x + half_width
                },
                center_z - half_width,
                center_z + half_width,
            ));
        }
        if north || south {
            strips.push(bar(
                center_x - half_width,
                center_x + half_width,
                if north {
                    z0 as f32
                } else {
                    center_z - half_width
                },
                if south {
                    z1 as f32
                } else {
                    center_z + half_width
                },
            ));
        }
        if strips.is_empty() {
            strips.push(bar(
                center_x - half_width,
                center_x + half_width,
                center_z - half_width,
                center_z + half_width,
            ));
        }
        strips
    }

    pub(super) fn siege_area_segments(
        terrain: TacticalTerrain,
        area: RenderSiegeArea,
        battlefield: FlatBattlefield,
        height_mm: f32,
        material: f32,
    ) -> Vec<Self> {
        let half_height = height_mm / 2.0;
        let mut segments = Vec::new();

        for cell_z in 0..TERRAIN_GRID_SIZE {
            for cell_x in 0..TERRAIN_GRID_SIZE {
                let Some((cell_min_x, cell_max_x, cell_min_z, cell_max_z)) =
                    terrain_cell_bounds_mm(battlefield, cell_x, cell_z)
                else {
                    continue;
                };
                let min_x = area.min_x_mm.max(cell_min_x);
                let max_x = area.max_x_mm.min(cell_max_x);
                let min_z = area.min_y_mm.max(cell_min_z);
                let max_z = area.max_y_mm.min(cell_max_z);
                if max_x <= min_x || max_z <= min_z {
                    continue;
                }

                let terrain_y = terrain_cell_height_mm(terrain, battlefield, cell_x, cell_z) as f32;
                segments.push(Self {
                    center_material: [
                        (min_x as f32 + max_x as f32) / 2.0,
                        terrain_y + half_height,
                        (min_z as f32 + max_z as f32) / 2.0,
                        material,
                    ],
                    half_extent_routed: [
                        (max_x - min_x) as f32 / 2.0,
                        half_height,
                        (max_z - min_z) as f32 / 2.0,
                        0.0,
                    ],
                    visual: [0.0; 4],
                });
            }
        }

        segments
    }

    pub(super) fn siege_tower(
        terrain: TacticalTerrain,
        tower: RenderSiegeTower,
        battlefield: FlatBattlefield,
    ) -> Self {
        let terrain_y = terrain_height_mm(terrain, battlefield, tower.center) as f32;
        let half_height = SIEGE_TOWER_HEIGHT_MM / 2.0;
        Self {
            center_material: [
                tower.center.x_mm as f32,
                terrain_y + half_height,
                tower.center.y_mm as f32,
                TOWER_MATERIAL,
            ],
            half_extent_routed: [
                tower.radius_mm as f32,
                half_height,
                tower.radius_mm as f32,
                0.0,
            ],
            visual: [0.0; 4],
        }
    }

    pub(super) fn siege_capture(
        terrain: TacticalTerrain,
        capture: RenderSiegeCapture,
        battlefield: FlatBattlefield,
    ) -> Self {
        let terrain_y = terrain_height_mm(terrain, battlefield, capture.center) as f32;
        let height = SIEGE_CAPTURE_BASE_HEIGHT_MM
            + f32::from(capture.progress) * SIEGE_CAPTURE_PROGRESS_HEIGHT_SCALE;
        let half_height = height / 2.0;
        let half_width = (capture.radius_mm as f32 * 0.16).clamp(240.0, 900.0);
        let side = capture.captured_by.or(capture.capturing_side);
        let material = match side {
            None => NEUTRAL_OBJECTIVE_MATERIAL,
            Some(BattleSide::Attacker) => ATTACKER_OBJECTIVE_MATERIAL,
            Some(BattleSide::Defender) => DEFENDER_OBJECTIVE_MATERIAL,
        };
        Self {
            center_material: [
                capture.center.x_mm as f32,
                terrain_y + half_height,
                capture.center.y_mm as f32,
                material,
            ],
            half_extent_routed: [half_width, half_height, half_width, 0.0],
            visual: [0.0; 4],
        }
    }
}

impl GpuWorldInstance {
    pub(super) fn siege_engine(
        terrain: TacticalTerrain,
        engine: RenderSiegeEngine,
        battlefield: FlatBattlefield,
        tick: u64,
    ) -> Vec<Self> {
        let terrain_y = terrain_height_mm(terrain, battlefield, engine.position) as f32;
        // Engines sit just behind the crew's soldier centers toward the west.
        let x = engine.position.x_mm as f32 - SIEGE_ENGINE_CREW_OFFSET_MM;
        let z = engine.position.y_mm as f32;
        let (half_length, half_width) = match engine.kind {
            SiegeEngineKind::BatteringRam => (1_800.0, 700.0),
            SiegeEngineKind::Catapult => (1_200.0, 1_000.0),
        };
        let body_half_height = SIEGE_ENGINE_BODY_HEIGHT_MM / 2.0;
        let mut parts = vec![Self {
            center_material: [x, terrain_y + body_half_height, z, TIMBER_MATERIAL],
            half_extent_routed: [half_length, body_half_height, half_width, 0.0],
            visual: [0.0; 4],
        }];
        if engine.kind == SiegeEngineKind::Catapult {
            let fired_recently = engine
                .last_shot_tick
                .is_some_and(|shot| tick.saturating_sub(shot) < SIEGE_ENGINE_SHOT_EFFECT_TICKS);
            let arm_height = if fired_recently {
                SIEGE_ENGINE_ARM_HEIGHT_MM
            } else {
                SIEGE_ENGINE_ARM_HEIGHT_MM / 2.0
            };
            parts.push(Self {
                center_material: [
                    x,
                    terrain_y + SIEGE_ENGINE_BODY_HEIGHT_MM + arm_height / 2.0,
                    z,
                    TOWER_MATERIAL,
                ],
                half_extent_routed: [160.0, arm_height / 2.0, 160.0, 0.0],
                visual: [0.0; 4],
            });
        }
        parts
    }
}

pub(super) fn create_world_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Medieval 3D tactical world instances"),
        size: (capacity.max(1) * std::mem::size_of::<GpuWorldInstance>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
