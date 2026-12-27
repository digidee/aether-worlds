//! Pure 3D star-system data, orbital geometry, picking, and camera utilities.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, camera::rh};

use crate::voxel::PlanetTheme;

const ORBIT_SEGMENTS: usize = 96;
const PICK_ASSIST: f32 = 1.45;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub enum Faction {
    Player,
    Neutral,
    Solaris,
    Vesper,
}

impl Faction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Player => "Your Dynasty",
            Self::Neutral => "Unclaimed",
            Self::Solaris => "Solaris Concord",
            Self::Vesper => "Vesper Syndicate",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Player => "YOU",
            Self::Neutral => "FREE",
            Self::Solaris => "SOL",
            Self::Vesper => "VSP",
        }
    }

    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Player => [0.25, 0.90, 1.0],
            Self::Neutral => [0.55, 0.65, 0.78],
            Self::Solaris => [1.0, 0.68, 0.18],
            Self::Vesper => [0.78, 0.35, 1.0],
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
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
    pub surveyed: bool,
    pub explored_frac: f32,
    pub is_current: bool,
    pub owner: Faction,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ObserverProbe {
    pub from_idx: usize,
    pub to_idx: usize,
    pub elapsed: f32,
    pub duration: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RivalBounty {
    pub faction: Faction,
    pub request_resource: crate::sim::economy::Resource,
    pub request_amount: u32,
    pub reward_deep: crate::sim::economy::DeepMineral,
    pub reward_deep_amount: u32,
    pub reward_science: u32,
    pub expires_tick: u64,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct FreighterShip {
    pub from_idx: usize,
    pub to_idx: usize,
    pub pos: Vec3,
    pub forward: Vec3,
    pub color: [f32; 3],
    pub resource_name: &'static str,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct GalaxySystem {
    pub star_name: String,
    pub star_radius: f32,
    pub planets: Vec<GalaxyPlanet>,
    pub probes: Vec<ObserverProbe>,
    pub viewed_planet_idx: usize,
    pub rivals_enabled: bool,
    pub solaris_dyson: u32,
    pub vesper_dyson: u32,
    pub solaris_pact: bool,
    pub vesper_pact: bool,
    #[serde(default)]
    pub active_bounty: Option<RivalBounty>,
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
        surveyed: false,
        explored_frac: 0.0,
        is_current: false,
        owner: Faction::Neutral,
    }
}

#[allow(dead_code)]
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
        current.surveyed = true;
        current.explored_frac = 0.10;
        current.is_current = true;
        current.owner = Faction::Player;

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
        planets[5].owner = Faction::Solaris;
        planets[6].owner = Faction::Vesper;
        planets.shrink_to_fit();
        Self {
            star_name: "Aether Sun".to_string(),
            star_radius: 26.0,
            planets,
            probes: Vec::new(),
            viewed_planet_idx: 0,
            rivals_enabled: false,
            solaris_dyson: 1,
            vesper_dyson: 1,
            solaris_pact: false,
            vesper_pact: false,
            active_bounty: None,
        }
    }

    pub fn has_pact(&self, faction: Faction) -> bool {
        match faction {
            Faction::Solaris => self.solaris_pact,
            Faction::Vesper => self.vesper_pact,
            _ => false,
        }
    }

    pub fn set_pact(&mut self, faction: Faction, active: bool) {
        match faction {
            Faction::Solaris => self.solaris_pact = active,
            Faction::Vesper => self.vesper_pact = active,
            _ => {}
        }
    }

    pub fn rival_tick(&mut self, tick_count: u64) -> Option<String> {
        if self
            .active_bounty
            .as_ref()
            .is_some_and(|bounty| tick_count >= bounty.expires_tick)
        {
            self.active_bounty = None;
        }
        if !self.rivals_enabled || tick_count == 0 {
            return None;
        }

        let mut message = None;
        if tick_count.is_multiple_of(400) {
            let solaris = (tick_count / 400) % 2 == 1;
            let (faction, count) = if solaris {
                (Faction::Solaris, &mut self.solaris_dyson)
            } else {
                (Faction::Vesper, &mut self.vesper_dyson)
            };
            if *count < 24 {
                *count += 1;
                message = Some(format!(
                    "{} launched Dyson Collector #{}/24",
                    faction.name(),
                    *count
                ));
            }
        }

        if tick_count % 1200 == 600 {
            let neutral: Vec<usize> = self
                .planets
                .iter()
                .enumerate()
                .filter(|(_, planet)| !planet.colonized && planet.owner == Faction::Neutral)
                .map(|(idx, _)| idx)
                .collect();
            if neutral.len() > 2 {
                let faction = if (tick_count / 1200).is_multiple_of(2) {
                    Faction::Solaris
                } else {
                    Faction::Vesper
                };
                let idx = neutral[(tick_count / 1200) as usize % neutral.len()];
                let planet = &mut self.planets[idx];
                planet.owner = faction;
                planet.colonized = true;
                planet.surveyed = true;
                message = Some(format!("{} claimed {}!", faction.name(), planet.name));
            }
        }

        use crate::sim::economy::{DeepMineral, Resource};
        if tick_count % 600 == 200 && self.active_bounty.is_none() {
            let offers = [
                (Resource::IronIngot, 12, DeepMineral::Titanium, 3, 40),
                (Resource::StoneBrick, 10, DeepMineral::Quartz, 3, 35),
                (Resource::AetherCell, 8, DeepMineral::Uranium, 3, 55),
                (Resource::Planks, 14, DeepMineral::Copper, 4, 30),
            ];
            let slot = ((tick_count - 200) / 600) as usize % offers.len();
            let faction = if slot.is_multiple_of(2) {
                Faction::Solaris
            } else {
                Faction::Vesper
            };
            let (resource, amount, deep, deep_amount, science) = offers[slot];
            self.active_bounty = Some(RivalBounty {
                faction,
                request_resource: resource,
                request_amount: amount,
                reward_deep: deep,
                reward_deep_amount: deep_amount,
                reward_science: science,
                expires_tick: tick_count + 500,
            });
            message = Some(format!(
                "{} posted trade bounty: {} {}",
                faction.short_tag(),
                amount,
                resource.name()
            ));
        }
        message
    }

    pub fn fulfill_bounty(&mut self, colony: &mut crate::sim::Colony) -> Result<String, String> {
        let bounty = self
            .active_bounty
            .clone()
            .ok_or_else(|| "No active rival trade bounty".to_string())?;
        if !colony
            .stockpile
            .has(bounty.request_resource, bounty.request_amount)
        {
            return Err(format!(
                "Bounty requires {} {}",
                bounty.request_amount,
                bounty.request_resource.name()
            ));
        }
        colony
            .stockpile
            .remove(bounty.request_resource, bounty.request_amount);
        colony
            .stockpile
            .add_deep(bounty.reward_deep, bounty.reward_deep_amount);
        colony.tech.add_science(bounty.reward_science);
        self.active_bounty = None;
        Ok(format!(
            "Bounty complete! +{} {} +{} Sci",
            bounty.reward_deep_amount,
            bounty.reward_deep.name(),
            bounty.reward_science
        ))
    }

    pub fn annex_rival_planet(&mut self, idx: usize) -> Result<String, String> {
        let planet = self
            .planets
            .get_mut(idx)
            .ok_or_else(|| "Planet not found".to_string())?;
        if !matches!(planet.owner, Faction::Solaris | Faction::Vesper) {
            return Err("Planet is not rival-owned".to_string());
        }
        planet.owner = Faction::Player;
        planet.colonized = true;
        planet.surveyed = true;
        Ok(format!("Integrated {} into your Dynasty!", planet.name))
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

    pub fn probe_en_route(&self, to_idx: usize) -> Option<f32> {
        self.probes
            .iter()
            .find(|probe| probe.to_idx == to_idx)
            .map(|probe| (probe.elapsed / probe.duration).clamp(0.0, 1.0))
    }

    pub fn nearest_uncharted_planet(&self) -> Option<usize> {
        let origin = self.planet_pos(self.current_planet_idx(), 0.0);
        self.planets
            .iter()
            .enumerate()
            .filter(|(idx, planet)| !planet.surveyed && self.probe_en_route(*idx).is_none())
            .min_by(|(_, a), (_, b)| {
                Self::position(a, 0.0)
                    .distance(origin)
                    .total_cmp(&Self::position(b, 0.0).distance(origin))
            })
            .map(|(idx, _)| idx)
    }

    pub fn launch_observer(&mut self, to_idx: usize) -> Result<String, String> {
        let Some(planet) = self.planets.get(to_idx) else {
            return Err("Planet not found".to_string());
        };
        if planet.surveyed {
            return Err("Planet is already surveyed".to_string());
        }
        if self.probe_en_route(to_idx).is_some() {
            return Err("Observer Probe already en route".to_string());
        }
        self.probes.push(ObserverProbe {
            from_idx: self.current_planet_idx(),
            to_idx,
            elapsed: 0.0,
            duration: 7.0,
        });
        Ok(planet.name.clone())
    }

    pub fn tick_probes(&mut self, dt: f32) -> Vec<(usize, String)> {
        for probe in &mut self.probes {
            probe.elapsed += dt;
        }
        let mut completed = Vec::new();
        self.probes.retain(|probe| {
            if probe.elapsed < probe.duration {
                return true;
            }
            if let Some(planet) = self.planets.get_mut(probe.to_idx) {
                planet.surveyed = true;
                completed.push((probe.to_idx, planet.name.clone()));
            }
            false
        });
        completed
    }

    pub fn probe_positions(&self, time: f32) -> Vec<(Vec3, Vec3)> {
        self.probes
            .iter()
            .map(|probe| {
                flight_arc(
                    self.planet_pos(probe.from_idx, time),
                    self.planet_pos(probe.to_idx, time),
                    probe.elapsed / probe.duration,
                )
            })
            .collect()
    }

    pub fn set_viewed_planet(&mut self, idx: usize) {
        if idx < self.planets.len() {
            self.viewed_planet_idx = idx;
        }
    }

    pub fn unified_scale(&self) -> f32 {
        (crate::voxel::PLANET_R + crate::voxel::SEA_LEVEL as f32 * crate::voxel::LAYER_H) / 12.5
    }

    pub fn unified_world_pos(&self, galaxy_pos: Vec3, time: f32) -> Vec3 {
        (galaxy_pos - self.planet_pos(self.viewed_planet_idx, time)) * self.unified_scale()
    }

    pub fn unified_planet_pos(&self, idx: usize, time: f32) -> Vec3 {
        self.unified_world_pos(self.planet_pos(idx, time), time)
    }

    pub fn unified_ray_pick(
        &self,
        ray_origin: Vec3,
        ray_dir: Vec3,
        time: f32,
    ) -> Option<usize> {
        let dir = ray_dir.normalize_or(Vec3::ZERO);
        if dir == Vec3::ZERO {
            return None;
        }
        let scale = self.unified_scale();
        let mut closest: Option<(f32, usize)> = None;
        for (idx, planet) in self.planets.iter().enumerate() {
            let oc = ray_origin - self.unified_planet_pos(idx, time);
            let b = oc.dot(dir);
            let c = oc.length_squared() - (planet.planet_radius * scale * PICK_ASSIST).powi(2);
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
        self.planets[dest_idx].surveyed = true;
        self.planets[dest_idx].owner = Faction::Player;
        self.viewed_planet_idx = self.current_planet_idx();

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
            let color = if self.rivals_enabled
                && matches!(planet.owner, Faction::Solaris | Faction::Vesper)
            {
                let faction = planet.owner.color();
                [faction[0], faction[1], faction[2], 0.78]
            } else if selected == Some(idx) {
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
            let color = if self.rivals_enabled
                && matches!(planet.owner, Faction::Solaris | Faction::Vesper)
            {
                let faction = planet.owner.color();
                [faction[0], faction[1], faction[2], 0.88]
            } else if selected == Some(idx) {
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

    pub fn freighter_ships(&self, time: f32) -> Vec<FreighterShip> {
        let current_idx = self.current_planet_idx();
        self.planets
            .iter()
            .enumerate()
            .filter(|(_, planet)| {
                (planet.colonized
                    || (self.rivals_enabled && self.has_pact(planet.owner)))
                    && !planet.is_current
            })
            .map(|(idx, planet)| {
                let phase = (time * 0.055 + idx as f32 * 0.618).rem_euclid(2.0);
                let (t, direction) = if phase <= 1.0 {
                    (phase, 1.0)
                } else {
                    (2.0 - phase, -1.0)
                };
                let (pos, tangent) = flight_arc(
                    self.planet_pos(idx, time),
                    self.planet_pos(current_idx, time),
                    t,
                );
                let resource = crate::sim::Colony::biome_export_resource(planet.theme);
                let color = if self.rivals_enabled && self.has_pact(planet.owner) {
                    planet.owner.color()
                } else {
                    match resource {
                        crate::sim::economy::Resource::Planks => [0.55, 1.0, 0.65],
                        crate::sim::economy::Resource::IronIngot => [1.0, 0.48, 0.24],
                        crate::sim::economy::Resource::StoneBrick => [0.55, 0.72, 1.0],
                        crate::sim::economy::Resource::AetherCell => [0.75, 0.45, 1.0],
                        _ => [0.4, 0.95, 1.0],
                    }
                };
                FreighterShip {
                    from_idx: idx,
                    to_idx: current_idx,
                    pos,
                    forward: tangent * direction,
                    color,
                    resource_name: resource.name(),
                }
            })
            .collect()
    }

    pub fn build_trade_and_preview_lines(
        &self,
        time: f32,
        preview_dest: Option<usize>,
        dyson_nodes: u32,
    ) -> Vec<OrbitVertex> {
        let mut vertices = Vec::new();
        let current_idx = self.current_planet_idx();
        for (idx, planet) in self.planets.iter().enumerate() {
            if (!planet.colonized
                && !(self.rivals_enabled && self.has_pact(planet.owner)))
                || idx == current_idx
            {
                continue;
            }
            let lane_color = if self.rivals_enabled && self.has_pact(planet.owner) {
                let faction = planet.owner.color();
                [faction[0], faction[1], faction[2], 0.88]
            } else {
                [0.20, 0.95, 0.92, 0.88]
            };
            push_dashed_arc(
                &mut vertices,
                self.planet_pos(idx, time),
                self.planet_pos(current_idx, time),
                lane_color,
            );
        }
        if let Some(dest_idx) = preview_dest
            && dest_idx != current_idx
            && dest_idx < self.planets.len()
        {
            push_dashed_arc(
                &mut vertices,
                self.planet_pos(current_idx, time),
                self.planet_pos(dest_idx, time),
                [1.0, 0.78, 0.20, 1.0],
            );
        }
        for probe in &self.probes {
            push_dashed_arc(
                &mut vertices,
                self.planet_pos(probe.from_idx, time),
                self.planet_pos(probe.to_idx, time),
                [0.25, 0.95, 1.0, 0.85],
            );
        }
        if dyson_nodes > 0 {
            let built = dyson_nodes.min(crate::sim::Colony::DYSON_MAX_NODES);
            for node in 0..crate::sim::Colony::DYSON_MAX_NODES {
                let (ring_start, slots, _) = dyson_ring(node);
                let next = if node == ring_start + slots - 1 {
                    ring_start
                } else {
                    node + 1
                };
                let start = dyson_ring_point(self, node, time).0;
                let end = dyson_ring_point(self, next, time).0;
                let color = if node < built {
                    match node / 12 {
                        0 => [1.0, 0.76, 0.24, 0.95],
                        1 => [0.30, 0.94, 0.82, 0.95],
                        _ => [0.25, 0.66, 1.0, 0.95],
                    }
                } else {
                    [0.20, 0.65, 0.80, 0.16]
                };
                vertices.push(OrbitVertex {
                    pos: start.to_array(),
                    color,
                });
                vertices.push(OrbitVertex {
                    pos: end.to_array(),
                    color,
                });
            }
        }
        vertices
    }

    pub fn dyson_node_transforms(
        &self,
        time: f32,
        dyson_nodes: u32,
    ) -> Vec<(Vec3, Vec3)> {
        (0..dyson_nodes.min(crate::sim::Colony::DYSON_MAX_NODES))
            .map(|node| dyson_ring_point(self, node, time))
            .collect()
    }
}

fn flight_arc(start: Vec3, end: Vec3, t: f32) -> (Vec3, Vec3) {
    let t = t.clamp(0.0, 1.0);
    let control = (start + end) * 0.5 + Vec3::Y * (12.0 + start.distance(end) * 0.22);
    let u = 1.0 - t;
    let pos = start * (u * u) + control * (2.0 * u * t) + end * (t * t);
    let tangent = ((control - start) * (2.0 * u) + (end - control) * (2.0 * t))
        .normalize_or(Vec3::Z);
    (pos, tangent)
}

fn dyson_ring(node: u32) -> (u32, u32, f32) {
    match node {
        0..=11 => (0, 12, 0.0),
        12..=17 => (12, 6, 52.0f32.to_radians()),
        _ => (18, 6, -52.0f32.to_radians()),
    }
}

fn dyson_ring_point(system: &GalaxySystem, node: u32, time: f32) -> (Vec3, Vec3) {
    let (ring_start, slots, inclination) = dyson_ring(node);
    let angle = (node - ring_start) as f32 / slots as f32 * std::f32::consts::TAU
        + time * 0.08;
    let (sin_a, cos_a) = angle.sin_cos();
    let (sin_i, cos_i) = inclination.sin_cos();
    let radius = system.star_radius * 1.65;
    let pos = Vec3::new(
        radius * cos_a,
        radius * sin_a * sin_i,
        radius * sin_a * cos_i,
    );
    let tangent = Vec3::new(-sin_a, cos_a * sin_i, cos_a * cos_i).normalize();
    (pos, tangent)
}

fn push_dashed_arc(
    vertices: &mut Vec<OrbitVertex>,
    start: Vec3,
    end: Vec3,
    color: [f32; 4],
) {
    let mut previous = start;
    for segment in 1..=ORBIT_SEGMENTS {
        let next = flight_arc(start, end, segment as f32 / ORBIT_SEGMENTS as f32).0;
        if segment % 2 == 1 {
            vertices.push(OrbitVertex {
                pos: previous.to_array(),
                color,
            });
            vertices.push(OrbitVertex {
                pos: next.to_array(),
                color,
            });
        }
        previous = next;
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

#[allow(dead_code)]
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
    fn observer_probes_survey_uncharted_planets() {
        let mut system = system();
        assert!(system.planets[0].surveyed);
        assert!(system.planets.iter().skip(1).all(|planet| !planet.surveyed));

        let name = system.launch_observer(1).expect("launch observer");
        assert_eq!(system.probes.len(), 1);
        assert_eq!(system.probe_en_route(1), Some(0.0));
        let positions = system.probe_positions(3.0);
        assert_eq!(positions.len(), 1);
        assert!(positions[0].0.is_finite() && positions[0].1.is_finite());

        let completed = system.tick_probes(7.5);
        assert_eq!(completed, vec![(1, name)]);
        assert!(system.planets[1].surveyed);
        assert!(system.probes.is_empty());
    }

    #[test]
    fn observer_probe_lifecycle_surveys_target_and_blocks_duplicates() {
        let mut system = system();
        system.launch_observer(1).expect("launch observer");

        let duplicate = system.launch_observer(1);
        assert!(duplicate.is_err());
        assert_eq!(system.probes.len(), 1);

        let completed = system.tick_probes(7.0);
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].0, 1);
        assert!(system.planets[1].surveyed);
        assert!(system.probes.is_empty());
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

    #[test]
    fn freighters_trade_lanes_and_dyson_geometry() {
        let mut system = system();
        assert!(system.freighter_ships(0.0).is_empty());
        assert!(system.build_trade_and_preview_lines(0.0, None, 0).is_empty());
        system.mark_colonized_and_switch(2);
        system.mark_colonized_and_switch(3);
        let ships = system.freighter_ships(4.0);
        assert_eq!(ships.len(), 2);
        assert!(ships.iter().all(|ship| ship.forward.length() > 0.99));
        assert!(!system.build_trade_and_preview_lines(4.0, Some(4), 0).is_empty());
        let dyson_lines = system.build_trade_and_preview_lines(4.0, None, 12);
        assert!(dyson_lines.iter().any(|vertex| vertex.color[3] < 0.5));

        let nodes = system.dyson_node_transforms(4.0, 30);
        assert_eq!(nodes.len(), 24);
        for (position, tangent) in nodes {
            assert!((position.length() - system.star_radius * 1.65).abs() < 0.001);
            assert!((tangent.length() - 1.0).abs() < 0.001);
        }
    }

    #[test]
    fn dyson_sphere_uses_three_rings_and_wraps_each_ring() {
        let system = system();
        let time = 4.0;
        let nodes = system.dyson_node_transforms(time, 24);
        assert_eq!(nodes.len(), 24);

        for (start, slots, inclination) in [
            (0, 12, 0.0),
            (12, 6, 52.0f32.to_radians()),
            (18, 6, -52.0f32.to_radians()),
        ] {
            let (sin_i, cos_i) = inclination.sin_cos();
            for node in start..start + slots {
                let (position, tangent) = nodes[node as usize];
                assert_eq!(dyson_ring(node), (start, slots, inclination));
                assert!(position.y * cos_i - position.z * sin_i < 0.001);
                assert!(position.y * cos_i - position.z * sin_i > -0.001);
                assert!(position.dot(tangent).abs() < 0.001);
            }
        }

        let lines = system.build_trade_and_preview_lines(time, None, 24);
        assert_eq!(lines.len(), 48);
        for (node, segment) in lines.as_chunks::<2>().0.iter().enumerate() {
            let node = node as u32;
            let (ring_start, slots, _) = dyson_ring(node);
            let next = if node == ring_start + slots - 1 {
                ring_start
            } else {
                node + 1
            };
            assert_eq!(segment[0].pos, nodes[node as usize].0.to_array());
            assert_eq!(segment[1].pos, nodes[next as usize].0.to_array());
        }
    }

    #[test]
    fn rival_factions_diplomacy_and_annexation() {
        let mut system = system();
        assert!(!system.rivals_enabled);
        system.rivals_enabled = true;
        assert_eq!(system.planets[5].owner, Faction::Solaris);
        assert_eq!(system.planets[6].owner, Faction::Vesper);

        assert_eq!(system.rival_tick(400).as_deref(), Some(
            "Solaris Concord launched Dyson Collector #2/24"
        ));
        assert_eq!(system.solaris_dyson, 2);
        assert_eq!(system.vesper_dyson, 1);
        system.rivals_enabled = false;
        assert_eq!(system.rival_tick(800), None);
        assert_eq!(system.vesper_dyson, 1);
        system.rivals_enabled = true;

        system.set_pact(Faction::Solaris, true);
        let ships = system.freighter_ships(0.0);
        assert_eq!(ships.len(), 1);
        assert_eq!(ships[0].from_idx, 5);

        assert!(system.annex_rival_planet(5).is_ok());
        assert_eq!(system.planets[5].owner, Faction::Player);
        assert!(system.planets[5].colonized);
    }

    #[test]
    fn rival_expansion_and_bounty_fulfillment_work_deterministically() {
        use crate::sim::economy::{DeepMineral, Resource};

        let mut system = system();
        system.rivals_enabled = true;
        let neutral_before = system
            .planets
            .iter()
            .filter(|planet| !planet.colonized && planet.owner == Faction::Neutral)
            .count();
        assert!(system.rival_tick(600).unwrap().contains("claimed"));
        let neutral_after = system
            .planets
            .iter()
            .filter(|planet| !planet.colonized && planet.owner == Faction::Neutral)
            .count();
        assert_eq!(neutral_after, neutral_before - 1);
        assert!(neutral_after >= 2);

        assert_eq!(
            system.rival_tick(200).as_deref(),
            Some("SOL posted trade bounty: 12 Ingots")
        );
        let bounty = system.active_bounty.clone().unwrap();
        assert_eq!(bounty.faction, Faction::Solaris);
        assert_eq!(bounty.request_resource, Resource::IronIngot);
        assert_eq!(bounty.request_amount, 12);
        assert_eq!(bounty.expires_tick, 700);

        let mut colony = crate::sim::Colony::new(42);
        assert!(system.fulfill_bounty(&mut colony).is_err());
        assert!(system.active_bounty.is_some());
        colony.stockpile.add(Resource::IronIngot, 12);
        let message = system.fulfill_bounty(&mut colony).unwrap();
        assert_eq!(message, "Bounty complete! +3 Titanium +40 Sci");
        assert_eq!(colony.stockpile.get(Resource::IronIngot), 0);
        assert_eq!(colony.stockpile.get_deep(DeepMineral::Titanium), 3);
        assert_eq!(colony.tech.progress, 40);
        assert!(system.active_bounty.is_none());
    }

    #[test]
    fn camera_projection_rejects_points_behind_view() {
        let camera = GalaxyCamera::default();
        let viewport = [1600.0, 900.0];
        let center = camera.project_to_screen(camera.focus, viewport).unwrap();
        assert!((center[0] - 800.0).abs() < 0.001);
        assert!((center[1] - 450.0).abs() < 0.001);
        let behind = camera.eye() + (camera.eye() - camera.focus).normalize() * 10.0;
        assert_eq!(camera.project_to_screen(behind, viewport), None);
    }
}
