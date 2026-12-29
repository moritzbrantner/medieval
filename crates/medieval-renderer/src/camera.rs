use medieval_core::{BattlePoint, FlatBattlefield, TacticalTerrain};

use crate::terrain::{Ground, ground_height_mm};

const DEFAULT_FOV_Y_RADIANS: f32 = std::f32::consts::FRAC_PI_4;
const DEFAULT_PITCH_RADIANS: f32 = 0.872_664_63;
const DEFAULT_YAW_RADIANS: f32 = 0.0;
const FIT_DISTANCE_MARGIN: f32 = 1.35;
const MIN_DISTANCE_FRACTION: f32 = 0.04;
const MAX_DISTANCE_FRACTION: f32 = 5.0;
const MIN_PAN_STEP_FRACTION: f32 = 0.01;
const MAX_PAN_STEP_FRACTION: f32 = 0.1;
const NEAR_PLANE_MM: f32 = 100.0;
const TERRAIN_PICK_EPSILON_MM: f32 = 1.0;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ViewportRay {
    pub origin_mm: [f32; 3],
    pub direction: [f32; 3],
}

/// Renderer-owned perspective tactical camera.
///
/// Ground X remains world X, ground Y becomes world Z, and world Y is
/// reserved for terrain/soldier elevation. Camera state never enters
/// `medieval-core`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Camera3d {
    target_x_mm: f32,
    target_z_mm: f32,
    distance_mm: f32,
    yaw_radians: f32,
    pitch_radians: f32,
    fov_y_radians: f32,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct CameraProjection {
    pub eye_mm: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    pub tan_half_fov_y: f32,
    pub near_mm: f32,
    pub far_mm: f32,
}

impl Camera3d {
    #[must_use]
    pub fn fit(battlefield: FlatBattlefield) -> Self {
        let max_span = battlefield.width_mm.max(battlefield.depth_mm) as f32;
        let half_span = max_span / 2.0;
        let distance_mm = half_span / (DEFAULT_FOV_Y_RADIANS / 2.0).tan() * FIT_DISTANCE_MARGIN;
        Self {
            target_x_mm: battlefield.width_mm as f32 / 2.0,
            target_z_mm: battlefield.depth_mm as f32 / 2.0,
            distance_mm,
            yaw_radians: DEFAULT_YAW_RADIANS,
            pitch_radians: DEFAULT_PITCH_RADIANS,
            fov_y_radians: DEFAULT_FOV_Y_RADIANS,
        }
    }

    /// Opens a field battle around the formations, rather than making the
    /// entire (mostly empty) battlefield occupy the first view. The regular
    /// Fit Camera command still shows the full playable field. This is purely
    /// presentation framing; no movement or visibility rule uses the camera.
    #[must_use]
    pub fn frame_armies<I>(battlefield: FlatBattlefield, positions: I) -> Self
    where
        I: IntoIterator<Item = BattlePoint>,
    {
        let mut camera = Self::fit(battlefield);
        let mut bounds: Option<(u32, u32, u32, u32)> = None;
        for position in positions {
            bounds = Some(match bounds {
                Some((min_x, max_x, min_z, max_z)) => (
                    min_x.min(position.x_mm),
                    max_x.max(position.x_mm),
                    min_z.min(position.y_mm),
                    max_z.max(position.y_mm),
                ),
                None => (position.x_mm, position.x_mm, position.y_mm, position.y_mm),
            });
        }
        let Some((min_x, max_x, min_z, max_z)) = bounds else {
            return camera;
        };
        camera.target_x_mm = (min_x as f32 + max_x as f32) / 2.0;
        camera.target_z_mm = (min_z as f32 + max_z as f32) / 2.0;

        let battlefield_span = battlefield.width_mm.max(battlefield.depth_mm).max(1) as f32;
        let formation_span = (max_x - min_x).max(max_z - min_z) as f32;
        // Leave space for frontage, movement arrows and formations at both
        // extremes. Fixed bounds prevent a single unit from opening at a
        // disorienting close-up or a wide battle from being clipped.
        let framing_fraction = (formation_span / battlefield_span * 1.15).clamp(0.68, 0.9);
        camera.distance_mm *= framing_fraction;
        camera
    }

    #[must_use]
    pub const fn target_x_mm(self) -> f32 {
        self.target_x_mm
    }

    #[must_use]
    pub const fn target_z_mm(self) -> f32 {
        self.target_z_mm
    }

    #[must_use]
    pub const fn distance_mm(self) -> f32 {
        self.distance_mm
    }

    #[must_use]
    pub const fn yaw_radians(self) -> f32 {
        self.yaw_radians
    }

    #[must_use]
    pub const fn pitch_radians(self) -> f32 {
        self.pitch_radians
    }

    #[must_use]
    pub const fn fov_y_radians(self) -> f32 {
        self.fov_y_radians
    }

    pub fn pan_ground(&mut self, battlefield: FlatBattlefield, delta_x_mm: f32, delta_z_mm: f32) {
        self.target_x_mm = (self.target_x_mm + delta_x_mm).clamp(0.0, battlefield.width_mm as f32);
        self.target_z_mm = (self.target_z_mm + delta_z_mm).clamp(0.0, battlefield.depth_mm as f32);
    }

    pub fn dolly(&mut self, battlefield: FlatBattlefield, factor: f32) {
        let max_span = battlefield.width_mm.max(battlefield.depth_mm) as f32;
        let min_distance = (max_span * MIN_DISTANCE_FRACTION).max(1.0);
        let max_distance = (max_span * MAX_DISTANCE_FRACTION).max(min_distance);
        self.distance_mm = (self.distance_mm / factor).clamp(min_distance, max_distance);
    }

    #[must_use]
    pub fn pan_step_mm(self, battlefield: FlatBattlefield) -> f32 {
        let max_span = battlefield.width_mm.max(battlefield.depth_mm) as f32;
        let min_step = (max_span * MIN_PAN_STEP_FRACTION).max(1.0);
        let max_step = (max_span * MAX_PAN_STEP_FRACTION).max(min_step);
        (self.distance_mm * 0.04).clamp(min_step, max_step)
    }

    #[must_use]
    pub fn project_world_point(
        self,
        battlefield: FlatBattlefield,
        world_position_mm: [f32; 3],
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<[f32; 2]> {
        self.project_world_point_on_terrain(
            battlefield,
            TacticalTerrain::battlefield_foundation(),
            world_position_mm,
            viewport_width_px,
            viewport_height_px,
        )
    }

    #[must_use]
    pub fn project_world_point_on_terrain(
        self,
        battlefield: FlatBattlefield,
        terrain: TacticalTerrain,
        world_position_mm: [f32; 3],
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<[f32; 2]> {
        if !world_position_mm.into_iter().all(f32::is_finite)
            || !valid_viewport(viewport_width_px, viewport_height_px)
        {
            return None;
        }
        let projection = self.projection_on_terrain(battlefield, terrain);
        let relative = sub(world_position_mm, projection.eye_mm);
        let view_x = dot(relative, projection.right);
        let view_y = dot(relative, projection.up);
        let view_z = dot(relative, projection.forward);
        if view_z <= projection.near_mm || view_z >= projection.far_mm {
            return None;
        }
        let (tan_half_x, tan_half_y) = viewport_tangents(
            projection.tan_half_fov_y,
            viewport_width_px,
            viewport_height_px,
        );
        let ndc_x = view_x / (view_z * tan_half_x);
        let ndc_y = view_y / (view_z * tan_half_y);
        if !ndc_x.is_finite() || !ndc_y.is_finite() {
            return None;
        }
        Some([
            (ndc_x + 1.0) * viewport_width_px / 2.0,
            (1.0 - ndc_y) * viewport_height_px / 2.0,
        ])
    }

    #[must_use]
    pub fn project_ground_point(
        self,
        battlefield: FlatBattlefield,
        point: BattlePoint,
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<[f32; 2]> {
        self.project_ground_point_on_terrain(
            battlefield,
            TacticalTerrain::battlefield_foundation(),
            point,
            viewport_width_px,
            viewport_height_px,
        )
    }

    #[must_use]
    pub fn project_ground_point_on_terrain(
        self,
        battlefield: FlatBattlefield,
        terrain: TacticalTerrain,
        point: BattlePoint,
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<[f32; 2]> {
        self.project_world_point_on_terrain(
            battlefield,
            terrain,
            [
                point.x_mm as f32,
                ground_height_mm(terrain, battlefield, point),
                point.y_mm as f32,
            ],
            viewport_width_px,
            viewport_height_px,
        )
    }

    #[must_use]
    pub fn viewport_ray(
        self,
        battlefield: FlatBattlefield,
        x_px: f32,
        y_px: f32,
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<ViewportRay> {
        self.viewport_ray_on_terrain(
            battlefield,
            TacticalTerrain::battlefield_foundation(),
            x_px,
            y_px,
            viewport_width_px,
            viewport_height_px,
        )
    }

    #[must_use]
    pub fn viewport_ray_on_terrain(
        self,
        battlefield: FlatBattlefield,
        terrain: TacticalTerrain,
        x_px: f32,
        y_px: f32,
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<ViewportRay> {
        if ![x_px, y_px].into_iter().all(f32::is_finite)
            || !valid_viewport(viewport_width_px, viewport_height_px)
        {
            return None;
        }
        let projection = self.projection_on_terrain(battlefield, terrain);
        let ndc_x = x_px / viewport_width_px * 2.0 - 1.0;
        let ndc_y = 1.0 - y_px / viewport_height_px * 2.0;
        let (tan_half_x, tan_half_y) = viewport_tangents(
            projection.tan_half_fov_y,
            viewport_width_px,
            viewport_height_px,
        );
        let direction = normalize(add(
            projection.forward,
            add(
                scale(projection.right, ndc_x * tan_half_x),
                scale(projection.up, ndc_y * tan_half_y),
            ),
        ))?;
        Some(ViewportRay {
            origin_mm: projection.eye_mm,
            direction,
        })
    }

    /// Intersects the renderer-owned viewport ray with the deterministic
    /// renderer terrain surface. Platform adapters continue to supply only
    /// physical viewport coordinates and receive a ground-space `BattlePoint`.
    #[must_use]
    pub fn ground_point_from_viewport(
        self,
        battlefield: FlatBattlefield,
        x_px: f32,
        y_px: f32,
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<BattlePoint> {
        self.ground_point_from_viewport_on_terrain(
            battlefield,
            TacticalTerrain::battlefield_foundation(),
            x_px,
            y_px,
            viewport_width_px,
            viewport_height_px,
        )
    }

    #[must_use]
    pub fn ground_point_from_viewport_on_terrain(
        self,
        battlefield: FlatBattlefield,
        terrain: TacticalTerrain,
        x_px: f32,
        y_px: f32,
        viewport_width_px: f32,
        viewport_height_px: f32,
    ) -> Option<BattlePoint> {
        let ray = self.viewport_ray_on_terrain(
            battlefield,
            terrain,
            x_px,
            y_px,
            viewport_width_px,
            viewport_height_px,
        )?;
        let hit = ground_hit(&Ground::new(terrain, battlefield), ray)?;
        terrain_point_from_world(battlefield, hit[0], hit[1])
    }

    #[must_use]
    pub(crate) fn projection_on_terrain(
        self,
        battlefield: FlatBattlefield,
        terrain: TacticalTerrain,
    ) -> CameraProjection {
        let cos_pitch = self.pitch_radians.cos();
        let target_point = BattlePoint::new(
            self.target_x_mm
                .round()
                .clamp(0.0, battlefield.width_mm as f32) as u32,
            self.target_z_mm
                .round()
                .clamp(0.0, battlefield.depth_mm as f32) as u32,
        );
        let target = [
            self.target_x_mm,
            ground_height_mm(terrain, battlefield, target_point),
            self.target_z_mm,
        ];
        let offset = [
            self.yaw_radians.sin() * cos_pitch * self.distance_mm,
            self.pitch_radians.sin() * self.distance_mm,
            self.yaw_radians.cos() * cos_pitch * self.distance_mm,
        ];
        let eye = add(target, offset);
        let forward = normalize(sub(target, eye)).expect("camera eye and target are distinct");
        let right = normalize(cross(forward, [0.0, 1.0, 0.0]))
            .expect("tactical camera pitch never aligns with world up");
        let up = cross(right, forward);
        let max_span = battlefield.width_mm.max(battlefield.depth_mm) as f32;
        CameraProjection {
            eye_mm: eye,
            right,
            up,
            forward,
            tan_half_fov_y: (self.fov_y_radians / 2.0).tan(),
            near_mm: NEAR_PLANE_MM,
            far_mm: self.distance_mm * 2.0 + max_span * 8.0,
        }
    }
}

/// The view volume, for leaving out what the camera cannot see.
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
}

/// The first point of the drawn ground on the battlefield that a ray meets, as x and z.
fn ground_hit(ground: &Ground, ray: ViewportRay) -> Option<[f32; 2]> {
    /// Fine enough not to step over a river bank.
    const STEP_MM: f64 = 400.0;
    let [width, depth] = ground.span();
    if width <= 0.0 || depth <= 0.0 {
        return None;
    }
    let [origin, direction] = [ray.origin_mm, ray.direction].map(|vector| vector.map(f64::from));
    let at = |distance: f64| -> [f64; 3] {
        std::array::from_fn(|axis| origin[axis] + direction[axis] * distance)
    };
    // Where the ray is over the battlefield, and no higher than its highest ground.
    let mut enter = 0.0_f64;
    let mut leave = f64::INFINITY;
    let highest = f64::from(ground.highest()) + 1.0;
    for (axis, low, high) in [
        (0, 0.0, f64::from(width)),
        (1, -10_000.0, highest),
        (2, 0.0, f64::from(depth)),
    ] {
        let margin = f64::from(TERRAIN_PICK_EPSILON_MM);
        let (low, high) = (low - margin, high + margin);
        if direction[axis].abs() <= f64::EPSILON {
            if origin[axis] < low || origin[axis] > high {
                return None;
            }
            continue;
        }
        let first = (low - origin[axis]) / direction[axis];
        let second = (high - origin[axis]) / direction[axis];
        enter = enter.max(first.min(second));
        leave = leave.min(first.max(second));
    }
    if leave < enter || !leave.is_finite() {
        return None;
    }
    let above = |distance: f64| {
        let [x, y, z] = at(distance);
        y - f64::from(ground.at(x as f32, z as f32))
    };
    let mut before = enter;
    // The battlefield's edge itself can be what the ray meets first.
    if above(enter) > 0.0 {
        loop {
            let next = (before + STEP_MM).min(leave);
            if above(next) <= 0.0 {
                let mut hit = next;
                for _ in 0..24 {
                    let middle = (before + hit) / 2.0;
                    if above(middle) > 0.0 {
                        before = middle;
                    } else {
                        hit = middle;
                    }
                }
                before = hit;
                break;
            }
            if next >= leave {
                return None;
            }
            before = next;
        }
    }
    let [x, _, z] = at(before);
    Some([x as f32, z as f32])
}

fn terrain_point_from_world(
    battlefield: FlatBattlefield,
    world_x_mm: f32,
    world_z_mm: f32,
) -> Option<BattlePoint> {
    let x_mm = tolerant_battlefield_coordinate(world_x_mm, battlefield.width_mm)?;
    let z_mm = tolerant_battlefield_coordinate(world_z_mm, battlefield.depth_mm)?;
    Some(BattlePoint::new(x_mm, z_mm))
}

fn tolerant_battlefield_coordinate(coordinate_mm: f32, span_mm: u32) -> Option<u32> {
    let span = span_mm as f32;
    if !coordinate_mm.is_finite()
        || coordinate_mm < -TERRAIN_PICK_EPSILON_MM
        || coordinate_mm > span + TERRAIN_PICK_EPSILON_MM
    {
        return None;
    }
    Some(coordinate_mm.clamp(0.0, span).round() as u32)
}

fn valid_viewport(width: f32, height: f32) -> bool {
    width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0
}

fn viewport_tangents(base_tan_half_fov: f32, width: f32, height: f32) -> (f32, f32) {
    let aspect = width / height;
    if aspect >= 1.0 {
        (base_tan_half_fov * aspect, base_tan_half_fov)
    } else {
        (base_tan_half_fov, base_tan_half_fov / aspect)
    }
}

fn add(left: [f32; 3], right: [f32; 3]) -> [f32; 3] {
    [left[0] + right[0], left[1] + right[1], left[2] + right[2]]
}

fn sub(left: [f32; 3], right: [f32; 3]) -> [f32; 3] {
    [left[0] - right[0], left[1] - right[1], left[2] - right[2]]
}

fn scale(vector: [f32; 3], factor: f32) -> [f32; 3] {
    [vector[0] * factor, vector[1] * factor, vector[2] * factor]
}

fn dot(left: [f32; 3], right: [f32; 3]) -> f32 {
    left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
}

fn cross(left: [f32; 3], right: [f32; 3]) -> [f32; 3] {
    [
        left[1] * right[2] - left[2] * right[1],
        left[2] * right[0] - left[0] * right[2],
        left[0] * right[1] - left[1] * right[0],
    ]
}

fn normalize(vector: [f32; 3]) -> Option<[f32; 3]> {
    let length_squared = dot(vector, vector);
    if !length_squared.is_finite() || length_squared <= f32::EPSILON {
        return None;
    }
    Some(scale(vector, length_squared.sqrt().recip()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terrain_height_mm(
        terrain: TacticalTerrain,
        battlefield: FlatBattlefield,
        point: BattlePoint,
    ) -> f32 {
        ground_height_mm(terrain, battlefield, point)
    }

    #[test]
    fn opening_camera_centers_both_armies_and_keeps_the_full_field_fit_available() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let full = Camera3d::fit(battlefield);
        let positions = [
            BattlePoint::new(16_000, 18_000),
            BattlePoint::new(82_000, 77_000),
        ];
        let opening = Camera3d::frame_armies(battlefield, positions);
        assert_eq!(opening.target_x_mm(), 49_000.0);
        assert_eq!(opening.target_z_mm(), 47_500.0);
        assert!(opening.distance_mm() < full.distance_mm());
        assert!(opening.distance_mm() > full.distance_mm() * 0.65);
        for position in positions {
            let pixel = opening
                .project_ground_point(battlefield, position, 1_200.0, 1_200.0)
                .unwrap();
            assert!((0.0..=1_200.0).contains(&pixel[0]));
            assert!((0.0..=1_200.0).contains(&pixel[1]));
        }
        assert_eq!(Camera3d::frame_armies(battlefield, []), full);
    }

    #[test]
    fn projected_ground_point_round_trips_through_the_terrain_ray() {
        let battlefield = FlatBattlefield::new(100_000, 80_000);
        let camera = Camera3d::fit(battlefield);
        let point = BattlePoint::new(34_000, 61_000);
        let pixel = camera
            .project_ground_point(battlefield, point, 1_600.0, 900.0)
            .unwrap();
        let round_trip = camera
            .ground_point_from_viewport(battlefield, pixel[0], pixel[1], 1_600.0, 900.0)
            .unwrap();
        let dx = i64::from(round_trip.x_mm) - i64::from(point.x_mm);
        let dy = i64::from(round_trip.y_mm) - i64::from(point.y_mm);
        assert!(dx.abs() <= 2);
        assert!(dy.abs() <= 2);
    }

    #[test]
    fn zero_height_perimeter_ground_point_round_trips() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let camera = Camera3d::fit(battlefield);
        let point = BattlePoint::new(50_000, 95_000);
        assert_eq!(
            terrain_height_mm(
                TacticalTerrain::battlefield_foundation(),
                battlefield,
                point
            ),
            0.0
        );
        let pixel = camera
            .project_ground_point(battlefield, point, 1_600.0, 900.0)
            .unwrap();
        let round_trip = camera
            .ground_point_from_viewport(battlefield, pixel[0], pixel[1], 1_600.0, 900.0)
            .unwrap();
        let dx = i64::from(round_trip.x_mm) - i64::from(point.x_mm);
        let dy = i64::from(round_trip.y_mm) - i64::from(point.y_mm);
        assert!(dx.abs() <= 2);
        assert!(dy.abs() <= 2);
    }

    #[test]
    fn horizontal_pick_tolerance_does_not_shift_top_surface_round_trip() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let camera = Camera3d::fit(battlefield);
        let point = BattlePoint::new(55_000, 45_000);
        let pixel = camera
            .project_ground_point(battlefield, point, 1_600.0, 900.0)
            .unwrap();
        assert_eq!(
            camera.ground_point_from_viewport(battlefield, pixel[0], pixel[1], 1_600.0, 900.0,),
            Some(point)
        );
    }

    #[test]
    fn exact_battlefield_boundary_round_trips_with_pick_tolerance() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let camera = Camera3d::fit(battlefield);
        let point = BattlePoint::new(0, 2_500);
        let pixel = camera
            .project_ground_point(battlefield, point, 1_600.0, 900.0)
            .unwrap();
        let round_trip = camera
            .ground_point_from_viewport(battlefield, pixel[0], pixel[1], 1_600.0, 900.0)
            .unwrap();
        assert!(i64::from(round_trip.x_mm).abs() <= 1);
        assert!((i64::from(round_trip.y_mm) - i64::from(point.y_mm)).abs() <= 2);
    }

    #[test]
    fn close_center_ray_hits_the_visible_height_step() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let mut camera = Camera3d::fit(battlefield);
        camera.pan_ground(battlefield, 0.0, -37_500.0);
        camera.dolly(battlefield, 100.0);
        let target = BattlePoint::new(50_000, 12_500);
        let hit = camera
            .ground_point_from_viewport(battlefield, 500.0, 500.0, 1_000.0, 1_000.0)
            .unwrap();
        assert!((i64::from(hit.x_mm) - i64::from(target.x_mm)).abs() <= 2);
        assert!((i64::from(hit.y_mm) - i64::from(target.y_mm)).abs() <= 2);
    }

    #[test]
    fn center_viewport_ray_hits_the_elevated_camera_target() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let camera = Camera3d::fit(battlefield);
        let target = BattlePoint::new(50_000, 50_000);
        assert!(
            terrain_height_mm(
                TacticalTerrain::battlefield_foundation(),
                battlefield,
                target
            ) > 0.0
        );
        assert_eq!(
            camera.ground_point_from_viewport(battlefield, 500.0, 500.0, 1_000.0, 1_000.0),
            Some(target)
        );
    }

    #[test]
    fn selected_terrain_controls_projection_and_ground_picking() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let terrain =
            TacticalTerrain::for_location(medieval_core::BattlefieldLocation::ForestClearing);
        let camera = Camera3d::fit(battlefield);
        let point = BattlePoint::new(50_000, 50_000);
        let pixel = camera
            .project_ground_point_on_terrain(battlefield, terrain, point, 1_600.0, 900.0)
            .unwrap();
        let round_trip = camera
            .ground_point_from_viewport_on_terrain(
                battlefield,
                terrain,
                pixel[0],
                pixel[1],
                1_600.0,
                900.0,
            )
            .unwrap();
        assert!((i64::from(round_trip.x_mm) - i64::from(point.x_mm)).abs() <= 2);
        assert!((i64::from(round_trip.y_mm) - i64::from(point.y_mm)).abs() <= 2);
    }

    #[test]
    fn fit_keeps_battlefield_corners_visible_on_portrait_viewports() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let camera = Camera3d::fit(battlefield);
        for point in [
            BattlePoint::new(0, 0),
            BattlePoint::new(100_000, 0),
            BattlePoint::new(0, 100_000),
            BattlePoint::new(100_000, 100_000),
        ] {
            let [x, y] = camera
                .project_ground_point(battlefield, point, 300.0, 1_000.0)
                .unwrap();
            assert!((0.0..=300.0).contains(&x));
            assert!((0.0..=1_000.0).contains(&y));
        }
    }

    #[test]
    fn elevation_changes_perspective_projection() {
        let battlefield = FlatBattlefield::new(100_000, 100_000);
        let camera = Camera3d::fit(battlefield);
        let point = BattlePoint::new(50_000, 50_000);
        let terrain_y = terrain_height_mm(
            TacticalTerrain::battlefield_foundation(),
            battlefield,
            point,
        );
        let ground = camera
            .project_world_point(
                battlefield,
                [50_000.0, terrain_y, 50_000.0],
                1_000.0,
                1_000.0,
            )
            .unwrap();
        let elevated = camera
            .project_world_point(
                battlefield,
                [50_000.0, terrain_y + 1_800.0, 50_000.0],
                1_000.0,
                1_000.0,
            )
            .unwrap();
        assert_eq!(elevated[0], ground[0]);
        assert_ne!(elevated[1], ground[1]);
    }

    #[test]
    fn pan_and_dolly_remain_bounded_by_the_battlefield() {
        let battlefield = FlatBattlefield::new(100_000, 80_000);
        let mut camera = Camera3d::fit(battlefield);
        let fit_distance = camera.distance_mm();
        camera.pan_ground(battlefield, 1_000_000.0, -1_000_000.0);
        assert_eq!(camera.target_x_mm(), 100_000.0);
        assert_eq!(camera.target_z_mm(), 0.0);
        camera.dolly(battlefield, 100.0);
        assert!(camera.distance_mm() < fit_distance);
        assert!(camera.distance_mm() >= 1.0);
    }

    #[test]
    fn small_battlefield_pan_step_has_ordered_bounds() {
        let battlefield = FlatBattlefield::new(2_000, 3_000);
        let camera = Camera3d::fit(battlefield);
        let step = camera.pan_step_mm(battlefield);
        assert!(step.is_finite());
        assert!((30.0..=300.0).contains(&step));
    }
}
