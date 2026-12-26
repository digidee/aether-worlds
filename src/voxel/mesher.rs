//! M11 WATERTIGHT 360° CUBE-SPHERE MESHER: each face partitions into 4×4
//! chunks of 16×16 tiles (96 chunks). Per tile:
//! - TOP QUAD at `height` — 4 exact equiangular corner points
//!   (`cube_to_sphere(face, u, v)` …), outward spherical normal, per-vertex
//!   AO darkened where neighbouring tiles are higher (seamless: neighbours
//!   come from `step_tile`, so AO crosses cube edges too);
//! - CLIFF SIDE WALLS down to every lower cardinal neighbour (crisp outward
//!   tangent normal) — walls also fill the radial gaps ACROSS face seams,
//!   keeping the whole sphere watertight;
//! - translucent WATER QUADS at `SEA_LEVEL - 0.12` with coastal-foam `aux`
//!   mask into the water pass;
//! - M13: mineral resources (Stone / IronOre / AetherCore) are COMPLETE
//!   full-size terrain voxels (raised tile + mineral surface block +
//!   emissive top/wall quads); Wood nodes are bold chunky Minecraft-style
//!   trees (thick trunk + two-tier canopy) aligned to `tile_normal`.
//!
//! CCW outward winding everywhere (FrontFace::Ccw). `MeshVertex` layout is
//! POD and mirrors voxel.wgsl exactly.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use rayon::prelude::*;

use super::{
    CHUNK, FACE_N, LAYER_H, MAX_H, PLANET_R, SEA_LEVEL, TileCoord, World, cube_to_sphere, step_tile,
};
use super::PlanetTheme;
use crate::voxel::block::Block;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct MeshVertex {
    pub pos: [f32; 3],
    pub color: [f32; 3], // material color * AO (AO baked into vertex color)
    pub normal: [f32; 3],
    pub emissive: f32,
    /// Per-vertex aux mask: 1 = water coastal foam band, 0 elsewhere.
    pub aux: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ChunkMesh {
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeshMode {
    Opaque,
    /// Translucent fluid pass (per-tile ocean quads at sea level - 0.12).
    Water,
}

/// AO level 0..3 (darker = more occluded) for the corner of tile `t`
/// towards neighbour offsets (du, dv). Neighbours via `step_tile` => the AO
/// is seamless across cube-face edges.
fn ao_level(w: &World, t: TileCoord, du: i32, dv: i32) -> u8 {
    let h = w.height(t) as i64;
    let s1 = w.height(step_tile(t, du, 0)) as i64;
    let s2 = w.height(step_tile(t, 0, dv)) as i64;
    let c = w.height(step_tile(t, du, dv)) as i64;
    if s1 > h && s2 > h {
        if c > h {
            0
        } else {
            1
        }
    } else if c > h {
        2
    } else {
        3
    }
}

fn ao_float(level: u8) -> f32 {
    [1.0f32, 0.80, 0.62, 0.38][level as usize]
}

fn corner_dir(face: super::Face, u: u32, v: u32, du: f32, dv: f32) -> Vec3 {
    cube_to_sphere(face, u as f32 + du, v as f32 + dv)
}

fn radius_at(h: u8) -> f32 {
    PLANET_R + h as f32 * LAYER_H
}

type Wall = (i32, i32, Vec3, [(f32, f32); 2]);

/// M22: per-theme terrain palette shift applied to surface-block colors
/// when emitting terrain quads. `Terran` returns the base color UNCHANGED;
/// each other class reads unmistakably unique from orbit AND surface:
/// tropical emerald + pale beaches (Archipelago), icy highlands + cold
/// blue-grey rock (FrozenAlpine), charcoal basalt + smoky rust
/// (VolcanicIron), golden dunes + terracotta ridges (AetherDesert).
fn theme_terrain_color(theme: PlanetTheme, surf: Block, base: [f32; 3]) -> [f32; 3] {
    match theme {
        PlanetTheme::Terran => base,
        PlanetTheme::Archipelago => match surf {
            // Lush bright tropical grass.
            Block::Grass => [0.16, 0.68, 0.24],
            // Crisp pale beaches.
            Block::Sand => [0.93, 0.88, 0.68],
            Block::Dirt => [0.52, 0.38, 0.22],
            _ => base,
        },
        PlanetTheme::FrozenAlpine => match surf {
            // Bright crisp snow/ice highlands.
            Block::Snow => [0.97, 0.99, 1.0],
            Block::Ice => [0.74, 0.90, 1.0],
            // Cold blue-grey rock.
            Block::Stone | Block::IronOre | Block::AetherCore => {
                [base[0] * 0.82, base[1] * 0.95, base[2] * 1.18]
            }
            Block::Grass => [0.30, 0.52, 0.42], // frosted tundra
            _ => base,
        },
        PlanetTheme::VolcanicIron => match surf {
            // Dark charcoal basalt ridges.
            Block::Obsidian => [0.10, 0.09, 0.12],
            Block::Stone => [0.24, 0.21, 0.22],
            // Smoky rust rock.
            Block::IronOre => [0.48, 0.22, 0.12],
            // Dark ash valleys.
            Block::Dirt => [0.22, 0.18, 0.16],
            Block::Sand => [0.30, 0.24, 0.20],
            _ => base,
        },
        PlanetTheme::AetherDesert => match surf {
            // Warm golden-ochre dunes.
            Block::Sand => [0.92, 0.74, 0.34],
            // Sun-baked terracotta rock ridges.
            Block::Stone | Block::IronOre | Block::AetherCore => {
                [base[0] * 1.25, base[1] * 0.82, base[2] * 0.62]
            }
            Block::Grass => [0.42, 0.58, 0.20], // oasis fringe
            _ => base,
        },
    }
}

fn emit_quad(
    out: &mut ChunkMesh,
    p: [Vec3; 4],
    normal: Vec3,
    colors: [[f32; 3]; 4],
    emissive: f32,
    aux: f32,
) {
    let base = out.vertices.len() as u32;
    for (i, &pos) in p.iter().enumerate() {
        out.vertices.push(MeshVertex {
            pos: pos.to_array(),
            color: colors[i],
            normal: normal.to_array(),
            emissive,
            aux,
        });
    }
    out.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Oriented box (6 quads, CCW outward) with basis (t1, t2, up) right-handed.
#[allow(clippy::too_many_arguments)]
fn push_box(
    out: &mut ChunkMesh,
    center: Vec3,
    up: Vec3,
    t1: Vec3,
    t2: Vec3,
    hx: f32,
    hy: f32,
    hz: f32,
    color: [f32; 3],
    emissive: f32,
) {
    let p = |a: f32, b: f32, c: f32| center + t1 * (hx * a) + t2 * (hy * b) + up * (hz * c);
    // +up / -up
    emit_quad(
        out,
        [p(-1.0, -1.0, 1.0), p(1.0, -1.0, 1.0), p(1.0, 1.0, 1.0), p(-1.0, 1.0, 1.0)],
        up,
        [color; 4],
        emissive,
        0.0,
    );
    emit_quad(
        out,
        [p(1.0, -1.0, -1.0), p(-1.0, -1.0, -1.0), p(-1.0, 1.0, -1.0), p(1.0, 1.0, -1.0)],
        -up,
        [color; 4],
        emissive,
        0.0,
    );
    // +t1 / -t1
    emit_quad(
        out,
        [
            p(1.0, -1.0, -1.0),
            p(1.0, 1.0, -1.0),
            p(1.0, 1.0, 1.0),
            p(1.0, -1.0, 1.0),
        ],
        t1,
        [color; 4],
        emissive,
        0.0,
    );
    emit_quad(
        out,
        [
            p(-1.0, 1.0, -1.0),
            p(-1.0, -1.0, -1.0),
            p(-1.0, -1.0, 1.0),
            p(-1.0, 1.0, 1.0),
        ],
        -t1,
        [color; 4],
        emissive,
        0.0,
    );
    // +t2 / -t2
    emit_quad(
        out,
        [
            p(1.0, 1.0, -1.0),
            p(-1.0, 1.0, -1.0),
            p(-1.0, 1.0, 1.0),
            p(1.0, 1.0, 1.0),
        ],
        t2,
        [color; 4],
        emissive,
        0.0,
    );
    emit_quad(
        out,
        [
            p(-1.0, -1.0, -1.0),
            p(1.0, -1.0, -1.0),
            p(1.0, -1.0, 1.0),
            p(-1.0, -1.0, 1.0),
        ],
        -t2,
        [color; 4],
        emissive,
        0.0,
    );
}

/// Surface node geometry. M13: mineral resources (Stone / IronOre /
/// AetherCore) ARE complete full-size terrain voxels — the raised tile +
/// mineral surface block IS the node, so NO pebble boxes are emitted for
/// them (a small fallback nodule is kept only for nodes that were never
/// raised, e.g. on the guaranteed-flat landing plateau). Wood trees are
/// bold, chunky Minecraft-style full-voxel trees: thick solid trunk +
/// full two-tier leafy canopy.
fn push_node(out: &mut ChunkMesh, w: &World, t: TileCoord) {
    let Some(node) = w.node_at(t) else { return };
    if w.skip_wood_nodes && node.kind == Block::Wood {
        return;
    }
    let up = t.normal();
    let helper = if up.abs().dot(Vec3::Y) > 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let t1 = up.cross(helper).normalize();
    let t2 = up.cross(t1).normalize();
    let base = t.surface_pos(w.height(t));
    let color = node.kind.color();
    match node.kind {
        Block::Wood => {
            // M13: bold chunky Minecraft-style tree — thick solid trunk +
            // full two-tier voxel leafy canopy + crown.
            push_box(out, base + up * 0.50, up, t1, t2, 0.18, 0.18, 0.50, Block::Wood.color(), 0.0);
            push_box(
                out,
                base + up * 1.16,
                up,
                t1,
                t2,
                0.46,
                0.46,
                0.34,
                Block::Leaves.color(),
                0.0,
            );
            push_box(
                out,
                base + up * 1.60,
                up,
                t1,
                t2,
                0.30,
                0.30,
                0.22,
                Block::Leaves.color(),
                0.0,
            );
        }
        Block::Stone | Block::IronOre | Block::AetherCore => {
            // Full terrain voxel (raised tile + mineral surface block). Only
            // when the tile was NOT raised (landing plateau) keep a small
            // fallback nodule so the node stays visible + harvestable.
            if w.overlay.get(&t) != Some(&node.kind) {
                push_box(out, base + up * 0.16, up, t1, t2, 0.26, 0.22, 0.16, color, node.kind.emissive());
            }
        }
        Block::Quartz | Block::TitaniumOre => {
            // Vivid emissive crystal cluster.
            push_box(out, base + up * 0.34, up, t1, t2, 0.13, 0.13, 0.34, color, node.kind.emissive());
            push_box(
                out,
                base + up * 0.20 + t1 * 0.22 + t2 * 0.10,
                up,
                t1,
                t2,
                0.09,
                0.09,
                0.20,
                color,
                node.kind.emissive(),
            );
        }
        _ => {
            // Coal seams / copper nodules.
            push_box(out, base + up * 0.14, up, t1, t2, 0.24, 0.20, 0.14, color, node.kind.emissive());
        }
    }
}

/// Emit solid occupancy layers only around carved columns. Uncarved terrain
/// keeps the original single-top-quad/fast cliff-wall path in mesh_face_chunk.
fn push_voxel_column(out: &mut ChunkMesh, w: &World, t: TileCoord, walls: &[Wall; 4]) {
    let h = w.height(t);
    let surf = w.surface_block(t);
    let base_col = theme_terrain_color(w.theme, surf, surf.color());
    let base_em = surf.emissive();
    let ao = [
        ao_level(w, t, -1, -1),
        ao_level(w, t, 1, -1),
        ao_level(w, t, 1, 1),
        ao_level(w, t, -1, 1),
    ];
    let surface_colors = ao.map(|l| {
        let f = ao_float(l);
        [base_col[0] * f, base_col[1] * f, base_col[2] * f]
    });
    let surface_side = [base_col[0] * 0.72, base_col[1] * 0.72, base_col[2] * 0.72];
    let rock = [0.34, 0.35, 0.39];
    let ceiling = [0.22, 0.23, 0.27];
    let dirs = [
        corner_dir(t.face, t.u, t.v, 0.0, 0.0),
        corner_dir(t.face, t.u, t.v, 1.0, 0.0),
        corner_dir(t.face, t.u, t.v, 1.0, 1.0),
        corner_dir(t.face, t.u, t.v, 0.0, 1.0),
    ];
    // In cutaway mode the highest carved air layer marks the tunnel bore;
    // every solid layer above it is roof and is omitted from the mesh.
    let cutaway_roof_start = if w.tunnel_cutaway && w.has_carved_cavity(t) {
        (1..=h)
            .rev()
            .find(|&y| !w.is_solid(t, y))
            .map(|air_y| air_y + 1)
    } else {
        None
    };
    for y in 0..=MAX_H {
        if cutaway_roof_start.is_some_and(|roof_y| y >= roof_y) {
            continue;
        }
        if !w.is_solid(t, y) {
            continue;
        }
        let r_top = radius_at(y);
        let r_bot = if y == 0 {
            PLANET_R - LAYER_H
        } else {
            radius_at(y - 1)
        };
        if !w.is_solid(t, y + 1) {
            let pts = dirs.map(|d| d * r_top);
            let (colors, emissive) = if y == h {
                (surface_colors, base_em)
            } else {
                ([rock; 4], 0.0)
            };
            emit_quad(out, pts, t.normal(), colors, emissive, 0.0);
        }
        if y > 0 && !w.is_solid(t, y - 1) {
            // Reverse the top winding so the tunnel ceiling points downward.
            let pts = [
                dirs[0] * r_bot,
                dirs[3] * r_bot,
                dirs[2] * r_bot,
                dirs[1] * r_bot,
            ];
            emit_quad(out, pts, -t.normal(), [ceiling; 4], 0.0, 0.0);
        }
        for &(a, b, nrm, corners) in walls {
            let nt = step_tile(t, a, b);
            if w.is_solid(nt, y) {
                continue;
            }
            let e0t = corner_dir(t.face, t.u, t.v, corners[0].0, corners[0].1) * r_top;
            let e1t = corner_dir(t.face, t.u, t.v, corners[1].0, corners[1].1) * r_top;
            let e0b = corner_dir(t.face, t.u, t.v, corners[0].0, corners[0].1) * r_bot;
            let e1b = corner_dir(t.face, t.u, t.v, corners[1].0, corners[1].1) * r_bot;
            let (color, emissive) = if y == h {
                (surface_side, base_em * 0.75)
            } else {
                (rock, 0.0)
            };
            emit_quad(
                out,
                [e0t, e0b, e1b, e1t],
                nrm,
                [color; 4],
                emissive,
                0.0,
            );
        }
    }
}

/// Mesh one 16×16-tile chunk of one face without applying player knowledge.
/// This legacy entry point is retained for world-generation and other
/// simulation-facing callers; player rendering uses `mesh_face_chunk_known`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn mesh_face_chunk(w: &World, face: super::Face, cx: u32, cy: u32, mode: MeshMode) -> ChunkMesh {
    mesh_face_chunk_impl(w, None, face, cx, cy, mode)
}

/// Mesh only tiles that the player has discovered. Unknown tiles emit no
/// terrain or surface-node geometry, so hidden minerals cannot enter a GPU
/// mesh even before the fog shader discards their fragments.
#[cfg_attr(not(test), allow(dead_code))]
pub fn mesh_face_chunk_known(
    w: &World,
    discovered: &[u8],
    face: super::Face,
    cx: u32,
    cy: u32,
    mode: MeshMode,
) -> ChunkMesh {
    mesh_face_chunk_impl(w, Some(discovered), face, cx, cy, mode)
}

fn mesh_face_chunk_impl(
    w: &World,
    discovered: Option<&[u8]>,
    face: super::Face,
    cx: u32,
    cy: u32,
    mode: MeshMode,
) -> ChunkMesh {
    let mut out = ChunkMesh::default();
    let u0 = cx * CHUNK;
    let v0 = cy * CHUNK;
    for du in 0..CHUNK {
        for dv in 0..CHUNK {
            let u = u0 + du;
            let v = v0 + dv;
            if u >= FACE_N || v >= FACE_N {
                continue;
            }
            let t = TileCoord::new(face, u, v);
            if discovered.is_some_and(|known| {
                known.get(t.index()).copied().unwrap_or(0)
                    < crate::sim::DISCOVERED_KNOWN_THRESHOLD
            }) {
                continue;
            }
            let h = w.height(t);
            if mode == MeshMode::Water {
                if h < SEA_LEVEL {
                    let rw = PLANET_R + (SEA_LEVEL as f32 - 0.12) * LAYER_H;
                    let mut foam = 0.0f32;
                    for (a, b) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                        if w.height(step_tile(t, a, b)) >= SEA_LEVEL {
                            foam = 1.0;
                        }
                    }
                    let pts = [
                        corner_dir(face, u, v, 0.0, 0.0),
                        corner_dir(face, u, v, 1.0, 0.0),
                        corner_dir(face, u, v, 1.0, 1.0),
                        corner_dir(face, u, v, 0.0, 1.0),
                    ]
                    .map(|d| d * rw);
                    let mut col = [
                        w.water_tint[0] * 0.85,
                        w.water_tint[1] * 0.85,
                        w.water_tint[2] * 0.85,
                    ];
                    // M22 VolcanicIron: hot yellow shoreline foam on the
                    // glowing magma seas.
                    if w.theme == PlanetTheme::VolcanicIron && foam > 0.5 {
                        col = [1.0, 0.78, 0.25];
                    }
                    emit_quad(&mut out, pts, t.normal(), [col; 4], w.ocean_glow, foam);
                }
                continue;
            }
            // Edge corner offsets ordered so that
            // cross(bottom - top_a, top_b - top_a) == outward normal.
            let walls: [Wall; 4] = [
                (1, 0, face.u_axis(), [(1.0, 0.0), (1.0, 1.0)]),
                (-1, 0, -face.u_axis(), [(0.0, 1.0), (0.0, 0.0)]),
                (0, 1, face.v_axis(), [(1.0, 1.0), (0.0, 1.0)]),
                (0, -1, -face.v_axis(), [(0.0, 0.0), (1.0, 0.0)]),
            ];
            let carved_nearby = w.has_carved_cavity(t)
                || [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                    .into_iter()
                    .any(|(a, b)| w.has_carved_cavity(step_tile(t, a, b)));
            if carved_nearby {
                push_voxel_column(&mut out, w, t, &walls);
            } else {
                // ---- Crisp uncarved top quad (equiangular corners, AO) ----
                let rh = radius_at(h);
                let pts = [
                    corner_dir(face, u, v, 0.0, 0.0),
                    corner_dir(face, u, v, 1.0, 0.0),
                    corner_dir(face, u, v, 1.0, 1.0),
                    corner_dir(face, u, v, 0.0, 1.0),
                ]
                .map(|d| d * rh);
                let surf = w.surface_block(t);
                // M22: per-theme palette shift (Terran = unchanged base).
                let base_col = theme_terrain_color(w.theme, surf, surf.color());
                // M13: full-voxel surface materials — terrain top quads (and the
                // cliff walls below) carry the surface block's emissive so
                // AetherCore crystal voxels glow on ALL sides and IronOre catches
                // a warm metallic sheen.
                let base_em = surf.emissive();
                let ao = [
                    ao_level(w, t, -1, -1),
                    ao_level(w, t, 1, -1),
                    ao_level(w, t, 1, 1),
                    ao_level(w, t, -1, 1),
                ];
                let colors = ao.map(|l| {
                    let f = ao_float(l);
                    [base_col[0] * f, base_col[1] * f, base_col[2] * f]
                });
                emit_quad(&mut out, pts, t.normal(), colors, base_em, 0.0);
                // ---- Cliff side walls to lower neighbours (seam-crossing) ----
                for &(a, b, nrm, corners) in walls.iter() {
                    let nt = step_tile(t, a, b);
                    let neighbor_unknown = discovered.is_some_and(|known| {
                        known.get(nt.index()).copied().unwrap_or(0)
                            < crate::sim::DISCOVERED_KNOWN_THRESHOLD
                    });
                    // Seal discovered cliff edges down to PLANET_R when bordering
                    // unexplored terrain so the crust never looks paper-thin and
                    // hidden neighbor heights cannot leak across the fog frontier.
                    let nh = if neighbor_unknown { 0 } else { w.height(nt) };
                    if nh >= h {
                        continue;
                    }
                    let e0t = corner_dir(face, u, v, corners[0].0, corners[0].1) * rh;
                    let e1t = corner_dir(face, u, v, corners[1].0, corners[1].1) * rh;
                    let rn = radius_at(nh);
                    let e0b = corner_dir(face, u, v, corners[0].0, corners[0].1) * rn;
                    let e1b = corner_dir(face, u, v, corners[1].0, corners[1].1) * rn;
                    let side = [
                        base_col[0] * 0.72,
                        base_col[1] * 0.72,
                        base_col[2] * 0.72,
                    ];
                    emit_quad(
                        &mut out,
                        [e0t, e0b, e1b, e1t],
                        nrm,
                        [side; 4],
                        base_em * 0.75,
                        0.0,
                    );
                }
            }
            // ---- Surface node geometry ----
            push_node(&mut out, w, t);
        }
    }
    out
}

/// Remesh every dirty chunk (opaque + water) without applying player knowledge.
pub fn remesh_dirty(w: &mut World) -> Vec<(super::Face, u32, u32, ChunkMesh, ChunkMesh)> {
    remesh_dirty_impl(w, None)
}

/// Remesh dirty chunks using only discovered terrain and resources.
pub fn remesh_dirty_known(
    w: &mut World,
    discovered: &[u8],
) -> Vec<(super::Face, u32, u32, ChunkMesh, ChunkMesh)> {
    remesh_dirty_impl(w, Some(discovered))
}

fn remesh_dirty_impl(
    w: &mut World,
    discovered: Option<&[u8]>,
) -> Vec<(super::Face, u32, u32, ChunkMesh, ChunkMesh)> {
    let mut dirty = Vec::new();
    for fi in 0..6 {
        let face = [
            super::Face::PosY,
            super::Face::NegY,
            super::Face::PosX,
            super::Face::NegX,
            super::Face::PosZ,
            super::Face::NegZ,
        ][fi];
        for cx in 0..crate::voxel::FACE_CHUNKS {
            for cy in 0..crate::voxel::FACE_CHUNKS {
                if w.is_dirty(face, cx, cy) {
                    dirty.push((face, cx, cy));
                }
            }
        }
    }
    let mesh = |(face, cx, cy)| {
        (
            face,
            cx,
            cy,
            mesh_face_chunk_impl(&*w, discovered, face, cx, cy, MeshMode::Opaque),
            mesh_face_chunk_impl(&*w, discovered, face, cx, cy, MeshMode::Water),
        )
    };
    let out: Vec<_> = if dirty.len() == 1 {
        dirty.into_iter().map(mesh).collect()
    } else {
        dirty.into_par_iter().map(mesh).collect()
    };
    for (face, cx, cy, _, _) in &out {
        w.clear_dirty(*face, *cx, *cy);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::r#gen::generate;

    fn mk(seed: u64) -> World {
        let mut w = World::new(seed);
        generate(&mut w, seed);
        w
    }

    fn face_mesh(w: &World, face: crate::voxel::Face, mode: MeshMode) -> ChunkMesh {
        let mut m = ChunkMesh::default();
        for cx in 0..crate::voxel::FACE_CHUNKS {
            for cy in 0..crate::voxel::FACE_CHUNKS {
                let c = mesh_face_chunk(w, face, cx, cy, mode);
                let base = m.vertices.len();
                m.vertices.extend(c.vertices);
                m.indices.extend(c.indices.iter().map(|&i| i + base as u32));
            }
        }
        m
    }

    fn tri_normal(m: &ChunkMesh, tri: usize) -> (Vec3, Vec3) {
        let [a, b, c] = [0u32, 1, 2].map(|k| Vec3::from(m.vertices[m.indices[tri * 3 + k as usize] as usize].pos));
        ((b - a).cross(c - a).normalize(), (a + b + c) / 3.0)
    }

    #[test]
    fn watertight_mesh_on_all_six_faces_outward_ccw() {
        let w = mk(11);
        let mut total_top_tiles = 0usize;
        for &face in &crate::voxel::Face::ALL {
            let m = face_mesh(&w, face, MeshMode::Opaque);
            assert!(!m.vertices.is_empty() && !m.indices.is_empty(), "{face:?} empty");
            assert_eq!(m.indices.len() % 3, 0, "{face:?} partial triangles");
            assert!(
                m.indices.iter().all(|&i| (i as usize) < m.vertices.len()),
                "{face:?} index overflow"
            );
            // Every triangle CCW with geometric winding matching its vertex normal.
            for t in 0..m.indices.len() / 3 {
                let (n, _centroid) = tri_normal(&m, t);
                let vn = Vec3::from(m.vertices[m.indices[t * 3] as usize].normal);
                assert!(
                    n.dot(vn) > 0.5,
                    "{face:?} tri {t} inverted winding: n={n:?} vn={vn:?}"
                );
            }
            // Top quads: one per tile => vertex count multiple of 4 and at
            // least 4 per tile (walls/nodes add more).
            total_top_tiles += m.vertices.len() / 4;
            assert!(m.vertices.len() >= 4 * 4096, "{face:?} too few verts");
        }
        assert!(total_top_tiles >= 6 * 4096);
    }

    #[test]
    fn seam_walls_fill_every_height_step() {
        // Walls must exist for every height drop across ALL neighbour pairs
        // (including across the 12 cube-face seams) => zero radial cracks.
        let w = mk(11);
        let mut expected_walls = 0usize;
        for &face in &crate::voxel::Face::ALL {
            for u in 0..FACE_N {
                for v in 0..FACE_N {
                    let t = TileCoord::new(face, u, v);
                    let h = w.height(t) as i64;
                    for (a, b) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                        let nh = w.height(step_tile(t, a, b)) as i64;
                        if nh < h {
                            expected_walls += 1;
                        }
                    }
                }
            }
        }
        // Mesh all faces and count wall quads (side quads have a tangent
        // normal with ~zero radial component; top quads have radial normals).
        let mut wall_quads = 0usize;
        for &face in &crate::voxel::Face::ALL {
            let m = face_mesh(&w, face, MeshMode::Opaque);
            for t in 0..m.indices.len() / 3 {
                let (n, _) = tri_normal(&m, t);
                // Wall triangles: normal perpendicular to the radial dir of
                // their centroid (|dot| small vs |n||c|).
                if n.dot(Vec3::from(m.vertices[m.indices[t * 3] as usize].pos).normalize()).abs() < 0.5 {
                    wall_quads += 1;
                }
            }
        }
        // Each wall quad = 2 triangles; node boxes also contribute non-radial
        // triangles, so assert walls >= expected (boxes add extra).
        assert!(
            wall_quads >= expected_walls * 2 / 2,
            "walls {wall_quads} < expected {expected_walls}"
        );
        assert!(wall_quads > 0);
    }

    #[test]
    fn water_quads_at_sea_level_with_coastal_foam() {
        let w = mk(1337);
        let rw = PLANET_R + (SEA_LEVEL as f32 - 0.12) * LAYER_H;
        let mut ocean = 0usize;
        let mut coast = 0usize;
        let mut deep = 0usize;
        for &face in &crate::voxel::Face::ALL {
            let m = face_mesh(&w, face, MeshMode::Water);
            assert!(!m.vertices.is_empty(), "{face:?} no water");
            for v in &m.vertices {
                let r = Vec3::from(v.pos).length();
                assert!((r - rw).abs() < 1e-3, "water radius {r} != {rw}");
                ocean += 1;
                if v.aux > 0.5 {
                    coast += 1;
                } else {
                    deep += 1;
                }
            }
        }
        assert!(ocean > 4 * 4096, "ocean tiles: {ocean}");
        assert!(coast > 100, "foam: {coast}");
        assert!(deep > 100, "deep water: {deep}");
    }

    #[test]
    fn node_geometry_and_crystal_emissive() {
        let w = mk(11);
        assert!(!w.nodes.is_empty());
        // M13: AetherCore nodes ARE full terrain voxels — the raised tile's
        // own top quad must emit the vivid crystal glow.
        let crystal = w
            .nodes
            .iter()
            .find(|n| n.kind == Block::AetherCore)
            .expect("crystal node");
        let mut m = ChunkMesh::default();
        for cx in 0..crate::voxel::FACE_CHUNKS {
            for cy in 0..crate::voxel::FACE_CHUNKS {
                let c = mesh_face_chunk(&w, crystal.tile.face, cx, cy, MeshMode::Opaque);
                let base = m.vertices.len();
                m.vertices.extend(c.vertices);
                m.indices.extend(c.indices.iter().map(|&i| i + base as u32));
            }
        }
        assert!(
            m.vertices
                .iter()
                .any(|v| (v.emissive - Block::AetherCore.emissive()).abs() < 1e-4),
            "AetherCore terrain voxel does not glow"
        );
        // Wood trees: bold chunky geometry — trunk + canopy boxes exist.
        let tree = w.nodes.iter().find(|n| n.kind == Block::Wood).expect("tree");
        let mut tm = ChunkMesh::default();
        for cx in 0..crate::voxel::FACE_CHUNKS {
            for cy in 0..crate::voxel::FACE_CHUNKS {
                let c = mesh_face_chunk(&w, tree.tile.face, cx, cy, MeshMode::Opaque);
                let base = tm.vertices.len();
                tm.vertices.extend(c.vertices);
                tm.indices.extend(c.indices.iter().map(|&i| i + base as u32));
            }
        }
        let has_color = |col: [f32; 3]| {
            tm.vertices
                .iter()
                .any(|v| v.color.iter().zip(col).all(|(a, b)| (a - b).abs() < 1e-4))
        };
        assert!(has_color(Block::Wood.color()), "tree trunk missing");
        assert!(has_color(Block::Leaves.color()), "tree canopy missing");
        assert!(tm.vertices.len() > m.vertices.len() / 8, "tree geometry missing");
    }

    #[test]
    fn remesh_dirty_clears_and_returns() {
        let mut w = mk(7);
        let first = remesh_dirty(&mut w);
        assert_eq!(first.len(), 96, "all chunks dirty after gen");
        assert!(remesh_dirty(&mut w).is_empty(), "nothing dirty after remesh");
        let t = TileCoord::new(crate::voxel::Face::PosY, 20, 20);
        w.set_height(t, 8);
        let again = remesh_dirty(&mut w);
        assert!(!again.is_empty(), "height change re-dirties");
        assert!(again.iter().all(|&(f, cx, cy, ..)| !w.is_dirty(f, cx, cy)));
    }

    #[test]
    fn set_height_on_cube_face_seam_dirties_neighbor_face_and_stays_watertight() {
        use crate::voxel::Face;

        let mut w = mk(11);
        w.nodes.clear(); // keep the exact wall-quad count independent of props
        let t = TileCoord::new(Face::NegY, 63, 55);
        let nt = step_tile(t, 1, 0);
        assert_ne!(t.face, nt.face, "test tile must cross a cube-face seam");
        w.set_height(t, 9);
        w.set_height(nt, 8);
        remesh_dirty(&mut w);

        // Lowering t below nt makes the adjacent face emit a new cliff wall.
        w.set_height(t, 7);
        assert!(w.is_dirty(nt.face, nt.u / CHUNK, nt.v / CHUNK));
        remesh_dirty(&mut w);

        let mut expected_walls = 0usize;
        for face in Face::ALL {
            for u in 0..FACE_N {
                for v in 0..FACE_N {
                    let tile = TileCoord::new(face, u, v);
                    for (a, b) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                        if w.height(step_tile(tile, a, b)) < w.height(tile) {
                            expected_walls += 1;
                        }
                    }
                }
            }
        }

        let mut actual_walls = 0usize;
        let mut adjacent_mesh = None;
        for face in Face::ALL {
            let m = face_mesh(&w, face, MeshMode::Opaque);
            assert_eq!(m.vertices.len() % 4, 0, "nodes cleared: expected quads");
            let side_normals = [face.u_axis(), -face.u_axis(), face.v_axis(), -face.v_axis()];
            for q in m.vertices.as_chunks::<4>().0 {
                let normal = Vec3::from(q[0].normal);
                if side_normals.iter().any(|n| normal.dot(*n) > 0.999) {
                    actual_walls += 1;
                }
            }
            for tri in 0..m.indices.len() / 3 {
                let (normal, _) = tri_normal(&m, tri);
                let vertex_normal = Vec3::from(m.vertices[m.indices[tri * 3] as usize].normal);
                assert!(normal.dot(vertex_normal) > 0.5, "inverted seam triangle");
            }
            if face == nt.face {
                adjacent_mesh = Some(m);
            }
        }
        assert_eq!(actual_walls, expected_walls, "every height step needs one wall");

        // Verify the specific new wall on nt's shared edge, from radius 8 to 7.
        let m = adjacent_mesh.expect("adjacent face mesh");
        let edge_dirs = [
            corner_dir(t.face, t.u, t.v, 1.0, 0.0),
            corner_dir(t.face, t.u, t.v, 1.0, 1.0),
        ];
        let nt_side_normals = [
            nt.face.u_axis(),
            -nt.face.u_axis(),
            nt.face.v_axis(),
            -nt.face.v_axis(),
        ];
        let seam_wall = m.vertices.as_chunks::<4>().0.iter().any(|q| {
            let normal = Vec3::from(q[0].normal);
            if !nt_side_normals.iter().any(|n| normal.dot(*n) > 0.999) {
                return false;
            }
            let on_shared_edge = q.iter().all(|v| {
                let dir = Vec3::from(v.pos).normalize();
                edge_dirs.iter().any(|d| (dir - *d).length() < 1e-4)
            });
            let min_r = q
                .iter()
                .map(|v| Vec3::from(v.pos).length())
                .fold(f32::INFINITY, f32::min);
            let max_r = q
                .iter()
                .map(|v| Vec3::from(v.pos).length())
                .fold(f32::NEG_INFINITY, f32::max);
            on_shared_edge
                && min_r <= radius_at(7) + 1e-3
                && max_r >= radius_at(8) - 1e-3
        });
        assert!(seam_wall, "adjacent face did not rebuild the seam cliff wall");
    }

    #[test]
    fn carved_tunnel_creates_open_3d_bore_with_floor_walls_and_ceiling() {
        use crate::voxel::Face;

        let mut w = mk(11);
        w.nodes.clear();
        let t = TileCoord::new(Face::PosY, 20, 20);
        w.set_height(t, 11);
        for (a, b) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            w.set_height(step_tile(t, a, b), 6);
        }
        w.carve_tunnel(t, 6);

        for y in 0..=6 {
            assert!(w.is_solid(t, y), "floor/bedrock layer {y} must be solid");
        }
        assert!(!w.is_solid(t, 7) && !w.is_solid(t, 8), "two air layers");
        for y in 9..=11 {
            assert!(w.is_solid(t, y), "stone roof layer {y} must remain solid");
        }
        assert_eq!(w.height(t), 11, "roof preserves the outer surface height");

        let m = mesh_face_chunk(&w, t.face, t.u / CHUNK, t.v / CHUNK, MeshMode::Opaque);
        let dirs = [
            corner_dir(t.face, t.u, t.v, 0.0, 0.0),
            corner_dir(t.face, t.u, t.v, 1.0, 0.0),
            corner_dir(t.face, t.u, t.v, 1.0, 1.0),
            corner_dir(t.face, t.u, t.v, 0.0, 1.0),
        ];
        let side_normals = [t.face.u_axis(), -t.face.u_axis(), t.face.v_axis(), -t.face.v_axis()];
        let mut floor_quad = false;
        let mut ceiling_quad = false;
        let mut mouth_blocked = false;
        for q in m.vertices.as_chunks::<4>().0 {
            let normal = Vec3::from(q[0].normal);
            let center = (Vec3::from(q[0].pos)
                + Vec3::from(q[1].pos)
                + Vec3::from(q[2].pos)
                + Vec3::from(q[3].pos))
                / 4.0;
            let at_radius = |r: f32| {
                q.iter()
                    .all(|v| (Vec3::from(v.pos).length() - r).abs() < 1e-3)
            };
            if at_radius(radius_at(6))
                && normal.dot(t.normal()) > 0.999
                && center.normalize().dot(t.normal()) > 0.9999
            {
                floor_quad = true;
            }
            if at_radius(radius_at(8)) && normal.dot(-t.normal()) > 0.999 {
                ceiling_quad = true;
            }
            let on_t_edges = q.iter().all(|v| {
                let dir = Vec3::from(v.pos).normalize();
                dirs.iter().any(|d| (dir - *d).length() < 1e-4)
            });
            let is_side = side_normals.iter().any(|n| normal.dot(*n) > 0.999);
            if on_t_edges && is_side {
                let min_r = q
                    .iter()
                    .map(|v| Vec3::from(v.pos).length())
                    .fold(f32::INFINITY, f32::min);
                let max_r = q
                    .iter()
                    .map(|v| Vec3::from(v.pos).length())
                    .fold(f32::NEG_INFINITY, f32::max);
                if max_r <= radius_at(8) + 1e-3 && min_r < radius_at(8) - 1e-3 {
                    mouth_blocked = true;
                }
            }
        }
        assert!(floor_quad, "carved tunnel floor quad missing");
        assert!(ceiling_quad, "downward stone ceiling quad missing");
        assert!(!mouth_blocked, "a side wall still closes the carved mouth");
        for tri in 0..m.indices.len() / 3 {
            let (normal, _) = tri_normal(&m, tri);
            let vertex_normal = Vec3::from(m.vertices[m.indices[tri * 3] as usize].normal);
            assert!(normal.dot(vertex_normal) > 0.5, "inverted tunnel triangle");
        }

        // A two-step hill keeps a one-voxel roof; a one-step hill opens to a
        // trench and lowers its phantom height to the tunnel floor.
        let short_hill = step_tile(t, 2, 0);
        w.set_height(short_hill, 8);
        w.carve_tunnel(short_hill, 6);
        assert_eq!(w.height(short_hill), 8);
        assert!(!w.is_solid(short_hill, 7) && w.is_solid(short_hill, 8));
        let trench = step_tile(t, 0, 2);
        w.set_height(trench, 7);
        w.carve_tunnel(trench, 6);
        assert_eq!(w.height(trench), 6);
        assert!(w.is_solid(trench, 6) && !w.is_solid(trench, 7));

        // A floor requested above a low column must not fill it into a hill.
        let low = step_tile(t, 0, -2);
        w.set_height(low, 5);
        w.carve_tunnel(low, 9);
        assert_eq!(w.height(low), 5);
        assert!(w.is_solid(low, 5) && !w.is_solid(low, 6));
    }

    #[test]
    fn tunnel_cutaway_hides_roof_layers_and_exposes_tunnel_floor() {
        use crate::voxel::Face;

        let mut w = World::new(24);
        let t = TileCoord::new(Face::PosY, 20, 20);
        w.set_height(t, 11);
        for (a, b) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            w.set_height(step_tile(t, a, b), 6);
        }
        w.carve_tunnel(t, 6);
        let chunk = (t.u / CHUNK, t.v / CHUNK);
        let solid = mesh_face_chunk(&w, t.face, chunk.0, chunk.1, MeshMode::Opaque);
        assert!(
            solid
                .vertices
                .iter()
                .any(|v| (Vec3::from(v.pos).length() - radius_at(11)).abs() < 1e-3),
            "solid tunnel roof was not meshed"
        );

        w.tunnel_cutaway = true;
        let cutaway =
            mesh_face_chunk(&w, t.face, chunk.0, chunk.1, MeshMode::Opaque);
        assert!(
            cutaway
                .vertices
                .iter()
                .all(|v| Vec3::from(v.pos).length() <= radius_at(6) + 1e-3),
            "cutaway still emits solid tunnel roof layers"
        );
        let floor_exposed = cutaway.vertices.as_chunks::<4>().0.iter().any(|q| {
            let normal = Vec3::from(q[0].normal);
            let center = (Vec3::from(q[0].pos)
                + Vec3::from(q[1].pos)
                + Vec3::from(q[2].pos)
                + Vec3::from(q[3].pos))
                / 4.0;
            q.iter()
                .all(|v| (Vec3::from(v.pos).length() - radius_at(6)).abs() < 1e-3)
                && normal.dot(t.normal()) > 0.999
                && center.normalize().dot(t.normal()) > 0.9999
        });
        assert!(floor_exposed, "open tunnel floor quad missing in cutaway");
    }

    #[test]
    fn knowledge_mesh_omits_undiscovered_terrain_and_nodes() {
        let mut w = World::new(99);
        let t = TileCoord::new(crate::voxel::Face::NegY, 0, 0);
        w.add_node(crate::voxel::SurfaceNode {
            tile: t,
            kind: Block::AetherCore,
        });
        let mut discovered = vec![0u8; 6 * crate::voxel::FACE_TILES];
        discovered[t.index()] = 255;
        let known = mesh_face_chunk_known(
            &w,
            &discovered,
            t.face,
            t.u / CHUNK,
            t.v / CHUNK,
            MeshMode::Opaque,
        );
        assert!(!known.vertices.is_empty(), "known tile was not meshed");

        discovered[t.index()] = 0;
        let hidden = mesh_face_chunk_known(
            &w,
            &discovered,
            t.face,
            t.u / CHUNK,
            t.v / CHUNK,
            MeshMode::Opaque,
        );
        assert!(
            hidden.vertices.is_empty(),
            "undiscovered terrain or mineral node reached the mesh"
        );
    }
}