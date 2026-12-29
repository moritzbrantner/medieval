//! Soldiers on the GPU: every level's mesh in one buffer, all poses in one texture, and one draw
//! for each figure, level and material however many there are.

use bytemuck::{Pod, Zeroable};

use super::{Stream, filled_buffer, models::ModelLibrary};
use crate::{
    crowd::{SoldierBatches, SoldierInstance},
    figures::{Army, FigureVertex, LEVELS},
};

/// What a crowd costs: shared once, however many there are, and with every frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoldierCost {
    pub mesh_bytes: u64,
    pub pose_bytes: u64,
    /// Textures as they lie on the GPU.
    pub texture_bytes: u64,
    /// Those in view, and what they take in the picture; the shadow pass draws less of them.
    pub drawn: u32,
    pub draws: u32,
    pub triangles: u64,
    /// Written anew with every frame.
    pub instance_bytes: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub(super) struct GpuFigureVertex {
    position: [f32; 3],
    normal: [i8; 4],
    uv: [f32; 2],
    arms: [f32; 2],
    joints: [u8; 4],
    weights: [u8; 4],
}

impl From<&FigureVertex> for GpuFigureVertex {
    fn from(vertex: &FigureVertex) -> Self {
        let small = |value: f32| (value.clamp(-1.0, 1.0) * 127.0).round() as i8;
        let [x, y, z] = vertex.normal.map(small);
        Self {
            position: vertex.position,
            normal: [x, y, z, 0],
            uv: vertex.uv,
            arms: vertex.arms,
            joints: vertex.joints,
            weights: vertex.weights,
        }
    }
}

pub(super) fn pose_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Medieval pose table layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    })
}

struct DrawnPart {
    material: usize,
    indices: std::ops::Range<u32>,
    base_vertex: i32,
}

pub(super) struct SoldierGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    poses: wgpu::BindGroup,
    parts: Vec<[Vec<DrawnPart>; LEVELS]>,
    instances: Stream,
    rows: Vec<SoldierInstance>,
    /// Bytes of meshes and poses, which all soldiers share.
    shared: [u64; 2],
    /// Figure, level and instances.
    runs: Vec<(usize, usize, std::ops::Range<u32>)>,
}

impl SoldierGpu {
    /// Puts the army on the GPU; the numbers of its materials are the library's.
    pub(super) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        army: &Army,
    ) -> Self {
        let mut vertices: Vec<GpuFigureVertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let parts = army
            .levels
            .iter()
            .map(|levels| {
                std::array::from_fn(|level| {
                    levels[level]
                        .iter()
                        .map(|part| {
                            let base_vertex = vertices.len() as i32;
                            let first = indices.len() as u32;
                            vertices.extend(part.vertices.iter().map(GpuFigureVertex::from));
                            indices.extend(&part.indices);
                            DrawnPart {
                                material: part.material,
                                indices: first..indices.len() as u32,
                                base_vertex,
                            }
                        })
                        .collect()
                })
            })
            .collect();
        let size = wgpu::Extent3d {
            width: army.joints * 2,
            height: army.rows(),
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Medieval pose table"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(&army.poses),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 16),
                rows_per_image: Some(size.height),
            },
            size,
        );
        let poses = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Medieval pose table"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            }],
        });
        Self {
            vertices: filled_buffer(
                device,
                queue,
                "Medieval soldier vertices",
                bytemuck::cast_slice(&vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: filled_buffer(
                device,
                queue,
                "Medieval soldier indices",
                bytemuck::cast_slice(&indices),
                wgpu::BufferUsages::INDEX,
            ),
            poses,
            parts,
            instances: Stream::new(device, "Medieval soldiers", wgpu::BufferUsages::VERTEX),
            shared: [
                (std::mem::size_of_val(vertices.as_slice())
                    + std::mem::size_of_val(indices.as_slice())) as u64,
                std::mem::size_of_val(army.poses.as_slice()) as u64,
            ],
            rows: Vec::new(),
            runs: Vec::new(),
        }
    }

    pub(super) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        batches: &SoldierBatches,
    ) {
        self.rows.clear();
        self.runs.clear();
        for (figure, levels) in batches.0.iter().enumerate() {
            for (level, instances) in levels.iter().enumerate() {
                if instances.is_empty() {
                    continue;
                }
                let first = self.rows.len() as u32;
                self.rows.extend(instances);
                self.runs
                    .push((figure, level, first..self.rows.len() as u32));
            }
        }
        self.instances
            .write(device, queue, bytemuck::cast_slice(&self.rows));
    }

    /// How many are drawn.
    pub(super) fn drawn(&self) -> u32 {
        self.rows.len() as u32
    }

    /// What the last upload costs besides the soldiers' textures.
    pub(super) fn cost(&self) -> SoldierCost {
        let [mesh_bytes, pose_bytes] = self.shared;
        let mut cost = SoldierCost {
            mesh_bytes,
            pose_bytes,
            drawn: self.drawn(),
            instance_bytes: std::mem::size_of_val(self.rows.as_slice()) as u64,
            ..SoldierCost::default()
        };
        for (figure, level, instances) in &self.runs {
            for part in &self.parts[*figure][*level] {
                cost.draws += 1;
                cost.triangles += u64::from(part.indices.end - part.indices.start) / 3
                    * u64::from(instances.end - instances.start);
            }
        }
        cost
    }

    /// Draws everybody `coarser` levels below what the picture shows; shadows need less.
    pub(super) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        library: &ModelLibrary,
        coarser: usize,
    ) {
        if self.runs.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_vertex_buffer(1, self.instances.buffer.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_bind_group(2, &self.poses, &[]);
        for (figure, level, instances) in &self.runs {
            for part in &self.parts[*figure][(level + coarser).min(LEVELS - 1)] {
                pass.set_bind_group(1, library.material(part.material), &[]);
                pass.draw_indexed(part.indices.clone(), part.base_vertex, instances.clone());
            }
        }
    }
}
