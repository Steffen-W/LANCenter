//! Trümmer und Lichtblitze: was bei einer Zerstörung kurz zu sehen ist.

use std::f32::consts::TAU;

use macroquad::prelude::*;

use super::{Body, Noise, Stage, ease_out, palette};

const CHUNK_SECONDS: f32 = 0.85;
const FLASH_SECONDS: f32 = 0.32;
/// Mehr Trümmer fliegen nie gleichzeitig; kommen weitere, weichen die ältesten.
const MAX_CHUNKS: usize = 130;

struct Chunk {
    position: Vec3,
    velocity: Vec3,
    axis: Vec3,
    /// Drehung in Bogenmaß je Sekunde.
    spin: f32,
    turn: f32,
    size: f32,
    tone: Color,
    age: f32,
}

struct Flash {
    position: Vec3,
    color: Color,
    radius: f32,
    age: f32,
}

#[derive(Default)]
pub(crate) struct Debris {
    chunks: Vec<Chunk>,
    flashes: Vec<Flash>,
    noise: Noise,
}

impl Debris {
    /// Schleudert Trümmer in Tönen von `color` um `place` hoch, mit „Einfache Grafik“
    /// halb so viele.
    pub(crate) fn scatter(&mut self, stage: &Stage, place: Vec3, color: Color, count: usize) {
        for _ in 0..if stage.is_simple() { count / 2 } else { count } {
            let mut unit = || self.noise.unit();
            let (sin, cos) = (unit() * TAU).sin_cos();
            let out = vec3(cos, 0.0, sin);
            let axis = vec3(unit() - 0.5, unit() - 0.5, unit() - 0.5);
            let chunk = Chunk {
                position: place + out * 0.25 * unit() + Vec3::Y * 0.4 * unit(),
                velocity: out * (1.2 + 2.6 * unit()) + Vec3::Y * (3.0 + 3.5 * unit()),
                axis: axis.try_normalize().unwrap_or(Vec3::X),
                spin: 6.0 + 10.0 * unit(),
                turn: 0.0,
                size: 0.14 + 0.16 * unit(),
                tone: palette::shade(color, 0.7 + 0.4 * unit()),
                age: 0.0,
            };
            if self.chunks.len() == MAX_CHUNKS {
                self.chunks.remove(0);
            }
            self.chunks.push(chunk);
        }
    }

    /// Lichtblitz, der sich bis `radius` ausbreitet und verblasst.
    pub(crate) fn flash(&mut self, position: Vec3, color: Color, radius: f32) {
        self.flashes.push(Flash { position, color, radius, age: 0.0 });
    }

    pub(crate) fn advance(&mut self, seconds: f32) {
        for chunk in &mut self.chunks {
            chunk.age += seconds;
            chunk.velocity.y -= 16.0 * seconds;
            chunk.position += chunk.velocity * seconds;
            chunk.turn += chunk.spin * seconds;
            let floor = chunk.size / 2.0;
            if chunk.position.y < floor && chunk.velocity.y < 0.0 {
                chunk.position.y = floor;
                chunk.velocity *= vec3(0.6, -0.4, 0.6);
                chunk.spin *= 0.6;
            }
        }
        self.chunks.retain(|chunk| chunk.age < CHUNK_SECONDS);
        self.flashes.iter_mut().for_each(|flash| flash.age += seconds);
        self.flashes.retain(|flash| flash.age < FLASH_SECONDS);
    }

    pub(crate) fn draw(&self, stage: &mut Stage) {
        for chunk in &self.chunks {
            // Am Ende schrumpft das Stück weg.
            let scale = ((CHUNK_SECONDS - chunk.age) / 0.25).clamp(0.0, 1.0);
            let pose = Mat4::from_scale_rotation_translation(
                Vec3::splat(chunk.size * scale),
                Quat::from_axis_angle(chunk.axis, chunk.turn),
                chunk.position,
            );
            stage.body(Body::Cube, pose, chunk.tone);
        }
        for flash in &self.flashes {
            let progress = flash.age / FLASH_SECONDS;
            let radius = flash.radius * (0.3 + 0.7 * ease_out(progress));
            stage.halo(flash.position, radius, flash.color, 0.8 * (1.0 - progress).powi(2));
        }
    }
}
