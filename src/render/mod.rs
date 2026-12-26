//! Single-planet renderer: ONE 360° voxel world at the origin, ONE seamless
//! continuous zoom.
//! - Shadow pass (2048² ortho, extent scaled to the camera distance — clean
//!   directional shadows covering the visible surface area).
//! - The planet: the TRUE 360° cube-sphere of voxels (96 face chunks,
//!   watertight equiangular mapping, cliff walls, spherical ocean + foam,
//!   oriented mini-voxel resource nodes) + sphere-oriented instanced
//!   buildings/bots/harvest sparks + pulsing 3D ACTION BEACONS. The voxel
//!   mesh IS the planet.
//! - Sky: continuous atmosphere <-> deep-space blend (background.wgsl).
//! - Atmospheric rim halo + drifting cloud shell around the voxel sphere.
//! - HDR bloom (threshold 1.15) + ACES composite + egui overlay + readback.

pub mod camera;
pub mod chunks;
pub mod entities;
pub mod galaxy;
pub mod globe;
pub mod hud;
pub mod models;
pub mod pipelines;
pub mod post;
pub mod voyage;

use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::gpu::Gpu;
use crate::sim::Colony;
use crate::sim::buildings::{BlueprintKind, Building};
use crate::voxel::{PLANET_R, TileCoord, World, surface_pos_for, tile_normal};

use chunks::ChunkCache;
use entities::{CUBE_INDICES, EInst, Spark, build_fx_instances, build_selection_ring, cube_mesh};
use globe::uv_sphere_mesh;
use pipelines::ScenePipelines;
use voyage::{VoyageAct, VoyageState};

/// Scene clock (cloud drift, sky, sparks): colony ticks at 60 Hz sim time.
pub fn scene_time(colony: &Colony) -> f32 {
    colony.tick_count as f32 / 60.0
}

/// Per-frame scene uniforms (matches voxel.wgsl `Global`). The entity/shadow
/// shaders declare prefix-compatible subsets; extra fields sit at the tail.
/// Member order MUST mirror the WGSL structs exactly (offsets are positional).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Uniforms {
    pub view_proj: Mat4,
    pub light_view_proj: Mat4,
    pub sun_dir: [f32; 4],
    pub focus: [f32; 4],
    pub params: [f32; 4], // x=voxel_fade (LOD handoff), y=night, z=time, w=water
    pub curve: [f32; 4],  // x=wrap strength t, yzw=giant-planet centre (galaxy frame)
    pub model_offset: [f32; 4], // xyz = galaxy-frame offset of the voxel world
    pub lights: [[f32; 4]; 16], // xyz pos, w intensity
    pub light_colors: [[f32; 4]; 16], // rgb + alpha
    pub cam_pos: [f32; 4],
    pub era_tint: [f32; 4], // rgb = planetary era light tint (M19 Pass B)
}

/// M19 Pass B: subtle planetary-era light tint. Temperate stays 100%
/// neutral; SolarFlare adds a warm golden boost, BloomRain a lush cool
/// emerald-mist, DeepFrost a crisp pale icy blue — so the planet visibly
/// feels different during each era without breaking HDR brightness.
pub fn era_tint(era: crate::sim::WorldEra) -> [f32; 3] {
    use crate::sim::WorldEra;
    match era {
        WorldEra::Temperate => [1.0, 1.0, 1.0],
        WorldEra::SolarFlare => [1.10, 1.02, 0.88],
        WorldEra::BloomRain => [0.92, 1.04, 0.98],
        WorldEra::DeepFrost => [0.88, 0.96, 1.12],
    }
}

/// M4 atmospheric rim halo uniforms (matches halo.wgsl `HaloUniforms`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct HaloUniforms {
    pub view_proj: Mat4,
    pub center: [f32; 4], // xyz center, w radius
    pub sun_dir: [f32; 4],
    pub params: [f32; 4], // x = alpha, y = night
    pub cam_pos: [f32; 4],
}

/// Dynamic point lights from the colony: ColonyCore, CityHub (warm gold),
/// Smelters, Workshops, AetherRefineries, CrystalStorage, ChargingStations —
/// all standing ON the sphere surface (planet centre = origin).
fn build_lights(colony: &Colony) -> ([[f32; 4]; 16], [[f32; 4]; 16]) {
    let mut lights = [[0.0f32; 4]; 16];
    let mut colors = [[0.0f32; 4]; 16];
    let mut n = 0usize;
    for p in &colony.buildings {
        let (col, inten, lift) = match p.kind {
            Building::ColonyCore => ([0.3, 0.85, 1.0], 1.6, 3.3),
            Building::CityHub => ([1.0, 0.78, 0.35], 1.2, 2.6),
            Building::Smelter => ([1.0, 0.5, 0.15], 1.1, 0.8),
            Building::Workshop => ([1.0, 0.62, 0.18], 0.8, 0.8),
            Building::AetherRefinery | Building::CrystalStorage => ([0.4, 0.9, 1.0], 0.55, 2.0),
            Building::ChargingStation => ([0.15, 1.0, 0.72], 0.9, 1.4),
            _ => continue,
        };
        let h = colony.world.height(p.tile);
        let pos = surface_pos_for(p.tile, h) + tile_normal(p.tile) * lift;
        if n < 16 {
            lights[n] = [pos.x, pos.y, pos.z, inten];
            colors[n] = [col[0], col[1], col[2], 0.0];
            n += 1;
        }
    }
    (lights, colors)
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface_format: wgpu::TextureFormat,
    pub max_texture_side: u32,
    pipes: ScenePipelines,
    uniform_buf: wgpu::Buffer,
    shadow_view: wgpu::TextureView,
    fog_tex: wgpu::Texture,
    fog_uploaded: bool,
    fog_last_enabled: Option<bool>,
    last_height_epoch: u64,
    cached_undiscovered_epoch: Option<u64>,
    cached_has_undiscovered: bool,
    fog_atlas_scratch: Vec<u8>,
    chunk_cache: ChunkCache,
    entity_vbuf: wgpu::Buffer,
    entity_ibuf: wgpu::Buffer,
    inst_buf: wgpu::Buffer,
    inst_bg: wgpu::BindGroup,
    models_bg: Option<wgpu::BindGroup>,
    entity_count: usize,
    model_lib: Option<models::ModelLibrary>,
    model_batches: Vec<(models::ModelId, std::ops::Range<u32>)>,
    // Reusable per-frame scratch storage.
    unified_bodies: Vec<pipelines::GalaxyBody>,
    unified_orbit_vertices: Vec<galaxy::OrbitVertex>,
    packed: Vec<EInst>,
    // UV sphere mesh (shared by the halo shell + cloud shell).
    globe_vbuf: wgpu::Buffer,
    globe_ibuf: wgpu::Buffer,
    globe_icount: u32,
    orbit_vbuf: wgpu::Buffer,
    /// Phase 8: cosmic background + HDR bloom + ACES composite.
    post: post::PostFx,
    pub egui_renderer: egui_wgpu::Renderer,
    pub egui_ctx: egui::Context,
    // ---- Milestone 5 FX: mining sparks + 3D placement ghost ----
    /// Live mining spark particles (voxel-local frame; pruned in render()).
    pub sparks: Vec<Spark>,
    /// M11 pulsing 3D action beacons (assigned by main.rs each frame).
    pub beacons: Vec<crate::sim::actions::ActionBeacon>,
    spark_seq: u64,
    /// M6 brush ghost: glowing 3D voxel footprint under the mouse.
    pub ghost: Option<entities::GhostBox>,
    /// M13 selected building tile: golden pulsing selection ring (assigned
    /// by main.rs each frame from the HUD state).
    pub selection: Option<TileCoord>,
    /// M20 pinned highway start tile: pulsing cyan-gold anchor ring
    /// (assigned by main.rs each frame from the HUD state).
    pub highway_anchor: Option<TileCoord>,
    /// M22 Pass B: live highway hover preview `(tile, kind)` pairs (fed by
    /// the app; rendered as glowing preview frames alongside the anchor).
    pub highway_preview: Vec<(TileCoord, BlueprintKind)>,
    /// M32: 3D logistics flow and charger coverage overlay.
    pub logistics_overlay: bool,
    /// M62: selected galaxy planet target-lock reticle in both galaxy views.
    pub galaxy_selected_planet: Option<usize>,
    /// M49: strain pinned in the Evolution Lab, highlighted on bots and map.
    pub pinned_strain: Option<String>,
    pub last_entities_ms: f32,
    pub last_entity_count: usize,
    pub last_model_count: usize,
}

impl Renderer {
    pub fn new(gpu: &Gpu<'static>, world: &mut World, _size: [u32; 2]) -> Self {
        let device = gpu.device.clone();
        let queue = gpu.queue.clone();
        let surface_format = match &gpu.surface {
            Some(s) => s.get_capabilities(&gpu.adapter).formats[0],
            None => wgpu::TextureFormat::Bgra8Unorm,
        };
        let max_texture_side = gpu.adapter.limits().max_texture_dimension_2d;

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow-map"),
            dimension: wgpu::TextureDimension::D2,
            size: wgpu::Extent3d {
                width: chunks::SHADOW_SIZE,
                height: chunks::SHADOW_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor::default());

        // Six 64x64 cube-face strips in one 384x64 RG8 atlas (48 KiB).
        // .r is fog visibility; .g is the exact voxel surface height.
        let fog_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fog-of-war-atlas"),
            dimension: wgpu::TextureDimension::D2,
            size: wgpu::Extent3d {
                width: 384,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let fog_view = fog_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let fog_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fog-atlas-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let pipes = pipelines::create(
            &device,
            wgpu::TextureFormat::Rgba16Float,
            &uniform_buf,
            &shadow_view,
            &fog_view,
            &fog_sampler,
        );

        let (ev, ei) = cube_mesh();
        let entity_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("entity-vb"),
            contents: cast_slice(&ev),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let entity_ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("entity-ib"),
            contents: cast_slice(&ei),
            usage: wgpu::BufferUsages::INDEX,
        });
        let inst_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("inst"),
            size: (entities::MAX_ENTITIES * std::mem::size_of::<EInst>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let model_lib = models::ModelLibrary::load(&device);
        world.skip_wood_nodes = model_lib.is_some();

        let inst_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("inst-bg-frame"),
            layout: &pipes.inst_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: inst_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&fog_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&fog_sampler),
                },
            ],
        });
        let models_bg = model_lib.as_ref().map(|lib| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("models-bg-frame"),
                layout: &pipes.inst_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: lib.inst_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&fog_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&fog_sampler),
                    },
                ],
            })
        });

        // UV sphere mesh (static; used for the halo + cloud shells).
        let (gv, gi) = uv_sphere_mesh();
        let globe_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("globe-vb"),
            contents: cast_slice(&gv),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let globe_ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("globe-ib"),
            contents: cast_slice(&gi),
            usage: wgpu::BufferUsages::INDEX,
        });

        let chunk_cache = ChunkCache::new(&device);
        // Defer the first upload until render() has Colony.discovered; this
        // avoids ever uploading hidden terrain/node geometry during setup.

        let post = post::PostFx::new(
            &device,
            &queue,
            surface_format,
            wgpu::TextureFormat::Rgba16Float,
        );

        let r = Renderer {
            device: device.clone(),
            queue: queue.clone(),
            surface_format,
            max_texture_side,
            pipes,
            uniform_buf,
            shadow_view,
            fog_tex,
            fog_uploaded: false,
            fog_last_enabled: None,
            last_height_epoch: 0,
            cached_undiscovered_epoch: None,
            cached_has_undiscovered: false,
            fog_atlas_scratch: vec![0u8; 384 * 64 * 2],
            chunk_cache,
            entity_vbuf,
            entity_ibuf,
            inst_buf,
            inst_bg,
            models_bg,
            entity_count: 0,
            model_lib,
            model_batches: Vec::new(),
            unified_bodies: Vec::new(),
            unified_orbit_vertices: Vec::new(),
            packed: Vec::new(),
            globe_vbuf,
            globe_ibuf,
            globe_icount: gi.len() as u32,
            orbit_vbuf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("orbit-lines"),
                size: (32 * 384 * std::mem::size_of::<galaxy::OrbitVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            post,
            egui_renderer: egui_wgpu::Renderer::new(
                &device,
                surface_format,
                egui_wgpu::RendererOptions::default(),
            ),
            egui_ctx: egui::Context::default(),
            sparks: Vec::new(),
            beacons: Vec::new(),
            spark_seq: 0,
            ghost: None,
            selection: None,
            highway_anchor: None,
            highway_preview: Vec::new(),
            logistics_overlay: false,
            galaxy_selected_planet: None,
            pinned_strain: None,
            last_entities_ms: 0.0,
            last_entity_count: 0,
            last_model_count: 0,
        };
        // Dark theme: bright text on dark panels stays readable over any scene.
        r.egui_ctx.set_visuals(egui::Visuals::dark());
        r
    }

    /// Spawn a deterministic burst of harvest sparks at a surface tile
    /// (planet-local coordinates; sparks fly up along the tile normal and
    /// self-prune).
    pub fn spawn_sparks(&mut self, tile: TileCoord, time: f32) {
        let up = tile_normal(tile);
        let h = crate::voxel::surface_pos_for(tile, 0).length();
        let _ = h;
        let base = crate::voxel::surface_pos_for(tile, 1) + up * 0.5;
        for i in 0..10u64 {
            let s = self.spark_seq.wrapping_mul(31) + i;
            let az = entities::spark_rand(s, 1) * std::f32::consts::TAU;
            let el = entities::spark_rand(s, 2);
            let sp = 1.4 + entities::spark_rand(s, 3) * 2.2;
            // Scatter in the tile's tangent plane + lift along the normal.
            let t1 = up.cross(Vec3::X).length().max(1e-3);
            let t2 = up.cross(Vec3::Z).length().max(1e-3);
            let ta = if t1 > 0.01 {
                up.cross(Vec3::X).normalize()
            } else {
                Vec3::X
            };
            let tb = if t2 > 0.01 {
                up.cross(Vec3::Z).normalize()
            } else {
                Vec3::Z
            };
            let vel = (ta * az.cos() + tb * az.sin()) * sp + up * (0.8 + el.abs() * sp);
            self.sparks.push(Spark {
                pos: base,
                vel,
                birth: time,
            });
        }
        self.spark_seq += 1;
        if self.sparks.len() > 240 {
            let excess = self.sparks.len() - 240;
            self.sparks.drain(..excess);
        }
    }

    /// Render the real 3D star system. Kept separate from the voxel scene so
    /// surface simulation/upload work is not performed in Galaxy Mode.
    #[allow(clippy::too_many_arguments)]
    fn render_galaxy(
        &mut self,
        colony: &Colony,
        system: &galaxy::GalaxySystem,
        cam: &galaxy::GalaxyCamera,
        voyage: Option<&VoyageState>,
        color_view: &wgpu::TextureView,
        size: [u32; 2],
        egui_jobs: Option<(
            Vec<egui::epaint::ClippedPrimitive>,
            egui_wgpu::ScreenDescriptor,
        )>,
    ) {
        self.post.ensure(size);
        let aspect = size[0] as f32 / size[1].max(1) as f32;
        let time = scene_time(colony);
        let view_proj = cam.view_proj(aspect);
        let eye = cam.eye();

        self.unified_bodies.clear();
        let bodies = &mut self.unified_bodies;
        bodies.push(pipelines::GalaxyBody {
            center_radius: [0.0, 0.0, 0.0, system.star_radius],
            params: [-1.0, 0.0, 0.0, 0.0],
            tint: [1.0, 0.62, 0.20, 1.0],
        });
        for (idx, planet) in system.planets.iter().take(31).enumerate() {
            let position = system.planet_pos(idx, time);
            let theme = crate::voxel::PlanetTheme::ALL
                .iter()
                .position(|candidate| *candidate == planet.theme)
                .unwrap_or(0) as f32;
            let surveyed_a = if !planet.surveyed {
                0.0
            } else if planet.colonized {
                planet.explored_frac.clamp(0.04, 1.0)
            } else {
                1.0
            };
            let tint = match planet.theme {
                crate::voxel::PlanetTheme::Terran => [0.20, 0.52, 1.0, surveyed_a],
                crate::voxel::PlanetTheme::Archipelago => [0.12, 0.85, 0.78, surveyed_a],
                crate::voxel::PlanetTheme::FrozenAlpine => [0.42, 0.72, 1.0, surveyed_a],
                crate::voxel::PlanetTheme::VolcanicIron => [1.0, 0.24, 0.07, surveyed_a],
                crate::voxel::PlanetTheme::AetherDesert => [0.95, 0.58, 0.20, surveyed_a],
            };
            bodies.push(pipelines::GalaxyBody {
                center_radius: [position.x, position.y, position.z, planet.planet_radius],
                params: [
                    theme,
                    (planet.seed % 10_000) as f32 * 0.01,
                    if planet.colonized
                        || (system.rivals_enabled
                            && matches!(
                                planet.owner,
                                galaxy::Faction::Solaris | galaxy::Faction::Vesper
                            ))
                    {
                        1.0
                    } else {
                        0.0
                    },
                    (cam.selected_planet == Some(idx)) as u8 as f32,
                ],
                tint,
            });
        }
        self.queue.write_buffer(
            &self.pipes.galaxy_global_buf,
            0,
            cast_slice(&[pipelines::GalaxyGlobal {
                view_proj,
                cam_pos: [eye.x, eye.y, eye.z, 1.0],
                sun_pos_time: [0.0, 0.0, 0.0, time],
            }]),
        );
        self.queue
            .write_buffer(&self.pipes.galaxy_bodies_buf, 0, cast_slice(bodies));

        self.unified_orbit_vertices.clear();
        self.unified_orbit_vertices
            .extend(system.build_orbit_lines(time, cam.selected_planet));
        let orbit_vertices = &mut self.unified_orbit_vertices;
        orbit_vertices.truncate(32 * 384);
        let preview_dest = if voyage.is_none()
            && (colony.can_launch_starship() || colony.starship_launched)
        {
            cam.selected_planet.filter(|&i| {
                i != system.current_planet_idx() && !system.planets[i].colonized
            })
        } else {
            None
        };
        orbit_vertices.extend(
            system.build_trade_and_preview_lines(time, preview_dest, colony.dyson_nodes),
        );
        self.queue.write_buffer(
            &self.pipes.orbit_global_buf,
            0,
            cast_slice(&[pipelines::OrbitGlobal { view_proj }]),
        );
        let orbit_bytes = orbit_vertices.len() * std::mem::size_of::<galaxy::OrbitVertex>();
        if orbit_bytes > self.orbit_vbuf.size() as usize {
            self.orbit_vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("orbit-lines"),
                size: (orbit_bytes * 2) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue
            .write_buffer(&self.orbit_vbuf, 0, cast_slice(orbit_vertices));

        let (lights, light_colors) = build_lights(colony);
        self.queue.write_buffer(
            &self.uniform_buf,
            0,
            cast_slice(&[Uniforms {
                view_proj,
                light_view_proj: Mat4::IDENTITY,
                sun_dir: [1.0, 0.0, 0.0, 1.0],
                focus: [0.0; 4],
                params: [1.0, 1.0, time, 0.0],
                curve: [0.0; 4],
                model_offset: [0.0; 4],
                lights,
                light_colors,
                cam_pos: [eye.x, eye.y, eye.z, 1.0],
                era_tint: [1.0; 4],
            }]),
        );

        let (mut trail_instances, mut ship_instances) = voyage
            .filter(|v| v.act() == VoyageAct::Transit)
            .map(entities::build_transit_instances)
            .unwrap_or_default();
        let (empire_cubes, empire_models) =
            entities::build_galaxy_empire_instances(system, time, colony.dyson_nodes);
        trail_instances.extend(empire_cubes);
        trail_instances.extend(entities::build_galaxy_selection_reticle(
            system,
            cam.selected_planet,
            time,
        ));
        trail_instances.truncate(entities::MAX_ENTITIES);
        ship_instances.extend(empire_models);
        ship_instances.truncate(models::MAX_MODEL_INSTANCES);
        if !trail_instances.is_empty() {
            self.queue
                .write_buffer(&self.inst_buf, 0, cast_slice(&trail_instances));
        }
        if let Some(lib) = self.model_lib.as_ref()
            && !ship_instances.is_empty()
        {
            self.packed.clear();
            self.packed.extend(ship_instances.iter().map(|(_, instance)| *instance));
            self.queue
                .write_buffer(&lib.inst_buf, 0, cast_slice(&self.packed));
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("galaxy"),
            });
        let depth_view = self.chunk_cache.ensure_depth(&self.device, size);
        let hdr_view = self.post.hdr_view().clone();
        {
            let mut rp = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("galaxy-main"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.006,
                                g: 0.009,
                                b: 0.026,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.post
                .draw_sky(&mut rp, view_proj.inverse(), time, 1.0, 1.0, Vec3::Y, 0.0);

            if !orbit_vertices.is_empty() {
                rp.set_pipeline(&self.pipes.orbit_line);
                rp.set_bind_group(0, &self.pipes.orbit_bg, &[]);
                rp.set_vertex_buffer(0, self.orbit_vbuf.slice(..));
                rp.draw(0..orbit_vertices.len() as u32, 0..1);
            }

            rp.set_pipeline(&self.pipes.galaxy_planet);
            rp.set_bind_group(0, &self.pipes.galaxy_bg, &[]);
            rp.set_vertex_buffer(0, self.globe_vbuf.slice(..));
            rp.set_index_buffer(self.globe_ibuf.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..self.globe_icount, 0, 0..bodies.len() as u32);

            if !trail_instances.is_empty() {
                rp.set_pipeline(&self.pipes.entity);
                rp.set_bind_group(0, &self.inst_bg, &[]);
                rp.set_vertex_buffer(0, self.entity_vbuf.slice(..));
                rp.set_index_buffer(self.entity_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..CUBE_INDICES, 0, 0..trail_instances.len() as u32);
            }
            if let Some(lib) = self.model_lib.as_ref()
                && !ship_instances.is_empty()
            {
                rp.set_pipeline(&self.pipes.entity);
                rp.set_bind_group(0, self.models_bg.as_ref().expect("model bind group"), &[]);
                rp.set_vertex_buffer(0, lib.vbuf.slice(..));
                rp.set_index_buffer(lib.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                let slice =
                    lib.slices[models::ModelId::StarshipS4 as usize].expect("starship model");
                rp.draw_indexed(
                    slice.first_index..slice.first_index + slice.index_count,
                    0,
                    0..ship_instances.len() as u32,
                );
            }
        }

        // Shared HDR bloom + ACES chain.
        {
            fn post_pass<'e>(
                enc: &'e mut wgpu::CommandEncoder,
                view: &'e wgpu::TextureView,
                label: &'static str,
            ) -> wgpu::RenderPass<'e> {
                enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
            }
            let texel = [1.5 / size[0].max(1) as f32, 1.5 / size[1].max(1) as f32];
            let mut rp = post_pass(
                &mut encoder,
                self.post.bloom_a_view(),
                "galaxy-bloom-bright",
            )
            .forget_lifetime();
            self.post.draw_bright(&mut rp);
            drop(rp);
            let mut rp = post_pass(&mut encoder, self.post.bloom_b_view(), "galaxy-bloom-h")
                .forget_lifetime();
            self.post
                .draw_blur(&mut rp, self.post.bloom_a_view(), [texel[0], 0.0]);
            drop(rp);
            let mut rp = post_pass(&mut encoder, self.post.bloom_a_view(), "galaxy-bloom-v")
                .forget_lifetime();
            self.post
                .draw_blur(&mut rp, self.post.bloom_b_view(), [0.0, texel[1]]);
            drop(rp);
            let mut rp = post_pass(&mut encoder, color_view, "galaxy-aces").forget_lifetime();
            self.post.draw_composite(&mut rp, &depth_view, 0.0);
        }

        let mut extra = Vec::new();
        if let Some((jobs, desc)) = egui_jobs {
            let commands = self.egui_renderer.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &jobs,
                &desc,
            );
            let mut rp = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("galaxy-egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.egui_renderer.render(&mut rp, &jobs, &desc);
            extra = commands;
        }
        self.queue
            .submit(std::iter::once(encoder.finish()).chain(extra));
    }

    /// Draw one frame: the ONE 360° voxel planet at the origin. Shadow pass
    /// -> sky -> voxel terrain + instanced entities + water -> rim halo +
    /// cloud shells -> HDR bloom + ACES -> egui overlay.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        colony: &mut Colony,
        cam: &camera::OrbitCamera,
        _night: f32,
        sun_mode: hud::SunMode,
        fog_enabled: bool,
        color_view: &wgpu::TextureView,
        size: [u32; 2],
        voyage: Option<&VoyageState>,
        galaxy: Option<(&galaxy::GalaxySystem, &galaxy::GalaxyCamera)>,
        unified_system: Option<&galaxy::GalaxySystem>,
        egui_jobs: Option<(
            Vec<egui::epaint::ClippedPrimitive>,
            egui_wgpu::ScreenDescriptor,
        )>,
    ) {
        let transit = voyage.is_some_and(|v| v.act() == VoyageAct::Transit);
        if let Some((system, galaxy_cam)) = galaxy
            && !voyage.is_some_and(|v| matches!(v.act(), VoyageAct::Ascent | VoyageAct::Entry))
        {
            self.render_galaxy(
                colony, system, galaxy_cam, voyage, color_view, size, egui_jobs,
            );
            return;
        }
        self.chunk_cache.sync_known_with_epoch(
            &mut colony.world,
            &colony.discovered,
            colony.fog_epoch,
        );
        self.post.ensure(size);

        let aspect = size[0] as f32 / size[1].max(1) as f32;
        let time = scene_time(colony);
        let (mut sun, mut night, planetary_light) = match sun_mode {
            hud::SunMode::Orbit => {
                let sun = camera::planetary_sun_dir(colony.sim_seconds, Colony::DAY_SECONDS as f32);
                let local_night = camera::smoothstepf(0.18, -0.18, cam.focus_dir.dot(sun));
                (sun, local_night, true)
            }
            hud::SunMode::Day => (cam.sun_dir(), 0.0, false),
            hud::SunMode::Night => (-cam.focus_dir, 1.0, false),
        };
        let viewed_uncharted = unified_system
            .is_some_and(|s| !s.planets[s.viewed_planet_idx].surveyed);
        if !transit
            && (viewed_uncharted || cam.dist >= 200.0)
            && let Some(system) = unified_system
        {
            let anchor = system.planet_pos(system.viewed_planet_idx, time);
            let star_dir = (-anchor).normalize_or(sun);
            let sys_light = if viewed_uncharted {
                1.0
            } else {
                camera::smoothstepf(200.0, 360.0, cam.dist)
            };
            sun = sun.lerp(star_dir, sys_light).normalize_or(star_dir);
            night *= 1.0 - sys_light;
        }
        let eye = cam.eye();
        let space = camera::space_alpha(cam.dist);
        // Altitude shells: cloud + rim halo fade in for low orbit (80..230),
        // then fade back out smoothly at high altitude (260..380) so galaxy
        // zoom handoff has zero cloud/halo pop.
        let high_fade = 1.0 - camera::smoothstepf(260.0, 380.0, cam.dist);
        let cutaway_mode = colony.world.cutaway_mode;
        let cloud_a = if viewed_uncharted || cutaway_mode.is_active() {
            0.0
        } else {
            camera::smoothstepf(80.0, 180.0, cam.dist) * high_fade
        };
        let halo_a = if viewed_uncharted {
            0.0
        } else {
            camera::smoothstepf(120.0, 230.0, cam.dist) * high_fade
        };

        // The voxel world IS the 360° planet (cube_to_sphere around the
        // origin). curve.x selects the cutaway mode; yzw is the slice normal.
        let curve = if cutaway_mode.is_active() {
            let d = cam.focus_dir.normalize_or(Vec3::Y);
            [cutaway_mode.shader_mode(), d.x, d.y, d.z]
        } else {
            [0.0, 0.0, 0.0, 0.0]
        };

        self.unified_bodies.clear();
        self.unified_orbit_vertices.clear();
        let unified_bodies = &mut self.unified_bodies;
        let unified_orbit_vertices = &mut self.unified_orbit_vertices;
        let mut galaxy_sun_pos = [sun.x * 1000.0, sun.y * 1000.0, sun.z * 1000.0, time];
        if !transit
            && (cam.dist >= 90.0 || cam.system_offset.length_squared() > 1.0)
            && let Some(system) = unified_system
        {
            let scale = system.unified_scale();
            let anchor = system.planet_pos(system.viewed_planet_idx, time);
            galaxy_sun_pos = [-anchor.x * scale, -anchor.y * scale, -anchor.z * scale, time];
            unified_bodies.push(pipelines::GalaxyBody {
                center_radius: [
                    -anchor.x * scale,
                    -anchor.y * scale,
                    -anchor.z * scale,
                    system.star_radius * scale,
                ],
                params: [-1.0, 0.0, 0.0, 0.0],
                tint: [1.0, 0.62, 0.20, 1.0],
            });
            for (idx, planet) in system.planets.iter().enumerate() {
                if idx == system.viewed_planet_idx {
                    continue;
                }
                let position = system.unified_planet_pos(idx, time);
                let theme = crate::voxel::PlanetTheme::ALL
                    .iter()
                    .position(|candidate| *candidate == planet.theme)
                    .unwrap_or(0) as f32;
                let surveyed_a = if !planet.surveyed {
                0.0
            } else if planet.colonized {
                planet.explored_frac.clamp(0.04, 1.0)
            } else {
                1.0
            };
                let tint = match planet.theme {
                    crate::voxel::PlanetTheme::Terran => [0.20, 0.52, 1.0, surveyed_a],
                    crate::voxel::PlanetTheme::Archipelago => [0.12, 0.85, 0.78, surveyed_a],
                    crate::voxel::PlanetTheme::FrozenAlpine => [0.42, 0.72, 1.0, surveyed_a],
                    crate::voxel::PlanetTheme::VolcanicIron => [1.0, 0.24, 0.07, surveyed_a],
                    crate::voxel::PlanetTheme::AetherDesert => [0.95, 0.58, 0.20, surveyed_a],
                };
                let body_r = PLANET_R + (crate::voxel::SEA_LEVEL as f32 + 1.0) * crate::voxel::LAYER_H;
                unified_bodies.push(pipelines::GalaxyBody {
                    center_radius: [
                        position.x,
                        position.y,
                        position.z,
                        body_r,
                    ],
                    params: [
                        theme,
                        (planet.seed % 10_000) as f32 * 0.01,
                        if planet.colonized
                            || (system.rivals_enabled
                                && matches!(
                                    planet.owner,
                                    galaxy::Faction::Solaris | galaxy::Faction::Vesper
                                ))
                        {
                            1.0
                        } else {
                            0.0
                        },
                        0.0,
                    ],
                    tint,
                });
            }
            if cam.dist >= 160.0 {
                unified_orbit_vertices.extend(system.build_orbit_lines(time, None));
                unified_orbit_vertices.extend(
                    system.build_trade_and_preview_lines(time, None, colony.dyson_nodes),
                );
                let orbit_alpha = camera::smoothstepf(160.0, 300.0, cam.dist);
                for vertex in unified_orbit_vertices.iter_mut() {
                    let pos = Vec3::from_array(vertex.pos);
                    vertex.pos = ((pos - anchor) * scale).to_array();
                    vertex.color[3] *= orbit_alpha;
                }
                self.queue.write_buffer(
                    &self.pipes.orbit_global_buf,
                    0,
                    cast_slice(&[pipelines::OrbitGlobal {
                        view_proj: cam.view_proj(aspect),
                    }]),
                );
                let orbit_bytes = unified_orbit_vertices.len()
                    * std::mem::size_of::<galaxy::OrbitVertex>();
                if orbit_bytes > self.orbit_vbuf.size() as usize {
                    self.orbit_vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("unified-orbit-lines"),
                        size: (orbit_bytes * 2) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                }
                self.queue
                    .write_buffer(&self.orbit_vbuf, 0, cast_slice(unified_orbit_vertices));
            }
        }

        if !transit
            && matches!(
                cutaway_mode,
                crate::voxel::CutawayMode::Mantle | crate::voxel::CutawayMode::CoreXRay
            )
        {
            let core_r = PLANET_R * 0.36;
            unified_bodies.push(pipelines::GalaxyBody {
                center_radius: [0.0, 0.0, 0.0, core_r],
                params: [-2.0, (colony.seed % 10_000) as f32 * 0.01, 0.0, 0.0],
                tint: [1.0, 0.58, 0.18, 1.0],
            });
        }
        if !unified_bodies.is_empty() {
            self.queue.write_buffer(
                &self.pipes.galaxy_global_buf,
                0,
                cast_slice(&[pipelines::GalaxyGlobal {
                    view_proj: cam.view_proj(aspect),
                    cam_pos: [eye.x, eye.y, eye.z, 1.0],
                    sun_pos_time: galaxy_sun_pos,
                }]),
            );
            self.queue
                .write_buffer(&self.pipes.galaxy_bodies_buf, 0, cast_slice(unified_bodies));
        }

        // ---- Scene uniforms (+ water variant with params.w = 1) ----
        let (lights, light_colors) = build_lights(colony);
        // M19 Pass B: subtle planetary era tint + restrained biome harmony.
        let era = era_tint(colony.era);
        let biome = match colony.world.theme {
            crate::voxel::PlanetTheme::Terran => [1.0, 1.0, 1.0],
            crate::voxel::PlanetTheme::Archipelago => [0.96, 1.03, 1.04],
            crate::voxel::PlanetTheme::FrozenAlpine => [0.92, 0.98, 1.08],
            crate::voxel::PlanetTheme::VolcanicIron => [1.08, 0.94, 0.86],
            crate::voxel::PlanetTheme::AetherDesert => [1.06, 0.98, 0.90],
        };
        let tint = [era[0] * biome[0], era[1] * biome[1], era[2] * biome[2]];
        // Shadow frustum extent scales with the camera distance: clean
        // directional shadows covering the visible surface area.
        let shadow_extent = (cam.dist * 1.8).clamp(110.0, 220.0);
        let light_view_proj = if matches!(sun_mode, hud::SunMode::Day) {
            cam.light_view_proj(shadow_extent)
        } else {
            Mat4::from_cols_array_2d(&cam.light_view_proj_for_sun(shadow_extent, sun))
        };
        let base = Uniforms {
            view_proj: cam.view_proj(aspect),
            light_view_proj,
            sun_dir: [sun.x, sun.y, sun.z, 1.0],
            focus: [
                cam.look_target().x,
                cam.look_target().y,
                cam.look_target().z,
                1.0,
            ],
            params: [1.0, night, time, 0.0],
            curve,
            model_offset: [0.0; 4],
            lights,
            light_colors,
            cam_pos: [eye.x, eye.y, eye.z, 1.0],
            era_tint: [
                tint[0],
                tint[1],
                tint[2],
                if planetary_light { 1.0 } else { 0.0 },
            ],
        };
        let mut water_uniforms = base;
        water_uniforms.params[3] = 1.0;
        self.queue
            .write_buffer(&self.uniform_buf, 0, cast_slice(&[base]));
        self.queue.write_buffer(
            &self.pipes.water_uniform_buf,
            0,
            cast_slice(&[water_uniforms]),
        );

        if self.cached_undiscovered_epoch != Some(colony.fog_epoch) || colony.fog_dirty {
            self.cached_undiscovered_epoch = Some(colony.fog_epoch);
            self.cached_has_undiscovered = colony
                .discovered
                .iter()
                .any(|d| *d < crate::sim::DISCOVERED_KNOWN_THRESHOLD);
        }

        // Upload when discovery, the mist toggle, or terrain height changes.
        // The atlas is a 384x64 row-major RG8 image: x = face * 64 + u, y = v.
        // Unknown tiles keep their fog value at zero; their heights are packed
        // but shader lookups are gated by .r so they cannot affect lighting.
        if !self.fog_uploaded
            || colony.fog_dirty
            || self.fog_last_enabled != Some(fog_enabled)
            || self.last_height_epoch != colony.sculpt_epoch
        {
            let atlas = &mut self.fog_atlas_scratch;
            atlas.fill(0);
            if colony.discovered.len() == 6 * crate::voxel::FACE_TILES {
                let face_n = crate::voxel::FACE_N as usize;
                for face in 0..6usize {
                    for u in 0..face_n {
                        for v in 0..face_n {
                            let src = (face * face_n + u) * face_n + v;
                            let texel = v * 384 + face * face_n + u;
                            let byte = texel * 2;
                            let discovered = colony.discovered[src];
                            atlas[byte] = if discovered >= 128 && !fog_enabled {
                                255
                            } else if discovered >= 128 {
                                discovered
                            } else {
                                0
                            };
                            atlas[byte + 1] = colony.world.heights[src];
                        }
                    }
                }
            }
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.fog_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                atlas,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(384 * 2),
                    rows_per_image: Some(64),
                },
                wgpu::Extent3d {
                    width: 384,
                    height: 64,
                    depth_or_array_layers: 1,
                },
            );
            colony.fog_dirty = false;
            self.fog_uploaded = true;
            self.fog_last_enabled = Some(fog_enabled);
            self.last_height_epoch = colony.sculpt_epoch;
        }

        // ---- Entities (upright on the 360° sphere: Blender .glb + FX cubes) ----
        let t_ent = std::time::Instant::now();
        let use_models = self.model_lib.is_some();
        let (mut insts, mut model_list) = if transit {
            (Vec::new(), Vec::new())
        } else {
            entities::build_scene_instances(colony, Vec3::ZERO, use_models)
        };
        if !transit && cutaway_mode.is_active() {
            entities::push_cutaway_strata_cross_section(
                &mut insts,
                colony,
                cam.focus_dir,
                Vec3::ZERO,
            );
        }
        if let Some(v) = voyage {
            match v.act() {
                VoyageAct::Transit => {
                    let (transit_insts, transit_models) = entities::build_transit_instances(v);
                    insts.extend(transit_insts);
                    model_list.extend(transit_models);
                }
                VoyageAct::Entry => {
                    let (entry_insts, entry_models) = entities::build_entry_instances(colony, v);
                    insts.extend(entry_insts);
                    model_list.extend(entry_models);
                }
                VoyageAct::Ascent => {}
            }
        }
        if !transit
            && (cam.dist >= 90.0 || cam.system_offset.length_squared() > 1.0)
            && let Some(system) = unified_system
        {
            let scale = system.unified_scale();
            let anchor = system.planet_pos(system.viewed_planet_idx, time);
            let unified = Mat4::from_scale(Vec3::splat(scale)) * Mat4::from_translation(-anchor);
            let (empire_cubes, empire_models) =
                entities::build_galaxy_empire_instances(system, time, colony.dyson_nodes);
            insts.extend(empire_cubes.into_iter().map(|mut instance| {
                instance.model = unified * instance.model;
                instance
            }));
            insts.extend(
                entities::build_galaxy_selection_reticle(
                    system,
                    self.galaxy_selected_planet,
                    time,
                )
                .into_iter()
                .map(|mut instance| {
                    instance.model = unified * instance.model;
                    instance
                }),
            );
            model_list.extend(empire_models.into_iter().map(|(id, mut instance)| {
                instance.model = unified * instance.model;
                (id, instance)
            }));
        }
        // Group model instances by ModelId so each asset draws in 1 instanced call.
        self.model_batches.clear();
        if let Some(lib) = self.model_lib.as_ref()
            && !model_list.is_empty()
        {
            model_list.sort_by_key(|(id, _)| *id as usize);
            model_list.truncate(models::MAX_MODEL_INSTANCES);
            self.packed.clear();
            let packed = &mut self.packed;
            packed.reserve(model_list.len());
            let mut cur_id: Option<models::ModelId> = None;
            let mut start = 0u32;
            for (id, inst) in model_list {
                if !lib.has(id) {
                    continue;
                }
                if cur_id != Some(id) {
                    if let Some(prev) = cur_id {
                        let end = packed.len() as u32;
                        if end > start {
                            self.model_batches.push((prev, start..end));
                        }
                    }
                    cur_id = Some(id);
                    start = packed.len() as u32;
                }
                packed.push(inst);
            }
            if let Some(prev) = cur_id {
                let end = packed.len() as u32;
                if end > start {
                    self.model_batches.push((prev, start..end));
                }
            }
            if !packed.is_empty() {
                self.queue
                    .write_buffer(&lib.inst_buf, 0, cast_slice(packed));
            }
        }
        if voyage.is_none() {
            // M13: golden pulsing selection ring around the selected building.
            if let Some(sel) = self.selection {
                insts.extend(build_selection_ring(
                    colony,
                    sel,
                    Vec3::ZERO,
                    colony.tick_count,
                ));
            }
            if let Some(ref pinned) = self.pinned_strain {
                insts.extend(entities::build_pinned_strain_halos(
                    colony, pinned, Vec3::ZERO, time,
                ));
            }
            // M20: pulsing cyan-gold anchor ring on the pinned highway start.
            if let Some(anchor) = self.highway_anchor {
                insts.extend(entities::build_highway_anchor(
                    colony,
                    anchor,
                    Vec3::ZERO,
                    colony.tick_count,
                ));
            }
            // FX: pulsing action beacons, harvest sparks, brush ghost.
            self.sparks
                .retain(|s| time - s.birth <= entities::SPARK_LIFE);
            insts.extend(build_fx_instances(
                colony,
                Vec3::ZERO,
                time,
                &self.sparks,
                self.ghost.as_ref(),
                self.beacons.as_slice(),
                colony.tick_count,
            ));
            if self.logistics_overlay {
                insts.extend(entities::build_logistics_overlay(colony, Vec3::ZERO));
            }
            // M22 Pass B: camera-centered 3D era weather (skipped when zoomed
            // way out to deep space) + live highway hover preview frames.
            insts.extend(entities::build_era_weather(
                colony,
                Vec3::ZERO,
                cam.focus_dir,
                time,
                cam.dist,
            ));
            if !self.highway_preview.is_empty() {
                insts.extend(entities::build_highway_preview(
                    colony,
                    &self.highway_preview,
                    Vec3::ZERO,
                ));
            }
        }
        insts.truncate(entities::MAX_ENTITIES);
        self.entity_count = insts.len();
        if !insts.is_empty() {
            self.queue
                .write_buffer(&self.inst_buf, 0, cast_slice(&insts));
        }
        self.last_entities_ms = t_ent.elapsed().as_secs_f32() * 1000.0;
        self.last_entity_count = self.entity_count;
        self.last_model_count = self.packed.len();

        // ---- Clear color: continuous atmosphere <-> deep-space blend ----
        let lerp_c = |a: wgpu::Color, b: wgpu::Color, t: f32| wgpu::Color {
            r: a.r + (b.r - a.r) * t as f64,
            g: a.g + (b.g - a.g) * t as f64,
            b: a.b + (b.b - a.b) * t as f64,
            a: 1.0,
        };
        // M9 Bug 5: day clear matched to the new rich sky gradient (the sky
        // triangle covers it, but the bloom/ACES chain reads the HDR target).
        let day_sky = wgpu::Color {
            r: 0.18,
            g: 0.42,
            b: 0.80,
            a: 1.0,
        };
        let night_sky = wgpu::Color {
            r: 0.02,
            g: 0.03,
            b: 0.09,
            a: 1.0,
        };
        let deep_space = wgpu::Color {
            r: 0.012,
            g: 0.018,
            b: 0.05,
            a: 1.0,
        };
        let clear = lerp_c(lerp_c(day_sky, night_sky, night), deep_space, space);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });

        // ---- Shadow pass (depth-only, 2048² ortho) ----
        if !transit {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&self.pipes.shadow);
            rp.set_bind_group(0, &self.pipes.shadow_bg, &[]);
            for c in self.chunk_cache.iter() {
                rp.set_vertex_buffer(0, c.vbuf.slice(..));
                rp.set_index_buffer(c.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..c.icount, 0, 0..1);
            }
        }

        // ---- Main pass (into the HDR target; sky first, depth LessEqual) ----
        let depth_view = self.chunk_cache.ensure_depth(&self.device, size);
        let hdr_view = self.post.hdr_view().clone();
        {
            let mut rp = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("main"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hdr_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(clear),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();

            // Continuous sky: atmosphere (close) <-> starfield + nebula (far).
            let theme_id = match colony.world.theme {
                crate::voxel::PlanetTheme::Terran => 0.0,
                crate::voxel::PlanetTheme::Archipelago => 1.0,
                crate::voxel::PlanetTheme::FrozenAlpine => 2.0,
                crate::voxel::PlanetTheme::VolcanicIron => 3.0,
                crate::voxel::PlanetTheme::AetherDesert => 4.0,
            };
            self.post.draw_sky(
                &mut rp,
                cam.view_proj(aspect).inverse(),
                time,
                night,
                space,
                sun,
                theme_id,
            );

            if !unified_orbit_vertices.is_empty() {
                rp.set_pipeline(&self.pipes.orbit_line);
                rp.set_bind_group(0, &self.pipes.orbit_bg, &[]);
                rp.set_vertex_buffer(0, self.orbit_vbuf.slice(..));
                rp.draw(0..unified_orbit_vertices.len() as u32, 0..1);
            }
            if !unified_bodies.is_empty() {
                rp.set_pipeline(&self.pipes.galaxy_planet);
                rp.set_bind_group(0, &self.pipes.galaxy_bg, &[]);
                rp.set_vertex_buffer(0, self.globe_vbuf.slice(..));
                rp.set_index_buffer(self.globe_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..self.globe_icount, 0, 0..unified_bodies.len() as u32);
            }

            // M11: NO smooth focused globe — the watertight voxel cube-sphere
            // IS the planet at every altitude (halo + cloud shells below keep
            // the atmosphere readable from orbit).

            // ---- Atmospheric Fresnel rim halo (golden terminator; altitude-
            // gated so close-up surface views stay clean) ----
            if !transit && halo_a > 0.01 {
                let hu = HaloUniforms {
                    view_proj: cam.view_proj(aspect),
                    center: [0.0, 0.0, 0.0, PLANET_R * 1.06],
                    sun_dir: [sun.x, sun.y, sun.z, 1.0],
                    params: [halo_a, night, 0.0, 0.0],
                    cam_pos: [eye.x, eye.y, eye.z, 1.0],
                };
                self.queue
                    .write_buffer(&self.pipes.halo_uniform_buf, 0, cast_slice(&[hu]));
                rp.set_pipeline(&self.pipes.halo);
                rp.set_bind_group(0, &self.pipes.halo_bg, &[]);
                rp.set_vertex_buffer(0, self.globe_vbuf.slice(..));
                rp.set_index_buffer(self.globe_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..self.globe_icount, 0, 0..1);
            }

            // 1. Solid inner planet backing sphere (PLANET_R - 0.10): seals the
            //    planet interior so stars or far-side geometry can never show
            //    through oblique cliff edges or translucent oceans (skipped in
            //    Cutaway modes so X-Ray/Mantle views open into the Planet Core).
            if !transit && !cutaway_mode.is_active() {
                let fog_theme = if viewed_uncharted { -1.0 } else { theme_id };
                let bu = HaloUniforms {
                    view_proj: cam.view_proj(aspect),
                    center: [0.0, 0.0, 0.0, PLANET_R - 0.10],
                    sun_dir: [sun.x, sun.y, sun.z, 1.0],
                    params: [-1.0, night, time, fog_theme],
                    cam_pos: [eye.x, eye.y, eye.z, 1.0],
                };
                self.queue.write_buffer(
                    &self.pipes.planet_backing_uniform_buf,
                    0,
                    cast_slice(&[bu]),
                );
                rp.set_pipeline(&self.pipes.fog_shell);
                rp.set_bind_group(0, &self.pipes.planet_backing_bg, &[]);
                rp.set_vertex_buffer(0, self.globe_vbuf.slice(..));
                rp.set_index_buffer(self.globe_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..self.globe_icount, 0, 0..1);

                // 2. Sea-level fog-of-war shroud flush with ocean surface (rw)
                //    so discovered continents emerge smoothly from the planet
                //    sphere without a floating slab step or beach clipping.
                if self.cached_has_undiscovered {
                    let fog_r = PLANET_R
                        + (crate::voxel::SEA_LEVEL as f32 - 0.12) * crate::voxel::LAYER_H;
                    let fu = HaloUniforms {
                        view_proj: cam.view_proj(aspect),
                        center: [0.0, 0.0, 0.0, fog_r],
                        sun_dir: [sun.x, sun.y, sun.z, 1.0],
                        params: [1.0, night, time, fog_theme],
                        cam_pos: [eye.x, eye.y, eye.z, 1.0],
                    };
                    self.queue.write_buffer(
                        &self.pipes.fog_shell_uniform_buf,
                        0,
                        cast_slice(&[fu]),
                    );
                    rp.set_bind_group(0, &self.pipes.fog_shell_bg, &[]);
                    rp.draw_indexed(0..self.globe_icount, 0, 0..1);
                }
            } else if !transit
                && matches!(
                    cutaway_mode,
                    crate::voxel::CutawayMode::Crust | crate::voxel::CutawayMode::Mantle
                )
            {
                let iu = HaloUniforms {
                    view_proj: cam.view_proj(aspect),
                    center: [0.0, 0.0, 0.0, PLANET_R - 0.15],
                    sun_dir: [sun.x, sun.y, sun.z, 1.0],
                    params: [-2.0, night, time, theme_id],
                    cam_pos: [eye.x, eye.y, eye.z, 1.0],
                };
                self.queue.write_buffer(
                    &self.pipes.planet_backing_uniform_buf,
                    0,
                    cast_slice(&[iu]),
                );
                rp.set_pipeline(&self.pipes.cutaway_interior);
                rp.set_bind_group(0, &self.pipes.planet_backing_bg, &[]);
                rp.set_vertex_buffer(0, self.globe_vbuf.slice(..));
                rp.set_index_buffer(self.globe_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..self.globe_icount, 0, 0..1);
            }

            // ---- Planet: opaque greedy-meshed voxel cube-sphere ----
            {
                rp.set_pipeline(&self.pipes.voxel);
                rp.set_bind_group(0, &self.pipes.scene_bg, &[]);
                if !transit {
                    for c in self.chunk_cache.iter() {
                        rp.set_vertex_buffer(0, c.vbuf.slice(..));
                        rp.set_index_buffer(c.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        rp.draw_indexed(0..c.icount, 0, 0..1);
                    }
                }
                // Instanced entities (bots + buildings, surface-oriented).
                if self.entity_count > 0 {
                    rp.set_pipeline(&self.pipes.entity);
                    rp.set_bind_group(0, &self.inst_bg, &[]);
                    rp.set_vertex_buffer(0, self.entity_vbuf.slice(..));
                    rp.set_index_buffer(self.entity_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    rp.draw_indexed(0..CUBE_INDICES, 0, 0..self.entity_count as u32);
                }
                // Instanced Blender .glb 3D models (bots, buildings, starship, road/bridge decks).
                if let Some(lib) = self.model_lib.as_ref()
                    && !self.model_batches.is_empty()
                {
                    rp.set_pipeline(&self.pipes.entity);
                    rp.set_bind_group(0, self.models_bg.as_ref().expect("model bind group"), &[]);
                    rp.set_vertex_buffer(0, lib.vbuf.slice(..));
                    rp.set_index_buffer(lib.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    for (id, range) in &self.model_batches {
                        if let Some(slice) = lib.slices[*id as usize] {
                            rp.draw_indexed(
                                slice.first_index..slice.first_index + slice.index_count,
                                0,
                                range.clone(),
                            );
                        }
                    }
                }
                // Translucent water: per-chunk spherical ocean quads (M11:
                // the flat sea-level plane is gone — water wraps the sphere).
                rp.set_pipeline(&self.pipes.water);
                rp.set_bind_group(0, &self.pipes.water_bg, &[]);
                if !transit {
                    for c in self.chunk_cache.iter() {
                        if let (Some(v), Some(i)) = (c.wv.as_ref(), c.wi.as_ref()) {
                            rp.set_vertex_buffer(0, v.slice(..));
                            rp.set_index_buffer(i.slice(..), wgpu::IndexFormat::Uint32);
                            rp.draw_indexed(0..c.wicount, 0, 0..1);
                        }
                    }
                }
            }

            // ---- Drifting cloud shell (altitude-gated; clouds.wgsl fades
            // it in with camera distance) ----
            if !transit && cloud_a > 0.01 {
                let cu = HaloUniforms {
                    view_proj: cam.view_proj(aspect),
                    center: [0.0, 0.0, 0.0, PLANET_R * 1.09],
                    sun_dir: [sun.x, sun.y, sun.z, 1.0],
                    params: [cloud_a * 0.6, night, time, 0.0],
                    cam_pos: [eye.x, eye.y, eye.z, 1.0],
                };
                self.queue
                    .write_buffer(&self.pipes.cloud_uniform_buf, 0, cast_slice(&[cu]));
                rp.set_pipeline(&self.pipes.clouds);
                rp.set_bind_group(0, &self.pipes.cloud_bg, &[]);
                rp.set_vertex_buffer(0, self.globe_vbuf.slice(..));
                rp.set_index_buffer(self.globe_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                rp.draw_indexed(0..self.globe_icount, 0, 0..1);
            }
        }

        // ---- Phase 8 post chain: bright-pass -> separable blur -> ACES ----
        {
            let texel = [1.5 / size[0].max(1) as f32, 1.5 / size[1].max(1) as f32];
            fn post_pass<'e>(
                enc: &'e mut wgpu::CommandEncoder,
                view: &'e wgpu::TextureView,
                label: &'static str,
            ) -> wgpu::RenderPass<'e> {
                enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
            }
            {
                let mut rp = post_pass(&mut encoder, self.post.bloom_a_view(), "bloom-bright")
                    .forget_lifetime();
                self.post.draw_bright(&mut rp);
            }
            {
                let mut rp = post_pass(&mut encoder, self.post.bloom_b_view(), "bloom-blur-h")
                    .forget_lifetime();
                self.post
                    .draw_blur(&mut rp, self.post.bloom_a_view(), [texel[0], 0.0]);
            }
            {
                let mut rp = post_pass(&mut encoder, self.post.bloom_a_view(), "bloom-blur-v")
                    .forget_lifetime();
                self.post
                    .draw_blur(&mut rp, self.post.bloom_b_view(), [0.0, texel[1]]);
            }
            {
                let mut rp =
                    post_pass(&mut encoder, color_view, "aces-composite").forget_lifetime();
                self.post.draw_composite(&mut rp, &depth_view, 0.85);
            }
        }

        // ---- egui overlay ----
        let mut extra: Vec<wgpu::CommandBuffer> = Vec::new();
        if let Some((jobs, desc)) = egui_jobs {
            let cmds = self.egui_renderer.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &jobs,
                &desc,
            );
            {
                let mut rp = encoder
                    .begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("egui"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: color_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    })
                    .forget_lifetime();
                self.egui_renderer.render(&mut rp, &jobs, &desc);
            }
            extra = cmds;
        }

        self.queue
            .submit(std::iter::once(encoder.finish()).chain(extra));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn capture_clean_png(
        &mut self,
        colony: &mut Colony,
        cam: &camera::OrbitCamera,
        sun_mode: hud::SunMode,
        fog_enabled: bool,
        size: [u32; 2],
        voyage: Option<&VoyageState>,
        galaxy: Option<(&galaxy::GalaxySystem, &galaxy::GalaxyCamera)>,
        unified_system: Option<&galaxy::GalaxySystem>,
        out_path: &str,
    ) -> Result<(), String> {
        let [w, h] = [size[0].max(1), size[1].max(1)];
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("photo-mode-color"),
            dimension: wgpu::TextureDimension::D2,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            format: wgpu::TextureFormat::Bgra8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.render(
            colony,
            cam,
            0.0,
            sun_mode,
            fog_enabled,
            &view,
            [w, h],
            voyage,
            galaxy,
            unified_system,
            None,
        );

        let unpadded_bpr = w * 4;
        let padded_bpr = unpadded_bpr.div_ceil(256) * 256;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("photo-mode-staging"),
            size: padded_bpr as u64 * h as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("photo-mode-readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(std::iter::once(encoder.finish()));

        let (sender, receiver) = std::sync::mpsc::channel();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| error.to_string())?;
        receiver
            .recv()
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        let pixels = staging
            .slice(..)
            .get_mapped_range()
            .map_err(|error| error.to_string())?;
        let mut rgba = vec![0u8; unpadded_bpr as usize * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let src = y * padded_bpr as usize + x * 4;
                let dst = (y * w as usize + x) * 4;
                rgba[dst] = pixels[src + 2];
                rgba[dst + 1] = pixels[src + 1];
                rgba[dst + 2] = pixels[src];
                rgba[dst + 3] = 255;
            }
        }
        drop(pixels);
        staging.unmap();

        if let Some(parent) = std::path::Path::new(out_path).parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        image::save_buffer(out_path, &rgba, w, h, image::ColorType::Rgba8)
            .map_err(|error| error.to_string())
    }

    /// Copy the current color target into a COPY_DST staging buffer (headless
    /// readback for --render-test PNGs). Caller submits + maps.
    pub fn readback_copy(
        &mut self,
        color_src: &wgpu::Texture,
        staging: &wgpu::Buffer,
        size: [u32; 2],
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: color_src,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size[0] * 4),
                    rows_per_image: Some(size[1]),
                },
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(std::iter::once(encoder.finish()));
    }
}
