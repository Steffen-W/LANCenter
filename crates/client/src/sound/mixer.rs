//! Mischt gleichzeitige Klänge und den Dauerton zu einem Signal.

use std::sync::Arc;

use super::{Sound, motor::Engine, synth};

/// Höchstzahl gleichzeitiger Stimmen, insgesamt und je Klang.
const MAX_VOICES: usize = 24;
const MAX_SAME: usize = 3;
/// Knapp unter 1, denn ganzzahlige Ausgabeformate können die 1 selbst nicht darstellen.
const LIMIT: f32 = 0.99;

struct Voice {
    sound: Sound,
    clip: Arc<[f32]>,
    volume: f32,
    /// Nächster Abtastwert in `clip`.
    position: usize,
}

pub(super) struct Mixer {
    /// In der Reihenfolge von [`Sound::ALL`].
    clips: Vec<Arc<[f32]>>,
    voices: Vec<Voice>,
    engine: Engine,
}

impl Mixer {
    /// `rate` ist die Zahl der Abtastwerte je Sekunde.
    pub(super) fn new(rate: u32) -> Self {
        let clips = synth::clips(rate).map(Arc::from).collect();
        Self { clips, voices: Vec::with_capacity(MAX_VOICES), engine: Engine::new(rate) }
    }

    /// Beginnt einen Klang. Bei zu vielen Stimmen weicht die, die am ehesten endet: So
    /// verdrängen viele kurze Schüsse keine lange Explosion.
    pub(super) fn start(&mut self, sound: Sound, volume: f32) {
        let Some(clip) = self.clips.get(sound as usize) else { return };
        if volume.is_nan() || volume <= 0.0 {
            return;
        }
        let same = self.voices.iter().filter(|voice| voice.sound == sound).count();
        if same == MAX_SAME || self.voices.len() == MAX_VOICES {
            let ending = (self.voices.iter().enumerate())
                .filter(|(_, voice)| same < MAX_SAME || voice.sound == sound)
                .min_by_key(|(_, voice)| voice.clip.len() - voice.position);
            if let Some((place, _)) = ending {
                self.voices.swap_remove(place);
            }
        }
        let voice = Voice { sound, clip: Arc::clone(clip), volume: volume.min(1.0), position: 0 };
        self.voices.push(voice);
    }

    /// Gibt dem Dauerton neue Vorgaben, siehe [`Engine::control`].
    pub(super) fn control(&mut self, packed: u64) {
        self.engine.control(packed);
    }

    /// Nächster Abtastwert der Mischung, stets zwischen -1 und 1.
    pub(super) fn next_sample(&mut self) -> f32 {
        let mut sum = self.engine.next_sample();
        self.voices.retain_mut(|voice| {
            let Some(sample) = voice.clip.get(voice.position) else { return false };
            sum += sample * voice.volume;
            voice.position += 1;
            true
        });
        LIMIT * sum.tanh()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{Motor, motor::Controls},
        *,
    };

    const RATE: u32 = 8_000;

    #[test]
    fn overload_keeps_voices_and_level_bounded() {
        let mut mixer = Mixer::new(RATE);
        for sound in Sound::ALL.into_iter().cycle().take(5_000) {
            mixer.start(sound, f32::INFINITY);
            assert!(mixer.voices.len() <= MAX_VOICES);
            assert!(mixer.next_sample().abs() <= LIMIT);
        }
        assert_eq!(mixer.voices.len(), MAX_VOICES);
        assert_eq!(mixer.voices.capacity(), MAX_VOICES);
    }

    #[test]
    fn many_shots_never_displace_the_nuke() {
        let mut mixer = Mixer::new(RATE);
        mixer.start(Sound::Nuke, 1.0);
        for _ in 0..100 {
            mixer.start(Sound::Rivet, 1.0);
            mixer.next_sample();
        }
        let count = |sound| mixer.voices.iter().filter(|voice| voice.sound == sound).count();
        assert_eq!((count(Sound::Nuke), count(Sound::Rivet)), (1, MAX_SAME));
    }

    #[test]
    fn finished_voices_are_gone() {
        let mut mixer = Mixer::new(RATE);
        mixer.start(Sound::Rivet, 1.0);
        let heard: f32 = (0..RATE).map(|_| mixer.next_sample().abs()).sum();
        assert!(heard > 0.0);
        assert!(mixer.voices.is_empty());
    }

    #[test]
    fn unusable_volumes_start_nothing() {
        let mut mixer = Mixer::new(RATE);
        for volume in [f32::NAN, f32::NEG_INFINITY, -1.0, 0.0] {
            mixer.start(Sound::Explosion, volume);
        }
        assert!(mixer.voices.is_empty());
    }

    #[test]
    fn without_the_motor_a_sound_stays_as_it_was_made() {
        let clips: Vec<_> = synth::clips(RATE).collect();
        for (sound, clip) in Sound::ALL.into_iter().zip(clips) {
            let mut mixer = Mixer::new(RATE);
            mixer.start(sound, 0.5);
            for sample in clip {
                assert_eq!(mixer.next_sample(), LIMIT * (0.5 * sample).tanh(), "{sound:?}");
            }
        }
    }

    #[test]
    fn the_motor_among_many_voices_stays_bounded() {
        for rate in [RATE, 192_000] {
            let controls = Controls::default();
            let mut mixer = Mixer::new(rate);
            for step in 0..rate {
                if step % (rate / 60) == 0 {
                    controls.set(Motor {
                        revs: 1.0,
                        load: 1.0,
                        skid: 1.0,
                        jet: false,
                        deep: false,
                    });
                    mixer.control(controls.get());
                    for sound in Sound::ALL {
                        mixer.start(sound, 1.0);
                    }
                }
                assert!(mixer.next_sample().abs() <= LIMIT);
            }
            assert!(mixer.voices.len() <= MAX_VOICES);
            assert_eq!(mixer.voices.capacity(), MAX_VOICES);
        }
    }

    #[test]
    fn the_motor_is_much_quieter_than_a_hit() {
        const RATE: u32 = 48_000;
        let loudness = |mixer: &mut Mixer, count: u32| {
            let power: f32 = (0..count).map(|_| mixer.next_sample().powi(2)).sum();
            (power / count as f32).sqrt()
        };
        let controls = Controls::default();
        controls.set(Motor { revs: 1.0, load: 1.0, skid: 0.0, jet: false, deep: false });
        let mut driving = Mixer::new(RATE);
        driving.control(controls.get());
        let motor = loudness(&mut driving, RATE / 4);
        for sound in [Sound::Crash, Sound::Bump, Sound::CarWrecked] {
            let mut mixer = Mixer::new(RATE);
            mixer.start(sound, 1.0);
            let hit = loudness(&mut mixer, RATE / 10);
            assert!(hit > 2.0 * motor, "{sound:?}: {hit} neben {motor}");
        }
    }
}
