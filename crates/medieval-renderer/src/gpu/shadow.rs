//! The sun's shadow map: one, fitted to the ground the camera sees.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use medieval_core::BattlefieldLocation;

use crate::{BattleRenderSnapshot, terrain::Ground};

pub(super) const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Shadows reach this far beyond the battlefield, where the nearest woods stand.
const MARGIN_MM: f32 = 45_000.0;
/// What may cast one stands no higher and lies no lower than this about the ground.
const TALLEST_MM: f32 = 19_000.0;

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct FrameUniform {
    pub(super) shadow_u: [f32; 4],
    pub(super) shadow_v: [f32; 4],
    pub(super) shadow_depth: [f32; 4],
    pub(super) params: [f32; 4],
    pub(super) field: [f32; 4],
}

/// The ground the camera sees, as far as shadows are drawn.
fn seen(snapshot: &BattleRenderSnapshot, ground: &Ground, aspect: f32) -> Vec<Vec3> {
    let camera = snapshot
        .camera
        .projection_on_terrain(snapshot.battlefield, snapshot.terrain);
    let eye = Vec3::from(camera.eye_mm);
    let (tan_x, tan_y) = if aspect >= 1.0 {
        (camera.tan_half_fov_y * aspect, camera.tan_half_fov_y)
    } else {
        (camera.tan_half_fov_y, camera.tan_half_fov_y / aspect)
    };
    let [width, depth] = ground.span();
    let floor = ground.at(snapshot.camera.target_x_mm(), snapshot.camera.target_z_mm());
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .into_iter()
        .map(|(x, y)| {
            let ray = Vec3::from(camera.forward)
                + Vec3::from(camera.right) * x * tan_x
                + Vec3::from(camera.up) * y * tan_y;
            let far = 4.0 * snapshot.camera.distance_mm();
            let reach = if ray.y < -0.01 {
                ((floor - eye.y) / ray.y).min(far)
            } else {
                far
            };
            let hit = eye + ray * reach;
            Vec3::new(
                hit.x.clamp(-MARGIN_MM, width + MARGIN_MM),
                floor,
                hit.z.clamp(-MARGIN_MM, depth + MARGIN_MM),
            )
        })
        .collect()
}

pub(super) fn frame_uniform(
    snapshot: &BattleRenderSnapshot,
    ground: &Ground,
    aspect: f32,
    seconds: f32,
    map_size: u32,
    srgb_target: bool,
    coverage: bool,
) -> FrameUniform {
    let sun = Vec3::from(snapshot.atmosphere.sun_direction());
    let right = sun.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(sun);
    let mut low = Vec3::INFINITY;
    let mut high = Vec3::NEG_INFINITY;
    for point in seen(snapshot, ground, aspect) {
        for lift in [-3_000.0, TALLEST_MM] {
            let point = point + Vec3::Y * lift;
            let at = Vec3::new(point.dot(right), point.dot(up), point.dot(sun));
            low = low.min(at);
            high = high.max(at);
        }
    }
    // Whole steps, so the map's texels stay put while the camera glides.
    let span = Vec3::new(high.x - low.x, high.y - low.y, 0.0).max_element();
    let texel = (span * 1.02 / map_size as f32).max(1.0);
    let snap = |value: f32| (value / texel).floor() * texel;
    let (left, bottom, side) = (snap(low.x), snap(low.y), texel * map_size as f32);
    // Towards the sun is nearer to it; casters outside the view still count.
    let (near, far) = (high.z + 60_000.0, low.z - 60_000.0);
    let row = |axis: Vec3, scale: f32, offset: f32| {
        [axis.x * scale, axis.y * scale, axis.z * scale, offset]
    };
    let depth = near - far;
    let (dryness, rockiness) = match snapshot.terrain.location() {
        BattlefieldLocation::MountainPass => (0.62, 1.0),
        BattlefieldLocation::ForestClearing => (0.30, 0.55),
        BattlefieldLocation::RiverFord => (0.42, 0.45),
    };
    let [width, long] = ground.span();
    let flag = |value: bool| if value { 1.0 } else { 0.0 };
    FrameUniform {
        shadow_u: row(right, 1.0 / side, -left / side),
        shadow_v: row(up, 1.0 / side, -bottom / side),
        shadow_depth: row(sun, -1.0 / depth, near / depth),
        params: [
            // Kept small, so a long battle's waves stay as fine as its first ones.
            seconds.rem_euclid(3_600.0),
            1.0 / map_size as f32,
            flag(srgb_target),
            flag(coverage),
        ],
        field: [width, long, dryness, rockiness],
    }
}

pub(super) struct ShadowMap {
    pub(super) size: u32,
    pub(super) view: wgpu::TextureView,
    pub(super) sampler: wgpu::Sampler,
}

impl ShadowMap {
    pub(super) fn new(device: &wgpu::Device, size: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Medieval sun shadows"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Self {
            size,
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("Medieval sun shadow sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AtmospherePackage, RenderViewState};
    use medieval_core::{
        BattlePoint, BattleSide, FlatBattlefield, Formation, TacticalBattle, TacticalUnit,
    };

    #[test]
    fn the_map_covers_the_seen_field_in_every_light() {
        let field = FlatBattlefield::new(100_000, 100_000);
        let battle = TacticalBattle::new(
            field,
            vec![TacticalUnit::new(
                "a",
                BattleSide::Attacker,
                1,
                BattlePoint::new(50_000, 50_000),
                Formation::Line { files: 1 },
                100,
            )],
        )
        .unwrap();
        for profile in ["clear", "overcast", "rain", "dawn", "dusk"] {
            let view = RenderViewState::fit(field)
                .with_atmosphere(AtmospherePackage::packaged().profile(profile).unwrap());
            let snapshot = BattleRenderSnapshot::capture(&battle, &view);
            let ground = Ground::new(snapshot.terrain, field);
            let frame = frame_uniform(&snapshot, &ground, 1.6, 1.0, 2_048, false, true);
            for (x, z) in [
                (0.0, 0.0),
                (100_000.0, 0.0),
                (50_000.0, 50_000.0),
                (0.0, 100_000.0),
            ] {
                for y in [0.0, 10_000.0] {
                    let on = |row: [f32; 4]| row[0] * x + row[1] * y + row[2] * z + row[3];
                    for value in [
                        on(frame.shadow_u),
                        on(frame.shadow_v),
                        on(frame.shadow_depth),
                    ] {
                        assert!((0.0..=1.0).contains(&value), "{profile}: {value}");
                    }
                }
            }
            // What is nearer to the sun has the smaller depth.
            assert!(frame.shadow_depth[1] < 0.0);
        }
    }
}
