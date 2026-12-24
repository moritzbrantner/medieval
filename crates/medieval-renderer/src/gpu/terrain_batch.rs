//! The terrain mesh on the GPU, prepared again only for another battlefield.

use medieval_core::{FlatBattlefield, TacticalTerrain};

use crate::{TerrainMesh, TerrainVertex};

pub(super) struct TerrainGpuBatch {
    pub(super) vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
    pub(super) vertex_count: u32,
    key: Option<(TacticalTerrain, FlatBattlefield)>,
}
impl TerrainGpuBatch {
    pub(super) fn new(device: &wgpu::Device) -> Self {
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
    pub(super) fn upload(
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
