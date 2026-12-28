//! Klänge des Programms. Sie entstehen beim Start im Code, ohne Klangdateien.

mod mixer;
mod motor;
mod synth;

use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
    mpsc::{Receiver, SyncSender, sync_channel},
};

use cpal::{
    Error, ErrorKind, FromSample, I24, SampleFormat, SizedSample, Stream, StreamConfig, U24,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

use self::{
    mixer::Mixer,
    motor::{Controls, Ramp},
};

/// Höchste Stufe der Lautstärke; 0 ist stumm.
pub(crate) const MAX_VOLUME: u8 = 10;
/// So viele Klänge können auf den Tonthread warten; weitere entfallen.
const QUEUE: usize = 64;
/// Sekunden von stumm bis zur vollen Lautstärke. Ein Sprung würde im Dauerton knacken.
const VOLUME_FADE: f32 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sound {
    Rivet,
    RapidRivet,
    Scatter,
    Launch,
    TurretShot,
    Throw,
    Explosion,
    Nuke,
    Impact,
    Falling,
    Hurt,
    LowHealth,
    Pickup,
    Bonus,
    Down,
    Rescue,
    WaveStart,
    Boss,
    PiecePlaced,
    PieceCaptured,
    DiscLanded,
    Placed,
    BombPlaced,
    Wrecked,
    Spark,
    WeaponSwitched,
    Supply,
    WaveCleared,
    RoundStart,
    DiceRolled,
    Check,
    Won,
    Lost,
    Drawn,
    Choice,
    Crash,
    Bump,
    Splinter,
    TyreBounce,
    Boost,
    CarWrecked,
    Beep,
    Go,
    Splash,
    Glass,
    Clang,
}

impl Sound {
    /// In der Reihenfolge der Varianten.
    const ALL: [Self; Self::Clang as usize + 1] = [
        Self::Rivet,
        Self::RapidRivet,
        Self::Scatter,
        Self::Launch,
        Self::TurretShot,
        Self::Throw,
        Self::Explosion,
        Self::Nuke,
        Self::Impact,
        Self::Falling,
        Self::Hurt,
        Self::LowHealth,
        Self::Pickup,
        Self::Bonus,
        Self::Down,
        Self::Rescue,
        Self::WaveStart,
        Self::Boss,
        Self::PiecePlaced,
        Self::PieceCaptured,
        Self::DiscLanded,
        Self::Placed,
        Self::BombPlaced,
        Self::Wrecked,
        Self::Spark,
        Self::WeaponSwitched,
        Self::Supply,
        Self::WaveCleared,
        Self::RoundStart,
        Self::DiceRolled,
        Self::Check,
        Self::Won,
        Self::Lost,
        Self::Drawn,
        Self::Choice,
        Self::Crash,
        Self::Bump,
        Self::Splinter,
        Self::TyreBounce,
        Self::Boost,
        Self::CarWrecked,
        Self::Beep,
        Self::Go,
        Self::Splash,
        Self::Glass,
        Self::Clang,
    ];

    /// Klang zum Ende einer Partie: `winner` ist `None` bei Unentschieden, `me` bei
    /// Zuschauern. Sie hören jeden Sieg als Sieg.
    pub(crate) fn outcome<T: PartialEq>(winner: Option<T>, me: Option<T>) -> Self {
        match winner {
            None => Self::Drawn,
            Some(winner) if me.is_none_or(|me| me == winner) => Self::Won,
            Some(_) => Self::Lost,
        }
    }
}

/// Dauerton des eigenen Autos. Alle Werte reichen von 0 bis 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Motor {
    /// Drehzahl; bestimmt die Tonhöhe.
    pub revs: f32,
    /// Wie sehr der Motor gerade arbeitet.
    pub load: f32,
    /// Lautstärke quietschender Reifen.
    pub skid: f32,
    /// Ob statt eines Kolbenmotors ein Triebwerk läuft.
    pub jet: bool,
    /// Ob es ein großer, tiefer Diesel ist.
    pub deep: bool,
}

/// Ein Klang mit seiner Lautstärke von 0 bis 1.
type Request = (Sound, f32);

/// Spielt Klänge über das Standardgerät ab. Ohne Gerät bleibt er still.
pub(crate) struct Speaker {
    volume: Arc<AtomicU8>,
    requests: SyncSender<Request>,
    controls: Arc<Controls>,
    /// Die Ausgabe läuft, solange der Strom besteht.
    _stream: Option<Stream>,
}

impl Speaker {
    /// `volume` wie bei [`Self::set_volume`].
    pub(crate) fn new(volume: u8) -> Self {
        let volume = Arc::new(AtomicU8::new(volume));
        let (requests, waiting) = sync_channel(QUEUE);
        let controls = Arc::default();
        let stream = open(Arc::clone(&volume), Arc::clone(&controls), waiting)
            .inspect_err(|error| tracing::warn!(%error, "Keine Tonausgabe"))
            .ok();
        Self { volume, requests, controls, _stream: stream }
    }

    /// Stellt die Lautstärke von 0 bis [`MAX_VOLUME`] ein, auch für laufende Klänge.
    pub(crate) fn set_volume(&self, volume: u8) {
        self.volume.store(volume, Ordering::Relaxed);
    }

    /// Lässt den Motor laufen. Wer damit aufhört, muss nichts abstellen: Wird der Ton nicht in
    /// jedem Bild aufgefrischt, verklingt er von selbst.
    pub(crate) fn motor(&self, motor: Motor) {
        self.controls.set(motor);
    }

    /// Spielt `sound`, im Verhältnis zu den anderen mit `volume` von 0 bis 1.
    pub(crate) fn play(&self, sound: Sound, volume: f32) {
        // Scheitert nur ohne Gerät oder bei voller Warteschlange, und dann entfällt der Klang.
        let _ = self.requests.try_send((sound, volume));
    }
}

fn open(
    volume: Arc<AtomicU8>,
    controls: Arc<Controls>,
    waiting: Receiver<Request>,
) -> Result<Stream, Error> {
    let device =
        cpal::default_host().default_output_device().ok_or(ErrorKind::DeviceNotAvailable)?;
    let supported = device.default_output_config()?;
    let start = match supported.sample_format() {
        SampleFormat::I8 => start::<i8>,
        SampleFormat::I16 => start::<i16>,
        SampleFormat::I24 => start::<I24>,
        SampleFormat::I32 => start::<i32>,
        SampleFormat::I64 => start::<i64>,
        SampleFormat::U8 => start::<u8>,
        SampleFormat::U16 => start::<u16>,
        SampleFormat::U24 => start::<U24>,
        SampleFormat::U32 => start::<u32>,
        SampleFormat::U64 => start::<u64>,
        SampleFormat::F32 => start::<f32>,
        SampleFormat::F64 => start::<f64>,
        _ => return Err(ErrorKind::UnsupportedConfig.into()),
    };
    start(&device, supported.config(), volume, controls, waiting)
}

fn start<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    volume: Arc<AtomicU8>,
    controls: Arc<Controls>,
    waiting: Receiver<Request>,
) -> Result<Stream, Error> {
    let mut mixer = Mixer::new(config.sample_rate);
    let start = gain(volume.load(Ordering::Relaxed));
    let mut fade = Ramp::new(start, VOLUME_FADE, config.sample_rate as f32);
    let channels = usize::from(config.channels);
    let fill = move |data: &mut [T], _: &_| {
        for (sound, volume) in waiting.try_iter() {
            mixer.start(sound, volume);
        }
        mixer.control(controls.get());
        let gain = gain(volume.load(Ordering::Relaxed));
        for frame in data.chunks_mut(channels) {
            frame.fill(T::from_sample(fade.toward(gain) * mixer.next_sample()));
        }
    };
    // Manche Fehler wiederholen sich mit jedem Puffer.
    let mut reported = Vec::new();
    let report = move |error: Error| {
        if !reported.contains(&error.kind()) {
            reported.push(error.kind());
            tracing::warn!(%error, "Tonausgabe gestört");
        }
    };
    let stream = device.build_output_stream(config, fill, report, None)?;
    stream.play()?;
    Ok(stream)
}

/// Faktor zu einer Stufe der Lautstärke. Das Quadrat lässt die Stufen etwa gleich groß wirken.
fn gain(volume: u8) -> f32 {
    (f32::from(volume) / f32::from(MAX_VOLUME)).min(1.0).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lists_every_sound_in_order() {
        assert!(Sound::ALL.iter().enumerate().all(|(place, sound)| *sound as usize == place));
    }

    #[test]
    fn the_outcome_depends_on_who_listens() {
        assert_eq!(Sound::outcome(Some(1), Some(1)), Sound::Won);
        assert_eq!(Sound::outcome(Some(1), Some(2)), Sound::Lost);
        assert_eq!(Sound::outcome(Some(1), None), Sound::Won);
        assert_eq!(Sound::outcome(None, Some(1)), Sound::Drawn);
    }

    #[test]
    fn a_speaker_without_a_device_ignores_everything() {
        let (requests, _) = sync_channel(QUEUE);
        let speaker =
            Speaker { volume: Arc::default(), requests, controls: Arc::default(), _stream: None };
        speaker.set_volume(MAX_VOLUME);
        speaker.play(Sound::Nuke, 1.0);
        speaker.motor(Motor { revs: f32::NAN, load: 2.0, skid: -1.0, jet: true, deep: true });
        speaker.set_volume(0);
    }

    #[test]
    fn every_volume_step_is_louder_and_zero_is_silent() {
        assert!((0..MAX_VOLUME).all(|volume| gain(volume) < gain(volume + 1)));
        assert_eq!([gain(0), gain(MAX_VOLUME), gain(u8::MAX)], [0.0, 1.0, 1.0]);
    }
}
