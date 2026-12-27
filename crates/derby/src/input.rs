//! Eingaben eines Fahrers.

use serde::{Deserialize, Serialize};

use crate::CarClass;

pub type InputPacket = lancenter_realtime::InputPacket<Input>;
pub type InputQueue = lancenter_realtime::InputQueue<Input>;

/// Was ein Fahrer außer Fahren will. Beides zugleich gibt es nie.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Signal {
    #[default]
    None,
    /// Im Rennen zurück auf die Strecke; wirkt erst, wenn es eine Weile gehalten wird.
    Reset,
    /// Bereit für die Runde; zählt nur in [`crate::Phase::Waiting`].
    Ready,
}

/// Was ein Fahrer während eines Simulationsschritts will.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    throttle: i8,
    steering: i8,
    pub handbrake: bool,
    pub nitro: bool,
    pub signal: Signal,
    /// Gewünschtes Auto für den nächsten Start.
    pub class: CarClass,
}

impl Input {
    const FULL: f32 = i8::MAX as f32;

    /// Gas von -1 (bremsen, dann rückwärts) bis 1 und Lenkung von -1 (links) bis 1 (rechts).
    pub fn new(throttle: f32, steering: f32) -> Self {
        let quantize = |value: f32| (value.clamp(-1.0, 1.0) * Self::FULL).round() as i8;
        Self { throttle: quantize(throttle), steering: quantize(steering), ..Self::default() }
    }

    pub fn with_handbrake(self, handbrake: bool) -> Self {
        Self { handbrake, ..self }
    }

    pub fn with_nitro(self, nitro: bool) -> Self {
        Self { nitro, ..self }
    }

    pub fn with_reset(self, reset: bool) -> Self {
        if reset { Self { signal: Signal::Reset, ..self } } else { self }
    }

    pub fn with_ready(self, ready: bool) -> Self {
        if ready { Self { signal: Signal::Ready, ..self } } else { self }
    }

    pub fn with_class(self, class: CarClass) -> Self {
        Self { class, ..self }
    }

    /// Von -1 bis 1, auch bei manipulierten Werten aus dem Netz.
    pub fn throttle(self) -> f32 {
        (f32::from(self.throttle) / Self::FULL).max(-1.0)
    }

    /// Wie [`Self::throttle`].
    pub fn steering(self) -> f32 {
        (f32::from(self.steering) / Self::FULL).max(-1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_input_exceeds_full_throttle_or_lock() {
        let manipulated = Input { throttle: i8::MIN, steering: i8::MIN, ..Input::default() };
        assert_eq!((manipulated.throttle(), manipulated.steering()), (-1.0, -1.0));
        let wild = Input::new(500.0, f32::NAN);
        assert_eq!((wild.throttle(), wild.steering()), (1.0, 0.0));
    }
}
