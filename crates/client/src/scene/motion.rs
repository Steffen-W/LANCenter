//! Bewegung, die lebendig wirkt: Übergänge, Federn, Aufprall.
//!
//! Alle Übergänge nehmen einen Fortschritt von 0 bis 1 und liefern wieder 0 bis 1.

use macroquad::math::{Vec3, vec3};

/// Schnell los, sanft ankommen.
pub(crate) fn ease_out(progress: f32) -> f32 {
    let rest = 1.0 - progress.clamp(0.0, 1.0);
    1.0 - rest * rest * rest
}

/// Sanft los und sanft ankommen.
pub(crate) fn ease_in_out(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Schießt kurz über das Ziel hinaus und kommt zurück; gut für Erscheinendes.
pub(crate) fn overshoot(progress: f32) -> f32 {
    const BACK: f32 = 1.70158;
    let t = progress.clamp(0.0, 1.0) - 1.0;
    1.0 + (BACK + 1.0) * t * t * t + BACK * t * t
}

/// Schwingt zwischen 0 und 1, eine volle Schwingung je `period` Sekunden.
pub(crate) fn pulse(time: f64, period: f64) -> f32 {
    (0.5 - 0.5 * (time / period * std::f64::consts::TAU).cos()) as f32
}

/// Nähert sich dem Ziel unabhängig von der Bildrate; `rate` ist der Anteil je Sekunde im
/// Exponenten: 10 ist zügig, 30 fast sofort.
pub(crate) fn approach(current: f32, target: f32, rate: f32, seconds: f32) -> f32 {
    target + (current - target) * (-rate * seconds).exp()
}

/// Gedämpfte Feder für alles, was einem Ziel nachläuft und dabei leicht nachschwingt.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Spring {
    pub value: f32,
    pub velocity: f32,
}

impl Spring {
    pub(crate) const fn at(value: f32) -> Self {
        Self { value, velocity: 0.0 }
    }

    /// Ein Schritt zum Ziel. `stiffness` um 200 ist straff, `damping` um 20 schwingt kaum
    /// nach, um 10 deutlich.
    pub(crate) fn update(&mut self, target: f32, stiffness: f32, damping: f32, seconds: f32) {
        // In kleinen Schritten, sonst schaukelt sich die Feder nach einem Ruckler auf.
        const STEP: f32 = 1.0 / 240.0;
        let mut rest = seconds.clamp(0.0, 0.1);
        while rest > 0.0 {
            let step = rest.min(STEP);
            let force = (target - self.value) * stiffness - self.velocity * damping;
            self.velocity += force * step;
            self.value += self.velocity * step;
            rest -= step;
        }
    }

    /// Ob die Feder am Ziel zur Ruhe gekommen ist.
    pub(crate) fn rests_at(self, target: f32) -> bool {
        (self.value - target).abs() < 0.002 && self.velocity.abs() < 0.02
    }
}

/// Dauer des freien Falls über `distance` bis zum ersten Aufprall.
pub(crate) fn drop_time(distance: f32, gravity: f32) -> f32 {
    (2.0 * distance.max(0.0) / gravity).sqrt()
}

/// Höhe über dem Ziel, `seconds` nach dem Loslassen aus `distance`. Nach dem Aufprall
/// springt der Körper noch einige Male, jedes Mal mit dem Anteil `bounce` (unter 1)
/// der vorigen Geschwindigkeit.
pub(crate) fn drop_height(seconds: f32, distance: f32, gravity: f32, bounce: f32) -> f32 {
    /// Kleinere Sprünge sieht niemand mehr.
    const BOUNCES: usize = 3;
    let fall = drop_time(distance, gravity);
    if seconds <= fall {
        return distance - 0.5 * gravity * seconds * seconds;
    }
    let mut since = seconds - fall;
    let mut speed = gravity * fall;
    for _ in 0..BOUNCES {
        speed *= bounce;
        let airtime = 2.0 * speed / gravity;
        if since < airtime {
            return speed * since - 0.5 * gravity * since * since;
        }
        since -= airtime;
    }
    0.0
}

/// Maßstab für Stauchen und Strecken bei gleichem Volumen: `amount` über 0 streckt
/// nach oben, unter 0 drückt platt.
pub(crate) fn squash(amount: f32) -> Vec3 {
    let height = (1.0 + amount).max(0.2);
    let width = 1.0 / height.sqrt();
    vec3(width, height, width)
}

/// Abklingendes Nachschwingen nach einem Stoß, für [`squash`]: beginnt bei
/// `-strength` und pendelt sich in etwa einer halben Sekunde auf 0 ein.
pub(crate) fn wobble(seconds: f32, strength: f32) -> f32 {
    if seconds < 0.0 {
        return 0.0;
    }
    -strength * (-9.0 * seconds).exp() * (26.0 * seconds).cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_start_at_zero_and_end_at_one() {
        for transition in [ease_out, ease_in_out, overshoot] {
            assert!(transition(0.0).abs() < 1e-5);
            assert!((transition(1.0) - 1.0).abs() < 1e-5);
            assert!((transition(7.0) - 1.0).abs() < 1e-5, "bleibt am Ziel");
        }
        assert!((0..100).any(|step| overshoot(step as f32 / 100.0) > 1.0));
    }

    #[test]
    fn a_dropped_body_bounces_and_comes_to_rest() {
        let (distance, gravity, bounce) = (4.0, 60.0, 0.3);
        let fall = drop_time(distance, gravity);
        assert!((drop_height(0.0, distance, gravity, bounce) - distance).abs() < 1e-5);
        assert!(drop_height(fall, distance, gravity, bounce).abs() < 1e-3);
        assert!(drop_height(fall + 0.05, distance, gravity, bounce) > 0.05, "springt hoch");
        let heights =
            (0..400).map(|step| drop_height(step as f32 / 100.0, distance, gravity, bounce));
        assert!(heights.clone().all(|height| (-1e-3..=distance + 1e-3).contains(&height)));
        assert!(drop_height(3.0, distance, gravity, bounce).abs() < 1e-6);
    }

    #[test]
    fn a_spring_reaches_its_target_even_after_a_long_frame() {
        let mut spring = Spring::at(0.0);
        for _ in 0..60 {
            spring.update(1.0, 200.0, 20.0, 0.5);
        }
        assert!(spring.rests_at(1.0), "{spring:?}");
    }

    #[test]
    fn squashing_keeps_the_volume() {
        for amount in [-0.4, 0.0, 0.5] {
            let scale = squash(amount);
            assert!((scale.x * scale.y * scale.z - 1.0).abs() < 1e-5);
        }
    }
}
