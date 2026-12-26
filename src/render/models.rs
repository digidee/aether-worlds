//! Pure-Rust glTF 2.0 Binary (`.glb`) loader & instanced GPU model library.
//!
//! Loads the 30 Blender-authored low-poly 3D assets from `assets/models/*.glb`
//! (zero extra Cargo crates — uses `serde_json` + standard binary parsing)
//! into ONE merged vertex buffer (`MeshVertex`) + ONE merged index buffer so
//! every building, bot, starship stage, road, and bridge draws in a single
//! instanced `wgpu` call sharing `entity.wgsl`, HDR bloom, and era lighting.
//!
//! Vertex encoding into `MeshVertex`:
//! - `color`: linear RGB material `baseColorFactor` (already linear in glTF 2.0!)
//! - `emissive`: scalar emissive strength (`KHR_materials_emissive_strength`,
//!   or 1.0 when `emissiveFactor` is non-zero); `entity.wgsl` multiplies
//!   `i.color * i.emissive` for full-color HDR bloom glow.
//! - `aux`: `0.0` for tintable parts (`BotBody`, tinted by `EInst.color`
//!   genetic strain pigment), `1.0` for fixed-color Blender materials.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bytemuck::cast_slice;
use glam::Vec3;
use serde::Deserialize;
use wgpu::util::DeviceExt;

use crate::voxel::mesher::MeshVertex;

pub const MAX_MODEL_INSTANCES: usize = 8_192;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(usize)]
pub enum ModelId {
    BotMiner = 0,
    BotHauler,
    BotResearcher,
    ColonyCore,
    CityHub,
    WoodStorage,
    StoneStorage,
    OreStorage,
    CrystalStorage,
    Sawmill,
    Stonecutter,
    Workshop,
    Smelter,
    AetherRefinery,
    ResearchLab,
    ChargingStation,
    Launchpad,
    StarshipS1,
    StarshipS2,
    StarshipS3,
    StarshipS4,
    RoadTile,
    BridgeDeck,
    RampWedge,
    TreeTerran,
    TreePalm,
    TreeAlpine,
    TreeDesert,
    OreCrystal,
    TunnelArch,
    BotDeepMiner,
    MineShaft,
    LandmarkHeartwood,
    LandmarkGeothermal,
    LandmarkMonolith,
    LandmarkCrystalRidge,
    LandmarkTidalBeacon,
}

impl ModelId {
    pub const ALL: [ModelId; 37] = [
        ModelId::BotMiner,
        ModelId::BotHauler,
        ModelId::BotResearcher,
        ModelId::ColonyCore,
        ModelId::CityHub,
        ModelId::WoodStorage,
        ModelId::StoneStorage,
        ModelId::OreStorage,
        ModelId::CrystalStorage,
        ModelId::Sawmill,
        ModelId::Stonecutter,
        ModelId::Workshop,
        ModelId::Smelter,
        ModelId::AetherRefinery,
        ModelId::ResearchLab,
        ModelId::ChargingStation,
        ModelId::Launchpad,
        ModelId::StarshipS1,
        ModelId::StarshipS2,
        ModelId::StarshipS3,
        ModelId::StarshipS4,
        ModelId::RoadTile,
        ModelId::BridgeDeck,
        ModelId::RampWedge,
        ModelId::TreeTerran,
        ModelId::TreePalm,
        ModelId::TreeAlpine,
        ModelId::TreeDesert,
        ModelId::OreCrystal,
        ModelId::TunnelArch,
        ModelId::BotDeepMiner,
        ModelId::MineShaft,
        ModelId::LandmarkHeartwood,
        ModelId::LandmarkGeothermal,
        ModelId::LandmarkMonolith,
        ModelId::LandmarkCrystalRidge,
        ModelId::LandmarkTidalBeacon,
    ];

    pub fn filename(self) -> &'static str {
        match self {
            ModelId::BotMiner => "bot_miner.glb",
            ModelId::BotHauler => "bot_hauler.glb",
            ModelId::BotResearcher => "bot_researcher.glb",
            ModelId::ColonyCore => "colony_core.glb",
            ModelId::CityHub => "city_hub.glb",
            ModelId::WoodStorage => "wood_storage.glb",
            ModelId::StoneStorage => "stone_storage.glb",
            ModelId::OreStorage => "ore_storage.glb",
            ModelId::CrystalStorage => "crystal_storage.glb",
            ModelId::Sawmill => "sawmill.glb",
            ModelId::Stonecutter => "stonecutter.glb",
            ModelId::Workshop => "workshop.glb",
            ModelId::Smelter => "smelter.glb",
            ModelId::AetherRefinery => "aether_refinery.glb",
            ModelId::ResearchLab => "research_lab.glb",
            ModelId::ChargingStation => "charging_station.glb",
            ModelId::Launchpad => "launchpad.glb",
            ModelId::StarshipS1 => "starship_s1.glb",
            ModelId::StarshipS2 => "starship_s2.glb",
            ModelId::StarshipS3 => "starship_s3.glb",
            ModelId::StarshipS4 => "starship_s4.glb",
            ModelId::RoadTile => "road_tile.glb",
            ModelId::BridgeDeck => "bridge_deck.glb",
            ModelId::RampWedge => "ramp_wedge.glb",
            ModelId::TreeTerran => "tree_terran.glb",
            ModelId::TreePalm => "tree_palm.glb",
            ModelId::TreeAlpine => "tree_alpine.glb",
            ModelId::TreeDesert => "tree_desert.glb",
            ModelId::OreCrystal => "ore_crystal.glb",
            ModelId::TunnelArch => "tunnel_arch.glb",
            ModelId::BotDeepMiner => "bot_deep_miner.glb",
            ModelId::MineShaft => "mine_shaft.glb",
            ModelId::LandmarkHeartwood => "landmark_heartwood.glb",
            ModelId::LandmarkGeothermal => "landmark_geothermal.glb",
            ModelId::LandmarkMonolith => "landmark_monolith.glb",
            ModelId::LandmarkCrystalRidge => "landmark_crystal_ridge.glb",
            ModelId::LandmarkTidalBeacon => "landmark_tidal_beacon.glb",
        }
    }

    pub fn for_building(kind: crate::sim::buildings::Building) -> Option<Self> {
        use crate::sim::buildings::Building;
        match kind {
            Building::ColonyCore => Some(ModelId::ColonyCore),
            Building::CityHub => Some(ModelId::CityHub),
            Building::WoodStorage => Some(ModelId::WoodStorage),
            Building::StoneStorage => Some(ModelId::StoneStorage),
            Building::OreStorage => Some(ModelId::OreStorage),
            Building::CrystalStorage => Some(ModelId::CrystalStorage),
            Building::Sawmill => Some(ModelId::Sawmill),
            Building::Stonecutter => Some(ModelId::Stonecutter),
            Building::Workshop => Some(ModelId::Workshop),
            Building::Smelter => Some(ModelId::Smelter),
            Building::AetherRefinery => Some(ModelId::AetherRefinery),
            Building::ResearchLab => Some(ModelId::ResearchLab),
            Building::ChargingStation => Some(ModelId::ChargingStation),
            Building::Launchpad => Some(ModelId::Launchpad),
            Building::MineShaft => Some(ModelId::MineShaft),
            Building::Road | Building::Ramp => None,
        }
    }

    pub fn for_tree(theme: crate::voxel::PlanetTheme) -> ModelId {
        use crate::voxel::PlanetTheme;
        match theme {
            PlanetTheme::Terran => ModelId::TreeTerran,
            PlanetTheme::Archipelago => ModelId::TreePalm,
            PlanetTheme::FrozenAlpine => ModelId::TreeAlpine,
            PlanetTheme::AetherDesert | PlanetTheme::VolcanicIron => ModelId::TreeDesert,
        }
    }

    pub fn for_bot(kind: crate::sim::bot::BotKind) -> Self {
        use crate::sim::bot::BotKind;
        match kind {
            BotKind::Miner => ModelId::BotMiner,
            BotKind::DeepMiner => ModelId::BotDeepMiner,
            BotKind::Hauler => ModelId::BotHauler,
            BotKind::Researcher => ModelId::BotResearcher,
        }
    }

    pub fn for_landmark(kind: crate::voxel::LandmarkKind) -> Self {
        use crate::voxel::LandmarkKind;
        match kind {
            LandmarkKind::HeartwoodGrove => ModelId::LandmarkHeartwood,
            LandmarkKind::GeothermalVent => ModelId::LandmarkGeothermal,
            LandmarkKind::AncientMonolith => ModelId::LandmarkMonolith,
            LandmarkKind::CrystallineRidge => ModelId::LandmarkCrystalRidge,
            LandmarkKind::TidalBeacon => ModelId::LandmarkTidalBeacon,
        }
    }
}

// ------------------------------------------------------------- glTF JSON

#[derive(Deserialize)]
struct GltfRoot {
    #[serde(default)]
    meshes: Vec<GltfMesh>,
    #[serde(default)]
    materials: Vec<GltfMaterial>,
    #[serde(default)]
    accessors: Vec<GltfAccessor>,
    #[serde(rename = "bufferViews", default)]
    buffer_views: Vec<GltfBufferView>,
}

#[derive(Deserialize)]
struct GltfMesh {
    #[serde(default)]
    primitives: Vec<GltfPrimitive>,
}

#[derive(Deserialize)]
struct GltfPrimitive {
    attributes: HashMap<String, usize>,
    indices: Option<usize>,
    material: Option<usize>,
}

#[derive(Deserialize, Default)]
struct GltfMaterial {
    #[serde(default)]
    name: String,
    #[serde(rename = "pbrMetallicRoughness", default)]
    pbr: Option<GltfPbr>,
    #[serde(rename = "emissiveFactor", default)]
    emissive_factor: Option<[f32; 3]>,
    #[serde(default)]
    extensions: Option<GltfMatExt>,
}

#[derive(Deserialize)]
struct GltfPbr {
    #[serde(rename = "baseColorFactor", default)]
    base_color_factor: Option<[f32; 4]>,
}

#[derive(Deserialize)]
struct GltfMatExt {
    #[serde(rename = "KHR_materials_emissive_strength", default)]
    emissive_strength: Option<GltfEmissiveStrength>,
}

#[derive(Deserialize)]
struct GltfEmissiveStrength {
    #[serde(rename = "emissiveStrength", default)]
    strength: Option<f32>,
}

#[derive(Deserialize)]
struct GltfAccessor {
    #[serde(rename = "bufferView")]
    buffer_view: Option<usize>,
    #[serde(rename = "byteOffset", default)]
    byte_offset: usize,
    #[serde(rename = "componentType")]
    component_type: u32,
    count: usize,
}

#[derive(Deserialize)]
struct GltfBufferView {
    #[serde(rename = "byteOffset", default)]
    byte_offset: usize,
    #[serde(rename = "byteLength")]
    byte_length: usize,
    #[serde(rename = "byteStride")]
    byte_stride: Option<usize>,
}

// ----------------------------------------------------------- GLB parser

fn read_u32_le(b: &[u8], off: usize) -> Result<u32, String> {
    let s: [u8; 4] = b
        .get(off..off + 4)
        .ok_or_else(|| "unexpected EOF in GLB header".to_string())?
        .try_into()
        .map_err(|_| "slice error".to_string())?;
    Ok(u32::from_le_bytes(s))
}

fn read_vec3_accessor(root: &GltfRoot, bin: &[u8], acc_idx: usize) -> Result<Vec<[f32; 3]>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("missing accessor {acc_idx}"))?;
    if acc.component_type != 5126 {
        return Err(format!("expected f32 VEC3 accessor, got {}", acc.component_type));
    }
    let bv_idx = acc
        .buffer_view
        .ok_or_else(|| format!("accessor {acc_idx} missing bufferView"))?;
    let bv = root
        .buffer_views
        .get(bv_idx)
        .ok_or_else(|| format!("missing bufferView {bv_idx}"))?;
    let stride = bv.byte_stride.unwrap_or(12);
    let base = bv.byte_offset + acc.byte_offset;
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let off = base + i * stride;
        let slice = bin
            .get(off..off + 12)
            .ok_or_else(|| "accessor out of BIN bounds".to_string())?;
        let x = f32::from_le_bytes(slice[0..4].try_into().unwrap());
        let y = f32::from_le_bytes(slice[4..8].try_into().unwrap());
        let z = f32::from_le_bytes(slice[8..12].try_into().unwrap());
        out.push([x, y, z]);
    }
    Ok(out)
}

fn read_indices_accessor(root: &GltfRoot, bin: &[u8], acc_idx: usize) -> Result<Vec<u32>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("missing index accessor {acc_idx}"))?;
    let bv_idx = acc
        .buffer_view
        .ok_or_else(|| format!("index accessor {acc_idx} missing bufferView"))?;
    let bv = root
        .buffer_views
        .get(bv_idx)
        .ok_or_else(|| format!("missing bufferView {bv_idx}"))?;
    let base = bv.byte_offset + acc.byte_offset;
    let mut out = Vec::with_capacity(acc.count);
    match acc.component_type {
        5121 => {
            // UNSIGNED_BYTE
            let end = base + acc.count;
            let slice = bin
                .get(base..end)
                .ok_or_else(|| "u8 indices out of bounds".to_string())?;
            out.extend(slice.iter().map(|&v| v as u32));
        }
        5123 => {
            // UNSIGNED_SHORT
            let end = base + acc.count * 2;
            let slice = bin
                .get(base..end)
                .ok_or_else(|| "u16 indices out of bounds".to_string())?;
            for c in slice.as_chunks::<2>().0 {
                out.push(u16::from_le_bytes(*c) as u32);
            }
        }
        5125 => {
            // UNSIGNED_INT
            let end = base + acc.count * 4;
            let slice = bin
                .get(base..end)
                .ok_or_else(|| "u32 indices out of bounds".to_string())?;
            for c in slice.as_chunks::<4>().0 {
                out.push(u32::from_le_bytes(*c));
            }
        }
        other => return Err(format!("unsupported index componentType {other}")),
    }
    let _ = bv.byte_length;
    Ok(out)
}

/// Parse one `.glb` file into merged `MeshVertex` + `u32` triangle indices.
pub fn parse_glb(bytes: &[u8]) -> Result<(Vec<MeshVertex>, Vec<u32>), String> {
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err("not a valid GLB file".to_string());
    }
    let version = read_u32_le(bytes, 4)?;
    if version != 2 {
        return Err(format!("unsupported glTF version {version}"));
    }
    let mut off = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: Option<&[u8]> = None;
    while off + 8 <= bytes.len() {
        let clen = read_u32_le(bytes, off)? as usize;
        let ctype = read_u32_le(bytes, off + 4)?;
        off += 8;
        let chunk = bytes
            .get(off..off + clen)
            .ok_or_else(|| "truncated GLB chunk".to_string())?;
        match ctype {
            0x4E4F534A => json_chunk = Some(chunk), // "JSON"
            0x004E4942 => bin_chunk = Some(chunk),  // "BIN\0"
            _ => {}
        }
        off += clen;
    }
    let json_bytes = json_chunk.ok_or_else(|| "missing JSON chunk".to_string())?;
    let bin = bin_chunk.ok_or_else(|| "missing BIN chunk".to_string())?;
    let root: GltfRoot =
        serde_json::from_slice(json_bytes).map_err(|e| format!("glTF JSON parse: {e}"))?;

    let mut verts: Vec<MeshVertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    for mesh in &root.meshes {
        for prim in &mesh.primitives {
            let Some(&pos_acc) = prim.attributes.get("POSITION") else {
                continue;
            };
            let positions = read_vec3_accessor(&root, bin, pos_acc)?;
            let normals = match prim.attributes.get("NORMAL") {
                Some(&n_acc) => read_vec3_accessor(&root, bin, n_acc)?,
                None => vec![[0.0, 1.0, 0.0]; positions.len()],
            };
            let mat = prim
                .material
                .and_then(|i| root.materials.get(i));
            let base_color = mat
                .and_then(|m| m.pbr.as_ref())
                .and_then(|p| p.base_color_factor)
                .map(|c| [c[0].powf(1.45), c[1].powf(1.45), c[2].powf(1.45)])
                .unwrap_or([0.65, 0.65, 0.65]);
            let em_fac = mat
                .and_then(|m| m.emissive_factor)
                .unwrap_or([0.0, 0.0, 0.0]);
            let em_max = em_fac[0].max(em_fac[1]).max(em_fac[2]);
            let em_strength = if em_max > 0.01 {
                mat.and_then(|m| m.extensions.as_ref())
                    .and_then(|e| e.emissive_strength.as_ref())
                    .and_then(|s| s.strength)
                    .unwrap_or(1.0)
            } else {
                0.0
            };
            // Emissive parts carry their emission RGB as vertex color so
            // `i.color * i.emissive` in entity.wgsl produces vivid HDR bloom.
            let vert_col = if em_strength > 0.0 { em_fac } else { base_color };
            // `BotBody` stays tintable (`aux = 0.0`) so genetic strain hues
            // color each bot's armor shell; all other Blender materials lock
            // their rich authored color (`aux = 1.0`).
            let tintable = mat.is_some_and(|m| m.name == "BotBody");
            let aux = if tintable { 0.0 } else { 1.0 };

            let base_v = verts.len() as u32;
            for (p, n) in positions.iter().zip(normals.iter()) {
                let nrm = Vec3::from(*n).normalize_or(Vec3::Y).to_array();
                verts.push(MeshVertex {
                    pos: *p,
                    color: vert_col,
                    normal: nrm,
                    emissive: em_strength,
                    aux,
                });
            }
            if let Some(idx_acc) = prim.indices {
                let prim_idx = read_indices_accessor(&root, bin, idx_acc)?;
                indices.extend(prim_idx.into_iter().map(|i| base_v + i));
            } else {
                for i in 0..positions.len() as u32 {
                    indices.push(base_v + i);
                }
            }
        }
    }
    if verts.is_empty() || indices.is_empty() {
        return Err("GLB contained no renderable geometry".to_string());
    }
    Ok((verts, indices))
}

fn resolve_models_dir() -> Option<PathBuf> {
    let cwd = Path::new("assets/models");
    if cwd.is_dir() {
        return Some(cwd.to_path_buf());
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models");
    if manifest.is_dir() {
        return Some(manifest);
    }
    None
}

// --------------------------------------------------------- GPU library

#[derive(Clone, Copy, Debug)]
pub struct ModelSlice {
    pub first_index: u32,
    pub index_count: u32,
}

pub struct ModelLibrary {
    pub vbuf: wgpu::Buffer,
    pub ibuf: wgpu::Buffer,
    pub inst_buf: wgpu::Buffer,
    pub slices: [Option<ModelSlice>; 37],
}

impl ModelLibrary {
    /// Load all Blender `.glb` assets from `assets/models/` into one merged
    /// GPU vertex/index buffer pair. Returns `None` if no models are present.
    pub fn load(device: &wgpu::Device) -> Option<Self> {
        let dir = resolve_models_dir()?;
        let mut all_verts: Vec<MeshVertex> = Vec::new();
        let mut all_indices: Vec<u32> = Vec::new();
        let mut slices: [Option<ModelSlice>; 37] = [None; 37];
        let mut loaded_count = 0usize;

        for id in ModelId::ALL {
            let path = dir.join(id.filename());
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            match parse_glb(&bytes) {
                Ok((verts, indices)) => {
                    let base_v = all_verts.len() as u32;
                    let first_index = all_indices.len() as u32;
                    let index_count = indices.len() as u32;
                    all_verts.extend(verts);
                    all_indices.extend(indices.into_iter().map(|i| base_v + i));
                    slices[id as usize] = Some(ModelSlice {
                        first_index,
                        index_count,
                    });
                    loaded_count += 1;
                }
                Err(e) => eprintln!("[models] failed to parse {}: {e}", path.display()),
            }
        }
        if loaded_count == 0 {
            return None;
        }
        println!(
            "[models] loaded {loaded_count}/{} Blender .glb assets ({} verts, {} tris) from {}",
            ModelId::ALL.len(),
            all_verts.len(),
            all_indices.len() / 3,
            dir.display()
        );
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("models-vb"),
            contents: cast_slice(&all_verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("models-ib"),
            contents: cast_slice(&all_indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let inst_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("models-inst"),
            size: (MAX_MODEL_INSTANCES * std::mem::size_of::<super::entities::EInst>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Some(Self {
            vbuf,
            ibuf,
            inst_buf,
            slices,
        })
    }

    pub fn has(&self, id: ModelId) -> bool {
        self.slices[id as usize].is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_blender_glb_models_parse_cleanly_with_valid_geometry() {
        assert_eq!(ModelId::ALL.len(), 37);
        let dir = resolve_models_dir().expect("assets/models directory must exist");
        for id in ModelId::ALL {
            let path = dir.join(id.filename());
            let bytes = std::fs::read(&path)
                .unwrap_or_else(|e| panic!("missing {}: {e}", path.display()));
            let (verts, indices) = parse_glb(&bytes)
                .unwrap_or_else(|e| panic!("parse_glb {} failed: {e}", id.filename()));
            assert!(!verts.is_empty(), "{} has no vertices", id.filename());
            assert_eq!(indices.len() % 3, 0, "{} partial triangles", id.filename());
            assert!(
                indices.iter().all(|&i| (i as usize) < verts.len()),
                "{} index overflow",
                id.filename()
            );
            for v in &verts {
                assert!(
                    v.pos.iter().all(|f| f.is_finite())
                        && v.normal.iter().all(|f| f.is_finite())
                        && v.color.iter().all(|f| f.is_finite()),
                    "{} has non-finite vertex attributes",
                    id.filename()
                );
            }
        }
    }
}
