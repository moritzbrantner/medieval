//! Battlefield atmosphere: data-driven lighting, sky, fog and precipitation
//! presentation profiles.
//!
//! Profiles are renderer-owned. `medieval-core` never sees them, so weather is
//! gameplay-neutral: it changes how a battle looks, never movement, combat,
//! visibility or morale. A battlefield location names its default profile in
//! the packaged manifest; a scenario may override it through
//! [`RenderViewState::with_atmosphere`](crate::RenderViewState::with_atmosphere).

use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use medieval_core::BattlefieldLocation;
use serde::{Deserialize, Serialize};

use crate::Camera3d;

const ATMOSPHERE_JSON: &str = include_str!("../assets/atmosphere/atmosphere.json");
/// Rain volume around the camera target: at least this half-extent...
const RAIN_MIN_HALF_EXTENT_MM: f32 = 20_000.0;
/// ...and at most this one, scaled with camera distance.
const RAIN_MAX_HALF_EXTENT_MM: f32 = 60_000.0;
const RAIN_VOLUME_HEIGHT_MM: f32 = 30_000.0;
const RAIN_STREAK_HALF_WIDTH_MM: f32 = 30.0;
/// Upper bound on streak instances a profile may request.
const MAX_PRECIPITATION_STREAKS: u32 = 4_096;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AtmosphereManifest {
    schema_version: u32,
    id: String,
    color_space: String,
    #[serde(rename = "note")]
    _note: String,
    location_defaults: LocationDefaults,
    profiles: Vec<AtmosphereProfile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocationDefaults {
    mountain_pass: String,
    forest_clearing: String,
    river_ford: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtmosphereSun {
    /// Compass angle of the sun, measured from +X towards +Z.
    pub azimuth_deg: f32,
    pub elevation_deg: f32,
    pub linear_rgb: [f32; 3],
    pub intensity: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtmosphereAmbient {
    pub linear_rgb: [f32; 3],
    pub intensity: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtmosphereSky {
    pub zenith_linear_rgb: [f32; 3],
    pub horizon_linear_rgb: [f32; 3],
    pub sun_glow: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtmosphereFog {
    pub linear_rgb: [f32; 3],
    pub density_per_km: f32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PrecipitationKind {
    Rain,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtmospherePrecipitation {
    pub kind: PrecipitationKind,
    pub streaks: u32,
    pub fall_mm_per_tick: f32,
    pub wind_mm_per_tick: f32,
    pub streak_length_mm: f32,
    pub linear_rgb: [f32; 3],
}

/// One presentation profile: sun and ambient light, sky gradient, distance
/// fog and optional precipitation particles.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtmosphereProfile {
    pub id: String,
    pub label: String,
    pub sun: AtmosphereSun,
    pub ambient: AtmosphereAmbient,
    pub sky: AtmosphereSky,
    pub fog: AtmosphereFog,
    pub precipitation: Option<AtmospherePrecipitation>,
}

impl AtmosphereProfile {
    /// Unit vector pointing from the ground towards the sun (Y up).
    #[must_use]
    pub fn sun_direction(&self) -> [f32; 3] {
        let azimuth = self.sun.azimuth_deg.to_radians();
        let elevation = self.sun.elevation_deg.to_radians();
        [
            elevation.cos() * azimuth.cos(),
            elevation.sin(),
            elevation.cos() * azimuth.sin(),
        ]
    }

    /// Precipitation streak instances this profile draws each frame.
    #[must_use]
    pub fn precipitation_streaks(&self) -> u32 {
        self.precipitation.as_ref().map_or(0, |rain| rain.streaks)
    }

    pub(crate) fn uniform(&self) -> AtmosphereUniform {
        let [sx, sy, sz] = self.sun_direction();
        let rgb4 = |rgb: [f32; 3], w: f32| [rgb[0], rgb[1], rgb[2], w];
        let scaled = |rgb: [f32; 3], k: f32| [rgb[0] * k, rgb[1] * k, rgb[2] * k];
        AtmosphereUniform {
            sun_direction_glow: [sx, sy, sz, self.sky.sun_glow],
            sun_color: rgb4(scaled(self.sun.linear_rgb, self.sun.intensity), 0.0),
            ambient_color: rgb4(scaled(self.ambient.linear_rgb, self.ambient.intensity), 0.0),
            sky_zenith: rgb4(self.sky.zenith_linear_rgb, 0.0),
            sky_horizon: rgb4(self.sky.horizon_linear_rgb, 0.0),
            // Shader distances are millimetres.
            fog: rgb4(self.fog.linear_rgb, self.fog.density_per_km / 1_000_000.0),
            precipitation: rgb4(
                self.precipitation
                    .as_ref()
                    .map_or([0.0; 3], |rain| rain.linear_rgb),
                0.0,
            ),
        }
    }

    /// Deterministic rain streak boxes (`center`, `half_extent`) for one
    /// presentation tick, placed in a volume around the camera target. Pure
    /// presentation: positions depend only on the profile, camera and tick.
    pub(crate) fn precipitation_streak_boxes(
        &self,
        camera: Camera3d,
        tick: u64,
    ) -> impl Iterator<Item = ([f32; 3], [f32; 3])> + '_ {
        let rain = self.precipitation.as_ref();
        let count = rain.map_or(0, |rain| rain.streaks);
        let half_extent =
            (camera.distance_mm() * 0.6).clamp(RAIN_MIN_HALF_EXTENT_MM, RAIN_MAX_HALF_EXTENT_MM);
        let (target_x, target_z) = (camera.target_x_mm(), camera.target_z_mm());
        // Keep the fall phase bounded so f32 precision never degrades.
        let cycle_ticks = rain.map_or(1, |rain| {
            ((RAIN_VOLUME_HEIGHT_MM / rain.fall_mm_per_tick.max(1.0)).round() as u64).max(1)
        });
        let phase = (tick % cycle_ticks) as f32 / cycle_ticks as f32;
        (0..count).filter_map(move |index| {
            let rain = rain?;
            let [u, v, w] = streak_hash(index);
            let fall = (w + phase).fract();
            let y = RAIN_VOLUME_HEIGHT_MM * (1.0 - fall);
            let drift = fall * RAIN_VOLUME_HEIGHT_MM / rain.fall_mm_per_tick.max(1.0)
                * rain.wind_mm_per_tick;
            let x = target_x + (u * 2.0 - 1.0) * half_extent + drift;
            let z = target_z + (v * 2.0 - 1.0) * half_extent;
            Some((
                [x, y, z],
                [
                    RAIN_STREAK_HALF_WIDTH_MM,
                    rain.streak_length_mm / 2.0,
                    RAIN_STREAK_HALF_WIDTH_MM,
                ],
            ))
        })
    }
}

/// Three stable pseudo-random fractions per streak index.
fn streak_hash(index: u32) -> [f32; 3] {
    let mut state = u64::from(index)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(0xD1B5_4A32_D192_ED03);
    std::array::from_fn(|_| {
        state ^= state >> 33;
        state = state.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        state ^= state >> 29;
        (state >> 40) as f32 / (1u64 << 24) as f32
    })
}

/// Shader-side atmosphere block (`AtmosphereUniform` in battlefield.wgsl).
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct AtmosphereUniform {
    pub(crate) sun_direction_glow: [f32; 4],
    pub(crate) sun_color: [f32; 4],
    pub(crate) ambient_color: [f32; 4],
    pub(crate) sky_zenith: [f32; 4],
    pub(crate) sky_horizon: [f32; 4],
    /// Fog colour and density per millimetre.
    pub(crate) fog: [f32; 4],
    pub(crate) precipitation: [f32; 4],
}

/// The packaged atmosphere profiles and battlefield defaults.
#[derive(Debug)]
pub struct AtmospherePackage {
    profiles: Vec<AtmosphereProfile>,
    /// Profile index per `BattlefieldLocation::ALL` entry.
    location_defaults: [usize; 3],
}

impl AtmospherePackage {
    /// The packaged manifest, validated once.
    ///
    /// # Panics
    /// If the checked-in manifest violates its contract (covered by tests).
    #[must_use]
    pub fn packaged() -> &'static Self {
        static PACKAGE: OnceLock<AtmospherePackage> = OnceLock::new();
        PACKAGE.get_or_init(|| {
            Self::parse(ATMOSPHERE_JSON)
                .expect("packaged atmosphere manifest must satisfy its checked-in contract")
        })
    }

    fn parse(json: &str) -> Result<Self, String> {
        let manifest: AtmosphereManifest = serde_json::from_str(json)
            .map_err(|error| format!("invalid packaged atmosphere manifest: {error}"))?;
        if manifest.schema_version != 1
            || manifest.id != "medieval-atmosphere-package"
            || manifest.color_space != "linear"
        {
            return Err("unsupported packaged atmosphere contract".to_owned());
        }
        if manifest.profiles.is_empty() {
            return Err("atmosphere package needs at least one profile".to_owned());
        }
        for (index, profile) in manifest.profiles.iter().enumerate() {
            validate_profile(profile)?;
            if manifest.profiles[..index]
                .iter()
                .any(|other| other.id == profile.id)
            {
                return Err(format!("duplicate atmosphere profile {}", profile.id));
            }
        }
        let index_of = |id: &str| {
            manifest
                .profiles
                .iter()
                .position(|profile| profile.id == id)
                .ok_or_else(|| format!("location default names unknown profile {id}"))
        };
        let defaults = &manifest.location_defaults;
        let location_defaults = BattlefieldLocation::ALL.map(|location| match location {
            BattlefieldLocation::MountainPass => defaults.mountain_pass.as_str(),
            BattlefieldLocation::ForestClearing => defaults.forest_clearing.as_str(),
            BattlefieldLocation::RiverFord => defaults.river_ford.as_str(),
        });
        Ok(Self {
            location_defaults: [
                index_of(location_defaults[0])?,
                index_of(location_defaults[1])?,
                index_of(location_defaults[2])?,
            ],
            profiles: manifest.profiles,
        })
    }

    #[must_use]
    pub fn profiles(&self) -> &[AtmosphereProfile] {
        &self.profiles
    }

    #[must_use]
    pub fn profile(&self, id: &str) -> Option<&AtmosphereProfile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    /// The profile a battlefield location presents unless a scenario
    /// overrides it.
    #[must_use]
    pub fn default_for(&self, location: BattlefieldLocation) -> &AtmosphereProfile {
        let slot = BattlefieldLocation::ALL
            .iter()
            .position(|candidate| *candidate == location)
            .expect("every battlefield location is listed in ALL");
        &self.profiles[self.location_defaults[slot]]
    }

    /// Deterministic visual fixture metadata for every profile, in package
    /// order. Screenshot and smoke checks compare against this instead of
    /// pixels.
    #[must_use]
    pub fn fixtures(&self) -> Vec<AtmosphereFixture> {
        self.profiles
            .iter()
            .map(|profile| {
                let round = |value: f32| (value * 10_000.0).round() / 10_000.0;
                AtmosphereFixture {
                    profile_id: profile.id.clone(),
                    label: profile.label.clone(),
                    default_for_locations: BattlefieldLocation::ALL
                        .into_iter()
                        .filter(|location| self.default_for(*location).id == profile.id)
                        .collect(),
                    sun_direction: profile.sun_direction().map(round),
                    fog_density_per_km: profile.fog.density_per_km,
                    precipitation: profile.precipitation.as_ref().map(|rain| rain.kind),
                    precipitation_streaks: profile.precipitation_streaks(),
                }
            })
            .collect()
    }
}

/// Stable, serialisable description of one profile's visual fixture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AtmosphereFixture {
    pub profile_id: String,
    pub label: String,
    pub default_for_locations: Vec<BattlefieldLocation>,
    pub sun_direction: [f32; 3],
    pub fog_density_per_km: f32,
    pub precipitation: Option<PrecipitationKind>,
    pub precipitation_streaks: u32,
}

impl AtmosphereFixture {
    /// The fixture of a single profile.
    #[must_use]
    pub fn of(profile: &AtmosphereProfile) -> Self {
        AtmospherePackage::packaged()
            .fixtures()
            .into_iter()
            .find(|fixture| fixture.profile_id == profile.id)
            .expect("fixtures cover every packaged profile")
    }
}

fn validate_profile(profile: &AtmosphereProfile) -> Result<(), String> {
    let id = &profile.id;
    let unit_colors = [
        profile.sun.linear_rgb,
        profile.ambient.linear_rgb,
        profile.sky.zenith_linear_rgb,
        profile.sky.horizon_linear_rgb,
        profile.fog.linear_rgb,
    ]
    .into_iter()
    .chain(profile.precipitation.as_ref().map(|rain| rain.linear_rgb));
    for color in unit_colors {
        if color.iter().any(|c| !(0.0..=1.0).contains(c)) {
            return Err(format!("profile {id} has a colour outside 0..1"));
        }
    }
    if !(0.0..=2.0).contains(&profile.sun.intensity)
        || !(0.0..=2.0).contains(&profile.ambient.intensity)
        || !(0.0..=1.0).contains(&profile.sky.sun_glow)
    {
        return Err(format!("profile {id} has a light intensity out of range"));
    }
    if !(0.0..=90.0).contains(&profile.sun.elevation_deg) {
        return Err(format!("profile {id} sun must be at or above the horizon"));
    }
    if !(0.0..=50.0).contains(&profile.fog.density_per_km) {
        return Err(format!("profile {id} fog density out of range"));
    }
    if let Some(rain) = &profile.precipitation
        && (rain.streaks == 0
            || rain.streaks > MAX_PRECIPITATION_STREAKS
            || rain.fall_mm_per_tick <= 0.0
            || rain.streak_length_mm <= 0.0)
    {
        return Err(format!("profile {id} precipitation out of range"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use medieval_core::FlatBattlefield;

    #[test]
    fn packaged_profiles_cover_the_approved_weather_set() {
        let package = AtmospherePackage::packaged();
        let ids: Vec<_> = package.profiles().iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["clear", "overcast", "rain", "dawn", "dusk"]);
        for profile in package.profiles() {
            let [x, y, z] = profile.sun_direction();
            assert!(((x * x + y * y + z * z) - 1.0).abs() < 1e-5);
            assert!(y >= 0.0);
        }
        assert_eq!(
            package.profile("rain").unwrap().precipitation_streaks(),
            900
        );
        assert!(package.profile("missing").is_none());
    }

    #[test]
    fn battlefield_locations_name_their_default_profile() {
        let package = AtmospherePackage::packaged();
        assert_eq!(
            package.default_for(BattlefieldLocation::MountainPass).id,
            "clear"
        );
        assert_eq!(
            package.default_for(BattlefieldLocation::ForestClearing).id,
            "overcast"
        );
        assert_eq!(
            package.default_for(BattlefieldLocation::RiverFord).id,
            "dawn"
        );
    }

    #[test]
    fn manifest_contract_rejects_unknown_defaults_and_duplicates() {
        let duplicate = ATMOSPHERE_JSON.replacen("\"id\": \"overcast\"", "\"id\": \"clear\"", 1);
        assert!(
            AtmospherePackage::parse(&duplicate)
                .unwrap_err()
                .contains("duplicate")
        );
        let unknown =
            ATMOSPHERE_JSON.replacen("\"riverFord\": \"dawn\"", "\"riverFord\": \"fog\"", 1);
        assert!(
            AtmospherePackage::parse(&unknown)
                .unwrap_err()
                .contains("unknown profile")
        );
        let below = ATMOSPHERE_JSON.replacen("\"elevationDeg\": 12.0", "\"elevationDeg\": -6.0", 1);
        assert!(
            AtmospherePackage::parse(&below)
                .unwrap_err()
                .contains("horizon")
        );
    }

    #[test]
    fn rain_streaks_are_deterministic_and_fall_with_the_tick() {
        let package = AtmospherePackage::packaged();
        let rain = package.profile("rain").unwrap();
        let camera = Camera3d::fit(FlatBattlefield::new(120_000, 80_000));
        let first: Vec<_> = rain.precipitation_streak_boxes(camera, 40).collect();
        assert_eq!(first.len(), 900);
        assert_eq!(
            first,
            rain.precipitation_streak_boxes(camera, 40)
                .collect::<Vec<_>>()
        );
        let later: Vec<_> = rain.precipitation_streak_boxes(camera, 41).collect();
        assert_ne!(first, later);
        for ([x, y, z], _) in &first {
            assert!((0.0..=RAIN_VOLUME_HEIGHT_MM).contains(y));
            assert!((x - camera.target_x_mm()).abs() <= RAIN_MAX_HALF_EXTENT_MM * 1.5);
            assert!((z - camera.target_z_mm()).abs() <= RAIN_MAX_HALF_EXTENT_MM);
        }
        let clear = package.profile("clear").unwrap();
        assert_eq!(clear.precipitation_streak_boxes(camera, 40).count(), 0);
    }

    #[test]
    fn clear_profile_keeps_the_previous_fixed_lighting() {
        let uniform = AtmospherePackage::packaged()
            .profile("clear")
            .unwrap()
            .uniform();
        let legacy = [0.35_f32, 0.82, 0.45];
        let norm = legacy.iter().map(|c| c * c).sum::<f32>().sqrt();
        for (axis, value) in legacy.iter().enumerate() {
            assert!((uniform.sun_direction_glow[axis] - value / norm).abs() < 0.01);
        }
        assert!((uniform.ambient_color[0] - 0.48).abs() < 1e-6);
    }
}
