//! M11 chunk mesh upload cache for the 360° cube-sphere world: 96 face
//! chunks (6 faces × 4×4). `sync` re-uploads dirty chunks (opaque + per-tile
//! water quads) — no more flat water plane (the ocean is spherical now).

use bytemuck::cast_slice;
use wgpu::util::DeviceExt;

use crate::voxel::mesher::{remesh_dirty, remesh_dirty_known};
use crate::voxel::{CHUNK_COUNT, FACE_N, FACE_TILES, Face, TileCoord, World};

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
    discovered: Option<Vec<u8>>,
    last_fog_epoch: Option<u64>,
}

/// Face-chunk slot index (matches `World::mark_dirty`).
#[inline]
pub fn chunk_slot(face: u8, cx: u32, cy: u32) -> usize {
    face as usize * 16 + cx as usize * 4 + cy as usize
}

/// Return tiles whose known/unknown state changed. Raw exploration values
/// within the known range do not cause a remesh.
fn discovery_dirty_tiles(previous: &[u8], current: &[u8]) -> Vec<TileCoord> {
    let mut dirty = Vec::new();
    for (idx, (&old, &new)) in previous.iter().zip(current).enumerate() {
        let was_known = old >= crate::sim::DISCOVERED_KNOWN_THRESHOLD;
        let is_known = new >= crate::sim::DISCOVERED_KNOWN_THRESHOLD;
        if was_known == is_known {
            continue;
        }
        let face_idx = idx / FACE_TILES;
        let Some(face) = Face::ALL.get(face_idx).copied() else {
            continue;
        };
        let local = idx % FACE_TILES;
        dirty.push(TileCoord::new(
            face,
            (local / FACE_N as usize) as u32,
            (local % FACE_N as usize) as u32,
        ));
    }
    dirty
}

impl ChunkCache {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            device: device.clone(),
            chunks: (0..CHUNK_COUNT).map(|_| None).collect(),
            depth_view: None,
            depth_size: [0; 2],
            discovered: None,
            last_fog_epoch: None,
        }
    }

    /// Remesh dirty chunks without applying player knowledge.
    #[allow(dead_code)]
    pub fn sync(&mut self, world: &mut World) {
        self.discovered = None;
        self.last_fog_epoch = None;
        self.sync_impl(world, None);
    }

    /// Remesh dirty chunks with discovery-aware geometry and invalidate only
    /// chunks affected by known/unknown transitions.
    #[allow(dead_code)]
    pub fn sync_known(&mut self, world: &mut World, discovered: &[u8]) {
        self.last_fog_epoch = None;
        self.sync_impl(world, Some(discovered));
    }

    pub fn sync_known_with_epoch(
        &mut self,
        world: &mut World,
        discovered: &[u8],
        fog_epoch: u64,
    ) {
        if self.last_fog_epoch == Some(fog_epoch)
            && self
                .discovered
                .as_ref()
                .is_some_and(|prev| prev.len() == discovered.len())
        {
            self.remesh(world, Some(discovered));
            return;
        }
        self.sync_impl(world, Some(discovered));
        self.last_fog_epoch = Some(fog_epoch);
    }

    fn sync_impl(&mut self, world: &mut World, discovered: Option<&[u8]>) {
        if let Some(current) = discovered {
            let mut knowledge_changed = false;
            match self.discovered.as_deref() {
                None => {
                    world.mark_all_dirty();
                    knowledge_changed = true;
                }
                Some(previous) if previous.len() != current.len() => {
                    world.mark_all_dirty();
                    knowledge_changed = true;
                }
                Some(previous) => {
                    let tiles = discovery_dirty_tiles(previous, current);
                    if !tiles.is_empty() {
                        for tile in tiles {
                            world.mark_dirty_with_neighbors(tile);
                        }
                        knowledge_changed = true;
                    }
                }
            }
            if knowledge_changed {
                self.discovered = Some(current.to_vec());
            }
        }
        self.remesh(world, discovered);
    }

    fn remesh(&mut self, world: &mut World, discovered: Option<&[u8]>) {
        let meshes = match discovered {
            Some(current) => remesh_dirty_known(world, current),
            None => remesh_dirty(world),
        };
        for (face, cx, cy, opaque, water) in meshes {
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
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        self.depth_size = size;
        self.depth_view = Some(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        self.depth_view.as_ref().expect("depth").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_invalidation_tracks_only_known_transitions() {
        let mut previous = vec![0u8; 6 * FACE_TILES];
        let mut current = previous.clone();
        let tile = TileCoord::new(Face::PosY, 17, 3);
        current[tile.index()] = 255;
        assert_eq!(discovery_dirty_tiles(&previous, &current), vec![tile]);

        previous[tile.index()] = 128;
        assert!(
            discovery_dirty_tiles(&previous, &current).is_empty(),
            "known-to-known exploration changes must not remesh"
        );

        current[tile.index()] = 127;
        assert_eq!(discovery_dirty_tiles(&previous, &current), vec![tile]);
    }
}