//! Dauerton des eigenen Autos: Motor und Reifen, Abtastwert für Abtastwert erzeugt.

use std::{
    f32::consts::TAU,
    sync::atomic::{AtomicU64, Ordering},
};

use super::{Motor, synth::low_pass};
use crate::scene::Noise;

/// So lange läuft der Ton ohne Auffrischung weiter; das überbrückt Ruckler im Bild.
const PATIENCE: f32 = 0.25;
/// Dauer des Ein- und Ausblendens in Sekunden.
const FADE: f32 = 0.2;
/// Zeit in Sekunden, in der Drehzahl, Last und Quietschen neuen Vorgaben folgen.
const GLIDE: f32 = 0.05;
/// Zündungen je Sekunde im Leerlauf und bei voller Drehzahl.
const IDLE: f32 = 48.0;
const REDLINE: f32 = 165.0;
/// Stärke der Teiltöne bei vollem Klang. Der erste gehört zum Umlauf aus zwei Zündungen;
/// weil sie ungleich ausfallen, blubbert der Motor.
const PARTIALS: [f32; 10] = [0.5, 1.0, 0.4, 0.8, 0.35, 0.7, 0.3, 0.6, 0.25, 0.5];
/// Lautstärken neben Treffern, deren Scheitel bei 0,4 bis 0,85 liegen.
const ENGINE_LEVEL: f32 = 0.04;
const SKID_LEVEL: f32 = 0.05;

/// Große Diesel zünden um diesen Anteil langsamer.
const DEEP_PITCH: f32 = 0.58;

const JET: u16 = 1 << 15;
/// Bis zu dieser Drehzahl, der im Stand, schweigt das Triebwerk.
const JET_IDLE: f32 = 0.13;
const DEEP: u16 = 1 << 14;
/// Triebwerk: Pfeifen des Verdichters in Schwingungen je Sekunde bei Leerlauf und Volllast,
/// und Lautstärken von Pfeifen und Rauschen.
const WHINE: (f32, f32) = (430.0, 1500.0);
const WHINE_LEVEL: f32 = 0.022;
const ROAR_LEVEL: f32 = 0.055;

/// Übergibt die Vorgaben ohne Sperre an den Tonthread. Alle Werte stehen mit einem Zähler
/// in einer Zahl: So passen sie stets zusammen, und auch gleiche Werte gelten als Auffrischung.
#[derive(Default)]
pub(super) struct Controls(AtomicU64);

impl Controls {
    pub(super) fn set(&self, motor: Motor) {
        // Die obersten Bits des Zählers sagen, ob es ein Triebwerk oder ein Diesel ist.
        let count = (self.0.load(Ordering::Relaxed) as u16).wrapping_add(1) & !(JET | DEEP);
        let count = if motor.jet { count | JET } else { count };
        let count = if motor.deep { count | DEEP } else { count };
        let packed = [motor.skid, motor.load, motor.revs].into_iter().fold(0, |packed, value| {
            // Die Umwandlung macht aus NaN eine 0.
            let step = (value.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
            (packed << 16) | u64::from(step)
        });
        self.0.store((packed << 16) | u64::from(count), Ordering::Relaxed);
    }

    pub(super) fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// Ein Wert, der sich gleichmäßig auf sein Ziel zubewegt und es genau erreicht.
pub(super) struct Ramp {
    value: f32,
    step: f32,
}

impl Ramp {
    /// Von 0 nach 1 dauert es `seconds`.
    pub(super) fn new(value: f32, seconds: f32, rate: f32) -> Self {
        Self { value, step: 1.0 / (seconds * rate) }
    }

    pub(super) fn toward(&mut self, target: f32) -> f32 {
        self.value += (target - self.value).clamp(-self.step, self.step);
        self.value
    }
}

/// Geglättetes Rauschen, bei jeder Abtastrate gleich stark (Streuung 1).
struct Drift {
    value: f32,
    share: f32,
    gain: f32,
}

impl Drift {
    fn new(cutoff: f32, rate: f32) -> Self {
        let share = low_pass(cutoff, rate);
        // Gleichverteiltes Rauschen von -1 bis 1 streut mit der Wurzel aus 1/3, der Tiefpass
        // lässt davon den Anteil share / (2 - share) der Leistung durch.
        Self { value: 0.0, share, gain: (3.0 * (2.0 - share) / share).sqrt() }
    }

    /// Ausreißer sind auf 2 begrenzt.
    fn next(&mut self, noise: &mut Noise) -> f32 {
        self.value += (2.0 * noise.unit() - 1.0 - self.value) * self.share;
        (self.value * self.gain).clamp(-2.0, 2.0)
    }
}

pub(super) struct Engine {
    rate: f32,
    /// Zuletzt gesehener Stand von [`Controls`].
    seen: u64,
    /// So viele Abtastwerte gilt die letzte Vorgabe noch.
    fresh: u32,
    target: Motor,
    now: Motor,
    /// Anteil, um den sich `now` je Abtastwert dem Ziel nähert.
    glide: f32,
    presence: Ramp,
    /// Lage im Umlauf des Motors und in der Schwingung der Reifen, von 0 bis 1.
    cycle: f32,
    squeal: f32,
    whine: f32,
    /// Anteil des Triebwerks, damit der Wechsel des Autos nicht knackt.
    turbine: Ramp,
    /// Anteil des Diesels.
    diesel: Ramp,
    noise: Noise,
    /// Leichtes Schwanken der Tonhöhen, damit der Dauerton nicht künstlich steht.
    wander: Drift,
    /// Ansaugen und Auspuff.
    breath: Drift,
    /// Raues Reiben der Reifen.
    grit: Drift,
    /// Abgasstrahl des Triebwerks.
    roar: Drift,
}

impl Engine {
    /// `rate` ist die Zahl der Abtastwerte je Sekunde.
    pub(super) fn new(rate: u32) -> Self {
        let rate = rate as f32;
        Self {
            rate,
            seen: 0,
            fresh: 0,
            target: Motor::default(),
            now: Motor::default(),
            glide: 1.0 - (-1.0 / (GLIDE * rate)).exp(),
            presence: Ramp::new(0.0, FADE, rate),
            cycle: 0.0,
            squeal: 0.0,
            whine: 0.0,
            turbine: Ramp::new(0.0, FADE, rate),
            diesel: Ramp::new(0.0, FADE, rate),
            noise: Noise::default(),
            wander: Drift::new(3.0, rate),
            breath: Drift::new(500.0, rate),
            grit: Drift::new(140.0, rate),
            roar: Drift::new(900.0, rate),
        }
    }

    /// Übernimmt den Stand von [`Controls::get`], falls er neu ist.
    pub(super) fn control(&mut self, packed: u64) {
        if packed == self.seen {
            return;
        }
        self.seen = packed;
        self.fresh = (PATIENCE * self.rate) as u32;
        let part = |place: u32| f32::from((packed >> (16 * place)) as u16) / f32::from(u16::MAX);
        let is = |flag| packed as u16 & flag != 0;
        self.target =
            Motor { revs: part(1), load: part(2), skid: part(3), jet: is(JET), deep: is(DEEP) };
        // Aus der Stille heraus gibt es keinen alten Ton, von dem aus er gleiten müsste.
        if self.presence.value <= 0.0 {
            self.now = self.target;
        }
    }

    /// Nächster Abtastwert; genau 0, solange der Motor aus ist.
    pub(super) fn next_sample(&mut self) -> f32 {
        let running = self.fresh > 0;
        self.fresh = self.fresh.saturating_sub(1);
        let presence = self.presence.toward(f32::from(u8::from(running)));
        if presence <= 0.0 {
            return 0.0;
        }
        self.now.revs += (self.target.revs - self.now.revs) * self.glide;
        self.now.load += (self.target.load - self.now.load) * self.glide;
        self.now.skid += (self.target.skid - self.now.skid) * self.glide;
        let wander = self.wander.next(&mut self.noise);
        let turbine = self.turbine.toward(f32::from(u8::from(self.target.jet)));
        let mut motor = 0.0;
        if turbine < 1.0 {
            motor += (1.0 - turbine) * self.engine(wander);
        }
        if turbine > 0.0 {
            motor += turbine * self.jet(wander);
        }
        presence * (motor + self.tyres(wander))
    }

    /// Ein Pfeifen, das mit der Drehzahl steigt, über breitem Rauschen, das mit der Last kommt.
    /// Im Stand ohne Gas ist es still.
    fn jet(&mut self, wander: f32) -> f32 {
        let Motor { revs, load, .. } = self.now;
        let pitch = (WHINE.0 + (WHINE.1 - WHINE.0) * revs) * (1.0 + 0.006 * wander);
        self.whine = (self.whine + pitch / self.rate).fract();
        let angle = self.whine * TAU;
        let whine = angle.sin() + 0.4 * (2.0 * angle).sin();
        let roar = self.roar.next(&mut self.noise);
        let awake = (load + (revs - JET_IDLE) / 0.25).clamp(0.0, 1.0);
        awake
            * (WHINE_LEVEL * (0.5 + 0.5 * revs) * whine
                + ROAR_LEVEL * (0.25 + 0.5 * load + 0.25 * revs) * roar)
    }

    fn engine(&mut self, wander: f32) -> f32 {
        let Motor { revs, load, .. } = self.now;
        let deep = self.diesel.toward(f32::from(u8::from(self.target.deep)));
        let pitch = (1.0 - (1.0 - DEEP_PITCH) * deep) * (1.0 + 0.012 * wander);
        let ignitions = (IDLE + (REDLINE - IDLE) * revs) * pitch;
        self.cycle = (self.cycle + 0.5 * ignitions / self.rate).fract();
        // Unter Last treten die hohen Teiltöne hervor.
        let brightness = 0.6 + 0.25 * load;
        let (mut sine, cosine) = (self.cycle * TAU).sin_cos();
        let (mut previous, mut share, mut sum) = (0.0, 1.0, 0.0);
        for partial in PARTIALS {
            sum += partial * share * sine;
            share *= brightness;
            // Der Sinus des nächsten Vielfachen folgt aus den beiden davor.
            (previous, sine) = (sine, 2.0 * cosine * sine - previous);
        }
        let breath = self.breath.next(&mut self.noise) * (0.1 + 0.2 * load);
        ENGINE_LEVEL * (0.5 + 0.5 * load) * (sum + breath)
    }

    fn tyres(&mut self, wander: f32) -> f32 {
        let skid = self.now.skid;
        let pitch = (780.0 + 170.0 * skid) * (1.0 + 0.04 * wander);
        self.squeal = (self.squeal + pitch / self.rate).fract();
        let angle = self.squeal * TAU;
        // Mit Rauschen malgenommen, wird aus dem Pfeifton ein Reiben um dieselbe Tonhöhe.
        let rub = 0.35 + 0.65 * self.grit.next(&mut self.noise);
        SKID_LEVEL * skid * rub * (angle.sin() + 0.35 * (2.0 * angle).sin())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATES: [u32; 5] = [8_000, 22_050, 44_100, 48_000, 192_000];
    const FULL: Motor = Motor { revs: 1.0, load: 1.0, skid: 1.0, jet: false, deep: false };
    const JET_FULL: Motor = Motor { jet: true, ..FULL };

    /// Rendert `seconds` und frischt den Ton dabei `frames` mal je Sekunde auf.
    fn drive(
        engine: &mut Engine,
        seconds: f32,
        frames: u32,
        motor: impl Fn(u32) -> Motor,
    ) -> Vec<f32> {
        let controls = Controls(AtomicU64::new(engine.seen));
        let every = engine.rate as u32 / frames;
        let samples = 0..(seconds * engine.rate) as u32;
        samples
            .map(|index| {
                if index % every == 0 {
                    controls.set(motor(index / every));
                    engine.control(controls.get());
                }
                engine.next_sample()
            })
            .collect()
    }

    fn silence(engine: &mut Engine, seconds: f32) -> Vec<f32> {
        (0..(seconds * engine.rate) as u32).map(|_| engine.next_sample()).collect()
    }

    fn largest(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |most, sample| most.max(sample.abs()))
    }

    fn largest_jump(samples: &[f32]) -> f32 {
        samples.windows(2).fold(0.0, |most, pair| most.max((pair[1] - pair[0]).abs()))
    }

    fn loudness(samples: &[f32]) -> f32 {
        (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn abrupt_controls_never_click() {
        for rate in RATES {
            let mut steady = Engine::new(rate);
            let usual = largest_jump(&drive(&mut steady, 2.0, 60, |_| FULL));
            for frames in [5, 30, 144] {
                let mut engine = Engine::new(rate);
                let mut heard = vec![0.0];
                // Alle Werte springen in jedem Bild, danach endet der Ton und setzt wieder ein.
                let flip = |frame| if frame % 2 == 0 { FULL } else { Motor::default() };
                for _ in 0..2 {
                    heard.extend(drive(&mut engine, 1.0, frames, flip));
                    heard.extend(silence(&mut engine, 0.6));
                }
                let jump = largest_jump(&heard);
                assert!(jump < 1.25 * usual, "{rate} Hz, {frames} Bilder: {jump} statt {usual}");
            }
        }
    }

    #[test]
    fn it_fades_by_itself_when_nobody_refreshes_it() {
        for rate in RATES {
            let mut engine = Engine::new(rate);
            assert_eq!(largest(&silence(&mut engine, 0.1)), 0.0, "Stille vor dem ersten Aufruf");
            // Fünf Bilder je Sekunde sind ein Ruckler, kein Ende.
            let heard = drive(&mut engine, 1.0, 5, |_| FULL);
            let late = heard.len() / 2;
            assert!(heard[late..].chunks(rate as usize / 20).all(|part| largest(part) > 0.02));
            let fading = silence(&mut engine, PATIENCE + FADE + 0.05);
            assert!(largest(&fading) > 0.02, "{rate} Hz");
            assert_eq!(largest(&silence(&mut engine, 0.5)), 0.0, "{rate} Hz");
        }
    }

    #[test]
    fn the_level_is_low_and_the_same_at_every_rate() {
        let reference = loudness(&drive(&mut Engine::new(48_000), 3.0, 60, |_| FULL));
        for rate in RATES {
            let heard = drive(&mut Engine::new(rate), 3.0, 60, |_| FULL);
            assert!(largest(&heard) < 0.4, "{rate} Hz: {}", largest(&heard));
            let ratio = loudness(&heard) / reference;
            assert!((0.8..1.25).contains(&ratio), "{rate} Hz: {ratio}");
        }
    }

    #[test]
    fn a_jet_sounds_different_but_is_about_as_loud() {
        for rate in RATES {
            let level = |motor| loudness(&drive(&mut Engine::new(rate), 2.0, 60, |_| motor));
            let quiet = |motor| level(Motor { skid: 0.0, ..motor });
            let ratio = quiet(JET_FULL) / quiet(FULL);
            assert!((0.5..1.6).contains(&ratio), "{rate} Hz: {ratio}");
            assert!(largest(&drive(&mut Engine::new(rate), 2.0, 60, |_| JET_FULL)) < 0.4);
            let resting = Motor { revs: 0.12, load: 0.0, skid: 0.0, ..JET_FULL };
            // Ganz am Anfang blendet noch der gewöhnliche Motor aus.
            let heard = drive(&mut Engine::new(rate), 2.0, 60, |_| resting);
            assert!(largest(&heard[heard.len() / 2..]) < 1e-3, "im Stand still");
            // Der Wechsel des Autos blendet über.
            let swap = |frame| if frame / 40 % 2 == 0 { FULL } else { JET_FULL };
            let usual = [FULL, JET_FULL]
                .map(|motor| largest_jump(&drive(&mut Engine::new(rate), 2.0, 60, |_| motor)));
            let jump = largest_jump(&drive(&mut Engine::new(rate), 3.0, 60, swap));
            assert!(jump < 1.25 * (usual[0].max(usual[1])), "{rate} Hz: {jump} statt {usual:?}");
        }
    }

    #[test]
    fn a_diesel_is_deeper_and_about_as_loud() {
        let heard = |deep| {
            let motor = Motor { revs: 0.5, load: 1.0, deep, ..Motor::default() };
            let mut engine = Engine::new(48_000);
            let samples = drive(&mut engine, 2.0, 60, |_| motor);
            // Jeder Umlauf beginnt mit einem Sprung der Lage zurück auf 0.
            let (mut turns, mut before) = (0, engine.cycle);
            for _ in 0..4800 {
                engine.next_sample();
                turns += u32::from(engine.cycle < before);
                before = engine.cycle;
            }
            (turns, loudness(&samples))
        };
        let ((usual, loud), (deep, deep_loud)) = (heard(false), heard(true));
        assert!(deep > 0 && 4 * deep < 3 * usual, "{deep} statt {usual} Umläufe");
        assert!((0.8..1.25).contains(&(deep_loud / loud)));
    }

    #[test]
    fn load_and_skidding_are_audible() {
        let level = |motor| loudness(&drive(&mut Engine::new(48_000), 2.0, 60, |_| motor));
        let idle = level(Motor::default());
        let load = level(Motor { load: 1.0, ..Motor::default() });
        let skid = level(Motor { skid: 1.0, ..Motor::default() });
        assert!(idle > 0.005 && load > 1.5 * idle && skid > 1.5 * idle, "{idle} {load} {skid}");
    }

    #[test]
    fn unusable_controls_count_as_the_nearest_usable_ones() {
        let read = |value| {
            let controls = Controls::default();
            controls.set(Motor { revs: value, load: value, skid: value, jet: false, deep: false });
            let mut engine = Engine::new(8_000);
            engine.control(controls.get());
            assert!((0..8_000).all(|_| engine.next_sample().is_finite()));
            engine.target
        };
        for value in [f32::NAN, f32::NEG_INFINITY, -3.0] {
            assert_eq!(read(value), Motor::default());
        }
        for value in [f32::INFINITY, 7.0] {
            assert_eq!(read(value), FULL);
        }
    }

    #[test]
    fn values_keep_their_place_on_the_way() {
        let controls = Controls::default();
        // Der Zähler läuft dabei über.
        for _ in 0..=u16::MAX {
            controls.set(FULL);
        }
        controls.set(Motor { revs: 1.0, ..Motor::default() });
        let mut engine = Engine::new(8_000);
        engine.control(controls.get());
        assert_eq!(engine.target, Motor { revs: 1.0, ..Motor::default() });
        controls.set(Motor { skid: 1.0, jet: true, deep: true, ..Motor::default() });
        engine.control(controls.get());
        assert_eq!(engine.target, Motor { skid: 1.0, jet: true, deep: true, ..Motor::default() });
    }

    #[test]
    fn a_ramp_reaches_its_target_exactly() {
        let mut ramp = Ramp::new(0.36, 0.02, 8_000.0);
        let values: Vec<f32> = (0..160).map(|_| ramp.toward(0.0)).collect();
        assert!(values.is_sorted_by(|a, b| a >= b));
        assert_eq!(values.last(), Some(&0.0));
        // Ohne Änderung bleibt die Lautstärke auf das Bit gleich.
        assert_eq!(Ramp::new(0.49, 0.02, 8_000.0).toward(0.49).to_bits(), 0.49_f32.to_bits());
    }
}
