use glam::Vec3;

use crate::gpu;
use crate::render::{self, Renderer};
use crate::render::camera::OrbitCamera;
use crate::sim::{Colony, GodPower};
use crate::sim::actions::{ActionBeacon, FeedKind};
use crate::sim::bot::{Bot, BotKind};
use crate::sim::buildings::{Building, Placed};
use crate::sim::economy::Resource;
use crate::sim::r#terraform::{self, Brush};
use crate::voxel::block::Block;
use crate::voxel::{
    CutawayMode, PlanetTheme, SEA_LEVEL, UndergroundCell, step_tile, tile_normal, BiomeLandmark,
    LandmarkKind,
};

const SEED: u64 = 1337;

// ------------------------------------------------------------------ render-test

/// Headless frame: camera state for one PNG.
struct FrameSpec {
    name: &'static str,
    yaw: f32,
    pitch: f32,
    dist: f32,
    /// True = look at the planet centre (orbit view).
    space: bool,
}

pub fn render_test() {
    let gpu = gpu::Gpu::headless();
    let size: [u32; 2] = [1280, 720];

    let mut colony = Colony::new(SEED);
    // Boot furniture (ColonyCore + WoodStorage) is placed by boot; add a
    // Workshop + roads around the landing plateau.
    let core = colony.core_tile;
    for (du, dv) in [(2i32, 1i32), (-2, -1), (3, 0), (0, 3), (-3, 0), (0, -3)] {
        let t = step_tile(core, du, dv);
        if colony.world.height(t) >= SEA_LEVEL && !colony.world.is_water(t) {
            let _ = colony.try_place(Building::Road, t);
        }
    }
    let workshop = step_tile(core, 1, 2);
    let _ = colony.try_place(Building::Workshop, workshop);
    // Let the colony live: bots harvest, smelters run, tech progresses.
    for _ in 0..300 {
        colony.tick();
    }
    println!(
        "[render-test] colony: mined={} tick={} seed={} json={}",
        colony.mined_total,
        colony.tick_count,
        colony.seed,
        serde_json::to_string(&colony.tech.researched).unwrap_or_default()
    );

    // Sculpt showcase: a flattened factory pad + a stone causeway over the
    // nearest ocean tile (all visible in the wide frames).
    let pad = step_tile(core, 5, -3);
    let ph = colony.world.height(pad);
    r#terraform::flatten(&mut colony, pad, ph, Brush::B3);

    // M30 showcase: a mid-descent delivery and two signature god-power effects.
    colony.stockpile.add(Resource::AetherCell, 12);
    colony.spawn_drop_pod(core, Resource::Planks, 2, "Orbital Test".to_string());
    colony
        .drop_pods
        .last_mut()
        .expect("drop pod")
        .start_tick = colony.tick_count - 12;
    colony
        .cast_god_power(GodPower::MutationPulse, step_tile(core, 1, -1))
        .expect("mutation showcase");
    colony
        .cast_god_power(GodPower::AetherBloom, step_tile(core, -1, 1))
        .expect("bloom showcase");

    // Phase 3 underground mine showcase.
    let shaft = step_tile(core, 2, 0);
    colony.world.remove_node(shaft);
    colony.world.set_height(shaft, colony.world.height(core));
    if !colony
        .buildings
        .iter()
        .any(|p| p.kind == Building::MineShaft && p.tile == shaft)
    {
        colony.buildings.push(Placed {
            kind: Building::MineShaft,
            tile: shaft,
        });
    }
    let mut excavate = |tile, depth, lantern| {
        colony.world.underground.overrides.insert(
            (tile, depth),
            UndergroundCell::Excavated { lantern },
        );
    };
    for (du, dv, lantern) in [
        (0, 0, false),
        (1, 0, true),
        (2, 0, true),
        (0, 1, false),
        (0, -1, false),
    ] {
        excavate(step_tile(shaft, du, dv), 1, lantern);
    }
    for (du, dv, lantern) in [
        (0, 0, false),
        (1, 0, true),
        (-1, 0, false),
        (0, 1, true),
        (1, 1, false),
    ] {
        excavate(step_tile(shaft, du, dv), 2, lantern);
    }
    for (du, dv, lantern) in [(0, 0, false), (1, 0, true), (0, 1, false), (1, 1, false)] {
        excavate(step_tile(shaft, du, dv), 4, lantern);
    }
    for (du, dv, lantern) in [(0, 0, false), (1, 0, false), (0, 1, true)] {
        excavate(step_tile(shaft, du, dv), 6, lantern);
    }
    colony.world.underground.overrides.insert(
        (step_tile(shaft, -1, 0), 6),
        UndergroundCell::Solid(Block::Uranium),
    );
    colony.world.underground.overrides.insert(
        (step_tile(shaft, 0, -1), 6),
        UndergroundCell::Solid(Block::AetherCore),
    );
    let mut miner = Bot::spawn(
        colony.next_bot_id,
        BotKind::DeepMiner,
        step_tile(shaft, 1, 0),
        4,
        1,
        crate::sim::bot::BotGenome::random_starter(SEED, 0),
        0,
    );
    miner.depth = 2;
    miner.prev_depth = 2;
    miner.carrying_deep = Some((crate::sim::economy::DeepMineral::Quartz, 2));
    colony.bots.push(miner);

    let south_shaft = crate::voxel::TileCoord::new(crate::voxel::Face::NegY, 32, 32);
    colony.world.remove_node(south_shaft);
    colony.world.set_height(south_shaft, SEA_LEVEL + 1);
    let east_shaft = crate::voxel::TileCoord::new(crate::voxel::Face::PosX, 32, 32);
    colony.world.remove_node(east_shaft);
    colony.world.set_height(east_shaft, SEA_LEVEL + 1);
    colony.buildings.push(Placed {
        kind: Building::MineShaft,
        tile: south_shaft,
    });
    colony.buildings.push(Placed {
        kind: Building::MineShaft,
        tile: east_shaft,
    });
    colony.core_tunnels.push(crate::sim::buildings::CoreTunnel {
        shaft_a: shaft,
        shaft_b: south_shaft,
        progress: 1.0,
        complete: true,
        yielded_steps: 4,
    });
    colony.core_tunnels.push(crate::sim::buildings::CoreTunnel {
        shaft_a: shaft,
        shaft_b: east_shaft,
        progress: 0.55,
        complete: false,
        yielded_steps: 2,
    });

    let mut renderer = Renderer::new(&gpu, &mut colony.world, size);
    let color = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rt-color"),
        dimension: wgpu::TextureDimension::D2,
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rt-staging"),
        size: (size[0] * size[1] * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    // Proof chain: 6 sequential frames across the ENTIRE continuous zoom
    // range — close surface building -> full 360° voxel planet in orbit,
    // plus a beacon showcase close-up.
    let core_dir = tile_normal(core);
    let galaxy_sys = render::galaxy::GalaxySystem::generate(
        SEED,
        colony.world.theme,
        &colony.conquered_biomes,
    );
    let frames = [
        // 1. dist 36: crisp voxel surface — ColonyCore, roads, bots,
        //    trees, micro-texture & AO.
        FrameSpec {
            name: "zoom_01_close_36",
            yaw: 0.95,
            pitch: 0.66,
            dist: 36.0,
            space: false,
        },
        // 2. dist 90: wide continent curving over the 360° sphere.
        FrameSpec {
            name: "zoom_02_mid_90",
            yaw: 0.75,
            pitch: 0.72,
            dist: 90.0,
            space: false,
        },
        // 3. dist 150: horizon view — the voxel sphere's limb against space.
        FrameSpec {
            name: "zoom_03_horizon_150",
            yaw: 0.542,
            pitch: 0.80,
            dist: 150.0,
            space: false,
        },
        // 4. dist 220: full curved planet — clouds + halo, no artifacts.
        FrameSpec {
            name: "zoom_04_blend_220",
            yaw: 0.62,
            pitch: 0.90,
            dist: 220.0,
            space: false,
        },
        // 5. dist 260 (DIST_MAX): the ENTIRE 360° voxel planet in orbit.
        FrameSpec {
            name: "zoom_05_globe_260",
            yaw: 0.7,
            pitch: 0.95,
            dist: 260.0,
            space: true,
        },
        // 6. Beacon showcase: pulsing action beacons on the surface.
        FrameSpec {
            name: "zoom_06_beacons_40",
            yaw: 0.8,
            pitch: 0.72,
            dist: 40.0,
            space: false,
        },
        // 7. M30 orbital delivery + signature god-power VFX close-up.
        FrameSpec {
            name: "vfx_drop_pod",
            yaw: 0.90,
            pitch: 0.62,
            dist: 38.0,
            space: false,
        },
        // 8. M32 3D logistics flow & charger coverage overlay.
        FrameSpec {
            name: "logistics_overlay",
            yaw: 0.85,
            pitch: 0.72,
            dist: 44.0,
            space: false,
        },
        FrameSpec {
            name: "seamless_zoom_900",
            yaw: 0.75,
            pitch: 0.65,
            dist: 900.0,
            space: true,
        },
        FrameSpec {
            name: "cutaway_mantle_mines",
            yaw: 0.78,
            pitch: 0.68,
            dist: 68.0,
            space: false,
        },
        FrameSpec {
            name: "cutaway_core_xray",
            yaw: 0.45,
            pitch: 0.58,
            dist: 175.0,
            space: true,
        },
        FrameSpec {
            name: "deep_mining_landmarks_closeup",
            yaw: 0.7,
            pitch: 36f32.to_radians(),
            dist: 28.0,
            space: false,
        },
    ];

    std::fs::create_dir_all("screenshots").expect("screenshots dir");
    let mut saved = 0usize;
    for f in frames {
        colony.world.cutaway_mode = match f.name {
            "cutaway_mantle_mines" => CutawayMode::Mantle,
            "cutaway_core_xray" => CutawayMode::CoreXRay,
            _ => CutawayMode::Off,
        };
        colony.world.tunnel_cutaway = matches!(
            f.name,
            "cutaway_mantle_mines" | "cutaway_core_xray"
        );
        // Beacons for the showcase frame (fresh, all colors).
        renderer.beacons = if f.name.contains("beacons") {
            vec![
                ActionBeacon {
                    tile: step_tile(core, 2, 0),
                    kind: FeedKind::Build,
                    born_tick: colony.tick_count,
                },
                ActionBeacon {
                    tile: step_tile(core, -2, 1),
                    kind: FeedKind::Bot,
                    born_tick: colony.tick_count,
                },
                ActionBeacon {
                    tile: step_tile(core, 0, -2),
                    kind: FeedKind::Road,
                    born_tick: colony.tick_count,
                },
                ActionBeacon {
                    tile: step_tile(core, 3, 2),
                    kind: FeedKind::Tech,
                    born_tick: colony.tick_count,
                },
            ]
        } else {
            Vec::new()
        };
        let saved_discovered = if f.name == "cutaway_core_xray" {
            let prev = colony.discovered.clone();
            colony.discovered.fill(255);
            colony.fog_dirty = true;
            colony.world.mark_all_dirty();
            Some(prev)
        } else {
            None
        };
        let saved_showcase = if f.name == "deep_mining_landmarks_closeup" {
            let previous_landmarks = colony.world.landmarks.clone();
            colony.world.landmarks = [
                (-2, -2, LandmarkKind::HeartwoodGrove),
                (0, -2, LandmarkKind::GeothermalVent),
                (2, -2, LandmarkKind::AncientMonolith),
            ]
            .into_iter()
            .map(|(du, dv, kind)| BiomeLandmark {
                tile: step_tile(core, du, dv),
                kind,
            })
            .collect();
            let previous_discovered = colony.discovered.clone();
            colony.discovered.fill(255);
            colony.fog_dirty = true;
            colony.world.mark_all_dirty();
            let previous_depths = colony
                .bots
                .iter_mut()
                .filter(|bot| bot.kind == BotKind::DeepMiner)
                .map(|bot| {
                    let previous = (bot.depth, bot.prev_depth);
                    bot.depth = 0;
                    bot.prev_depth = 0;
                    previous
                })
                .collect::<Vec<_>>();
            Some((previous_landmarks, previous_discovered, previous_depths))
        } else {
            None
        };
        let cam = OrbitCamera {
            focus_dir: if f.name == "cutaway_core_xray" {
                Vec3::new(0.42, 0.74, 0.52).normalize()
            } else if f.space {
                Vec3::Y
            } else {
                core_dir
            },
            yaw: f.yaw,
            pitch: f.pitch,
            dist: f.dist,
            ..Default::default()
        };
        let view = color.create_view(&wgpu::TextureViewDescriptor::default());
        renderer.logistics_overlay = f.name == "logistics_overlay";
        renderer.render(
            &mut colony,
            &cam,
            0.0,
            render::hud::SunMode::Day,
            f.name != "cutaway_core_xray",
            &view,
            size,
            None,
            None,
            (f.name == "seamless_zoom_900").then_some(&galaxy_sys),
            None,
        );
        if let Some(prev) = saved_discovered {
            colony.discovered = prev;
            colony.fog_dirty = true;
            colony.world.mark_all_dirty();
        }
        if let Some((landmarks, discovered, depths)) = saved_showcase {
            colony.world.landmarks = landmarks;
            colony.discovered = discovered;
            colony.fog_dirty = true;
            colony.world.mark_all_dirty();
            for (bot, (depth, prev_depth)) in colony
                .bots
                .iter_mut()
                .filter(|bot| bot.kind == BotKind::DeepMiner)
                .zip(depths)
            {
                bot.depth = depth;
                bot.prev_depth = prev_depth;
            }
        }
        renderer.logistics_overlay = false;
        renderer.readback_copy(&color, &staging, size);

        // Map + stats + PNG.
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll");
        let pixels: Vec<u8> = staging
            .slice(..)
            .get_mapped_range()
            .expect("mapped")
            .to_vec();
        staging.unmap();

        // BGRA -> RGBA + luminance stats.
        let mut rgba = vec![0u8; pixels.len()];
        let mut sum = 0f64;
        let mut sumsq = 0f64;
        for i in (0..pixels.len()).step_by(4) {
            rgba[i] = pixels[i + 2];
            rgba[i + 1] = pixels[i + 1];
            rgba[i + 2] = pixels[i];
            rgba[i + 3] = 255;
            let l = (0.2126 * rgba[i] as f64
                + 0.7152 * rgba[i + 1] as f64
                + 0.0722 * rgba[i + 2] as f64)
                / 255.0;
            sum += l;
            sumsq += l * l;
        }
        let n = (pixels.len() / 4) as f64;
        let mean = sum / n;
        let std = (sumsq / n - mean * mean).max(0.0).sqrt();
        println!("[render-test] {}: mean={mean:.3} std={std:.3}", f.name);
        assert!(mean > 0.01, "{}: black frame (mean {mean})", f.name);
        let min_std = if f.name == "vfx_drop_pod" { 0.02 } else { 0.025 };
        assert!(std > min_std, "{}: flat frame (std {std})", f.name);
        image::save_buffer(
            format!("screenshots/{}.png", f.name),
            &rgba,
            size[0],
            size[1],
            image::ExtendedColorType::Rgba8,
        )
        .expect("save png");
        saved += 1;
    }
    colony.world.cutaway_mode = CutawayMode::Off;
    colony.world.tunnel_cutaway = false;

    let time = render::scene_time(&colony);
    let current_theme = colony.world.theme;
    let empire_biomes = colony.conquered_biomes.clone();
    let mut save_galaxy_frame = |name: &'static str,
                                galaxy_sys: &render::galaxy::GalaxySystem,
                                galaxy_cam: &render::galaxy::GalaxyCamera,
                                voyage: Option<&render::voyage::VoyageState>,
                                dyson_nodes: u32,
                            | {
        colony.dyson_nodes = dyson_nodes;
        if dyson_nodes > 0 {
            colony.starship_stage = 4;
            colony.starship_launched = true;
        }
        let view = color.create_view(&wgpu::TextureViewDescriptor::default());
        renderer.render(
            &mut colony,
            &OrbitCamera::default(),
            0.0,
            render::hud::SunMode::Day,
            true,
            &view,
            size,
            voyage,
            Some((galaxy_sys, galaxy_cam)),
            None,
            None,
        );
        renderer.readback_copy(&color, &staging, size);
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll");
        let pixels: Vec<u8> = staging
            .slice(..)
            .get_mapped_range()
            .expect("mapped")
            .to_vec();
        staging.unmap();

        let mut rgba = vec![0u8; pixels.len()];
        let mut sum = 0f64;
        let mut sumsq = 0f64;
        for i in (0..pixels.len()).step_by(4) {
            rgba[i] = pixels[i + 2];
            rgba[i + 1] = pixels[i + 1];
            rgba[i + 2] = pixels[i];
            rgba[i + 3] = 255;
            let l = (0.2126 * rgba[i] as f64
                + 0.7152 * rgba[i + 1] as f64
                + 0.0722 * rgba[i + 2] as f64)
                / 255.0;
            sum += l;
            sumsq += l * l;
        }
        let n = (pixels.len() / 4) as f64;
        let mean = sum / n;
        let std = (sumsq / n - mean * mean).max(0.0).sqrt();
        println!("[render-test] {name}: mean={mean:.3} std={std:.3}");
        assert!(mean > 0.01, "{name}: black frame (mean {mean})");
        assert!(std > 0.02, "{name}: flat frame (std {std})");
        image::save_buffer(
            format!("screenshots/{name}.png"),
            &rgba,
            size[0],
            size[1],
            image::ExtendedColorType::Rgba8,
        )
        .expect("save png");
        saved += 1;
    };

    let galaxy_cam = render::galaxy::GalaxyCamera {
        yaw: 0.65,
        pitch: 0.72,
        dist: 440.0,
        selected_planet: Some(1),
        ..Default::default()
    };
    save_galaxy_frame("galaxy_view", &galaxy_sys, &galaxy_cam, None, 0);

    let dest = &galaxy_sys.planets[1];
    let mut transit_voyage = render::voyage::VoyageState::new_in_galaxy(
        current_theme,
        dest.theme,
        dest.seed,
        1,
        galaxy_sys.planet_pos(0, time),
        galaxy_sys.planet_pos(1, time),
        dest.name.clone(),
        Some(1),
    );
    transit_voyage.elapsed = 4.25;
    let (ship_pos, _) = transit_voyage.transit_pos(transit_voyage.act_progress());
    let midpoint = (transit_voyage.depart_pos + transit_voyage.dest_pos) * 0.5;
    let transit_cam = render::galaxy::GalaxyCamera {
        focus: ship_pos.lerp(midpoint, 0.35),
        yaw: 0.65 + transit_voyage.elapsed * 0.08,
        pitch: 0.42,
        dist: 210.0,
        ..Default::default()
    };
    save_galaxy_frame(
        "voyage_transit",
        &galaxy_sys,
        &transit_cam,
        Some(&transit_voyage),
        0,
    );

    let mut empire_sys = render::galaxy::GalaxySystem::generate(
        SEED,
        current_theme,
        &empire_biomes,
    );
    empire_sys.mark_colonized_and_switch(1);
    empire_sys.mark_colonized_and_switch(2);
    let empire_cam = render::galaxy::GalaxyCamera {
        yaw: 0.72,
        pitch: 0.62,
        dist: 380.0,
        selected_planet: Some(3),
        ..Default::default()
    };
    save_galaxy_frame("galaxy_empire", &empire_sys, &empire_cam, None, 14);

    let mut save_biome_frame = |name: &'static str,
                                seed: u64,
                                theme: PlanetTheme,
                                dist: f32,
                                pitch: f32,
                                sun_mode: render::hud::SunMode| {
        let mut biome_colony = Colony::new_themed(seed, theme);
        for _ in 0..120 {
            biome_colony.tick();
        }
        // A fresh renderer guarantees that no chunks, fog, or model batches
        // from the Terran/galaxy proof frames leak into this biome.
        let mut biome_renderer = Renderer::new(&gpu, &mut biome_colony.world, size);
        let cam = OrbitCamera {
            focus_dir: tile_normal(biome_colony.core_tile),
            yaw: 0.85,
            pitch,
            dist,
            ..Default::default()
        };
        let view = color.create_view(&wgpu::TextureViewDescriptor::default());
        biome_renderer.render(
            &mut biome_colony,
            &cam,
            0.0,
            sun_mode,
            true,
            &view,
            size,
            None,
            None,
            None,
            None,
        );
        biome_renderer.readback_copy(&color, &staging, size);
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll");
        let pixels: Vec<u8> = staging
            .slice(..)
            .get_mapped_range()
            .expect("mapped")
            .to_vec();
        staging.unmap();
        let mut rgba = vec![0u8; pixels.len()];
        let mut sum = 0f64;
        let mut sumsq = 0f64;
        for i in (0..pixels.len()).step_by(4) {
            rgba[i] = pixels[i + 2];
            rgba[i + 1] = pixels[i + 1];
            rgba[i + 2] = pixels[i];
            rgba[i + 3] = 255;
            let l = (0.2126 * rgba[i] as f64
                + 0.7152 * rgba[i + 1] as f64
                + 0.0722 * rgba[i + 2] as f64)
                / 255.0;
            sum += l;
            sumsq += l * l;
        }
        let n = (pixels.len() / 4) as f64;
        let mean = sum / n;
        let std = (sumsq / n - mean * mean).max(0.0).sqrt();
        println!("[render-test] {name}: mean={mean:.3} std={std:.3}");
        assert!(mean > 0.01, "{name}: black frame (mean {mean})");
        assert!(std > 0.02, "{name}: flat frame (std {std})");
        image::save_buffer(
            format!("screenshots/{name}.png"),
            &rgba,
            size[0],
            size[1],
            image::ExtendedColorType::Rgba8,
        )
        .expect("save png");
        saved += 1;
    };
    save_biome_frame(
        "biome_volcanic",
        303,
        PlanetTheme::VolcanicIron,
        42.0,
        0.66,
        render::hud::SunMode::Day,
    );
    save_biome_frame(
        "biome_alpine_aurora",
        202,
        PlanetTheme::FrozenAlpine,
        44.0,
        26f32.to_radians(),
        render::hud::SunMode::Night,
    );

    println!("[render-test] OK: {saved} PNGs in ./screenshots/");
    assert_eq!(saved, 17);
}
