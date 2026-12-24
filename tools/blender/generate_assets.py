#!/usr/bin/env python3
"""
Aether Worlds — Headless Blender 5.3 Low-Poly Sci-Fi Colony 3D Asset Generator.

Run via:
    blender --background --python tools/blender/generate_assets.py

Generates crisp, beveled, multi-material low-poly .glb assets into:
    assets/models/<name>.glb

Conventions:
  - Right-handed Y-up (glTF standard; Blender Z-up auto-converted on glTF export
    with export_yup=True so +Z in Blender becomes +Y outward sphere normal in Rust).
  - Footprint fits cleanly inside [-0.48, +0.48] on X/Y in Blender (= X/Z in Rust)
    for standard 1-tile buildings/roads; base sits flush at Z = 0.0 (= Y = 0.0).
  - Every mesh part uses clean Principled BSDF materials with Base Color and
    optional Emission Color + Emission Strength, so both Blender GUI viewing
    and Aether Worlds' instanced wgpu GLB loader render identical rich colors
    and HDR bloom glow.
"""

import math
import os
import sys
import bpy
import bmesh
from mathutils import Euler, Matrix, Vector

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.abspath(os.path.join(SCRIPT_DIR, "..", ".."))
OUT_DIR = os.path.join(REPO_ROOT, "assets", "models")
os.makedirs(OUT_DIR, exist_ok=True)


# ---------------------------------------------------------------------------
# Scene & Material Helpers
# ---------------------------------------------------------------------------

def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def make_mat(name, color, roughness=0.55, metallic=0.15, emission=None, emission_strength=0.0):
    if name in bpy.data.materials:
        return bpy.data.materials[name]
    mat = bpy.data.materials.new(name=name)
    bsdf = mat.node_tree.nodes.get("Principled BSDF") if mat.node_tree else None
    if bsdf:
        bsdf.inputs["Base Color"].default_value = (color[0], color[1], color[2], 1.0)
        bsdf.inputs["Roughness"].default_value = roughness
        bsdf.inputs["Metallic"].default_value = metallic
        if emission is not None and emission_strength > 0.0:
            bsdf.inputs["Emission Color"].default_value = (emission[0], emission[1], emission[2], 1.0)
            bsdf.inputs["Emission Strength"].default_value = emission_strength
    return mat


def palette():
    """Shared cohesive stylized sci-fi colony material palette."""
    return {
        "concrete": make_mat("Concrete", (0.48, 0.50, 0.54), roughness=0.80, metallic=0.05),
        "concrete_dark": make_mat("ConcreteDark", (0.28, 0.30, 0.34), roughness=0.85, metallic=0.05),
        "steel": make_mat("Steel", (0.64, 0.69, 0.76), roughness=0.35, metallic=0.75),
        "steel_dark": make_mat("SteelDark", (0.22, 0.25, 0.30), roughness=0.45, metallic=0.70),
        "hull_white": make_mat("HullWhite", (0.86, 0.89, 0.93), roughness=0.35, metallic=0.20),
        "cobalt": make_mat("Cobalt", (0.16, 0.42, 0.78), roughness=0.40, metallic=0.30),
        "teal": make_mat("Teal", (0.12, 0.62, 0.68), roughness=0.40, metallic=0.30),
        "emerald": make_mat("Emerald", (0.14, 0.68, 0.42), roughness=0.45, metallic=0.20),
        "amber": make_mat("Amber", (0.90, 0.58, 0.14), roughness=0.40, metallic=0.35),
        "rust": make_mat("Rust", (0.72, 0.28, 0.16), roughness=0.65, metallic=0.30),
        "brick": make_mat("Brick", (0.62, 0.26, 0.18), roughness=0.80, metallic=0.05),
        "copper": make_mat("Copper", (0.82, 0.46, 0.24), roughness=0.30, metallic=0.85),
        "gold": make_mat("Gold", (0.92, 0.72, 0.22), roughness=0.28, metallic=0.85),
        "wood": make_mat("Wood", (0.48, 0.31, 0.16), roughness=0.78, metallic=0.0),
        "wood_light": make_mat("WoodLight", (0.66, 0.46, 0.24), roughness=0.72, metallic=0.0),
        "stone": make_mat("Stone", (0.52, 0.53, 0.56), roughness=0.85, metallic=0.0),
        "rubber": make_mat("Rubber", (0.11, 0.12, 0.14), roughness=0.90, metallic=0.05),
        "solar": make_mat("Solar", (0.08, 0.18, 0.42), roughness=0.20, metallic=0.60),
        "purple": make_mat("Purple", (0.48, 0.22, 0.76), roughness=0.35, metallic=0.35),
        # Emissive glow accents (picked up by Aether Worlds HDR bloom!)
        "glow_cyan": make_mat("GlowCyan", (0.20, 0.90, 1.00), roughness=0.15, metallic=0.1,
                              emission=(0.20, 0.92, 1.00), emission_strength=2.2),
        "glow_amber": make_mat("GlowAmber", (1.00, 0.68, 0.18), roughness=0.20, metallic=0.1,
                               emission=(1.00, 0.62, 0.14), emission_strength=2.0),
        "glow_fire": make_mat("GlowFire", (1.00, 0.38, 0.08), roughness=0.25, metallic=0.0,
                              emission=(1.00, 0.36, 0.06), emission_strength=2.6),
        "glow_magenta": make_mat("GlowMagenta", (0.92, 0.30, 1.00), roughness=0.15, metallic=0.1,
                                 emission=(0.92, 0.28, 1.00), emission_strength=2.2),
        "glow_emerald": make_mat("GlowEmerald", (0.20, 0.98, 0.58), roughness=0.15, metallic=0.1,
                                 emission=(0.20, 0.98, 0.58), emission_strength=2.0),
        # Neutral white chassis material for tintable bot body parts
        "bot_body": make_mat("BotBody", (0.96, 0.96, 0.98), roughness=0.35, metallic=0.30),
    }


# ---------------------------------------------------------------------------
# Procedural BMesh Geometry Primitives (clean, beveled, flat-shaded low-poly)
# ---------------------------------------------------------------------------

def finish_obj(bm, name, mat, bevel_width=0.0, bevel_segs=1):
    if bevel_width > 0.0 and len(bm.edges) > 0:
        bmesh.ops.bevel(
            bm,
            geom=list(bm.edges),
            offset=bevel_width,
            segments=bevel_segs,
            affect='EDGES',
            clamp_overlap=True,
        )
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    obj.data.materials.append(mat)
    return obj


def add_box(name, center, size, mat, rot=(0.0, 0.0, 0.0), bevel=0.015):
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    S = Matrix.Diagonal((size[0], size[1], size[2], 1.0))
    R = Euler(rot, 'XYZ').to_matrix().to_4x4()
    T = Matrix.Translation(center)
    bmesh.ops.transform(bm, matrix=T @ R @ S, verts=bm.verts)
    return finish_obj(bm, name, mat, bevel_width=bevel)


def add_cyl(name, center, r1, r2, height, segs, mat, rot=(0.0, 0.0, 0.0), bevel=0.0):
    bm = bmesh.new()
    bmesh.ops.create_cone(
        bm,
        cap_ends=True,
        cap_tris=False,
        segments=segs,
        radius1=r1,
        radius2=r2,
        depth=height,
    )
    R = Euler(rot, 'XYZ').to_matrix().to_4x4()
    T = Matrix.Translation(center)
    bmesh.ops.transform(bm, matrix=T @ R, verts=bm.verts)
    return finish_obj(bm, name, mat, bevel_width=bevel)


def add_beam(name, a, b, r1, r2, segs, mat, bevel=0.0):
    """Tapered faceted segment between two Blender-space points."""
    a, b = Vector(a), Vector(b)
    direction = b - a
    rot = direction.to_track_quat('Z', 'Y').to_euler()
    return add_cyl(
        name,
        (a + b) * 0.5,
        r1,
        r2,
        direction.length,
        segs,
        mat,
        rot=rot,
        bevel=bevel,
    )


def add_ico(name, center, radius, subdiv, mat, scale=(1.0, 1.0, 1.0)):
    bm = bmesh.new()
    bmesh.ops.create_icosphere(bm, subdivisions=subdiv, radius=radius)
    S = Matrix.Diagonal((scale[0], scale[1], scale[2], 1.0))
    T = Matrix.Translation(center)
    bmesh.ops.transform(bm, matrix=T @ S, verts=bm.verts)
    return finish_obj(bm, name, mat)


def add_palm_frond(name, center, angle, length, width, droop, mat):
    """Closed, ridged low-poly leaf radiating along a Blender XY angle."""
    bm = bmesh.new()
    base = bm.verts.new((0.0, 0.0, 0.0))
    left = bm.verts.new((-width, length * 0.42, -droop * 0.25))
    tip = bm.verts.new((0.0, length, -droop))
    right = bm.verts.new((width, length * 0.42, -droop * 0.25))
    ridge = bm.verts.new((0.0, length * 0.45, 0.045))
    under = bm.verts.new((0.0, length * 0.45, -0.025))
    for face in (
        (base, left, ridge),
        (base, ridge, right),
        (left, tip, ridge),
        (ridge, tip, right),
        (base, under, left),
        (base, right, under),
        (left, under, tip),
        (tip, under, right),
    ):
        bm.faces.new(face)
    R = Euler((0.0, 0.0, angle), 'XYZ').to_matrix().to_4x4()
    T = Matrix.Translation(center)
    bmesh.ops.transform(bm, matrix=T @ R, verts=bm.verts)
    return finish_obj(bm, name, mat)


def add_wedge(name, center, size, mat, rot=(0.0, 0.0, 0.0)):
    """Right-triangular prism sloping UP along +Y (becomes -Z/+Z in glTF)."""
    hx, hy, hz = size[0] * 0.5, size[1] * 0.5, size[2] * 0.5
    bm = bmesh.new()
    v0 = bm.verts.new((-hx, -hy, -hz))
    v1 = bm.verts.new((hx, -hy, -hz))
    v2 = bm.verts.new((hx, hy, -hz))
    v3 = bm.verts.new((-hx, hy, -hz))
    v4 = bm.verts.new((hx, hy, hz))
    v5 = bm.verts.new((-hx, hy, hz))
    bm.faces.new((v0, v3, v2, v1))  # bottom
    bm.faces.new((v0, v1, v4, v5))  # slope
    bm.faces.new((v3, v5, v4, v2))  # back vertical
    bm.faces.new((v0, v5, v3))      # left tri
    bm.faces.new((v1, v2, v4))      # right tri
    R = Euler(rot, 'XYZ').to_matrix().to_4x4()
    T = Matrix.Translation(center)
    bmesh.ops.transform(bm, matrix=T @ R, verts=bm.verts)
    return finish_obj(bm, name, mat)


def export_glb(filename):
    path = os.path.join(OUT_DIR, filename)
    bpy.ops.export_scene.gltf(
        filepath=path,
        export_format='GLB',
        export_yup=True,
        export_apply=True,
        export_materials='EXPORT',
        export_normals=True,
        export_texcoords=False,
        export_tangents=False,
        export_animations=False,
    )
    tri_count = 0
    for obj in bpy.context.scene.objects:
        if obj.type == 'MESH':
            obj.data.calc_loop_triangles()
            tri_count += len(obj.data.loop_triangles)
    size_kb = os.path.getsize(path) / 1024.0
    print(f"  [glb] {filename:24s} -> {tri_count:4d} tris  ({size_kb:5.1f} KiB)")


# ---------------------------------------------------------------------------
# BOTS (Z-up in Blender -> Y-up in glTF; +Y forward in Blender -> -Z in glTF)
# ---------------------------------------------------------------------------

def build_bot_miner():
    clear_scene()
    m = palette()
    # Rugged 4-wheel rover base
    add_box("chassis", (0, 0, 0.14), (0.34, 0.42, 0.14), m["steel_dark"], bevel=0.02)
    for sx in (-0.20, 0.20):
        for sy in (-0.13, 0.13):
            add_cyl(f"wheel_{sx}_{sy}", (sx, sy, 0.085), 0.085, 0.085, 0.07, 10, m["rubber"], rot=(0, math.pi / 2, 0))
            add_cyl(f"hub_{sx}_{sy}", (sx * 1.06, sy, 0.085), 0.04, 0.04, 0.08, 8, m["steel"], rot=(0, math.pi / 2, 0))
    # Sculpted armored torso (neutral bot_body so genetic strain color tints cleanly!)
    add_box("torso", (0, -0.02, 0.30), (0.32, 0.30, 0.20), m["bot_body"], bevel=0.03)
    # Beveled domed head + glowing visor
    add_cyl("head", (0, 0.01, 0.45), 0.13, 0.10, 0.13, 8, m["bot_body"], bevel=0.01)
    add_box("visor", (0, 0.11, 0.45), (0.19, 0.06, 0.07), m["glow_cyan"], bevel=0.01)
    # Backpack battery unit + indicator strip
    add_box("pack", (0, -0.19, 0.31), (0.20, 0.10, 0.18), m["steel"], bevel=0.015)
    add_box("pack_led", (0, -0.245, 0.33), (0.12, 0.02, 0.05), m["glow_amber"], bevel=0.0)
    # Articulated right mining drill arm
    add_box("arm", (0.21, 0.08, 0.29), (0.08, 0.24, 0.08), m["amber"], bevel=0.01)
    add_cyl("drill", (0.21, 0.27, 0.29), 0.065, 0.01, 0.20, 8, m["steel"], rot=(math.pi / 2, 0, 0))
    # Antenna mast
    add_cyl("ant", (-0.11, -0.10, 0.56), 0.012, 0.008, 0.16, 6, m["steel"])
    add_ico("ant_tip", (-0.11, -0.10, 0.65), 0.024, 1, m["glow_cyan"])
    export_glb("bot_miner.glb")


def build_bot_hauler():
    clear_scene()
    m = palette()
    # Heavy 6-wheel cargo carrier chassis
    add_box("chassis", (0, 0, 0.13), (0.40, 0.52, 0.12), m["steel_dark"], bevel=0.02)
    for sx in (-0.23, 0.23):
        for sy in (-0.18, 0.0, 0.18):
            add_cyl(f"wheel_{sx}_{sy}", (sx, sy, 0.08), 0.08, 0.08, 0.075, 10, m["rubber"], rot=(0, math.pi / 2, 0))
    # Forward cab (strain-tinted bot_body)
    add_box("cab", (0, 0.14, 0.28), (0.36, 0.20, 0.20), m["bot_body"], bevel=0.03)
    add_box("visor", (0, 0.24, 0.31), (0.26, 0.04, 0.08), m["glow_amber"], bevel=0.01)
    # Rear heavy cargo flatbed with side rails
    add_box("bed", (0, -0.11, 0.22), (0.38, 0.28, 0.06), m["amber"], bevel=0.01)
    for sx in (-0.17, 0.17):
        add_box(f"rail_{sx}", (sx, -0.11, 0.30), (0.04, 0.26, 0.12), m["steel"], bevel=0.008)
    add_box("tail_bar", (0, -0.24, 0.28), (0.34, 0.04, 0.08), m["steel_dark"], bevel=0.008)
    # Dual glowing headlights
    for sx in (-0.12, 0.12):
        add_box(f"hl_{sx}", (sx, 0.265, 0.16), (0.06, 0.02, 0.04), m["glow_cyan"], bevel=0.0)
    export_glb("bot_hauler.glb")


def build_bot_researcher():
    clear_scene()
    m = palette()
    # Sleek hovering science drone: lower hover ring + glow thruster
    add_cyl("ring", (0, 0, 0.14), 0.20, 0.17, 0.07, 12, m["steel_dark"], bevel=0.01)
    add_cyl("thruster", (0, 0, 0.09), 0.11, 0.07, 0.05, 10, m["glow_cyan"])
    # Pearlescent ovoid hull (tintable)
    add_ico("hull", (0, 0, 0.33), 0.19, 2, m["bot_body"], scale=(1.0, 1.05, 0.92))
    # Glowing sensor eye band
    add_cyl("eye_ring", (0, 0.15, 0.35), 0.075, 0.065, 0.05, 10, m["steel_dark"], rot=(math.pi / 2, 0, 0))
    add_ico("eye", (0, 0.18, 0.35), 0.052, 1, m["glow_magenta"])
    # Tilted parabolic dish on top
    add_cyl("mast", (0, -0.04, 0.54), 0.02, 0.015, 0.12, 8, m["steel"])
    add_cyl("dish", (0, -0.02, 0.62), 0.13, 0.04, 0.05, 12, m["hull_white"], rot=(0.45, 0, 0))
    add_ico("dish_tip", (0, 0.01, 0.65), 0.028, 1, m["glow_cyan"])
    # Side sensor wings
    for sx in (-0.22, 0.22):
        add_box(f"wing_{sx}", (sx, -0.02, 0.33), (0.09, 0.18, 0.03), m["cobalt"], rot=(0, sx * 0.6, 0), bevel=0.005)
    export_glb("bot_researcher.glb")


# ---------------------------------------------------------------------------
# BUILDINGS
# ---------------------------------------------------------------------------

def build_colony_core():
    clear_scene()
    m = palette()
    # Heavy octagonal concrete citadel plinth
    add_cyl("plinth", (0, 0, 0.12), 0.56, 0.50, 0.24, 8, m["concrete_dark"], bevel=0.02)
    add_cyl("deck", (0, 0, 0.28), 0.44, 0.40, 0.12, 8, m["hull_white"], bevel=0.015)
    # 4 angled structural buttress fins
    for i in range(4):
        ang = i * math.pi / 2 + math.pi / 4
        cx, cy = math.cos(ang) * 0.34, math.sin(ang) * 0.34
        add_box(f"fin_{i}", (cx, cy, 0.50), (0.12, 0.26, 0.52), m["cobalt"], rot=(0, 0, ang), bevel=0.015)
    # Central command spire
    add_cyl("spire_lo", (0, 0, 0.64), 0.24, 0.17, 0.62, 8, m["hull_white"], bevel=0.015)
    add_cyl("spire_ring", (0, 0, 0.96), 0.22, 0.22, 0.08, 8, m["gold"], bevel=0.01)
    add_cyl("spire_hi", (0, 0, 1.24), 0.14, 0.07, 0.50, 8, m["steel"])
    # Glowing cyan aether-crystal beacon crown
    add_ico("crystal", (0, 0, 1.62), 0.13, 1, m["glow_cyan"], scale=(0.85, 0.85, 1.45))
    # 4 perimeter glowing landing beacons
    for i in range(4):
        ang = i * math.pi / 2
        add_box(f"bcn_{i}", (math.cos(ang) * 0.45, math.sin(ang) * 0.45, 0.27), (0.08, 0.08, 0.06), m["glow_cyan"], bevel=0.0)
    export_glb("colony_core.glb")


def build_city_hub():
    clear_scene()
    m = palette()
    # Hexagonal armored orbital drop-pod base
    add_cyl("base", (0, 0, 0.10), 0.50, 0.44, 0.20, 6, m["steel_dark"], bevel=0.015)
    # 3 splayed landing struts
    for i in range(3):
        ang = i * 2.0 * math.pi / 3.0
        cx, cy = math.cos(ang) * 0.36, math.sin(ang) * 0.36
        add_box(f"leg_{i}", (cx, cy, 0.22), (0.10, 0.24, 0.34), m["steel"], rot=(0.35 * math.sin(ang), -0.35 * math.cos(ang), ang), bevel=0.01)
    # Central drop-pod command module
    add_cyl("pod", (0, 0, 0.46), 0.28, 0.20, 0.54, 6, m["teal"], bevel=0.02)
    add_cyl("collar", (0, 0, 0.76), 0.22, 0.18, 0.10, 6, m["hull_white"])
    # Beacon mast + emerald-cyan glowing core
    add_cyl("mast", (0, 0, 1.02), 0.06, 0.04, 0.44, 6, m["steel"])
    add_ico("beacon", (0, 0, 1.32), 0.11, 1, m["glow_emerald"], scale=(1.0, 1.0, 1.3))
    # Twin compact solar wings
    for sx in (-0.34, 0.34):
        add_box(f"solar_{sx}", (sx, 0, 0.58), (0.24, 0.16, 0.025), m["solar"], rot=(0, -sx * 0.5, 0), bevel=0.004)
    export_glb("city_hub.glb")


def build_wood_storage():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.05), (0.86, 0.86, 0.10), m["concrete"], bevel=0.015)
    # 4 corner timber posts
    for sx in (-0.34, 0.34):
        for sy in (-0.34, 0.34):
            add_box(f"post_{sx}_{sy}", (sx, sy, 0.34), (0.08, 0.08, 0.50), m["wood"], bevel=0.008)
    # Pitched canopy roof (two angled slabs)
    add_box("roof_l", (-0.21, 0, 0.64), (0.48, 0.84, 0.06), m["emerald"], rot=(0, -0.32, 0), bevel=0.01)
    add_box("roof_r", (0.21, 0, 0.64), (0.48, 0.84, 0.06), m["emerald"], rot=(0, 0.32, 0), bevel=0.01)
    # Stacked cylindrical timber log bundles inside
    for row, z in [(3, 0.18), (2, 0.31)]:
        for i in range(row):
            x = (i - (row - 1) * 0.5) * 0.15
            add_cyl(f"log_{row}_{i}", (x, 0, z), 0.068, 0.068, 0.68, 8, m["wood_light"], rot=(math.pi / 2, 0, 0))
    add_box("lamp", (0, 0.38, 0.55), (0.08, 0.06, 0.06), m["glow_amber"], bevel=0.0)
    export_glb("wood_storage.glb")


def build_stone_storage():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.06), (0.88, 0.88, 0.12), m["concrete_dark"], bevel=0.015)
    # Low stone bunker walls on 3 sides
    add_box("wall_b", (0, -0.36, 0.28), (0.84, 0.12, 0.34), m["stone"], bevel=0.015)
    for sx in (-0.36, 0.36):
        add_box(f"wall_{sx}", (sx, 0.02, 0.28), (0.12, 0.68, 0.34), m["stone"], bevel=0.015)
    # Overhead steel crane gantry
    for sx in (-0.36, 0.36):
        add_box(f"g_post_{sx}", (sx, 0.0, 0.56), (0.07, 0.07, 0.36), m["amber"], bevel=0.008)
    add_box("g_beam", (0, 0, 0.74), (0.82, 0.10, 0.09), m["amber"], bevel=0.01)
    # Dressed stone blocks stacked neatly
    for sx in (-0.14, 0.14):
        for sy in (-0.12, 0.14):
            add_box(f"blk_{sx}_{sy}", (sx, sy, 0.22), (0.22, 0.20, 0.20), m["concrete"], bevel=0.015)
    add_box("blk_top", (0.0, -0.02, 0.40), (0.26, 0.22, 0.18), m["stone"], bevel=0.015)
    export_glb("stone_storage.glb")


def build_ore_storage():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.05), (0.86, 0.86, 0.10), m["concrete_dark"], bevel=0.015)
    # 4 angled steel hopper legs
    for sx in (-0.28, 0.28):
        for sy in (-0.28, 0.28):
            add_box(f"leg_{sx}_{sy}", (sx, sy, 0.24), (0.08, 0.08, 0.34), m["steel_dark"], bevel=0.008)
    # Tapered octagonal iron hopper silo
    add_cyl("hopper_lo", (0, 0, 0.36), 0.16, 0.36, 0.24, 8, m["steel_dark"])
    add_cyl("hopper_hi", (0, 0, 0.62), 0.36, 0.34, 0.30, 8, m["rust"], bevel=0.015)
    add_cyl("rim", (0, 0, 0.78), 0.37, 0.37, 0.05, 8, m["amber"])
    # Raw iron ore mound peeking over top
    add_ico("ore_pile", (0, 0, 0.79), 0.24, 1, m["copper"], scale=(1.0, 1.0, 0.55))
    export_glb("ore_storage.glb")


def build_crystal_storage():
    clear_scene()
    m = palette()
    # Octagonal titanium containment pedestal
    add_cyl("base", (0, 0, 0.09), 0.44, 0.38, 0.18, 8, m["steel_dark"], bevel=0.015)
    add_cyl("ring", (0, 0, 0.22), 0.32, 0.28, 0.08, 8, m["steel"], bevel=0.01)
    # 4 curved containment prongs
    for i in range(4):
        ang = i * math.pi / 2 + math.pi / 4
        cx, cy = math.cos(ang) * 0.28, math.sin(ang) * 0.28
        add_box(f"prong_{i}", (cx, cy, 0.50), (0.07, 0.10, 0.48), m["steel"], rot=(0, 0, ang), bevel=0.01)
        add_box(f"ptip_{i}", (cx * 0.85, cy * 0.85, 0.72), (0.05, 0.05, 0.08), m["glow_cyan"], bevel=0.0)
    # Levitating faceted glowing Aether Crystal core!
    add_ico("crystal", (0, 0, 0.58), 0.17, 1, m["glow_cyan"], scale=(0.82, 0.82, 1.45))
    export_glb("crystal_storage.glb")


def build_sawmill():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.05), (0.88, 0.88, 0.10), m["concrete"], bevel=0.015)
    # Main timber-and-steel mill hall
    add_box("hall", (-0.06, 0, 0.32), (0.62, 0.72, 0.44), m["wood"], bevel=0.02)
    # Pitched industrial roof
    add_box("roof_l", (-0.23, 0, 0.62), (0.38, 0.78, 0.06), m["amber"], rot=(0, -0.38, 0), bevel=0.01)
    add_box("roof_r", (0.11, 0, 0.62), (0.38, 0.78, 0.06), m["amber"], rot=(0, 0.38, 0), bevel=0.01)
    # Side circular saw housing + gleaming steel saw blade
    add_box("saw_tbl", (0.31, 0, 0.20), (0.22, 0.52, 0.20), m["steel_dark"], bevel=0.01)
    add_cyl("blade", (0.31, 0, 0.36), 0.14, 0.14, 0.025, 14, m["steel"], rot=(0, math.pi / 2, 0))
    # Exhaust pipe + warm workshop window
    add_cyl("pipe", (-0.24, -0.24, 0.78), 0.055, 0.045, 0.42, 8, m["steel_dark"])
    add_box("win", (-0.06, 0.365, 0.34), (0.32, 0.03, 0.14), m["glow_amber"], bevel=0.0)
    export_glb("sawmill.glb")


def build_stonecutter():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.06), (0.88, 0.88, 0.12), m["concrete_dark"], bevel=0.015)
    # Heavy stone workshop block
    add_box("body", (-0.10, -0.06, 0.34), (0.58, 0.62, 0.44), m["stone"], bevel=0.02)
    add_box("roof", (-0.10, -0.06, 0.59), (0.64, 0.68, 0.08), m["steel"], bevel=0.015)
    # Cyclone dust collector silo on side
    add_cyl("cyc_lo", (0.29, -0.18, 0.32), 0.06, 0.14, 0.24, 10, m["steel"])
    add_cyl("cyc_hi", (0.29, -0.18, 0.56), 0.14, 0.14, 0.26, 10, m["cobalt"], bevel=0.01)
    # Front cutting bench + glowing laser/saw strip
    add_box("bench", (0.22, 0.22, 0.22), (0.30, 0.28, 0.20), m["concrete"], bevel=0.015)
    add_box("cutter", (0.22, 0.22, 0.36), (0.24, 0.04, 0.06), m["glow_cyan"], bevel=0.0)
    export_glb("stonecutter.glb")


def build_workshop():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.05), (0.88, 0.88, 0.10), m["concrete_dark"], bevel=0.015)
    # Ribbed cobalt-blue engineering bay
    add_box("bay", (0, 0, 0.30), (0.74, 0.72, 0.40), m["cobalt"], bevel=0.025)
    # Curved / faceted Quonset roof cylinder
    add_cyl("quonset", (0, 0, 0.50), 0.36, 0.36, 0.72, 10, m["hull_white"], rot=(math.pi / 2, 0, 0))
    # Steel roof ribs
    for sy in (-0.24, 0.0, 0.24):
        add_cyl(f"rib_{sy}", (0, sy, 0.50), 0.38, 0.38, 0.05, 10, m["steel_dark"], rot=(math.pi / 2, 0, 0))
    # Warm glowing fab bay door + side light strip
    add_box("door", (0, 0.365, 0.26), (0.36, 0.04, 0.30), m["glow_amber"], bevel=0.01)
    add_box("awning", (0, 0.41, 0.44), (0.44, 0.14, 0.04), m["amber"], bevel=0.008)
    export_glb("workshop.glb")


def build_smelter():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.06), (0.88, 0.88, 0.12), m["concrete_dark"], bevel=0.015)
    # Heavy brick firebox base
    add_box("firebox", (-0.08, 0, 0.30), (0.56, 0.56, 0.38), m["brick"], bevel=0.02)
    # Glowing molten-orange furnace grates on two sides
    add_box("grate_f", (-0.08, 0.285, 0.26), (0.30, 0.03, 0.18), m["glow_fire"], bevel=0.0)
    add_box("grate_l", (-0.365, 0, 0.26), (0.03, 0.26, 0.18), m["glow_fire"], bevel=0.0)
    # Towering tapered iron blast-furnace chimney stack
    add_cyl("stack_lo", (-0.08, 0, 0.72), 0.24, 0.15, 0.50, 10, m["steel_dark"], bevel=0.01)
    add_cyl("stack_hi", (-0.08, 0, 1.12), 0.14, 0.11, 0.34, 10, m["steel"])
    add_cyl("stack_rim", (-0.08, 0, 1.30), 0.14, 0.14, 0.05, 10, m["glow_fire"])
    # Secondary hot-blast cowper stove + connector pipe
    add_cyl("stove", (0.28, -0.10, 0.44), 0.14, 0.14, 0.64, 10, m["rust"], bevel=0.01)
    add_cyl("pipe", (0.10, -0.10, 0.68), 0.05, 0.05, 0.32, 8, m["copper"], rot=(0, math.pi / 2, 0))
    export_glb("smelter.glb")


def build_aether_refinery():
    clear_scene()
    m = palette()
    add_cyl("base", (0, 0, 0.08), 0.46, 0.42, 0.16, 8, m["steel_dark"], bevel=0.015)
    # Twin glass/plasma distillation towers
    for sx, glow in [(-0.18, m["glow_magenta"]), (0.18, m["glow_cyan"])]:
        add_cyl(f"t_lo_{sx}", (sx, 0, 0.30), 0.14, 0.13, 0.30, 10, m["purple"], bevel=0.01)
        add_cyl(f"t_gl_{sx}", (sx, 0, 0.60), 0.11, 0.11, 0.32, 10, glow)
        add_cyl(f"t_hi_{sx}", (sx, 0, 0.86), 0.14, 0.09, 0.22, 10, m["steel"], bevel=0.01)
    # Horizontal plasma bridge conduit
    add_cyl("bridge", (0, 0, 0.64), 0.05, 0.05, 0.36, 8, m["glow_magenta"], rot=(0, math.pi / 2, 0))
    # Rear cooling fin radiator
    for sy in (-0.28, -0.18):
        add_box(f"fin_{sy}", (0, sy, 0.40), (0.52, 0.035, 0.48), m["steel"], bevel=0.005)
    export_glb("aether_refinery.glb")


def build_research_lab():
    clear_scene()
    m = palette()
    add_box("pad", (0, 0, 0.05), (0.88, 0.88, 0.10), m["concrete"], bevel=0.015)
    # Clean white science annex wing
    add_box("annex", (-0.14, -0.12, 0.26), (0.52, 0.56, 0.32), m["hull_white"], bevel=0.02)
    add_box("win", (-0.14, 0.165, 0.28), (0.36, 0.03, 0.12), m["glow_cyan"], bevel=0.0)
    # Faceted geodesic observatory dome
    add_ico("dome", (0.12, 0.08, 0.38), 0.30, 2, m["hull_white"], scale=(1.0, 1.0, 0.92))
    add_box("slit", (0.12, 0.34, 0.46), (0.09, 0.10, 0.24), m["cobalt"], rot=(-0.4, 0, 0), bevel=0.01)
    # Rooftop parabolic radio telescope dish
    add_cyl("mast", (-0.22, -0.16, 0.52), 0.03, 0.025, 0.22, 8, m["steel_dark"])
    add_cyl("dish", (-0.22, -0.12, 0.66), 0.18, 0.05, 0.06, 12, m["steel"], rot=(0.55, 0.2, 0))
    add_ico("feed", (-0.20, -0.06, 0.72), 0.035, 1, m["glow_cyan"])
    export_glb("research_lab.glb")


def build_charging_station():
    clear_scene()
    m = palette()
    # Hexagonal insulated power base
    add_cyl("base", (0, 0, 0.08), 0.42, 0.36, 0.16, 6, m["steel_dark"], bevel=0.015)
    # Central ribbed copper Tesla induction pylon
    add_cyl("core", (0, 0, 0.52), 0.10, 0.08, 0.76, 8, m["steel"])
    for z in (0.30, 0.46, 0.62, 0.78):
        add_cyl(f"coil_{z}", (0, 0, z), 0.18, 0.18, 0.06, 10, m["copper"], bevel=0.01)
    # Glowing cyan plasma capacitor orb at top
    add_ico("orb", (0, 0, 1.00), 0.16, 2, m["glow_cyan"])
    # 3 perimeter charging emitter fins
    for i in range(3):
        ang = i * 2.0 * math.pi / 3.0
        add_box(f"em_{i}", (math.cos(ang) * 0.28, math.sin(ang) * 0.28, 0.36), (0.06, 0.12, 0.44), m["amber"], rot=(0, 0, ang), bevel=0.008)
    export_glb("charging_station.glb")


def build_launchpad():
    clear_scene()
    m = palette()
    # Heavy octagonal orbital blast pad
    add_cyl("pad", (0, 0, 0.09), 0.58, 0.54, 0.18, 8, m["concrete_dark"], bevel=0.02)
    add_cyl("ring", (0, 0, 0.19), 0.40, 0.36, 0.05, 8, m["amber"])
    add_cyl("blast", (0, 0, 0.21), 0.24, 0.24, 0.03, 8, m["steel_dark"])
    # Twin umbilical gantry service towers
    for sx in (-0.42, 0.42):
        add_box(f"tower_{sx}", (sx, -0.10, 0.68), (0.14, 0.16, 1.08), m["rust"], bevel=0.012)
        add_box(f"arm_{sx}", (sx * 0.62, -0.10, 0.92), (0.24, 0.07, 0.07), m["steel"], bevel=0.006)
        add_ico(f"warn_{sx}", (sx, -0.10, 1.26), 0.045, 1, m["glow_amber"])
    # 4 corner hazard light bollards
    for i in range(4):
        ang = i * math.pi / 2 + math.pi / 4
        add_box(f"bol_{i}", (math.cos(ang) * 0.46, math.sin(ang) * 0.46, 0.22), (0.07, 0.07, 0.10), m["glow_amber"], bevel=0.0)
    export_glb("launchpad.glb")


# ---------------------------------------------------------------------------
# STARSHIP STAGES (modular stack sitting on launchpad)
# ---------------------------------------------------------------------------

def build_starship_stages():
    m = palette()

    # Stage 1: Heavy lower booster + 4 swept fins + 4 rocket engine bells
    clear_scene()
    m = palette()
    add_cyl("s1_body", (0, 0, 0.55), 0.22, 0.20, 0.78, 12, m["hull_white"], bevel=0.01)
    add_cyl("s1_band", (0, 0, 0.24), 0.23, 0.225, 0.12, 12, m["steel_dark"])
    for i in range(4):
        ang = i * math.pi / 2
        cx, cy = math.cos(ang) * 0.25, math.sin(ang) * 0.25
        add_box(f"fin_{i}", (cx, cy, 0.30), (0.18, 0.04, 0.38), m["rust"], rot=(0, 0, ang), bevel=0.006)
        nx, ny = math.cos(ang + math.pi / 4) * 0.11, math.sin(ang + math.pi / 4) * 0.11
        add_cyl(f"bell_{i}", (nx, ny, 0.09), 0.065, 0.035, 0.16, 8, m["steel_dark"])
    export_glb("starship_s1.glb")

    # Stage 2: Mid cryogenic tank + interstage ring
    clear_scene()
    m = palette()
    add_cyl("s2_inter", (0, 0, 0.10), 0.20, 0.19, 0.20, 12, m["steel_dark"])
    add_cyl("s2_tank", (0, 0, 0.50), 0.19, 0.18, 0.62, 12, m["hull_white"], bevel=0.01)
    add_cyl("s2_stripe", (0, 0, 0.50), 0.195, 0.195, 0.10, 12, m["cobalt"])
    for sx in (-0.20, 0.20):
        add_cyl(f"pipe_{sx}", (sx, 0, 0.48), 0.025, 0.025, 0.56, 6, m["copper"])
    export_glb("starship_s2.glb")

    # Stage 3: Crew habitat module + glowing blue portholes + gold ring
    clear_scene()
    m = palette()
    add_cyl("s3_hab", (0, 0, 0.34), 0.18, 0.16, 0.68, 12, m["hull_white"], bevel=0.01)
    add_cyl("s3_gold", (0, 0, 0.12), 0.19, 0.19, 0.10, 12, m["gold"])
    for i in range(6):
        ang = i * math.pi / 3
        add_box(f"port_{i}", (math.cos(ang) * 0.165, math.sin(ang) * 0.165, 0.42), (0.04, 0.07, 0.07), m["glow_cyan"], rot=(0, 0, ang), bevel=0.0)
    export_glb("starship_s3.glb")

    # Stage 4: Nosecone fairing + Aether Drive beacon tip
    clear_scene()
    m = palette()
    add_cyl("s4_cone", (0, 0, 0.34), 0.16, 0.02, 0.68, 12, m["hull_white"])
    add_cyl("s4_collar", (0, 0, 0.08), 0.17, 0.16, 0.10, 12, m["amber"])
    add_ico("s4_tip", (0, 0, 0.74), 0.06, 1, m["glow_cyan"], scale=(0.8, 0.8, 1.5))
    export_glb("starship_s4.glb")


# ---------------------------------------------------------------------------
# CIVIL ENGINEERING: ROADS, BRIDGES, RAMPS
# ---------------------------------------------------------------------------

def build_road_tile():
    clear_scene()
    m = palette()
    # Beveled interlocking concrete highway slab
    add_box("slab", (0, 0, 0.045), (0.94, 0.94, 0.09), m["concrete"], bevel=0.015)
    # Recessed darker asphalt center pad
    add_box("asphalt", (0, 0, 0.085), (0.72, 0.72, 0.03), m["concrete_dark"], bevel=0.008)
    # Subtle glowing center navigation stud
    add_box("stud", (0, 0, 0.102), (0.14, 0.14, 0.015), m["glow_cyan"], bevel=0.0)
    export_glb("road_tile.glb")


def build_bridge_deck():
    clear_scene()
    m = palette()
    # Sculpted elevated viaduct bridge deck
    add_box("deck", (0, 0, 0.07), (0.96, 0.96, 0.14), m["concrete"], bevel=0.015)
    add_box("surface", (0, 0, 0.145), (0.76, 0.76, 0.03), m["concrete_dark"], bevel=0.008)
    # Corner glowing steel bollards
    for sx in (-0.42, 0.42):
        for sy in (-0.42, 0.42):
            add_cyl(f"bol_{sx}_{sy}", (sx, sy, 0.24), 0.035, 0.03, 0.20, 6, m["steel"])
            add_ico(f"lit_{sx}_{sy}", (sx, sy, 0.35), 0.028, 1, m["glow_amber"])
    export_glb("bridge_deck.glb")


def build_ramp_wedge():
    clear_scene()
    m = palette()
    # Sloped stone-and-steel ramp wedge (unit length, unit rise)
    add_wedge("wedge", (0, 0, 0.50), (0.82, 1.0, 1.0), m["stone"])
    # Side curb rails along the slope
    for sx in (-0.41, 0.41):
        add_box(f"rail_{sx}", (sx, 0, 0.56), (0.06, 1.36, 0.10), m["steel"], rot=(math.pi / 4, 0, 0), bevel=0.01)
    # Glowing traction strips up the incline
    for t in (-0.25, 0.05, 0.30):
        add_box(f"strip_{t}", (0, t, 0.52 + t), (0.42, 0.08, 0.03), m["glow_cyan"], rot=(math.pi / 4, 0, 0), bevel=0.0)
    export_glb("ramp_wedge.glb")


def build_tree_terran():
    clear_scene()
    m = palette()
    add_cyl("trunk", (0, 0, 0.36), 0.085, 0.052, 0.72, 7, m["wood"], bevel=0.008)
    # Three broad faceted crown tiers, each turned slightly for a handcrafted silhouette.
    tiers = [
        (0.82, 0.58, 0.38, 0.22, 0.0),
        (1.12, 0.48, 0.30, 0.14, 0.24),
        (1.36, 0.38, 0.22, 0.012, 0.48),
    ]
    for i, (z, height, r1, r2, yaw) in enumerate(tiers):
        add_cyl(f"crown_{i}", (0, 0, z), r1, r2, height, 8, m["emerald"], rot=(0, 0, yaw), bevel=0.006)
    export_glb("tree_terran.glb")


def build_tree_palm():
    clear_scene()
    m = palette()
    points = []
    for i in range(6):
        t = i / 5.0
        points.append((0.12 * t * t, 0.025 * math.sin(math.pi * t), 0.06 + 1.19 * t))
    add_cyl("root", (0, 0, 0.035), 0.075, 0.065, 0.07, 7, m["wood_light"], bevel=0.004)
    for i in range(5):
        r1 = 0.075 + (0.045 - 0.075) * (i / 5.0)
        r2 = 0.075 + (0.045 - 0.075) * ((i + 1) / 5.0)
        add_beam(f"curved_trunk_{i}", points[i], points[i + 1], r1, r2, 7, m["wood_light"], bevel=0.005)
    crown = points[-1]
    for i in range(5):
        add_palm_frond(
            f"frond_{i}",
            crown,
            i * math.tau / 5.0 + 0.18,
            length=0.34,
            width=0.075,
            droop=0.13,
            mat=m["emerald"],
        )
    for i, (dx, dy) in enumerate(((-0.035, 0.0), (0.035, 0.015), (0.0, -0.04))):
        add_ico(f"coconut_{i}", (crown[0] + dx, crown[1] + dy, crown[2] - 0.075), 0.042, 1, m["wood"])
    export_glb("tree_palm.glb")


def build_tree_alpine():
    clear_scene()
    m = palette()
    evergreen = make_mat("DeepEvergreen", (0.055, 0.24, 0.16), roughness=0.82, metallic=0.0)
    snow = make_mat("SnowFrost", (0.88, 0.93, 0.98), roughness=0.88, metallic=0.0)
    add_cyl("trunk", (0, 0, 0.40), 0.065, 0.035, 0.80, 7, m["wood"], bevel=0.006)
    for i in range(5):
        z = 0.48 + i * 0.25
        height = 0.58 - i * 0.06
        radius = 0.34 - i * 0.052
        mat = snow if i >= 3 else evergreen
        add_cyl(f"pine_tier_{i}", (0, 0, z), radius, 0.012 if i == 4 else 0.07, height, 8, mat, rot=(0, 0, i * 0.19), bevel=0.005)
    export_glb("tree_alpine.glb")


def build_tree_desert():
    clear_scene()
    m = palette()
    bark = make_mat("DesertAmberBark", (0.46, 0.34, 0.18), roughness=0.86, metallic=0.0)
    sage = make_mat("AmberSageCanopy", (0.34, 0.43, 0.21), roughness=0.80, metallic=0.0)
    points = [(0, 0, 0.08), (-0.05, 0.02, 0.32), (0.04, -0.02, 0.58), (-0.03, 0.03, 0.82)]
    add_cyl("root", (0, 0, 0.04), 0.078, 0.070, 0.08, 6, bark, bevel=0.005)
    for i in range(3):
        add_beam(f"gnarled_trunk_{i}", points[i], points[i + 1], 0.078 - i * 0.012, 0.066 - i * 0.012, 6, bark, bevel=0.006)
    branches = [
        ((-0.03, 0.03, 0.78), (-0.22, 0.02, 1.00)),
        ((0.02, 0.01, 0.80), (0.20, -0.03, 1.02)),
        ((0.0, 0.02, 0.80), (0.02, 0.20, 1.03)),
    ]
    for i, (a, b) in enumerate(branches):
        add_beam(f"acacia_branch_{i}", a, b, 0.045, 0.022, 6, bark, bevel=0.004)
    # A broad, almost flat faceted umbrella rather than a rounded deciduous crown.
    add_ico("umbrella_canopy", (0, 0, 1.06), 0.42, 1, sage, scale=(1.0, 1.0, 0.22))
    export_glb("tree_desert.glb")


def build_ore_crystal():
    clear_scene()
    m = palette()
    basalt = make_mat("DarkBasalt", (0.085, 0.095, 0.12), roughness=0.92, metallic=0.05)
    add_cyl("basalt_base", (0, 0, 0.10), 0.38, 0.32, 0.20, 7, basalt, bevel=0.015)
    spires = [
        ((-0.16, -0.02, 0.14), (-0.25, 0.01, 0.68), 0.105),
        ((0.02, 0.08, 0.14), (0.06, 0.10, 0.84), 0.12),
        ((0.16, -0.05, 0.14), (0.27, -0.08, 0.60), 0.09),
    ]
    for i, (a, b, radius) in enumerate(spires):
        add_beam(f"cyan_spire_{i}", a, b, radius, 0.006, 5, m["glow_cyan"])
    export_glb("ore_crystal.glb")


def build_tunnel_arch():
    clear_scene()
    m = palette()
    # Clear opening: X = +/-0.41 (0.82 wide), Z = 0..1.15 below the lintel.
    # Deep, stepped stone courses keep the narrow pillars visually heavy while
    # preserving the standard [-0.48, +0.48] footprint.
    block_h = 1.15 / 3.0
    for sx in (-0.445, 0.445):
        for level in range(3):
            depth = (0.26, 0.32, 0.38)[level]
            mat = m["stone"] if level % 2 == 0 else m["concrete"]
            add_box(
                f"pillar_{sx}_{level}",
                (sx, 0, (level + 0.5) * block_h),
                (0.07, depth, block_h),
                mat,
                bevel=0.009,
            )
    add_box("timber_lintel", (0, 0, 1.21), (0.96, 0.34, 0.12), m["wood_light"], bevel=0.012)
    # Nine tangent beveled voussoirs form a curved stone arch above the lintel.
    radius = 0.445
    arc_len = 2.0 * radius * math.sin(math.pi / 16.0)
    for i in range(9):
        theta = i * math.pi / 8.0
        center = (radius * math.cos(theta), 0, 1.15 + radius * math.sin(theta))
        mat = m["concrete"] if i % 2 == 0 else m["stone"]
        add_box(
            f"voussoir_{i}",
            center,
            (arc_len, 0.28, 0.07),
            mat,
            rot=(0, math.pi / 2.0 - theta, 0),
            bevel=0.007,
        )
    # The amber keystone lantern faces local +Z after glTF's Y-up conversion.
    add_box("keystone_lantern", (0, -0.20, 1.59), (0.13, 0.10, 0.16), m["glow_amber"], bevel=0.008)
    export_glb("tunnel_arch.glb")


def main():
    print(f"[blender] Generating Aether Worlds 3D assets -> {OUT_DIR}")
    build_bot_miner()
    build_bot_hauler()
    build_bot_researcher()
    build_colony_core()
    build_city_hub()
    build_wood_storage()
    build_stone_storage()
    build_ore_storage()
    build_crystal_storage()
    build_sawmill()
    build_stonecutter()
    build_workshop()
    build_smelter()
    build_aether_refinery()
    build_research_lab()
    build_charging_station()
    build_launchpad()
    build_starship_stages()
    build_road_tile()
    build_bridge_deck()
    build_ramp_wedge()
    build_tree_terran()
    build_tree_palm()
    build_tree_alpine()
    build_tree_desert()
    build_ore_crystal()
    build_tunnel_arch()
    print("[blender] Done! Generated 30 sculpted .glb assets.")


if __name__ == "__main__":
    main()
