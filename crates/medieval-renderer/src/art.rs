//! The battle's art: packs of asset-tooling kit scenes, read into meshes and textures.
//!
//! `scripts/stage-battle-kits.mjs` puts the packs beside the page (`web/battle-kits/`), which the
//! desktop bundle carries too. A pack is a plain tar of glTF scenes with their buffers and KTX2
//! (Basis Universal) textures, and a `pack.json` that names the scenes. Platform adapters hand
//! over the bytes; this module reads no files.

use std::collections::HashMap;

use basisu::{DecodeFlags, TargetFormat, Transcoder};
use glam::{Mat3, Mat4, Vec3};
use serde::Deserialize;

const BLOCK: usize = 512;

/// The packs a battle draws with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtPack {
    /// Ground, trees, bushes and rocks: every battle.
    Field,
    /// Masonry, gate and siege engines: battles with a siege.
    Castle,
    /// The soldiers: every battle.
    Army,
}

impl ArtPack {
    pub const ALL: [Self; 3] = [Self::Field, Self::Castle, Self::Army];

    /// Where the pack lies beside the page.
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::Field => "battle-kits/field.tar",
            Self::Castle => "battle-kits/castle.tar",
            Self::Army => "battle-kits/army.tar",
        }
    }
}

/// How textures lie on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Texels {
    Rgba8,
    Bc7,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ModelVertex {
    pub(crate) position: Vec3,
    pub(crate) normal: Vec3,
    pub(crate) uv: [f32; 2],
    pub(crate) color: [f32; 4],
}

#[derive(Clone, Debug)]
pub(crate) struct Image {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) texels: Texels,
    /// Largest first.
    pub(crate) levels: Vec<Vec<u8>>,
}

/// A material's images by their number in [`Art::images`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Material {
    pub(crate) name: String,
    pub(crate) color: usize,
    pub(crate) normal: Option<usize>,
    /// Occlusion, roughness and metalness.
    pub(crate) surface: Option<usize>,
    /// The normal map holds the mesh's own normals instead of tangent space ones.
    pub(crate) object_space: bool,
    /// Leaves and needles: cut out by the colour's alpha and seen from both sides.
    pub(crate) cutout: bool,
    /// A side's arms belong where the colour's alpha is full.
    pub(crate) arms: bool,
}

/// One mesh in one material.
#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub(crate) material: usize,
    pub(crate) vertices: Vec<ModelVertex>,
    pub(crate) indices: Vec<u32>,
}

/// One scene's drawn nodes in the scene's order. Interchangeable variants of a piece are nodes of
/// one scene; a tree's bark and leaves are parts of one node.
pub(crate) type Nodes = Vec<Vec<Part>>;

/// Everything read so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct Art {
    pub(crate) images: Vec<Image>,
    pub(crate) materials: Vec<Material>,
    scenes: HashMap<String, Nodes>,
}

#[derive(Deserialize)]
struct Index {
    scenes: HashMap<String, String>,
}

impl Art {
    /// Adds a pack's scenes and returns them in the order of their names.
    ///
    /// # Errors
    ///
    /// If the bytes are not a pack.
    pub(crate) fn read(&mut self, tar: &[u8], texels: Texels) -> Result<Vec<String>, String> {
        let files = unpack(tar)?;
        let index: Index = serde_json::from_slice(file(&files, "pack.json")?)
            .map_err(|error| format!("pack.json: {error}"))?;
        let mut names: Vec<_> = index.scenes.into_iter().collect();
        names.sort();
        let mut known = HashMap::new();
        for (key, path) in &names {
            let nodes = self
                .scene(&files, path, texels, &mut known)
                .map_err(|error| format!("{key}: {error}"))?;
            self.scenes.insert(key.clone(), nodes);
        }
        Ok(names.into_iter().map(|(key, _)| key).collect())
    }

    pub(crate) fn nodes(&self, key: &str) -> Option<&Nodes> {
        self.scenes.get(key)
    }

    fn scene(
        &mut self,
        files: &Files<'_>,
        path: &str,
        texels: Texels,
        known: &mut HashMap<String, usize>,
    ) -> Result<Nodes, String> {
        let gltf = gltf::Gltf::from_slice_without_validation(file(files, path)?)
            .map_err(|error| error.to_string())?;
        let buffers = gltf
            .buffers()
            .map(|buffer| match buffer.source() {
                gltf::buffer::Source::Uri(uri) => file(files, &beside(path, uri)),
                gltf::buffer::Source::Bin => Err("a buffer inside the scene".to_owned()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut worn = Vec::new();
        for material in gltf.materials() {
            worn.push(self.material(files, path, &gltf, &material, texels, known)?);
        }
        let mut nodes: Vec<(String, Vec<Part>)> = Vec::new();
        let scene = gltf.scenes().next().ok_or("no scene")?;
        let mut open: Vec<_> = scene.nodes().map(|node| (node, Mat4::IDENTITY)).collect();
        open.reverse();
        while let Some((node, parent)) = open.pop() {
            let local = Mat4::from_cols_array_2d(&node.transform().matrix());
            let place = parent * local;
            if let Some(mesh) = node.mesh() {
                let parts = mesh
                    .primitives()
                    .map(|primitive| part(&primitive, &buffers, place, &worn))
                    .collect::<Result<Vec<_>, _>>()?;
                nodes.push((node.name().unwrap_or_default().to_owned(), parts));
            }
            let children: Vec<_> = node.children().collect();
            open.extend(children.into_iter().rev().map(|child| (child, place)));
        }
        // `limestone.stretcher.10` is the eleventh variant, whatever the exporter's order.
        let number = |name: &str| {
            name.rsplit('.')
                .next()
                .and_then(|n| n.parse::<usize>().ok())
        };
        if nodes.iter().all(|(name, _)| number(name).is_some()) {
            nodes.sort_by_key(|(name, _)| number(name));
        } else {
            // One thing in several nodes.
            let parts = nodes.drain(..).flat_map(|(_, parts)| parts).collect();
            nodes.push((String::new(), parts));
        }
        Ok(nodes.into_iter().map(|(_, parts)| parts).collect())
    }

    pub(crate) fn material(
        &mut self,
        files: &Files<'_>,
        path: &str,
        gltf: &gltf::Gltf,
        material: &gltf::Material<'_>,
        texels: Texels,
        known: &mut HashMap<String, usize>,
    ) -> Result<usize, String> {
        let shown = material.pbr_metallic_roughness();
        let mut image = |texture: Option<gltf::Texture<'_>>| -> Result<Option<usize>, String> {
            let Some(texture) = texture else {
                return Ok(None);
            };
            let source = texture
                .extension_value("KHR_texture_basisu")
                .and_then(|basis| basis.get("source"))
                .and_then(serde_json::Value::as_u64)
                .ok_or("a texture is not KTX2")?;
            let uri = gltf
                .as_json()
                .images
                .get(source as usize)
                .and_then(|image| image.uri.as_deref())
                .ok_or("an image has no file")?;
            let path = beside(path, uri);
            if let Some(&image) = known.get(&path) {
                return Ok(Some(image));
            }
            let image = transcode(file(files, &path)?, texels)
                .map_err(|error| format!("{path}: {error}"))?;
            self.images.push(image);
            known.insert(path, self.images.len() - 1);
            Ok(Some(self.images.len() - 1))
        };
        let extras = material
            .extras()
            .as_ref()
            .map_or(serde_json::Value::Null, |extras| {
                serde_json::from_str(extras.get()).unwrap_or_default()
            });
        let read = Material {
            name: material.name().unwrap_or_default().to_owned(),
            color: image(shown.base_color_texture().map(|info| info.texture()))?
                .ok_or("a material without a colour map")?,
            normal: image(material.normal_texture().map(|info| info.texture()))?,
            surface: image(
                shown
                    .metallic_roughness_texture()
                    .map(|info| info.texture()),
            )?,
            object_space: extras["normalMapSpace"] == "object",
            cutout: material.alpha_mode() == gltf::material::AlphaMode::Mask,
            arms: extras["arms"] == true,
        };
        Ok(self
            .materials
            .iter()
            .position(|material| *material == read)
            .unwrap_or_else(|| {
                self.materials.push(read);
                self.materials.len() - 1
            }))
    }
}

fn part(
    primitive: &gltf::Primitive<'_>,
    buffers: &[&[u8]],
    place: Mat4,
    worn: &[usize],
) -> Result<Part, String> {
    let reader = primitive.reader(|buffer| buffers.get(buffer.index()).copied());
    let turn = Mat3::from_mat4(place).inverse().transpose();
    let positions: Vec<_> = reader.read_positions().ok_or("no positions")?.collect();
    let count = positions.len();
    let normals = reader.read_normals().ok_or("no normals")?;
    let uvs: Vec<[f32; 2]> = reader
        .read_tex_coords(0)
        .map_or_else(|| vec![[0.0; 2]; count], |uvs| uvs.into_f32().collect());
    let colors: Vec<[f32; 4]> = reader.read_colors(0).map_or_else(
        || vec![[1.0; 4]; count],
        |all| all.into_rgba_f32().collect(),
    );
    Ok(Part {
        material: primitive
            .material()
            .index()
            .and_then(|index| worn.get(index).copied())
            .ok_or("a mesh without a material")?,
        vertices: positions
            .into_iter()
            .zip(normals)
            .zip(uvs.into_iter().zip(colors))
            .map(|((position, normal), (uv, color))| ModelVertex {
                position: place.transform_point3(position.into()),
                normal: (turn * Vec3::from(normal)).normalize_or(Vec3::Y),
                uv,
                color,
            })
            .collect(),
        indices: reader
            .read_indices()
            .ok_or("no indices")?
            .into_u32()
            .collect(),
    })
}

pub(crate) type Files<'a> = HashMap<String, &'a [u8]>;

pub(crate) fn file<'a>(files: &Files<'a>, path: &str) -> Result<&'a [u8], String> {
    files
        .get(path)
        .copied()
        .ok_or_else(|| format!("the pack has no {path}"))
}

/// The files of a plain tar.
pub(crate) fn unpack(tar: &[u8]) -> Result<Files<'_>, String> {
    let mut files = Files::new();
    let mut at = 0;
    while let Some(header) = tar.get(at..at + BLOCK).filter(|header| header[0] != 0) {
        let text = |from: usize, length: usize| {
            let field = &header[from..from + length];
            let end = field.iter().position(|&byte| byte == 0).unwrap_or(length);
            String::from_utf8_lossy(&field[..end]).trim().to_owned()
        };
        let size = usize::from_str_radix(&text(124, 12), 8).map_err(|_| "not a tar".to_owned())?;
        let body = tar
            .get(at + BLOCK..at + BLOCK + size)
            .ok_or("the pack is cut short")?;
        files.insert(text(0, 100), body);
        at += BLOCK + size.next_multiple_of(BLOCK);
    }
    if files.is_empty() {
        return Err("not a tar".to_owned());
    }
    Ok(files)
}

/// `uri` as seen from the file at `base`.
pub(crate) fn beside(base: &str, uri: &str) -> String {
    let mut path: Vec<&str> = base.split('/').collect();
    path.pop();
    for step in uri.split('/') {
        match step {
            ".." => {
                path.pop();
            }
            "." => {}
            step => path.push(step),
        }
    }
    path.join("/")
}

fn transcode(bytes: &[u8], texels: Texels) -> Result<Image, String> {
    let basis =
        Transcoder::new(bytes).map_err(|error| format!("not Basis Universal: {error:?}"))?;
    let (width, height) = basis.base_dimensions();
    let target = match texels {
        Texels::Rgba8 => TargetFormat::Rgba32,
        Texels::Bc7 => TargetFormat::Bc7Rgba,
    };
    let levels = (0..basis.level_count())
        .map(|level| {
            basis
                .transcode(level, target, DecodeFlags::NONE)
                .map_err(|error| format!("level {level} does not transcode: {error:?}"))
        })
        .collect::<Result<_, _>>()?;
    Ok(Image {
        width,
        height,
        texels,
        levels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_pack_is_an_error_not_a_panic() {
        let mut art = Art::default();
        assert!(art.read(b"", Texels::Rgba8).is_err());
        assert!(art.read(&[7; 700], Texels::Rgba8).is_err());
        assert!(art.nodes("anything").is_none());
    }

    #[test]
    fn paths_are_seen_from_the_scene() {
        assert_eq!(
            beside("scenes/kit.oak/lod1.gltf", "../../resources/a.bin"),
            "resources/a.bin"
        );
    }
}
