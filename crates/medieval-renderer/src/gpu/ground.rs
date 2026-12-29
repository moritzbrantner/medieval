//! The land and the river on the GPU, prepared again only for another battlefield.

use medieval_core::{FlatBattlefield, TacticalTerrain};
use wgpu::util::DeviceExt;

use super::models::{repeating_sampler, upload_layers};
use crate::{
    TerrainMesh,
    art::Art,
    terrain_mesh::{COVER_SIZE, cover_map},
};

/// The scans in the order `ground.wgsl` numbers them.
const LAYERS: [&str; 5] = [
    "greyhaven.terrain.grass/default",
    "greyhaven.terrain.forest/default",
    "greyhaven.terrain.path/default",
    "greyhaven.terrain.rock/default",
    "greyhaven.terrain.gravel/default",
];

struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

impl Mesh {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        vertices: &[u8],
        indices: &[u32],
    ) -> Self {
        // Written through the queue: browsers limit buffers that are mapped at creation, and a
        // player may change the battlefield often.
        let buffer = |contents: &[u8], usage| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: contents.len() as wgpu::BufferAddress,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, contents);
            buffer
        };
        Self {
            vertices: buffer(vertices, wgpu::BufferUsages::VERTEX),
            indices: buffer(bytemuck::cast_slice(indices), wgpu::BufferUsages::INDEX),
            count: indices.len() as u32,
        }
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.count, 0, 0..1);
    }
}

struct Laid {
    key: (TacticalTerrain, FlatBattlefield),
    land: Mesh,
    water: Option<Mesh>,
    cover: wgpu::BindGroup,
    vertex_count: u32,
}

pub(super) struct GroundBatch {
    layout: wgpu::BindGroupLayout,
    scans: Option<[wgpu::TextureView; 2]>,
    samplers: [wgpu::Sampler; 2],
    laid: Option<Laid>,
}

impl GroundBatch {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let texture = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Medieval ground layout"),
            entries: &[
                texture(0, wgpu::TextureViewDimension::D2Array),
                texture(1, wgpu::TextureViewDimension::D2Array),
                sampler(2),
                texture(3, wgpu::TextureViewDimension::D2),
                sampler(4),
            ],
        });
        Self {
            layout,
            scans: None,
            samplers: [
                repeating_sampler(device, "Medieval ground sampler"),
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("Medieval ground cover sampler"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                }),
            ],
            laid: None,
        }
    }

    pub(super) const fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Takes the ground's scans from the art once they are there.
    pub(super) fn dress(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        art: &Art,
    ) -> Result<(), String> {
        if self.scans.is_some() {
            return Ok(());
        }
        let mut colors = Vec::new();
        let mut normals = Vec::new();
        for layer in LAYERS {
            let Some(part) = art.nodes(layer).and_then(|nodes| nodes.first()?.first()) else {
                return Ok(());
            };
            let material = &art.materials[part.material];
            let normal = material
                .normal
                .ok_or_else(|| format!("{layer} has no normal map"))?;
            colors.push(&art.images[material.color]);
            normals.push(&art.images[normal]);
        }
        for scans in [&colors, &normals] {
            let size = |image: &crate::art::Image| (image.width, image.height, image.levels.len());
            if scans.iter().any(|scan| size(scan) != size(scans[0])) {
                return Err("the ground's scans differ in size".to_owned());
            }
        }
        let view = |scans: &[&crate::art::Image], srgb| {
            upload_layers(device, queue, scans, srgb).create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        self.scans = Some([view(&colors, true), view(&normals, false)]);
        self.laid = None;
        Ok(())
    }

    pub(super) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        terrain: TacticalTerrain,
        field: FlatBattlefield,
    ) {
        let key = (terrain, field);
        if self.laid.as_ref().is_some_and(|laid| laid.key == key) {
            return;
        }
        let Some([colors, normals]) = &self.scans else {
            return;
        };
        let mesh = TerrainMesh::prepare(terrain, field);
        let size = COVER_SIZE as u32;
        let cover = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Medieval ground cover"),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &cover_map(terrain, field),
        );
        let cover = cover.create_view(&wgpu::TextureViewDescriptor::default());
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let sampler = |binding, sampler| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Sampler(sampler),
        };
        let cover = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval ground"),
            layout: &self.layout,
            entries: &[
                texture(0, colors),
                texture(1, normals),
                sampler(2, &self.samplers[0]),
                texture(3, &cover),
                sampler(4, &self.samplers[1]),
            ],
        });
        self.laid = Some(Laid {
            key,
            land: Mesh::new(
                device,
                queue,
                "Medieval land",
                bytemuck::cast_slice(&mesh.vertices),
                &mesh.indices,
            ),
            water: (!mesh.water.is_empty()).then(|| {
                Mesh::new(
                    device,
                    queue,
                    "Medieval river",
                    bytemuck::cast_slice(&mesh.water),
                    &mesh.water_indices,
                )
            }),
            cover,
            vertex_count: mesh.vertices.len() as u32,
        });
    }

    pub(super) fn vertex_count(&self) -> u32 {
        self.laid.as_ref().map_or(0, |laid| laid.vertex_count)
    }

    pub(super) fn draw_land(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(laid) = &self.laid {
            pass.set_bind_group(1, &laid.cover, &[]);
            laid.land.draw(pass);
        }
    }

    pub(super) fn draw_water(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(water) = self.laid.as_ref().and_then(|laid| laid.water.as_ref()) {
            water.draw(pass);
        }
    }
}
