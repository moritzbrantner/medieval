//! Presentation-only vegetation for core forest cells.
//!
//! `medieval-core` owns forest truth: which cells are forest and what that
//! means for movement and ranged cover. This module only decorates those cells
//! with trees. Trees carry no collision and are never read back by the core.
//!
//! Each forest cell becomes one cluster of jittered trees. Placement depends
//! only on the terrain, battlefield and cell, so a stable scene input always
//! produces the same forest. Per frame, whole clusters are frustum culled and
//! assigned one level of detail from their distance to the camera.

use medieval_core::{BattlePoint, FlatBattlefield, TacticalTerrain, TacticalTerrainCell};

use crate::{
    Camera3d,
    camera::CameraProjection,
    gpu::GpuWorldInstance,
    terrain::{terrain_cell_bounds_mm, terrain_height_mm},
};

/// Trees per cell side; each cell holds `TREE_SLOTS_PER_AXIS²` trees.
const TREE_SLOTS_PER_AXIS: u32 = 4;
/// Maximum jitter from the slot centre, as a fraction of the slot span.
const TREE_JITTER_FRACTION: f32 = 0.3;
/// Clusters closer than this draw full layered trees.
const NEAR_LOD_MAX_DISTANCE_MM: f32 = 60_000.0;
/// Clusters closer than this (and not near) draw one crown per tree.
const MID_LOD_MAX_DISTANCE_MM: f32 = 150_000.0;
/// Far clusters keep one tree per 2x2 slot block with a widened crown.
const FAR_LOD_CROWN_SCALE: f32 = 1.6;
/// Trunk and three tapered crown tiers; mid trees draw two parts, far ones one.
const NEAR_PARTS_PER_TREE: usize = 4;
const TRUNK_MATERIAL: f32 = 17.0;
const FOLIAGE_MATERIAL: f32 = 5.0;
/// Aspect assumed before the first frame reports its viewport.
pub(crate) const DEFAULT_VIEWPORT_ASPECT: f32 = 16.0 / 9.0;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum VegetationLod {
    Near,
    Mid,
    Far,
}

#[derive(Copy, Clone, Debug, PartialEq)]
struct Tree {
    x: f32,
    ground_y: f32,
    z: f32,
    crown_width: f32,
    height: f32,
    tint: f32,
    /// Survives far-LOD thinning.
    far: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct VegetationCluster {
    cell: TacticalTerrainCell,
    center: [f32; 3],
    radius: f32,
    trees: Vec<Tree>,
}

/// Work done by one vegetation selection.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct VegetationStats {
    pub clusters: u32,
    pub culled_clusters: u32,
    pub near_clusters: u32,
    pub mid_clusters: u32,
    pub far_clusters: u32,
    pub trees: u32,
    pub drawn_trees: u32,
    pub instances: u32,
}

/// Trees projected from core forest cells, grouped per cell.
#[derive(Clone, Debug, PartialEq)]
pub struct VegetationLayer {
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    cells: Vec<TacticalTerrainCell>,
    clusters: Vec<VegetationCluster>,
}

impl VegetationLayer {
    /// Projects forest cells into tree clusters. Cells outside the grid are
    /// skipped; duplicates are drawn once.
    #[must_use]
    pub fn project(
        terrain: TacticalTerrain,
        battlefield: FlatBattlefield,
        cells: &[TacticalTerrainCell],
    ) -> Self {
        let mut ordered = cells.to_vec();
        ordered.sort_by_key(|cell| (cell.cell_z, cell.cell_x));
        ordered.dedup();
        let clusters = ordered
            .iter()
            .filter_map(|cell| cluster(terrain, battlefield, *cell))
            .collect();
        Self {
            terrain,
            battlefield,
            cells: cells.to_vec(),
            clusters,
        }
    }

    pub(crate) fn matches(
        &self,
        terrain: TacticalTerrain,
        battlefield: FlatBattlefield,
        cells: &[TacticalTerrainCell],
    ) -> bool {
        self.terrain == terrain && self.battlefield == battlefield && self.cells == cells
    }

    #[must_use]
    pub fn tree_count(&self) -> usize {
        self.clusters
            .iter()
            .map(|cluster| cluster.trees.len())
            .sum()
    }

    /// Selects visible clusters for `camera` without keeping the instances.
    #[must_use]
    pub fn stats(&self, camera: Camera3d, viewport_aspect: f32) -> VegetationStats {
        self.select_into(camera, viewport_aspect, &mut Vec::new())
    }

    pub(crate) fn select_into(
        &self,
        camera: Camera3d,
        viewport_aspect: f32,
        out: &mut Vec<GpuWorldInstance>,
    ) -> VegetationStats {
        let projection = camera.projection_on_terrain(self.battlefield, self.terrain);
        let frustum = Frustum::new(projection, viewport_aspect);
        let mut stats = VegetationStats::default();
        let start = out.len();
        for cluster in &self.clusters {
            stats.clusters += 1;
            stats.trees += cluster.trees.len() as u32;
            let Some(lod) = frustum.lod(cluster.center, cluster.radius) else {
                stats.culled_clusters += 1;
                continue;
            };
            match lod {
                VegetationLod::Near => stats.near_clusters += 1,
                VegetationLod::Mid => stats.mid_clusters += 1,
                VegetationLod::Far => stats.far_clusters += 1,
            }
            for tree in &cluster.trees {
                let before = out.len();
                tree.emit(lod, out);
                stats.drawn_trees += u32::from(out.len() > before);
            }
        }
        stats.instances = (out.len() - start) as u32;
        stats
    }

    /// Upper bound of instances one selection can emit.
    pub(crate) fn max_instances(&self) -> usize {
        self.tree_count() * NEAR_PARTS_PER_TREE
    }
}

impl Tree {
    fn foliage(&self, level: f32, width: f32, half_height: f32) -> GpuWorldInstance {
        GpuWorldInstance {
            center_material: [
                self.x,
                self.ground_y + self.height * level,
                self.z,
                FOLIAGE_MATERIAL,
            ],
            half_extent_routed: [
                self.crown_width * width,
                self.height * half_height,
                self.crown_width * width,
                0.0,
            ],
            visual: [0.0, 0.0, self.tint, 0.0],
        }
    }

    fn trunk(&self, half_height: f32) -> GpuWorldInstance {
        GpuWorldInstance {
            center_material: [
                self.x,
                self.ground_y + self.height * half_height,
                self.z,
                TRUNK_MATERIAL,
            ],
            half_extent_routed: [
                self.crown_width * 0.12,
                self.height * half_height,
                self.crown_width * 0.12,
                0.0,
            ],
            visual: [0.0; 4],
        }
    }

    fn emit(&self, lod: VegetationLod, out: &mut Vec<GpuWorldInstance>) {
        match lod {
            VegetationLod::Near => out.extend([
                self.trunk(0.39),
                self.foliage(0.57, 1.0, 0.29),
                self.foliage(0.78, 0.77, 0.25),
                self.foliage(0.96, 0.51, 0.21),
            ]),
            VegetationLod::Mid => {
                out.extend([self.trunk(0.30), self.foliage(0.64, 1.0, 0.36)]);
            }
            VegetationLod::Far if self.far => {
                out.push(self.foliage(0.55, FAR_LOD_CROWN_SCALE, 0.45));
            }
            VegetationLod::Far => {}
        }
    }
}

fn cluster(
    terrain: TacticalTerrain,
    battlefield: FlatBattlefield,
    cell: TacticalTerrainCell,
) -> Option<VegetationCluster> {
    let (x0, x1, z0, z1) = terrain_cell_bounds_mm(battlefield, cell.cell_x, cell.cell_z)?;
    if x1 <= x0 || z1 <= z0 {
        return None;
    }
    let span_x = (x1 - x0) as f32 / TREE_SLOTS_PER_AXIS as f32;
    let span_z = (z1 - z0) as f32 / TREE_SLOTS_PER_AXIS as f32;
    let mut trees = Vec::with_capacity((TREE_SLOTS_PER_AXIS * TREE_SLOTS_PER_AXIS) as usize);
    for slot_z in 0..TREE_SLOTS_PER_AXIS {
        for slot_x in 0..TREE_SLOTS_PER_AXIS {
            let slot = slot_z * TREE_SLOTS_PER_AXIS + slot_x;
            let random = |salt: u32| unit_hash(cell, slot, salt);
            let jitter = |salt: u32| (random(salt) * 2.0 - 1.0) * TREE_JITTER_FRACTION;
            let x = (x0 as f32 + span_x * (slot_x as f32 + 0.5 + jitter(0)))
                .clamp(x0 as f32, x1 as f32);
            let z = (z0 as f32 + span_z * (slot_z as f32 + 0.5 + jitter(1)))
                .clamp(z0 as f32, z1 as f32);
            let ground_y =
                terrain_height_mm(terrain, battlefield, BattlePoint::new(x as u32, z as u32))
                    as f32;
            let crown_width =
                (span_x.min(span_z) * 0.42).clamp(350.0, 1_600.0) * (0.8 + 0.4 * random(2));
            let height = (crown_width * (3.0 + 0.8 * random(3))).clamp(1_900.0, 6_500.0);
            trees.push(Tree {
                x,
                ground_y,
                z,
                crown_width,
                height,
                tint: random(4),
                far: slot_x % 2 == 0 && slot_z % 2 == 0,
            });
        }
    }
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for tree in &trees {
        let reach = tree.crown_width * FAR_LOD_CROWN_SCALE;
        let low = [tree.x - reach, tree.ground_y, tree.z - reach];
        let high = [
            tree.x + reach,
            tree.ground_y + tree.height * 1.2,
            tree.z + reach,
        ];
        for axis in 0..3 {
            min[axis] = min[axis].min(low[axis]);
            max[axis] = max[axis].max(high[axis]);
        }
    }
    let center = [0, 1, 2].map(|axis| (min[axis] + max[axis]) / 2.0);
    let radius = (0..3)
        .map(|axis| (max[axis] - min[axis]) / 2.0)
        .map(|half| half * half)
        .sum::<f32>()
        .sqrt();
    Some(VegetationCluster {
        cell,
        center,
        radius,
        trees,
    })
}

/// Deterministic value in `[0, 1)` for one tree attribute (SplitMix64).
fn unit_hash(cell: TacticalTerrainCell, slot: u32, salt: u32) -> f32 {
    let mut value = (u64::from(cell.cell_x) << 40)
        ^ (u64::from(cell.cell_z) << 20)
        ^ (u64::from(slot) << 4)
        ^ u64::from(salt);
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^= value >> 31;
    (value >> 40) as f32 / (1u64 << 24) as f32
}

/// Camera view volume for sphere culling; shared with battle VFX.
pub(crate) struct Frustum {
    projection: CameraProjection,
    tan_half_x: f32,
    sec_half_x: f32,
    sec_half_y: f32,
}

impl Frustum {
    pub(crate) fn new(projection: CameraProjection, viewport_aspect: f32) -> Self {
        let tan_half_y = projection.tan_half_fov_y;
        let tan_half_x = tan_half_y * viewport_aspect.max(0.1);
        Self {
            projection,
            tan_half_x,
            sec_half_x: (1.0 + tan_half_x * tan_half_x).sqrt(),
            sec_half_y: (1.0 + tan_half_y * tan_half_y).sqrt(),
        }
    }

    /// Distance from the eye to the sphere's surface, or `None` when the
    /// sphere is outside the view volume.
    pub(crate) fn visible_distance(&self, center: [f32; 3], radius: f32) -> Option<f32> {
        let p = &self.projection;
        let offset = [0, 1, 2].map(|axis| center[axis] - p.eye_mm[axis]);
        let dot = |axis: [f32; 3]| (0..3).map(|i| offset[i] * axis[i]).sum::<f32>();
        let depth = dot(p.forward);
        if depth < p.near_mm - radius || depth > p.far_mm + radius {
            return None;
        }
        if dot(p.right).abs() - depth * self.tan_half_x > radius * self.sec_half_x
            || dot(p.up).abs() - depth * p.tan_half_fov_y > radius * self.sec_half_y
        {
            return None;
        }
        Some((dot(offset).sqrt() - radius).max(0.0))
    }

    /// `None` when the sphere is outside the view volume.
    fn lod(&self, center: [f32; 3], radius: f32) -> Option<VegetationLod> {
        let distance = self.visible_distance(center, radius)?;
        Some(if distance < NEAR_LOD_MAX_DISTANCE_MM {
            VegetationLod::Near
        } else if distance < MID_LOD_MAX_DISTANCE_MM {
            VegetationLod::Mid
        } else {
            VegetationLod::Far
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use medieval_core::{BattlefieldLocation, TacticalGroundCover};

    fn field() -> FlatBattlefield {
        FlatBattlefield::new(100_000, 80_000)
    }

    fn forest() -> (TacticalTerrain, VegetationLayer) {
        let terrain = TacticalTerrain::for_location(BattlefieldLocation::ForestClearing);
        (
            terrain,
            VegetationLayer::project(terrain, field(), terrain.forest_cells()),
        )
    }

    fn camera_at(target: [f32; 2], distance_mm: f32) -> Camera3d {
        let mut camera = Camera3d::fit(field());
        camera.pan_ground(
            field(),
            target[0] - camera.target_x_mm(),
            target[1] - camera.target_z_mm(),
        );
        camera.dolly(field(), camera.distance_mm() / distance_mm);
        camera
    }

    #[test]
    fn placement_is_stable_and_stays_inside_core_forest_cells() {
        let (terrain, layer) = forest();
        assert_eq!(
            layer,
            VegetationLayer::project(terrain, field(), terrain.forest_cells())
        );
        assert_eq!(
            layer.tree_count(),
            terrain.forest_cells().len() * (TREE_SLOTS_PER_AXIS * TREE_SLOTS_PER_AXIS) as usize
        );
        for cluster in &layer.clusters {
            assert_eq!(
                terrain.cell_ground_cover(cluster.cell.cell_x, cluster.cell.cell_z),
                TacticalGroundCover::Forest
            );
            let (x0, x1, z0, z1) =
                terrain_cell_bounds_mm(field(), cluster.cell.cell_x, cluster.cell.cell_z).unwrap();
            for tree in &cluster.trees {
                assert!((x0 as f32..=x1 as f32).contains(&tree.x));
                assert!((z0 as f32..=z1 as f32).contains(&tree.z));
                assert!(tree.height > tree.crown_width);
            }
        }
        // Trees are jittered rather than laid out on a visible grid.
        let xs: Vec<f32> = layer.clusters[0].trees.iter().map(|tree| tree.x).collect();
        assert_ne!(xs[0] - xs[4], 0.0);
    }

    #[test]
    fn cells_are_the_only_forest_input() {
        let terrain = TacticalTerrain::for_location(BattlefieldLocation::ForestClearing);
        let empty = VegetationLayer::project(terrain, field(), &[]);
        assert_eq!(empty.tree_count(), 0);
        let cell = TacticalTerrainCell {
            cell_x: 7,
            cell_z: 7,
        };
        let outside = TacticalTerrainCell {
            cell_x: 8,
            cell_z: 0,
        };
        let layer = VegetationLayer::project(terrain, field(), &[cell, cell, outside]);
        assert_eq!(layer.clusters.len(), 1);
        assert_eq!(layer.clusters[0].cell, cell);
    }

    #[test]
    fn close_clusters_draw_full_trees_and_far_clusters_thin_out() {
        let (_, layer) = forest();
        let cluster = &layer.clusters[0];
        let (x0, x1, z0, z1) =
            terrain_cell_bounds_mm(field(), cluster.cell.cell_x, cluster.cell.cell_z).unwrap();
        let center = [(x0 + x1) as f32 / 2.0, (z0 + z1) as f32 / 2.0];

        let near = layer.stats(camera_at(center, 20_000.0), DEFAULT_VIEWPORT_ASPECT);
        assert!(near.near_clusters >= 1);
        assert!(
            near.culled_clusters >= 1,
            "a close view culls distant stands"
        );

        let far = layer.stats(camera_at(center, 500_000.0), DEFAULT_VIEWPORT_ASPECT);
        assert_eq!(far.culled_clusters, 0);
        assert_eq!(far.far_clusters, far.clusters);
        assert_eq!(far.drawn_trees, far.trees / 4);
        assert_eq!(far.instances, far.drawn_trees);

        let mut out = Vec::new();
        let near_stats = layer.select_into(
            camera_at(center, 20_000.0),
            DEFAULT_VIEWPORT_ASPECT,
            &mut out,
        );
        assert_eq!(out.len(), near_stats.instances as usize);
        assert!(out.len() <= layer.max_instances());
        // 16 trees per cluster: four parts near, two mid; far keeps four
        // single-crown trees.
        let full_parts = near_stats.near_clusters as usize * 16 * 4
            + near_stats.mid_clusters as usize * 16 * 2
            + near_stats.far_clusters as usize * 4;
        assert_eq!(out.len(), full_parts);
        assert_eq!(out[0].center_material[3], TRUNK_MATERIAL);
        assert!(
            out[1..4]
                .iter()
                .all(|part| part.center_material[3] == FOLIAGE_MATERIAL)
        );
    }

    #[test]
    fn frustum_rejects_clusters_behind_or_beside_the_view() {
        let projection = Camera3d::fit(field()).projection_on_terrain(
            field(),
            TacticalTerrain::for_location(BattlefieldLocation::ForestClearing),
        );
        let frustum = Frustum::new(projection, DEFAULT_VIEWPORT_ASPECT);
        let ahead = [0, 1, 2].map(|axis| projection.eye_mm[axis] + projection.forward[axis] * 1e5);
        assert!(frustum.lod(ahead, 1_000.0).is_some());
        let behind = [0, 1, 2].map(|axis| projection.eye_mm[axis] - projection.forward[axis] * 1e5);
        assert!(frustum.lod(behind, 1_000.0).is_none());
        let beside = [0, 1, 2].map(|axis| {
            projection.eye_mm[axis] + projection.forward[axis] * 1e4 + projection.right[axis] * 1e5
        });
        assert!(frustum.lod(beside, 1_000.0).is_none());
        // A large enough sphere reaches back into view.
        assert!(frustum.lod(beside, 1e5).is_some());
    }
}
