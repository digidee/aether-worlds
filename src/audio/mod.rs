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
        }
    }

    fn is_work_cue(self) -> bool {
        matches!(
            self,
            Sfx::WoodChop | Sfx::PickClink | Sfx::HammerTap | Sfx::EnergyShare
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
    reverb: Schroeder,
    // Independent event voices; a voice is never shared by two cues.
    voices: [SfxVoice; 10],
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
            reverb: Schroeder::new(sr),
            voices: [SfxVoice::default(); 10],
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
        self.voices[index] = SfxVoice { t: 0.0, active: true };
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
            let breeze_pad = self.breeze * 6.0 * 0.05;
            out += (chime + breeze_pad) * self.mix[0];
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
                pad += (self.pad_ph[k] * TAU).sin() * 0.033;
            }
            let wet = self.reverb.tick(pad);
            out += (pad * 0.55 + wet * 0.45) * self.mix[2];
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
        let events: Arc<Mutex<VecDeque<Sfx>>> = Arc::new(Mutex::new(VecDeque::new()));

        let mut engine = Self {
            _stream: None,
            scene: scene.clone(),
            volume: volume.clone(),
            muted: muted.clone(),
            work_proximity: work_proximity.clone(),
            charger_hum: charger_hum.clone(),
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
}
