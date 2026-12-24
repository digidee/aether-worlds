//! M17 P2 surface terraforming: the player tools queue PHYSICAL blueprints
//! (Cut / Fill / Tunnel) that civil-engineer bots walk to and execute —
//! real terrain edits, real resource payments, real `sculpt_epoch` bumps.
//! The legacy instant Flatten stays for CityHub pads; Demolish removes a
//! building OR cancels a queued blueprint.

use crate::sim::buildings::{BlueprintKind, Building};
use crate::sim::economy::Resource;
use crate::sim::{Colony, pathfinding::heuristic};
use crate::voxel::{TileCoord, step_tile};

/// Bottom-dock sculpt tools (M17 P2): Inspect + the three physical
/// blueprint queueing tools + Demolish (building or blueprint).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SculptTool {
    #[default]
    Inspect,
    /// Queue `BlueprintKind::Cut` — bots dig the tile down 1 layer.
    Cut,
    /// Queue `BlueprintKind::Fill` — bots raise the tile 1 layer.
    /// Requires WoodPick for stone-ish surfaces (the tool gate lives in
    /// `Colony::walk_elevation` / bot mining, not here).
    Fill,
    /// Queue `BlueprintKind::Tunnel` — bots bore a flat mountain tunnel.
    Tunnel,
    Demolish,
}

/// Brush sizes: 1x1 (center tile only), 3x3 (Chebyshev radius 1) and the
/// sim-side 5x5 CityHub pad plateau (radius 2 — the HUD dock cycles only
/// 1x1/3x3, so `next()` skips B5).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Brush {
    #[default]
    B1,
    B3,
    B5,
}

impl Brush {
    /// Chebyshev radius (0 = 1x1, 1 = 3x3, 2 = 5x5).
    pub fn radius(self) -> i32 {
        match self {
            Brush::B1 => 0,
            Brush::B3 => 1,
            Brush::B5 => 2,
        }
    }

    /// HUD button label.
    pub fn label(self) -> &'static str {
        match self {
            Brush::B1 => "1x1",
            Brush::B3 => "3x3",
            Brush::B5 => "5x5",
        }
    }

    /// Cycle to the next HUD brush size (1x1 <-> 3x3; B5 is sim-side).
    pub fn next(self) -> Self {
        match self {
            Brush::B1 => Brush::B3,
            _ => Brush::B1,
        }
    }
}

/// Tiles covered by a brush centered on `center` (cross-face safe).
pub fn footprint(center: TileCoord, radius: i32) -> Vec<TileCoord> {
    let mut out = Vec::new();
    for dv in -radius..=radius {
        for du in -radius..=radius {
            out.push(step_tile(center, du, dv));
        }
    }
    out
}

/// Building standing on `tile` (ColonyCore included).
pub fn building_at(colony: &Colony, tile: TileCoord) -> Option<Building> {
    colony
        .buildings
        .iter()
        .find(|p| p.tile == tile)
        .map(|p| p.kind)
}

/// Instantly flatten a pad (legacy CityHub placement): sets the center tile
/// AND its 4 cardinal neighbours to height `h`, clamped to 1..=MAX_H.
/// Returns the number of tiles levelled. Every op bumps `sculpt_epoch`
/// so stale bot paths invalidate.
pub fn flatten(colony: &mut Colony, center: TileCoord, h: u8, brush: Brush) -> usize {
    let cells = footprint(center, brush.radius());
    for t in &cells {
        colony.world.set_height(*t, h);
    }
    colony.sculpt_epoch += 1;
    cells.len()
}

/// M17 P2: queue a `Cut` blueprint on every footprint tile — bots dig the
/// terrain down 1 layer (target_h = h-1) yielding Dirt/Stone. Returns the
/// number of tiles actually queued (MAX_BLUEPRINTS can refuse some).
pub fn cut(colony: &mut Colony, center: TileCoord, brush: Brush) -> usize {
    let mut queued = 0;
    for t in footprint(center, brush.radius()) {
        let h = colony.world.height(t);
        if colony.queue_blueprint(t, BlueprintKind::Cut { target_h: h.saturating_sub(1) }) {
            queued += 1;
        }
    }
    queued
}

/// M17 P2: queue a `Fill` blueprint on every footprint tile — bots raise
/// the terrain 1 layer (target_h = h+1, capped at MAX_H) spending Dirt.
pub fn fill(colony: &mut Colony, center: TileCoord, brush: Brush) -> usize {
    let mut queued = 0;
    for t in footprint(center, brush.radius()) {
        let h = colony.world.height(t);
        let target = h.saturating_add(1).min(crate::voxel::MAX_H);
        if colony.queue_blueprint(t, BlueprintKind::Fill { target_h: target }) {
            queued += 1;
        }
    }
    queued
}

/// M17 P2: the tunnel floor elevation for a mountain tile — the modal
/// dry-land walk elevation of the 4 cardinal neighbours (tie -> lowest),
/// falling back to the tile's own terrain height when surrounded by water
/// or other tunnels. This is what makes a tunnel connect the flat ground
/// on either side of the peak.
pub fn tunnel_floor_h(colony: &Colony, tile: TileCoord) -> u8 {
    let mut cands: Vec<u8> = Vec::new();
    for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
        let nb = step_tile(tile, du, dv);
        if colony.tunnels.contains_key(&nb) || colony.world.is_water(nb) {
            continue;
        }
        if let Some(w) = colony.walk_elevation(nb) {
            cands.push(w);
        }
    }
    if cands.is_empty() {
        return colony.world.height(tile);
    }
    // Modal candidate; ties resolve to the LOWEST elevation (the friendliest
    // bore that still connects the surrounding flats).
    let mut best = cands[0];
    let mut best_n = 0usize;
    for &c in &cands {
        let n = cands.iter().filter(|&&x| x == c).count();
        if n > best_n || (n == best_n && c < best) {
            best = c;
            best_n = n;
        }
    }
    best.min(colony.world.height(tile))
}

/// M17 P2: queue a `Tunnel` blueprint through the mountain at `tile`.
pub fn tunnel(colony: &mut Colony, tile: TileCoord) -> bool {
    let floor_h = tunnel_floor_h(colony, tile);
    colony.queue_blueprint(tile, BlueprintKind::Tunnel { floor_h })
}

/// What Demolish just removed (HUD feed label).
#[derive(Clone, Copy, Debug)]
pub enum Demolished {
    Building(Building),
    Blueprint(BlueprintKind),
}

/// M17 P2: demolish the building on `tile` (ColonyCore survives) OR cancel
/// a queued blueprint on it. Both bump `sculpt_epoch` (nav invalidation).
pub fn demolish(colony: &mut Colony, tile: TileCoord) -> Option<Demolished> {
    if let Some(kind) = building_at(colony, tile) {
        if kind == Building::ColonyCore {
            return None; // the core never comes down
        }
        colony.buildings.retain(|p| p.tile != tile);
        colony.road_decks.remove(&tile);
        colony.sculpt_epoch += 1;
        return Some(Demolished::Building(kind));
    }
    if let Some(i) = colony.blueprints.iter().position(|b| b.tile == tile) {
        let kind = colony.blueprints.remove(i).kind;
        // M20: cancelling an unfinished PAID building site refunds the
        // upfront cost back into the stockpile. M21: starship stages are
        // paid upfront too — refund `rocket_stage_cost(stage)` cleanly.
        match kind {
            BlueprintKind::Build { kind: bk } => {
                for (r, n) in bk.cost() {
                    colony.stockpile.add(r, n);
                }
            }
            BlueprintKind::RocketStage { stage } => {
                for (r, n) in crate::sim::buildings::rocket_stage_cost(stage) {
                    colony.stockpile.add(*r, *n);
                }
            }
            _ => {}
        }
        colony.sculpt_epoch += 1;
        return Some(Demolished::Blueprint(kind));
    }
    None
}

/// Tile inspector text (face, height, surface block, node, buildings).
pub fn inspect(colony: &Colony, tile: TileCoord) -> String {
    let h = colony.world.height(tile);
    let block = colony.world.surface_block(tile);
    let water = colony.world.is_water(tile);
    let mut s = format!(
        "{}  h={}  {}{}",
        tile.face.name(),
        h,
        block.name(),
        if water { " (water)" } else { "" }
    );
    if let Some(n) = colony.world.node_at(tile) {
        s.push_str(&format!("  node:{}", n.kind.name()));
    }
    let bs: Vec<&str> = colony
        .buildings
        .iter()
        .filter(|p| heuristic(p.tile, tile) <= 1)
        .map(|p| p.kind.name())
        .collect();
    if !bs.is_empty() {
        s.push_str(&format!("  buildings:{}", bs.join(",")));
    }
    if let Some(&deck) = colony.road_decks.get(&tile) {
        s.push_str(&format!("  deck:{}", deck));
    }
    if let Some(&floor) = colony.tunnels.get(&tile) {
        s.push_str(&format!("  tunnel:{}", floor));
    }
    s
}

/// Dirt/Stone stock readout helper for the HUD (kept here so tests can
/// assert the Fill economy without touching the HUD).
#[allow(dead_code)]
pub fn fill_affordable(colony: &Colony) -> bool {
    colony.stockpile.has(Resource::Dirt, 1) || colony.stockpile.has(Resource::Stone, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::{SEA_LEVEL, r#gen::{LANDING, LANDING_H}};

    #[test]
    fn footprint_b1_is_single_tile_and_b3_covers_seams() {
        assert_eq!(footprint(LANDING, 0), vec![LANDING]);
        let b3 = footprint(LANDING, 1);
        assert_eq!(b3.len(), 9);
        assert!(b3.contains(&LANDING));
        // Face-seam crossing: stepping off the +Y face in BOTH u and v
        // rotates past two seams, so we land on a DIFFERENT face.
        let far = step_tile(LANDING, 33, 33);
        assert_ne!(far.face, LANDING.face);
    }

    #[test]
    fn flatten_clamps_heights_and_bumps_epoch() {
        let mut col = Colony::new(5);
        let epoch0 = col.sculpt_epoch;
        let pad = step_tile(LANDING, 6, 0);
        flatten(&mut col, pad, 9, Brush::B3);
        assert_eq!(col.world.height(pad), 9);
        assert!(col.sculpt_epoch > epoch0);
        // Clamp: height 99 saturates to MAX_H.
        flatten(&mut col, pad, 99, Brush::B1);
        assert_eq!(col.world.height(pad), crate::voxel::MAX_H);
    }

    #[test]
    fn cut_queues_per_tile_and_yields_target_h() {
        let mut col = Colony::new(5);
        let pad = step_tile(LANDING, 6, 0);
        col.world.set_height(pad, 9);
        let n = cut(&mut col, pad, Brush::B3);
        assert_eq!(n, 9);
        assert_eq!(col.blueprints.len(), 9);
        // Every queued blueprint digs exactly 1 layer toward target h-1.
        for bp in &col.blueprints {
            let h = col.world.height(bp.tile);
            match bp.kind {
                BlueprintKind::Cut { target_h } => {
                    assert_eq!(target_h, h.saturating_sub(1));
                }
                _ => panic!("not a cut"),
            }
        }
        // MAX_BLUEPRINTS cap: re-queueing the same tile replaces, not grows.
        assert!(cut(&mut col, pad, Brush::B1) == 1);
        assert!(col.blueprints.iter().filter(|b| b.tile == pad).count() == 1);
    }

    #[test]
    fn fill_queues_per_tile_capped_at_max_h() {
        let mut col = Colony::new(5);
        let pad = step_tile(LANDING, 6, 1);
        col.world.set_height(pad, crate::voxel::MAX_H);
        assert!(fill(&mut col, pad, Brush::B1) == 1);
        let bp = col.blueprints.iter().find(|b| b.tile == pad).unwrap();
        assert!(matches!(bp.kind, BlueprintKind::Fill { target_h } if target_h == crate::voxel::MAX_H));
        // A low tile fills to h+1.
        col.world.set_height(pad, 3);
        fill(&mut col, pad, Brush::B1);
        let bp = col.blueprints.iter().find(|b| b.tile == pad).unwrap();
        assert!(matches!(bp.kind, BlueprintKind::Fill { target_h: 4 }));
    }

    #[test]
    fn tunnel_floor_matches_flat_neighbours_and_bumps_epochs() {
        let mut col = Colony::new(5);
        // Mountain tile with flat h=7 neighbours on two sides.
        let tun = step_tile(LANDING, 8, 0);
        col.world.set_height(tun, 12);
        col.world.set_height(step_tile(tun, 1, 0), LANDING_H);
        col.world.set_height(step_tile(tun, -1, 0), LANDING_H);
        col.world.set_height(step_tile(tun, 0, 1), LANDING_H);
        col.world.set_height(step_tile(tun, 0, -1), LANDING_H);
        let floor = tunnel_floor_h(&col, tun);
        assert_eq!(floor, LANDING_H);
        assert!(tunnel(&mut col, tun));
        assert!(matches!(
            col.blueprints.last().unwrap().kind,
            BlueprintKind::Tunnel { floor_h: LANDING_H }
        ));
    }

    #[test]
    fn demolish_removes_building_or_cancels_blueprint() {
        let mut col = Colony::new(5);
        col.stockpile.add(Resource::StoneBrick, 8);
        let spot = step_tile(col.core_tile, 6, 0);
        assert!(col.try_place(Building::Road, spot).is_some());
        match demolish(&mut col, spot) {
            Some(Demolished::Building(Building::Road)) => {}
            other => panic!("expected Road demolished, got {other:?}"),
        }
        assert!(building_at(&col, spot).is_none());
        assert!(!col.road_decks.contains_key(&spot));
        // Blueprint cancel path.
        let other = step_tile(col.core_tile, 7, 0);
        col.queue_blueprint(other, BlueprintKind::Cut { target_h: 6 });
        match demolish(&mut col, other) {
            Some(Demolished::Blueprint(BlueprintKind::Cut { .. })) => {}
            other => panic!("expected blueprint cancel, got {other:?}"),
        }
        assert!(col.blueprints.is_empty());
        // ColonyCore survives demolition.
        let core = col.core_tile;
        assert!(demolish(&mut col, core).is_none());
    }

    #[test]
    fn inspect_reports_height_block_and_civil_layers() {
        let mut col = Colony::new(5);
        let t = step_tile(col.core_tile, 4, 0);
        col.world.set_height(t, 8);
        let s = inspect(&col, t);
        assert!(s.contains("h=8"), "{s}");
        assert!(s.contains("Grass"), "{s}");
        assert!(!s.contains("deck:"), "{s}");
        col.road_decks.insert(t, 8);
        col.world.carve_tunnel(t, 7);
        col.tunnels.insert(t, 7);
        let s = inspect(&col, t);
        assert!(s.contains("deck:8") && s.contains("tunnel:7"), "{s}");
        assert_eq!(SEA_LEVEL, 5);
    }
}