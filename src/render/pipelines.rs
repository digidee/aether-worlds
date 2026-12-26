//! Render pipelines + bind group layouts for the voxel renderer: opaque /
//! water chunk pipelines (scene BGL: uniform@0 + depth shadow map@1), the
//! depth-only shadow pipeline, the instanced entity pipeline, plus the
//! atmospheric rim halo + drifting cloud shell pipelines (shared UV sphere).
//!
//! WGSL puts every binding in group 0, so each layout is a single merged BGL.

use crate::voxel::mesher::MeshVertex;

pub struct ScenePipelines {
    pub voxel: wgpu::RenderPipeline,
    pub water: wgpu::RenderPipeline,
    pub shadow: wgpu::RenderPipeline,
    pub entity: wgpu::RenderPipeline,
    /// uniform@0 + fog discovery atlas@1 + sampler@2 for the shadow pass.
    /// uniform@0 + shadow texture@1 (voxel/water FS).
    pub scene_bg: wgpu::BindGroup,
    /// uniform@0 + inst storage@1 (entity pipeline, per-frame BG built by caller).
    pub inst_bgl: wgpu::BindGroupLayout,
    /// Second scene-uniform buffer with params.w = 1 (water surface pass).
    pub water_uniform_buf: wgpu::Buffer,
    pub water_bg: wgpu::BindGroup,
    // ---- Milestone 4: atmospheric Fresnel rim halo ----
    pub halo: wgpu::RenderPipeline,
    pub halo_bg: wgpu::BindGroup,
    pub halo_uniform_buf: wgpu::Buffer,
    // ---- Milestone 5: drifting translucent cloud layer ----
    pub clouds: wgpu::RenderPipeline,
    pub cloud_bg: wgpu::BindGroup,
    pub cloud_uniform_buf: wgpu::Buffer,
    // Opaque fog backing sphere, drawn before terrain. It has its own uniform
    // buffer/bind group so later halo/cloud writes cannot alter this draw.
    pub fog_shell: wgpu::RenderPipeline,
    pub cutaway_interior: wgpu::RenderPipeline,
    pub fog_shell_bg: wgpu::BindGroup,
    pub fog_shell_uniform_buf: wgpu::Buffer,
    /// Solid inner planet crust sphere (PLANET_R - 0.10) drawn before terrain so
    /// the planet is always a dense solid sphere with zero see-through holes.
    pub planet_backing_bg: wgpu::BindGroup,
    pub planet_backing_uniform_buf: wgpu::Buffer,
    /// uniform@0 + discovery atlas@1 + sampler@2 for the shadow pass.
    pub shadow_bg: wgpu::BindGroup,
    // ---- Phase 1: real 3D galaxy bodies and orbital lines ----
    pub galaxy_planet: wgpu::RenderPipeline,
    pub galaxy_bg: wgpu::BindGroup,
    pub galaxy_global_buf: wgpu::Buffer,
    pub galaxy_bodies_buf: wgpu::Buffer,
    pub orbit_line: wgpu::RenderPipeline,
    pub orbit_bg: wgpu::BindGroup,
    pub orbit_global_buf: wgpu::Buffer,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GalaxyGlobal {
    pub view_proj: glam::Mat4,
    pub cam_pos: [f32; 4],
    pub sun_pos_time: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GalaxyBody {
    pub center_radius: [f32; 4],
    pub params: [f32; 4],
    pub tint: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct OrbitGlobal {
    pub view_proj: glam::Mat4,
}

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<MeshVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 36,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                // aux mask (ocean-shell coastal foam); 0 for terrain/entity cubes.
                format: wgpu::VertexFormat::Float32,
                offset: 40,
                shader_location: 4,
            },
        ],
    }
}

pub fn create(
    device: &wgpu::Device,
    color_format: wgpu::TextureFormat,
    uniform_buf: &wgpu::Buffer,
    shadow_view: &wgpu::TextureView,
    fog_view: &wgpu::TextureView,
    fog_sampler: &wgpu::Sampler,
) -> ScenePipelines {
    let voxel_src = device.create_shader_module(wgpu::include_wgsl!("../shaders/voxel.wgsl"));
    let entity_src = device.create_shader_module(wgpu::include_wgsl!("../shaders/entity.wgsl"));
    let shadow_src = device.create_shader_module(wgpu::include_wgsl!("../shaders/shadow.wgsl"));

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

    let fog_texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let fog_sampler_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    };

    let shadow_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shadow-fog-bgl"),
        entries: &[uniform_entry(0), fog_texture_entry(1), fog_sampler_entry(2)],
    });
    let scene_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scene-bgl"),
        entries: &[
            uniform_entry(0),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            fog_texture_entry(2),
            fog_sampler_entry(3),
        ],
    });
    let inst_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("inst-bgl"),
        entries: &[
            uniform_entry(0),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            fog_texture_entry(2),
            fog_sampler_entry(3),
        ],
    });

    let scene_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene-bg"),
        layout: &scene_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(shadow_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(fog_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(fog_sampler),
            },
        ],
    });

    let frag_targets_opaque = [Some(wgpu::ColorTargetState {
        format: color_format,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let alpha_blend = Some(wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        },
    });
    let frag_targets_water = [Some(wgpu::ColorTargetState {
        format: color_format,
        blend: alpha_blend,
        write_mask: wgpu::ColorWrites::ALL,
    })];

    let depth_fmt = wgpu::TextureFormat::Depth32Float;
    let pipeline_base = |module: &wgpu::ShaderModule,
                         layouts: &[Option<&wgpu::BindGroupLayout>],
                         blend: Option<wgpu::BlendState>,
                         frag: bool| {
        let desc = wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: layouts,
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw, // golden rule
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_fmt,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: frag.then(|| wgpu::FragmentState {
                module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: if blend.is_some() {
                    &frag_targets_water
                } else {
                    &frag_targets_opaque
                },
            }),
            multiview_mask: None,
            cache: None,
        };
        device.create_render_pipeline(&desc)
    };

    // Voxel + entity passes alpha-fade (params.x = voxel_fade).
    let voxel = pipeline_base(&voxel_src, &[Some(&scene_bgl)], alpha_blend, true);
    let water = pipeline_base(&voxel_src, &[Some(&scene_bgl)], alpha_blend, true);
    let shadow = pipeline_base(&shadow_src, &[Some(&shadow_bgl)], None, false);
    let shadow_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("shadow-fog-bg"),
        layout: &shadow_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(fog_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(fog_sampler),
            },
        ],
    });
    let entity = pipeline_base(&entity_src, &[Some(&inst_bgl)], alpha_blend, true);

    // ---- Milestone 2: water surface uniform buffer (params.w = 1) ----
    let water_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("water-uniforms"),
        size: std::mem::size_of::<crate::render::Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let water_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("water-bg"),
        layout: &scene_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: water_uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(shadow_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(fog_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(fog_sampler),
            },
        ],
    });

    let add_blend = Some(wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        },
    });
    // Shared UV-sphere vertex layout (pos + uv) for the halo/cloud shells.
    let globe_vertex_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<crate::render::globe::GlobeVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 12,
                shader_location: 1,
            },
        ],
    };

    // ---- M4: atmospheric Fresnel rim halo (additive shell, no depth write)
    let halo_src = device.create_shader_module(wgpu::include_wgsl!("../shaders/halo.wgsl"));
    let halo_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("halo-bgl"),
        entries: &[uniform_entry(0)],
    });
    let halo_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("halo-uniforms"),
        size: std::mem::size_of::<crate::render::HaloUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let halo_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("halo-bg"),
        layout: &halo_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: halo_uniform_buf.as_entire_binding(),
        }],
    });
    let halo = {
        let desc = wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&halo_bgl)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &halo_src,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(globe_vertex_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                // Back faces only: the Fresnel rim hugs the silhouette
                // instead of veiling the wedge / peel interiors.
                cull_mode: Some(wgpu::Face::Front),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_fmt,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &halo_src,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: add_blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        };
        device.create_render_pipeline(&desc)
    };

    // ---- M5: drifting translucent cloud layer (halo-style uniform layout,
    // alpha-blended front faces, no depth write, hidden via alpha in cutaway)
    let cloud_src = device.create_shader_module(wgpu::include_wgsl!("../shaders/clouds.wgsl"));
    let cloud_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("cloud-bgl"),
        entries: &[uniform_entry(0)],
    });
    let cloud_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cloud-uniforms"),
        size: std::mem::size_of::<crate::render::HaloUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let cloud_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("cloud-bg"),
        layout: &cloud_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: cloud_uniform_buf.as_entire_binding(),
        }],
    });
    let clouds = {
        let desc = wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&cloud_bgl)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &cloud_src,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(globe_vertex_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_fmt,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &cloud_src,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: alpha_blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        };
        device.create_render_pipeline(&desc)
    };

    let fog_shell_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("fog-shell-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let fog_src = device.create_shader_module(wgpu::include_wgsl!("../shaders/fog.wgsl"));
    let fog_shell = {
        let desc = wgpu::RenderPipelineDescriptor {
            label: Some("fog-backing-shell"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("fog-shell-layout"),
                    bind_group_layouts: &[Some(&fog_shell_bgl)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &fog_src,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(globe_vertex_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_fmt,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fog_src,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        };
        device.create_render_pipeline(&desc)
    };
    let cutaway_interior = {
        let desc = wgpu::RenderPipelineDescriptor {
            label: Some("cutaway-interior"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("fog-shell-layout"),
                    bind_group_layouts: &[Some(&fog_shell_bgl)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &fog_src,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(globe_vertex_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Front),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_fmt,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fog_src,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        };
        device.create_render_pipeline(&desc)
    };
    let fog_shell_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fog-shell-uniforms"),
        size: std::mem::size_of::<crate::render::HaloUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let fog_shell_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fog-shell-bg"),
        layout: &fog_shell_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: fog_shell_uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(fog_view),
            },
        ],
    });
    let planet_backing_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("planet-backing-uniforms"),
        size: std::mem::size_of::<crate::render::HaloUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let planet_backing_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("planet-backing-bg"),
        layout: &fog_shell_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: planet_backing_uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(fog_view),
            },
        ],
    });

    // Phase 1: one uniform + one read-only storage binding for all bodies.
    let galaxy_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("galaxy-bgl"),
        entries: &[
            uniform_entry(0),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let galaxy_global_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("galaxy-global"),
        size: std::mem::size_of::<GalaxyGlobal>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let galaxy_bodies_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("galaxy-bodies"),
        size: (32 * std::mem::size_of::<GalaxyBody>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let galaxy_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("galaxy-bg"),
        layout: &galaxy_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: galaxy_global_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: galaxy_bodies_buf.as_entire_binding(),
            },
        ],
    });
    let galaxy_src =
        device.create_shader_module(wgpu::include_wgsl!("../shaders/galaxy_planet.wgsl"));
    let galaxy_planet = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("galaxy-planet"),
        layout: Some(
            &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("galaxy-layout"),
                bind_group_layouts: &[Some(&galaxy_bgl)],
                immediate_size: 0,
            }),
        ),
        vertex: wgpu::VertexState {
            module: &galaxy_src,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(globe_vertex_layout.clone())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_fmt,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &galaxy_src,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &frag_targets_opaque,
        }),
        multiview_mask: None,
        cache: None,
    });

    let orbit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("orbit-bgl"),
        entries: &[uniform_entry(0)],
    });
    let orbit_global_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("orbit-global"),
        size: std::mem::size_of::<OrbitGlobal>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let orbit_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("orbit-bg"),
        layout: &orbit_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: orbit_global_buf.as_entire_binding(),
        }],
    });
    let orbit_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<crate::render::galaxy::OrbitVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 12,
                shader_location: 1,
            },
        ],
    };
    let orbit_src = device.create_shader_module(wgpu::include_wgsl!("../shaders/orbit_line.wgsl"));
    let orbit_line = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("orbit-line"),
        layout: Some(
            &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("orbit-layout"),
                bind_group_layouts: &[Some(&orbit_bgl)],
                immediate_size: 0,
            }),
        ),
        vertex: wgpu::VertexState {
            module: &orbit_src,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(orbit_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_fmt,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &orbit_src,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: alpha_blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    ScenePipelines {
        voxel,
        water,
        shadow,
        entity,
        scene_bg,
        inst_bgl,
        water_uniform_buf,
        water_bg,
        halo,
        halo_bg,
        halo_uniform_buf,
        clouds,
        cloud_bg,
        cloud_uniform_buf,
        fog_shell,
        cutaway_interior,
        fog_shell_bg,
        fog_shell_uniform_buf,
        planet_backing_bg,
        planet_backing_uniform_buf,
        shadow_bg,
        galaxy_planet,
        galaxy_bg,
        galaxy_global_buf,
        galaxy_bodies_buf,
        orbit_line,
        orbit_bg,
        orbit_global_buf,
    }
}
