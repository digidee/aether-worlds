//! Pure 3D star-system data, orbital geometry, picking, and camera utilities.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, camera::rh};

use crate::voxel::PlanetTheme;

const ORBIT_SEGMENTS: usize = 96;
const PICK_ASSIST: f32 = 1.45;

#[derive(Clone, Debug)]
pub struct GalaxyPlanet {
    #[allow(dead_code)]
    pub id: usize,
    pub name: String,
    pub seed: u64,
    pub theme: PlanetTheme,
    pub orbit_radius: f32,
    pub orbit_angle: f32,
    pub orbit_speed: f32,
    pub orbit_inclination: f32,
    pub planet_radius: f32,
    pub ocean_pct: u8,
    pub iron_richness: u8,
    pub crystal_richness: u8,
    pub hazards: String,
    pub colonized: bool,
    pub is_current: bool,
}

#[derive(Clone, Debug)]
pub struct GalaxySystem {
    pub star_name: String,
    pub star_radius: f32,
    pub planets: Vec<GalaxyPlanet>,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = (self.next() >> 40) as f32 / ((1u64 << 24) - 1) as f32;
        lo + (hi - lo) * unit
    }
}

fn theme_name(theme: PlanetTheme, variant: usize) -> &'static str {
    match theme {
        PlanetTheme::Terran => ["Aether Prime", "Verdant Reach", "Gaia's Echo"][variant % 3],
        PlanetTheme::Archipelago => ["Pelagis", "Tidewoven", "Solara Drift"][variant % 3],
        PlanetTheme::FrozenAlpine => ["Glacies Minor", "Boreal Crown", "Rime's End"][variant % 3],
        PlanetTheme::VolcanicIron => ["Pyros IV", "Cinder Gate", "Emberfall"][variant % 3],
        PlanetTheme::AetherDesert => ["Solara Drift", "Dune of Stars", "Aurelia"][variant % 3],
    }
}

fn planet_profile(theme: PlanetTheme) -> (u8, u8, u8, &'static str) {
    match theme {
        PlanetTheme::Terran => (68, 3, 2, "Moderate storms"),
        PlanetTheme::Archipelago => (79, 2, 3, "Tidal surge"),
        PlanetTheme::FrozenAlpine => (31, 4, 2, "Cryo blizzards"),
        PlanetTheme::VolcanicIron => (8, 5, 1, "Lava flows"),
        PlanetTheme::AetherDesert => (3, 2, 5, "Crystal static"),
    }
}

fn candidate(base_seed: u64, id: usize, theme: PlanetTheme, radius: f32) -> GalaxyPlanet {
    let mut rng = Rng(base_seed ^ (id as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93));
    let (ocean_pct, iron_richness, crystal_richness, hazards) = planet_profile(theme);
    GalaxyPlanet {
        id,
        name: theme_name(theme, id).to_string(),
        seed: rng.next(),
        theme,
        orbit_radius: radius,
        orbit_angle: rng.range(0.0, std::f32::consts::TAU),
        orbit_speed: rng.range(0.012, 0.045),
        orbit_inclination: rng.range(-0.09, 0.09),
        planet_radius: rng.range(9.5, 15.5),
        ocean_pct,
        iron_richness,
        crystal_richness,
        hazards: hazards.to_string(),
        colonized: false,
        is_current: false,
    }
}

impl GalaxySystem {
    pub fn generate(
        base_seed: u64,
        current_theme: PlanetTheme,
        conquered_biomes: &[PlanetTheme],
    ) -> Self {
        let mut rng = Rng(base_seed);
        let mut current = candidate(base_seed, 0, current_theme, 105.0);
        current.name = theme_name(current_theme, 0).to_string();
        current.planet_radius = 12.5;
        current.orbit_inclination = rng.range(-0.025, 0.025);
        current.colonized = true;
        current.is_current = true;

        let mut themes: Vec<PlanetTheme> = PlanetTheme::ALL
            .into_iter()
            .filter(|theme| *theme != current_theme)
            .collect();
        // Shuffle deterministically, then fill the sixth candidate from an
        // already conquered biome when one is available.
        for i in (1..themes.len()).rev() {
            let j = (rng.next() as usize) % (i + 1);
            themes.swap(i, j);
        }
        let duplicate = conquered_biomes
            .iter()
            .copied()
            .nth((rng.next() as usize) % conquered_biomes.len().max(1))
            .unwrap_or(current_theme);
        themes.push(duplicate);
        let extra = PlanetTheme::ALL[(rng.next() as usize) % PlanetTheme::ALL.len()];
        themes.push(extra);

        // Fixed, separated orbital bands leave room for deterministic jitter
        // without allowing either neighbouring orbits to intersect.
        let radii = [79.0, 132.0, 166.0, 207.0, 250.0, 291.0];
        let planets: Vec<GalaxyPlanet> = themes
            .into_iter()
            .enumerate()
            .map(|(i, theme)| candidate(base_seed, i + 1, theme, radii[i] + rng.range(-3.0, 3.0)))
            .collect();
        let mut planets: Vec<GalaxyPlanet> = std::iter::once(current).chain(planets).collect();
        planets.shrink_to_fit();
        Self {
            star_name: "Aether Sun".to_string(),
            star_radius: 26.0,
            planets,
        }
    }

    fn position(planet: &GalaxyPlanet, time: f32) -> Vec3 {
        let angle = planet.orbit_angle + time * planet.orbit_speed;
        let (sin_a, cos_a) = angle.sin_cos();
        let (sin_i, cos_i) = planet.orbit_inclination.sin_cos();
        Vec3::new(
            planet.orbit_radius * cos_a,
            planet.orbit_radius * sin_a * sin_i,
            planet.orbit_radius * sin_a * cos_i,
        )
    }

    pub fn planet_pos(&self, idx: usize, time: f32) -> Vec3 {
        Self::position(&self.planets[idx], time)
    }

    pub fn current_planet_idx(&self) -> usize {
        self.planets
            .iter()
            .position(|planet| planet.is_current)
            .expect("galaxy system has a current planet")
    }

    pub fn ray_pick(&self, ray_origin: Vec3, ray_dir: Vec3, time: f32) -> Option<usize> {
        let dir = ray_dir.normalize_or(Vec3::ZERO);
        if dir == Vec3::ZERO {
            return None;
        }
        let mut closest: Option<(f32, usize)> = None;
        for (idx, planet) in self.planets.iter().enumerate() {
            let oc = ray_origin - Self::position(planet, time);
            let b = oc.dot(dir);
            let c = oc.length_squared() - (planet.planet_radius * PICK_ASSIST).powi(2);
            let discriminant = b * b - c;
            if discriminant < 0.0 {
                continue;
            }
            let t = -b - discriminant.sqrt();
            if t <= 0.0 {
                continue;
            }
            if closest.is_none_or(|(best, _)| t < best) {
                closest = Some((t, idx));
            }
        }
        closest.map(|(_, idx)| idx)
    }

    pub fn mark_colonized_and_switch(&mut self, dest_idx: usize) {
        if dest_idx >= self.planets.len() {
            return;
        }
        let old = self.current_planet_idx();
        self.planets[old].is_current = false;
        self.planets[old].colonized = true;
        self.planets[dest_idx].is_current = true;
        self.planets[dest_idx].colonized = true;

        let uncolonized = self
            .planets
            .iter()
            .filter(|planet| !planet.colonized)
            .count();
        if uncolonized < 5 {
            let id = self.planets.len();
            let seed = self
                .planets
                .last()
                .map_or(0xA37E_5EED, |planet| planet.seed);
            let theme = PlanetTheme::ALL[(id + seed as usize) % PlanetTheme::ALL.len()];
            let outer = self
                .planets
                .iter()
                .map(|planet| planet.orbit_radius)
                .fold(295.0, f32::max)
                + 34.0;
            self.planets.push(candidate(seed, id, theme, outer));
        }
    }

    pub fn build_orbit_lines(&self, time: f32, selected: Option<usize>) -> Vec<OrbitVertex> {
        let mut vertices = Vec::with_capacity((self.planets.len() + 2) * ORBIT_SEGMENTS * 2);
        for (idx, planet) in self.planets.iter().enumerate() {
            let color = if selected == Some(idx) {
                [1.0, 0.76, 0.25, 0.95]
            } else if planet.colonized {
                [0.24, 0.82, 1.0, 0.58]
            } else {
                [0.38, 0.52, 0.78, 0.30]
            };
            push_orbit(
                &mut vertices,
                |angle| Self::position(planet, time + angle / planet.orbit_speed.max(0.001)),
                color,
            );
        }
        let current = self.current_planet_idx();
        for idx in [selected, Some(current)].into_iter().flatten() {
            if selected == Some(current) && idx != selected.unwrap_or(current) {
                continue;
            }
            let planet = &self.planets[idx];
            let center = Self::position(planet, time);
            let color = if selected == Some(idx) {
                [1.0, 0.86, 0.42, 1.0]
            } else {
                [0.38, 0.95, 1.0, 0.72]
            };
            push_orbit(
                &mut vertices,
                |angle| {
                    center + Vec3::new(angle.cos(), 0.0, angle.sin()) * planet.planet_radius * 1.24
                },
                color,
            );
        }
        vertices
    }
}

fn push_orbit<F>(vertices: &mut Vec<OrbitVertex>, mut point: F, color: [f32; 4])
where
    F: FnMut(f32) -> Vec3,
{
    let mut previous = point(0.0);
    for segment in 1..=ORBIT_SEGMENTS {
        let angle = segment as f32 * std::f32::consts::TAU / ORBIT_SEGMENTS as f32;
        let next = point(angle);
        vertices.push(OrbitVertex {
            pos: previous.to_array(),
            color,
        });
        vertices.push(OrbitVertex {
            pos: next.to_array(),
            color,
        });
        previous = next;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct OrbitVertex {
    pub pos: [f32; 3],
    pub color: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct GalaxyCamera {
    pub focus: Vec3,
    pub focus_target: Option<Vec3>,
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub selected_planet: Option<usize>,
}

impl Default for GalaxyCamera {
    fn default() -> Self {
        Self {
            focus: Vec3::ZERO,
            focus_target: None,
            yaw: 0.65,
            pitch: 0.58,
            dist: 380.0,
            selected_planet: None,
        }
    }
}

impl GalaxyCamera {
    pub fn eye(&self) -> Vec3 {
        let horizontal = self.dist * self.pitch.cos();
        self.focus
            + Vec3::new(
                horizontal * self.yaw.cos(),
                self.dist * self.pitch.sin(),
                horizontal * self.yaw.sin(),
            )
    }

    pub fn view(&self) -> Mat4 {
        rh::view::look_at_mat4(self.eye(), self.focus, Vec3::Y)
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        rh::proj::directx::perspective(0.9, aspect, 1.0, 8000.0)
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.proj(aspect) * self.view()
    }

    pub fn ray(&self, ndc: [f32; 2], aspect: f32) -> (Vec3, Vec3) {
        let eye = self.eye();
        let forward = (self.focus - eye).normalize();
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward).normalize();
        let tan_half = (0.45f32).tan();
        let dir =
            (forward + right * (ndc[0] * aspect * tan_half) + up * (ndc[1] * tan_half)).normalize();
        (eye, dir)
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(0.18, 1.35);
        self.focus_target = None;
    }

    pub fn zoom(&mut self, factor: f32) {
        self.dist = (self.dist * factor).clamp(55.0, 680.0);
    }

    pub fn update(&mut self, dt: f32) {
        if let Some(target) = self.focus_target {
            let blend = 1.0 - (-dt.max(0.0) * 4.0).exp();
            self.focus = self.focus.lerp(target, blend);
            if self.focus.distance(target) < 0.01 {
                self.focus = target;
                self.focus_target = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system() -> GalaxySystem {
        GalaxySystem::generate(42, PlanetTheme::Terran, &[PlanetTheme::Terran])
    }

    #[test]
    fn generation_is_deterministic_and_has_seven_planets() {
        let a = system();
        let b = system();
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert_eq!(a.planets.len(), 7);
        assert_eq!(a.star_radius, 26.0);
        assert_eq!(a.current_planet_idx(), 0);
        assert!(a.planets[0].is_current && a.planets[0].colonized);
        assert!((a.planets[0].orbit_radius - 105.0).abs() < 0.001);
        assert!((a.planets[0].planet_radius - 12.5).abs() < 0.001);
        assert!(a.planets.iter().skip(1).all(|planet| !planet.colonized));
    }

    #[test]
    fn all_biomes_have_matching_profiles_and_valid_candidates() {
        let system = system();
        for theme in PlanetTheme::ALL {
            assert!(system.planets.iter().any(|planet| planet.theme == theme));
        }
        let mut radii: Vec<f32> = system
            .planets
            .iter()
            .map(|planet| planet.orbit_radius)
            .collect();
        radii.sort_by(f32::total_cmp);
        for pair in radii.windows(2) {
            assert!(pair[1] - pair[0] > 20.0);
        }
        for planet in system.planets.iter().skip(1) {
            assert!((76.0..=295.0).contains(&planet.orbit_radius));
            assert!((9.5..=15.5).contains(&planet.planet_radius));
            assert!((-0.09..=0.09).contains(&planet.orbit_inclination));
            assert!((0.012..=0.045).contains(&planet.orbit_speed));
            assert!((1..=5).contains(&planet.iron_richness));
            assert!((1..=5).contains(&planet.crystal_richness));
        }
    }

    #[test]
    fn inclined_orbits_stay_on_their_radius() {
        let system = system();
        for (idx, planet) in system.planets.iter().enumerate() {
            for time in [-20.0, 0.0, 3.0, 100.0] {
                assert!(
                    (system.planet_pos(idx, time).length() - planet.orbit_radius).abs() < 0.001
                );
            }
        }
    }

    #[test]
    fn ray_pick_hits_closest_assist_sphere_and_misses_empty_space() {
        let system = system();
        let target = 3;
        let center = system.planet_pos(target, 12.0);
        let origin = center + Vec3::new(0.0, 0.0, 80.0);
        assert_eq!(system.ray_pick(origin, Vec3::NEG_Z, 12.0), Some(target));
        let edge = center + Vec3::X * system.planets[target].planet_radius * 1.35;
        assert_eq!(
            system.ray_pick(edge + Vec3::NEG_Z * 20.0, Vec3::Z, 12.0),
            Some(target)
        );
        assert_eq!(system.ray_pick(origin, Vec3::Z, 12.0), None);
        assert_eq!(system.ray_pick(Vec3::ZERO, Vec3::ZERO, 12.0), None);
    }

    #[test]
    fn switching_colonizes_and_replenishes_candidates() {
        let mut system = system();
        system.mark_colonized_and_switch(2);
        assert!(!system.planets[0].is_current && system.planets[0].colonized);
        assert!(system.planets[2].is_current && system.planets[2].colonized);
        assert_eq!(system.current_planet_idx(), 2);
        assert_eq!(system.planets.len(), 7);
        system.mark_colonized_and_switch(3);
        assert_eq!(system.planets.len(), 8);
        assert!(system.planets[7].orbit_radius > 295.0);
        assert!(
            system
                .planets
                .iter()
                .filter(|planet| !planet.colonized)
                .count()
                >= 5
        );
    }

    #[test]
    fn orbit_lines_include_orbits_and_equatorial_rings() {
        let system = system();
        let lines = system.build_orbit_lines(0.0, Some(2));
        assert_eq!(lines.len(), 9 * ORBIT_SEGMENTS * 2);
        let camera = GalaxyCamera::default();
        let (origin, direction) = camera.ray([0.0, 0.0], 16.0 / 9.0);
        let projected = camera.view_proj(16.0 / 9.0) * (origin + direction * 100.0).extend(1.0);
        assert!(projected.x.abs() < 0.001 && projected.y.abs() < 0.001);
    }

    #[test]
    fn camera_controls_clamp_and_focus_eases() {
        let mut camera = GalaxyCamera::default();
        camera.orbit(0.0, 10_000.0);
        assert_eq!(camera.pitch, 1.35);
        camera.zoom(100.0);
        assert_eq!(camera.dist, 680.0);
        camera.zoom(0.001);
        assert_eq!(camera.dist, 55.0);
        camera.focus_target = Some(Vec3::new(10.0, 0.0, 0.0));
        camera.update(0.05);
        assert!(camera.focus.x > 0.0 && camera.focus.x < 10.0);
    }
}
