//! M11 TILE A* pathfinding on the 360° cube-sphere surface: bots walk land
//! tiles (height >= SEA_LEVEL) via `step_tile` — cube-face seams and poles
//! included — and cross oceans ONLY where a Road tile bridges them. Roads
//! also make every paved tile passable.
//!
//! M17 1A: off-road movement is STRICTLY FLAT (`Δh == 0`) — see
//! [`NavLayers`]/[`walk_elevation`]/[`can_step`]: paved Roads carry an
//! explicit deck elevation (`deck_h`) so they span oceans AND valleys as
//! flat viaducts; `Building::Ramp` tiles bridge a 1-voxel step; tunnel
//! floors bore straight through mountains. The legacy [`Pathfinder`] API
//! keeps its old permissive semantics for existing callers/tests; the new
//! `find_path_nav` / `find_path_to_reach_nav` / `greedy_step_toward_nav`
//! are the flat-only entry points.
//!
//! Stability rule: `find_path` NEVER panics on a bad start — it nudges the
//! start to the nearest adjacent passable tile, or returns `None`.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::voxel::block::Block;
use crate::voxel::{Face, SEA_LEVEL, TileCoord, World, FACE_N, step_tile};

/// Read-only surface data used by planning. `World` implements this physical
/// view; `KnowledgeWorld` implements the discovery-filtered view.
pub trait Surface {
    fn height(&self, t: TileCoord) -> u8;
    fn surface_block(&self, t: TileCoord) -> Block;
    fn is_water(&self, t: TileCoord) -> bool {
        self.height(t) < SEA_LEVEL
    }
    fn is_underground_excavated(&self, _t: TileCoord, _depth: u8) -> bool {
        false
    }
}

impl Surface for World {
    fn height(&self, t: TileCoord) -> u8 {
        World::height(self, t)
    }
    fn surface_block(&self, t: TileCoord) -> Block {
        World::surface_block(self, t)
    }
    fn is_water(&self, t: TileCoord) -> bool {
        World::is_water(self, t)
    }
    fn is_underground_excavated(&self, t: TileCoord, depth: u8) -> bool {
        World::is_underground_excavated(self, t, depth)
    }
}

/// A planning snapshot containing data only for discovered tiles. Unknown
/// tiles are deliberately represented as ocean and have no infrastructure.
#[derive(Clone, Debug)]
pub struct KnowledgeWorld {
    heights: Vec<u8>,
    surfaces: Vec<Block>,
    known: Vec<bool>,
    underground_excavated: FxHashSet<(TileCoord, u8)>,
}

impl KnowledgeWorld {
    pub fn new(world: &World, discovered: &[u8]) -> Self {
        let mut heights = vec![0; world.heights.len()];
        let mut surfaces = vec![Block::Water; world.heights.len()];
        let mut known = vec![false; world.heights.len()];
        for face in Face::ALL {
            for u in 0..FACE_N {
                for v in 0..FACE_N {
                    let t = TileCoord::new(face, u, v);
                    let idx = t.index();
                    if discovered.get(idx).copied().unwrap_or(0)
                        >= crate::sim::DISCOVERED_KNOWN_THRESHOLD
                    {
                        heights[idx] = world.height(t);
                        surfaces[idx] = world.surface_block(t);
                        known[idx] = true;
                    }
                }
            }
        }
        let underground_excavated = world
            .underground
            .overrides
            .iter()
            .filter(|((t, _), cell)| {
                matches!(cell, crate::voxel::UndergroundCell::Excavated { .. })
                    && discovered.get(t.index()).copied().unwrap_or(0)
                        >= crate::sim::DISCOVERED_KNOWN_THRESHOLD
            })
            .map(|(&(t, depth), _)| (t, depth))
            .collect();
        Self {
            heights,
            surfaces,
            known,
            underground_excavated,
        }
    }

    pub fn is_known(&self, t: TileCoord) -> bool {
        self.known.get(t.index()).copied().unwrap_or(false)
    }
}

impl Surface for KnowledgeWorld {
    fn height(&self, t: TileCoord) -> u8 {
        self.heights.get(t.index()).copied().unwrap_or(0)
    }
    fn surface_block(&self, t: TileCoord) -> Block {
        self.surfaces.get(t.index()).copied().unwrap_or(Block::Water)
    }
    fn is_underground_excavated(&self, t: TileCoord, depth: u8) -> bool {
        self.underground_excavated.contains(&(t, depth))
    }
}

/// Infrastructure navigation, with the same step rules as `NavLayers`.
pub trait Navigation {
    fn road_deck(&self, t: TileCoord) -> Option<u8>;
    fn has_ramp(&self, t: TileCoord) -> bool;
    fn tunnel_floor(&self, t: TileCoord) -> Option<u8>;
    fn has_paved(&self) -> bool;
    fn has_mine_shaft(&self, _t: TileCoord) -> bool {
        false
    }
    fn core_tunnel_targets(&self, _t: TileCoord, _out: &mut Vec<TileCoord>) {}
    fn core_tunnel_pairs(&self) -> &[(TileCoord, TileCoord)] {
        &[]
    }
}

/// Land tile (bots stand/walk on the surface ground).
pub fn standable(world: &World, t: TileCoord) -> bool {
    world.height(t) >= SEA_LEVEL
}

/// Paved Road expressway speed (tiles per tick) — 10x..37.5x faster than
/// walking off-road across terrain (see `Block::move_speed`).
pub const ROAD_SPEED: f32 = 3.00;

/// M13: bot movement speed on tile `t` (tiles per tick): ROAD_SPEED when
/// paved, else the surface material's off-road speed.
pub fn tile_move_speed<S: Surface + ?Sized>(world: &S, t: TileCoord, on_road: bool) -> f32 {
    if on_road {
        ROAD_SPEED
    } else {
        world.surface_block(t).move_speed()
    }
}

/// M13: A* edge cost proportional to travel time (10 / speed, rounded):
/// Road = 4, Grass/Dirt = 25, Sand = 40, Stone/IronOre/AetherCore = 50,
/// Snow/Ice/Obsidian/Lava = 67. Bots thus route onto roads automatically.
#[cfg(test)]
pub fn step_cost(world: &World, t: TileCoord, on_road: bool) -> usize {
    ((10.0 / tile_move_speed(world, t, on_road)).round() as usize).max(1)
}

/// M15: affinity-scaled edge cost. On Road tiles the edge cost stays at the
/// LOW flat cost of 10; on off-road tiles the terrain penalty is scaled by
/// `(0.70 + 0.80 * road_affinity.clamp(0, 1))` so high-`road_affinity`
/// bots strongly hug paved roads & bridges (off-road inflated up to 1.5x)
/// while low-`road_affinity` bots discount off-road travel (down to 0.7x)
/// and cut straight cross-country.
pub fn step_cost_affine<S: Surface + ?Sized>(
    world: &S,
    t: TileCoord,
    on_road: bool,
    road_affinity: f32,
) -> usize {
    if on_road {
        10
    } else {
        let base = ((10.0 / tile_move_speed(world, t, false)).round() as usize).max(1);
        let scale = 0.70 + 0.80 * road_affinity.clamp(0.0, 1.0);
        ((base as f32 * scale).round() as usize).max(1)
    }
}

pub struct Pathfinder<'w> {
    pub world: &'w World,
    /// Paved Road tiles: passable over ocean (causeways) + speed bonus.
    pub roads: &'w HashSet<TileCoord>,
    pub max_nodes: usize,
}

impl Pathfinder<'_> {
    /// Bots can occupy this tile: land, or a Road (bridge/causeway).
    pub fn passable(&self, t: TileCoord) -> bool {
        standable(self.world, t) || self.roads.contains(&t)
    }
}

fn neighbors(pf: &Pathfinder, t: TileCoord, out: &mut Vec<TileCoord>) {
    out.clear();
    for (du, dv) in [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)] {
        let n = step_tile(t, du, dv);
        if pf.passable(n) {
            out.push(n);
        }
    }
}

/// M14 heuristic in TILE units (never `face_dist`'s `i64::MAX / 4` cross-face
/// sentinel): same-face Manhattan distance (the tightest lower bound for
/// 4-connected grids) or, across cube-sphere face seams, the spherical arc
/// length between the two tile centres expressed in tiles.
pub fn heuristic(a: TileCoord, b: TileCoord) -> usize {
    if a.face == b.face {
        let du = (a.u as i64 - b.u as i64).unsigned_abs();
        let dv = (a.v as i64 - b.v as i64).unsigned_abs();
        (du + dv) as usize
    } else {
        let dot = a.normal().dot(b.normal()).clamp(-1.0, 1.0);
        (dot.acos() * (crate::voxel::FACE_N as f32 / std::f32::consts::FRAC_PI_2)).round() as usize
    }
}

/// M15 heuristic weight: 10 = exact paved Road step cost when roads exist;
/// when NO roads exist on the planet yet, use the minimum possible off-road
/// step cost (Grass) so A* stays 100% admissible AND 15x faster!
fn h_weight(pf: &Pathfinder, road_affinity: f32) -> usize {
    if pf.roads.is_empty() {
        let grass_base = (10.0 / crate::voxel::block::Block::Grass.move_speed()).floor();
        let scale = 0.70 + 0.80 * road_affinity.clamp(0.0, 1.0);
        ((grass_base * scale).floor() as usize).max(10)
    } else {
        10
    }
}

/// Nudge a non-passable start to the nearest adjacent passable tile
/// (never panics). None only when nothing around the start is enterable.
fn nudge(pf: &Pathfinder, start: TileCoord) -> Option<TileCoord> {
    if pf.passable(start) {
        return Some(start);
    }
    let mut buf: Vec<TileCoord> = Vec::new();
    neighbors(pf, start, &mut buf);
    buf.into_iter().min_by_key(|c| heuristic(*c, start))
}

/// M15 A* core with an explicit road-affinity gene. Returns the path
/// (start…goal inclusive) or None when the node budget exhausts first.
fn find_path_affine(
    world: &World,
    start: TileCoord,
    goal: TileCoord,
    roads: &HashSet<TileCoord>,
    road_affinity: f32,
    max_nodes: usize,
) -> Option<Vec<TileCoord>> {
    let pf = Pathfinder {
        world,
        roads,
        max_nodes,
    };
    let start = nudge(&pf, start)?;
    if start == goal {
        return Some(vec![start]);
    }
    let w = h_weight(&pf, road_affinity);
    let mut open: BinaryHeap<Reverse<(usize, TileCoord)>> = BinaryHeap::new();
    let mut gscore: FxHashMap<TileCoord, usize> = FxHashMap::default();
    let mut came_from: FxHashMap<TileCoord, TileCoord> = FxHashMap::default();
    let mut closed: FxHashSet<TileCoord> = FxHashSet::default();
    gscore.insert(start, 0);
    open.push(Reverse((heuristic(start, goal) * w, start)));

    let mut buf: Vec<TileCoord> = Vec::new();
    while let Some(Reverse((_f, cur))) = open.pop() {
        if !closed.insert(cur) {
            continue;
        }
        if closed.len() > pf.max_nodes {
            return None;
        }
        if cur == goal {
            let mut path = vec![cur];
            let mut c = cur;
            while let Some(&p) = came_from.get(&c) {
                path.push(p);
                c = p;
            }
            path.reverse();
            return Some(path);
        }
        neighbors(&pf, cur, &mut buf);
        let gc = *gscore.get(&cur).unwrap_or(&usize::MAX);
        for nb in buf.iter().copied() {
            if closed.contains(&nb) {
                continue;
            }
            // M15: edge cost = road tiles flat 10, off-road terrain penalty
            // scaled by the bot's ROAD AFFINITY gene; heuristic scaled by
            // `h_weight` (consistent with the minimum step cost of 10).
            let g = gc + step_cost_affine(
                pf.world,
                nb,
                pf.roads.contains(&nb),
                road_affinity,
            );
            if g < *gscore.get(&nb).unwrap_or(&usize::MAX) {
                gscore.insert(nb, g);
                came_from.insert(nb, cur);
                open.push(Reverse((g + heuristic(nb, goal) * w, nb)));
            }
        }
    }
    None
}

/// M15 public entry: A* honoring a bot's ROAD AFFINITY gene (8_000-node
/// budget, same as the legacy `Pathfinder` usage in the bot AI).
#[cfg(test)]
pub fn find_path_with_affinity(
    world: &World,
    start: TileCoord,
    goal: TileCoord,
    roads: &HashSet<TileCoord>,
    road_affinity: f32,
) -> Option<Vec<TileCoord>> {
    find_path_affine(world, start, goal, roads, road_affinity, 8_000)
}

/// A* to the exact goal tile. Returns the path (start…goal inclusive) or None.
pub fn find_path(pf: &Pathfinder, start: TileCoord, goal: TileCoord) -> Option<Vec<TileCoord>> {
    find_path_affine(pf.world, start, goal, pf.roads, 0.5, pf.max_nodes)
}

/// M14 fallback step: the passable neighbour of `cur` that minimizes the
/// heuristic distance to `goal` (ties broken by the cheapest `step_cost`).
/// `None` only when no neighbour of `cur` is passable at all. Bots use this
/// to keep walking instead of freezing when A* exhausts its node budget.
#[cfg(test)]
pub fn greedy_step_toward(pf: &Pathfinder, cur: TileCoord, goal: TileCoord) -> Option<TileCoord> {
    let mut buf: Vec<TileCoord> = Vec::new();
    neighbors(pf, cur, &mut buf);
    buf.into_iter()
        .min_by_key(|nb| (heuristic(*nb, goal), step_cost(pf.world, *nb, pf.roads.contains(nb))))
}

// ---- M17: flat-only navigation layers (decks / ramps / tunnels) ----------

/// M17: colony infrastructure consulted by the strictly-flat movement rule.
/// Built once per tick from `Colony::road_decks`, ramp tiles and
/// `Colony::tunnels` so `pathfinding`, `sync_reachable` and `bot.rs` all
/// share ONE exact elevation/step rule.
pub struct NavLayers<'a> {
    /// Paved Road deck elevations (level roads + elevated viaduct bridges).
    pub road_decks: &'a HashMap<TileCoord, u8>,
    /// Tiles carrying a placed `Building::Ramp` (bridges |dh| == 1 steps).
    pub ramps: &'a HashSet<TileCoord>,
    /// Bored tunnel floor elevations (horizontal mountain bores).
    pub tunnels: &'a HashMap<TileCoord, u8>,
}

impl Navigation for NavLayers<'_> {
    fn road_deck(&self, t: TileCoord) -> Option<u8> {
        self.road_decks.get(&t).copied()
    }
    fn has_ramp(&self, t: TileCoord) -> bool {
        self.ramps.contains(&t)
    }
    fn tunnel_floor(&self, t: TileCoord) -> Option<u8> {
        self.tunnels.get(&t).copied()
    }
    fn has_paved(&self) -> bool {
        !self.road_decks.is_empty() || !self.ramps.is_empty() || !self.tunnels.is_empty()
    }
}

#[allow(dead_code)] // spec surface; exercised by tests.
pub struct NavWithShafts<'a, N: Navigation + ?Sized> {
    pub base: &'a N,
    pub shafts: &'a HashSet<TileCoord>,
}

impl<N: Navigation + ?Sized> Navigation for NavWithShafts<'_, N> {
    fn road_deck(&self, t: TileCoord) -> Option<u8> {
        self.base.road_deck(t)
    }
    fn has_ramp(&self, t: TileCoord) -> bool {
        self.base.has_ramp(t)
    }
    fn tunnel_floor(&self, t: TileCoord) -> Option<u8> {
        self.base.tunnel_floor(t)
    }
    fn has_paved(&self) -> bool {
        self.base.has_paved()
    }
    fn has_mine_shaft(&self, t: TileCoord) -> bool {
        self.shafts.contains(&t)
    }
}

#[allow(dead_code)] // spec surface; exercised by tests.
pub struct Nav3D<'a, N: Navigation + ?Sized> {
    pub base: &'a N,
    pub shafts: &'a HashSet<TileCoord>,
    pub core_tunnels: &'a [(TileCoord, TileCoord)],
}

impl<N: Navigation + ?Sized> Navigation for Nav3D<'_, N> {
    fn road_deck(&self, t: TileCoord) -> Option<u8> {
        self.base.road_deck(t)
    }
    fn has_ramp(&self, t: TileCoord) -> bool {
        self.base.has_ramp(t)
    }
    fn tunnel_floor(&self, t: TileCoord) -> Option<u8> {
        self.base.tunnel_floor(t)
    }
    fn has_paved(&self) -> bool {
        self.base.has_paved()
    }
    fn has_mine_shaft(&self, t: TileCoord) -> bool {
        self.shafts.contains(&t)
    }
    fn core_tunnel_targets(&self, t: TileCoord, out: &mut Vec<TileCoord>) {
        for &(a, b) in self.core_tunnels {
            if a == t {
                out.push(b);
            } else if b == t {
                out.push(a);
            }
        }
    }
    fn core_tunnel_pairs(&self) -> &[(TileCoord, TileCoord)] {
        self.core_tunnels
    }
}

/// Owned navigation data filtered at construction time. No hidden road,
/// ramp, or tunnel key is copied into the planning snapshot.
#[derive(Clone, Debug, Default)]
pub struct KnowledgeNav {
    road_decks: FxHashMap<TileCoord, u8>,
    ramps: FxHashSet<TileCoord>,
    tunnels: FxHashMap<TileCoord, u8>,
    mine_shafts: FxHashSet<TileCoord>,
    core_tunnels: Vec<(TileCoord, TileCoord)>,
}

impl KnowledgeNav {
    pub fn new(
        world: &KnowledgeWorld,
        road_decks: &HashMap<TileCoord, u8>,
        ramps: &HashSet<TileCoord>,
        tunnels: &HashMap<TileCoord, u8>,
    ) -> Self {
        let mut known = Self::default();
        for face in Face::ALL {
            for u in 0..FACE_N {
                for v in 0..FACE_N {
                    let t = TileCoord::new(face, u, v);
                    if !world.is_known(t) {
                        continue;
                    }
                    if let Some(&h) = road_decks.get(&t) {
                        known.road_decks.insert(t, h);
                    }
                    if ramps.contains(&t) {
                        known.ramps.insert(t);
                    }
                    if let Some(&h) = tunnels.get(&t) {
                        known.tunnels.insert(t, h);
                    }
                }
            }
        }
        known
    }

    pub fn with_mine_shafts(
        mut self,
        world: &KnowledgeWorld,
        shafts: &HashSet<TileCoord>,
    ) -> Self {
        for &t in shafts {
            if world.is_known(t) {
                self.mine_shafts.insert(t);
            }
        }
        self
    }

    pub fn with_core_tunnels(
        mut self,
        world: &KnowledgeWorld,
        tunnels: &[(TileCoord, TileCoord)],
    ) -> Self {
        self.core_tunnels = tunnels
            .iter()
            .copied()
            .filter(|&(a, b)| world.is_known(a) && world.is_known(b))
            .collect();
        self
    }
}

impl Navigation for KnowledgeNav {
    fn road_deck(&self, t: TileCoord) -> Option<u8> {
        self.road_decks.get(&t).copied()
    }
    fn has_ramp(&self, t: TileCoord) -> bool {
        self.ramps.contains(&t)
    }
    fn tunnel_floor(&self, t: TileCoord) -> Option<u8> {
        self.tunnels.get(&t).copied()
    }
    fn has_paved(&self) -> bool {
        !self.road_decks.is_empty() || !self.ramps.is_empty() || !self.tunnels.is_empty()
    }
    fn has_mine_shaft(&self, t: TileCoord) -> bool {
        self.mine_shafts.contains(&t)
    }
    fn core_tunnel_targets(&self, t: TileCoord, out: &mut Vec<TileCoord>) {
        for &(a, b) in &self.core_tunnels {
            if a == t {
                out.push(b);
            } else if b == t {
                out.push(a);
            }
        }
    }
    fn core_tunnel_pairs(&self) -> &[(TileCoord, TileCoord)] {
        &self.core_tunnels
    }
}

/// M17: the walkable elevation of a tile under the flat-only rule:
/// 1. tunnel floor (`floor_h < terrain_h` — bores straight through!),
/// 2. paved road deck (level road / viaduct over ocean or valley),
/// 3. ramp tile on dry land (its own terrain height),
/// 4. dry terrain (`height >= SEA_LEVEL && !is_water`),
/// 5. else not walkable at all.
pub fn walk_elevation<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    t: TileCoord,
    nav: &N,
) -> Option<u8> {
    if let Some(fh) = nav.tunnel_floor(t) {
        return Some(fh); // tunnel cuts through the mountain!
    }
    if let Some(dh) = nav.road_deck(t) {
        return Some(dh); // level road or elevated viaduct/bridge
    }
    if nav.has_ramp(t) && world.height(t) >= SEA_LEVEL {
        return Some(world.height(t));
    }
    if world.height(t) >= SEA_LEVEL && !world.is_water(t) {
        return Some(world.height(t));
    }
    None
}

/// M17: paved = road deck / ramp / tunnel — full `ROAD_SPEED` 3.00 + the
/// low 0.45x battery drain everywhere else in the sim.
pub fn is_paved<N: Navigation + ?Sized>(t: TileCoord, nav: &N) -> bool {
    nav.road_deck(t).is_some() || nav.has_ramp(t) || nav.tunnel_floor(t).is_some()
}

/// M17: the ONE step rule (M17 1A): strictly flat off-road (`ha == hb`);
/// ramps additionally bridge a 1-voxel step. Bots can NO LONGER climb up
/// or down un-ramped elevation changes.
pub fn can_step<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    a: TileCoord,
    b: TileCoord,
    nav: &N,
) -> bool {
    let (Some(ha), Some(hb)) =
        (walk_elevation(world, a, nav), walk_elevation(world, b, nav))
    else {
        return false;
    };
    if ha == hb {
        return true; // strictly flat step
    }
    (nav.has_ramp(a) || nav.has_ramp(b)) && ha.abs_diff(hb) <= 1
}

pub(crate) fn nav_passable<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    t: TileCoord,
    nav: &N,
) -> bool {
    walk_elevation(world, t, nav).is_some()
}

/// The 4 cardinal neighbours of `t` (M17 nav code filters by elevation).
pub(crate) fn neighbors_raw(t: TileCoord) -> [TileCoord; 4] {
    [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)].map(|(du, dv)| step_tile(t, du, dv))
}

/// M17 nav A* cost: paved tiles move at road speed (cost 10); off-road uses
/// the material-scaled grass cost with the bot's road-affinity gene.
fn nav_step_cost<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    t: TileCoord,
    nav: &N,
    road_affinity: f32,
) -> usize {
    if is_paved(t, nav) {
        10
    } else {
        step_cost_affine(world, t, false, road_affinity)
    }
}

fn h_weight_nav<N: Navigation + ?Sized>(nav: &N, road_affinity: f32) -> usize {
    let paved_any = nav.has_paved();
    if paved_any {
        10
    } else {
        let grass_base = (10.0 / crate::voxel::block::Block::Grass.move_speed()).floor();
        let scale = 0.70 + 0.80 * road_affinity.clamp(0.0, 1.0);
        ((grass_base * scale).floor() as usize).max(10)
    }
}

fn nudge_nav<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: TileCoord,
    goal: TileCoord,
    nav: &N,
) -> Option<TileCoord> {
    // M17: a passable start is kept as-is (nudging it toward the goal would
    // let blocked 1-voxel cliffs "pass" by teleporting onto the goal).
    if nav_passable(world, start, nav) {
        return Some(start);
    }
    let mut best: Option<(TileCoord, usize)> = None;
    for nb in neighbors_raw(start) {
        if !nav_passable(world, nb, nav) {
            continue;
        }
        let d = heuristic(nb, goal);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((nb, d));
        }
    }
    best.map(|(nb, _)| nb)
}

/// Shared M17 flat-only A*: `reach == true` succeeds as soon as
/// `heuristic(cur, goal) <= 1` (standing on `goal` OR a 4-connected
/// neighbour) — raised mineral voxels and blueprints are worked from an
/// adjacent flat tile.
///
/// Uses adaptive heuristic weighting on long cross-face planetary trips
/// (`heuristic > 20`) plus a fast weighted-A* fallback (`w = 50`, 14k budget)
/// so bots on Day 30+ NEVER stall `Idle` when their nearest forest or highway
/// frontier is 60–120 tiles away across the globe!
fn astar_nav<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: TileCoord,
    goal: TileCoord,
    nav: &N,
    road_affinity: f32,
    max_nodes: usize,
    reach: bool,
) -> Option<Vec<TileCoord>> {
    let start = nudge_nav(world, start, goal, nav)?;
    if start == goal || (reach && heuristic(start, goal) <= 1) {
        return Some(vec![start]);
    }
    let base_w = h_weight_nav(nav, road_affinity);
    let dist = heuristic(start, goal);
    let w1 = if dist > 20 { (base_w * 2).max(24) } else { base_w };
    if let Some(p) = astar_nav_once(world, start, goal, nav, road_affinity, w1, max_nodes, reach) {
        return Some(p);
    }
    // Fast weighted-A* fallback for long planetary bridge/continent detours
    // (still strictly flat-only `can_step` and still strongly prefers roads!).
    astar_nav_once(
        world,
        start,
        goal,
        nav,
        road_affinity,
        50,
        max_nodes.max(14_000),
        reach,
    )
}

#[allow(clippy::too_many_arguments)]
fn astar_nav_once<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: TileCoord,
    goal: TileCoord,
    nav: &N,
    road_affinity: f32,
    w: usize,
    max_nodes: usize,
    reach: bool,
) -> Option<Vec<TileCoord>> {
    let mut open: BinaryHeap<Reverse<(usize, TileCoord)>> = BinaryHeap::new();
    let mut gscore: FxHashMap<TileCoord, usize> = FxHashMap::default();
    let mut came_from: FxHashMap<TileCoord, TileCoord> = FxHashMap::default();
    let mut closed: FxHashSet<TileCoord> = FxHashSet::default();
    gscore.insert(start, 0);
    open.push(Reverse((heuristic(start, goal) * w, start)));
    let mut reached: Option<TileCoord> = None;
    while let Some(Reverse((_f, cur))) = open.pop() {
        if !closed.insert(cur) {
            continue;
        }
        if closed.len() > max_nodes {
            return None;
        }
        if reach {
            if heuristic(cur, goal) <= 1 {
                reached = Some(cur);
                break;
            }
        } else if cur == goal {
            reached = Some(cur);
            break;
        }
        let gc = *gscore.get(&cur).unwrap_or(&usize::MAX);
        for nb in neighbors_raw(cur) {
            if closed.contains(&nb) || !can_step(world, cur, nb, nav) {
                continue;
            }
            let g = gc + nav_step_cost(world, nb, nav, road_affinity);
            if g < *gscore.get(&nb).unwrap_or(&usize::MAX) {
                gscore.insert(nb, g);
                came_from.insert(nb, cur);
                open.push(Reverse((g + heuristic(nb, goal) * w, nb)));
            }
        }
    }
    let reached = reached?;
    let mut path = vec![reached];
    let mut cur = reached;
    while let Some(&prev) = came_from.get(&cur) {
        path.push(prev);
        cur = prev;
    }
    path.reverse();
    Some(path)
}

/// M17: full flat-only A* path (empty nav == strictly flat terrain).
#[allow(dead_code)] // spec surface; exercised by tests.
pub fn find_path_nav<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: TileCoord,
    goal: TileCoord,
    nav: &N,
    road_affinity: f32,
) -> Option<Vec<TileCoord>> {
    astar_nav(world, start, goal, nav, road_affinity, 8_000, false)
}

/// M17: flat-only reach path — succeeds when the walker can stand on `goal`
/// or any 4-connected neighbour of it (mineral voxels + blueprints are
/// worked from adjacent flat ground).
pub fn find_path_to_reach_nav<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: TileCoord,
    goal: TileCoord,
    nav: &N,
    road_affinity: f32,
    max_nodes: usize,
) -> Option<Vec<TileCoord>> {
    astar_nav(world, start, goal, nav, road_affinity, max_nodes, true)
}

/// M17: greedy flat-only step toward `goal` (never worse than standing
/// still on walkable terrain).
#[allow(dead_code)] // spec surface; exercised by tests.
pub fn greedy_step_toward_nav<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    cur: TileCoord,
    goal: TileCoord,
    nav: &N,
) -> Option<TileCoord> {
    if cur == goal {
        return None;
    }
    let mut best: Option<(TileCoord, usize)> = None;
    for nb in neighbors_raw(cur) {
        if !can_step(world, cur, nb, nav) {
            continue;
        }
        let d = heuristic(nb, goal);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((nb, d));
        }
    }
    best.map(|(nb, _)| nb)
}

pub const UNDERGROUND_STEP_COST: usize = 10;
pub const SHAFT_STEP_COST: usize = 10;
pub const UNDERGROUND_SPEED: f32 = 2.50;

pub fn heuristic_3d(a: (TileCoord, u8), b: (TileCoord, u8)) -> usize {
    heuristic(a.0, b.0) + a.1.abs_diff(b.1) as usize
}

pub fn in_reach_3d(a: (TileCoord, u8), b: (TileCoord, u8)) -> bool {
    a.1 == b.1 && heuristic(a.0, b.0) <= 1
}

pub fn is_passable_3d<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    pos: (TileCoord, u8),
    nav: &N,
) -> bool {
    match pos.1 {
        0 => nav_passable(world, pos.0, nav),
        1..=crate::voxel::MAX_UNDERGROUND_DEPTH => {
            nav.has_mine_shaft(pos.0) || world.is_underground_excavated(pos.0, pos.1)
        }
        _ => false,
    }
}

pub fn can_step_3d<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    a: (TileCoord, u8),
    b: (TileCoord, u8),
    nav: &N,
) -> bool {
    if a.1 == 0 && b.1 == 0 {
        a.0 != b.0 && neighbors_raw(a.0).contains(&b.0) && can_step(world, a.0, b.0, nav)
    } else if a.1 == b.1
        && (1..=crate::voxel::MAX_UNDERGROUND_DEPTH).contains(&a.1)
    {
        a.0 != b.0
            && neighbors_raw(a.0).contains(&b.0)
            && is_passable_3d(world, a, nav)
            && is_passable_3d(world, b, nav)
    } else if a.0 == b.0 && a.1.abs_diff(b.1) == 1 {
        nav.has_mine_shaft(a.0)
            && is_passable_3d(world, a, nav)
            && is_passable_3d(world, b, nav)
    } else {
        a.1 == crate::voxel::MAX_UNDERGROUND_DEPTH
            && b.1 == crate::voxel::MAX_UNDERGROUND_DEPTH
            && nav.has_mine_shaft(a.0)
            && nav.has_mine_shaft(b.0)
            && nav
                .core_tunnel_pairs()
                .iter()
                .any(|&(x, y)| (x == a.0 && y == b.0) || (x == b.0 && y == a.0))
    }
}

pub fn neighbors_3d<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    cur: (TileCoord, u8),
    nav: &N,
    out: &mut Vec<(TileCoord, u8)>,
) {
    out.clear();
    if cur.1 == 0 {
        for nb in neighbors_raw(cur.0) {
            if can_step(world, cur.0, nb, nav) {
                out.push((nb, 0));
            }
        }
    } else if cur.1 <= crate::voxel::MAX_UNDERGROUND_DEPTH {
        for nb in neighbors_raw(cur.0) {
            if is_passable_3d(world, (nb, cur.1), nav) {
                out.push((nb, cur.1));
            }
        }
    }
    if nav.has_mine_shaft(cur.0) {
        if cur.1 > 0 && is_passable_3d(world, (cur.0, cur.1 - 1), nav) {
            out.push((cur.0, cur.1 - 1));
        }
        if cur.1 < crate::voxel::MAX_UNDERGROUND_DEPTH
            && is_passable_3d(world, (cur.0, cur.1 + 1), nav)
        {
            out.push((cur.0, cur.1 + 1));
        }
        if cur.1 == crate::voxel::MAX_UNDERGROUND_DEPTH {
            let mut portals = Vec::new();
            nav.core_tunnel_targets(cur.0, &mut portals);
            for partner in portals {
                if nav.has_mine_shaft(partner) {
                    out.push((partner, crate::voxel::MAX_UNDERGROUND_DEPTH));
                }
            }
        }
    }
}

pub const CORE_EXPRESS_STEP_COST: usize = 30;

fn h_3d_with_portals<N: Navigation + ?Sized>(
    pos: (TileCoord, u8),
    goal: (TileCoord, u8),
    nav: &N,
    w: usize,
) -> usize {
    let mut best = heuristic_3d(pos, goal) * w;
    for &(a, b) in nav.core_tunnel_pairs() {
        let d = crate::voxel::MAX_UNDERGROUND_DEPTH;
        let via_ab = heuristic_3d(pos, (a, d)) * w
            + CORE_EXPRESS_STEP_COST
            + heuristic_3d((b, d), goal) * w;
        let via_ba = heuristic_3d(pos, (b, d)) * w
            + CORE_EXPRESS_STEP_COST
            + heuristic_3d((a, d), goal) * w;
        best = best.min(via_ab).min(via_ba);
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn astar_3d<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: (TileCoord, u8),
    goal: (TileCoord, u8),
    nav: &N,
    road_affinity: f32,
    max_nodes: usize,
    reach: bool,
) -> Option<Vec<(TileCoord, u8)>> {
    let start = if is_passable_3d(world, start, nav) {
        start
    } else if start.1 == 0 {
        (nudge_nav(world, start.0, goal.0, nav)?, 0)
    } else {
        return None;
    };
    if start == goal || (reach && in_reach_3d(start, goal)) {
        return Some(vec![start]);
    }
    let w = UNDERGROUND_STEP_COST.min(SHAFT_STEP_COST);
    let mut open: BinaryHeap<Reverse<(usize, (TileCoord, u8))>> = BinaryHeap::new();
    let mut gscore: FxHashMap<(TileCoord, u8), usize> = FxHashMap::default();
    let mut came_from: FxHashMap<(TileCoord, u8), (TileCoord, u8)> = FxHashMap::default();
    let mut closed: FxHashSet<(TileCoord, u8)> = FxHashSet::default();
    gscore.insert(start, 0);
    open.push(Reverse((h_3d_with_portals(start, goal, nav, w), start)));

    let mut buf = Vec::new();
    while let Some(Reverse((_f, cur))) = open.pop() {
        if !closed.insert(cur) {
            continue;
        }
        if closed.len() > max_nodes {
            return None;
        }
        if (reach && in_reach_3d(cur, goal)) || (!reach && cur == goal) {
            let mut path = vec![cur];
            let mut node = cur;
            while let Some(&prev) = came_from.get(&node) {
                path.push(prev);
                node = prev;
            }
            path.reverse();
            return Some(path);
        }
        neighbors_3d(world, cur, nav, &mut buf);
        let gc = *gscore.get(&cur).unwrap_or(&usize::MAX);
        for nb in buf.iter().copied() {
            if closed.contains(&nb) {
                continue;
            }
            let step = if cur.1 == crate::voxel::MAX_UNDERGROUND_DEPTH
                && nb.1 == crate::voxel::MAX_UNDERGROUND_DEPTH
                && cur.0 != nb.0
                && !neighbors_raw(cur.0).contains(&nb.0)
            {
                CORE_EXPRESS_STEP_COST
            } else if cur.1 != nb.1 {
                SHAFT_STEP_COST
            } else if nb.1 >= 1 {
                UNDERGROUND_STEP_COST
            } else {
                nav_step_cost(world, nb.0, nav, road_affinity)
            };
            let g = gc + step;
            if g < *gscore.get(&nb).unwrap_or(&usize::MAX) {
                gscore.insert(nb, g);
                came_from.insert(nb, cur);
                open.push(Reverse((g + h_3d_with_portals(nb, goal, nav, w), nb)));
            }
        }
    }
    None
}

pub fn find_path_3d<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: (TileCoord, u8),
    goal: (TileCoord, u8),
    nav: &N,
    road_affinity: f32,
    max_nodes: usize,
) -> Option<Vec<(TileCoord, u8)>> {
    astar_3d(world, start, goal, nav, road_affinity, max_nodes, false)
}

pub fn find_path_to_reach_3d<S: Surface + ?Sized, N: Navigation + ?Sized>(
    world: &S,
    start: (TileCoord, u8),
    goal: (TileCoord, u8),
    nav: &N,
    road_affinity: f32,
    max_nodes: usize,
) -> Option<Vec<(TileCoord, u8)>> {
    astar_3d(world, start, goal, nav, road_affinity, max_nodes, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::{Face, TileCoord};

    fn t(face: Face, u: u32, v: u32) -> TileCoord {
        TileCoord::new(face, u, v)
    }

    #[test]
    fn standable_is_land_not_ocean() {
        let mut w = World::new(1);
        w.set_height(t(Face::PosY, 10, 10), 8); // land
        w.set_height(t(Face::PosY, 11, 10), 2); // ocean
        w.set_height(t(Face::PosY, 12, 10), SEA_LEVEL); // beach = land
        assert!(standable(&w, t(Face::PosY, 10, 10)));
        assert!(!standable(&w, t(Face::PosY, 11, 10)));
        assert!(standable(&w, t(Face::PosY, 12, 10)));
    }

    #[test]
    fn roads_bridge_ocean() {
        let mut w = World::new(1);
        for u in 10..14 {
            w.set_height(t(Face::PosY, u, 10), 8);
        }
        w.set_height(t(Face::PosY, 20, 10), 8); // far island
        let mut roads = HashSet::new();
        for u in 14..20 {
            roads.insert(t(Face::PosY, u, 10)); // causeway bridge across ocean gap
        }
        let pf = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 100_000,
        };
        // Without the road: ocean gap blocks.
        let no_roads = HashSet::new();
        let pf0 = Pathfinder {
            world: &w,
            roads: &no_roads,
            max_nodes: 100_000,
        };
        assert!(find_path(&pf0, t(Face::PosY, 10, 10), t(Face::PosY, 20, 10)).is_none());
        // With it: the paved tile is passable => path exists.
        let p = find_path(&pf, t(Face::PosY, 10, 10), t(Face::PosY, 20, 10)).expect("road bridges");
        assert_eq!(p[0], t(Face::PosY, 10, 10));
        assert_eq!(p[p.len() - 1], t(Face::PosY, 20, 10));
        assert!(p.contains(&t(Face::PosY, 15, 10)));
    }

    #[test]
    fn path_crosses_cube_face_seams() {
        // Flatten a corridor on +Y toward the +Z edge, then require a path
        // from deep on +Y to a tile on +Z (only possible via step_tile).
        let mut w = World::new(1);
        for f in [Face::PosY, Face::PosZ] {
            for u in 0..64 {
                for v in 0..64 {
                    let h = w.height(t(f, u, v));
                    if h < SEA_LEVEL {
                        w.set_height(t(f, u, v), SEA_LEVEL + 1);
                    }
                }
            }
        }
        let roads = HashSet::new();
        let pf = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 200_000,
        };
        let p = find_path(&pf, t(Face::PosY, 32, 32), t(Face::PosZ, 32, 40))
            .expect("seam-crossing path");
        assert_eq!(p[0], t(Face::PosY, 32, 32));
        assert_eq!(p[p.len() - 1], t(Face::PosZ, 32, 40));
        // Consecutive tiles are 4-connected neighbors (including across seams).
        for w1 in p.windows(2) {
            let adj = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(du, dv)| crate::voxel::step_tile(w1[0], du, dv) == w1[1]);
            assert!(adj, "path jump: {:?} -> {:?}", w1[0], w1[1]);
        }
    }

    #[test]
    fn bad_start_never_panics_and_nudges_to_land() {
        let mut w = World::new(1);
        for u in 0..64 {
            for v in 0..64 {
                w.set_height(t(Face::PosY, u, v), 8);
            }
        }
        w.set_height(t(Face::PosY, 20, 20), 2); // ocean pocket
        let roads = HashSet::new();
        let pf = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 100_000,
        };
        // Start on ocean: nudged to an adjacent land tile.
        let p = find_path(&pf, t(Face::PosY, 20, 20), t(Face::PosY, 22, 20)).expect("nudged");
        assert!(standable(&w, p[0]));
        // Island of ocean everywhere else: unreachable => None.
        let mut w2 = World::new(1);
        w2.set_height(t(Face::PosY, 32, 32), 8);
        let pf2 = Pathfinder {
            world: &w2,
            roads: &roads,
            max_nodes: 100_000,
        };
        assert!(find_path(&pf2, t(Face::PosY, 32, 32), t(Face::PosY, 40, 32)).is_none());
    }

    /// M13: per-material step costs (10 / move_speed, rounded).
    #[test]
    fn step_costs_match_travel_times() {
        let mut w = World::new(1);
        for u in 0..64 {
            for v in 0..64 {
                w.set_height(t(Face::PosY, u, v), 8);
            }
        }
        let grass = t(Face::PosY, 10, 10);
        let sand = t(Face::PosY, 11, 10);
        let stone = t(Face::PosY, 12, 10);
        let snow = t(Face::PosY, 13, 10);
        w.overlay.insert(sand, crate::voxel::block::Block::Sand);
        w.overlay.insert(stone, crate::voxel::block::Block::Stone);
        w.overlay.insert(snow, crate::voxel::block::Block::Snow);
        assert_eq!(step_cost(&w, grass, true), 3, "road = round(10/3.0)");
        assert_eq!(step_cost(&w, grass, false), 56, "grass = round(10/0.18)");
        assert_eq!(step_cost(&w, sand, false), 100, "sand = round(10/0.10)");
        assert_eq!(step_cost(&w, stone, false), 167, "stone = round(10/0.06)");
        assert_eq!(step_cost(&w, snow, false), 250, "snow = round(10/0.04)");
        assert_eq!(tile_move_speed(&w, grass, true), ROAD_SPEED);
        assert_eq!(tile_move_speed(&w, sand, false), 0.10);
    }

    /// M13: weighted A* prefers a paved-road detour over a straight sand
    /// slog (64 vs ~200 edge cost).
    #[test]
    fn weighted_astar_prefers_road_detour_over_sand() {
        let mut w = World::new(1);
        for u in 8..20 {
            for v in 8..14 {
                w.set_height(t(Face::PosY, u, v), 8);
            }
        }
        // Straight line (11..15, 10) = boggy sand.
        for u in 11..=15 {
            w.overlay.insert(t(Face::PosY, u, 10), crate::voxel::block::Block::Sand);
        }
        // Paved detour along v = 11.
        let mut roads = HashSet::new();
        for u in 10..=15 {
            roads.insert(t(Face::PosY, u, 11));
        }
        let pf = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 100_000,
        };
        let start = t(Face::PosY, 10, 10);
        let goal = t(Face::PosY, 15, 10);
        let p = find_path(&pf, start, goal).expect("path");
        assert_eq!(p[0], start);
        assert_eq!(p[p.len() - 1], goal);
        // Takes the road detour, not the sand straight line.
        assert!(p.contains(&t(Face::PosY, 12, 11)), "road detour: {p:?}");
        assert!(!p.contains(&t(Face::PosY, 12, 10)), "sand straight: {p:?}");
    }

    /// M14: the heuristic is a real tile distance — exact Manhattan on one
    /// face, a small finite spherical arc across seams (never the old
    /// `i64::MAX / 4` sentinel), and monotonically ordered by true distance.
    #[test]
    fn cross_face_heuristic_is_finite_and_ordered() {
        // Same face: exact Manhattan.
        assert_eq!(heuristic(t(Face::PosY, 10, 10), t(Face::PosY, 13, 14)), 7);
        assert_eq!(heuristic(t(Face::PosY, 5, 5), t(Face::PosY, 5, 5)), 0);
        // Across a seam: tiles that ARE 4-connected neighbours score ~1.
        let (nb, _) = crate::voxel::step_tile_with_dir(t(Face::PosY, 63, 32), 1, 0);
        assert_eq!(nb.face, Face::PosZ);
        let seam = heuristic(t(Face::PosY, 63, 32), nb);
        assert!(seam <= 2, "seam neighbour scored {seam}");
        // Opposite faces: half the planet (~128 tiles), finite + ordered.
        let opp = heuristic(t(Face::PosY, 32, 32), t(Face::NegY, 32, 32));
        assert!((100..=160).contains(&opp), "opposite-face arc {opp}");
        assert!(seam < opp);
        // Ordering: nearer tiles always score <= farther ones.
        let near = heuristic(t(Face::PosY, 63, 32), t(Face::PosZ, 32, 63));
        let mid = heuristic(t(Face::PosY, 32, 32), t(Face::PosZ, 32, 32));
        assert!(near < mid, "{near} !< {mid}");
        // Symmetry.
        assert_eq!(
            heuristic(t(Face::PosX, 3, 40), t(Face::NegZ, 60, 2)),
            heuristic(t(Face::NegZ, 60, 2), t(Face::PosX, 3, 40))
        );
    }

    /// M14: a 25-tile bay detour solves with a SMALL node budget (the old
    /// `face_dist * 4` heuristic blew past 1_200 expansions and froze bots).
    #[test]
    fn bay_detour_solves_well_under_the_node_budget() {
        let mut w = World::new(1);
        // Land ring around a water bay: the only dry route is the long way.
        for u in 8..40 {
            for v in 8..40 {
                w.set_height(t(Face::PosY, u, v), 8);
            }
        }
        for u in 16..32 {
            for v in 16..32 {
                w.set_height(t(Face::PosY, u, v), 2); // the bay itself
            }
        }
        let roads = HashSet::new();
        let pf = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 100_000,
        };
        let start = t(Face::PosY, 24, 14);
        let goal = t(Face::PosY, 24, 34);
        let p = find_path(&pf, start, goal).expect("bay detour");
        assert_eq!(p[0], start);
        assert_eq!(p[p.len() - 1], goal);
        // Straight-line Manhattan is 20; the detour around the bay is longer.
        assert!(p.len() > 20, "detour len {}", p.len());
        // Node budget: a tight 1_800 cap must still solve it.
        let tight = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 1_800,
        };
        assert!(find_path(&tight, start, goal).is_some(), "1_800 node budget");
    }

    /// M14: the greedy fallback always steps toward the goal and never
    /// panics on a fully enclosed tile.
    #[test]
    fn greedy_step_toward_moves_closer_and_never_panics() {
        let mut w = World::new(1);
        for u in 8..24 {
            for v in 8..24 {
                w.set_height(t(Face::PosY, u, v), 8);
            }
        }
        let roads = HashSet::new();
        let pf = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 100,
        };
        let cur = t(Face::PosY, 10, 10);
        let goal = t(Face::PosY, 18, 10);
        let nb = greedy_step_toward(&pf, cur, goal).expect("a neighbour");
        assert!(pf.passable(nb));
        assert!(heuristic(nb, goal) < heuristic(cur, goal), "{nb:?} not closer");
        // Fully enclosed tile: no passable neighbour => None, no panic.
        let mut w2 = World::new(1);
        w2.set_height(t(Face::PosY, 32, 32), 8);
        let pf2 = Pathfinder {
            world: &w2,
            roads: &roads,
            max_nodes: 100,
        };
        assert!(greedy_step_toward(&pf2, t(Face::PosY, 40, 40), t(Face::PosY, 32, 32)).is_none());
    }

    /// M17 1A: off-road steps are strictly flat (Δh == 0); ramps bridge a
    /// 1-voxel step, level Road decks span valleys as viaducts, tunnel
    /// floors bore through mountains.
    #[test]
    fn flat_only_blocks_cliffs_and_allows_ramps_viaducts_tunnels() {
        let mut w = World::new(1);
        for u in 16..28 {
            for v in 16..28 {
                w.set_height(t(Face::PosY, u, v), 7);
            }
        }
        w.set_height(t(Face::PosY, 20, 20), 8); // 1-voxel cliff
        w.set_height(t(Face::PosY, 20, 21), 4); // ocean valley
        w.set_height(t(Face::PosY, 21, 20), 12); // mountain

        let empty = NavLayers {
            road_decks: &HashMap::new(),
            ramps: &HashSet::new(),
            tunnels: &HashMap::new(),
        };
        // Off-road: Δh != 0 is BLOCKED (no climbing up or down).
        assert!(!can_step(&w, t(Face::PosY, 19, 20), t(Face::PosY, 20, 20), &empty));
        assert!(find_path_nav(
            &w,
            t(Face::PosY, 19, 20),
            t(Face::PosY, 20, 20),
            &empty,
            0.0
        )
        .is_none());

        // A Ramp bridges the 1-voxel step at full road speed.
        let ramps: HashSet<TileCoord> = [t(Face::PosY, 20, 20)].into_iter().collect();
        let ramp_nav = NavLayers {
            road_decks: &HashMap::new(),
            ramps: &ramps,
            tunnels: &HashMap::new(),
        };
        assert!(can_step(&w, t(Face::PosY, 19, 20), t(Face::PosY, 20, 20), &ramp_nav));
        assert!(find_path_nav(
            &w,
            t(Face::PosY, 19, 20),
            t(Face::PosY, 20, 20),
            &ramp_nav,
            0.0
        )
        .is_some());

        // A level Road deck (deck_h = 7) spans the h = 4 valley flatly.
        let mut decks = HashMap::new();
        decks.insert(t(Face::PosY, 20, 21), 7u8);
        let bridge_nav = NavLayers {
            road_decks: &decks,
            ramps: &HashSet::new(),
            tunnels: &HashMap::new(),
        };
        assert!(can_step(&w, t(Face::PosY, 19, 21), t(Face::PosY, 20, 21), &bridge_nav));
        assert_eq!(walk_elevation(&w, t(Face::PosY, 20, 21), &bridge_nav), Some(7));

        // A Tunnel floor (floor_h = 7) passes straight through the h = 12
        // mountain: the flat h = 7 ground steps onto the bored floor at
        // exactly the same elevation.
        let mut tunnels = HashMap::new();
        tunnels.insert(t(Face::PosY, 21, 20), 7u8);
        let tunnel_nav = NavLayers {
            road_decks: &HashMap::new(),
            ramps: &HashSet::new(),
            tunnels: &tunnels,
        };
        assert!(can_step(&w, t(Face::PosY, 22, 20), t(Face::PosY, 21, 20), &tunnel_nav));
        assert_eq!(walk_elevation(&w, t(Face::PosY, 21, 20), &tunnel_nav), Some(7));
    }

    #[test]
    fn mine_shaft_vertical_transit_and_underground_corridor() {
        let mut w = World::new(1);
        for u in 30..38 {
            for v in 30..34 {
                w.set_height(t(Face::PosY, u, v), 8);
            }
        }
        let start = t(Face::PosY, 32, 32);
        let shaft = t(Face::PosY, 33, 32);
        let first = t(Face::PosY, 34, 32);
        let last = t(Face::PosY, 35, 32);
        let blocked = t(Face::PosY, 36, 32);
        let shafts = [shaft].into_iter().collect::<HashSet<_>>();
        let empty = NavLayers {
            road_decks: &HashMap::new(),
            ramps: &HashSet::new(),
            tunnels: &HashMap::new(),
        };
        let nav = NavWithShafts {
            base: &empty,
            shafts: &shafts,
        };
        for depth in 0..4 {
            assert!(can_step_3d(&w, (shaft, depth), (shaft, depth + 1), &nav));
        }
        assert!(!can_step_3d(&w, (start, 0), (start, 1), &nav));
        assert!(!can_step_3d(&w, (first, 4), (last, 4), &nav));
        for tile in [shaft, first, last] {
            w.underground.overrides.insert(
                (tile, 4),
                crate::voxel::UndergroundCell::Excavated { lantern: false },
            );
        }
        let path = find_path_3d(&w, (start, 0), (last, 4), &nav, 0.5, 1_000)
            .expect("shaft and excavated corridor");
        assert!(path.contains(&(shaft, 0)));
        assert!(path.contains(&(shaft, 4)));
        assert!(path.contains(&(first, 4)));
        assert_eq!(path.last(), Some(&(last, 4)));
        assert!(find_path_3d(&w, (start, 0), (blocked, 4), &nav, 0.5, 1_000).is_none());
    }

    #[test]
    fn underground_multi_shaft_shortcut_and_reach() {
        let mut w = World::new(2);
        for u in 30..37 {
            for v in 30..35 {
                w.set_height(t(Face::PosY, u, v), 8);
            }
        }
        let a = t(Face::PosY, 32, 32);
        let middle = t(Face::PosY, 33, 32);
        let b = t(Face::PosY, 34, 32);
        let shafts = [a, b].into_iter().collect::<HashSet<_>>();
        let empty = NavLayers {
            road_decks: &HashMap::new(),
            ramps: &HashSet::new(),
            tunnels: &HashMap::new(),
        };
        let nav = NavWithShafts {
            base: &empty,
            shafts: &shafts,
        };
        w.underground.overrides.insert(
            (middle, 2),
            crate::voxel::UndergroundCell::Excavated { lantern: false },
        );
        let path = find_path_3d(&w, (a, 0), (b, 0), &nav, 0.5, 1_000)
            .expect("two shafts and depth-two tunnel");
        assert!(path.contains(&(a, 2)));
        assert!(path.contains(&(middle, 2)));
        assert!(path.contains(&(b, 2)));
        assert_eq!(path.last(), Some(&(b, 0)));

        let solid = t(Face::PosY, 34, 33);
        let reach = find_path_to_reach_3d(&w, (a, 0), (solid, 2), &nav, 0.5, 1_000)
            .expect("adjacent underground work reach");
        assert!(in_reach_3d(*reach.last().unwrap(), (solid, 2)));
        assert!(!reach.contains(&(solid, 2)));
    }

    #[test]
    fn core_express_tunnel_links_antipodal_shafts_via_3d_astar() {
        let mut w = World::new(3);
        w.heights.fill(8);
        w.sync_solid_from_heights();
        w.overlay.clear();
        let shaft_a = t(Face::PosY, 32, 32);
        let shaft_b = t(Face::NegY, 32, 32);
        let shafts = [shaft_a, shaft_b].into_iter().collect::<HashSet<_>>();
        let empty = NavLayers {
            road_decks: &HashMap::new(),
            ramps: &HashSet::new(),
            tunnels: &HashMap::new(),
        };
        let pairs = [(shaft_a, shaft_b)];
        let nav = Nav3D {
            base: &empty,
            shafts: &shafts,
            core_tunnels: &pairs,
        };
        let path = find_path_3d(&w, (shaft_a, 0), (shaft_b, 0), &nav, 0.5, 4_000)
            .expect("Core Express path");
        assert_eq!(path.len(), 14, "path: {path:?}");
        assert_eq!(path[0], (shaft_a, 0));
        assert_eq!(path[6], (shaft_a, 6));
        assert_eq!(path[7], (shaft_b, 6));
        assert_eq!(path[13], (shaft_b, 0));
    }
}
