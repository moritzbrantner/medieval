//! Kit pieces on the GPU: one shared mesh buffer, a bind group per material, and instances grouped
//! by piece.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use super::filled_buffer;
use crate::{
    art::{Art, Image, Material, ModelVertex, Nodes, Part, Texels},
    figures::Army,
};

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub(super) struct GpuModelVertex {
    position: [f32; 3],
    normal: [i8; 4],
    uv: [f32; 2],
    color: [u8; 4],
}

impl From<&ModelVertex> for GpuModelVertex {
    fn from(vertex: &ModelVertex) -> Self {
        let small = |value: f32| (value.clamp(-1.0, 1.0) * 127.0).round() as i8;
        let normal = vertex.normal;
        Self {
            position: vertex.position.to_array(),
            normal: [small(normal.x), small(normal.y), small(normal.z), 0],
            uv: vertex.uv,
            color: vertex
                .color
                .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8),
        }
    }
}

/// One drawn copy of a piece.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct ModelInstance {
    /// From the model's metres to the world's millimetres, by rows.
    pub(crate) rows: [[f32; 4]; 3],
    pub(crate) tint: [f32; 4],
    /// Heraldry code or -1, how much a cloth waves, a phase.
    pub(crate) look: [f32; 4],
}

impl ModelInstance {
    /// `place` takes the model's metres to world millimetres.
    pub(crate) fn new(place: Mat4) -> Self {
        let rows = place.transpose().to_cols_array_2d();
        Self {
            rows: [rows[0], rows[1], rows[2]],
            tint: [1.0; 4],
            look: [-1.0, 0.0, 0.0, 0.0],
        }
    }

    pub(crate) fn tinted(mut self, tint: [f32; 3]) -> Self {
        self.tint = [tint[0], tint[1], tint[2], 1.0];
        self
    }

    /// A cloth in the arms of `heraldry`, waving.
    pub(crate) fn cloth(mut self, heraldry: u32, waves: f32, phase: f32) -> Self {
        self.look = [heraldry as f32, waves, phase, 0.0];
        self
    }
}

/// A piece in the [`ModelLibrary`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PieceId(usize);

/// Instances by piece; keeps its buffers from frame to frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct Batches(Vec<Vec<ModelInstance>>);

impl Batches {
    pub(crate) fn clear(&mut self) {
        self.0.iter_mut().for_each(Vec::clear);
    }

    pub(crate) fn push(&mut self, piece: PieceId, instance: ModelInstance) {
        if self.0.len() <= piece.0 {
            self.0.resize_with(piece.0 + 1, Vec::new);
        }
        self.0[piece.0].push(instance);
    }

    #[cfg(test)]
    pub(crate) fn of(&self, piece: PieceId) -> &[ModelInstance] {
        self.0.get(piece.0).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.iter().map(Vec::len).sum()
    }
}

/// Names to pieces, apart from the GPU so scenes can be laid out without one.
#[derive(Clone, Debug, Default)]
pub(crate) struct Catalog {
    names: HashMap<String, Vec<PieceId>>,
    count: usize,
}

impl Catalog {
    fn enter(&mut self, name: &str, variants: usize) {
        let first = self.count;
        self.count += variants;
        self.names
            .insert(name.to_owned(), (first..self.count).map(PieceId).collect());
    }

    /// The variants of a piece; none while its pack is not loaded.
    pub(crate) fn variants(&self, name: &str) -> &[PieceId] {
        self.names.get(name).map_or(&[], Vec::as_slice)
    }

    /// The variant for a place, repeating beyond the last.
    pub(crate) fn variant(&self, name: &str, number: usize) -> Option<PieceId> {
        let variants = self.variants(name);
        variants.get(number % variants.len().max(1)).copied()
    }

    #[cfg(test)]
    pub(crate) fn of_names(names: &[(&str, usize)]) -> Self {
        let mut catalog = Self::default();
        for (name, variants) in names {
            catalog.enter(name, *variants);
        }
        catalog
    }
}

struct DrawnPart {
    material: usize,
    indices: std::ops::Range<u32>,
    base_vertex: i32,
}

struct DrawnMaterial {
    bind_group: wgpu::BindGroup,
    cutout: bool,
}

/// What the wind and the renderer need to know that a kit does not say.
#[derive(Clone, Copy, Debug)]
struct Treatment {
    wind: f32,
    tint: [f32; 3],
}

impl Treatment {
    fn of(material: &Material) -> Self {
        let plant = material.name.contains("Trees")
            || material.name.contains("Pines")
            || material.name.contains("Woodland");
        Self {
            wind: if plant { 1.0 } else { 0.0 },
            // The pines' needles are bluer than the other kits' leaves.
            tint: if material.name.contains("Needles") {
                [1.12, 0.98, 0.66]
            } else {
                [1.0; 3]
            },
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct MaterialUniform {
    flags: [f32; 4],
    tint: [f32; 4],
}

pub(super) struct ModelLibrary {
    art: Art,
    texels: Texels,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Stand-ins for the maps a material does not have: white, flat, matte.
    blanks: [wgpu::TextureView; 3],
    textures: HashMap<(usize, bool), wgpu::TextureView>,
    materials: Vec<DrawnMaterial>,
    pieces: Vec<Vec<DrawnPart>>,
    pub(super) catalog: Catalog,
    vertices: Vec<GpuModelVertex>,
    indices: Vec<u32>,
    vertex_buffer: Option<wgpu::Buffer>,
    index_buffer: Option<wgpu::Buffer>,
}

impl ModelLibrary {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval kit material layout"),
            entries: &[
                texture(0),
                texture(1),
                texture(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let sampler = repeating_sampler(device, "Medieval kit sampler");
        let blanks = [
            [255, 255, 255, 255],
            [128, 128, 255, 255],
            [255, 230, 0, 255],
        ]
        .map(|texel| {
            upload_image(
                device,
                queue,
                &Image {
                    width: 1,
                    height: 1,
                    texels: Texels::Rgba8,
                    levels: vec![texel.to_vec()],
                },
                false,
            )
        });
        let texels = if device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        {
            Texels::Bc7
        } else {
            Texels::Rgba8
        };
        let mut library = Self {
            art: Art::default(),
            texels,
            layout,
            sampler,
            blanks,
            textures: HashMap::new(),
            materials: Vec::new(),
            pieces: Vec::new(),
            catalog: Catalog::default(),
            vertices: Vec::new(),
            indices: Vec::new(),
            vertex_buffer: None,
            index_buffer: None,
        };
        // What no kit has: plain white, for shapes made here.
        library.dress(device, queue, None);
        for (name, nodes) in super::shapes::all() {
            library.add(&name, &nodes, |_| 0);
        }
        library.upload(device, queue);
        library
    }

    pub(super) const fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub(super) const fn art(&self) -> &Art {
        &self.art
    }

    /// Reads a pack and puts its pieces on the GPU.
    pub(super) fn load(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tar: &[u8],
    ) -> Result<(), String> {
        let first = self.art.materials.len();
        let names = self.art.read(tar, self.texels)?;
        for material in first..self.art.materials.len() {
            self.dress(device, queue, Some(material));
        }
        for name in names {
            let nodes = self.art.nodes(&name).cloned().unwrap_or_default();
            // Material 0 is the plain one.
            self.add(&name, &nodes, |material| material + 1);
        }
        self.upload(device, queue);
        Ok(())
    }

    /// Reads the soldiers' pack; their materials join the others, by the numbers in the result.
    pub(super) fn load_army(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tar: &[u8],
    ) -> Result<Army, String> {
        let first = self.art.materials.len();
        let mut army = Army::read(&mut self.art, tar, self.texels)?;
        for material in first..self.art.materials.len() {
            self.dress(device, queue, Some(material));
        }
        // Material 0 is the plain one.
        for part in army.levels.iter_mut().flatten().flatten() {
            part.material += 1;
        }
        Ok(army)
    }

    /// The size of the maps of all materials whose names begin so.
    pub(super) fn texture_bytes(&self, name: &str) -> u64 {
        let mut images: Vec<_> = self
            .art
            .materials
            .iter()
            .filter(|material| material.name.starts_with(name))
            .flat_map(|material| [Some(material.color), material.normal, material.surface])
            .flatten()
            .collect();
        images.sort_unstable();
        images.dedup();
        images
            .into_iter()
            .flat_map(|image| &self.art.images[image].levels)
            .map(|level| level.len() as u64)
            .sum()
    }

    pub(super) fn material(&self, number: usize) -> &wgpu::BindGroup {
        &self.materials[number].bind_group
    }

    fn dress(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, material: Option<usize>) {
        let material = material.map(|index| self.art.materials[index].clone());
        let mut view = |image: Option<usize>, srgb: bool, blank: usize| match image {
            Some(image) => self
                .textures
                .entry((image, srgb))
                .or_insert_with(|| upload_image(device, queue, &self.art.images[image], srgb))
                .clone(),
            None => self.blanks[blank].clone(),
        };
        let worn = material.as_ref();
        let views = [
            view(worn.map(|material| material.color), true, 0),
            view(worn.and_then(|material| material.normal), false, 1),
            view(worn.and_then(|material| material.surface), false, 2),
        ];
        let flag = |value: bool| if value { 1.0 } else { 0.0 };
        let treatment = worn.map_or(
            Treatment {
                wind: 0.0,
                tint: [1.0; 3],
            },
            Treatment::of,
        );
        let cutout = worn.is_some_and(|material| material.cutout);
        let uniform = MaterialUniform {
            flags: [
                flag(worn.is_some_and(|material| material.object_space)),
                flag(cutout),
                treatment.wind,
                flag(worn.is_some_and(|material| material.normal.is_some())),
            ],
            tint: [
                treatment.tint[0],
                treatment.tint[1],
                treatment.tint[2],
                flag(worn.is_some_and(|material| material.arms)),
            ],
        };
        let uniform = filled_buffer(
            device,
            queue,
            "Medieval kit material",
            bytemuck::bytes_of(&uniform),
            wgpu::BufferUsages::UNIFORM,
        );
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval kit material"),
            layout: &self.layout,
            entries: &[
                texture(0, &views[0]),
                texture(1, &views[1]),
                texture(2, &views[2]),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        self.materials.push(DrawnMaterial { bind_group, cutout });
    }

    fn add(&mut self, name: &str, nodes: &Nodes, material: impl Fn(usize) -> usize) {
        self.catalog.enter(name, nodes.len());
        for parts in nodes {
            let parts = parts
                .iter()
                .map(|part: &Part| {
                    let base_vertex = self.vertices.len() as i32;
                    let first = self.indices.len() as u32;
                    self.vertices
                        .extend(part.vertices.iter().map(GpuModelVertex::from));
                    self.indices.extend(&part.indices);
                    DrawnPart {
                        material: material(part.material),
                        indices: first..self.indices.len() as u32,
                        base_vertex,
                    }
                })
                .collect();
            self.pieces.push(parts);
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let buffer = |label, contents: &[u8], usage| {
            Some(filled_buffer(device, queue, label, contents, usage))
        };
        self.vertex_buffer = buffer(
            "Medieval kit vertices",
            bytemuck::cast_slice(&self.vertices),
            wgpu::BufferUsages::VERTEX,
        );
        self.index_buffer = buffer(
            "Medieval kit indices",
            bytemuck::cast_slice(&self.indices),
            wgpu::BufferUsages::INDEX,
        );
    }
}

/// Uploaded instances, with where each piece's lie.
pub(super) struct InstanceBatches {
    label: &'static str,
    buffer: wgpu::Buffer,
    capacity: usize,
    runs: Vec<(usize, std::ops::Range<u32>)>,
    rows: Vec<ModelInstance>,
}

impl InstanceBatches {
    pub(super) fn new(device: &wgpu::Device, label: &'static str) -> Self {
        Self {
            label,
            buffer: instance_buffer(device, label, 1),
            capacity: 1,
            runs: Vec::new(),
            rows: Vec::new(),
        }
    }

    pub(super) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, batches: &Batches) {
        self.rows.clear();
        self.runs.clear();
        for (piece, instances) in batches.0.iter().enumerate() {
            if instances.is_empty() {
                continue;
            }
            let first = self.rows.len() as u32;
            self.rows.extend(instances);
            self.runs.push((piece, first..self.rows.len() as u32));
        }
        if self.rows.len() > self.capacity {
            self.capacity = self.rows.len().next_power_of_two();
            self.buffer = instance_buffer(device, self.label, self.capacity);
        }
        if !self.rows.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.rows));
        }
    }

    /// Draws every piece whose materials are, or are not, cut out.
    pub(super) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        library: &ModelLibrary,
        cutout: bool,
        dressed: bool,
    ) {
        let (Some(vertices), Some(indices)) = (&library.vertex_buffer, &library.index_buffer)
        else {
            return;
        };
        if self.runs.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_vertex_buffer(1, self.buffer.slice(..));
        let mut worn = None;
        for (piece, instances) in &self.runs {
            for part in &library.pieces[*piece] {
                let material = &library.materials[part.material];
                if material.cutout != cutout {
                    continue;
                }
                if dressed && worn != Some(part.material) {
                    pass.set_bind_group(1, &material.bind_group, &[]);
                    worn = Some(part.material);
                }
                pass.draw_indexed(part.indices.clone(), part.base_vertex, instances.clone());
            }
        }
    }
}

fn instance_buffer(device: &wgpu::Device, label: &str, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (capacity * std::mem::size_of::<ModelInstance>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn repeating_sampler(device: &wgpu::Device, label: &str) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: 4,
        ..Default::default()
    })
}

pub(super) const fn texture_format(texels: Texels, srgb: bool) -> wgpu::TextureFormat {
    match (texels, srgb) {
        (Texels::Rgba8, true) => wgpu::TextureFormat::Rgba8UnormSrgb,
        (Texels::Rgba8, false) => wgpu::TextureFormat::Rgba8Unorm,
        (Texels::Bc7, true) => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
        (Texels::Bc7, false) => wgpu::TextureFormat::Bc7RgbaUnorm,
    }
}

fn upload_image(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    image: &Image,
    srgb: bool,
) -> wgpu::TextureView {
    upload_layers(device, queue, &[image], srgb).create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2),
        ..Default::default()
    })
}

/// Images of one size as the layers of one texture.
pub(super) fn upload_layers(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    images: &[&Image],
    srgb: bool,
) -> wgpu::Texture {
    let first = images[0];
    let format = texture_format(first.texels, srgb);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Medieval kit texture"),
        size: wgpu::Extent3d {
            width: first.width,
            height: first.height,
            depth_or_array_layers: images.len() as u32,
        },
        mip_level_count: first.levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (block, bytes) = match first.texels {
        Texels::Rgba8 => (1, 4),
        Texels::Bc7 => (4, 16),
    };
    for (layer, image) in images.iter().enumerate() {
        for (level, texels) in image.levels.iter().enumerate() {
            let edge = |full: u32| (full >> level).max(1).next_multiple_of(block);
            let (width, height) = (edge(image.width), edge(image.height));
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width / block * bytes),
                    rows_per_image: Some(height / block),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
    texture
}
