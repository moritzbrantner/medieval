use std::collections::BTreeMap;

use bytemuck::{Pod, Zeroable};
use serde::Deserialize;

use crate::soldier_motion::{BodyPlan, JOINT_LEFT_LEG, JOINT_RIGHT_LEG, LimbBounds, SoldierRig};

const SOLDIER_OBJ: &str = include_str!("../assets/characters/soldier.obj");
const ARCHER_OBJ: &str = include_str!("../assets/characters/archer.obj");
const KNIGHT_OBJ: &str = include_str!("../assets/characters/knight.obj");
const MATERIALS_JSON: &str = include_str!("../assets/characters/materials.json");
const HORSE_OBJ: &str = include_str!("../assets/cavalry/horse.obj");
const RIDER_OBJ: &str = include_str!("../assets/cavalry/rider.obj");
const CAVALRY_JSON: &str = include_str!("../assets/cavalry/cavalry.json");
const MATERIAL_ROLES: [&str; 7] = [
    "cloth-primary",
    "cloth-secondary",
    "skin",
    "leather",
    "wood",
    "steel",
    "string",
];

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct CharacterVertex {
    pub(crate) position_role: [f32; 4],
    pub(crate) normal_padding: [f32; 4],
    /// Rigid skin: joint index, sole-lift weight (1 at the sole, 0 at the hip).
    pub(crate) skin: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct CharacterPaletteUniform {
    pub(crate) colors: [[f32; 4]; 14],
}

#[derive(Debug)]
pub(crate) struct CharacterMeshAsset {
    pub(crate) vertices: Vec<CharacterVertex>,
    pub(crate) rig: SoldierRig,
}

/// The character package that draws core `Knights` units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CavalryPackage {
    /// The packaged horse-and-rider mount.
    HorseAndRider,
    /// The cavalry package failed validation; knights are drawn on foot with
    /// the infantry knight package. Battle state is unaffected.
    InfantryKnightFallback { reason: String },
}

impl CavalryPackage {
    /// The package compiled into this renderer build.
    #[must_use]
    pub fn packaged() -> Self {
        static PACKAGED: std::sync::OnceLock<CavalryPackage> = std::sync::OnceLock::new();
        PACKAGED
            .get_or_init(|| match CharacterAssetPack::load() {
                Ok(pack) => pack.cavalry_package,
                Err(reason) => Self::InfantryKnightFallback { reason },
            })
            .clone()
    }

    #[must_use]
    pub const fn id(&self) -> &'static str {
        match self {
            Self::HorseAndRider => "horse-and-rider",
            Self::InfantryKnightFallback { .. } => "infantry-knight-fallback",
        }
    }
}

pub(crate) struct CharacterAssetPack {
    pub(crate) soldier: CharacterMeshAsset,
    pub(crate) archer: CharacterMeshAsset,
    /// Horse and rider, or the infantry knight when the cavalry package is invalid.
    pub(crate) cavalry: CharacterMeshAsset,
    pub(crate) cavalry_package: CavalryPackage,
    pub(crate) palette: CharacterPaletteUniform,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CavalryManifest {
    schema_version: u32,
    recipe_version: String,
    mount: CavalryMountEntry,
    rider: CavalryRiderEntry,
}

#[derive(Deserialize)]
struct CavalryMountEntry {
    bindings: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CavalryRiderEntry {
    seat_mm: [f32; 3],
    bindings: BTreeMap<String, String>,
}

/// One packaged OBJ, its material bindings, and where its origin sits in the
/// combined character's bind space.
struct MeshSource<'a> {
    obj: &'a str,
    bindings: &'a BTreeMap<String, String>,
    offset: [f32; 3],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MaterialManifest {
    schema_version: u32,
    recipe_version: String,
    palettes: Vec<MaterialPalette>,
    bindings: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MaterialPalette {
    id: String,
    materials: Vec<MaterialEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MaterialEntry {
    id: String,
    base_color_srgb8: [u8; 4],
}

impl CharacterAssetPack {
    pub(crate) fn load() -> Result<Self, String> {
        let manifest: MaterialManifest = serde_json::from_str(MATERIALS_JSON)
            .map_err(|error| format!("invalid packaged character material manifest: {error}"))?;
        if manifest.schema_version != 1 || manifest.recipe_version != "1" {
            return Err("unsupported packaged character material contract".to_owned());
        }
        let palette = CharacterPaletteUniform {
            colors: palette_colors(&manifest)?,
        };
        let infantry = |archetype, obj| -> Result<CharacterMeshAsset, String> {
            let source = MeshSource {
                obj,
                bindings: binding(&manifest, archetype)?,
                offset: [0.0; 3],
            };
            load_character_mesh(archetype, BodyPlan::Humanoid, &[source], None)
        };
        let soldier = infantry("soldier", SOLDIER_OBJ)?;
        let archer = infantry("archer", ARCHER_OBJ)?;
        let knight = infantry("knight", KNIGHT_OBJ)?;
        let (cavalry, cavalry_package) = match load_cavalry(HORSE_OBJ, RIDER_OBJ, CAVALRY_JSON) {
            Ok(cavalry) => (cavalry, CavalryPackage::HorseAndRider),
            Err(reason) => (knight, CavalryPackage::InfantryKnightFallback { reason }),
        };
        Ok(Self {
            soldier,
            archer,
            cavalry,
            cavalry_package,
            palette,
        })
    }

    pub(crate) fn rigs(&self) -> [SoldierRig; 3] {
        [
            self.soldier.rig.clone(),
            self.archer.rig.clone(),
            self.cavalry.rig.clone(),
        ]
    }
}

/// The horse-and-rider package: one rigid-part character whose rider sits on
/// the saddle seat, so a mounted soldier stays a single GPU instance.
fn load_cavalry(horse: &str, rider: &str, manifest: &str) -> Result<CharacterMeshAsset, String> {
    let manifest: CavalryManifest = serde_json::from_str(manifest)
        .map_err(|error| format!("invalid packaged cavalry manifest: {error}"))?;
    if manifest.schema_version != 1 || manifest.recipe_version != "1" {
        return Err("unsupported packaged cavalry contract".to_owned());
    }
    let seat = manifest.rider.seat_mm;
    load_character_mesh(
        "cavalry",
        BodyPlan::Mount,
        &[
            MeshSource {
                obj: horse,
                bindings: &manifest.mount.bindings,
                offset: [0.0; 3],
            },
            MeshSource {
                obj: rider,
                bindings: &manifest.rider.bindings,
                offset: seat,
            },
        ],
        Some(seat),
    )
}

fn binding<'a>(
    manifest: &'a MaterialManifest,
    archetype: &str,
) -> Result<&'a BTreeMap<String, String>, String> {
    manifest
        .bindings
        .get(archetype)
        .ok_or_else(|| format!("character material manifest is missing {archetype} bindings"))
}

fn palette_colors(manifest: &MaterialManifest) -> Result<[[f32; 4]; 14], String> {
    let mut colors = [[0.0; 4]; 14];
    for (side_index, palette_id) in ["burgundy", "azure"].iter().enumerate() {
        let palette = manifest
            .palettes
            .iter()
            .find(|palette| palette.id == *palette_id)
            .ok_or_else(|| {
                format!("character material manifest is missing {palette_id} palette")
            })?;
        for (role_index, role) in MATERIAL_ROLES.iter().enumerate() {
            let material = palette
                .materials
                .iter()
                .find(|material| material.id == *role)
                .ok_or_else(|| {
                    format!("character palette {palette_id} is missing material role {role}")
                })?;
            colors[side_index * MATERIAL_ROLES.len() + role_index] = material
                .base_color_srgb8
                .map(|channel| f32::from(channel) / 255.0);
        }
    }
    Ok(colors)
}

fn load_character_mesh(
    archetype: &str,
    plan: BodyPlan,
    sources: &[MeshSource<'_>],
    seat: Option<[f32; 3]>,
) -> Result<CharacterMeshAsset, String> {
    let mut vertices = Vec::new();
    let mut limbs = LimbBounds {
        seat,
        ..LimbBounds::default()
    };
    for source in sources {
        let asset = three_d_formats::load_obj(source.obj.as_bytes())
            .map_err(|error| format!("invalid packaged {archetype} geometry: {error}"))?;
        for asset_mesh in asset.meshes() {
            let group = asset_mesh
                .name()
                .ok_or_else(|| format!("{archetype} mesh has no material-bound name"))?;
            let material = source
                .bindings
                .get(group)
                .ok_or_else(|| format!("{archetype} mesh {group} has no material binding"))?;
            let role = material_role(material)?;
            let joint = plan
                .joint_for_group(group)
                .ok_or_else(|| format!("{archetype} mesh {group} has no rig joint"))?;
            let first_vertex = vertices.len();
            let [dx, dy, dz] = source.offset;
            for primitive in asset_mesh.primitives() {
                let mesh = primitive.mesh();
                for triangle_index in 0..mesh.triangle_count() {
                    let triangle = mesh
                        .triangle(triangle_index)
                        .expect("validated mesh triangle exists");
                    let normal = mesh.triangle_normal(triangle_index).ok_or_else(|| {
                        format!("{archetype} mesh {group} contains a degenerate triangle")
                    })?;
                    for index in triangle.0 {
                        let point = mesh.vertices()[index as usize];
                        vertices.push(CharacterVertex {
                            position_role: [point.x + dx, point.y + dy, point.z + dz, role as f32],
                            normal_padding: [normal.x, normal.y, normal.z, 0.0],
                            skin: [joint as f32, 0.0, 0.0, 0.0],
                        });
                    }
                }
            }
            if let Some(limb) = plan.limb_for_group(group) {
                limbs.joints[limb] = vertices[first_vertex..]
                    .iter()
                    .map(|vertex| {
                        let [x, y, z, _] = vertex.position_role;
                        ([x, y, z], [x, y, z])
                    })
                    .reduce(|(min, max), (point, _)| {
                        (
                            std::array::from_fn(|axis| min[axis].min(point[axis])),
                            std::array::from_fn(|axis| max[axis].max(point[axis])),
                        )
                    });
            }
        }
    }
    if vertices.is_empty() {
        return Err(format!("{archetype} packaged asset contains no triangles"));
    }
    let rig = SoldierRig::from_limb_bounds(archetype, plan, limbs)?;
    let leg_length = rig.leg_length_mm();
    for vertex in &mut vertices {
        let joint = vertex.skin[0] as usize;
        if joint == JOINT_LEFT_LEG || joint == JOINT_RIGHT_LEG {
            vertex.skin[1] = (1.0 - vertex.position_role[1] / leg_length).clamp(0.0, 1.0);
        }
    }
    Ok(CharacterMeshAsset { vertices, rig })
}

fn material_role(material: &str) -> Result<usize, String> {
    MATERIAL_ROLES
        .iter()
        .position(|candidate| *candidate == material)
        .ok_or_else(|| format!("unsupported character material role {material}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_character_assets_are_valid_and_distinct() {
        let assets = CharacterAssetPack::load().unwrap();
        assert_eq!(assets.soldier.vertices.len(), 328 * 3);
        assert_eq!(assets.archer.vertices.len(), 320 * 3);
        // 27 rigid boxes: 15 horse parts and 12 rider parts.
        assert_eq!(assets.cavalry.vertices.len(), 27 * 12 * 3);
        assert_eq!(assets.cavalry_package, CavalryPackage::HorseAndRider);
        assert_eq!(CavalryPackage::packaged(), CavalryPackage::HorseAndRider);
        assert_ne!(assets.soldier.vertices, assets.archer.vertices);
    }

    #[test]
    fn cavalry_package_is_a_mount_with_a_seated_rider() {
        let cavalry = load_cavalry(HORSE_OBJ, RIDER_OBJ, CAVALRY_JSON).unwrap();
        let joint_of = |vertex: &CharacterVertex| vertex.skin[0] as usize;
        let max_y = |joint: usize| {
            cavalry
                .vertices
                .iter()
                .filter(|vertex| joint_of(vertex) == joint)
                .map(|vertex| vertex.position_role[1])
                .fold(f32::MIN, f32::max)
        };
        // Rider parts sit above the saddle; hind legs end at the horse's hip.
        assert!(max_y(crate::soldier_motion::JOINT_TORSO) > 3_000.0);
        assert_eq!(cavalry.rig.leg_length_mm(), 820.0);
        // Every horse and rider part is bound to a joint and a material role.
        assert!(cavalry.vertices.iter().all(|vertex| joint_of(vertex) < 6));
        // Forelegs live in front of the hind legs (+Z is the body front).
        let mean_z = |joint: usize| {
            let zs: Vec<f32> = cavalry
                .vertices
                .iter()
                .filter(|vertex| joint_of(vertex) == joint)
                .map(|vertex| vertex.position_role[2])
                .collect();
            zs.iter().sum::<f32>() / zs.len() as f32
        };
        assert!(mean_z(crate::soldier_motion::JOINT_LEFT_ARM) > 400.0);
        assert!(mean_z(JOINT_LEFT_LEG) < -400.0);
    }

    #[test]
    fn invalid_cavalry_packages_are_rejected_for_the_infantry_fallback() {
        let missing_binding =
            CAVALRY_JSON.replace("\"saddle\": \"leather\"", "\"unused\": \"leather\"");
        assert!(
            load_cavalry(HORSE_OBJ, RIDER_OBJ, &missing_binding)
                .unwrap_err()
                .contains("saddle has no material binding")
        );
        let no_foreleg = HORSE_OBJ.replace("g fore-left-leg", "g barrel");
        assert!(
            load_cavalry(&no_foreleg, RIDER_OBJ, CAVALRY_JSON)
                .unwrap_err()
                .contains("missing its left arm or foreleg")
        );
        assert!(load_cavalry(HORSE_OBJ, RIDER_OBJ, "{}").is_err());
        assert!(load_cavalry("", RIDER_OBJ, CAVALRY_JSON).is_err());
    }

    #[test]
    fn faction_palettes_come_from_packaged_material_contract() {
        let assets = CharacterAssetPack::load().unwrap();
        assert_eq!(
            assets.palette.colors[0],
            [116.0 / 255.0, 34.0 / 255.0, 48.0 / 255.0, 1.0]
        );
        assert_eq!(
            assets.palette.colors[7],
            [43.0 / 255.0, 78.0 / 255.0, 132.0 / 255.0, 1.0]
        );
    }
}
