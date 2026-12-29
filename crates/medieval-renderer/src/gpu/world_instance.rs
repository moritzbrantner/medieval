//! World-space boxes and puffs: what battle effects and rain are drawn as.

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuWorldInstance {
    pub(crate) center_material: [f32; 4],
    /// Half extents, and the opacity of puffs.
    pub(crate) half_extent_opacity: [f32; 4],
    /// Turn about the vertical, then about the box's own Z, and a seed for puffs.
    pub(crate) turn: [f32; 4],
}

pub(super) fn create_world_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Medieval battle effects"),
        size: (capacity.max(1) * std::mem::size_of::<GpuWorldInstance>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
