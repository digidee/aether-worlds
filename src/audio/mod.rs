//! Phase 9 — procedural spatial DSP audio engine (zero external files).
//!
//! cpal output stream + pure-Rust DSP: scale-adaptive ambience, tactile work
//! cues, a quiet charger hum, and a multi-phase Starship liftoff roar. The
//! audio thread never blocks: atomics for state, `try_lock` event queue, and
//! graceful silent fallback when no output device exists.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Data, SampleFormat, StreamConfig};

const TAU: f32 = std::f32::consts::PI * 2.0;

// ------------------------------------------------------------------ scenes

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    SurfaceDay,
    Underground,
    Space,
}

impl Scene {
    fn id(self) -> u8 {
        match self {
            Scene::SurfaceDay => 0,
            Scene::Underground => 1,
            Scene::Space => 2,
        }
    }
    fn from_id(v: u8) -> Self {
        match v {
            1 => Scene::Underground,
            2 => Scene::Space,
            _ => Scene::SurfaceDay,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sfx {
    MineClink,
    WoodChop,
    PickClink,
    HammerTap,
    EnergyShare,
    BuildThud,
    TechUnlock,
    MilestoneFanfare,
    RocketLaunch,
    DiscoveryChime,
    GodPowerCast,
    DropPodLand,
    GeneSplice,
    DysonChime,
    VaultAwaken,
    DeepDrill,
    ShaftLift,
    CoreBoreSurge,
    CutawaySweep,
}

impl Sfx {
    fn index(self) -> usize {
        match self {
            Sfx::MineClink => 0,
            Sfx::WoodChop => 1,
            Sfx::PickClink => 2,
            Sfx::HammerTap => 3,
            Sfx::EnergyShare => 4,
            Sfx::BuildThud => 5,
            Sfx::TechUnlock => 6,
            Sfx::MilestoneFanfare => 7,
            Sfx::RocketLaunch => 8,
            Sfx::DiscoveryChime => 9,
            Sfx::GodPowerCast => 10,
            Sfx::DropPodLand => 11,
            Sfx::GeneSplice => 12,
            Sfx::DysonChime => 13,
            Sfx::VaultAwaken => 14,
            Sfx::DeepDrill => 15,
            Sfx::ShaftLift => 16,
            Sfx::CoreBoreSurge => 17,
            Sfx::CutawaySweep => 18,
        }
    }

    fn from_index(index: usize) -> Self {
        match index {
            1 => Sfx::WoodChop,
            2 => Sfx::PickClink,
            3 => Sfx::HammerTap,
            4 => Sfx::EnergyShare,
            5 => Sfx::BuildThud,
            6 => Sfx::TechUnlock,
            7 => Sfx::MilestoneFanfare,
            8 => Sfx::RocketLaunch,
            9 => Sfx::DiscoveryChime,
            10 => Sfx::GodPowerCast,
            11 => Sfx::DropPodLand,
            12 => Sfx::GeneSplice,
            13 => Sfx::DysonChime,
            14 => Sfx::VaultAwaken,
            15 => Sfx::DeepDrill,
            16 => Sfx::ShaftLift,
            17 => Sfx::CoreBoreSurge,
            18 => Sfx::CutawaySweep,
            _ => Sfx::MineClink,
        }
    }

    fn duration(self) -> f32 {
        match self {
            Sfx::MineClink | Sfx::PickClink => 0.13,
            Sfx::WoodChop => 0.095,
            Sfx::HammerTap => 0.11,
            Sfx::EnergyShare => 0.18,
            Sfx::BuildThud => 0.6,
            Sfx::TechUnlock => 1.6,
            Sfx::MilestoneFanfare => 2.2,
            Sfx::RocketLaunch => 4.8,
            Sfx::DiscoveryChime => 1.2,
            Sfx::GodPowerCast => 2.4,
            Sfx::DropPodLand => 1.5,
            Sfx::GeneSplice => 1.4,
            Sfx::DysonChime => 1.8,
            Sfx::VaultAwaken => 2.0,
            Sfx::DeepDrill => 0.18,
            Sfx::ShaftLift => 0.35,
            Sfx::CoreBoreSurge => 1.2,
            Sfx::CutawaySweep => 0.28,
        }
    }

    fn is_work_cue(self) -> bool {
        matches!(
            self,
            Sfx::WoodChop
                | Sfx::PickClink
                | Sfx::HammerTap
                | Sfx::EnergyShare
                | Sfx::DeepDrill
        )
    }
}

fn unit_value(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

// ------------------------------------------------------------- pure DSP

/// Master soft limiter (tanh drive): bounded, smooth, musical.
pub fn soft_limit(x: f32) -> f32 {
    (x * 1.3).tanh()
}

/// Pentatonic chime frequencies (C-major pentatonic, 5 octaves of warmth).
pub fn pentatonic_freq(i: u32) -> f32 {
    const SEMI: [f32; 8] = [0.0, 2.0, 4.0, 7.0, 9.0, 12.0, 14.0, 16.0];
    523.25 * 2.0f32.powf(SEMI[(i % 8) as usize] / 12.0)
}

/// Exponential decay envelope.
pub fn env_decay(t: f32, tau: f32) -> f32 {
    (-t / tau.max(1e-4)).exp()
}

/// Classic comb filter (feedback delay) for the Schroeder reverb.
pub struct Comb {
    buf: Vec<f32>,
    idx: usize,
    fb: f32,
}

impl Comb {
    pub fn new(sr: f32, ms: f32, fb: f32) -> Self {
        let n = ((sr * ms) / 1000.0).round().max(1.0) as usize;
        Self {
            buf: vec![0.0; n],
            idx: 0,
            fb: fb.clamp(0.0, 0.95),
        }
    }
    /// Process one sample: returns the (delayed) output.
    pub fn tick(&mut self, x: f32) -> f32 {
        let out = self.buf[self.idx];
        self.buf[self.idx] = x + out * self.fb;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

/// Classic all-pass filter (diffusion) for the Schroeder reverb.
pub struct AllPass {
    buf: Vec<f32>,
    idx: usize,
    g: f32,
}

impl AllPass {
    pub fn new(sr: f32, ms: f32, g: f32) -> Self {
        let n = ((sr * ms) / 1000.0).round().max(1.0) as usize;
        Self {
            buf: vec![0.0; n],
            idx: 0,
            g: g.clamp(-0.95, 0.95),
        }
    }
    pub fn tick(&mut self, x: f32) -> f32 {
        let delayed = self.buf[self.idx];
        let out = -self.g * x + delayed;
        self.buf[self.idx] = x + self.g * delayed;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

/// 2-comb + 2-allpass Schroeder reverb (pure, sample-by-sample).
pub struct Schroeder {
    c1: Comb,
    c2: Comb,
    a1: AllPass,
    a2: AllPass,
}

impl Schroeder {
    pub fn new(sr: f32) -> Self {
        Self {
            c1: Comb::new(sr, 29.7, 0.84),
            c2: Comb::new(sr, 37.1, 0.82),
            a1: AllPass::new(sr, 5.0, 0.5),
            a2: AllPass::new(sr, 1.7, 0.5),
        }
    }
    pub fn tick(&mut self, x: f32) -> f32 {
        let c = self.c1.tick(x) + self.c2.tick(x);
        self.a2.tick(self.a1.tick(c))
    }
}

// ------------------------------------------------------------- DSP state

#[derive(Clone, Copy, Default)]
struct SfxVoice {
    t: f32,
    active: bool,
    noise: f32,
}

struct DspState {
    sr: f32,
    // Ambience crossfade gains per scene.
    mix: [f32; 3],
    // Surface: chime scheduler + breeze noise.
    chime_t: f32,
    chime_next: f32,
    chime_idx: u32,
    chime_env: f32,
    chime_freq: f32,
    breeze: f32,
    // Underground hum.
    hum_t: f32,
    hum_noise: f32,
    // Space pad.
    pad_ph: [f32; 3],
    // Reactive space / biome ambience, crossfaded without audio-thread locks.
    space_mix: f32,
    space_ph: [f32; 3],
    biome_ph: [f32; 2],
    ambient_t: f32,
    space_mode: bool,
    biome_id: u32,
    altitude_frac: f32,
    altitude_smooth: f32,
    reverb: Schroeder,
    // Independent event voices; a voice is never shared by two cues.
    voices: [SfxVoice; 19],
    work_proximity: f32,
    charger_hum: f32,
    charger_t: f32,
    // Launch oscillator phases and noise-filter state.
    launch_sub_phase: f32,
    launch_harm_phase: f32,
    launch_turbine_phase: f32,
    launch_ascent_phase: f32,
    launch_brown: f32,
    launch_low: f32,
    launch_noise: f32,
    rng: u32,
}

impl DspState {
    fn new(sr: f32) -> Self {
        Self {
            sr,
            mix: [1.0, 0.0, 0.0],
            chime_t: 0.0,
            chime_next: 2.0,
            chime_idx: 0,
            chime_env: 0.0,
            chime_freq: 523.25,
            breeze: 0.0,
            hum_t: 0.0,
            hum_noise: 0.0,
            pad_ph: [0.0, 0.0, 0.0],
            space_mix: 0.0,
            space_ph: [0.0, 0.0, 0.0],
            biome_ph: [0.0, 0.0],
            ambient_t: 0.0,
            space_mode: false,
            biome_id: 0,
            altitude_frac: 0.0,
            altitude_smooth: 0.0,
            reverb: Schroeder::new(sr),
            voices: [SfxVoice::default(); 19],
            work_proximity: 1.0,
            charger_hum: 0.0,
            charger_t: 0.0,
            launch_sub_phase: 0.0,
            launch_harm_phase: 0.0,
            launch_turbine_phase: 0.0,
            launch_ascent_phase: 0.0,
            launch_brown: 0.0,
            launch_low: 0.0,
            launch_noise: 0.0,
            rng: 0x9E3779B9,
        }
    }

    fn next_rand(&mut self) -> f32 {
        // xorshift32 -> [0,1)
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / 16_777_216.0
    }

    fn trigger(&mut self, s: Sfx) {
        let index = s.index();
        self.voices[index] = SfxVoice {
            t: 0.0,
            active: true,
            noise: 0.0,
        };
        if s == Sfx::RocketLaunch {
            self.launch_sub_phase = 0.0;
            self.launch_harm_phase = 0.0;
            self.launch_turbine_phase = 0.0;
            self.launch_ascent_phase = 0.0;
            self.launch_brown = 0.0;
            self.launch_low = 0.0;
            self.launch_noise = 0.0;
        }
    }

    /// Synthesize one event voice. All randomness and oscillator state stays
    /// inside DspState, so rendering remains deterministic and lock-free.
    fn sfx_sample(&mut self, s: Sfx, t: f32) -> f32 {
        if t >= s.duration() {
            return 0.0;
        }
        let white = self.next_rand() * 2.0 - 1.0;
        match s {
            Sfx::WoodChop => {
                let p = (t / 0.095).clamp(0.0, 1.0);
                let f = 280.0 - 70.0 * p;
                let body = (t * f * TAU).sin() * env_decay(t, 0.035) * 0.085;
                let crack = white * env_decay(t, 0.018) * 0.025;
                body + crack
            }
            Sfx::MineClink | Sfx::PickClink => {
                let ping = (t * 2180.0 * TAU).sin() * env_decay(t, 0.06) * 0.07
                    + (t * 3470.0 * TAU).sin() * env_decay(t, 0.045) * 0.04;
                let tick = white * env_decay(t, 0.015) * 0.04;
                ping + tick
            }
            Sfx::HammerTap => {
                let p = (t / 0.11).clamp(0.0, 1.0);
                let f = 320.0 - 160.0 * p;
                let knock = (t * f * TAU).sin() * env_decay(t, 0.03) * 0.08;
                let ring = (t * 1480.0 * TAU).sin() * env_decay(t, 0.045) * 0.03;
                knock + ring
            }
            Sfx::EnergyShare => {
                (t * 880.0 * TAU).sin() * env_decay(t, 0.09) * 0.04
                    + (t * 1318.5 * TAU).sin() * env_decay(t, 0.09) * 0.03
            }
            Sfx::BuildThud => {
                let e = env_decay(t, 0.13);
                let f = 110.0 * env_decay(t, 0.05) + 45.0;
                (t * f * TAU).sin() * e * 0.22
            }
            Sfx::TechUnlock => {
                let mut out = 0.0;
                for (k, f) in [523.25f32, 659.25, 783.99].iter().enumerate() {
                    let start = k as f32 * 0.12;
                    if t >= start {
                        let tt = t - start;
                        out += (tt * f * TAU).sin() * env_decay(tt, 0.35) * 0.11;
                    }
                }
                out
            }
            Sfx::MilestoneFanfare => {
                let mut out = 0.0;
                for (k, f) in [523.25f32, 659.25, 783.99, 1174.66].iter().enumerate() {
                    let start = k as f32 * 0.45;
                    if t >= start {
                        let tt = t - start;
                        let gate = (1.0 - t / 2.2).max(0.0);
                        out += (tt * f * TAU).sin() * env_decay(tt, 0.42) * 0.065 * gate;
                    }
                }
                out
            }
            Sfx::RocketLaunch => self.launch_sample(t, white),
            Sfx::DiscoveryChime => {
                // Two ascending pentatonic notes with a quiet octave shimmer.
                // Every oscillator is evaluated only inside this finite voice.
                let mut out = 0.0;
                for (k, f) in [523.25f32, 783.99].iter().enumerate() {
                    let start = k as f32 * 0.24;
                    if t >= start {
                        let tt = t - start;
                        let attack = (tt / 0.012).clamp(0.0, 1.0);
                        let tail = (1.0 - t / s.duration()).max(0.0);
                        let fundamental = (tt * f * TAU).sin();
                        let shimmer = (tt * f * 2.0 * TAU).sin() * 0.28;
                        out += (fundamental + shimmer)
                            * env_decay(tt, 0.30)
                            * attack
                            * tail
                            * 0.085;
                    }
                }
                out
            }
            Sfx::GodPowerCast => {
                let p = (t / s.duration()).clamp(0.0, 1.0);
                let attack = (t / 0.35).clamp(0.0, 1.0);
                let tail = (1.0 - p).max(0.0);
                let swell = attack * tail * tail;
                let deep = (t * 110.0 * TAU).sin() * 0.13
                    + (t * 220.0 * TAU).sin() * 0.065;
                let chime_phase = TAU * (660.0 * t + 0.5 * (330.0 / s.duration()) * t * t);
                let chime = (chime_phase.sin() + 0.22 * (chime_phase * 2.0).sin()) * 0.075;
                (deep * swell + chime * attack * tail) * 0.9
            }
            Sfx::DropPodLand => {
                let voice = &mut self.voices[s.index()];
                voice.noise = voice.noise * 0.86 + white * 0.14;
                let whoosh_p = (t / 0.42).clamp(0.0, 1.0);
                let whoosh = voice.noise * 7.0 * whoosh_p.sin() * 0.12;
                let mut out = whoosh;
                let impact_t = t - 0.16;
                if impact_t >= 0.0 {
                    let impact = (impact_t * 72.0 * TAU).sin() * env_decay(impact_t, 0.09) * 0.18
                        + (impact_t * 1240.0 * TAU).sin() * env_decay(impact_t, 0.045) * 0.08
                        + (impact_t * 2380.0 * TAU).sin() * env_decay(impact_t, 0.03) * 0.045;
                    out += impact;
                }
                let chime_t = t - 0.30;
                if chime_t >= 0.0 {
                    let tail = (1.0 - t / s.duration()).max(0.0);
                    out += ((chime_t * 392.0 * TAU).sin() * 0.065
                        + (chime_t * 523.25 * TAU).sin() * 0.045)
                        * env_decay(chime_t, 0.32)
                        * (chime_t / 0.012).clamp(0.0, 1.0)
                        * tail;
                }
                out
            }
            Sfx::GeneSplice => {
                let mut out = 0.0;
                for (k, f) in [523.25f32, 659.25, 783.99].iter().enumerate() {
                    let start = k as f32 * 0.16;
                    if t >= start {
                        let tt = t - start;
                        let crystal = (tt * f * TAU).sin()
                            + 0.18 * (tt * f * 2.0 * TAU).sin();
                        out += crystal
                            * env_decay(tt, 0.30)
                            * (tt / 0.010).clamp(0.0, 1.0)
                            * (1.0 - t / s.duration()).max(0.0)
                            * 0.075;
                    }
                }
                out
            }
            Sfx::DysonChime => {
                // Ascending C-major-9th chord with a warm harmonic shimmer.
                let mut out = 0.0;
                for (k, f) in [261.63f32, 329.63, 392.0, 587.33].iter().enumerate() {
                    let start = k as f32 * 0.13;
                    if t >= start {
                        let tt = t - start;
                        out += ((tt * f * TAU).sin() + 0.22 * (tt * f * 2.0 * TAU).sin())
                            * (tt / 0.025).clamp(0.0, 1.0)
                            * env_decay(tt, 0.55)
                            * (1.0 - t / s.duration()).max(0.0)
                            * 0.065;
                    }
                }
                out
            }
            Sfx::VaultAwaken => {
                let p = (t / s.duration()).clamp(0.0, 1.0);
                let swell = (t / 0.45).clamp(0.0, 1.0) * (1.0 - p);
                let fifth = (t * 73.42 * TAU).sin() * 0.14
                    + (t * 110.0 * TAU).sin() * 0.10;
                let crystal = (t * 880.0 * TAU).sin() * 0.035
                    + (t * 1320.0 * TAU).sin() * 0.022;
                (fifth + crystal) * swell
            }
            Sfx::DeepDrill => {
                let p = (t / s.duration()).clamp(0.0, 1.0);
                let attack = (t / 0.003).clamp(0.0, 1.0);
                let modulation = 0.68 + 0.32 * (t * 23.0 * TAU).sin();
                let rotary = (t * 110.0 * TAU).sin()
                    + 0.45 * (t * 220.0 * TAU).sin();
                let rumble = rotary * modulation * env_decay(t, 0.12) * 0.12;
                let grit = white * env_decay(t, 0.012) * 0.16
                    + (t * 1730.0 * TAU).sin() * env_decay(t, 0.008) * 0.04;
                (rumble + grit) * attack * (1.0 - p).max(0.0)
            }
            Sfx::ShaftLift => {
                let p = (t / s.duration()).clamp(0.0, 1.0);
                let phase = TAU * (330.0 * t + 0.5 * (165.0 / s.duration()) * t * t);
                let bell = (phase.sin() + 0.28 * (phase * 2.0).sin()
                    + 0.12 * (phase * 3.0).sin())
                    * env_decay(t, 0.32)
                    * (t / 0.008).clamp(0.0, 1.0)
                    * 0.085;
                let whir = ((t * 95.0 * TAU).sin() + white * 0.3)
                    * (p * std::f32::consts::PI).sin()
                    * 0.025;
                bell * (1.0 - p).max(0.0) + whir
            }
            Sfx::CoreBoreSurge => {
                let p = (t / s.duration()).clamp(0.0, 1.0);
                let tail = (1.0 - p).max(0.0);
                let sub = ((t * 65.0 * TAU).sin() * 0.18
                    + (t * 130.0 * TAU).sin() * 0.07)
                    * (t / 0.08).clamp(0.0, 1.0)
                    * tail;
                let mut crystal = 0.0;
                for (k, f) in [261.63f32, 329.63, 392.0, 523.25].iter().enumerate() {
                    let start = 0.32 + k as f32 * 0.06;
                    if t >= start {
                        let tt = t - start;
                        crystal += (tt * f * TAU).sin()
                            * (tt / 0.02).clamp(0.0, 1.0)
                            * env_decay(tt, 0.60)
                            * tail
                            * 0.055;
                    }
                }
                sub + crystal
            }
            Sfx::CutawaySweep => {
                let p = (t / s.duration()).clamp(0.0, 1.0);
                let phase = TAU
                    * (880.0 * t + 0.5 * (-620.0 / s.duration()) * t * t);
                let holo = phase.sin() + 0.22 * (phase * 2.0).sin();
                (holo * 0.11 + white * 0.025) * (p * std::f32::consts::PI).sin()
            }
        }
    }

    /// Four-stage Starship ignition, thrust, and atmospheric ascent.
    fn launch_sample(&mut self, t: f32, white: f32) -> f32 {
        self.launch_brown = self.launch_brown * 0.995 + white * 0.005;
        self.launch_low = self.launch_low * 0.985 + white * 0.015;
        self.launch_noise = self.launch_noise * 0.90 + white * 0.10;
        if t < 0.9 {
            let p = (t / 0.9).clamp(0.0, 1.0);
            let sub_f = 55.0 - 23.0 * p;
            let turbine_f = 140.0 + 280.0 * p;
            self.launch_sub_phase = (self.launch_sub_phase + sub_f / self.sr).fract();
            self.launch_turbine_phase =
                (self.launch_turbine_phase + turbine_f / self.sr).fract();
            let sub = (self.launch_sub_phase * TAU).sin();
            let turbine = (self.launch_turbine_phase * TAU).sin();
            let ignition = 1.0 - p;
            return sub * ignition * 0.22
                + turbine * ignition * 0.06
                + white * env_decay(t, 0.10) * 0.12
                + self.launch_noise * ignition * 0.04;
        }
        if t < 3.2 {
            let p = ((t - 0.9) / 2.3).clamp(0.0, 1.0);
            let swell = p * p * (3.0 - 2.0 * p);
            self.launch_sub_phase = (self.launch_sub_phase + 38.0 / self.sr).fract();
            self.launch_harm_phase = (self.launch_harm_phase + 76.0 / self.sr).fract();
            let sub = (self.launch_sub_phase * TAU).sin();
            let harmonic = (self.launch_harm_phase * TAU).sin();
            let flutter = 0.65
                + 0.35
                    * 0.5
                    * ((t * 6.5 * TAU).sin() + (t * 11.3 * TAU).sin());
            let roar = (self.launch_brown * 7.0 + self.launch_low * 0.8) * swell * 0.20;
            let rumble = (sub * 0.12 + harmonic * 0.06) * swell;
            let crackle = self.launch_noise * flutter * swell * 0.08;
            return roar + rumble + crackle;
        }
        let p = ((t - 3.2) / 1.6).clamp(0.0, 1.0);
        let fade = (1.0 - p) * (-3.0 * p).exp();
        let f = 180.0 - 120.0 * p;
        self.launch_ascent_phase = (self.launch_ascent_phase + f / self.sr).fract();
        let ascent = (self.launch_ascent_phase * TAU).sin() * 0.06;
        let shimmer = (t * 261.63 * TAU).sin() * 0.025
            + (t * 392.0 * TAU).sin() * 0.020
            + (t * 523.25 * TAU).sin() * 0.015;
        let roar = (self.launch_brown * 4.0 + self.launch_low * 0.3) * (1.0 - p) * 0.12;
        (ascent + shimmer + roar) * fade
    }

    /// One stereo frame. Returns the final limited sample pair.
    fn render_frame(
        &mut self,
        scene: Scene,
        volume: f32,
        muted: bool,
        events: &mut VecDeque<Sfx>,
    ) -> (f32, f32) {
        while let Some(s) = events.pop_front() {
            self.trigger(s);
        }
        let dt = 1.0 / self.sr;
        self.altitude_smooth += (self.altitude_frac - self.altitude_smooth)
            * (2.5 / self.sr).min(1.0);
        let low_alt = (1.0 - self.altitude_smooth * 2.2).clamp(0.0, 1.0);
        let high_alt = if self.altitude_smooth > 0.5 {
            (self.altitude_smooth - 0.5) * 2.0
        } else {
            0.0
        };

        // Scene crossfade (~0.8 s).
        let target = [
            if scene == Scene::SurfaceDay { 1.0 } else { 0.0 },
            if scene == Scene::Underground { 1.0 } else { 0.0 },
            if scene == Scene::Space { 1.0 } else { 0.0 },
        ];
        for i in 0..3 {
            self.mix[i] += (target[i] - self.mix[i]) * (dt / 0.8);
        }

        let mut out = 0.0f32;

        // ---- Surface day: warm pentatonic chime + soft breeze pad ----
        if self.mix[0] > 0.001 {
            self.chime_t += dt;
            if self.chime_t >= self.chime_next {
                self.chime_t = 0.0;
                self.chime_next = 2.5 + self.next_rand() * 4.0;
                self.chime_idx = (self.chime_idx + 1) % 8;
                self.chime_env = 1.0;
                self.chime_freq = pentatonic_freq(self.chime_idx);
            }
            self.chime_env *= env_decay(dt, 0.9);
            let chime = (self.chime_t * self.chime_freq * TAU).sin()
                * self.chime_env
                * 0.10;
            self.breeze = self.breeze * 0.995 + (self.next_rand() * 2.0 - 1.0) * 0.005;
            let breeze_pad = self.breeze * 6.0 * 0.05 * (1.0 - 0.35 * low_alt);
            let colony_murmur = ((self.hum_t * 55.0 * TAU).sin()
                + 0.45 * (self.hum_t * 82.5 * TAU).sin())
                * 0.018
                * low_alt;
            out += (chime + breeze_pad + colony_murmur) * self.mix[0];
        }

        // ---- Underground: deep warm cavern hum ----
        if self.mix[1] > 0.001 {
            self.hum_t += dt;
            let lfo = 0.5 + 0.5 * (self.hum_t * 0.31 * TAU).sin();
            let hum = (self.hum_t * 55.0 * TAU).sin() * (0.35 + 0.65 * lfo) * 0.16;
            self.hum_noise = self.hum_noise * 0.999 + (self.next_rand() * 2.0 - 1.0) * 0.001;
            let dark = self.hum_noise * 4.0 * 0.05;
            out += (hum + dark) * self.mix[1];
        }

        // ---- Space: dreamy cosmic pad + Schroeder reverb ----
        if self.mix[2] > 0.001 {
            let mut pad = 0.0;
            for (k, f) in [110.0f32, 164.81, 220.0].iter().enumerate() {
                self.pad_ph[k] += (f * (1.0 + 0.002 * (self.hum_t * 0.05 + k as f32)).sin())
                    / self.sr;
                pad += (self.pad_ph[k] * TAU).sin()
                    * (0.033 + high_alt * 0.012 * (k as f32 + 1.0));
            }
            let wet = self.reverb.tick(pad);
            out += (pad * (0.55 - 0.20 * high_alt) + wet * (0.45 + 0.20 * high_alt))
                * self.mix[2];
        }

        // ---- Reactive deep-space / surface-biome ambience ----
        self.ambient_t += dt;
        let space_target = if self.space_mode { 1.0 } else { 0.0 };
        self.space_mix += (space_target - self.space_mix) * (dt / 0.8).min(1.0);
        if self.space_mix > 0.001 {
            let mut space_pad = 0.0;
            for (k, f) in [130.8f32, 196.0, 261.6].iter().enumerate() {
                self.space_ph[k] = (self.space_ph[k] + f / self.sr).fract();
                let breath = 0.6 + 0.4 * (self.ambient_t * 0.09 * TAU + k as f32).sin();
                space_pad += (self.space_ph[k] * TAU).sin() * breath * 0.026;
            }
            out += space_pad * self.space_mix;
        }
        let surface_gain = (1.0 - self.space_mix) * self.mix[0];
        if surface_gain > 0.001 {
            let (f0, f1, harmonic) = match self.biome_id {
                1 => (261.63, 392.0, 0.18),
                2 => (523.25, 783.99, 0.30),
                3 => (98.0, 146.83, 0.35),
                4 => (329.63, 493.88, 0.22),
                _ => (110.0, 164.81, 0.08),
            };
            let mut biome_pad = 0.0;
            for (k, f) in [f0, f1].iter().enumerate() {
                self.biome_ph[k] = (self.biome_ph[k] + f / self.sr).fract();
                let fundamental = (self.biome_ph[k] * TAU).sin();
                let overtone = (self.biome_ph[k] * 2.0 * TAU).sin() * harmonic;
                biome_pad += (fundamental + overtone) * 0.018;
            }
            out += biome_pad * surface_gain;
        }

        // ---- Continuous, quiet charger hum (120 Hz + 240 Hz + 0.4 Hz LFO) ----
        self.charger_t += dt;
        if self.charger_hum > 0.0 {
            let lfo = 0.5 + 0.5 * (self.charger_t * 0.4 * TAU).sin();
            let hum = ((self.charger_t * 120.0 * TAU).sin() * 0.028
                + (self.charger_t * 240.0 * TAU).sin() * 0.012)
                * (0.65 + 0.35 * lfo)
                * self.charger_hum;
            out += hum;
        }

        // ---- Independent tactile/event voices ----
        for index in 0..self.voices.len() {
            if !self.voices[index].active {
                continue;
            }
            self.voices[index].t += dt;
            let t = self.voices[index].t;
            let s = Sfx::from_index(index);
            let proximity = if s.is_work_cue() {
                self.work_proximity
            } else {
                1.0
            };
            out += self.sfx_sample(s, t) * proximity;
            if t >= s.duration() {
                self.voices[index].active = false;
            }
        }

        // ---- Master: volume, mute, soft limiter ----
        let g = if muted { 0.0 } else { unit_value(volume) };
        let l = soft_limit(out * g);
        let r = soft_limit(out * g * 0.98 + l * 0.02);
        (l, r)
    }
}

// ---------------------------------------------------------------- engine

pub struct AudioEngine {
    /// Kept alive: the cpal stream (None => silent fallback).
    _stream: Option<Box<dyn StreamTrait>>,
    pub scene: Arc<AtomicU8>,
    pub volume: Arc<AtomicU32>,
    pub muted: Arc<AtomicBool>,
    pub work_proximity: Arc<AtomicU32>,
    pub charger_hum: Arc<AtomicU32>,
    pub space_mode: Arc<AtomicBool>,
    pub biome_id: Arc<AtomicU32>,
    pub altitude_frac: Arc<AtomicU32>,
    events: Arc<Mutex<VecDeque<Sfx>>>,
    pub active: bool,
}

impl AudioEngine {
    /// Build the engine; silently no-ops when no output device exists.
    pub fn new() -> Self {
        let scene = Arc::new(AtomicU8::new(Scene::SurfaceDay.id()));
        let volume = Arc::new(AtomicU32::new(0.8f32.to_bits()));
        let muted = Arc::new(AtomicBool::new(false));
        let work_proximity = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let charger_hum = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let space_mode = Arc::new(AtomicBool::new(false));
        let biome_id = Arc::new(AtomicU32::new(0));
        let altitude_frac = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let events: Arc<Mutex<VecDeque<Sfx>>> = Arc::new(Mutex::new(VecDeque::new()));

        let mut engine = Self {
            _stream: None,
            scene: scene.clone(),
            volume: volume.clone(),
            muted: muted.clone(),
            work_proximity: work_proximity.clone(),
            charger_hum: charger_hum.clone(),
            space_mode: space_mode.clone(),
            biome_id: biome_id.clone(),
            altitude_frac: altitude_frac.clone(),
            events: events.clone(),
            active: false,
        };

        let host = cpal::default_host();
        let dev = host.default_output_device();
        let cfg = dev.as_ref().and_then(|d| d.default_output_config().ok());
        if let (Some(dev), Some(cfg)) = (dev, cfg) {
            let config = StreamConfig {
                channels: cfg.channels(),
                sample_rate: cfg.sample_rate(),
                buffer_size: match cfg.buffer_size() {
                    cpal::SupportedBufferSize::Range { min, .. } => cpal::BufferSize::Fixed(*min),
                    cpal::SupportedBufferSize::Unknown => cpal::BufferSize::Fixed(480),
                },
            };
            let sr = config.sample_rate as f32;
            let ch = config.channels as usize;
            let mut dsp = DspState::new(sr);
            let mut data = move |data: &mut Data,
                                 scene: Arc<AtomicU8>,
                                 volume: Arc<AtomicU32>,
                                 muted: Arc<AtomicBool>,
                                 work_proximity: Arc<AtomicU32>,
                                 charger_hum: Arc<AtomicU32>,
                                 space_mode: Arc<AtomicBool>,
                                 biome_id: Arc<AtomicU32>,
                                 altitude_frac: Arc<AtomicU32>,
                                 events: Arc<Mutex<VecDeque<Sfx>>>| {
                let sc = Scene::from_id(scene.load(Ordering::Relaxed));
                let vol = f32::from_bits(volume.load(Ordering::Relaxed));
                let mute = muted.load(Ordering::Relaxed);
                dsp.work_proximity = unit_value(f32::from_bits(
                    work_proximity.load(Ordering::Relaxed),
                ));
                dsp.charger_hum = unit_value(f32::from_bits(
                    charger_hum.load(Ordering::Relaxed),
                ));
                dsp.space_mode = space_mode.load(Ordering::Relaxed);
                dsp.biome_id = biome_id.load(Ordering::Relaxed);
                dsp.altitude_frac = unit_value(f32::from_bits(
                    altitude_frac.load(Ordering::Relaxed),
                ));
                // Non-blocking: use an empty queue if the main thread holds the lock.
                let mut q = events.try_lock().ok();
                let mut owned = match q.as_mut() {
                    Some(g) => std::mem::take(&mut **g),
                    None => VecDeque::new(),
                };
                if let Some(samples) = data.as_slice_mut::<f32>() {
                    for frame in samples.chunks_mut(ch) {
                        let (l, r) = dsp.render_frame(sc, vol, mute, &mut owned);
                        for (c, slot) in frame.iter_mut().enumerate() {
                            *slot = if c == 0 { l } else { r };
                        }
                    }
                }
                if let Some(g) = q.as_mut() {
                    **g = owned;
                }
            };
            let cb = move |d: &mut Data, _info: &cpal::OutputCallbackInfo| {
                data(
                    d,
                    scene.clone(),
                    volume.clone(),
                    muted.clone(),
                    work_proximity.clone(),
                    charger_hum.clone(),
                    space_mode.clone(),
                    biome_id.clone(),
                    altitude_frac.clone(),
                    events.clone(),
                )
            };
            match dev.build_output_stream_raw(
                config,
                SampleFormat::F32,
                cb,
                |e| eprintln!("[audio] {e}"),
                None,
            ) {
                Ok(stream) => {
                    let _ = stream.play();
                    engine._stream = Some(Box::new(stream));
                    engine.active = true;
                    println!("[audio] output stream @ {} Hz", sr as u32);
                }
                Err(e) => eprintln!("[audio] no stream: {e}"),
            }
        } else {
            println!("[audio] silent fallback (no output device)");
        }
        engine
    }

    pub fn set_scene(&self, s: Scene) {
        self.scene.store(s.id(), Ordering::Relaxed);
    }

    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.to_bits(), Ordering::Relaxed);
    }

    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Relaxed);
    }

    pub fn set_work_proximity(&self, p: f32) {
        self.work_proximity
            .store(unit_value(p).to_bits(), Ordering::Relaxed);
    }

    pub fn set_charger_hum(&self, h: f32) {
        self.charger_hum
            .store(unit_value(h).to_bits(), Ordering::Relaxed);
    }

    pub fn set_space_mode(&self, in_space: bool) {
        self.space_mode.store(in_space, Ordering::Relaxed);
    }

    pub fn set_biome(&self, theme_id: u32) {
        self.biome_id.store(theme_id, Ordering::Relaxed);
    }

    pub fn set_altitude_frac(&self, frac: f32) {
        self.altitude_frac
            .store(unit_value(frac).to_bits(), Ordering::Relaxed);
    }

    pub fn trigger(&self, s: Sfx) {
        if let Ok(mut q) = self.events.lock() && q.len() < 8 {
            q.push_back(s);
        }
    }

    /// A short ascending two-note crystalline cue for new exploration and
    /// landmark discoveries. The DSP voice has a fixed, finite duration.
    pub fn play_discovery_chime(&self) {
        self.trigger(Sfx::DiscoveryChime);
    }
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_limiter_bounded_and_monotonic() {
        let mut prev = -1.0;
        for i in -4000..4000 {
            let x = i as f32 * 0.01;
            let y = soft_limit(x);
            assert!(y.is_finite() && y.abs() <= 1.0);
            assert!(y >= prev - 1e-6);
            prev = y;
        }
        assert!(soft_limit(0.0).abs() < 1e-6);
    }

    #[test]
    fn pentatonic_scale_is_warm_and_ordered() {
        let mut prev = 0.0;
        for i in 0..8 {
            let f = pentatonic_freq(i);
            assert!(f > prev);
            assert!(f > 400.0 && f < 2200.0);
            prev = f;
        }
        assert_eq!(pentatonic_freq(8), pentatonic_freq(0));
    }

    #[test]
    fn envelopes_decay() {
        assert_eq!(env_decay(0.0, 0.1), 1.0);
        assert!(env_decay(0.1, 0.1) < 0.4);
        assert!(env_decay(1.0, 0.1) < 0.001);
    }

    #[test]
    fn schroeder_reverb_stable_and_bounded() {
        let sr = 44_100.0;
        let mut rv = Schroeder::new(sr);
        let mut peak = 0.0f32;
        for i in 0..sr as usize {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let y = rv.tick(x);
            assert!(y.is_finite());
            peak = peak.max(y.abs());
        }
        assert!(peak <= 1.0, "reverb exploded: {peak}");
        let mut rv2 = Schroeder::new(sr);
        for i in 0..sr as usize {
            let y = rv2.tick((i as f32 * 0.01).sin() * 0.5);
            assert!(y.abs() < 4.0);
        }
    }

    #[test]
    fn dsp_frames_finite_and_bounded_all_scenes() {
        for scene in [Scene::SurfaceDay, Scene::Underground, Scene::Space] {
            let mut dsp = DspState::new(44_100.0);
            let mut q = VecDeque::new();
            q.push_back(Sfx::MineClink);
            q.push_back(Sfx::BuildThud);
            q.push_back(Sfx::TechUnlock);
            q.push_back(Sfx::RocketLaunch);
            for i in 0..44_100 {
                let (l, r) = dsp.render_frame(scene, 0.8, false, &mut q);
                assert!(l.is_finite() && r.is_finite(), "{scene:?} NaN at {i}");
                assert!(l.abs() <= 1.0 && r.abs() <= 1.0, "{scene:?} clipped");
            }
        }
    }

    #[test]
    fn tactile_cues_charger_hum_and_liftoff_roar_are_finite_and_audible() {
        let sr = 8_000.0;
        let cues = [
            Sfx::MineClink,
            Sfx::WoodChop,
            Sfx::PickClink,
            Sfx::HammerTap,
            Sfx::EnergyShare,
            Sfx::BuildThud,
            Sfx::TechUnlock,
            Sfx::MilestoneFanfare,
            Sfx::RocketLaunch,
        ];
        for cue in cues {
            let mut dsp = DspState::new(sr);
            let mut q = VecDeque::new();
            q.push_back(cue);
            let mut samples = Vec::new();
            for _ in 0..(sr as usize * 5) {
                // Isolate the event from ambience while testing its envelope.
                dsp.mix = [0.0; 3];
                let (l, r) = dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut q);
                assert!(l.is_finite() && r.is_finite());
                assert!(l.abs() <= 1.0 && r.abs() <= 1.0);
                samples.push(l);
            }
            let active_frames = (cue.duration() * sr) as usize;
            let active_rms = (samples[..active_frames].iter().map(|x| x * x).sum::<f32>()
                / active_frames as f32)
                .sqrt();
            assert!(active_rms > 0.00001, "{cue:?} is not audible");
            let tail_start = samples.len() - (sr as usize / 4);
            let tail_rms = (samples[tail_start..].iter().map(|x| x * x).sum::<f32>()
                / (samples.len() - tail_start) as f32)
                .sqrt();
            assert!(tail_rms < 0.0001, "{cue:?} did not decay: {tail_rms}");
        }

        let mut hum_dsp = DspState::new(sr);
        hum_dsp.charger_hum = 1.0;
        let mut hum_q = VecDeque::new();
        let mut hum_samples = Vec::new();
        for _ in 0..sr as usize {
            hum_dsp.mix = [0.0; 3];
            let (l, _) = hum_dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut hum_q);
            hum_samples.push(l);
        }
        let hum_rms = (hum_samples.iter().map(|x| x * x).sum::<f32>() / hum_samples.len() as f32)
            .sqrt();
        assert!(hum_rms > 0.0001 && hum_rms <= 0.045);
        hum_dsp.charger_hum = 0.0;
        for _ in 0..(sr as usize / 4) {
            hum_dsp.mix = [0.0; 3];
            let (l, _) = hum_dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut hum_q);
            assert!(l.abs() < 0.0001);
        }

        // Work cues fade with proximity, while a directly triggered legacy
        // MineClink remains audible at zero proximity.
        let mut prox_dsp = DspState::new(sr);
        prox_dsp.work_proximity = 0.0;
        let mut prox_q = VecDeque::new();
        prox_q.push_back(Sfx::PickClink);
        for _ in 0..1000 {
            prox_dsp.mix = [0.0; 3];
            let (l, _) = prox_dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut prox_q);
            assert_eq!(l, 0.0);
        }
        prox_q.push_back(Sfx::MineClink);
        let mut legacy_rms = 0.0f32;
        for _ in 0..1000 {
            prox_dsp.mix = [0.0; 3];
            let (l, _) = prox_dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut prox_q);
            legacy_rms += l * l;
        }
        assert!(legacy_rms > 0.0);
    }

    #[test]
    fn discovery_chime_is_finite_bounded_and_finite_duration() {
        let sample_rate = 8_000.0f32;
        let mut dsp = DspState::new(sample_rate);
        let duration = Sfx::DiscoveryChime.duration();
        let mut audible = false;
        let mut peak = 0.0f32;
        for i in 0..(sample_rate as usize * 2) {
            let sample = dsp.sfx_sample(Sfx::DiscoveryChime, i as f32 / sample_rate);
            assert!(sample.is_finite(), "non-finite chime sample at {i}");
            assert!(sample.abs() <= 1.0, "unbounded chime sample: {sample}");
            peak = peak.max(sample.abs());
            audible |= sample.abs() > 0.0001;
        }
        assert!(audible, "chime was silent");
        assert!(peak > 0.01 && peak <= 0.35, "unexpected chime peak: {peak}");
        assert_eq!(
            dsp.sfx_sample(Sfx::DiscoveryChime, duration + 0.5),
            0.0,
            "chime did not end after its bounded duration"
        );

        let engine = AudioEngine::new();
        engine.play_discovery_chime();
        assert!(
            engine.events.lock().unwrap().contains(&Sfx::DiscoveryChime),
            "public discovery chime did not queue its DSP voice"
        );
    }

    #[test]
    fn deep_mining_and_cutaway_sfx_are_finite_and_bounded() {
        let sample_rate = 8_000.0f32;
        for cue in [
            Sfx::DeepDrill,
            Sfx::ShaftLift,
            Sfx::CoreBoreSurge,
            Sfx::CutawaySweep,
        ] {
            let mut dsp = DspState::new(sample_rate);
            let frames = (cue.duration() * sample_rate) as usize;
            let mut audible = false;
            for i in 0..frames {
                let sample = dsp.sfx_sample(cue, i as f32 / sample_rate);
                assert!(sample.is_finite(), "{cue:?} produced a non-finite sample");
                assert!(sample.abs() <= 1.0, "{cue:?} exceeded full scale");
                audible |= sample.abs() > 0.0001;
            }
            assert!(audible, "{cue:?} was silent");
            assert_eq!(dsp.sfx_sample(cue, cue.duration()), 0.0);
        }
    }

    #[test]
    fn engine_builds_or_falls_back_silently() {
        let e = AudioEngine::new();
        e.set_scene(Scene::Space);
        e.set_volume(0.5);
        e.set_muted(true);
        e.set_work_proximity(0.25);
        e.set_charger_hum(0.5);
        e.trigger(Sfx::RocketLaunch);
        assert_eq!(e.scene.load(Ordering::Relaxed), Scene::Space.id());
        assert!(e.volume.load(Ordering::Relaxed) == 0.5f32.to_bits());
        assert_eq!(e.work_proximity.load(Ordering::Relaxed), 0.25f32.to_bits());
        assert_eq!(e.charger_hum.load(Ordering::Relaxed), 0.5f32.to_bits());
    }

    #[test]
    fn new_sfx_and_space_biome_modes_are_finite_and_bounded() {
        let mut dsp = DspState::new(44_100.0);
        let mut q = VecDeque::new();
        for sfx in [Sfx::GodPowerCast, Sfx::DropPodLand, Sfx::GeneSplice] {
            q.push_back(sfx);
            let mut peak = 0.0f32;
            for _ in 0..4_410 {
                let (l, r) = dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut q);
                assert!(l.is_finite() && r.is_finite() && l.abs() <= 1.0 && r.abs() <= 1.0);
                peak = peak.max(l.abs().max(r.abs()));
            }
            assert!(peak > 0.005, "{sfx:?} produced near-silent audio ({peak})");
        }
        for biome in 0..5u32 {
            dsp.biome_id = biome;
            dsp.space_mode = biome == 4;
            for _ in 0..2_048 {
                let (l, r) = dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut q);
                assert!(l.is_finite() && r.is_finite() && l.abs() <= 1.0 && r.abs() <= 1.0);
            }
        }
    }

    #[test]
    fn dyson_vault_and_altitude_are_finite_audible_and_bounded() {
        let engine = AudioEngine::new();
        for frac in [0.0, 0.5, 1.0] {
            engine.set_altitude_frac(frac);
            assert_eq!(
                f32::from_bits(engine.altitude_frac.load(Ordering::Relaxed)),
                frac
            );
            for sfx in [Sfx::DysonChime, Sfx::VaultAwaken] {
                let mut dsp = DspState::new(8_000.0);
                dsp.mix = [0.0; 3];
                dsp.altitude_frac = frac;
                let mut q = VecDeque::from([sfx]);
                let mut peak = 0.0f32;
                for _ in 0..(dsp.sr as usize * 3) {
                    dsp.mix = [0.0; 3];
                    let (l, r) = dsp.render_frame(Scene::SurfaceDay, 1.0, false, &mut q);
                    assert!(l.is_finite() && r.is_finite());
                    assert!(l.abs() <= 1.0 && r.abs() <= 1.0);
                    peak = peak.max(l.abs().max(r.abs()));
                }
                assert!(peak > 0.005, "{sfx:?} was silent at altitude {frac}");
            }
        }
    }
}
