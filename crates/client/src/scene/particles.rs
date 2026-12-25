//! Funken, Staub und Flammen: kurzlebige Teilchen in einem Vorrat fester Größe.

use macroquad::{
    color::Color,
    math::{Vec3, vec3},
};

use super::palette::{self, DUST, EMBER, FLAME, FLAME_CORE};

/// Mehr Teilchen gibt es nie gleichzeitig; kommen weitere, weichen die ältesten.
const CAPACITY: usize = 384;
/// Mit „Einfache Grafik“ entsteht nur jedes so vielte Teilchen.
const SPARSE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Leuchtet, fällt und springt vom Boden ab.
    Spark,
    /// Matte Wolke, die sich ausdehnt und verblasst.
    Dust,
    /// Leuchtet, steigt auf und glüht von Gelb nach Rot aus.
    Flame,
}

/// Ein Schwung Teilchen, die von einem Punkt aus in alle Richtungen fliegen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Burst {
    pub kind: Kind,
    pub position: Vec3,
    pub count: usize,
    /// Größtes Tempo beim Start in Einheiten je Sekunde.
    pub speed: f32,
    /// Zusätzliches Tempo nach oben.
    pub lift: f32,
    /// So weit streut der Startpunkt.
    pub spread: f32,
    /// Durchmesser beim Start.
    pub size: f32,
    /// Längste Lebensdauer in Sekunden; jedes Teilchen lebt mindestens halb so lang.
    pub life: f32,
    /// Bei Flammen ohne Wirkung: Sie haben ihren eigenen Farbverlauf.
    pub color: Color,
}

impl Burst {
    pub(crate) const fn sparks(position: Vec3, color: Color) -> Self {
        Self {
            kind: Kind::Spark,
            position,
            count: 14,
            speed: 4.5,
            lift: 2.5,
            spread: 0.1,
            size: 0.16,
            life: 0.7,
            color,
        }
    }

    pub(crate) const fn dust(position: Vec3) -> Self {
        Self {
            kind: Kind::Dust,
            position,
            count: 8,
            speed: 1.6,
            lift: 0.3,
            spread: 0.2,
            size: 0.45,
            life: 0.6,
            color: DUST,
        }
    }

    pub(crate) const fn flame(position: Vec3) -> Self {
        Self {
            kind: Kind::Flame,
            position,
            count: 6,
            speed: 1.2,
            lift: 1.0,
            spread: 0.3,
            size: 0.7,
            life: 0.5,
            color: FLAME,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Particle {
    kind: Kind,
    position: Vec3,
    velocity: Vec3,
    age: f32,
    life: f32,
    size: f32,
    color: Color,
}

/// Was von einem Teilchen gerade zu sehen ist.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sprite {
    pub position: Vec3,
    pub size: f32,
    /// Die Deckkraft steckt im Alphawert.
    pub color: Color,
    /// Ob es selbst leuchtet oder wie Staub nur das Dahinterliegende verdeckt.
    pub glowing: bool,
}

pub(crate) struct Particles {
    items: Vec<Particle>,
    /// Nächster Platz, der überschrieben wird, wenn der Vorrat voll ist.
    oldest: usize,
    random: u32,
    pub sparse: bool,
}

impl Particles {
    pub(crate) fn new() -> Self {
        Self { items: Vec::with_capacity(CAPACITY), oldest: 0, random: 0x9E37_79B9, sparse: false }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn emit(&mut self, burst: &Burst) {
        let count = if self.sparse { burst.count.div_ceil(SPARSE) } else { burst.count };
        for _ in 0..count {
            let direction = self.direction();
            let particle = Particle {
                kind: burst.kind,
                position: burst.position + self.direction() * burst.spread * self.unit(),
                velocity: direction * burst.speed * (0.35 + 0.65 * self.unit())
                    + vec3(0.0, burst.lift, 0.0),
                age: 0.0,
                life: burst.life * (0.5 + 0.5 * self.unit()),
                size: burst.size * (0.6 + 0.4 * self.unit()),
                color: burst.color,
            };
            if self.items.len() < CAPACITY {
                self.items.push(particle);
            } else if let Some(place) = self.items.get_mut(self.oldest) {
                *place = particle;
                self.oldest = (self.oldest + 1) % CAPACITY;
            }
        }
    }

    pub(crate) fn update(&mut self, seconds: f32) {
        for particle in &mut self.items {
            let (gravity, drag) = match particle.kind {
                Kind::Spark => (-12.0, 1.2),
                Kind::Dust => (0.4, 3.5),
                Kind::Flame => (3.0, 2.5),
            };
            particle.age += seconds;
            particle.velocity.y += gravity * seconds;
            particle.velocity *= (-drag * seconds).exp();
            particle.position += particle.velocity * seconds;
            // Funken springen vom Tisch ab, statt darin zu verschwinden.
            if particle.kind == Kind::Spark
                && particle.position.y < 0.03
                && particle.velocity.y < 0.0
            {
                particle.position.y = 0.03;
                particle.velocity.y *= -0.45;
            }
        }
        self.items.retain(|particle| particle.age < particle.life);
        if self.items.len() < CAPACITY {
            self.oldest = 0;
        }
    }

    pub(crate) fn sprites(&self) -> impl Iterator<Item = Sprite> + '_ {
        self.items.iter().map(|particle| {
            let age = (particle.age / particle.life).clamp(0.0, 1.0);
            let fading = 1.0 - age;
            let (size, color, opacity) = match particle.kind {
                Kind::Spark => (0.4 + 0.6 * fading, particle.color, 1.0 - age * age),
                Kind::Dust => (1.0 + 1.6 * age, particle.color, 0.38 * fading),
                Kind::Flame => {
                    let color = if age < 0.35 {
                        palette::mix(FLAME_CORE, FLAME, age / 0.35)
                    } else {
                        palette::mix(FLAME, EMBER, (age - 0.35) / 0.65)
                    };
                    (0.7 + 0.9 * age, color, fading)
                }
            };
            Sprite {
                position: particle.position,
                size: particle.size * size,
                color: palette::with_alpha(color, color.a * opacity),
                glowing: particle.kind != Kind::Dust,
            }
        })
    }

    /// Gleichmäßig verteilte Zahl von 0 bis 1. Ein eigener kleiner Generator genügt:
    /// Es geht nur ums Aussehen.
    fn unit(&mut self) -> f32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 8) as f32 / (1 << 24) as f32
    }

    /// Zufällige Richtung, in der oberen Hälfte: Nach unten ist der Tisch im Weg.
    fn direction(&mut self) -> Vec3 {
        let height = self.unit();
        let (sin, cos) = (self.unit() * std::f32::consts::TAU).sin_cos();
        let reach = (1.0 - height * height).sqrt();
        vec3(cos * reach, height, sin * reach)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_never_grows_beyond_its_capacity() {
        let mut particles = Particles::new();
        for _ in 0..10 {
            particles.emit(&Burst { count: 100, ..Burst::sparks(Vec3::ZERO, DUST) });
        }
        assert_eq!(particles.items.len(), CAPACITY);
        assert_eq!(particles.items.capacity(), CAPACITY);
        assert!(particles.sprites().all(|sprite| sprite.size > 0.0 && sprite.color.a > 0.0));
    }

    #[test]
    fn particles_die_and_simple_graphics_thin_them_out() {
        let mut particles = Particles::new();
        particles.emit(&Burst::flame(Vec3::ZERO));
        let full = particles.items.len();
        for _ in 0..100 {
            particles.update(0.016);
        }
        assert!(particles.is_empty());
        particles.sparse = true;
        particles.emit(&Burst::flame(Vec3::ZERO));
        assert!(particles.items.len() < full && !particles.is_empty());
    }
}
