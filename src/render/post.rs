//! Phase 8 post-processing: procedural cosmic background (starfield +
//! nebula), HDR (Rgba16Float) scene target, bright-pass -> separable blur
//! bloom chain, and ACES filmic tone-mapped composite. The egui HUD draws
//! AFTER the composite on the surface view.
//!
//! Fullscreen-triangle UVs everywhere:
//! `vec2<f32>(p[vi].x * 0.5 + 0.5, 0.5 - p[vi].y * 0.5)` (never flips Y).

use bytemuck::{Pod, Zeroable, cast_slice};
use glam::Mat4;

/// Post uniform mirror (matches bloom/tonemap WGSL `PostUniforms`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct PostUniforms {
    pub params: [f32; 4],
    pub ssao: [f32; 4], // x = strength, y = near plane, z = far plane
}

/// Sky uniform mirror (matches background.wgsl `SkyUniforms`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct SkyUniforms {
    pub inv_view_proj: Mat4,
    pub params: [f32; 4], // x=time, y=night, z=scale_id
    pub sun_dir: [f32; 4], // xyz = live planetary sun direction
}

pub const BLOOM_THRESHOLD: f32 = 1.15; // only genuinely emissive pixels bloom
pub const BLOOM_KNEE: f32 = 0.45;
pub const BLOOM_INTENSITY: f32 = 0.5;
pub const EXPOSURE: f32 = 1.1;

/// ACES filmic fit (Narkowicz) — Rust mirror of tonemap.wgsl `aces`.
#[cfg(test)]
pub fn aces_tonemap(x: f32) -> f32 {
    const A: f32 = 2.51;
    const B: f32 = 0.03;
    const C: f32 = 2.43;
    const D: f32 = 0.59;
    const E: f32 = 0.14;
    ((x * (A * x + B)) / (x * (C * x + D) + E)).clamp(0.0, 1.0)
}

/// Bright-pass weight: smoothstep(threshold, threshold + knee, luminance).
#[cfg(test)]
pub fn bright_weight(lum: f32) -> f32 {
    let k = ((lum - BLOOM_THRESHOLD) / BLOOM_KNEE).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// Fullscreen-triangle UV (WGSL golden rule) — Rust mirror for tests.
#[cfg(test)]
pub fn fulltri_uv(vi: u32) -> [f32; 2] {
    let p = [
        [-1.0, -1.0],
        [3.0, -1.0],
        [-1.0, 3.0],
    ];
    let c = p[vi as usize];
    [c[0] * 0.5 + 0.5, 0.5 - c[1] * 0.5]
}

struct Target {
    view: wgpu::TextureView,
}

fn make_target(device: &wgpu::Device, label: &str, size: [u32; 2]) -> Target {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        dimension: wgpu::TextureDimension::D2,
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    Target { view }
}

pub struct PostFx {
    device: wgpu::Device,
    queue: wgpu::Queue,
    uniform_buf: wgpu::Buffer,
    sky_buf: wgpu::Buffer,
    sampler: wgpu::Sampler,
    sky_pipeline: wgpu::RenderPipeline,
    sky_bg: wgpu::BindGroup,
    bright_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    /// uniform@0 + tex@1 + smp@2 (bright pass, one blur direction).
    bloom_src_bgl: wgpu::BindGroupLayout,
    /// uniform@0 + (hdr tex@1 + smp@2) + (bloom tex@3 + smp@4) + depth@5
    composite_bgl: wgpu::BindGroupLayout,
    hdr: Option<Target>,
    bloom_a: Option<Target>,
    bloom_b: Option<Target>,
    size: [u32; 2],
}

impl PostFx {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        hdr_format: wgpu::TextureFormat,
    ) -> Self {
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post-uniforms"),
            size: std::mem::size_of::<PostUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky-uniforms"),
            size: std::mem::size_of::<SkyUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let uniform_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let smp_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let depth_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        let sky_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky-bgl"),
            entries: &[uniform_entry(0)],
        });
        let composite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite-bgl"),
            entries: &[
                uniform_entry(0),
                tex_entry(1),
                smp_entry(2),
                tex_entry(3),
                smp_entry(4),
                depth_entry(5),
            ],
        });
        let bloom_src_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom-src-bgl"),
            entries: &[uniform_entry(0), tex_entry(1), smp_entry(2)],
        });

        let sky_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky-bg"),
            layout: &sky_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: sky_buf.as_entire_binding(),
            }],
        });

        let sky_src =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/background.wgsl"));
        let bloom_src =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/bloom.wgsl"));
        let tonemap_src =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/tonemap.wgsl"));

        let pipeline = |module: &wgpu::ShaderModule,
                        vert: &str,
                        frag: &str,
                        bgl: &wgpu::BindGroupLayout,
                        fmt: wgpu::TextureFormat,
                        depth_stencil: Option<wgpu::DepthStencilState>| {
            let desc = wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(bgl)],
                    immediate_size: 0,
                })),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vert),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(frag),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: fmt,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            };
            device.create_render_pipeline(&desc)
        };

        // Sky draws into the HDR target: depth LessEqual at z=1, no write.
        let sky_pipeline = pipeline(
            &sky_src,
            "vs_main",
            "fs_main",
            &sky_bgl,
            hdr_format,
            Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
        );
        let bright_pipeline = pipeline(
            &bloom_src,
            "vs_full",
            "fs_bright",
            &bloom_src_bgl,
            hdr_format,
            None,
        );
        let blur_pipeline = pipeline(
            &bloom_src,
            "vs_full",
            "fs_blur",
            &bloom_src_bgl,
            hdr_format,
            None,
        );
        let composite_pipeline = pipeline(
            &tonemap_src,
            "vs_full",
            "fs_composite",
            &composite_bgl,
            surface_format,
            None,
        );

        Self {
            device: device.clone(),
            queue: queue.clone(),
            uniform_buf,
            sky_buf,
            sampler,
            sky_pipeline,
            sky_bg,
            bright_pipeline,
            blur_pipeline,
            composite_pipeline,
            bloom_src_bgl,
            composite_bgl,
            hdr: None,
            bloom_a: None,
            bloom_b: None,
            size: [0; 2],
        }
    }

    /// (Re)create HDR + half-res bloom targets when the size changes.
    pub fn ensure(&mut self, size: [u32; 2]) {
        if self.size == size && self.hdr.is_some() {
            return;
        }
        let half = [(size[0].max(2)) / 2, (size[1].max(2)) / 2];
        self.hdr = Some(make_target(&self.device, "hdr-color", size));
        self.bloom_a = Some(make_target(&self.device, "bloom-a", half));
        self.bloom_b = Some(make_target(&self.device, "bloom-b", half));
        self.size = size;
    }

    pub fn hdr_view(&self) -> &wgpu::TextureView {
        &self.hdr.as_ref().expect("hdr target").view
    }

    pub fn bloom_a_view(&self) -> &wgpu::TextureView {
        &self.bloom_a.as_ref().expect("bloom-a").view
    }

    pub fn bloom_b_view(&self) -> &wgpu::TextureView {
        &self.bloom_b.as_ref().expect("bloom-b").view
    }

    /// Background pass (drawn FIRST inside the main HDR pass).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_sky(
        &self,
        rp: &mut wgpu::RenderPass<'static>,
        inv_view_proj: Mat4,
        time: f32,
        night: f32,
        scale_id: f32,
        sun_dir: glam::Vec3,
        theme_id: f32,
    ) {
        let u = SkyUniforms {
            inv_view_proj,
            params: [time, night, scale_id, theme_id],
            sun_dir: [sun_dir.x, sun_dir.y, sun_dir.z, 0.0],
        };
        self.queue.write_buffer(&self.sky_buf, 0, cast_slice(&[u]));
        rp.set_pipeline(&self.sky_pipeline);
        rp.set_bind_group(0, &self.sky_bg, &[]);
        rp.draw(0..3, 0..1);
    }

    fn write_params(&self, params: [f32; 4], ssao: [f32; 4]) {
        self.queue.write_buffer(
            &self.uniform_buf,
            0,
            cast_slice(&[PostUniforms { params, ssao }]),
        );
    }

    fn src_bind_group(&self, layout: &wgpu::BindGroupLayout, src: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bloom-src-bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Bright-pass: HDR -> current target (bloom_a).
    pub fn draw_bright(&self, rp: &mut wgpu::RenderPass<'static>) {
        let hdr = self.hdr.as_ref().expect("hdr").view.clone();
        let bg = self.src_bind_group(&self.bloom_src_bgl, &hdr);
        self.write_params([0.0, 0.0, BLOOM_THRESHOLD, BLOOM_KNEE], [0.0; 4]);
        rp.set_pipeline(&self.bright_pipeline);
        rp.set_bind_group(0, &bg, &[]);
        rp.draw(0..3, 0..1);
    }

    /// One separable blur direction: `src` -> current target.
    pub fn draw_blur(&self, rp: &mut wgpu::RenderPass<'static>, src: &wgpu::TextureView, dir: [f32; 2]) {
        let bg = self.src_bind_group(&self.bloom_src_bgl, src);
        self.write_params([dir[0], dir[1], 0.0, 0.0], [0.0; 4]);
        rp.set_pipeline(&self.blur_pipeline);
        rp.set_bind_group(0, &bg, &[]);
        rp.draw(0..3, 0..1);
    }

    /// Final composite: depth-aware HDR + bloom_a -> ACES -> surface.
    pub fn draw_composite(
        &self,
        rp: &mut wgpu::RenderPass<'static>,
        depth_view: &wgpu::TextureView,
        ssao_strength: f32,
    ) {
        let hdr = self.hdr.as_ref().expect("hdr").view.clone();
        let bloom = self.bloom_a.as_ref().expect("bloom_a").view.clone();
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite-bg"),
            layout: &self.composite_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&hdr),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&bloom),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
            ],
        });
        self.write_params(
            [
                1.0 / self.size[0].max(1) as f32,
                1.0 / self.size[1].max(1) as f32,
                BLOOM_INTENSITY,
                EXPOSURE,
            ],
            [ssao_strength, 0.5, 18000.0, 0.0],
        );
        rp.set_pipeline(&self.composite_pipeline);
        rp.set_bind_group(0, &bg, &[]);
        rp.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aces_finite_and_bounded() {
        // Exact anchors.
        assert!(aces_tonemap(0.0).abs() < 1e-6);
        assert!(
            (aces_tonemap(16.0) - 1.0).abs() < 0.02,
            "hot input saturates"
        );
        // Monotonic + bounded over the whole HDR range, all finite.
        let mut prev = -1.0f32;
        for i in 0..2000 {
            let x = i as f32 * 0.05;
            let y = aces_tonemap(x);
            assert!(y.is_finite());
            assert!(y >= prev - 1e-6, "non-monotonic at {x}");
            assert!(y <= 1.0);
            prev = y;
        }
    }

    #[test]
    fn bright_pass_thresholds() {
        assert_eq!(bright_weight(0.0), 0.0);
        assert_eq!(bright_weight(BLOOM_THRESHOLD), 0.0);
        assert!(bright_weight(BLOOM_THRESHOLD + BLOOM_KNEE) > 0.999);
        let mid = bright_weight(BLOOM_THRESHOLD + BLOOM_KNEE * 0.5);
        assert!(mid > 0.4 && mid < 0.6, "soft knee midpoint: {mid}");
    }

    #[test]
    fn fullscreen_triangle_uvs_never_flip() {
        // Golden-rule formula: uv = (p.x*0.5+0.5, 0.5 - p.y*0.5).
        assert_eq!(fulltri_uv(0), [0.0, 1.0]); // NDC (-1,-1) bottom-left
        assert_eq!(fulltri_uv(1), [2.0, 1.0]); // NDC ( 3,-1) bottom-right
        assert_eq!(fulltri_uv(2), [0.0, -1.0]); // NDC (-1, 3) top-left
        // uv.y = 1 <=> NDC y = -1 (bottom); uv.y = 0 <=> NDC y = +1 (top):
        // screen-space UVs are y-down, matching winit/egui coordinates.
        assert_eq!(fulltri_uv(0)[1], 1.0);
        assert_eq!(1.0 - 2.0 * fulltri_uv(0)[1], -1.0);
        let top_uv_y = 0.5 - 1.0 * 0.5; // NDC y=+1 (screen top) => uv.y = 0
        assert_eq!(top_uv_y, 0.0);
        assert_eq!(1.0 - 2.0 * top_uv_y, 1.0);
    }
}