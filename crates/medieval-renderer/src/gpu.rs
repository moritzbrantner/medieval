use std::cell::{Cell, RefCell};

use bytemuck::{Pod, Zeroable};
use medieval_core::{
    BattlePoint, BattleSide, DeploymentZone, FlatBattlefield, SiegeEngineKind, TacticalTerrain,
    TacticalTerrainCell, UnitKind,
};
use wgpu::util::DeviceExt;

use crate::{
    AtmospherePackage, AtmosphereProfile, BattleRenderSnapshot, Camera3d, RenderSiegeArea,
    RenderSiegeCapture, RenderSiegeEngine, RenderSiegeTower, RenderUnitInstance, TerrainMesh,
    TerrainVertex, VegetationLayer, VegetationStats,
    character_assets::{CavalryPackage, CharacterAssetPack, CharacterMeshAsset, CharacterVertex},
    heraldry::{HeraldryPackage, side_index},
    soldier_motion::{
        AnimationState, POSE_PALETTE_BLOCKS, PosePaletteUniform, SoldierPresentation, SoldierRig,
        UnitFooting, combat_stance, engagement_approach, fallen_soldiers, present_soldier,
        soldier_animation, unit_animation,
    },
    terrain::{
        GroundHeights, TERRAIN_GRID_SIZE, terrain_cell_bounds_mm, terrain_cell_height_mm,
        terrain_height_mm,
    },
    vegetation::DEFAULT_VIEWPORT_ASPECT,
    vfx::{VfxBudget, VfxStats, select_battle_vfx},
};

const SOLDIER_CENTER_Y_MM: f32 = 900.0;
/// Character batch drawing core `Knights`: horse and rider, or the fallback.
const CAVALRY_ARCHETYPE: usize = 2;
const DEPLOYMENT_BOUNDARY_HALF_WIDTH_MM: f32 = 180.0;
const DEPLOYMENT_BOUNDARY_HEIGHT_MM: f32 = 40.0;
const RIVER_SURFACE_HEIGHT_MM: f32 = 30.0;
const CROSSING_SURFACE_HEIGHT_MM: f32 = 90.0;
/// Presentation-only road strip: a cart track a little narrower than a
/// third of a terrain cell, laid just above the cell top.
const ROAD_HALF_WIDTH_MM: f32 = 1_700.0;
const ROAD_SURFACE_HEIGHT_MM: f32 = 24.0;
/// Wooden stakes marking both ends of every legal ford.
const FORD_MARKER_HALF_WIDTH_MM: f32 = 90.0;
const FORD_MARKER_HEIGHT_MM: f32 = 1_500.0;
const FORD_MARKER_INSET_MM: f32 = 350.0;
/// World material IDs; must match the branches in `fs_main`.
const WATER_MATERIAL: f32 = 6.0;
const FORD_MATERIAL: f32 = 7.0;
const WOOD_MATERIAL: f32 = 17.0;
const ROAD_MATERIAL: f32 = 19.0;
const RAIN_MATERIAL: f32 = 20.0;
pub(crate) const SIEGE_WALL_HEIGHT_MM: f32 = 3_600.0;
const SIEGE_GATE_OPEN_HEIGHT_MM: f32 = 220.0;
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
/// World material IDs from here up are banner flags; the offset is the
/// heraldry code. Must match `BANNER_MATERIAL_BASE` in the shader.
const BANNER_MATERIAL_BASE: f32 = 32.0;
const CUBE_VERTEX_COUNT: u32 = 36;
const INITIAL_INSTANCE_CAPACITY: usize = 256;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;
const SHADER_SOURCE: &str = include_str!("battlefield.wgsl");
const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
const CHARACTER_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 9 => Float32x4];
const CHARACTER_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    5 => Float32x4,
    6 => Float32x4,
    10 => Float32x4,
    11 => Float32x4,
    12 => Float32x4
];

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuWorldInstance {
    pub(crate) center_material: [f32; 4],
    pub(crate) half_extent_routed: [f32; 4],
    pub(crate) visual: [f32; 4],
}

impl GpuWorldInstance {
    fn deployment_boundary_segment(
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
                    BattleSide::Attacker => 3.0,
                    BattleSide::Defender => 4.0,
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
    fn landscape_apron(battlefield: FlatBattlefield) -> Self {
        Self {
            center_material: [
                battlefield.width_mm as f32 / 2.0,
                -300.0,
                battlefield.depth_mm as f32 / 2.0,
                16.0,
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
    fn unit_banner(unit: &RenderUnitInstance, heraldry_code: u32) -> [Self; 2] {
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
                center_material: [x, ground + BANNER_POLE_HEIGHT_MM / 2.0, z, 17.0],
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

    fn soldier_shadow(center: [f32; 3]) -> Self {
        Self {
            center_material: [
                center[0] + 230.0,
                center[1] - SOLDIER_CENTER_Y_MM + 32.0,
                center[2] + 260.0,
                18.0,
            ],
            half_extent_routed: [330.0, 15.0, 250.0, 0.0],
            visual: [0.0; 4],
        }
    }

    fn river_cell(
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
    fn ford_markers(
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
    fn road_cell(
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

    fn siege_area_segments(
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

    fn siege_tower(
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
                11.0,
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

    fn siege_capture(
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
            None => 12.0,
            Some(BattleSide::Attacker) => 13.0,
            Some(BattleSide::Defender) => 14.0,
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
    fn siege_engine(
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
            center_material: [x, terrain_y + body_half_height, z, 10.0],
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
                    11.0,
                ],
                half_extent_routed: [160.0, arm_height / 2.0, 160.0, 0.0],
                visual: [0.0; 4],
            });
        }
        parts
    }
}

const fn flag(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
struct GpuCharacterInstance {
    origin_side: [f32; 4],
    visual: [f32; 4],
    /// Body basis X; `w` lifts the left sole.
    axis_x_left_lift: [f32; 4],
    /// Body basis Y; `w` lifts the right sole.
    axis_y_right_lift: [f32; 4],
    /// Body basis Z (front); `w` selects the pose palette entry.
    axis_z_pose: [f32; 4],
}

impl GpuCharacterInstance {
    fn new(
        presentation: SoldierPresentation,
        side: BattleSide,
        heraldry_code: u32,
        routed: bool,
        selected: bool,
        order_preview: bool,
    ) -> Self {
        let [axis_x, axis_y, axis_z] = presentation.axes;
        let [left_lift, right_lift] = presentation.foot_lift_mm;
        Self {
            origin_side: [
                presentation.origin[0],
                presentation.origin[1],
                presentation.origin[2],
                match side {
                    BattleSide::Attacker => 0.0,
                    BattleSide::Defender => 1.0,
                },
            ],
            visual: [
                flag(routed),
                flag(selected),
                flag(order_preview),
                heraldry_code as f32,
            ],
            axis_x_left_lift: [axis_x[0], axis_x[1], axis_x[2], left_lift],
            axis_y_right_lift: [axis_y[0], axis_y[1], axis_y[2], right_lift],
            axis_z_pose: [
                axis_z[0],
                axis_z[1],
                axis_z[2],
                presentation.pose_index as f32,
            ],
        }
    }
}

struct CharacterGpuBatch {
    vertex_buffer: wgpu::Buffer,
    vertex_count: u32,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    instance_count: u32,
    _pose_buffers: [wgpu::Buffer; POSE_PALETTE_BLOCKS],
    pose_bind_group: wgpu::BindGroup,
}

impl CharacterGpuBatch {
    fn new(
        device: &wgpu::Device,
        label: &str,
        vertices: &[CharacterVertex],
        pose_palette: &[PosePaletteUniform; POSE_PALETTE_BLOCKS],
        pose_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let pose_buffers = pose_palette.each_ref().map(|block| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Medieval character animation pose palette"),
                contents: bytemuck::bytes_of(block),
                usage: wgpu::BufferUsages::UNIFORM,
            })
        });
        let pose_entries: [wgpu::BindGroupEntry; POSE_PALETTE_BLOCKS] =
            std::array::from_fn(|block| wgpu::BindGroupEntry {
                binding: block as u32,
                resource: pose_buffers[block].as_entire_binding(),
            });
        let pose_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval character animation pose bind group"),
            layout: pose_layout,
            entries: &pose_entries,
        });
        Self {
            _pose_buffers: pose_buffers,
            pose_bind_group,
            vertex_buffer,
            vertex_count: u32::try_from(vertices.len())
                .expect("character mesh vertex count fits in u32"),
            instance_buffer: create_character_instance_buffer(device, INITIAL_INSTANCE_CAPACITY),
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            instance_count: 0,
        }
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        instances: &[GpuCharacterInstance],
    ) {
        if instances.len() > self.instance_capacity {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instance_buffer = create_character_instance_buffer(device, self.instance_capacity);
        }
        if !instances.is_empty() {
            queue.write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(instances));
        }
        self.instance_count =
            u32::try_from(instances.len()).expect("character instance count fits in u32");
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
struct CameraUniform {
    eye_near: [f32; 4],
    right_tan_half_fov: [f32; 4],
    up_aspect: [f32; 4],
    forward_far: [f32; 4],
}

impl CameraUniform {
    fn from_camera(
        camera: Camera3d,
        battlefield: FlatBattlefield,
        terrain: TacticalTerrain,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Self {
        let projection = camera.projection_on_terrain(battlefield, terrain);
        let aspect = viewport_width.max(1) as f32 / viewport_height.max(1) as f32;
        Self {
            eye_near: [
                projection.eye_mm[0],
                projection.eye_mm[1],
                projection.eye_mm[2],
                projection.near_mm,
            ],
            right_tan_half_fov: [
                projection.right[0],
                projection.right[1],
                projection.right[2],
                projection.tan_half_fov_y,
            ],
            up_aspect: [projection.up[0], projection.up[1], projection.up[2], aspect],
            forward_far: [
                projection.forward[0],
                projection.forward[1],
                projection.forward[2],
                projection.far_mm,
            ],
        }
    }
}

struct TerrainGpuBatch {
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    vertex_count: u32,
    key: Option<(TacticalTerrain, FlatBattlefield)>,
}
impl TerrainGpuBatch {
    fn new(device: &wgpu::Device) -> Self {
        Self {
            vertex_buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Medieval terrain vertices"),
                size: std::mem::size_of::<TerrainVertex>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            vertex_capacity: 1,
            vertex_count: 0,
            key: None,
        }
    }
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        terrain: TacticalTerrain,
        field: FlatBattlefield,
    ) {
        let key = (terrain, field);
        if self.key == Some(key) {
            return;
        }
        let mesh = TerrainMesh::prepare(terrain, field);
        self.vertex_count =
            u32::try_from(mesh.vertices.len()).expect("terrain vertex budget fits u32");
        if mesh.vertices.len() > self.vertex_capacity {
            self.vertex_capacity = mesh.vertices.len().next_power_of_two();
            self.vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Medieval terrain surface and exposed cliffs"),
                size: (self.vertex_capacity * std::mem::size_of::<TerrainVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !mesh.vertices.is_empty() {
            queue.write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&mesh.vertices));
        }
        self.key = Some(key);
    }
}

struct DepthTarget {
    width: u32,
    height: u32,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

pub struct GpuBattleRenderer {
    device: wgpu::Device,
    queue: Option<wgpu::Queue>,
    sky_pipeline: wgpu::RenderPipeline,
    pipeline: wgpu::RenderPipeline,
    character_pipeline: wgpu::RenderPipeline,
    terrain_pipeline: wgpu::RenderPipeline,
    terrain_batch: TerrainGpuBatch,
    camera_buffer: wgpu::Buffer,
    _palette_buffer: wgpu::Buffer,
    atmosphere_buffer: wgpu::Buffer,
    atmosphere: &'static AtmosphereProfile,
    camera_bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    world_instance_count: u32,
    character_batches: [CharacterGpuBatch; 3],
    rigs: [SoldierRig; 3],
    heraldry: HeraldryPackage,
    cavalry_package: CavalryPackage,
    instance_count: u32,
    camera: Camera3d,
    battlefield: FlatBattlefield,
    terrain: TacticalTerrain,
    depth_target: RefCell<Option<DepthTarget>>,
    vegetation: VegetationLayer,
    /// Instance buffers reused by every snapshot upload.
    instances: GpuSceneInstances,
    vegetation_stats: VegetationStats,
    vfx_budget: VfxBudget,
    vfx_stats: VfxStats,
    /// Width over height of the last rendered target; frustum culling of
    /// vegetation and VFX uses it on the next upload.
    viewport_aspect: Cell<f32>,
}

impl GpuBattleRenderer {
    #[must_use]
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let assets = CharacterAssetPack::load()
            .expect("packaged Medieval character assets must satisfy their checked-in contract");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Medieval 3D tactical battlefield shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER_SOURCE.into()),
        });
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval 3D tactical camera layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    // Fragments read the eye for fog and the view basis for
                    // the sky.
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Medieval 3D tactical pipeline layout"),
            bind_group_layouts: &[Some(&camera_layout)],
            immediate_size: 0,
        });
        let battlefield = FlatBattlefield::new(1, 1);
        let terrain = TacticalTerrain::battlefield_foundation();
        let camera = Camera3d::fit(battlefield);
        let camera_uniform = CameraUniform::from_camera(camera, battlefield, terrain, 1, 1);
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Medieval 3D tactical camera uniform"),
            contents: bytemuck::bytes_of(&camera_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let palette_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Medieval character palette uniform"),
            contents: bytemuck::bytes_of(&assets.palette),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let atmosphere = AtmospherePackage::packaged().default_for(terrain.location());
        let atmosphere_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Medieval battlefield atmosphere uniform"),
            contents: bytemuck::bytes_of(&atmosphere.uniform()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval 3D tactical camera, palette and atmosphere bind group"),
            layout: &camera_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: palette_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: atmosphere_buffer.as_entire_binding(),
                },
            ],
        });
        let instance_buffer = create_world_instance_buffer(device, INITIAL_INSTANCE_CAPACITY);
        let sky_pipeline = create_sky_pipeline(device, target_format, &pipeline_layout, &shader);
        let pipeline = create_world_pipeline(device, target_format, &pipeline_layout, &shader);
        let pose_layout_entries: [wgpu::BindGroupLayoutEntry; POSE_PALETTE_BLOCKS] =
            std::array::from_fn(|block| wgpu::BindGroupLayoutEntry {
                binding: block as u32,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            });
        let pose_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval character animation pose layout"),
            entries: &pose_layout_entries,
        });
        let character_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Medieval character pipeline layout"),
                bind_group_layouts: &[Some(&camera_layout), Some(&pose_layout)],
                immediate_size: 0,
            });
        let character_pipeline =
            create_character_pipeline(device, target_format, &character_pipeline_layout, &shader);
        let terrain_pipeline =
            create_terrain_pipeline(device, target_format, &pipeline_layout, &shader);
        let character_batch = |label, mesh: &CharacterMeshAsset| {
            CharacterGpuBatch::new(
                device,
                label,
                &mesh.vertices,
                &mesh.rig.pose_palette(),
                &pose_layout,
            )
        };
        let character_batches = [
            character_batch("Medieval soldier mesh", &assets.soldier),
            character_batch("Medieval archer mesh", &assets.archer),
            character_batch("Medieval cavalry mesh", &assets.cavalry),
        ];
        let rigs = assets.rigs();
        Self {
            device: device.clone(),
            queue: None,
            sky_pipeline,
            pipeline,
            character_pipeline,
            terrain_pipeline,
            terrain_batch: TerrainGpuBatch::new(device),
            camera_buffer,
            _palette_buffer: palette_buffer,
            atmosphere_buffer,
            atmosphere,
            camera_bind_group,
            instance_buffer,
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            world_instance_count: 0,
            character_batches,
            rigs,
            heraldry: assets.heraldry.clone(),
            cavalry_package: assets.cavalry_package.clone(),
            instance_count: 0,
            camera,
            battlefield,
            terrain,
            depth_target: RefCell::new(None),
            vegetation: VegetationLayer::project(terrain, battlefield, &[]),
            instances: GpuSceneInstances::default(),
            vegetation_stats: VegetationStats::default(),
            vfx_budget: VfxBudget::default(),
            vfx_stats: VfxStats::default(),
            viewport_aspect: Cell::new(DEFAULT_VIEWPORT_ASPECT),
        }
    }

    pub fn upload_snapshot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        snapshot: &BattleRenderSnapshot,
    ) {
        self.terrain_batch
            .upload(device, queue, snapshot.terrain, snapshot.battlefield);
        if !self.vegetation.matches(
            snapshot.terrain,
            snapshot.battlefield,
            &snapshot.forest_cells,
        ) {
            self.vegetation = VegetationLayer::project(
                snapshot.terrain,
                snapshot.battlefield,
                &snapshot.forest_cells,
            );
        }
        let mut instances = std::mem::take(&mut self.instances);
        gpu_instances(
            snapshot,
            &self.rigs,
            &self.heraldry,
            &self.vegetation,
            self.viewport_aspect.get(),
            self.vfx_budget,
            &mut instances,
        );
        self.vegetation_stats = instances.vegetation;
        self.vfx_stats = instances.vfx;
        if instances.world.len() > self.instance_capacity {
            self.instance_capacity = instances.world.len().next_power_of_two();
            self.instance_buffer = create_world_instance_buffer(device, self.instance_capacity);
        }
        if !instances.world.is_empty() {
            queue.write_buffer(
                &self.instance_buffer,
                0,
                bytemuck::cast_slice(&instances.world),
            );
        }
        self.world_instance_count = u32::try_from(instances.world.len())
            .expect("3D tactical world instance count fits in u32");
        for (batch, character_instances) in self
            .character_batches
            .iter_mut()
            .zip(instances.characters.iter())
        {
            batch.upload(device, queue, character_instances);
        }
        self.instances = instances;
        self.instance_count = self.world_instance_count
            + u32::from(self.terrain_batch.vertex_count > 0)
            + self
                .character_batches
                .iter()
                .map(|batch| batch.instance_count)
                .sum::<u32>();
        self.camera = snapshot.camera;
        self.battlefield = snapshot.battlefield;
        self.terrain = snapshot.terrain;
        if !std::ptr::eq(self.atmosphere, snapshot.atmosphere) {
            self.atmosphere = snapshot.atmosphere;
            queue.write_buffer(
                &self.atmosphere_buffer,
                0,
                bytemuck::bytes_of(&self.atmosphere.uniform()),
            );
        }
        self.queue = Some(queue.clone());
    }

    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clear_color: wgpu::Color,
    ) {
        let texture = target.texture();
        let width = texture.width().max(1);
        let height = texture.height().max(1);
        self.viewport_aspect.set(width as f32 / height as f32);
        self.queue
            .as_ref()
            .expect("a tactical snapshot is uploaded before rendering")
            .write_buffer(
                &self.camera_buffer,
                0,
                bytemuck::bytes_of(&CameraUniform::from_camera(
                    self.camera,
                    self.battlefield,
                    self.terrain,
                    width,
                    height,
                )),
            );

        let mut depth_target = self.depth_target.borrow_mut();
        if depth_target
            .as_ref()
            .is_none_or(|depth| depth.width != width || depth.height != height)
        {
            *depth_target = Some(create_depth_target(&self.device, width, height));
        }
        let depth_view = &depth_target
            .as_ref()
            .expect("depth target exists before the render pass")
            .view;
        let color_attachments = [Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear_color),
                store: wgpu::StoreOp::Store,
            },
        })];
        let depth_stencil_attachment = Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Medieval 3D tactical render pass"),
            color_attachments: &color_attachments,
            depth_stencil_attachment,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.camera_bind_group, &[]);
        pass.set_pipeline(&self.sky_pipeline);
        pass.draw(0..3, 0..1);
        if self.terrain_batch.vertex_count > 0 {
            pass.set_pipeline(&self.terrain_pipeline);
            pass.set_vertex_buffer(0, self.terrain_batch.vertex_buffer.slice(..));
            pass.draw(0..self.terrain_batch.vertex_count, 0..1);
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
        pass.draw(0..CUBE_VERTEX_COUNT, 0..self.world_instance_count);

        pass.set_pipeline(&self.character_pipeline);
        for batch in &self.character_batches {
            if batch.instance_count == 0 {
                continue;
            }
            pass.set_vertex_buffer(0, batch.vertex_buffer.slice(..));
            pass.set_bind_group(1, &batch.pose_bind_group, &[]);
            pass.set_vertex_buffer(1, batch.instance_buffer.slice(..));
            pass.draw(0..batch.vertex_count, 0..batch.instance_count);
        }
    }

    #[must_use]
    pub const fn terrain_vertex_count(&self) -> u32 {
        self.terrain_batch.vertex_count
    }

    /// The package drawing core `Knights` units in this renderer.
    #[must_use]
    pub const fn cavalry_package(&self) -> &CavalryPackage {
        &self.cavalry_package
    }

    /// Mounted soldiers (living and fallen) in the last uploaded snapshot.
    #[must_use]
    pub const fn cavalry_instance_count(&self) -> u32 {
        self.character_batches[CAVALRY_ARCHETYPE].instance_count
    }

    /// Vegetation culling and level-of-detail work of the last upload.
    #[must_use]
    pub const fn vegetation_stats(&self) -> VegetationStats {
        self.vegetation_stats
    }

    /// Battle VFX selection of the last upload.
    #[must_use]
    pub const fn vfx_stats(&self) -> VfxStats {
        self.vfx_stats
    }

    /// Caps battle VFX instances from the next upload on; lower it to shed
    /// effects under performance pressure, `VfxBudget::OFF` to disable them.
    pub fn set_vfx_budget(&mut self, budget: VfxBudget) {
        self.vfx_budget = budget;
    }

    /// The atmosphere profile of the last uploaded snapshot.
    #[must_use]
    pub const fn atmosphere(&self) -> &'static AtmosphereProfile {
        self.atmosphere
    }

    #[must_use]
    pub const fn instance_count(&self) -> u32 {
        self.instance_count
    }
}

#[derive(Default)]
struct GpuSceneInstances {
    world: Vec<GpuWorldInstance>,
    characters: [Vec<GpuCharacterInstance>; 3],
    vegetation: VegetationStats,
    vfx: VfxStats,
}

fn create_sky_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Medieval atmospheric battlefield backdrop"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_sky"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        // The backdrop shares the depth-attached tactical pass but never
        // tests or writes depth.
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_sky"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Rebuilds `instances` from `snapshot`, keeping its buffers: they reach
/// megabytes in large battles and are refilled every frame.
fn gpu_instances(
    snapshot: &BattleRenderSnapshot,
    rigs: &[SoldierRig; 3],
    heraldry: &HeraldryPackage,
    vegetation: &VegetationLayer,
    viewport_aspect: f32,
    vfx_budget: VfxBudget,
    instances: &mut GpuSceneInstances,
) {
    let GpuSceneInstances {
        world,
        characters,
        vegetation: vegetation_stats,
        vfx: vfx_stats,
    } = instances;
    world.clear();
    characters.iter_mut().for_each(Vec::clear);
    let heraldry_codes = heraldry.side_codes(&snapshot.side_presentation);
    let deployment_capacity = (2 * TERRAIN_GRID_SIZE) as usize;
    let forest_capacity = vegetation.max_instances();
    let river_capacity = snapshot.river_cells.len()
        + 2 * snapshot.road_cells.len()
        + 4 * snapshot.river_crossing_cells.len();
    let soldier_capacity = snapshot
        .units
        .iter()
        .map(|unit| unit.soldier_centers_mm.len())
        .sum::<usize>();
    let siege_capacity = snapshot.siege.as_ref().map_or(0, |siege| {
        (siege.wall_segments.len() + 1) * (TERRAIN_GRID_SIZE * TERRAIN_GRID_SIZE) as usize
            + siege.towers.len()
            + siege.objectives.len()
    });
    world.reserve(
        1 + deployment_capacity
            + forest_capacity
            + river_capacity
            + siege_capacity
            + soldier_capacity
            + 2 * snapshot.units.len()
            + snapshot.atmosphere.precipitation_streaks() as usize
            + vfx_budget.max_instances as usize,
    );
    world.push(GpuWorldInstance::landscape_apron(snapshot.battlefield));
    for cell in &snapshot.river_cells {
        let crossing = snapshot.river_crossing_cells.contains(cell);
        if let Some(river) =
            GpuWorldInstance::river_cell(snapshot.terrain, *cell, snapshot.battlefield, crossing)
        {
            world.push(river);
        }
    }
    // Trees decorate core forest cells; cover and movement stay core rules.
    *vegetation_stats = vegetation.select_into(snapshot.camera, viewport_aspect, world);
    // Roads and ford stakes only decorate core profile data; passability
    // and movement stay core rules.
    for cell in &snapshot.road_cells {
        if !snapshot.river_cells.contains(cell) {
            world.extend(GpuWorldInstance::road_cell(
                snapshot.terrain,
                *cell,
                snapshot.battlefield,
                &snapshot.road_cells,
            ));
        }
    }
    for cell in &snapshot.river_crossing_cells {
        world.extend(GpuWorldInstance::ford_markers(
            snapshot.terrain,
            *cell,
            snapshot.battlefield,
            &snapshot.river_crossing_cells,
        ));
    }
    for zone in snapshot.deployment_zones {
        for cell_z in 0..TERRAIN_GRID_SIZE {
            if let Some(marker) = GpuWorldInstance::deployment_boundary_segment(
                snapshot.terrain,
                zone,
                snapshot.battlefield,
                cell_z,
            ) {
                world.push(marker);
            }
        }
    }

    if let Some(siege) = &snapshot.siege {
        for wall in siege.wall_segments {
            world.extend(GpuWorldInstance::siege_area_segments(
                snapshot.terrain,
                wall,
                snapshot.battlefield,
                SIEGE_WALL_HEIGHT_MM,
                8.0,
            ));
        }
        world.extend(GpuWorldInstance::siege_area_segments(
            snapshot.terrain,
            siege.gate,
            snapshot.battlefield,
            if siege.gate_traversable {
                SIEGE_GATE_OPEN_HEIGHT_MM
            } else {
                SIEGE_WALL_HEIGHT_MM
            },
            if siege.gate_traversable { 10.0 } else { 9.0 },
        ));
        world.extend(siege.towers.into_iter().map(|tower| {
            GpuWorldInstance::siege_tower(snapshot.terrain, tower, snapshot.battlefield)
        }));
        // One marker per core objective; a single-point siege has exactly
        // its capture point.
        world.extend(siege.objectives.iter().map(|objective| {
            GpuWorldInstance::siege_capture(snapshot.terrain, *objective, snapshot.battlefield)
        }));
    }

    // Siege engines are drawn where core places their crews. A catapult raises
    // its arm briefly after a core-recorded shot; that effect is decoration.
    for engine in &snapshot.siege_engines {
        world.extend(GpuWorldInstance::siege_engine(
            snapshot.terrain,
            *engine,
            snapshot.battlefield,
            snapshot.tick,
        ));
    }

    // Facing is supplied by the core. Floating point only places visible markers.
    for unit in &snapshot.units {
        if !unit.routed {
            world.extend(GpuWorldInstance::unit_banner(
                unit,
                heraldry_codes[side_index(unit.side)],
            ));
        }
        world.extend(
            unit.soldier_centers_mm
                .iter()
                .copied()
                .map(GpuWorldInstance::soldier_shadow),
        );
        if let Some(facing) = unit.facing {
            let [x, y] = facing.direction();
            let length = (x as f32).hypot(y as f32);
            let direction = [x as f32 / length, y as f32 / length];
            let anchor = unit.interaction_anchor_mm();
            for (distance, radius) in [(1_800.0, 160.0), (2_400.0, 160.0), (3_000.0, 340.0)] {
                world.push(GpuWorldInstance {
                    center_material: [
                        anchor[0] + direction[0] * distance,
                        unit.terrain_elevation_mm + 120.0,
                        anchor[2] + direction[1] * distance,
                        15.0,
                    ],
                    half_extent_routed: [radius, 80.0, radius, 0.0],
                    visual: [0.0; 4],
                });
            }
        }
    }

    let ground = GroundHeights::new(snapshot.terrain, snapshot.battlefield);
    for unit in &snapshot.units {
        // Core unit kind is the only classification input for the archetype.
        let archetype = match unit.unit_kind {
            Some(UnitKind::Archers) => 1,
            Some(UnitKind::Knights) => CAVALRY_ARCHETYPE,
            Some(UnitKind::Levy | UnitKind::Spearmen) | None => 0,
        };
        // Stances follow core engagement targets; a unit still closing on its
        // target marches toward it instead.
        let targeted = snapshot.units.iter().any(|enemy| {
            enemy.side != unit.side
                && enemy.engagement_target.as_deref() == Some(&unit.unit_id)
                && engagement_approach(enemy, unit).is_none()
        });
        let approach = unit.engagement_target.as_deref().and_then(|target_id| {
            snapshot
                .units
                .iter()
                .find(|target| target.unit_id == target_id)
                .and_then(|target| engagement_approach(unit, target))
        });
        let animation = unit_animation(unit, combat_stance(unit, targeted), approach);
        let footing = UnitFooting::new(&ground, &rigs[archetype], animation.gait.heading);
        let present = |state, center, phase| present_soldier(&footing, state, center, phase);
        characters[archetype].extend(unit.soldier_centers_mm.iter().enumerate().map(
            |(index, center)| {
                let (state, phase) = soldier_animation(unit, animation, snapshot.tick, index);
                GpuCharacterInstance::new(
                    present(state, *center, phase),
                    unit.side,
                    heraldry_codes[side_index(unit.side)],
                    unit.routed,
                    unit.selected,
                    unit.order_preview,
                )
            },
        ));
        characters[archetype].extend(fallen_soldiers(unit, snapshot.tick).map(
            |(center, phase)| {
                GpuCharacterInstance::new(
                    present(AnimationState::Death, center, phase),
                    unit.side,
                    heraldry_codes[side_index(unit.side)],
                    false,
                    false,
                    false,
                )
            },
        ));
    }

    // Weather particles: renderer-owned presentation streaks around the
    // camera target, animated by the battle tick. No core rule sees them.
    world.extend(
        snapshot
            .atmosphere
            .precipitation_streak_boxes(snapshot.camera, snapshot.tick)
            .map(|(center, half_extent)| GpuWorldInstance {
                center_material: [center[0], center[1], center[2], RAIN_MATERIAL],
                half_extent_routed: [half_extent[0], half_extent[1], half_extent[2], 0.0],
                visual: [0.0; 4],
            }),
    );

    // Battle VFX only project core-reported shots, contacts, movement and
    // gate integrity; they never feed back into core rules.
    *vfx_stats = select_battle_vfx(snapshot, viewport_aspect, vfx_budget, world);
}

fn create_world_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    let buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GpuWorldInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &INSTANCE_ATTRIBUTES,
    })];
    create_geometry_pipeline(
        device,
        target_format,
        layout,
        shader,
        ("vs_main", "fs_main"),
        &buffers,
    )
}
fn create_terrain_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![7=>Float32x4,8=>Float32x4,9=>Float32x4];
    let buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<TerrainVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    })];
    create_geometry_pipeline(
        device,
        target_format,
        layout,
        shader,
        ("vs_terrain", "fs_terrain"),
        &buffers,
    )
}
fn create_geometry_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    entry_points: (&str, &str),
    vertex_buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
) -> wgpu::RenderPipeline {
    let color_targets = [Some(wgpu::ColorTargetState {
        format: target_format,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Medieval battlefield geometry pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(entry_points.0),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: vertex_buffers,
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry_points.1),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &color_targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_character_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    let vertex_buffers = [
        Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<CharacterVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &CHARACTER_VERTEX_ATTRIBUTES,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuCharacterInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &CHARACTER_INSTANCE_ATTRIBUTES,
        }),
    ];
    let color_targets = [Some(wgpu::ColorTargetState {
        format: target_format,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Medieval low-poly character pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_character"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &vertex_buffers,
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_character"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &color_targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_world_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Medieval 3D tactical world instances"),
        size: (capacity.max(1) * std::mem::size_of::<GpuWorldInstance>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_character_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Medieval 3D tactical character instances"),
        size: (capacity.max(1) * std::mem::size_of::<GpuCharacterInstance>())
            as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_depth_target(device: &wgpu::Device, width: u32, height: u32) -> DepthTarget {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Medieval 3D tactical depth texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    DepthTarget {
        width,
        height,
        _texture: texture,
        view,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BattleRenderSnapshot, RenderViewState};
    use medieval_core::{BattlePoint, FlatBattlefield, Formation, TacticalBattle, TacticalUnit};

    fn test_rigs() -> [SoldierRig; 3] {
        CharacterAssetPack::load().unwrap().rigs()
    }

    fn test_heraldry() -> HeraldryPackage {
        HeraldryPackage::packaged().unwrap()
    }

    fn test_vegetation(snapshot: &BattleRenderSnapshot) -> VegetationLayer {
        VegetationLayer::project(
            snapshot.terrain,
            snapshot.battlefield,
            &snapshot.forest_cells,
        )
    }

    fn test_instances(
        snapshot: &BattleRenderSnapshot,
        heraldry: &HeraldryPackage,
    ) -> GpuSceneInstances {
        let mut instances = GpuSceneInstances::default();
        gpu_instances(
            snapshot,
            &test_rigs(),
            heraldry,
            &test_vegetation(snapshot),
            DEFAULT_VIEWPORT_ASPECT,
            VfxBudget::FULL,
            &mut instances,
        );
        instances
    }

    fn vegetation_instance_count(snapshot: &BattleRenderSnapshot) -> usize {
        test_vegetation(snapshot)
            .stats(snapshot.camera, DEFAULT_VIEWPORT_ASPECT)
            .instances as usize
    }

    fn road_and_ford_instance_count(snapshot: &BattleRenderSnapshot) -> usize {
        let roads = snapshot
            .road_cells
            .iter()
            .filter(|cell| !snapshot.river_cells.contains(cell))
            .map(|cell| {
                GpuWorldInstance::road_cell(
                    snapshot.terrain,
                    *cell,
                    snapshot.battlefield,
                    &snapshot.road_cells,
                )
                .len()
            })
            .sum::<usize>();
        let stakes = snapshot
            .river_crossing_cells
            .iter()
            .map(|cell| {
                GpuWorldInstance::ford_markers(
                    snapshot.terrain,
                    *cell,
                    snapshot.battlefield,
                    &snapshot.river_crossing_cells,
                )
                .len()
            })
            .sum::<usize>();
        roads + stakes
    }

    #[test]
    fn battlefield_shader_validates_with_the_pose_palette_contract() {
        let module = wgpu::naga::front::wgsl::parse_str(SHADER_SOURCE).unwrap();
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
        assert!(SHADER_SOURCE.contains(&format!(
            "array<vec4<f32>, {}>",
            crate::soldier_motion::POSE_PALETTE_VEC4S
        )));
        assert!(SHADER_SOURCE.contains(&format!(
            "* {}u + joint",
            crate::soldier_motion::JOINT_COUNT
        )));
        // The second palette block continues where the first one ends.
        assert_eq!(crate::soldier_motion::POSE_PALETTE_BLOCKS, 2);
        assert!(SHADER_SOURCE.contains("@group(1) @binding(1)"));
        assert!(SHADER_SOURCE.contains(&format!(
            "index < {}u",
            crate::soldier_motion::POSE_PALETTE_VEC4S
        )));
    }

    fn character_states(
        instances: &GpuSceneInstances,
        side: f32,
    ) -> Vec<crate::soldier_motion::AnimationState> {
        use crate::soldier_motion::{AnimationState, POSE_PHASES, pose_index};
        instances.characters[0]
            .iter()
            .filter(|instance| instance.origin_side[3] == side)
            .map(|instance| {
                let pose = instance.axis_z_pose[3] as u32;
                *AnimationState::ALL
                    .iter()
                    .find(|state| {
                        (pose_index(**state, 0)..pose_index(**state, POSE_PHASES)).contains(&pose)
                    })
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn engaged_units_present_combat_stances_and_core_deaths() {
        use crate::{RenderSoldierEvent, soldier_motion::AnimationState};
        let unit = |id, side, x| {
            TacticalUnit::new(
                id,
                side,
                12,
                BattlePoint::new(x, 50_000),
                Formation::Line { files: 6 },
                100,
            )
        };
        let engaged = |defender_x| {
            let mut battle = TacticalBattle::new(
                FlatBattlefield::new(100_000, 100_000),
                vec![
                    unit("attacker", BattleSide::Attacker, 50_000),
                    unit("defender", BattleSide::Defender, defender_x),
                ],
            )
            .unwrap()
            .start();
            battle
                .issue_engagement_order("attacker", "defender")
                .unwrap();
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()))
        };

        // In contact: the frontage fights, the rank behind waits ready.
        let snapshot = engaged(51_000);
        let instances = test_instances(&snapshot, &test_heraldry());
        let expected = |front| {
            let mut states = vec![front; 6];
            states.extend([AnimationState::Ready; 6]);
            states
        };
        assert_eq!(
            character_states(&instances, 0.0),
            expected(AnimationState::Attack)
        );
        assert_eq!(
            character_states(&instances, 1.0),
            expected(AnimationState::Defend)
        );

        // Still closing: the attacker marches and the defender is not yet engaged.
        let snapshot = engaged(80_000);
        let instances = test_instances(&snapshot, &test_heraldry());
        assert!(
            character_states(&instances, 0.0)
                .iter()
                .all(|state| *state == AnimationState::Walk)
        );
        assert!(
            character_states(&instances, 1.0)
                .iter()
                .all(|state| *state == AnimationState::Idle)
        );

        // A core-reported death adds one fallen body beside the living slots.
        let mut snapshot = engaged(51_000);
        snapshot.units[1].soldier_events = vec![RenderSoldierEvent::Death {
            tick: snapshot.tick,
            center_mm: [52_000.0, 900.0, 50_000.0],
        }];
        let defenders = character_states(&test_instances(&snapshot, &test_heraldry()), 1.0);
        assert_eq!(defenders.len(), 13);
        assert_eq!(defenders[12], AnimationState::Death);
    }

    #[test]
    fn character_instances_carry_gait_pose_and_terrain_contact() {
        let unit = TacticalUnit::new(
            "attacker",
            BattleSide::Attacker,
            12,
            BattlePoint::new(25_000, 50_000),
            Formation::Line { files: 6 },
            100,
        );
        let mut battle = TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![
                unit,
                TacticalUnit::new(
                    "defender",
                    BattleSide::Defender,
                    10,
                    BattlePoint::new(95_000, 95_000),
                    Formation::Line { files: 5 },
                    100,
                ),
            ],
        )
        .unwrap()
        .start();
        battle
            .issue_move_order(medieval_core::MovementOrder {
                unit_id: "attacker".to_owned(),
                destination: BattlePoint::new(40_000, 50_000),
            })
            .unwrap();
        let snapshot =
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
        let characters: Vec<_> = test_instances(&snapshot, &test_heraldry()).characters[0]
            .iter()
            .copied()
            .filter(|instance| instance.origin_side[3] == 0.0)
            .collect();
        assert_eq!(characters.len(), 12);
        let walk =
            crate::soldier_motion::pose_index(crate::soldier_motion::AnimationState::Walk, 0);
        for instance in &characters {
            let pose = instance.axis_z_pose[3] as u32;
            assert!((walk..walk + crate::soldier_motion::POSE_PHASES as u32).contains(&pose));
            // Attackers march east: body front follows the core heading.
            assert!(instance.axis_z_pose[0] > 0.98);
        }
        // The formation straddles a mountain-pass terrace at x = 25 m.
        assert!(characters.iter().any(|instance| {
            instance.axis_x_left_lift[3] > 0.0
                || instance.axis_y_right_lift[3] > 0.0
                || instance.axis_y_right_lift[1] < 0.9999
        }));
    }

    #[test]
    fn facing_markers_project_core_direction() {
        for facing in [medieval_core::Facing::east(), medieval_core::Facing::west()] {
            let unit = TacticalUnit::new(
                "a",
                BattleSide::Attacker,
                2,
                BattlePoint::new(20_000, 20_000),
                Formation::Line { files: 2 },
                100,
            )
            .with_facing(facing);
            let battle =
                TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), vec![unit]).unwrap();
            let snapshot =
                BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
            let anchor = snapshot.units[0].interaction_anchor_mm();
            let batch = test_instances(&snapshot, &test_heraldry());
            let markers: Vec<_> = batch
                .world
                .iter()
                .filter(|marker| marker.center_material[3] == 15.0)
                .collect();
            assert_eq!(markers.len(), 3);
            for (marker, distance) in markers.iter().zip([1_800.0, 2_400.0, 3_000.0]) {
                assert_eq!(
                    marker.center_material[0],
                    anchor[0] + facing.direction()[0] as f32 * distance
                );
                assert_eq!(marker.center_material[2], anchor[2]);
            }
            assert_eq!(battle.units()[0].facing(), Some(facing));
        }
    }

    #[test]
    fn campaign_factions_project_their_heraldry_onto_soldiers_and_banners() {
        use medieval_core::{TacticalBattleSeed, TacticalForceSeed, TacticalUnitSeed};
        let force = |faction: &str| TacticalForceSeed {
            faction_id: faction.to_owned(),
            source_army_ids: vec![format!("{faction}-main")],
            source_armies: None,
            units: vec![TacticalUnitSeed {
                kind: UnitKind::Spearmen,
                soldiers: 24,
            }],
        };
        let seed = TacticalBattleSeed {
            turn: 1,
            attacker_army_id: "england-main".to_owned(),
            from_province: "normandy".to_owned(),
            target_province: "paris".to_owned(),
            battlefield_profile: Default::default(),
            attacker: force("england"),
            defender: force("france"),
        };
        let battle =
            TacticalBattle::from_campaign_seed(FlatBattlefield::new(120_000, 80_000), seed)
                .unwrap();
        let snapshot =
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
        let heraldry = test_heraldry();
        let england = heraldry
            .code("england-gules-or", "england-three-bars")
            .unwrap() as f32;
        let france = heraldry.code("france-azure-or", "france-seme").unwrap() as f32;
        let instances = test_instances(&snapshot, &heraldry);
        for character in &instances.characters[0] {
            let expected = if character.origin_side[3] == 0.0 {
                england
            } else {
                france
            };
            assert_eq!(character.visual[3], expected);
        }
        let flags: Vec<f32> = instances
            .world
            .iter()
            .map(|instance| instance.center_material[3])
            .filter(|material| *material >= BANNER_MATERIAL_BASE)
            .collect();
        assert_eq!(flags.len(), snapshot.units.len());
        assert!(flags.contains(&(BANNER_MATERIAL_BASE + england)));
        assert!(flags.contains(&(BANNER_MATERIAL_BASE + france)));

        // A sandbox battle has no factions: both sides use the field defaults.
        let sandbox = BattleRenderSnapshot {
            side_presentation: [None, None],
            ..snapshot
        };
        let codes = heraldry.side_codes(&sandbox.side_presentation);
        assert!(
            test_instances(&sandbox, &heraldry).characters[0]
                .iter()
                .all(|character| codes.contains(&(character.visual[3] as u32)))
        );
    }

    #[test]
    fn routed_units_lower_their_banner() {
        let unit = |routed| {
            let battle = TacticalBattle::new(
                FlatBattlefield::new(100_000, 100_000),
                vec![TacticalUnit::new(
                    "attacker",
                    BattleSide::Attacker,
                    4,
                    BattlePoint::new(30_000, 50_000),
                    Formation::Line { files: 2 },
                    1_000,
                )],
            )
            .unwrap();
            let mut snapshot =
                BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
            snapshot.units[0].routed = routed;
            test_instances(&snapshot, &test_heraldry())
                .world
                .iter()
                .filter(|instance| instance.center_material[3] >= BANNER_MATERIAL_BASE)
                .count()
        };
        assert_eq!(unit(false), 1);
        assert_eq!(unit(true), 0);
    }

    #[test]
    fn character_selection_projects_kind_instead_of_ids_or_combat_values() {
        let kinds = [
            Some(UnitKind::Levy),
            Some(UnitKind::Spearmen),
            Some(UnitKind::Archers),
            Some(UnitKind::Knights),
            None,
        ];
        let units = kinds
            .into_iter()
            .enumerate()
            .map(|(index, kind)| {
                let mut unit = TacticalUnit::new(
                    format!("misleading-knight-{index}"),
                    BattleSide::Attacker,
                    2,
                    BattlePoint::new(10_000 + index as u32 * 3_000, 10_000),
                    Formation::Line { files: 2 },
                    100,
                )
                .with_attack_range_mm(25_000);
                if let Some(kind) = kind {
                    unit = unit.with_unit_kind(kind);
                }
                unit
            })
            .collect();
        let battle = TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), units).unwrap();
        let snapshot =
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
        for (unit, kind) in snapshot.units.iter().zip(kinds) {
            assert_eq!(unit.unit_kind, kind);
        }
        let batch = test_instances(&snapshot, &test_heraldry());
        assert_eq!(batch.characters.map(|instances| instances.len()), [6, 2, 2]);
    }

    #[test]
    fn gpu_batch_contains_terrain_cells_river_and_individual_soldiers() {
        let battle = TacticalBattle::new(
            FlatBattlefield::new(100_000, 100_000),
            vec![TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                80,
                BattlePoint::new(30_000, 50_000),
                Formation::Line { files: 20 },
                1_000,
            )],
        )
        .unwrap();
        let snapshot =
            BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battle.battlefield()));
        assert_eq!(
            test_instances(&snapshot, &test_heraldry()).world.len(),
            1 + (2 * TERRAIN_GRID_SIZE) as usize
                + vegetation_instance_count(&snapshot)
                + snapshot.river_cells.len()
                // One straight road strip per dry road cell.
                + 7
                // Stakes at both open ends of the two-cell ford.
                + 4
                + 80
                // The unit standard: pole and flag.
                + 2
        );
        assert_eq!(
            test_instances(&snapshot, &test_heraldry()).characters[0].len(),
            80
        );
        assert_eq!(
            test_instances(&snapshot, &test_heraldry())
                .world
                .iter()
                .filter(|instance| instance.center_material[3] == 18.0)
                .count(),
            80
        );
    }

    #[test]
    fn siege_batch_adds_core_projected_walls_gate_towers_and_capture_marker() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let mut battle = TacticalBattle::deploy_siege(
            battlefield,
            vec![
                TacticalUnit::new(
                    "attacker",
                    BattleSide::Attacker,
                    1,
                    BattlePoint::new(20_000, 50_000),
                    Formation::Line { files: 1 },
                    1_000,
                ),
                TacticalUnit::new(
                    "defender",
                    BattleSide::Defender,
                    1,
                    BattlePoint::new(80_000, 50_000),
                    Formation::Line { files: 1 },
                    1_000,
                ),
            ],
        )
        .unwrap();
        let view = RenderViewState::fit(battlefield);
        let snapshot = BattleRenderSnapshot::capture(&battle, &view);
        let base_world_count = 1
            + (2 * TERRAIN_GRID_SIZE) as usize
            + vegetation_instance_count(&snapshot)
            + snapshot.river_cells.len()
            + road_and_ford_instance_count(&snapshot)
            + 2
            // One standard (pole and flag) per unit.
            + 2 * 2;
        let siege = snapshot.siege.clone().expect("siege snapshot");
        let expected_wall_count = siege
            .wall_segments
            .into_iter()
            .map(|wall| {
                GpuWorldInstance::siege_area_segments(
                    snapshot.terrain,
                    wall,
                    battlefield,
                    SIEGE_WALL_HEIGHT_MM,
                    8.0,
                )
                .len()
            })
            .sum::<usize>();
        let expected_gate_count = GpuWorldInstance::siege_area_segments(
            snapshot.terrain,
            siege.gate,
            battlefield,
            SIEGE_WALL_HEIGHT_MM,
            9.0,
        )
        .len();
        let instances = test_instances(&snapshot, &test_heraldry());
        assert!(expected_wall_count > siege.wall_segments.len());
        assert!(expected_gate_count > 1);
        assert_eq!(
            instances.world.len(),
            base_world_count + expected_wall_count + expected_gate_count + siege.towers.len() + 1
        );
        assert_eq!(
            instances
                .world
                .iter()
                .filter(|instance| instance.center_material[3] == 8.0)
                .count(),
            expected_wall_count
        );
        assert_eq!(
            instances
                .world
                .iter()
                .filter(|instance| instance.center_material[3] == 9.0)
                .count(),
            expected_gate_count
        );
        for instance in instances
            .world
            .iter()
            .filter(|instance| matches!(instance.center_material[3], 8.0 | 9.0))
        {
            let center = BattlePoint::new(
                instance.center_material[0] as u32,
                instance.center_material[2] as u32,
            );
            assert_eq!(
                instance.center_material[1] - instance.half_extent_routed[1],
                terrain_height_mm(snapshot.terrain, battlefield, center) as f32
            );
        }
        assert_eq!(
            instances
                .world
                .iter()
                .filter(|instance| instance.center_material[3] == 11.0)
                .count(),
            4
        );
        assert_eq!(
            instances
                .world
                .iter()
                .filter(|instance| instance.center_material[3] == 12.0)
                .count(),
            1
        );

        battle.open_siege_gate().unwrap();
        let open = BattleRenderSnapshot::capture(&battle, &view);
        assert_eq!(
            test_instances(&open, &test_heraldry())
                .world
                .iter()
                .filter(|instance| instance.center_material[3] == 10.0)
                .count(),
            expected_gate_count
        );
    }

    #[test]
    fn deployment_boundaries_are_projected_from_core_zones() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let zones = medieval_core::standard_deployment_zones(battlefield);
        let terrain = TacticalTerrain::battlefield_foundation();
        let attacker =
            GpuWorldInstance::deployment_boundary_segment(terrain, zones[0], battlefield, 0)
                .unwrap();
        let defender =
            GpuWorldInstance::deployment_boundary_segment(terrain, zones[1], battlefield, 0)
                .unwrap();
        assert_eq!(attacker.center_material[0], zones[0].max_x_mm as f32);
        assert_eq!(defender.center_material[0], zones[1].min_x_mm as f32);
        assert_eq!(attacker.center_material[3], 3.0);
        assert_eq!(defender.center_material[3], 4.0);
    }

    #[test]
    fn forest_instances_are_projected_from_core_cells() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let battle = TacticalBattle::new(
            battlefield,
            vec![TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                1,
                BattlePoint::new(10_000, 10_000),
                Formation::Line { files: 1 },
                1_000,
            )],
        )
        .unwrap();
        let snapshot = BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battlefield));
        assert!(!snapshot.forest_cells.is_empty());
        let instances = test_instances(&snapshot, &test_heraldry());
        // Vegetation follows the landscape apron and river cells.
        let start = 1 + snapshot.river_cells.len();
        let trees = &instances.world[start..start + instances.vegetation.instances as usize];
        assert!(instances.vegetation.drawn_trees > 0);
        assert_eq!(
            instances
                .world
                .iter()
                .filter(|instance| instance.center_material[3] == 5.0)
                .count(),
            trees
                .iter()
                .filter(|part| part.center_material[3] == 5.0)
                .count()
        );
        for part in trees {
            assert!(matches!(part.center_material[3], 5.0 | 17.0));
            let in_forest = snapshot.forest_cells.iter().any(|cell| {
                let (x0, x1, z0, z1) =
                    terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z).unwrap();
                (x0 as f32..=x1 as f32).contains(&part.center_material[0])
                    && (z0 as f32..=z1 as f32).contains(&part.center_material[2])
            });
            assert!(in_forest, "vegetation only decorates core forest cells");
            assert!(part.half_extent_routed[1] > 0.0);
        }
    }

    #[test]
    fn river_instances_distinguish_blocked_water_from_crossings() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let battle = TacticalBattle::new(
            battlefield,
            vec![TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                1,
                BattlePoint::new(10_000, 10_000),
                Formation::Line { files: 1 },
                1_000,
            )],
        )
        .unwrap();
        let snapshot = BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battlefield));
        let blocked = snapshot
            .river_cells
            .iter()
            .copied()
            .find(|cell| !snapshot.river_crossing_cells.contains(cell))
            .unwrap();
        let crossing = snapshot.river_crossing_cells[0];
        assert_eq!(
            GpuWorldInstance::river_cell(snapshot.terrain, blocked, battlefield, false)
                .unwrap()
                .center_material[3],
            6.0
        );
        assert_eq!(
            GpuWorldInstance::river_cell(snapshot.terrain, crossing, battlefield, true)
                .unwrap()
                .center_material[3],
            7.0
        );
    }

    #[test]
    fn rain_profile_adds_presentation_streaks_only() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let battle = TacticalBattle::new(
            battlefield,
            vec![TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                1,
                BattlePoint::new(10_000, 10_000),
                Formation::Line { files: 1 },
                1_000,
            )],
        )
        .unwrap();
        let view = RenderViewState::fit(battlefield);
        let clear = BattleRenderSnapshot::capture(
            &battle,
            &view
                .clone()
                .with_atmosphere(AtmospherePackage::packaged().profile("clear").unwrap()),
        );
        let rain_profile = AtmospherePackage::packaged().profile("rain").unwrap();
        let rain = BattleRenderSnapshot::capture(&battle, &view.with_atmosphere(rain_profile));
        let heraldry = test_heraldry();
        let clear_world = test_instances(&clear, &heraldry).world;
        let rain_world = test_instances(&rain, &heraldry).world;
        let streaks = rain_world
            .iter()
            .filter(|instance| instance.center_material[3] == RAIN_MATERIAL)
            .count();
        assert_eq!(streaks, rain_profile.precipitation_streaks() as usize);
        assert!(
            !clear_world
                .iter()
                .any(|instance| instance.center_material[3] == RAIN_MATERIAL)
        );
        // Everything else is identical: weather adds particles, nothing more.
        assert_eq!(&rain_world[..clear_world.len()], clear_world.as_slice());
    }

    #[test]
    fn roads_and_ford_stakes_project_core_profile_data_without_changing_picking() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let battle = TacticalBattle::new(
            battlefield,
            vec![TacticalUnit::new(
                "attacker",
                BattleSide::Attacker,
                1,
                BattlePoint::new(10_000, 10_000),
                Formation::Line { files: 1 },
                1_000,
            )],
        )
        .unwrap();
        let snapshot = BattleRenderSnapshot::capture(&battle, &RenderViewState::fit(battlefield));
        let terrain = snapshot.terrain;
        assert!(!snapshot.road_cells.is_empty());
        let instances = test_instances(&snapshot, &test_heraldry());

        let roads: Vec<_> = instances
            .world
            .iter()
            .filter(|instance| instance.center_material[3] == ROAD_MATERIAL)
            .collect();
        let dry_roads = snapshot
            .road_cells
            .iter()
            .filter(|cell| !snapshot.river_cells.contains(cell))
            .count();
        assert_eq!(roads.len(), dry_roads);
        for road in &roads {
            let point = BattlePoint::new(
                road.center_material[0] as u32,
                road.center_material[2] as u32,
            );
            // Every strip lies over a core road cell, on top of that cell,
            // and never on water.
            let cell = snapshot
                .road_cells
                .iter()
                .find(|cell| {
                    let (x0, x1, z0, z1) =
                        terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z).unwrap();
                    (x0..x1).contains(&point.x_mm) && (z0..z1).contains(&point.y_mm)
                })
                .expect("road strip decorates a core road cell");
            assert!(!snapshot.river_cells.contains(cell));
            let ground = terrain_cell_height_mm(terrain, battlefield, cell.cell_x, cell.cell_z);
            assert_eq!(
                road.center_material[1] - road.half_extent_routed[1],
                ground as f32
            );
        }
        // Straight rows join cell to cell into one continuous road.
        let covered: f32 = roads
            .iter()
            .map(|road| road.half_extent_routed[0] * 2.0)
            .sum();
        let river_width = (100_000 / TERRAIN_GRID_SIZE) as f32;
        assert_eq!(covered, 100_000.0 - river_width);

        let stakes: Vec<_> = instances
            .world
            .iter()
            .filter(|instance| {
                instance.center_material[3] == WOOD_MATERIAL
                    && instance.half_extent_routed[0] == FORD_MARKER_HALF_WIDTH_MM
            })
            .collect();
        assert_eq!(stakes.len(), 4, "two stakes at each end of the ford");
        let (_, _, ford_z0, _) = terrain_cell_bounds_mm(
            battlefield,
            snapshot.river_crossing_cells[0].cell_x,
            snapshot.river_crossing_cells[0].cell_z,
        )
        .unwrap();
        let (_, _, _, ford_z1) = terrain_cell_bounds_mm(
            battlefield,
            snapshot.river_crossing_cells[1].cell_x,
            snapshot.river_crossing_cells[1].cell_z,
        )
        .unwrap();
        for stake in &stakes {
            let z = stake.center_material[2];
            assert!(
                z == ford_z0 as f32 + FORD_MARKER_INSET_MM
                    || z == ford_z1 as f32 - FORD_MARKER_INSET_MM
            );
        }

        // Picking still resolves against core cell tops: a pick over the
        // road, the blocked river, and the ford lands in that cell with the
        // core legality of that cell.
        let camera = snapshot.camera;
        let (width, height) = (1_280.0, 720.0);
        let road = snapshot
            .road_cells
            .iter()
            .find(|cell| !snapshot.river_cells.contains(cell))
            .unwrap();
        let blocked = snapshot
            .river_cells
            .iter()
            .find(|cell| !snapshot.river_crossing_cells.contains(cell))
            .unwrap();
        for cell in [road, blocked, &snapshot.river_crossing_cells[0]] {
            let (x0, x1, z0, z1) =
                terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z).unwrap();
            let target = BattlePoint::new(x0 + (x1 - x0) / 2, z0 + (z1 - z0) / 2);
            let [px, py] = camera
                .project_ground_point_on_terrain(battlefield, terrain, target, width, height)
                .unwrap();
            let picked = camera
                .ground_point_from_viewport_on_terrain(battlefield, terrain, px, py, width, height)
                .unwrap();
            assert!(picked.x_mm.abs_diff(target.x_mm) < 50);
            assert!(picked.y_mm.abs_diff(target.y_mm) < 50);
            assert_eq!(
                terrain.is_passable_at(battlefield, picked),
                terrain.cell_is_passable(cell.cell_x, cell.cell_z)
            );
        }
    }

    #[test]
    fn shader_consumes_world_geometry_and_perspective_camera_basis() {
        assert!(SHADER_SOURCE.contains("vertex_index"));
        assert!(SHADER_SOURCE.contains("world_position"));
        assert!(SHADER_SOURCE.contains("cube_normal"));
        assert!(SHADER_SOURCE.contains("vs_character"));
        assert!(SHADER_SOURCE.contains("character_palette"));
        assert!(SHADER_SOURCE.contains("vs_sky"));
        assert!(SHADER_SOURCE.contains("fs_sky"));
        assert!(SHADER_SOURCE.contains("view_z"));
        assert!(SHADER_SOURCE.contains("eye_near"));
        assert!(!SHADER_SOURCE.contains("center_zoom_elevation"));
    }
}
