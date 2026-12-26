//! Zeichnet das Spielfeld und alles, was darauf steht, aus den Körpern der Bühne.

use std::f32::consts::{FRAC_PI_4, PI, TAU};

use lancenter_arena::{
    Bomb, ExtraKind, FLAME_TICKS, FUSE_TICKS, GRID_HEIGHT, GRID_WIDTH, MAX_PLAYERS, Phase,
    PlayerId, PlayerState, Position, State, TICK_SECONDS, Tile, TileKind,
};
use macroquad::prelude::*;

use super::{
    effects::{DEATH_SECONDS, EMBER_SECONDS, Effects, FLASH_SECONDS, extra_color, seat},
    layout::{self, BORDER, HALF},
};
use crate::scene::{
    Body, Layer, Paint, Ring, Shape, Stage, approach, ease_in_out, ease_out, overshoot,
    palette::{
        self, BOARD, COAL, EMBER, FLAME, FLAME_CORE, FLOOR, FLOOR_DARK, STONE, TABLE, TEXT, WOOD,
    },
    pose, pulse, squash,
};

// Maße in Einheiten der Welt, also in Kacheln.

/// Der Boden liegt eine Spur über dem Tisch, sonst flimmern beide ineinander.
const FLOOR_LIFT: f32 = 0.012;
/// Markierungen liegen knapp über dem Boden.
const DECAL_LIFT: f32 = 0.02;
const BORDER_HEIGHT: f32 = 0.34;
/// Niedrig genug, dass eine Figur dahinter noch gut zu sehen ist.
const PILLAR_HEIGHT: f32 = 0.64;
const CRATE_SIZE: f32 = 0.9;
const CRATE_HEIGHT: f32 = 0.6;
/// Dicke der Leisten an den Kanten einer Kiste.
const CRATE_BEAM: f32 = 0.11;
const BOMB_SIZE: f32 = 0.7;
/// So lange brennt eine Kachel.
const FLAME_SECONDS: f32 = FLAME_TICKS as f32 * TICK_SECONDS;
const FUSE_SECONDS: f32 = FUSE_TICKS as f32 * TICK_SECONDS;
/// Bogenmaß, um das die Beine je gelaufener Kachel weiterschwingen.
const STRIDE: f32 = 6.5;
/// Langsamer gilt eine Figur als stehend, in Kacheln pro Sekunde.
const WALKING_ABOVE: f32 = 0.4;
/// Die Figuren sind etwas größer als ihr Körper in der Simulation: Sie sollen auffallen.
const FIGURE_SCALE: f32 = 1.15;
/// Der durchscheinende Mantel einer Flamme; ihr heller Kern steckt darin.
const FLAME_VEIL: Paint =
    Paint { color: palette::with_alpha(FLAME, 0.8), glow: 0.9, layer: Layer::Ghost };
/// Weiter kommt keine Figur in einem Bild zu Fuß; das ist ein Sprung an den Start.
const LEAP: f32 = 1.5;

/// Was in einem Bild zu sehen ist.
pub(super) struct Shot<'a> {
    pub state: &'a State,
    /// Die Figuren mit geglätteter Position.
    pub players: &'a [PlayerState],
    pub me: Option<PlayerId>,
    /// Vorhergesagte Stelle der eigenen Figur.
    pub own: Option<Position>,
    pub effects: &'a Effects,
    /// Zeit seit dem letzten Bild.
    pub seconds: f32,
    pub time: f64,
}

/// Was die Darstellung von einer Figur behält: wohin sie blickt und wie sie läuft.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Figure {
    /// Wo sie zuletzt auf dem Tisch stand.
    pub place: Vec3,
    /// Ob sie im letzten Bild zu sehen war.
    pub shown: bool,
    /// Blickrichtung als Drehung um die Hochachse; 0 blickt zum Betrachter.
    facing: f32,
    /// Stand der Beine im Bogenmaß.
    stride: f32,
    /// Von 0 im Stehen bis 1 im Lauf.
    pace: f32,
}

impl Figure {
    fn move_to(&mut self, place: Vec3, seconds: f32) {
        let step = place - self.place;
        let distance = step.length();
        if !self.shown {
            // Neu auf dem Feld: Sie blickt nach vorn.
            *self = Self::default();
        } else if distance < LEAP {
            let walking = distance > WALKING_ABOVE * seconds;
            if walking {
                let turn = (step.x.atan2(step.z) - self.facing + PI).rem_euclid(TAU) - PI;
                self.facing += turn * (1.0 - (-16.0 * seconds).exp());
                self.stride += distance * STRIDE;
            }
            self.pace = approach(self.pace, f32::from(u8::from(walking)), 12.0, seconds);
        }
        (self.place, self.shown) = (place, true);
    }
}

pub(super) struct Scenery {
    figures: [Figure; MAX_PLAYERS],
    /// Kiste: die Flächen und die Leisten an ihren Kanten.
    crate_panels: Shape,
    crate_beams: Shape,
    /// Flamme, mit dem Fuß im Ursprung und 1 hoch.
    tongue: Shape,
    /// Zwei Winkel übereinander, das Zeichen für Tempo.
    chevrons: Shape,
    /// Flacher Ring, der die eigene Figur markiert.
    ring: Shape,
}

impl Default for Scenery {
    fn default() -> Self {
        let up = vec2(0.0, 1.0);
        Self {
            figures: [Figure::default(); MAX_PLAYERS],
            crate_panels: Shape::block(
                vec3(CRATE_SIZE - 0.08, CRATE_HEIGHT - 0.08, CRATE_SIZE - 0.08),
                0.02,
            ),
            crate_beams: crate_beams(),
            tongue: tongue(),
            chevrons: chevrons(),
            ring: Shape::lathe(&[Ring::new(0.37, 0.0, up), Ring::new(0.47, 0.0, up)], 28),
        }
    }
}

impl Scenery {
    /// Die Figur auf diesem Platz, wie sie zuletzt gezeichnet wurde.
    pub(super) fn figure(&self, id: PlayerId) -> Option<&Figure> {
        self.figures.get(seat(id))
    }

    pub(super) fn draw(&mut self, stage: &mut Stage, shot: &Shot) {
        draw_ground(stage);
        self.draw_tiles(stage, shot.state);
        self.draw_flames(stage, shot);
        for &bomb in &shot.state.bombs {
            draw_bomb(stage, bomb, shot.time);
        }
        self.draw_extras(stage, shot);
        self.draw_figures(stage, shot);
        self.draw_effects(stage, shot);
    }

    fn draw_tiles(&self, stage: &mut Stage, world: &State) {
        for (tile, kind) in world.tiles() {
            let place = layout::tile(tile);
            // Das Licht kommt von links vorn: Der Schatten ragt rechts hinten hervor.
            let shadow = place + vec3(0.14, 0.0, -0.12);
            match kind {
                TileKind::Floor => {}
                TileKind::Pillar => {
                    stage.shadow(shadow, Vec2::splat(0.66), 0.32);
                    let size = vec3(0.96, PILLAR_HEIGHT, 0.96);
                    stage.block(place + Vec3::Y * PILLAR_HEIGHT / 2.0, size, 0.08, STONE);
                    // Eine aufgesetzte Platte, damit der Stein gehauen wirkt.
                    let cap = place + Vec3::Y * (PILLAR_HEIGHT + 0.015);
                    stage.block(cap, vec3(0.68, 0.05, 0.68), 0.02, palette::shade(STONE, 1.1));
                }
                TileKind::Block => {
                    stage.shadow(shadow, Vec2::splat(0.62), 0.3);
                    // Jede Kiste ein wenig anders, sonst sieht das Feld gestempelt aus.
                    let scale = 0.97 + 0.05 * grain(tile, 1);
                    let turn = Quat::from_rotation_y((grain(tile, 2) - 0.5) * 0.07);
                    let middle = place + Vec3::Y * (CRATE_HEIGHT / 2.0 * scale);
                    let pose =
                        Mat4::from_scale_rotation_translation(Vec3::splat(scale), turn, middle);
                    let tone = 0.9 + 0.2 * grain(tile, 3);
                    stage.shape(&self.crate_panels, pose, palette::shade(WOOD, tone));
                    stage.shape(&self.crate_beams, pose, palette::shade(WOOD, tone * 0.72));
                }
            }
        }
    }

    /// Brennende Kacheln sind tödlich und sollen so aussehen: der ganze Boden der
    /// Kachel glüht, darüber züngeln Flammen. Zum Ende hin werden sie kleiner.
    fn draw_flames(&self, stage: &mut Stage, shot: &Shot) {
        let time = shot.time as f32;
        let tongues = if stage.is_simple() { 1 } else { 2 };
        for tile in Tile::all() {
            let place = layout::tile(tile);
            if !shot.state.flames.contains(tile) {
                // Die Stelle bleibt kurz verkohlt und glimmt aus.
                let cold = shot.effects.doused_for(tile);
                if cold < EMBER_SECONDS {
                    stage.shadow(place, Vec2::splat(0.56), 0.38 * (1.0 - cold / EMBER_SECONDS));
                    // Nur ein Hauch von Glut: Die Kachel ist schon wieder sicher.
                    let glow = 0.22 * (1.0 - cold / 0.25).max(0.0);
                    stage.halo(place + Vec3::Y * 0.1, 0.6, EMBER, glow);
                }
                continue;
            }
            let age = shot.effects.burning_for(tile);
            let spent = (age / FLAME_SECONDS).min(1.0);
            let strength = ease_out(age / 0.08) * (1.0 - 0.45 * spent * spent);
            let glow = Paint::decal(FLAME, 0.7 * strength);
            stage.floor(place + Vec3::Y * DECAL_LIFT, Vec2::splat(0.5), glow);
            for number in 0..tongues {
                let seed = grain(tile, number) * TAU;
                let flicker = (time * (15.0 + 4.0 * grain(tile, 7)) + seed).sin();
                let offset =
                    if number == 0 { vec3(-0.1, 0.0, -0.08) } else { vec3(0.2, 0.0, 0.16) };
                let size = if number == 0 { 1.0 } else { 0.62 };
                let scale = vec3(0.8, 1.2 + 0.3 * flicker, 0.8) * size * strength;
                let sway = Quat::from_rotation_z(0.14 * (time * 9.0 + seed).sin())
                    * Quat::from_rotation_y(time * 5.0 + seed);
                let pose = Mat4::from_scale_rotation_translation(scale, sway, place + offset);
                stage.shape(&self.tongue, pose, FLAME_VEIL);
                // Der helle Kern steckt in der Flamme und scheint durch sie hindurch.
                let core =
                    Mat4::from_scale_rotation_translation(scale * 0.58, sway, place + offset);
                stage.shape(&self.tongue, core, Paint::glowing(FLAME_CORE, 1.0));
            }
            stage.halo(place + Vec3::Y * 0.45, 1.1, FLAME, 0.3 * strength);
        }
    }

    fn draw_extras(&self, stage: &mut Stage, shot: &Shot) {
        let time = shot.time as f32;
        for extra in &shot.state.extras {
            let place = layout::tile(extra.tile);
            let color = extra_color(extra.kind);
            let seed = grain(extra.tile, 4) * TAU;
            let pop = overshoot(shot.effects.revealed_for(extra.tile) / 0.3);
            stage.shadow(place, Vec2::splat(0.46), 0.4);
            // Ein flacher Sockel in der Farbe des Extras, darüber schwebt sein Zeichen.
            // Hell unter der dunklen Bombe, dunkel unter den leuchtenden Zeichen.
            let depth = if extra.kind == ExtraKind::Bomb { 1.0 } else { 0.5 };
            let base = vec3(0.78, 0.09, 0.78) * pop;
            let rim = palette::shade(color, 0.7 * depth);
            stage.body(Body::Cylinder, pose(place + Vec3::Y * 0.045, base), rim);
            let inlay = vec3(0.62, 0.03, 0.62) * pop;
            let inset = palette::shade(color, depth);
            stage.body(Body::Disc, pose(place + Vec3::Y * 0.092, inlay), inset);
            let float = place + Vec3::Y * (0.5 + 0.05 * (time * 2.4 + seed).sin());
            let spin = Quat::from_rotation_y(time * 1.4 + seed);
            let sign = |scale: f32| {
                Mat4::from_scale_rotation_translation(Vec3::splat(scale * pop), spin, float)
            };
            match extra.kind {
                ExtraKind::Bomb => {
                    let tilt = sign(1.0) * Mat4::from_rotation_z(0.45);
                    stage.body(Body::Sphere, tilt * pose(Vec3::ZERO, Vec3::splat(0.4)), COAL);
                    let cap = pose(Vec3::Y * 0.2, vec3(0.15, 0.09, 0.15));
                    stage.body(Body::Cylinder, tilt * cap, color);
                    let spark = pose(Vec3::Y * 0.28, Vec3::splat(0.08));
                    stage.body(Body::Sphere, tilt * spark, Paint::glowing(FLAME_CORE, 1.0));
                }
                ExtraKind::Range => {
                    let low = Mat4::from_translation(Vec3::NEG_Y * 0.26);
                    let outer = sign(1.0) * low * Mat4::from_scale(vec3(0.62, 0.6, 0.62));
                    stage.shape(&self.tongue, outer, FLAME_VEIL);
                    let core = sign(1.0) * low * Mat4::from_scale(vec3(0.36, 0.36, 0.36));
                    stage.shape(&self.tongue, core, Paint::glowing(FLAME_CORE, 1.0));
                }
                ExtraKind::Speed => {
                    let bright = palette::mix(color, WHITE, 0.5);
                    stage.shape(&self.chevrons, sign(1.0), Paint::glowing(bright, 0.6));
                }
            }
            stage.halo(float, 0.62, color, 0.2 + 0.08 * pulse(shot.time + f64::from(seed), 1.8));
        }
    }

    fn draw_figures(&mut self, stage: &mut Stage, shot: &Shot) {
        let winner = match shot.state.phase {
            Phase::Over { winner, .. } => winner,
            _ => None,
        };
        let mut seen = [false; MAX_PLAYERS];
        for player in shot.players.iter().filter(|player| player.alive) {
            let index = seat(player.id);
            let (Some(figure), Some(seen)) = (self.figures.get_mut(index), seen.get_mut(index))
            else {
                continue;
            };
            *seen = true;
            let own = Some(player.id) == shot.me;
            // Die Vorhersage ist dem gezeigten Zustand voraus. Beim Wechsel der Runde stünde
            // die eigene Figur sonst schon am Start, während das alte Feld noch zu sehen ist.
            let near = |ahead: &Position| {
                (ahead.x - player.position.x).hypot(ahead.y - player.position.y) < LEAP
            };
            let position = shot.own.filter(|ahead| own && near(ahead)).unwrap_or(player.position);
            let place = layout::ground(position);
            figure.move_to(place, shot.seconds);
            let color = palette::seat(index);
            let time = shot.time as f32 + index as f32 * 1.7;
            // Wer die Runde gewonnen hat, hüpft vor Freude.
            let hop = if winner == Some(player.id) { 0.3 * (time * 7.0).sin().abs() } else { 0.0 };
            let bob = 0.07 * figure.stride.sin().abs() * figure.pace + hop;
            stage.shadow(place, Vec2::splat(0.42 - 0.25 * bob), 0.45);
            if own {
                let beat = pulse(shot.time, 1.6);
                let mark = Paint::decal(palette::mix(color, WHITE, 0.6), 0.5 + 0.35 * beat);
                let size = Vec3::splat(1.0 + 0.06 * beat);
                stage.shape(&self.ring, pose(place + Vec3::Y * DECAL_LIFT, size), mark);
            }
            let pop = overshoot(shot.effects.entered_for(player.id) / 0.35);
            let stand = Mat4::from_translation(place)
                * Mat4::from_rotation_y(figure.facing)
                * Mat4::from_scale(Vec3::splat(pop * FIGURE_SCALE));
            let gait = Gait {
                stride: figure.stride,
                pace: figure.pace,
                lift: bob,
                breath: 0.02 * (time * 2.3).sin(),
                // Ab und zu blinzeln, jede Figur zu ihrer Zeit.
                eyes: if (time * 0.27).fract() < 0.03 { 0.15 } else { 1.0 },
            };
            draw_puppet(stage, stand, &gait, color, 0.0);
        }
        for (figure, seen) in self.figures.iter_mut().zip(seen) {
            figure.shown = seen;
        }
    }

    /// Trümmer, Lichtblitze und getroffene Figuren.
    fn draw_effects(&self, stage: &mut Stage, shot: &Shot) {
        for chunk in shot.effects.chunks() {
            let pose = Mat4::from_scale_rotation_translation(
                Vec3::splat(chunk.size * chunk.scale()),
                Quat::from_axis_angle(chunk.axis, chunk.turn()),
                chunk.position,
            );
            stage.body(Body::Cube, pose, chunk.tone);
        }
        for flash in shot.effects.flashes() {
            let progress = flash.age / FLASH_SECONDS;
            let radius = flash.radius * (0.3 + 0.7 * ease_out(progress));
            stage.halo(flash.position, radius, flash.color, 0.8 * (1.0 - progress).powi(2));
        }
        // Wer getroffen wird, fliegt verkohlt im hohen Bogen davon und schrumpft weg.
        for death in shot.effects.deaths() {
            let Some(figure) = self.figure(death.id) else { continue };
            let progress = death.age / DEATH_SECONDS;
            let height = 2.6 * progress * (1.0 - 0.55 * progress);
            let tumble = Quat::from_rotation_y(figure.facing + progress * 9.0)
                * Quat::from_rotation_x(-progress * 7.0);
            let scale = 1.0 - ease_in_out((progress - 0.35) / 0.65);
            let stand = Mat4::from_scale_rotation_translation(
                Vec3::splat(scale * FIGURE_SCALE),
                tumble,
                figure.place + Vec3::Y * (0.3 + height),
            ) * Mat4::from_translation(Vec3::NEG_Y * 0.3);
            let gait =
                Gait { stride: progress * 20.0, pace: 1.0, lift: 0.0, breath: 0.0, eyes: 1.0 };
            let charred = ease_out(progress / 0.5);
            draw_puppet(stage, stand, &gait, palette::seat(seat(death.id)), charred);
            let shrink = Vec2::splat(0.4 * (1.0 - progress));
            stage.shadow(figure.place, shrink, 0.4 * (1.0 - progress));
        }
    }
}

/// Tisch, Boden des Felds und die Leiste ringsum.
fn draw_ground(stage: &mut Stage) {
    stage.floor(Vec3::ZERO, Vec2::splat(60.0), TABLE);
    stage.shadow(vec3(0.4, 0.0, -0.35), HALF * 1.32 + Vec2::splat(1.0), 0.6);
    let (columns, rows) = (u16::from(GRID_WIDTH), u16::from(GRID_HEIGHT));
    stage.checker(Vec3::Y * FLOOR_LIFT, (columns, rows), 1.0, [FLOOR, FLOOR_DARK]);
    // Dieselbe Farbe wie das Brett von „Vier gewinnt“: Beides gehört in dieselbe Schachtel.
    let frame = palette::shade(BOARD, 0.86);
    let reach = HALF + Vec2::splat(BORDER / 2.0);
    let height = Vec3::Y * BORDER_HEIGHT / 2.0;
    for side in [-1.0, 1.0] {
        let long = vec3(2.0 * (HALF.x + BORDER), BORDER_HEIGHT, BORDER);
        stage.block(height + Vec3::Z * side * reach.y, long, 0.06, frame);
        let short = vec3(BORDER, BORDER_HEIGHT, 2.0 * HALF.y);
        stage.block(height + Vec3::X * side * reach.x, short, 0.06, frame);
    }
}

/// Eine Bombe pulsiert umso schneller, je kürzer ihre Zündschnur wird, und glüht
/// dabei immer röter.
fn draw_bomb(stage: &mut Stage, bomb: Bomb, time: f64) {
    let place = layout::tile(bomb.tile);
    let burnt = 1.0 - bomb.fuse_fraction();
    let age = burnt * FUSE_SECONDS;
    // Die Zahl der Schläge wächst quadratisch mit der Zeit, also immer schneller.
    let beat = 0.5 - 0.5 * (TAU * (1.3 * age + 0.75 * age * age)).cos();
    let pop = overshoot(age / 0.18);
    let size = squash(0.13 * beat - 0.04) * BOMB_SIZE * pop * (1.0 + 0.08 * burnt);
    stage.shadow(place, Vec2::splat(0.46), 0.5);
    let middle = place + Vec3::Y * size.y / 2.0;
    let heat = beat * (0.25 + 0.75 * burnt);
    let shell = Paint::glowing(palette::mix(COAL, EMBER, 0.6 * heat), 0.35 * heat);
    stage.body(Body::Sphere, pose(middle, size), shell);
    // Die Kappe trägt die Farbe dessen, der die Bombe gelegt hat.
    let top = place + Vec3::Y * size.y;
    let cap = vec3(0.24, 0.1, 0.24) * pop;
    stage.body(Body::Cylinder, pose(top, cap), palette::seat(seat(bomb.owner)));
    let flicker = (time * 31.0).sin() as f32 * 0.5 + 0.5;
    let spark = top + vec3(0.03, 0.11, 0.0);
    stage.body(
        Body::Sphere,
        pose(spark, Vec3::splat(0.09 + 0.04 * flicker)),
        Paint::glowing(FLAME_CORE, 1.0),
    );
    stage.halo(spark, 0.3 + 0.12 * flicker, FLAME, 0.6 + 0.3 * heat);
}

/// Wie eine Figur gerade läuft.
struct Gait {
    stride: f32,
    pace: f32,
    /// Höhe über dem Boden.
    lift: f32,
    /// Leichtes Strecken und Stauchen beim Atmen.
    breath: f32,
    /// Öffnung der Augen von 0 bis 1.
    eyes: f32,
}

/// Die Spielfigur: ein rundlicher kleiner Kerl mit dunklem Visier, Rucksack, Händen
/// und Füßen. `stand` stellt ihn auf den Tisch, mit dem Gesicht nach +z. `charred`
/// färbt ihn von 0 bis 1 kohlschwarz.
fn draw_puppet(stage: &mut Stage, stand: Mat4, gait: &Gait, color: Color, charred: f32) {
    let tint = |tone: Color| palette::mix(tone, COAL, charred * 0.85);
    let swing = gait.stride.sin() * gait.pace;
    let raise = gait.stride.cos() * gait.pace;
    for side in [-1.0, 1.0] {
        let foot = vec3(
            side * 0.14,
            0.075 + gait.lift * 0.4 + 0.07 * (side * raise).max(0.0),
            0.03 + side * 0.17 * swing,
        );
        let shoe = tint(palette::shade(color, 0.5));
        stage.body(Body::Sphere, stand * pose(foot, vec3(0.2, 0.15, 0.27)), shoe);
    }
    // Im Lauf neigt er sich nach vorn und wippt.
    let torso = stand
        * Mat4::from_translation(Vec3::Y * gait.lift)
        * Mat4::from_rotation_x(0.16 * gait.pace);
    let stretch = squash(0.06 * (2.0 * gait.stride).cos() * gait.pace + gait.breath);
    let belly = pose(vec3(0.0, 0.12 + 0.32 * stretch.y, 0.0), vec3(0.56, 0.32, 0.56) * stretch);
    stage.body(Body::Capsule, torso * belly, tint(color));
    let visor = pose(vec3(0.0, 0.53, 0.185), vec3(0.42, 0.25, 0.24));
    stage.body(Body::Sphere, torso * visor, tint(palette::mix(COAL, color, 0.14)));
    let pack = pose(vec3(0.0, 0.42, -0.27), vec3(0.32, 0.3, 0.18));
    stage.body(Body::Cube, torso * pack, tint(palette::shade(color, 0.72)));
    for side in [-1.0, 1.0] {
        let eye = pose(vec3(side * 0.09, 0.545, 0.292), vec3(0.085, 0.085 * gait.eyes, 0.06));
        stage.body(Body::Sphere, torso * eye, Paint::glowing(tint(TEXT), 0.85 * (1.0 - charred)));
        // Die Hände schwingen den Füßen entgegen.
        let hand = pose(vec3(side * 0.315, 0.35, 0.03 - side * 0.15 * swing), Vec3::splat(0.17));
        stage.body(Body::Sphere, torso * hand, tint(palette::shade(color, 0.86)));
    }
}

/// Zahl von 0 bis 1, die für eine Kachel immer dieselbe ist; `salt` wählt eine von
/// mehreren unabhängigen aus.
fn grain(tile: Tile, salt: u32) -> f32 {
    let mut hash = (layout::slot(tile) as u32 + 1).wrapping_mul(0x9E37_79B9)
        ^ salt.wrapping_add(1).wrapping_mul(0x85EB_CA6B);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x2C1B_3C6D);
    hash ^= hash >> 12;
    (hash >> 8) as f32 / (1 << 24) as f32
}

/// Die Leisten an den Kanten einer Kiste um den Ursprung. Die hintere untere fehlt:
/// Die Kamera sieht sie nie.
fn crate_beams() -> Shape {
    let (reach, top) = ((CRATE_SIZE - CRATE_BEAM) / 2.0, (CRATE_HEIGHT - CRATE_BEAM) / 2.0);
    let inner = CRATE_SIZE - 2.0 * CRATE_BEAM;
    let mut shape = Shape::default();
    let mut add = |middle: Vec3, size: Vec3| {
        shape.append(&Shape::block(size, 0.025), Mat4::from_translation(middle));
    };
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        add(vec3(x * reach, 0.0, z * reach), vec3(CRATE_BEAM, CRATE_HEIGHT, CRATE_BEAM));
    }
    for side in [-1.0, 1.0] {
        add(vec3(0.0, top, side * reach), vec3(inner, CRATE_BEAM, CRATE_BEAM));
        add(vec3(side * reach, top, 0.0), vec3(CRATE_BEAM, CRATE_BEAM, inner));
        add(vec3(side * reach, -top, 0.0), vec3(CRATE_BEAM, CRATE_BEAM, inner));
    }
    add(vec3(0.0, -top, reach), vec3(inner, CRATE_BEAM, CRATE_BEAM));
    shape
}

/// Eine Flamme als Tropfen: unten bauchig, oben spitz.
fn tongue() -> Shape {
    /// Halbmesser und Höhe, von der Spitze zum Fuß.
    const PROFILE: [(f32, f32); 7] = [
        (0.0, 1.0),
        (0.09, 0.84),
        (0.22, 0.62),
        (0.34, 0.38),
        (0.37, 0.2),
        (0.27, 0.05),
        (0.0, 0.0),
    ];
    let rings: Vec<_> = (0..PROFILE.len())
        .filter_map(|index| {
            let at = |index: usize| PROFILE.get(index).copied();
            let (radius, height) = at(index)?;
            // Die Normale steht senkrecht auf der Linie zwischen den Nachbarn.
            let before = index.checked_sub(1).and_then(at).unwrap_or((radius, height));
            let after = at(index + 1).unwrap_or((radius, height));
            let normal = vec2(before.1 - after.1, after.0 - before.0);
            Some(Ring::new(radius, height, normal.normalize_or_zero()))
        })
        .collect();
    Shape::lathe(&rings, 10)
}

/// Zwei Winkel übereinander, die nach oben zeigen; aufrecht um den Ursprung.
fn chevrons() -> Shape {
    let bar = Shape::block(vec3(0.34, 0.11, 0.12), 0.025);
    let mut shape = Shape::default();
    for height in [-0.13, 0.11] {
        for side in [-1.0, 1.0] {
            let slant = Quat::from_rotation_z(-side * FRAC_PI_4);
            let middle = vec3(side * 0.105, height, 0.0);
            shape.append(&bar, Mat4::from_rotation_translation(slant, middle));
        }
    }
    shape
}
