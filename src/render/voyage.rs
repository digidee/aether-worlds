//! Pure state and geometry for the skippable interplanetary voyage cutscene.
//!
//! The renderer owns no voyage timing: this module is deliberately independent
//! of wgpu so act transitions, captions, and the flight path can be tested
//! without a window or GPU.

use glam::Vec3;

use crate::voxel::PlanetTheme;

pub const ASCENT_END: f32 = 2.5;
pub const TRANSIT_END: f32 = 6.0;
pub const TOTAL_DURATION: f32 = 8.5;

pub const DEPART_POS: Vec3 = Vec3::new(-95.0, -10.0, 20.0);
pub const DEST_POS: Vec3 = Vec3::new(95.0, 18.0, -20.0);
pub const TRANSIT_CONTROL: Vec3 = Vec3::new(0.0, 48.0, 35.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoyageAct {
    Ascent,
    Transit,
    Entry,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct VoyageState {
    pub elapsed: f32,
    pub from_theme: PlanetTheme,
    pub to_theme: PlanetTheme,
    pub next_seed: u64,
    pub next_planet_index: u32,
    pub swapped_colony: bool,
    pub depart_pos: Vec3,
    pub dest_pos: Vec3,
    pub dest_name: String,
    pub dest_planet_idx: Option<usize>,
    control_pos: Vec3,
}

impl VoyageState {
    pub fn new(
        from_theme: PlanetTheme,
        to_theme: PlanetTheme,
        next_seed: u64,
        next_planet_index: u32,
    ) -> Self {
        Self {
            elapsed: 0.0,
            from_theme,
            to_theme,
            next_seed,
            next_planet_index,
            swapped_colony: false,
            depart_pos: DEPART_POS,
            dest_pos: DEST_POS,
            dest_name: String::new(),
            dest_planet_idx: None,
            control_pos: TRANSIT_CONTROL,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_in_galaxy(
        from_theme: PlanetTheme,
        to_theme: PlanetTheme,
        next_seed: u64,
        next_planet_index: u32,
        depart_pos: Vec3,
        dest_pos: Vec3,
        dest_name: String,
        dest_planet_idx: Option<usize>,
    ) -> Self {
        let mut voyage = Self::new(from_theme, to_theme, next_seed, next_planet_index);
        voyage.depart_pos = depart_pos;
        voyage.dest_pos = dest_pos;
        voyage.dest_name = dest_name;
        voyage.dest_planet_idx = dest_planet_idx;
        let midpoint = (depart_pos + dest_pos) * 0.5;
        let side = (dest_pos - depart_pos).cross(Vec3::Y).normalize_or(Vec3::Z);
        voyage.control_pos = midpoint + Vec3::Y * 48.0 + side * 35.0;
        voyage
    }

    pub fn transit_pos(&self, t: f32) -> (Vec3, Vec3) {
        let t = t.clamp(0.0, 1.0);
        let u = 1.0 - t;
        let position =
            self.depart_pos * (u * u) + self.control_pos * (2.0 * u * t) + self.dest_pos * (t * t);
        let tangent = (self.control_pos - self.depart_pos) * (2.0 * u)
            + (self.dest_pos - self.control_pos) * (2.0 * t);
        (position, tangent.normalize_or(Vec3::X))
    }

    pub fn act(&self) -> VoyageAct {
        if self.elapsed < ASCENT_END {
            VoyageAct::Ascent
        } else if self.elapsed < TRANSIT_END {
            VoyageAct::Transit
        } else {
            VoyageAct::Entry
        }
    }

    /// Progress within the current act, clamped to 0..=1. At act boundaries
    /// the new act starts at zero; the final act reaches one at TOTAL_DURATION.
    pub fn act_progress(&self) -> f32 {
        match self.act() {
            VoyageAct::Ascent => (self.elapsed / ASCENT_END).clamp(0.0, 1.0),
            VoyageAct::Transit => {
                ((self.elapsed - ASCENT_END) / (TRANSIT_END - ASCENT_END)).clamp(0.0, 1.0)
            }
            VoyageAct::Entry => {
                ((self.elapsed - TRANSIT_END) / (TOTAL_DURATION - TRANSIT_END)).clamp(0.0, 1.0)
            }
        }
    }

    pub fn finished(&self) -> bool {
        self.elapsed >= TOTAL_DURATION
    }

    pub fn caption(&self) -> String {
        match self.act() {
            VoyageAct::Ascent => {
                format!("ORBITAL ASCENT -- Departing {}", self.from_theme.name())
            }
            VoyageAct::Transit => {
                let destination = if self.dest_name.is_empty() {
                    format!(
                        "Planet #{} ({})",
                        self.next_planet_index,
                        self.to_theme.name()
                    )
                } else {
                    self.dest_name.clone()
                };
                format!("INTERPLANETARY TRANSIT -- En route to {destination}")
            }
            VoyageAct::Entry => {
                format!("ATMOSPHERIC ENTRY -- Touchdown on {}", self.to_theme.name())
            }
        }
    }
}

/// Quadratic Bezier flight path in the galaxy frame. The returned tangent is
/// normalized so it is safe to use directly for model orientation.
#[allow(dead_code)]
pub fn transit_bezier(t: f32) -> (Vec3, Vec3) {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    let position = DEPART_POS * (u * u) + TRANSIT_CONTROL * (2.0 * u * t) + DEST_POS * (t * t);
    let tangent =
        (TRANSIT_CONTROL - DEPART_POS) * (2.0 * u) + (DEST_POS - TRANSIT_CONTROL) * (2.0 * t);
    (position, tangent.normalize_or(Vec3::X))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voyage() -> VoyageState {
        VoyageState::new(PlanetTheme::Terran, PlanetTheme::VolcanicIron, 77, 2)
    }

    #[test]
    fn act_transitions_and_progress_are_exact() {
        let mut v = voyage();
        assert_eq!(v.act(), VoyageAct::Ascent);
        assert_eq!(v.act_progress(), 0.0);
        assert!(!v.finished());

        v.elapsed = ASCENT_END;
        assert_eq!(v.act(), VoyageAct::Transit);
        assert_eq!(v.act_progress(), 0.0);
        v.elapsed = (ASCENT_END + TRANSIT_END) * 0.5;
        assert!((v.act_progress() - 0.5).abs() < 1e-6);

        v.elapsed = TRANSIT_END;
        assert_eq!(v.act(), VoyageAct::Entry);
        assert_eq!(v.act_progress(), 0.0);
        v.elapsed = TOTAL_DURATION;
        assert_eq!(v.act(), VoyageAct::Entry);
        assert_eq!(v.act_progress(), 1.0);
        assert!(v.finished());
    }

    #[test]
    fn bezier_has_exact_endpoints_and_finite_tangents() {
        let (start, start_tangent) = transit_bezier(0.0);
        let (end, end_tangent) = transit_bezier(1.0);
        assert_eq!(start, DEPART_POS);
        assert_eq!(end, DEST_POS);
        for tangent in [start_tangent, end_tangent, transit_bezier(0.5).1] {
            assert!(tangent.is_finite());
            assert!((tangent.length() - 1.0).abs() < 1e-5);
        }
        let (mid, _) = transit_bezier(0.5);
        assert!(mid.is_finite());
        assert!(mid.y > DEPART_POS.y);
        assert!(mid.y > DEST_POS.y);
    }

    #[test]
    fn captions_are_ascii_and_name_both_planets() {
        let mut v = voyage();
        assert_eq!(v.caption(), "ORBITAL ASCENT -- Departing Terran Cradle");
        v.elapsed = ASCENT_END;
        assert_eq!(
            v.caption(),
            "INTERPLANETARY TRANSIT -- En route to Planet #2 (Volcanic Iron)"
        );
        v.elapsed = TRANSIT_END;
        assert_eq!(
            v.caption(),
            "ATMOSPHERIC ENTRY -- Touchdown on Volcanic Iron"
        );
        for elapsed in [0.0, ASCENT_END, TRANSIT_END, TOTAL_DURATION] {
            v.elapsed = elapsed;
            assert!(v.caption().is_ascii());
        }
    }

    #[test]
    fn progress_is_clamped_for_out_of_range_time() {
        let mut v = voyage();
        v.elapsed = -10.0;
        assert_eq!(v.act_progress(), 0.0);
        v.elapsed = TOTAL_DURATION + 10.0;
        assert_eq!(v.act_progress(), 1.0);
        assert!(v.finished());
    }
}
