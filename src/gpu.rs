//! GPU bootstrap: enumerate adapters, explicitly pick the RTX 5070 Ti (primary),
//! fall back to best-scored discrete GPU, and create the logical device.
//! Supports headless (no surface) for `--render-test`.
//!
//! wgpu 30 API notes: `Instance::new(desc)` by value, `enumerate_adapters(Backends)`
//! is async, `DeviceDescriptor` uses `required_features`/`required_limits`,
//! `Surface<'window>` (owned via `Window: Clone` => `'static`).

use wgpu::{
    Adapter, AdapterInfo, Backends, Device, DeviceDescriptor, DeviceType, Features, Instance,
    InstanceDescriptor, Queue, Surface, Trace,
};

/// Score an adapter so the RTX 5070 Ti is always chosen over the secondary 3080.
pub fn adapter_score(info: &AdapterInfo) -> i64 {
    let name = info.name.to_ascii_lowercase();
    let mut score = match info.device_type {
        DeviceType::DiscreteGpu => 1_000,
        DeviceType::IntegratedGpu => 300,
        DeviceType::Cpu => 50,
        DeviceType::VirtualGpu | DeviceType::Other => 10,
    };
    // Explicitly prefer the 5070 Ti, then any 50-series RTX, then NVIDIA at all.
    if name.contains("5070") {
        score += 5_000;
    } else if name.contains("rtx") && name.contains("50") {
        score += 4_000;
    }
    if name.contains("3080") {
        score += 500; // secondary GPU, known-good fallback
    }
    if name.contains("nvidia") || name.contains("rtx") || name.contains("geforce") {
        score += 1_000;
    }
    score += info.vendor as i64; // vendor id nudge (NVIDIA = 0x10DE)
    score
}

/// Pick the highest-scored adapter. Deterministic for identical hardware sets.
pub fn pick_adapter(instance: &Instance) -> Adapter {
    let adapters = pollster::block_on(instance.enumerate_adapters(Backends::VULKAN));
    assert!(!adapters.is_empty(), "no Vulkan adapters found");
    let mut best: Option<(i64, &Adapter, AdapterInfo)> = None;
    for a in &adapters {
        let info = a.get_info();
        let s = adapter_score(&info);
        if best.as_ref().is_none_or(|(bs, _, _)| s > *bs) {
            best = Some((s, a, info));
        }
    }
    let (score, chosen, info) = best.expect("non-empty adapters");
    eprintln!(
        "[gpu] selected '{}' (vendor {:04x}:{:04x}, {:?}, score {}, driver {})",
        info.name, info.vendor, info.device, info.device_type, score, info.driver
    );
    chosen.clone()
}

/// Everything needed to draw with Vulkan.
pub struct Gpu<'window> {
    #[allow(dead_code)] // kept for future compute/queue-family queries
    pub instance: Instance,
    pub adapter: Adapter,
    pub adapter_info: AdapterInfo,
    pub device: Device,
    pub queue: Queue,
    pub surface: Option<Surface<'window>>,
}

fn instance() -> Instance {
    Instance::new(InstanceDescriptor::new_without_display_handle())
}

fn request(
    inst: Instance,
    adapter: Adapter,
    surface: Option<Surface<'static>>,
) -> Gpu<'static> {
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(
        adapter.request_device(&DeviceDescriptor {
            label: Some("aether-worlds-device"),
            required_features: Features::default(),
            required_limits: adapter.limits().clone(),
            experimental_features: Default::default(),
            memory_hints: Default::default(),
            trace: Trace::default(),
        }),
    )
    .expect("failed to request device");

    eprintln!(
        "[gpu] device ready: {} | surface={} | max_texture_2d={}",
        info.name,
        surface.is_some(),
        adapter.limits().max_texture_dimension_2d
    );
    Gpu {
        instance: inst,
        adapter,
        adapter_info: info,
        device,
        queue,
        surface,
    }
}

impl<'window> Gpu<'window> {
    /// Headless context (`--render-test`): no window, no surface.
    pub fn headless() -> Gpu<'static> {
        let inst = instance();
        let adapter = pick_adapter(&inst);
        request(inst, adapter, None)
    }

    /// Windowed context. winit `Window` is Clone (Arc-backed), so the surface
    /// can be `'static` and outlive the borrow used to create it.
    pub fn windowed(
        event_loop: &winit::event_loop::ActiveEventLoop,
        window: &winit::window::Window,
    ) -> Gpu<'static> {
        let inst = Instance::new(InstanceDescriptor::new_with_display_handle(Box::new(
            event_loop.owned_display_handle(),
        )));
        // RawHandle target carries no lifetime => Surface<'static>.
        let target =
            unsafe { wgpu::SurfaceTargetUnsafe::from_window(window) }.expect("window handles");
        let surface = unsafe { inst.create_surface_unsafe(target) }.expect("create surface");
        let adapter = pick_adapter(&inst);
        let caps = surface.get_capabilities(&adapter);
        eprintln!(
            "[gpu] surface formats={} present_modes={:?}",
            caps.formats.len(),
            caps.present_modes
        );
        request(inst, adapter, Some(surface))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, dtype: DeviceType) -> AdapterInfo {
        let mut i = AdapterInfo::new(dtype, wgpu::Backend::Vulkan);
        i.name = name.to_string();
        i.vendor = 0x10DE;
        i
    }

    #[test]
    fn prefers_5070ti_over_3080() {
        let main = info("NVIDIA GeForce RTX 5070 Ti", DeviceType::DiscreteGpu);
        let second = info("NVIDIA GeForce RTX 3080", DeviceType::DiscreteGpu);
        assert!(adapter_score(&main) > adapter_score(&second));
    }

    #[test]
    fn discrete_beats_integrated() {
        let disc = info("NVIDIA GeForce RTX 3080", DeviceType::DiscreteGpu);
        let igpu = info("Intel UHD Graphics", DeviceType::IntegratedGpu);
        assert!(adapter_score(&disc) > adapter_score(&igpu));
    }
}