//! Erzeugt alle Klänge aus Sinus, Sägezahn und Rauschen.

use std::f32::consts::TAU;

use super::Sound;
use crate::scene::Noise;

#[derive(Clone, Copy)]
enum Source {
    Sine,
    Saw,
    Noise,
}

/// Ein Bestandteil eines Klangs.
#[derive(Clone, Copy)]
struct Layer {
    source: Source,
    /// Verlauf der Tonhöhe in Hertz, bei Rauschen der Grenzfrequenz.
    from: f32,
    to: f32,
    /// Beginn innerhalb des Klangs, Dauer und Anschwellen in Sekunden.
    start: f32,
    seconds: f32,
    attack: f32,
    /// Je größer, desto schneller klingt er ab.
    decay: f32,
    /// Scheitelwert im Verhältnis zu den anderen Bestandteilen.
    level: f32,
}

impl Layer {
    /// Ein Schlag, der sofort einsetzt und schnell abklingt.
    const fn new(source: Source, from: f32, to: f32, seconds: f32, level: f32) -> Self {
        Self { source, from, to, start: 0.0, seconds, attack: 0.002, decay: 3.0, level }
    }

    const fn sine(from: f32, to: f32, seconds: f32, level: f32) -> Self {
        Self::new(Source::Sine, from, to, seconds, level)
    }

    const fn saw(from: f32, to: f32, seconds: f32, level: f32) -> Self {
        Self::new(Source::Saw, from, to, seconds, level)
    }

    const fn noise(from: f32, to: f32, seconds: f32, level: f32) -> Self {
        Self::new(Source::Noise, from, to, seconds, level)
    }

    const fn after(self, start: f32) -> Self {
        Self { start, ..self }
    }

    /// Gehaltener Ton statt eines Schlags.
    const fn held(self) -> Self {
        Self { attack: 0.03, decay: 0.7, ..self }
    }

    fn render(&self, rate: f32, noise: &mut Noise) -> Vec<f32> {
        let count = self.seconds * rate;
        let mut phase = 0.0_f32;
        let mut smooth = 0.0;
        let mut samples: Vec<f32> = (0..count as usize)
            .map(|index| {
                let progress = index as f32 / count;
                let pitch = self.from * (self.to / self.from).powf(progress);
                phase = (phase + pitch / rate).fract();
                let (raw, cutoff) = match self.source {
                    Source::Sine => ((phase * TAU).sin(), None),
                    // Gedämpfte Obertöne nehmen dem Sägezahn die Schärfe.
                    Source::Saw => (2.0 * phase - 1.0, Some(3.0 * pitch)),
                    Source::Noise => (2.0 * noise.unit() - 1.0, Some(pitch)),
                };
                smooth += (raw - smooth) * cutoff.map_or(1.0, |hertz| low_pass(hertz, rate));
                let swell = (progress * self.seconds / self.attack).min(1.0);
                smooth * swell * (1.0 - progress).powf(self.decay)
            })
            .collect();
        normalize(&mut samples, self.level);
        samples
    }
}

/// Alle Klänge in der Reihenfolge von [`Sound::ALL`], mit `rate` Abtastwerten je Sekunde.
pub(super) fn clips(rate: u32) -> impl Iterator<Item = Vec<f32>> {
    let mut noise = Noise::default();
    Sound::ALL.into_iter().map(move |sound| clip(sound, rate as f32, &mut noise))
}

fn clip(sound: Sound, rate: f32, noise: &mut Noise) -> Vec<f32> {
    let (peak, layers) = recipe(sound);
    let mut mix = Vec::new();
    for layer in layers {
        let samples = layer.render(rate, noise);
        let start = (layer.start * rate) as usize;
        mix.resize(mix.len().max(start + samples.len()), 0.0);
        mix.iter_mut().skip(start).zip(samples).for_each(|(sum, sample)| *sum += sample);
    }
    normalize(&mut mix, peak);
    mix
}

/// Scheitelwert des Klangs und seine Bestandteile.
#[expect(clippy::too_many_lines, reason = "eine Tabelle, je Klang ein Eintrag")]
fn recipe(sound: Sound) -> (f32, Vec<Layer>) {
    use Layer as L;
    match sound {
        Sound::Rivet => (
            0.2,
            vec![
                L::sine(1900.0, 1700.0, 0.07, 0.6),
                L::sine(3150.0, 3000.0, 0.05, 0.4),
                L::noise(5000.0, 1200.0, 0.04, 0.8),
            ],
        ),
        Sound::RapidRivet => {
            (0.15, vec![L::sine(2300.0, 2000.0, 0.035, 0.6), L::noise(6000.0, 2000.0, 0.025, 0.8)])
        }
        Sound::Scatter => {
            (0.32, vec![L::noise(4500.0, 500.0, 0.2, 1.0), L::sine(170.0, 60.0, 0.14, 0.7)])
        }
        Sound::Launch => {
            (0.3, vec![L::sine(240.0, 80.0, 0.16, 1.0), L::noise(900.0, 250.0, 0.1, 0.5)])
        }
        Sound::TurretShot => {
            (0.17, vec![L::sine(1250.0, 700.0, 0.045, 0.6), L::noise(3500.0, 900.0, 0.04, 0.8)])
        }
        Sound::Throw => (0.18, vec![L::noise(500.0, 2200.0, 0.2, 1.0).held()]),
        Sound::Explosion => (
            0.75,
            vec![
                L::noise(2500.0, 120.0, 0.45, 1.0),
                L::sine(95.0, 32.0, 0.6, 0.9),
                L::noise(350.0, 80.0, 1.1, 0.5),
            ],
        ),
        Sound::Nuke => (
            1.0,
            vec![
                L::noise(4000.0, 150.0, 0.8, 0.9),
                L::sine(70.0, 24.0, 2.5, 1.0),
                L::noise(500.0, 60.0, 2.5, 0.9),
                L::noise(250.0, 60.0, 2.1, 0.6).after(0.4),
            ],
        ),
        Sound::Impact => (
            0.25,
            vec![
                L::sine(620.0, 560.0, 0.12, 0.6),
                L::sine(1480.0, 1400.0, 0.08, 0.3),
                L::noise(1800.0, 400.0, 0.06, 0.8),
            ],
        ),
        Sound::Falling => (0.16, vec![L::sine(1700.0, 380.0, 0.8, 1.0).held()]),
        Sound::Hurt => {
            (0.45, vec![L::sine(150.0, 65.0, 0.22, 1.0), L::noise(500.0, 150.0, 0.14, 0.6)])
        }
        Sound::LowHealth => {
            let beep = L::sine(520.0, 520.0, 0.11, 1.0);
            (0.22, vec![beep, beep.after(0.16)])
        }
        Sound::Pickup => (
            0.25,
            vec![L::sine(880.0, 880.0, 0.1, 0.8), L::sine(1320.0, 1320.0, 0.16, 1.0).after(0.06)],
        ),
        Sound::Bonus => (0.35, melody([523.0, 659.0, 784.0, 1047.0], 0.09)),
        Sound::Down => (0.4, melody([440.0, 349.0, 262.0, 175.0], 0.14)),
        Sound::Rescue => (0.35, melody([262.0, 392.0, 523.0, 784.0], 0.12)),
        Sound::WaveStart => (
            0.35,
            vec![
                L::saw(330.0, 660.0, 0.55, 1.0).held(),
                L::saw(660.0, 330.0, 0.55, 1.0).held().after(0.45),
            ],
        ),
        Sound::Boss => (
            0.6,
            vec![
                L::saw(58.0, 55.0, 1.5, 1.0).held(),
                L::saw(87.5, 82.5, 1.5, 0.7).held(),
                L::saw(117.0, 110.5, 1.5, 0.5).held(),
            ],
        ),
        // Holz auf Holz, durch den Filz unter der Figur gedämpft.
        Sound::PiecePlaced => (
            0.5,
            vec![
                L::sine(210.0, 150.0, 0.09, 1.0),
                L::sine(620.0, 520.0, 0.04, 0.35),
                L::noise(1400.0, 300.0, 0.05, 0.6),
            ],
        ),
        // Erst stoßen die Figuren zusammen, dann steht die ziehende auf dem Brett.
        Sound::PieceCaptured => (
            0.6,
            vec![
                L::sine(430.0, 330.0, 0.07, 0.8),
                L::noise(2600.0, 500.0, 0.06, 0.8),
                L::sine(190.0, 130.0, 0.1, 1.0).after(0.07),
                L::noise(1200.0, 300.0, 0.05, 0.5).after(0.07),
            ],
        ),
        // Aufprall und ein kleiner Rückprall.
        Sound::DiscLanded => (
            0.4,
            vec![
                L::sine(760.0, 640.0, 0.06, 0.7),
                L::sine(1650.0, 1500.0, 0.04, 0.3),
                L::noise(3000.0, 700.0, 0.05, 0.7),
                L::sine(740.0, 640.0, 0.04, 0.25).after(0.11),
            ],
        ),
        Sound::Placed => (
            0.4,
            vec![
                L::sine(180.0, 110.0, 0.1, 1.0),
                L::sine(420.0, 380.0, 0.05, 0.3),
                L::noise(900.0, 250.0, 0.07, 0.6),
            ],
        ),
        // Aufsetzen, dann zischt die Zündschnur.
        Sound::BombPlaced => (
            0.35,
            vec![
                L::sine(230.0, 140.0, 0.09, 1.0),
                L::noise(1100.0, 300.0, 0.05, 0.5),
                L::noise(5000.0, 7000.0, 0.4, 0.3).held().after(0.05),
            ],
        ),
        Sound::Wrecked => (
            0.3,
            vec![
                L::noise(3200.0, 400.0, 0.16, 1.0),
                L::sine(540.0, 210.0, 0.12, 0.5),
                L::sine(1310.0, 900.0, 0.09, 0.3).after(0.03),
            ],
        ),
        Sound::Spark => {
            (0.2, vec![L::saw(900.0, 260.0, 0.16, 0.7), L::noise(6000.0, 3000.0, 0.12, 0.8)])
        }
        Sound::WeaponSwitched => (
            0.14,
            vec![
                L::noise(4000.0, 2000.0, 0.02, 0.8),
                L::sine(1500.0, 1300.0, 0.03, 0.6).after(0.04),
            ],
        ),
        Sound::Supply => (
            0.3,
            vec![L::sine(660.0, 660.0, 0.2, 0.8), L::sine(990.0, 990.0, 0.35, 1.0).after(0.12)],
        ),
        Sound::WaveCleared => (0.35, melody([392.0, 392.0, 523.0, 659.0], 0.11)),
        Sound::RoundStart => {
            let ready = L::sine(440.0, 440.0, 0.14, 0.7);
            (0.3, vec![ready, ready.after(0.2), L::sine(880.0, 880.0, 0.4, 1.0).after(0.4)])
        }
        // Der Würfel setzt so oft auf, wie man ihn springen sieht.
        Sound::DiceRolled => {
            let knock = |level| L::sine(900.0, 700.0, 0.04, level);
            let clack = |level| L::noise(3500.0, 900.0, 0.03, level);
            (
                0.4,
                vec![
                    knock(0.8).after(0.3),
                    clack(1.0).after(0.3),
                    knock(0.5).after(0.56),
                    clack(0.6).after(0.56),
                    knock(0.3).after(0.68),
                    clack(0.3).after(0.68),
                ],
            )
        }
        Sound::Check => (
            0.35,
            vec![
                L::sine(740.0, 740.0, 0.16, 0.8),
                L::sine(988.0, 988.0, 0.28, 1.0).after(0.13),
                L::saw(988.0, 988.0, 0.16, 0.2).after(0.13),
            ],
        ),
        Sound::Won => (0.45, melody([392.0, 523.0, 659.0, 784.0], 0.16)),
        Sound::Lost => (0.4, melody([392.0, 370.0, 349.0, 262.0], 0.19)),
        Sound::Drawn => (0.35, melody([440.0, 523.0, 440.0, 523.0], 0.16)),
        Sound::Choice => (0.2, vec![L::sine(1050.0, 1180.0, 0.07, 1.0)]),
        // Der Stoß, darüber das verstimmte Nachklingen des Blechs und ein loses Teil.
        Sound::Crash => (
            0.65,
            vec![
                L::noise(3800.0, 250.0, 0.26, 1.0),
                L::sine(120.0, 45.0, 0.3, 0.9),
                L::sine(523.0, 505.0, 0.34, 0.3),
                L::sine(847.0, 820.0, 0.28, 0.25),
                L::sine(1390.0, 1350.0, 0.22, 0.2),
                L::noise(5000.0, 1500.0, 0.09, 0.35).after(0.12),
            ],
        ),
        Sound::Bump => {
            (0.4, vec![L::sine(125.0, 62.0, 0.15, 1.0), L::noise(450.0, 120.0, 0.09, 0.6)])
        }
        // Bretter reißen nacheinander, dazwischen klappert Holz.
        Sound::Splinter => {
            let crack = |level| L::noise(6000.0, 1300.0, 0.045, level);
            let knock = |pitch| L::sine(pitch, 0.75 * pitch, 0.06, 0.6);
            (
                0.45,
                vec![
                    crack(1.0),
                    knock(430.0),
                    crack(0.8).after(0.05),
                    knock(690.0).after(0.07),
                    crack(0.6).after(0.11),
                    knock(560.0).after(0.16),
                    crack(0.35).after(0.2),
                ],
            )
        }
        // Der Schlag aufs Wasser, dann fällt die Gischt zurück, und es gluckert.
        Sound::Splash => (
            0.6,
            vec![
                L::sine(95.0, 42.0, 0.22, 0.8),
                L::noise(2600.0, 500.0, 0.3, 1.0),
                L::noise(4200.0, 900.0, 0.45, 0.45).after(0.14),
                L::sine(210.0, 330.0, 0.08, 0.35).after(0.42),
                L::sine(180.0, 290.0, 0.08, 0.25).after(0.56),
            ],
        ),
        // Ein Knall, dann klirren die Scherben in immer höheren Tönen nach.
        Sound::Glass => {
            let ring = |pitch: f32, level| L::sine(pitch, 0.97 * pitch, 0.12, level);
            (
                0.4,
                vec![
                    L::noise(9000.0, 3500.0, 0.09, 1.0),
                    ring(3100.0, 0.35),
                    ring(4300.0, 0.3).after(0.05),
                    ring(3700.0, 0.25).after(0.11),
                    ring(5200.0, 0.22).after(0.16),
                    L::noise(8000.0, 5000.0, 0.16, 0.35).after(0.1),
                    ring(4700.0, 0.14).after(0.25),
                    ring(5900.0, 0.1).after(0.33),
                ],
            )
        }
        // Hohles Metall: Die Obertöne passen nicht zueinander.
        Sound::Clang => (
            0.42,
            vec![
                L::noise(3500.0, 700.0, 0.05, 0.9),
                L::sine(410.0, 396.0, 0.42, 0.7),
                L::sine(1130.0, 1105.0, 0.3, 0.4),
                L::sine(1870.0, 1845.0, 0.2, 0.25),
                L::noise(1600.0, 500.0, 0.05, 0.4).after(0.17),
            ],
        ),
        // Gummi federt zurück: Der Ton steigt, statt wie bei einem Schlag zu fallen.
        Sound::TyreBounce => (
            0.35,
            vec![
                L::sine(105.0, 210.0, 0.2, 1.0),
                L::sine(230.0, 440.0, 0.13, 0.4),
                L::noise(600.0, 200.0, 0.04, 0.4),
            ],
        ),
        // Zündung, dann faucht die Düse auf.
        Sound::Boost => (
            0.4,
            vec![
                L::noise(1500.0, 300.0, 0.1, 0.7),
                L::sine(85.0, 170.0, 0.5, 0.6).held(),
                L::noise(500.0, 5000.0, 0.7, 1.0).held().after(0.04),
            ],
        ),
        // Aufprall, der Motor stirbt ab, Teile fallen zu Boden.
        Sound::CarWrecked => {
            let clank = |pitch, level| L::sine(pitch, 0.95 * pitch, 0.16, level);
            (
                0.85,
                vec![
                    L::noise(3000.0, 150.0, 0.5, 1.0),
                    L::sine(90.0, 30.0, 0.8, 1.0),
                    L::noise(400.0, 80.0, 1.2, 0.4),
                    L::saw(190.0, 38.0, 1.0, 0.45).held().after(0.1),
                    clank(610.0, 0.3).after(0.3),
                    clank(980.0, 0.25).after(0.47),
                    clank(740.0, 0.2).after(0.72),
                ],
            )
        }
        Sound::Beep => (0.28, vec![L::sine(660.0, 660.0, 0.16, 1.0).held()]),
        // Eine Oktave über dem Countdown und länger.
        Sound::Go => (
            0.36,
            vec![
                L::sine(1320.0, 1320.0, 0.55, 1.0).held(),
                L::sine(660.0, 660.0, 0.55, 0.5).held(),
            ],
        ),
    }
}

/// Töne im Abstand von `step` Sekunden; jeder klingt in die folgenden hinein.
fn melody(pitches: [f32; 4], step: f32) -> Vec<Layer> {
    (pitches.iter().enumerate())
        .flat_map(|(index, &pitch)| {
            let start = index as f32 * step;
            [
                Layer::sine(pitch, pitch, 0.35, 1.0).after(start),
                Layer::saw(pitch, pitch, 0.2, 0.3).after(start),
            ]
        })
        .collect()
}

/// Anteil des Neuen je Abtastwert für einen Tiefpass erster Ordnung.
pub(super) fn low_pass(cutoff: f32, rate: f32) -> f32 {
    1.0 - (-TAU * cutoff / rate).exp()
}

/// Bringt den größten Ausschlag auf `peak`.
fn normalize(samples: &mut [f32], peak: f32) {
    let loudest = samples.iter().fold(f32::MIN_POSITIVE, |most, sample| most.max(sample.abs()));
    for sample in samples {
        *sample *= peak / loudest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_audible_bounded_and_free_of_clicks() {
        for rate in [8_000, 44_100, 48_000, 192_000] {
            for (sound, samples) in Sound::ALL.into_iter().zip(clips(rate)) {
                let label = format!("{sound:?} mit {rate} Hz");
                assert!(samples.iter().all(|sample| sample.abs() <= 1.0), "{label}");
                assert!(samples.iter().any(|sample| sample.abs() > 0.1), "{label}");
                let edges = [samples.first(), samples.last()];
                let quiet = |edge: Option<&f32>| edge.is_some_and(|sample| sample.abs() < 0.02);
                assert!(edges.into_iter().all(quiet), "{label}: {edges:?}");
            }
        }
    }
}
