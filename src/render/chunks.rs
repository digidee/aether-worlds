//! M11 chunk mesh upload cache for the 360° cube-sphere world: 96 face
//! chunks (6 faces × 4×4). `sync` re-uploads dirty chunks (opaque + per-tile
//! water quads) — no more flat water plane (the ocean is spherical now).

use bytemuck::cast_slice;
use wgpu::util::DeviceExt;

use crate::voxel::mesher::remesh_dirty;
use crate::voxel::{CHUNK_COUNT, World};

pub const SHADOW_SIZE: u32 = 2048;

pub struct ChunkGpu {
    pub vbuf: wgpu::Buffer,
    pub ibuf: wgpu::Buffer,
    pub icount: u32,
    pub wv: Option<wgpu::Buffer>,
    pub wi: Option<wgpu::Buffer>,
    pub wicount: u32,
}

pub struct ChunkCache {
    device: wgpu::Device,
    chunks: Vec<Option<ChunkGpu>>,
    depth_view: Option<wgpu::TextureView>,
    depth_size: [u32; 2],
}

/// Face-chunk slot index (matches `World::mark_dirty`).
#[inline]
pub fn chunk_slot(face: u8, cx: u32, cy: u32) -> usize {
    face as usize * 16 + cx as usize * 4 + cy as usize
}

impl ChunkCache {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            device: device.clone(),
            chunks: (0..CHUNK_COUNT).map(|_| None).collect(),
            depth_view: None,
            depth_size: [0; 2],
        }
    }

    /// Remesh dirty chunks (or all, initially) into GPU buffers.
    pub fn sync(&mut self, world: &mut World) {
        for (face, cx, cy, opaque, water) in remesh_dirty(world) {
            let idx = chunk_slot(face as u8, cx, cy);
            let mut slot = None;
            if !opaque.vertices.is_empty() {
                let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    contents: cast_slice(&opaque.vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                    label: Some("chunk-vb"),
                });
                let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    contents: cast_slice(&opaque.indices),
                    usage: wgpu::BufferUsages::INDEX,
                    label: Some("chunk-ib"),
                });
                slot = Some(ChunkGpu {
                    vbuf,
                    ibuf,
                    icount: opaque.indices.len() as u32,
                    wv: None,
                    wi: None,
                    wicount: 0,
                });
            }
            if let Some(s) = slot.as_mut() && !water.vertices.is_empty() {
                s.wv = Some(self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    contents: cast_slice(&water.vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                    label: Some("chunk-wvb"),
                }));
                s.wi = Some(self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    contents: cast_slice(&water.indices),
                    usage: wgpu::BufferUsages::INDEX,
                    label: Some("chunk-wib"),
                }));
                s.wicount = water.indices.len() as u32;
            }
            self.chunks[idx] = slot;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &ChunkGpu> {
        self.chunks.iter().flatten()
    }

    pub fn ensure_depth(&mut self, device: &wgpu::Device, size: [u32; 2]) -> wgpu::TextureView {
        if self.depth_size == size {
            return self.depth_view.as_ref().expect("depth").clone();
        }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            dimension: wgpu::TextureDimension::D2,
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.depth_size = size;
        self.depth_view = Some(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        self.depth_view.as_ref().expect("depth").clone()
    }
}