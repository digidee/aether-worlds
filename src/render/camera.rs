//! M11 smooth 360° SPHERICAL camera over the cube-sphere voxel planet:
//! - `focus_dir`: unit sphere direction (default +Y = Colony Core) that WASD/
//!   arrows glide ALONG the surface (proportional to `dist`) — travel over
//!   the poles and all the way around with zero gimbal lock; the local
//!   orthonormal tangent basis (`up = focus_dir`, `north`, `east`) is
//!   maintained by parallel transport.
//! - RMB drag / Q-E orbit `yaw`/`pitch` around the local up.
//! - Scroll: continuous logarithmic zoom `dist ∈ [16, 260]`: 16 = close
//!   surface building → 160+ = full 360° voxel sphere in orbit.
//! - Home / H: smooth slerp of `focus_dir` back to the Colony Core + dist 36.
//!
//! The planet centre is ALWAYS `Vec3::ZERO` (single-planet focus).

use glam::{Mat4, Vec3};
use glam::camera::rh::view::look_at_mat4;
use glam::camera::rh::proj::directx;

use crate::voxel::{LAYER_H, PLANET_R};

/// Pitch clamps (radians): 22°..80° — comfortable RTS surface angle.
pub const PITCH_MIN: f32 = 22f32.to_radians();
pub const PITCH_MAX: f32 = 80f32.to_radians();
/// Zoom clamps: close surface building .. full 360° planet in orbit.
pub const DIST_MIN: f32 = 16.0;
pub const DIST_MAX: f32 = 2400.0;
/// Far plane: unified surface-to-star-system zoom.
pub const FAR_PLANE: f32 = 18000.0;
/// Camera look-target focus blend: surface point (RTS pan) -> planet centre
/// (full 360° planetary orbit). Local ground glide below 140; orbital above
/// 240 (fully blended by DIST_MAX = 260).
pub const FOCUS_BLEND_LO: f32 = 140.0;
pub const FOCUS_BLEND_HI: f32 = 240.0;
/// Above this altitude deep space fades in.
pub const SPACE_BLEND_LO: f32 = 80.0;
pub const SPACE_BLEND_HI: f32 = 140.0;
/// Camera presets (HUD altitude glide / headless frames).
/// 36 = close surface building, 160 = full 360° voxel sphere in orbit.
pub const PRESET_SURFACE: f32 = 36.0;
pub const PRESET_GLOBE: f32 = 160.0;
pub const PRESET_GALAXY: f32 = 1350.0;
pub const GALAXY_ALTITUDE: f32 = 340.0;

/// Mean surface radius the camera glides over (plateau height ≈ 7).
pub const GLIDE_R: f32 = PLANET_R + 7.0 * LAYER_H;

/// GLSL-style smoothstep between two edges.
pub fn smoothstepf(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Direction toward the planetary sun in the cube-sphere's local frame.
///
/// `sim_seconds` and `day_seconds` use the simulation clock (game seconds).
/// At the normal 720x simulation rate one 86,400-second day is 120 real
/// seconds. The inclined circular orbit gives every point on the globe a
/// sunrise, golden terminator, night, and sunrise instead of a fixed sun.
pub fn planetary_sun_dir(sim_seconds: f64, day_seconds: f32) -> Vec3 {
    let phase = ((sim_seconds as f32 / day_seconds.max(1.0)) * std::f32::consts::TAU) + 0.55;
    // 0.41 radians is approximately the 23.5-degree axial tilt. The small
    // northern bias keeps the initial +Y landing plateau in morning light.
    let tilt = 0.41f32;
    let x = phase.cos();
    let y = phase.sin() * tilt.cos() + 0.18;
    let z = phase.sin() * tilt.sin();
    Vec3::new(x, y, z).normalize()
}

/// 0 = orbit the surface focus point (RTS glide), 1 = orbit the planet centre.
pub fn focus_blend(dist: f32) -> f32 {
    smoothstepf(FOCUS_BLEND_LO, FOCUS_BLEND_HI, dist)
}

/// 0 = pure surface atmosphere, 1 = pure deep space. Smoothstep blend.
pub fn space_alpha(dist: f32) -> f32 {
    smoothstepf(SPACE_BLEND_LO, SPACE_BLEND_HI, dist)
}

#[derive(Clone, Debug)]
pub struct OrbitCamera {
    /// Unit sphere direction of the surface focus (default +Y = Core).
    pub focus_dir: Vec3,
    /// Parallel-transported tangent basis at `focus_dir` (orthonormal).
    pub north: Vec3,
    pub east: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub zoom_vel: f32,
    pub shake_amp: f32,
    pub shake_time: f32,
    /// Animated zoom target (HUD presets). None = free wheel.
    pub zoom_target: Option<f32>,
    /// Animated focus target: smooth slerp of `focus_dir` toward this unit
    /// direction ("Fly To" beacon / Home / feed click). None = anchored.
    pub focus_target: Option<Vec3>,
    /// Unified star-system focus offset in the voxel planet's world frame.
    pub system_offset: Vec3,
    pub system_offset_target: Option<Vec3>,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        // Colony Core (+Y pole), comfortable RTS diorama angle.
        let focus_dir = Vec3::Y;
        let east = Vec3::X;
        let north = focus_dir.cross(east).normalize(); // Ŷ×X̂ = -Ẑ
        Self {
            focus_dir,
            north,
            east,
            yaw: std::f32::consts::FRAC_PI_4,
            pitch: 50f32.to_radians(),
            dist: PRESET_SURFACE,
            zoom_vel: 0.0,
            shake_amp: 0.0,
            shake_time: 0.0,
            zoom_target: None,
            focus_target: None,
            system_offset: Vec3::ZERO,
            system_offset_target: None,
        }
    }
}

impl OrbitCamera {
    /// Re-orthogonalize `(focus_dir, north, east)` into a right-handed unit
    /// basis so parallel transport or direct `focus_dir` updates never drift
    /// or produce NaN frames.
    pub fn reorthonormalize(&mut self) {
        self.focus_dir = if self.focus_dir.is_finite() && self.focus_dir.length_squared() > 1e-8 {
            self.focus_dir.normalize()
        } else {
            Vec3::Y
        };
        let mut east = self.east - self.focus_dir * self.east.dot(self.focus_dir);
        if !east.is_finite() || east.length_squared() < 1e-6 {
            let fallback = if self.focus_dir.y.abs() < 0.9 {
                Vec3::Y
            } else {
                Vec3::X
            };
            east = fallback - self.focus_dir * fallback.dot(self.focus_dir);
        }
        self.east = east.normalize();
        self.north = self.focus_dir.cross(self.east).normalize();
    }

    /// Safely snap `focus_dir` to a unit direction while keeping `(north, east)`
    /// strictly orthonormal.
    pub fn set_focus_dir(&mut self, dir: Vec3) {
        if dir.is_finite() && dir.length_squared() > 1e-8 {
            self.focus_dir = dir.normalize();
            self.reorthonormalize();
        }
    }

    /// Rotate `focus_dir` smoothly toward `target` by `blend` in `[0, 1]`,
    /// parallel-transporting `north` and `east` safely even when antipodal.
    fn slerp_focus_toward(&mut self, target: Vec3, blend: f32) -> bool {
        let t = target.normalize();
        let dot = self.focus_dir.dot(t).clamp(-1.0, 1.0);
        let angle = dot.acos();
        if angle < 0.01 {
            self.focus_dir = t;
            self.reorthonormalize();
            return true;
        }
        let cross = self.focus_dir.cross(t);
        let axis = if cross.length_squared() > 1e-8 {
            cross.normalize()
        } else {
            // Antipodal (angle ~= PI): rotate cleanly around local east.
            self.east.normalize_or(Vec3::X)
        };
        let rot = glam::Quat::from_axis_angle(axis, angle * blend);
        self.focus_dir = (rot * self.focus_dir).normalize();
        self.north = (rot * self.north).normalize();
        self.east = (rot * self.east).normalize();
        self.reorthonormalize();
        false
    }

    /// Surface point under `focus_dir` (planet centre = origin).
    pub fn surface_point(&self) -> Vec3 {
        self.focus_dir * GLIDE_R
    }

    /// Look target: surface focus point, gliding onto the planet centre
    /// (always `Vec3::ZERO`) as altitude crosses FOCUS_BLEND_LO..HI.
    pub fn look_target(&self) -> Vec3 {
        self.surface_point()
            .lerp(Vec3::ZERO, focus_blend(self.dist))
            + self.system_offset
    }

    /// Eye position: orbit around the local up at `dist`.
    pub fn eye(&self) -> Vec3 {
        let horiz = (self.north * self.yaw.cos() + self.east * self.yaw.sin()) * self.pitch.cos();
        self.look_target() + (horiz + self.focus_dir * self.pitch.sin()) * self.dist
            + self.shake_offset()
    }

    pub fn view(&self) -> Mat4 {
        look_at_mat4(self.eye(), self.look_target(), self.focus_dir)
    }

    /// Golden rule: directx projection (never proj::vulkan).
    pub fn proj(&self, aspect: f32) -> Mat4 {
        directx::perspective(0.9, aspect, 0.5, FAR_PLANE)
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.proj(aspect) * self.view()
    }

    pub fn project_to_screen(
        &self,
        world_pos: Vec3,
        viewport: [f32; 2],
    ) -> Option<[f32; 2]> {
        let clip = self.view_proj(viewport[0] / viewport[1]) * world_pos.extend(1.0);
        if clip.w <= 0.0 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        if !(0.0..=1.0).contains(&ndc.z) {
            return None;
        }
        Some([
            (ndc.x + 1.0) * 0.5 * viewport[0],
            (1.0 - ndc.y) * 0.5 * viewport[1],
        ])
    }

    /// Sun direction TOWARD the sun (y > 0), normalized. Night flips
    /// intensity in-shader; the sun stays where it is.
    pub fn sun_dir(&self) -> Vec3 {
        Vec3::new(0.45, 0.78, 0.42).normalize()
    }

    /// Shadow light camera: ortho frustum ±extent around the look target.
    pub fn light_view_proj(&self, extent: f32) -> Mat4 {
        Mat4::from_cols_array_2d(&self.light_view_proj_for_sun(extent, self.sun_dir()))
    }

    /// Shadow projection for an arbitrary sun direction. On the night side,
    /// lift the light just above the local horizon so the orthographic view
    /// never collapses into a degenerate matrix.
    pub fn light_view_proj_for_sun(&self, extent: f32, sun: Vec3) -> [[f32; 4]; 4] {
        let mut sun = if sun.length_squared() > 1e-8 {
            sun.normalize()
        } else {
            self.sun_dir()
        };
        if sun.dot(self.focus_dir) < 0.12 {
            let tangent = sun - self.focus_dir * sun.dot(self.focus_dir);
            let tangent = if tangent.length_squared() > 1e-6 {
                tangent.normalize()
            } else {
                self.east
            };
            sun = (tangent * 0.86 + self.focus_dir * 0.51).normalize();
        }
        let lt = self.look_target();
        let eye = lt + sun * (extent * 1.6);
        let up = if self.focus_dir.dot(sun).abs() > 0.98 {
            self.north
        } else {
            self.focus_dir
        };
        let view = look_at_mat4(eye, lt, up);
        let proj = directx::orthographic(-extent, extent, -extent, extent, 1.0, extent * 4.0);
        (proj * view).to_cols_array_2d()
    }

    /// World-space picking ray from normalized device coords (x right, y up).
    pub fn ray(&self, ndc: [f32; 2], aspect: f32) -> (Vec3, Vec3) {
        let eye = self.eye();
        let fwd = (self.look_target() - eye).normalize();
        let rgt = fwd.cross(self.focus_dir).normalize();
        let up = rgt.cross(fwd);
        let tan_half = (0.9f32 * 0.5).tan();
        let dir = (fwd + rgt * (ndc[0] * aspect * tan_half) + up * (ndc[1] * tan_half)).normalize();
        (eye, dir)
    }

    /// RMB drag / Q/E keys: orbit. Pitch clamped 22°..80°, yaw unconstrained.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.rotate(-dx * 0.008, dy * 0.008);
    }

    /// Direct yaw/pitch rotation (key-driven, dt-scaled by the app loop).
    pub fn rotate(&mut self, dyaw: f32, dpitch: f32) {
        self.yaw += dyaw;
        self.pitch = (self.pitch + dpitch).clamp(PITCH_MIN, PITCH_MAX);
    }

    /// Spherical glide (WASD/arrows): rotate `focus_dir` (and parallel-
    /// transport `north`/`east`) along the surface. `fwd`/`rgt` in [-1, 1];
    /// speed scales with `dist` so gliding feels identical at every zoom.
    pub fn pan(&mut self, fwd: f32, rgt: f32, dt: f32) {
        let speed = self.dist * 0.55 + 8.0;
        // Screen-forward / right in the tangent plane.
        let m = -(self.north * self.yaw.cos() + self.east * self.yaw.sin()) * fwd
            + (self.north * self.yaw.sin() - self.east * self.yaw.cos()) * rgt;
        if m.length_squared() < 1e-12 {
            return;
        }
        let axis = self.focus_dir.cross(m.normalize()).normalize();
        let angle = (speed * dt) / GLIDE_R;
        let rot = glam::Quat::from_axis_angle(axis, angle);
        self.focus_dir = (rot * self.focus_dir).normalize();
        // Parallel transport keeps the basis attached (no gimbal lock).
        self.north = (rot * self.north).normalize();
        self.east = (rot * self.east).normalize();
    }

    /// Primary-mouse-button drag to turn the 360° globe smoothly under the
    /// cursor (grab-and-pull parallel transport on the sphere; orbits when
    /// zoomed out to galaxy scale). Zero gimbal lock across poles.
    pub fn drag_globe(&mut self, dx: f32, dy: f32) {
        self.focus_target = None;
        if self.dist >= GALAXY_ALTITUDE {
            self.orbit(dx, dy);
            return;
        }
        let scale = 0.0024 * (self.dist / 55.0).clamp(0.35, 3.2);
        // Grab-and-pull: dragging right pulls the globe right (moves focus left);
        // dragging down pulls the globe down (moves focus forward/up).
        let fwd = dy * scale;
        let rgt = -dx * scale;
        let m = -(self.north * self.yaw.cos() + self.east * self.yaw.sin()) * fwd
            + (self.north * self.yaw.sin() - self.east * self.yaw.cos()) * rgt;
        let angle = m.length();
        if angle < 1e-6 {
            return;
        }
        let axis = self.focus_dir.cross(m / angle).normalize();
        let rot = glam::Quat::from_axis_angle(axis, angle);
        self.focus_dir = (rot * self.focus_dir).normalize();
        self.north = (rot * self.north).normalize();
        self.east = (rot * self.east).normalize();
        self.reorthonormalize();
    }

    /// Continuous logarithmic wheel zoom (dist clamped 16..3200): one smooth
    /// chain from voxel micro-detail to the full 360° planet in orbit.
    #[allow(dead_code)]
    pub fn zoom(&mut self, delta: f32) {
        self.zoom_target = None;
        self.dist = (self.dist * (-delta * 0.002).exp()).clamp(DIST_MIN, DIST_MAX);
    }

    pub fn zoom_impulse(&mut self, delta: f32) {
        self.zoom_target = None;
        self.zoom_vel = (self.zoom_vel + delta * 0.0022).clamp(-0.38, 0.38);
    }

    pub fn add_shake(&mut self, amplitude: f32) {
        self.shake_amp = self.shake_amp.max(amplitude.clamp(0.0, 2.5));
    }

    pub fn shake_offset(&self) -> Vec3 {
        if self.shake_amp <= 1e-3 {
            return Vec3::ZERO;
        }
        (self.east * (self.shake_time * 37.0).sin()
            + self.north * (self.shake_time * 43.0 + 1.3).cos()
            + self.focus_dir * (self.shake_time * 29.0 + 0.7).sin() * 0.4)
            * self.shake_amp
            * (self.dist / 45.0).clamp(0.35, 3.0)
    }

    /// HUD preset: animate `dist` toward the preset altitude.
    pub fn zoom_preset(&mut self, d: f32) {
        self.zoom_target = Some(d.clamp(DIST_MIN, DIST_MAX));
    }

    /// Smooth glide of `focus_dir` toward a tile direction (beacons, feed
    /// clicks, Home). The app sets `focus_target`; `tick` slerps it.
    pub fn glide_to_dir(&mut self, dir: Vec3) {
        if dir.length_squared() > 1e-9 {
            self.focus_target = Some(dir.normalize());
        }
    }

    /// Per-frame animation: exponential lerp of zoom + focus-slerp targets.
    pub fn tick(&mut self, dt: f32) {
        if self.zoom_vel.abs() > 1e-4 {
            self.dist = (self.dist * (-self.zoom_vel * (dt * 12.0).min(1.0)).exp())
                .clamp(DIST_MIN, DIST_MAX);
            self.zoom_vel *= (-dt * 11.0).exp();
            if self.zoom_vel.abs() < 1e-4 {
                self.zoom_vel = 0.0;
            }
        }
        if self.shake_amp > 1e-3 {
            self.shake_time += dt;
            self.shake_amp *= (-dt * 4.5).exp();
            if self.shake_amp < 1e-3 {
                self.shake_amp = 0.0;
            }
        }
        let k = 1.0 - (-dt * 3.2).exp();
        let k_sys = 1.0 - (-dt * 6.5).exp();
        if let Some(target) = self.system_offset_target {
            self.system_offset = self.system_offset.lerp(target, k_sys);
        } else if self.dist < 260.0 {
            self.system_offset = self.system_offset.lerp(Vec3::ZERO, k_sys);
        }
        if let Some(t) = self.zoom_target {
            self.dist += (t - self.dist) * k;
            if (t - self.dist).abs() < 0.4 {
                self.dist = t;
                self.zoom_target = None;
            }
        }
        if let Some(t) = self.focus_target {
            if self.slerp_focus_toward(t, k) {
                self.focus_target = None;
            }
        } else if self.dist >= GALAXY_ALTITUDE && self.focus_dir.dot(Vec3::Y) < 0.99999 {
            // Keep Galaxy View aligned upright with ecliptic north (+Y) so
            // zooming out from the southern hemisphere can never trap the
            // player upside down.
            let k_up = 1.0 - (-dt * 4.5).exp();
            self.slerp_focus_toward(Vec3::Y, k_up);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sun_points_toward_sky() {
        let c = OrbitCamera::default();
        assert!(c.sun_dir().y > 0.0, "sun_dir must point TOWARD the sun (y>0)");
    }

    #[test]
    fn orbit_clamps_pitch_rts_range() {
        let mut c = OrbitCamera::default();
        c.orbit(10.0, 10_000.0);
        assert!(c.pitch <= PITCH_MAX + 1e-4 && c.pitch >= PITCH_MIN - 1e-4);
        c.orbit(10.0, -10_000.0);
        assert!((PITCH_MIN..=PITCH_MAX).contains(&c.pitch));
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn zoom_clamps_dist_rts_range() {
        let mut c = OrbitCamera::default();
        c.zoom(100_000.0);
        assert!(c.dist >= DIST_MIN);
        c.zoom(-100_000.0);
        assert!(c.dist <= DIST_MAX);
        assert_eq!(DIST_MAX, 2400.0, "continuous surface-to-galaxy zoom range");
        assert_eq!(PRESET_SURFACE, 36.0);
        assert_eq!(PRESET_GLOBE, 160.0);
        assert_eq!(PRESET_GALAXY, 1350.0);
        assert_eq!(GALAXY_ALTITUDE, 340.0);
    }

    #[test]
    fn default_basis_is_orthonormal_and_core_is_pole() {
        let c = OrbitCamera::default();
        assert_eq!(c.focus_dir, Vec3::Y, "Colony Core = +Y");
        assert!((c.focus_dir.length() - 1.0).abs() < 1e-6);
        assert!(c.north.dot(c.focus_dir).abs() < 1e-6);
        assert!(c.east.dot(c.focus_dir).abs() < 1e-6);
        assert!(c.north.dot(c.east).abs() < 1e-6);
    }

    #[test]
    fn ray_matches_view_proj() {
        let c = OrbitCamera::default();
        let aspect = 1280.0 / 720.0;
        let (eye, dir) = c.ray([0.0, 0.0], aspect); // center ray
        let vp = c.view_proj(aspect);
        let clip = vp * Vec3::new(eye.x + dir.x * 50.0, eye.y + dir.y * 50.0, eye.z + dir.z * 50.0).extend(1.0);
        let ndc = [clip.x / clip.w, clip.y / clip.w];
        assert!(ndc[0].abs() < 1e-3 && ndc[1].abs() < 1e-3, "center ray must project to NDC center: {ndc:?}");
    }

    #[test]
    fn pan_glides_along_sphere_with_parallel_transport() {
        let mut c = OrbitCamera::default();
        for _ in 0..200 {
            c.pan(1.0, 0.3, 0.05);
            // Unit + orthonormal basis maintained through every seam/pole.
            assert!((c.focus_dir.length() - 1.0).abs() < 1e-4);
            assert!(c.north.dot(c.focus_dir).abs() < 1e-3);
            assert!(c.east.dot(c.focus_dir).abs() < 1e-3);
            assert!(c.north.dot(c.east).abs() < 1e-3);
        }
        // Forward glide actually moved the focus direction.
        assert!((c.focus_dir - Vec3::Y).length() > 0.5);
    }

    #[test]
    fn pan_across_pole_has_no_gimbal_lock() {
        // Glide straight over the +Y pole and beyond: continuous, unit,
        // orthonormal — the classic spherical-camera gimbal test.
        let mut c = OrbitCamera {
            focus_dir: Vec3::new(0.0, 1.0, 0.0),
            north: Vec3::new(0.0, 0.0, -1.0),
            east: Vec3::X,
            ..Default::default()
        };
        let mut prev = c.focus_dir;
        for _ in 0..400 {
            c.pan(1.0, 0.0, 0.05);
            let step = (c.focus_dir - prev).length();
            assert!(step < 0.2, "gimbal jump: {step}");
            assert!((c.focus_dir.length() - 1.0).abs() < 1e-4);
            prev = c.focus_dir;
        }
    }

    #[test]
    fn space_alpha_fades_only_at_max_zoom_out() {
        assert_eq!(space_alpha(DIST_MIN), 0.0);
        assert_eq!(space_alpha(SPACE_BLEND_LO), 0.0);
        assert_eq!(space_alpha(SPACE_BLEND_HI), 1.0);
        assert_eq!(space_alpha(DIST_MAX), 1.0);
        let mid = space_alpha((SPACE_BLEND_LO + SPACE_BLEND_HI) * 0.5);
        assert!((0.4..0.6).contains(&mid), "smoothstep midpoint: {mid}");
    }

    #[test]
    fn focus_blend_glides_surface_to_planet_centre() {
        assert_eq!(focus_blend(DIST_MIN), 0.0);
        assert_eq!(focus_blend(FOCUS_BLEND_LO), 0.0);
        assert_eq!(focus_blend(FOCUS_BLEND_HI), 1.0);
        assert_eq!(focus_blend(PRESET_SURFACE), 0.0, "surface glide stays anchored");
        assert_eq!(focus_blend(DIST_MAX), 1.0, "full orbit at max zoom");
        // The look-target actually glides onto the planet centre (origin)
        // at orbital range.
        let c = OrbitCamera { dist: DIST_MAX, ..Default::default() };
        assert!(c.look_target().length() < 1e-3);
        let c2 = OrbitCamera { dist: PRESET_SURFACE, ..Default::default() };
        assert!((c2.look_target() - c2.surface_point()).length() < 1e-3);
    }

    #[test]
    fn view_proj_invertible_and_light_eye_above_focus() {
        let c = OrbitCamera { yaw: 2.2, pitch: PITCH_MAX, dist: DIST_MIN, ..Default::default() };
        let vp = c.view_proj(1.5);
        assert!(vp.determinant().abs() > 1e-6);
        let lp = c.light_view_proj(80.0);
        assert!(lp.determinant().abs() > 1e-9);
        // Light eye sits on the sun side (above the planet centre).
        let lt = c.look_target();
        let eye = lt + c.sun_dir() * 128.0;
        assert!(eye.y > lt.y - 1.0);
    }

    #[test]
    fn zoom_preset_animates_smoothly_to_target() {
        let mut c = OrbitCamera { dist: PRESET_SURFACE, ..Default::default() };
        c.zoom_preset(DIST_MAX);
        assert_eq!(c.zoom_target, Some(DIST_MAX));
        let d0 = c.dist;
        c.tick(0.05);
        assert!(c.dist > d0 && c.dist < DIST_MAX, "partial lerp: {}", c.dist);
        for _ in 0..200 {
            c.tick(0.05);
        }
        assert!((c.dist - DIST_MAX).abs() < 0.5);
        assert!(c.zoom_target.is_none());
    }

    #[test]
    fn glide_to_dir_slerps_and_snaps() {
        let mut c = OrbitCamera::default();
        let target = Vec3::new(1.0, 0.0, 0.0); // +X (PosX face)
        c.glide_to_dir(target);
        assert_eq!(c.focus_target, Some(target));
        for _ in 0..400 {
            c.tick(0.05);
        }
        assert!((c.focus_dir - target).length() < 1e-3, "glide converged: {:?}", c.focus_dir);
        assert!(c.focus_target.is_none());
        // Basis stayed attached through the glide.
        assert!(c.north.dot(c.focus_dir).abs() < 1e-3);
    }

    #[test]
    fn planetary_sun_dir_orbits_360_with_axial_tilt() {
        let day = crate::sim::Colony::DAY_SECONDS as f32;
        let start = planetary_sun_dir(0.0, day);
        assert!((start.length() - 1.0).abs() < 1e-5);
        assert!(start.y > 0.35, "landing plateau starts in daylight");
        let noon = planetary_sun_dir(day as f64 * 0.25, day);
        let night = planetary_sun_dir(day as f64 * 0.5, day);
        assert!(night.y < 0.0, "the +Y plateau reaches night");
        assert!(noon.z.abs() > 0.01 || night.z.abs() > 0.01, "tilted orbit");
        let wrapped = planetary_sun_dir(day as f64, day);
        assert!(start.dot(wrapped) > 0.99999, "seamless day wrap");
        for t in [0.0, 0.1, 0.25, 0.5, 0.75, 0.999] {
            let sun = planetary_sun_dir(day as f64 * t, day);
            assert!((sun.length() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn zoom_impulse_glides_and_decays_to_zero() {
        let mut c = OrbitCamera {
            zoom_target: Some(120.0),
            ..Default::default()
        };
        c.zoom_impulse(1000.0);
        let start = c.dist;
        assert_eq!(c.zoom_target, None);
        assert!(c.zoom_vel > 0.0);
        c.tick(0.016);
        assert!(c.dist < start && c.dist > DIST_MIN);
        for _ in 0..200 {
            c.tick(0.05);
        }
        assert_eq!(c.zoom_vel, 0.0);
        assert!(c.dist < start && c.dist > DIST_MIN);
    }

    #[test]
    fn shake_perturbs_eye_and_decays_to_zero() {
        let mut c = OrbitCamera::default();
        let clean_eye = c.eye();
        assert_eq!(c.shake_offset(), Vec3::ZERO);
        c.add_shake(1.1);
        c.tick(0.016);
        assert!((c.eye() - clean_eye).length() > 1e-4);
        for _ in 0..200 {
            c.tick(0.05);
        }
        assert_eq!(c.shake_offset(), Vec3::ZERO);
        assert_eq!(c.eye(), clean_eye);
    }

    #[test]
    fn antipodal_glide_and_galaxy_auto_upright_never_invert_or_nan() {
        let mut c = OrbitCamera::default();
        c.set_focus_dir(-Vec3::Y);
        assert!((c.focus_dir - (-Vec3::Y)).length() < 1e-5);
        // Antipodal Home glide from -Y to +Y must converge cleanly without NaN.
        c.glide_to_dir(Vec3::Y);
        for _ in 0..300 {
            c.tick(0.05);
            assert!(c.focus_dir.is_finite() && c.north.is_finite() && c.east.is_finite());
        }
        assert!((c.focus_dir - Vec3::Y).length() < 1e-3);

        // Zooming out to Galaxy View while inverted must auto-level upright.
        c.set_focus_dir(-Vec3::Y);
        c.dist = PRESET_GALAXY;
        for _ in 0..200 {
            c.tick(0.05);
            assert!(c.focus_dir.is_finite());
        }
        assert!((c.focus_dir - Vec3::Y).length() < 1e-3);

        // LMB drag still turns the globe at planetary orbit (below galaxy view).
        let before = c.focus_dir;
        c.dist = 220.0;
        c.drag_globe(40.0, 25.0);
        assert!((c.focus_dir - before).length() > 1e-3);
    }
}