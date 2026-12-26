//! Zeichnet den Recyclinghof und alles, was darauf steht, aus den Körpern der Bühne.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

use lancenter_scrapyard::{
    Bonus, BonusKind, Enemy, GRID_HEIGHT, GRID_WIDTH, Layout, MAX_PLAYERS, Phase, PlayerId,
    PlayerState, Position, Prop, PropKind, RESCUE_TICKS, Spark, State, Strike, StrikeKind,
    TICK_SECONDS, Tile, Weapon,
};
use macroquad::prelude::*;

use super::{
    effects::{Effects, GUN_HEIGHT, MUZZLE, THROW_SECONDS, TRACER_SECONDS, seat},
    layout::{self, BORDER, HALF},
    machines::{ARC, MOSS, Machines, Mover, PETROL, STEEL, SULPHUR, boxes},
};
use crate::scene::{
    Body, Paint, Ring, Shape, Stage, grain, overshoot,
    palette::{
        self, ACCENT, ACCENT_HOVER, COAL, EMBER, FLAME, FLAME_CORE, GOOD, STONE, TABLE, TEXT,
        WARNING, WOOD,
    },
    pose, pulse,
};

const FLOOR_LIFT: f32 = 0.012;
const DECAL_LIFT: f32 = 0.02;
const WALL_HEIGHT: f32 = 0.85;

/// Festgefahrener Boden des Hofs.
const YARD: Color = Color::new(0.335, 0.350, 0.385, 1.0);
const YARD_DARK: Color = Color::new(0.310, 0.325, 0.360, 1.0);
const RUST: Color = Color::new(0.58, 0.33, 0.22, 1.0);
const DANGER: Color = Color::new(1.0, 0.24, 0.18, 1.0);
const FALLOUT: Color = Color::new(0.74, 0.96, 0.22, 1.0);

/// Striche einer Anzeige, siehe [`Scenery::draw_dial`].
const DIAL_MARKS: u8 = 24;
/// Unter dieser Haltbarkeit (3 s Restzeit) blinkt ein Geschütz.
const TURRET_EXPIRING: u8 = 51;
/// So lange füllt sich ein Fadenkreuz bis zum Einschlag.
const STRIKE_NOTICE_SECONDS: f32 = 1.2;
/// Sichtbarer Fall von Bomben und Schrott.
const FALL_SECONDS: f32 = 0.5;
const FALL_HEIGHT: f32 = 12.0;
/// Höchster Punkt einer Granate über der geraden Linie zum Ziel.
const THROW_RISE: f32 = 1.6;

/// Alles, was ein Bild ausmacht.
pub(super) struct Shot<'a> {
    pub state: &'a State,
    /// Figuren, Maschinen und Funkenkugeln mit geglätteter Position.
    pub players: &'a [PlayerState],
    pub enemies: &'a [Enemy],
    pub sparks: &'a [Spark],
    pub me: Option<PlayerId>,
    /// Vorhergesagte Stelle und Blickrichtung der eigenen Figur.
    pub own: Option<(Position, f32)>,
    pub effects: &'a Effects,
    pub seconds: f32,
    pub time: f64,
}

pub(super) struct Scenery {
    figures: [Mover; MAX_PLAYERS],
    machines: Machines,
    bale_straps: Shape,
    container_ribs: Shape,
    treads: Shape,
    ring: Shape,
    /// Rand und Kreuz eines Fadenkreuzes mit Halbmesser 1.
    rim: Shape,
    cross: Shape,
    /// Einer der [`DIAL_MARKS`] Striche eines Kreises mit Halbmesser 1.
    mark: Shape,
    /// Bombe mit der Spitze nach unten im Ursprung, eine Einheit hoch.
    bomb: Shape,
    fins: Shape,
}

impl Default for Scenery {
    fn default() -> Self {
        let up = vec2(0.0, 1.0);
        Self {
            figures: [Mover::default(); MAX_PLAYERS],
            machines: Machines::default(),
            bale_straps: boxes(&[
                (vec3(-0.24, 0.0, 0.0), vec3(0.07, WALL_HEIGHT + 0.03, 1.01)),
                (vec3(0.24, 0.0, 0.0), vec3(0.07, WALL_HEIGHT + 0.03, 1.01)),
            ]),
            container_ribs: boxes(
                &[-0.375, -0.125, 0.125, 0.375]
                    .map(|x| (vec3(x, 0.0, 0.0), vec3(0.09, WALL_HEIGHT - 0.08, 1.02))),
            ),
            treads: boxes(
                &[-1.0, 1.0].map(|side| (vec3(side * 0.27, 0.13, 0.0), vec3(0.18, 0.26, 0.74))),
            ),
            ring: Shape::lathe(&[Ring::new(0.52, 0.0, up), Ring::new(0.62, 0.0, up)], 28),
            rim: Shape::lathe(&[Ring::new(0.94, 0.0, up), Ring::new(1.0, 0.0, up)], 40),
            cross: cross(),
            mark: mark(),
            bomb: bomb(),
            fins: boxes(&[
                (Vec3::Y * 0.86, vec3(0.5, 0.28, 0.06)),
                (Vec3::Y * 0.86, vec3(0.06, 0.28, 0.5)),
            ]),
        }
    }
}

impl Scenery {
    /// Die Figur auf diesem Platz, wie sie zuletzt gezeichnet wurde.
    pub(super) fn figure(&self, id: PlayerId) -> Option<&Mover> {
        self.figures.get(seat(id))
    }

    pub(super) fn draw(&mut self, stage: &mut Stage, shot: &Shot) {
        draw_ground(stage);
        draw_gates(stage, shot);
        self.draw_walls(stage, shot.state.layout);
        for prop in &shot.state.props {
            self.draw_prop(stage, *prop, shot);
        }
        for &tile in &shot.state.crates {
            draw_crate(stage, tile, shot.time);
        }
        if let Some(bonus) = shot.state.bonus {
            self.draw_bonus(stage, bonus, shot.time);
        }
        self.draw_strikes(stage, &shot.state.strikes, shot.time);
        self.machines.draw(stage, shot.enemies, shot.seconds, shot.time);
        self.draw_fallen(stage, shot);
        self.draw_guards(stage, shot);
        draw_sparks(stage, shot);
        draw_effects(stage, shot.effects);
    }

    /// Mauern sind gepresste Schrottballen oder Frachtcontainer, je zwei Kacheln gleich.
    fn draw_walls(&self, stage: &mut Stage, yard: Layout) {
        for tile in Tile::all().filter(|&tile| yard.is_wall(tile)) {
            let place = layout::tile(tile);
            stage.shadow(place + vec3(0.16, 0.0, -0.14), Vec2::splat(0.7), 0.32);
            let middle = place + Vec3::Y * WALL_HEIGHT / 2.0;
            let pair = usize::from(tile.x() / 2) * 31 + usize::from(tile.y()) * 17;
            let style = grain(pair, 1);
            let tone = 0.88 + 0.2 * grain(tile.index(), 2);
            if style < 0.55 {
                let color = palette::shade(palette::mix(RUST, STONE, 0.5 + 0.4 * style), tone);
                stage.block(middle, vec3(0.97, WALL_HEIGHT, 0.97), 0.1, color);
                stage.shape(&self.bale_straps, Mat4::from_translation(middle), COAL);
            } else {
                let color = if style < 0.8 { PETROL } else { RUST };
                stage.block(middle, vec3(1.0, WALL_HEIGHT, 0.97), 0.03, color);
                let ribs = palette::shade(color, 1.2);
                stage.shape(&self.container_ribs, Mat4::from_translation(middle), ribs);
            }
        }
    }

    fn draw_guards(&mut self, stage: &mut Stage, shot: &Shot) {
        let mut seen = [false; MAX_PLAYERS];
        for player in shot.players.iter().filter(|player| player.alive()) {
            let index = seat(player.id);
            let (Some(figure), Some(seen)) = (self.figures.get_mut(index), seen.get_mut(index))
            else {
                continue;
            };
            *seen = true;
            let own = Some(player.id) == shot.me;
            let (position, aim) =
                shot.own.filter(|_| own).unwrap_or((player.position, player.facing()));
            let place = layout::ground(position);
            figure.move_to(place, 14.0, shot.seconds);
            let color = palette::seat(index);
            stage.shadow(place, Vec2::splat(0.56), 0.45);
            if own {
                let beat = pulse(shot.time, 1.6);
                let mark = Paint::decal(palette::mix(color, WHITE, 0.6), 0.45 + 0.3 * beat);
                stage.shape(&self.ring, pose(place + Vec3::Y * DECAL_LIFT, Vec3::ONE), mark);
            }
            let grown = Vec3::splat(overshoot(shot.effects.entered_for(player.id) / 0.35));
            let chassis = Mat4::from_scale_rotation_translation(
                grown,
                Quat::from_rotation_y(figure.facing),
                place,
            );
            let torso = Mat4::from_scale_rotation_translation(
                grown,
                Quat::from_rotation_y(layout::turn(aim)),
                place,
            );
            self.draw_robot(stage, chassis, torso, color);
            let recoil = shot.effects.muzzle_glow(player.id);
            draw_gear(stage, torso, player, color, recoil);
            if !player.weapon.places_prop() {
                draw_muzzle_flash(stage, place, aim, recoil);
            }
        }
        for (figure, seen) in self.figures.iter_mut().zip(seen) {
            // Auch wenn jemand ausfällt, bleibt seine letzte Stelle bekannt.
            figure.shown = seen;
        }
    }

    /// Fahrwerk und Oberbau eines Wachroboters ohne alles, was leuchtet.
    fn draw_robot(&self, stage: &mut Stage, chassis: Mat4, torso: Mat4, color: Color) {
        stage.shape(&self.treads, chassis, palette::shade(COAL, 1.7));
        let belly = pose(Vec3::Y * 0.24, vec3(0.42, 0.2, 0.6));
        stage.body(Body::Cube, chassis * belly, palette::shade(color, 0.62));
        let drum = pose(Vec3::Y * 0.42, vec3(0.5, 0.2, 0.5));
        stage.body(Body::Cylinder, torso * drum, color);
        let dome = pose(Vec3::Y * 0.52, vec3(0.44, 0.42, 0.44));
        stage.body(Body::Sphere, torso * dome, palette::mix(color, WHITE, 0.22));
    }

    /// Ausgefallene liegen umgekippt da. Solange die Welle läuft, rufen sie um Hilfe.
    fn draw_fallen(&self, stage: &mut Stage, shot: &Shot) {
        let calling = match shot.state.phase {
            Phase::Wave { .. } => true,
            Phase::Over { .. } => false,
            // Gleich stehen alle wieder an ihrem Start.
            Phase::Break { .. } => return,
        };
        for player in shot.players.iter().filter(|player| !player.alive()) {
            let place = layout::ground(player.position);
            let color = palette::seat(seat(player.id));
            stage.shadow(place, Vec2::splat(0.62), 0.45);
            let lying = Mat4::from_translation(place + Vec3::Y * 0.34)
                * Mat4::from_rotation_y(layout::turn(player.facing()))
                * Mat4::from_rotation_z(1.35)
                * Mat4::from_translation(Vec3::NEG_Y * 0.36);
            self.draw_robot(stage, lying, lying, palette::shade(color, 0.5));
            if calling {
                let share = f32::from(player.rescue) / f32::from(RESCUE_TICKS);
                self.draw_dial(stage, place, 0.95, share, GOOD);
                if blinks(shot.time, 1.5) {
                    draw_call(stage, place + Vec3::Y * 1.0, color);
                }
            }
        }
    }

    /// Kreis aus Strichen um `place`, von hinten im Uhrzeigersinn zum Anteil `share`
    /// kräftig gefüllt.
    fn draw_dial(&self, stage: &mut Stage, place: Vec3, radius: f32, share: f32, color: Color) {
        for number in 0..DIAL_MARKS {
            let turned = f32::from(number) / f32::from(DIAL_MARKS);
            let mark = Mat4::from_scale_rotation_translation(
                Vec3::splat(radius),
                Quat::from_rotation_y(-turned * TAU),
                place + Vec3::Y * DECAL_LIFT,
            );
            let opacity = if turned < share { 0.95 } else { 0.22 };
            stage.shape(&self.mark, mark, Paint::decal(color, opacity));
        }
    }

    /// Fadenkreuze, die sich bis zum Einschlag füllen, und was dabei von oben fällt.
    fn draw_strikes(&self, stage: &mut Stage, strikes: &[Strike], time: f64) {
        for strike in strikes {
            let place = layout::tile(strike.tile);
            let radius = strike.kind.radius();
            let color = if strike.kind.is_hostile() { DANGER } else { WARNING };
            let mark = |reach: f32| pose(place + Vec3::Y * DECAL_LIFT, Vec3::splat(reach));
            let opacity = match strike.kind {
                StrikeKind::Grenade => 0.3,
                StrikeKind::Bomb | StrikeKind::Scrap => 0.8,
                StrikeKind::Stomp => 1.0,
            };
            stage.shape(&self.rim, mark(radius), Paint::decal(color, opacity));
            // Den Einschlag einer Granate kündigt schon ihr Flug an.
            if strike.kind == StrikeKind::Grenade {
                continue;
            }
            stage.shape(&self.cross, mark(radius), Paint::decal(color, opacity));
            let left = f32::from(strike.ticks_left) * TICK_SECONDS;
            let filled = (1.0 - left / STRIKE_NOTICE_SECONDS).max(0.0);
            // Viele Kreise überlagern sich; die Füllung bleibt deshalb blass.
            let filling = Paint::decal(color, 0.16);
            stage.body(Body::Disc, mark(2.0 * radius * filled), filling);
            if left < FALL_SECONDS {
                let position = place + Vec3::Y * FALL_HEIGHT * left / FALL_SECONDS;
                self.draw_falling(stage, strike.kind, position, time);
            }
        }
    }

    fn draw_falling(&self, stage: &mut Stage, kind: StrikeKind, place: Vec3, time: f64) {
        match kind {
            StrikeKind::Bomb => self.draw_bomb(stage, pose(place, Vec3::splat(1.1)), COAL, FLAME),
            StrikeKind::Scrap => {
                let tumble = time as f32 * 9.0;
                let lump = Mat4::from_scale_rotation_translation(
                    vec3(0.6, 0.45, 0.5),
                    Quat::from_rotation_y(tumble) * Quat::from_rotation_x(tumble),
                    place + Vec3::Y * 0.3,
                );
                stage.body(Body::Cube, lump, RUST);
            }
            StrikeKind::Grenade | StrikeKind::Stomp => {}
        }
    }

    fn draw_bomb(&self, stage: &mut Stage, stand: Mat4, casing: impl Into<Paint>, fins: Color) {
        stage.shape(&self.bomb, stand, casing);
        stage.shape(&self.fins, stand, Paint::glowing(fins, 0.4));
    }

    /// Superkiste: ein dunkler Sockel mit leuchtendem Band, darüber dreht sich groß, was
    /// darin steckt.
    fn draw_bonus(&self, stage: &mut Stage, bonus: Bonus, time: f64) {
        let place = layout::tile(bonus.tile);
        let color = match bonus.kind {
            BonusKind::Turret => ACCENT_HOVER,
            BonusKind::Rain => FLAME,
            BonusKind::Nuke => FALLOUT,
        };
        let beat = pulse(time, 1.1);
        stage.shadow(place, Vec2::splat(0.7), 0.45);
        let ring = pose(place + Vec3::Y * DECAL_LIFT, Vec3::splat(1.3 + 0.35 * beat));
        stage.shape(&self.ring, ring, Paint::decal(color, 0.9 - 0.5 * beat));
        stage.block(place + Vec3::Y * 0.2, vec3(0.84, 0.4, 0.84), 0.05, COAL);
        let band = Paint::glowing(color, 0.9);
        stage.block(place + Vec3::Y * 0.26, vec3(0.88, 0.12, 0.88), 0.03, band);
        stage.halo(place + Vec3::Y * 0.7, 1.4, color, 0.35 + 0.25 * beat);
        let symbol = Mat4::from_translation(place + Vec3::Y * (0.5 + 0.1 * beat))
            * Mat4::from_rotation_y(time as f32 * 1.6);
        match bonus.kind {
            BonusKind::Turret => {
                let mount = pose(Vec3::Y * 0.14, vec3(0.3, 0.28, 0.3));
                stage.body(Body::Cylinder, symbol * mount, color);
                draw_twin_barrel(stage, symbol * Mat4::from_translation(Vec3::Y * 0.36));
            }
            BonusKind::Rain => {
                self.draw_bomb(stage, symbol * pose(Vec3::ZERO, Vec3::splat(0.8)), COAL, color);
            }
            BonusKind::Nuke => {
                let thick = pose(Vec3::ZERO, vec3(1.7, 1.15, 1.7));
                self.draw_bomb(stage, symbol * thick, Paint::glowing(color, 0.8), COAL);
            }
        }
    }

    fn draw_prop(&self, stage: &mut Stage, prop: Prop, shot: &Shot) {
        let place = layout::tile(prop.tile);
        let worn = 1.0 - f32::from(prop.health) / 255.0;
        match prop.kind {
            PropKind::Barrel => {
                stage.shadow(place, Vec2::splat(0.5), 0.42);
                let red = palette::mix(EMBER, COAL, 0.5 * worn);
                stage.body(Body::Cylinder, pose(place + Vec3::Y * 0.4, vec3(0.62, 0.8, 0.62)), red);
                let band = pose(place + Vec3::Y * 0.4, vec3(0.66, 0.16, 0.66));
                stage.body(Body::Cylinder, band, SULPHUR);
                let valve = pose(place + Vec3::Y * 0.84, vec3(0.16, 0.12, 0.16));
                stage.body(Body::Cylinder, valve, STEEL);
            }
            PropKind::Barricade => {
                stage.shadow(place, Vec2::splat(0.6), 0.36);
                let tone = palette::mix(STEEL, RUST, 0.25 + 0.6 * worn);
                // Gekreuzte Träger wie eine Panzersperre, dahinter eine Platte.
                for side in [-1.0, 1.0] {
                    let beam = Mat4::from_scale_rotation_translation(
                        vec3(0.17, 1.05, 0.17),
                        Quat::from_rotation_z(side * FRAC_PI_4),
                        place + Vec3::Y * 0.38,
                    );
                    stage.body(Body::Cube, beam, tone);
                }
                let size = vec3(0.92, 0.5 * (1.0 - 0.5 * worn), 0.3);
                let middle = place + Vec3::Y * size.y / 2.0;
                stage.block(middle, size, 0.04, palette::shade(tone, 0.7));
            }
            PropKind::Mine => {
                stage.shadow(place, Vec2::splat(0.34), 0.4);
                let base = pose(place + Vec3::Y * 0.06, vec3(0.5, 0.12, 0.5));
                stage.body(Body::Cylinder, base, SULPHUR);
                let lid = pose(place + Vec3::Y * 0.1, vec3(0.36, 0.1, 0.36));
                stage.body(Body::Cylinder, lid, palette::shade(COAL, 1.6));
                let blink = if (shot.time * 1.6 + f64::from(prop.tile.x()) * 0.3).fract() < 0.25 {
                    1.0
                } else {
                    0.15
                };
                let lamp = pose(place + Vec3::Y * 0.17, Vec3::splat(0.15));
                stage.body(
                    Body::Sphere,
                    lamp,
                    Paint::glowing(palette::mix(COAL, EMBER, blink), blink),
                );
                stage.halo(place + Vec3::Y * 0.2, 0.35, EMBER, 0.4 * blink);
            }
            PropKind::Turret => {
                let (aim, glow) = shot.effects.turret(prop.tile).unwrap_or((FRAC_PI_2, 0.0));
                let lit = prop.health >= TURRET_EXPIRING || blinks(shot.time, 4.0);
                draw_turret(stage, place, aim, glow, lit);
                if lit {
                    let share = f32::from(prop.health) / 255.0;
                    let color = palette::mix(DANGER, ACCENT_HOVER, share);
                    self.draw_dial(stage, place, 0.62, share, color);
                }
            }
        }
    }
}

/// Was ein Wachroboter am Oberbau trägt und was daran leuchtet: Sehschlitz, Rundumleuchte,
/// die Waffe und auf dem Rücken ein mitgenommenes Geschütz. `stand` blickt nach +z.
fn draw_gear(stage: &mut Stage, stand: Mat4, player: &PlayerState, color: Color, recoil: f32) {
    let slit = pose(vec3(0.0, 0.6, 0.17), vec3(0.27, 0.07, 0.1));
    stage.body(Body::Cube, stand * slit, Paint::glowing(TEXT, 0.9));
    let beacon = pose(vec3(-0.08, 0.75, -0.08), vec3(0.09, 0.1, 0.09));
    stage.body(Body::Cylinder, stand * beacon, Paint::glowing(color, 0.7));
    let gun = stand * Mat4::from_translation(vec3(0.0, 0.0, -0.08 * recoil));
    let steel = palette::shade(STEEL, 0.8);
    if player.turret {
        let pack = pose(vec3(0.0, 0.5, -0.32), vec3(0.36, 0.24, 0.16));
        stage.body(Body::Cube, stand * pack, Paint::glowing(ACCENT, 0.4));
        for x in [-0.09, 0.09] {
            let barrel = pose(vec3(x, 0.68, -0.32), vec3(0.09, 0.4, 0.09));
            stage.body(Body::Cylinder, stand * barrel, steel);
        }
    }
    let weapon = player.weapon;
    let mut barrel = |x: f32, width: f32, length: f32, tone: Color| {
        let middle = vec3(x, GUN_HEIGHT - 0.08, 0.18 + length / 2.0);
        stage.body(Body::Cube, gun * pose(middle, vec3(width, width, length)), tone);
    };
    match weapon {
        Weapon::Riveter => barrel(0.0, 0.12, 0.4, steel),
        Weapon::RapidRiveter => {
            barrel(-0.08, 0.09, 0.46, steel);
            barrel(0.08, 0.09, 0.46, steel);
        }
        Weapon::Scatter => {
            barrel(0.0, 0.16, 0.26, steel);
            barrel(0.0, 0.27, 0.12, COAL);
        }
        Weapon::Launcher => {
            barrel(0.0, 0.24, 0.42, palette::shade(MOSS, 0.9));
            barrel(0.0, 0.16, 0.47, COAL);
        }
        // Zwei Greifer halten, was gleich hingestellt wird.
        Weapon::Barrel | Weapon::Barricade | Weapon::Mine => {
            barrel(-0.2, 0.08, 0.36, steel);
            barrel(0.2, 0.08, 0.36, steel);
            let (tone, size) = match weapon {
                Weapon::Barrel => (EMBER, 0.26),
                Weapon::Mine => (COAL, 0.18),
                _ => (WOOD, 0.24),
            };
            let load = pose(vec3(0.0, GUN_HEIGHT - 0.06, 0.44), Vec3::splat(size));
            stage.body(Body::Cube, gun * load, tone);
        }
    }
}

/// Mündungsfeuer vor allem, was bei `place` steht und nach `aim` schießt.
fn draw_muzzle_flash(stage: &mut Stage, place: Vec3, aim: f32, glow: f32) {
    if glow > 0.0 {
        let tip = place + Vec3::Y * GUN_HEIGHT + layout::direction(aim) * (MUZZLE + 0.1);
        let flash = pose(tip, Vec3::splat(0.26 * glow));
        stage.body(Body::Sphere, flash, Paint::glowing(FLAME_CORE, 1.0));
        stage.halo(tip, 0.75, FLAME, 0.8 * glow);
    }
}

/// Geschütz: Dreibein mit drehbarem Doppellauf. `lit` sagt, ob seine Leuchte brennt.
fn draw_turret(stage: &mut Stage, place: Vec3, aim: f32, glow: f32, lit: bool) {
    stage.shadow(place, Vec2::splat(0.55), 0.42);
    for leg in 0..3_u8 {
        let spread = Mat4::from_translation(place)
            * Mat4::from_rotation_y(f32::from(leg) * TAU / 3.0)
            * Mat4::from_translation(vec3(0.0, 0.2, 0.2))
            * Mat4::from_rotation_x(-0.75);
        let size = Mat4::from_scale(vec3(0.1, 0.56, 0.1));
        stage.body(Body::Cube, spread * size, palette::shade(COAL, 1.8));
    }
    let head = Mat4::from_translation(place + Vec3::Y * GUN_HEIGHT)
        * Mat4::from_rotation_y(layout::turn(aim))
        * Mat4::from_translation(Vec3::NEG_Z * 0.08 * glow);
    let housing = pose(vec3(0.0, 0.0, -0.04), vec3(0.4, 0.28, 0.42));
    stage.body(Body::Cube, head * housing, ACCENT);
    draw_twin_barrel(stage, head);
    let lamp = pose(vec3(0.0, 0.18, -0.08), Vec3::splat(0.16));
    let light = if lit { Paint::glowing(ACCENT_HOVER, 1.0) } else { COAL.into() };
    stage.body(Body::Sphere, head * lamp, light);
    draw_muzzle_flash(stage, place, aim, glow);
}

/// Doppellauf des Geschützes nach +z.
fn draw_twin_barrel(stage: &mut Stage, stand: Mat4) {
    for x in [-0.1, 0.1] {
        let barrel = pose(vec3(x, 0.0, 0.32), vec3(0.1, 0.1, 0.56));
        stage.body(Body::Cube, stand * barrel, palette::shade(STEEL, 0.9));
    }
}

/// Hilferuf: ein leuchtendes Ausrufezeichen über `foot`.
fn draw_call(stage: &mut Stage, foot: Vec3, color: Color) {
    let paint = Paint::glowing(palette::mix(color, WHITE, 0.4), 1.0);
    stage.body(Body::Sphere, pose(foot, Vec3::splat(0.17)), paint);
    stage.body(Body::Cylinder, pose(foot + Vec3::Y * 0.38, vec3(0.16, 0.44, 0.16)), paint);
    stage.halo(foot + Vec3::Y * 0.3, 0.9, color, 0.6);
}

/// Taktgeber für Blinkendes: `rate` Mal je Sekunde an und gleich lang aus.
fn blinks(time: f64, rate: f64) -> bool {
    (time * rate).fract() < 0.5
}

/// Boden des Hofs und der Zaun ringsum.
fn draw_ground(stage: &mut Stage) {
    stage.floor(Vec3::ZERO, Vec2::splat(120.0), TABLE);
    stage.shadow(vec3(0.6, 0.0, -0.5), HALF * 1.3 + Vec2::splat(1.0), 0.2);
    // Große Betonplatten aus je vier Kacheln.
    let plates = (u16::from(GRID_WIDTH) / 2, u16::from(GRID_HEIGHT) / 2);
    stage.checker(Vec3::Y * FLOOR_LIFT, plates, 2.0, [YARD, YARD_DARK]);
    let reach = HALF + Vec2::splat(BORDER / 2.0);
    let fence = palette::shade(STONE, 0.7);
    for side in [-1.0, 1.0] {
        let long = vec3(2.0 * (HALF.x + BORDER), 0.4, BORDER);
        stage.block(vec3(0.0, 0.2, side * reach.y), long, 0.06, fence);
        let short = vec3(BORDER, 0.4, 2.0 * HALF.y);
        stage.block(vec3(side * reach.x, 0.2, 0.0), short, 0.06, fence);
    }
}

/// Tore: ein gelber Rahmen im Zaun und eine Bodenmarkierung. Vor einer Welle blinken sie.
fn draw_gates(stage: &mut Stage, shot: &Shot) {
    let alarm = match shot.state.phase {
        Phase::Break { .. } => pulse(shot.time, 0.7),
        Phase::Wave { .. } => 0.35,
        Phase::Over { .. } => 0.0,
    };
    for &(x, y) in shot.state.layout.gates() {
        let Some(tile) = Tile::new(x, y) else { continue };
        let place = layout::tile(tile);
        let out = if x == 0 {
            Vec3::NEG_X
        } else if x == GRID_WIDTH - 1 {
            Vec3::X
        } else if y == 0 {
            Vec3::NEG_Z
        } else {
            Vec3::Z
        };
        let mark = Paint::decal(WARNING, 0.12 + 0.3 * alarm);
        stage.floor(place + Vec3::Y * DECAL_LIFT, Vec2::splat(0.46), mark);
        let door = place + out * (0.5 + BORDER / 2.0);
        let across = vec3(out.z.abs(), 0.0, out.x.abs());
        let opening = across * 0.9 + out.abs() * (BORDER + 0.04) + Vec3::Y * 0.42;
        stage.block(door + Vec3::Y * 0.22, opening, 0.02, COAL);
        for side in [-1.0, 1.0] {
            let post = door + across * side * 0.5 + Vec3::Y * 0.36;
            stage.block(post, vec3(0.2, 0.72, 0.2), 0.03, SULPHUR);
            let lamp = post + Vec3::Y * 0.42;
            let glow = Paint::glowing(palette::mix(COAL, EMBER, 0.3 + 0.7 * alarm), alarm);
            stage.body(Body::Sphere, pose(lamp, Vec3::splat(0.16)), glow);
        }
    }
}

/// Munitionskiste: ein grüner Koffer, der sich langsam dreht.
fn draw_crate(stage: &mut Stage, tile: Tile, clock: f64) {
    let place = layout::tile(tile);
    let float = 0.08 * pulse(clock + f64::from(tile.x()), 1.8);
    stage.shadow(place, Vec2::splat(0.5), 0.36);
    let stand = Mat4::from_translation(place + Vec3::Y * (0.3 + float))
        * Mat4::from_rotation_y(clock as f32 * 0.9);
    stage.body(Body::Cube, stand * pose(Vec3::ZERO, vec3(0.66, 0.34, 0.44)), MOSS);
    let lid = pose(Vec3::Y * 0.18, vec3(0.7, 0.08, 0.48));
    stage.body(Body::Cube, stand * lid, palette::shade(MOSS, 1.35));
    let lock = pose(vec3(0.0, 0.06, 0.0), vec3(0.14, 0.12, 0.5));
    stage.body(Body::Cube, stand * lock, Paint::glowing(GOOD, 0.8));
    stage.halo(place + Vec3::Y * 0.4, 0.75, GOOD, 0.22);
}

fn draw_sparks(stage: &mut Stage, shot: &Shot) {
    for spark in shot.sparks {
        let place = layout::ground(spark.position());
        let flicker = (shot.time as f32 * 31.0 + f32::from(spark.id)).sin();
        let middle = place + Vec3::Y * 0.5;
        stage.shadow(place, Vec2::splat(0.25), 0.3);
        let ball = pose(middle, Vec3::splat(0.3 + 0.05 * flicker));
        stage.body(Body::Sphere, ball, Paint::glowing(palette::mix(ARC, WHITE, 0.5), 1.0));
        stage.halo(middle, 0.7, ARC, 0.7 + 0.2 * flicker);
    }
}

fn draw_effects(stage: &mut Stage, effects: &Effects) {
    for tracer in effects.tracers() {
        let rest = 1.0 - tracer.age / TRACER_SECONDS;
        let middle = tracer.from + layout::direction(tracer.angle) * tracer.length / 2.0;
        let width = tracer.thickness * rest;
        let line = Mat4::from_scale_rotation_translation(
            vec3(width, width, tracer.length),
            Quat::from_rotation_y(layout::turn(tracer.angle)),
            middle,
        );
        stage.body(Body::Cube, line, Paint::glowing(FLAME_CORE, 1.0));
    }
    for throw in effects.throws() {
        let flown = throw.age / THROW_SECONDS;
        let rise = 4.0 * THROW_RISE * flown * (1.0 - flown);
        let place = throw.from.lerp(throw.to, flown) + Vec3::Y * rise;
        stage.body(Body::Sphere, pose(place, Vec3::splat(0.28)), palette::shade(MOSS, 0.7));
        stage.halo(place, 0.35, EMBER, 0.6);
    }
    effects.debris.draw(stage);
}

/// Vier Striche vom Rand zur Mitte, die sie frei lassen.
fn cross() -> Shape {
    let mut shape = Shape::default();
    for quarter in 0..4_u8 {
        let turn = Quat::from_rotation_y(f32::from(quarter) * FRAC_PI_2);
        flat_quad(&mut shape, turn, [(-0.025, 0.25), (0.025, 0.25), (0.025, 0.94), (-0.025, 0.94)]);
    }
    shape
}

fn mark() -> Shape {
    let mut shape = Shape::default();
    let half = 0.36 * TAU / f32::from(DIAL_MARKS);
    let corners = [(-half, 0.84), (half, 0.84), (half, 1.0), (-half, 1.0)]
        .map(|(angle, radius)| (radius * angle.sin(), -radius * angle.cos()));
    flat_quad(&mut shape, Quat::IDENTITY, corners);
    shape
}

/// Hängt ein liegendes Viereck an, von oben sichtbar; Ecken als (x, z) der Reihe nach.
fn flat_quad(shape: &mut Shape, turn: Quat, corners: [(f32, f32); 4]) {
    let [a, b, c, d] = corners.map(|(x, z)| shape.point(turn * vec3(x, 0.0, z), Vec3::Y));
    shape.quad(a, b, c, d);
}

fn bomb() -> Shape {
    let mut shape = Shape::default();
    let middle = Mat4::from_translation(Vec3::Y * 0.42);
    shape.append(&Shape::capsule(0.21, 0.84, 12), middle);
    shape
}
