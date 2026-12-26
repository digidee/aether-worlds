#!/usr/bin/env python3
"""Generate the seven deep-mining and landmark Aether Worlds GLB assets.

Run headless with Blender 5.3:
    blender --background --python tools/blender/generate_deep_and_landmarks.py

This companion reuses the original generator's geometry and material helpers.
It does not import or run the original main() function.
"""

import importlib.util
import math
import os
import sys

import bpy


sys.dont_write_bytecode = True

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location(
    "aether_original_assets", os.path.join(SCRIPT_DIR, "generate_assets.py")
)
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)

OUT_DIR = g.OUT_DIR
add_box = g.add_box
add_cyl = g.add_cyl
add_beam = g.add_beam
add_ico = g.add_ico
add_ring = g.add_ring
add_pipe_path = g.add_pipe_path


def export_glb(filename):
    """Match generate_assets.py exactly, without its filename detail pass."""
    path = os.path.join(OUT_DIR, filename)
    bounds = mesh_bounds()
    limit = 0.36 if filename == "bot_deep_miner.glb" else 0.48
    if filename.startswith("landmark_"):
        limit = 0.75
    if filename == "mine_shaft.glb":
        limit = 0.48
    min_z, max_z, min_x, max_x, min_y, max_y = bounds
    assert min_z >= -0.00001, (filename, "base below zero", bounds)
    assert max(abs(min_x), abs(max_x), abs(min_y), abs(max_y)) <= limit + 0.00001, (
        filename, "footprint exceeded", bounds, limit
    )
    if filename == "bot_deep_miner.glb":
        assert 0.65 <= max_z <= 0.71, (filename, bounds)
    elif filename == "mine_shaft.glb":
        assert 1.12 <= max_z <= 1.18, (filename, bounds)
    else:
        assert 1.30 <= max_z <= 2.10, (filename, bounds)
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
    print(
        f"  [glb] {filename:29s} -> {tri_count:5d} tris  "
        f"({size_kb:6.1f} KiB) bounds={bounds}"
    )


def mesh_bounds():
    points = [
        obj.matrix_world @ vertex.co
        for obj in bpy.context.scene.objects
        if obj.type == 'MESH'
        for vertex in obj.data.vertices
    ]
    return (
        min(p.z for p in points), max(p.z for p in points),
        min(p.x for p in points), max(p.x for p in points),
        min(p.y for p in points), max(p.y for p in points),
    )


def add_wave_fin(name, side, mat):
    """Closed curved sea-fin silhouette, extruded across local Y."""
    outline = [
        (0.16, 0.82), (0.31, 0.65), (0.43, 0.43),
        (0.53, 0.17), (0.57, 0.08), (0.42, 0.11),
        (0.31, 0.29), (0.22, 0.48), (0.12, 0.64),
    ]
    bm = g.bmesh.new()
    front = [bm.verts.new((side * x, -0.045, z)) for x, z in outline]
    back = [bm.verts.new((side * x, 0.045, z)) for x, z in outline]
    bm.faces.new(front)
    bm.faces.new(list(reversed(back)))
    for i in range(len(outline)):
        j = (i + 1) % len(outline)
        bm.faces.new((front[i], front[j], back[j], back[i]))
    return g.finish_obj(bm, name, mat, bevel_width=0.008)


def build_bot_deep_miner():
    g.clear_scene()
    m = g.palette()
    for side in (-1, 1):
        x = side * 0.265
        add_box(f"tread_{side}", (x, -0.01, 0.115), (0.13, 0.58, 0.18),
                m["rubber"], bevel=0.025)
        add_box(f"skirt_{side}", (side * 0.337, -0.01, 0.16), (0.025, 0.54, 0.13),
                m["steel_dark"], bevel=0.008)
        for i, y in enumerate((-0.21, -0.07, 0.07, 0.21)):
            add_cyl(f"roller_{side}_{i}", (side * 0.342, y, 0.095), 0.065, 0.065,
                    0.022, 10, m["rubber"], rot=(0, math.pi / 2, 0), bevel=0.003)
            add_cyl(f"roller_hub_{side}_{i}", (side * 0.351, y, 0.095), 0.030, 0.030,
                    0.016, 8, m["steel"], rot=(0, math.pi / 2, 0), bevel=0.002)
        for i in range(7):
            y = -0.24 + i * 0.08
            add_box(f"tread_lug_top_{side}_{i}", (x, y, 0.202), (0.12, 0.035, 0.022),
                    m["steel_dark"], bevel=0.003)
            add_box(f"tread_lug_bottom_{side}_{i}", (x, y, 0.011), (0.12, 0.035, 0.022),
                    m["rubber"], bevel=0.003)
    add_box("underframe", (0, -0.02, 0.22), (0.38, 0.42, 0.10), m["steel_dark"], bevel=0.015)
    add_box("torso", (0, -0.045, 0.34), (0.34, 0.32, 0.22), m["bot_body"], bevel=0.025)
    add_box("cab", (0, 0.085, 0.43), (0.30, 0.20, 0.18), m["bot_body"], bevel=0.025)
    add_box("brow", (0, 0.182, 0.49), (0.32, 0.055, 0.075), m["steel_dark"], bevel=0.008)
    add_box("front_armor", (0, 0.16, 0.30), (0.30, 0.08, 0.13), m["steel"], bevel=0.012)
    for side in (-1, 1):
        add_beam(f"roll_cage_{side}", (side * 0.17, -0.14, 0.39),
                 (side * 0.20, -0.11, 0.60), 0.018, 0.018, 6, m["steel"], bevel=0.002)
        add_beam(f"roll_cage_top_{side}", (side * 0.20, -0.11, 0.60),
                 (side * 0.14, 0.08, 0.57), 0.018, 0.018, 6, m["steel"], bevel=0.002)
        add_ico(f"roll_joint_{side}", (side * 0.20, -0.11, 0.60), 0.027, 1, m["amber"])
        add_box(f"headlamp_frame_{side}", (side * 0.105, 0.207, 0.525),
                (0.085, 0.035, 0.065), m["steel_dark"], bevel=0.006)
        add_box(f"headlamp_{side}", (side * 0.105, 0.228, 0.525),
                (0.060, 0.014, 0.042), m["glow_cyan"], bevel=0.003)
    add_box("plasma_pack", (0, -0.245, 0.35), (0.26, 0.12, 0.20), m["steel"], bevel=0.018)
    add_box("plasma_strip", (0, -0.312, 0.35), (0.18, 0.018, 0.065), m["glow_amber"], bevel=0.003)
    for side in (-1, 1):
        add_cyl(f"capacitor_{side}", (side * 0.16, -0.23, 0.37), 0.045, 0.045,
                0.18, 8, m["steel_dark"], bevel=0.005)
    add_cyl("drill_cone", (0, 0.27, 0.34), 0.012, 0.105, 0.18, 10,
            m["steel"], rot=(math.pi / 2, 0, 0), bevel=0.0)
    for flute in range(2):
        points = []
        for i in range(25):
            t = i / 24.0
            angle = math.tau * 1.65 * t + flute * math.pi
            radius = 0.105 * (1.0 - t) + 0.018
            points.append((math.cos(angle) * radius, 0.185 + 0.16 * t,
                           0.34 + math.sin(angle) * radius))
        add_pipe_path(f"drill_spiral_{flute}", points, 0.011,
                      m["copper"] if flute == 0 else m["amber"], segs=6)
    for i, (y, radius) in enumerate(((0.20, 0.09), (0.25, 0.075), (0.30, 0.05))):
        add_ring(f"drill_collar_{i}", (0, y, 0.34), radius, radius * 0.72, 0.014,
                 10, m["copper"] if i % 2 == 0 else m["amber"], rot=(math.pi / 2, 0, 0))
    add_cyl("beacon_base", (0, -0.04, 0.585), 0.055, 0.045, 0.07, 8, m["steel_dark"], bevel=0.004)
    add_ico("hazard_beacon", (0, -0.04, 0.645), 0.035, 1, m["glow_amber"])
    export_glb("bot_deep_miner.glb")


def build_mine_shaft():
    g.clear_scene()
    m = g.palette()
    add_cyl("collar_low", (0, 0, 0.10), 0.46, 0.44, 0.20, 8, m["concrete_dark"], bevel=0.015)
    add_cyl("collar_high", (0, 0, 0.22), 0.37, 0.34, 0.10, 8, m["concrete"], bevel=0.010)
    add_cyl("pit_dark", (0, 0, 0.278), 0.27, 0.27, 0.018, 8, m["rubber"], bevel=0.0)
    add_ring("pit_lip", (0, 0, 0.29), 0.31, 0.26, 0.035, 8, m["steel_dark"])
    for i in range(8):
        angle = math.tau * i / 8.0 + math.pi / 8.0
        add_box(f"chevron_{i}", (math.cos(angle) * 0.385, math.sin(angle) * 0.385, 0.285),
                (0.115, 0.042, 0.050), m["amber"], rot=(0, 0, angle + math.pi / 2), bevel=0.004)
    corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)]
    for i, (sx, sy) in enumerate(corners):
        add_beam(f"derrick_leg_{i}", (sx * 0.30, sy * 0.27, 0.20),
                 (sx * 0.13, sy * 0.11, 1.01), 0.034, 0.026, 6,
                 m["steel_dark"] if i % 2 else m["steel"], bevel=0.003)
    for level in range(4):
        t0 = level / 4.0
        t1 = (level + 1) / 4.0
        z0 = 0.20 + 0.81 * t0
        z1 = 0.20 + 0.81 * t1
        w0 = 0.30 + (0.13 - 0.30) * t0
        d0 = 0.27 + (0.11 - 0.27) * t0
        w1 = 0.30 + (0.13 - 0.30) * t1
        d1 = 0.27 + (0.11 - 0.27) * t1
        for sy in (-1, 1):
            add_beam(f"brace_front_{level}_{sy}", (-w0, sy * d0, z0),
                     (w1, sy * d1, z1), 0.012, 0.012, 6, m["steel"])
        for sx in (-1, 1):
            add_beam(f"brace_side_{level}_{sx}", (sx * w0, -d0, z0),
                     (sx * w1, d1, z1), 0.012, 0.012, 6, m["steel_dark"])
    add_box("tower_platform", (0, 0, 1.035), (0.32, 0.28, 0.07), m["steel"], bevel=0.008)
    for sx in (-1, 1):
        add_beam(f"guide_rail_{sx}", (sx * 0.09, 0.025, 0.18),
                 (sx * 0.09, 0.025, 1.00), 0.014, 0.014, 6, m["steel_dark"], bevel=0.002)
    add_ring("pulley_rim", (0, -0.015, 0.895), 0.245, 0.185, 0.070, 16,
             m["gold"], rot=(math.pi / 2, 0, 0), bevel=0.003)
    add_ring("pulley_amber", (0, -0.055, 0.895), 0.235, 0.205, 0.018, 16,
             m["amber"], rot=(math.pi / 2, 0, 0))
    add_cyl("pulley_hub", (0, -0.015, 0.895), 0.065, 0.065, 0.14, 10,
            m["steel"], rot=(math.pi / 2, 0, 0), bevel=0.004)
    for i in range(6):
        angle = math.tau * i / 6.0
        add_beam(f"pulley_spoke_{i}", (math.cos(angle) * 0.055, -0.015, 0.895 + math.sin(angle) * 0.055),
                 (math.cos(angle) * 0.19, -0.015, 0.895 + math.sin(angle) * 0.19),
                 0.014, 0.014, 6, m["steel"])
    add_ring("headlamp_crown", (0, 0, 1.105), 0.12, 0.078, 0.045, 12, m["glow_amber"])
    add_ico("depth_beacon", (0, 0, 1.125), 0.025, 1, m["glow_cyan"])
    add_box("control_cabin", (0.34, -0.035, 0.47), (0.20, 0.30, 0.42), m["cobalt"], bevel=0.018)
    add_box("control_roof", (0.34, -0.035, 0.70), (0.22, 0.32, 0.06), m["steel"], bevel=0.008)
    add_box("control_window", (0.443, -0.035, 0.52), (0.018, 0.20, 0.13), m["glow_cyan"], bevel=0.003)
    add_box("control_step", (0.34, -0.21, 0.29), (0.20, 0.10, 0.06), m["steel_dark"], bevel=0.005)
    export_glb("mine_shaft.glb")


def build_landmark_heartwood():
    g.clear_scene()
    m = g.palette()
    add_cyl("moss_plinth", (0, 0, 0.045), 0.68, 0.62, 0.09, 9, m["emerald"], bevel=0.012)
    add_cyl("earth_inner", (0, 0, 0.10), 0.40, 0.34, 0.10, 8, m["wood"], bevel=0.008)
    for i in range(7):
        angle = math.tau * i / 7.0
        add_beam(f"buttress_root_{i}", (0, 0, 0.28),
                 (math.cos(angle) * 0.60, math.sin(angle) * 0.60, 0.075),
                 0.070, 0.026, 6, m["wood"], bevel=0.004)
    trunk = [(0, 0, 0.12), (0.045, 0.02, 0.43), (-0.035, 0.035, 0.75),
             (0.035, -0.015, 1.04), (-0.015, 0.02, 1.32)]
    radii = [0.17, 0.15, 0.125, 0.09, 0.055]
    for i in range(len(trunk) - 1):
        add_beam(f"gnarled_trunk_{i}", trunk[i], trunk[i + 1], radii[i], radii[i + 1],
                 7, m["wood"], bevel=0.005)
    branches = [
        ((-0.02, 0.02, 0.94), (-0.39, 0.05, 1.40)),
        ((0.01, 0.01, 1.00), (0.40, -0.04, 1.47)),
        ((0.00, 0.02, 1.08), (0.08, 0.39, 1.45)),
        ((0.00, 0.00, 1.10), (-0.12, -0.38, 1.48)),
    ]
    for i, (a, b) in enumerate(branches):
        add_beam(f"crown_branch_{i}", a, b, 0.055, 0.022, 6, m["wood"], bevel=0.003)
    add_ico("heartwood_core", (0, 0.145, 0.72), 0.145, 1,
            m["glow_emerald"], scale=(0.78, 0.48, 1.65))
    add_ico("heartwood_cyan", (0, 0.185, 0.76), 0.070, 1, m["glow_cyan"],
            scale=(0.65, 0.35, 1.25))
    tiers = [
        (1.38, 0.48, 0.20, 0.30, 0.00, m["emerald"]),
        (1.64, 0.38, 0.15, 0.27, 0.24, m["teal"]),
        (1.85, 0.27, 0.08, 0.28, 0.48, m["emerald"]),
    ]
    for i, (z, r1, r2, h, yaw, mat) in enumerate(tiers):
        add_cyl(f"canopy_tier_{i}", (0, 0, z), r1, r2, h, 7, mat,
                rot=(0, 0, yaw), bevel=0.006)
    for i in range(5):
        angle = math.tau * i / 5.0
        x, y = math.cos(angle) * 0.40, math.sin(angle) * 0.40
        add_ico(f"canopy_lobe_{i}", (x, y, 1.34), 0.15, 1,
                m["teal"] if i % 2 else m["emerald"], scale=(1.0, 0.85, 0.70))
    for i in range(9):
        angle = math.tau * i / 9.0 + 0.2
        radius = 0.40 + 0.06 * (i % 2)
        z = 1.18 - 0.10 * (i % 3)
        add_ico(f"spore_bud_{i}", (math.cos(angle) * radius, math.sin(angle) * radius, z),
                0.030, 1, m["glow_cyan"], scale=(0.8, 0.8, 1.35))
    export_glb("landmark_heartwood.glb")


def build_landmark_geothermal():
    g.clear_scene()
    m = g.palette()
    tiers = [
        (0.09, 0.68, 0.64, 0.18, m["steel_dark"]),
        (0.29, 0.61, 0.55, 0.22, m["concrete_dark"]),
        (0.55, 0.50, 0.43, 0.30, m["steel_dark"]),
        (0.81, 0.39, 0.32, 0.26, m["rust"]),
        (1.025, 0.29, 0.23, 0.13, m["steel_dark"]),
    ]
    for i, (z, r1, r2, h, mat) in enumerate(tiers):
        add_cyl(f"caldera_tier_{i}", (0, 0, z), r1, r2, h, 6, mat,
                rot=(0, 0, i * 0.08), bevel=0.010)
    add_ring("crater_rim", (0, 0, 1.105), 0.245, 0.145, 0.065, 8, m["steel_dark"])
    add_cyl("magma_pool", (0, 0, 1.125), 0.155, 0.155, 0.035, 10, m["glow_fire"], bevel=0.0)
    add_cyl("magma_center", (0, 0, 1.15), 0.090, 0.060, 0.045, 8, m["glow_amber"], bevel=0.0)
    add_ico("eruption_spire", (0, 0, 1.29), 0.12, 1, m["glow_fire"], scale=(0.60, 0.60, 1.35))
    for i in range(3):
        angle = math.tau * i / 3.0 + 0.30
        points = []
        for radius, z in ((0.20, 1.11), (0.30, 0.94), (0.40, 0.70),
                          (0.51, 0.43), (0.65, 0.17)):
            points.append((math.cos(angle) * radius, math.sin(angle) * radius, z))
        add_pipe_path(f"lava_fissure_{i}", points, 0.022, m["glow_fire"], segs=6)
        add_pipe_path(f"lava_hot_{i}", [(x, y, z + 0.012) for x, y, z in points],
                      0.010, m["glow_amber"], segs=6)
    for i in range(7):
        angle = math.tau * i / 7.0 + 0.15
        add_ico(f"volcanic_crag_{i}", (math.cos(angle) * 0.57, math.sin(angle) * 0.57, 0.17),
                0.115, 1, m["steel_dark"] if i % 2 else m["rust"],
                scale=(0.85, 0.85, 1.15 + 0.12 * (i % 2)))
    export_glb("landmark_geothermal.glb")


def build_landmark_monolith():
    g.clear_scene()
    m = g.palette()
    add_box("altar_low", (0, 0, 0.07), (1.20, 1.20, 0.14), m["concrete_dark"], bevel=0.020)
    add_box("altar_mid", (0, 0, 0.19), (1.00, 1.00, 0.16), m["stone"], bevel=0.016)
    add_box("altar_top", (0, 0, 0.32), (0.76, 0.76, 0.12), m["concrete_dark"], bevel=0.012)
    for sx in (-1, 1):
        for sy in (-1, 1):
            add_box(f"gold_inlay_{sx}_{sy}", (sx * 0.425, sy * 0.425, 0.285),
                    (0.15, 0.15, 0.025), m["gold"], bevel=0.004)
            add_box(f"step_inlay_{sx}_{sy}", (sx * 0.34, sy * 0.34, 0.385),
                    (0.10, 0.10, 0.018), m["gold"], bevel=0.003)
    add_cyl("obelisk_lower", (0, 0, 0.88), 0.38, 0.25, 0.92, 4, m["steel_dark"],
            rot=(0, 0, math.pi / 4), bevel=0.008)
    add_cyl("obelisk_base_gold", (0, 0, 0.43), 0.385, 0.365, 0.05, 4, m["gold"],
            rot=(0, 0, math.pi / 4), bevel=0.003)
    add_cyl("obelisk_top_gold", (0, 0, 1.315), 0.255, 0.245, 0.05, 4, m["gold"],
            rot=(0, 0, math.pi / 4), bevel=0.003)
    add_ico("floating_heart", (0, 0, 1.42), 0.125, 1, m["glow_cyan"], scale=(0.72, 0.72, 1.15))
    rings = [
        ((0.85, 0.10, 0.20), 0.39),
        ((1.15, -0.35, 0.65), 0.35),
        ((0.25, 0.65, -0.30), 0.31),
    ]
    for i, (rot, radius) in enumerate(rings):
        add_ring(f"gyro_ring_{i}", (0, 0, 1.42), radius, radius - 0.025, 0.025,
                 32, m["glow_cyan"], rot=rot)
    add_cyl("capstone", (0, 0, 1.72), 0.27, 0.018, 0.56, 4, m["steel_dark"],
            rot=(0, 0, math.pi / 4), bevel=0.006)
    add_cyl("capstone_gold", (0, 0, 1.46), 0.278, 0.260, 0.055, 4, m["gold"],
            rot=(0, 0, math.pi / 4), bevel=0.003)
    add_ico("capstone_radiant_tip", (0, 0, 1.985), 0.020, 1, m["glow_cyan"])
    export_glb("landmark_monolith.glb")


def build_landmark_crystal_ridge():
    g.clear_scene()
    m = g.palette()
    add_cyl("ridge_base", (0, 0, 0.09), 0.68, 0.63, 0.18, 7, m["concrete"], bevel=0.012)
    add_cyl("ridge_dark", (-0.04, 0.02, 0.27), 0.57, 0.49, 0.22, 7, m["steel_dark"], bevel=0.010)
    ledges = [(-0.35, -0.25, 0.23, 0.22), (0.28, -0.30, 0.22, 0.20),
              (0.42, 0.20, 0.26, 0.18), (-0.40, 0.28, 0.22, 0.17)]
    for i, (x, y, z, size) in enumerate(ledges):
        add_ico(f"snow_ledge_{i}", (x, y, z), size, 1, m["hull_white"],
                scale=(1.25, 0.90, 0.24))
    spires = [
        ((-0.35, -0.15, 0.25), (-0.48, -0.20, 1.35), 0.120),
        ((-0.12, 0.05, 0.32), (-0.16, 0.10, 1.95), 0.150),
        ((0.18, -0.12, 0.28), (0.36, -0.20, 1.62), 0.130),
        ((0.38, 0.12, 0.20), (0.53, 0.16, 0.95), 0.110),
        ((0.02, 0.32, 0.22), (-0.05, 0.48, 1.25), 0.100),
        ((-0.38, 0.28, 0.18), (-0.52, 0.40, 0.82), 0.090),
        ((0.28, 0.30, 0.20), (0.40, 0.42, 1.12), 0.095),
    ]
    for i, (a, b, radius) in enumerate(spires):
        start = g.Vector(a)
        end = g.Vector(b)
        direction = end - start
        body_end = start + direction * 0.84
        tip_start = start + direction * 0.78
        add_beam(f"crystal_body_{i}", a, body_end, radius, radius * 0.24, 6,
                 m["teal"], bevel=0.003)
        add_beam(f"crystal_tip_{i}", tip_start, b, radius * 0.30, 0.003, 6, m["glow_cyan"])
        side = direction.normalized().cross(g.Vector((0, 1, 0))).normalized() * radius * 0.65
        facet_a = start + side
        facet_b = body_end + side * 0.40
        add_beam(f"ice_facet_{i}", facet_a, facet_b, radius * 0.16, radius * 0.05,
                 5, m["hull_white"])
        add_cyl(f"ice_root_{i}", (a[0], a[1], a[2] + 0.02), radius * 1.13,
                radius * 0.95, 0.055, 6, m["hull_white"], bevel=0.003)
    export_glb("landmark_crystal_ridge.glb")


def build_landmark_tidal_beacon():
    g.clear_scene()
    m = g.palette()
    add_box("foundation", (0, 0, 0.05), (0.96, 0.58, 0.10), m["concrete"], bevel=0.015)
    for side in (-1, 1):
        for level in range(3):
            add_box(f"sea_stone_pier_{side}_{level}", (side * 0.43, 0, 0.15 + level * 0.16),
                    (0.22, 0.52, 0.16), m["stone"] if level % 2 == 0 else m["concrete"],
                    bevel=0.010)
        add_box(f"copper_pier_band_{side}", (side * 0.43, -0.268, 0.29),
                (0.23, 0.025, 0.055), m["copper"], bevel=0.003)
    radius = 0.43
    arc_len = 2.0 * radius * math.sin(math.pi / 18.0)
    for i in range(9):
        theta = i * math.pi / 8.0
        center = (radius * math.cos(theta), 0, 0.48 + radius * math.sin(theta))
        add_box(f"sea_arch_{i}", center, (arc_len, 0.50, 0.09),
                m["stone"] if i % 2 == 0 else m["concrete"],
                rot=(0, math.pi / 2.0 - theta, 0), bevel=0.006)
    add_cyl("lighthouse_lower", (0, 0, 1.00), 0.25, 0.15, 0.78, 8,
            m["cobalt"], bevel=0.006)
    for i, (z, radius, height, mat) in enumerate((
        (0.67, 0.245, 0.10, m["hull_white"]),
        (0.91, 0.210, 0.075, m["copper"]),
        (1.14, 0.180, 0.09, m["hull_white"]),
        (1.31, 0.155, 0.055, m["copper"]),
    )):
        add_cyl(f"lighthouse_band_{i}", (0, 0, z), radius, radius - 0.008, height,
                8, mat, bevel=0.003)
    spiral = []
    for i in range(37):
        t = i / 36.0
        angle = math.tau * 1.55 * t
        r = 0.25 * (1.0 - t) + 0.15 * t + 0.012
        spiral.append((math.cos(angle) * r, math.sin(angle) * r, 0.64 + 0.73 * t))
    add_pipe_path("maritime_spiral", spiral, 0.020, m["hull_white"], segs=6)
    for side in (-1, 1):
        add_wave_fin(f"wave_fin_{side}", side, m["copper"] if side > 0 else m["stone"])
    add_cyl("lantern_base", (0, 0, 1.40), 0.22, 0.20, 0.08, 10, m["copper"], bevel=0.004)
    add_ring("lantern_ring", (0, 0, 1.49), 0.21, 0.155, 0.15, 12, m["glow_cyan"])
    add_cyl("navigation_core", (0, 0, 1.49), 0.135, 0.135, 0.18, 10, m["glow_cyan"], bevel=0.0)
    for i in range(6):
        angle = math.tau * i / 6.0
        add_beam(f"lantern_mullion_{i}", (math.cos(angle) * 0.19, math.sin(angle) * 0.19, 1.40),
                 (math.cos(angle) * 0.15, math.sin(angle) * 0.15, 1.59),
                 0.012, 0.012, 6, m["copper"])
    add_cyl("lantern_roof", (0, 0, 1.63), 0.20, 0.025, 0.16, 8, m["cobalt"], bevel=0.004)
    add_ico("roof_beacon", (0, 0, 1.72), 0.025, 1, m["glow_cyan"])
    export_glb("landmark_tidal_beacon.glb")


def main():
    print(f"[blender] Generating 7 deep-mining and landmark assets -> {OUT_DIR}")
    build_bot_deep_miner()
    build_mine_shaft()
    build_landmark_heartwood()
    build_landmark_geothermal()
    build_landmark_monolith()
    build_landmark_crystal_ridge()
    build_landmark_tidal_beacon()
    print("[blender] Done! Generated 7 new sculpted .glb assets.")


if __name__ == "__main__":
    main()
