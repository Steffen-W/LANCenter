//! Zeichnet Brett, Figuren, Würfel und Markierungen aus den Körpern der Bühne und
//! rechnet, wo Figuren und Würfel unterwegs gerade sind.

use std::f32::consts::{FRAC_PI_4, PI, TAU};

use lancenter_games::ludo::{HOME, LegalMove, Ludo, Place, RING, Seat, SeatState, TOKENS};
use macroquad::{color::Color as Tone, prelude::*};

use super::{
    layout::{self, FRAME, HALF, Ray, TOP},
    pieces::{self, DIE_SIZE, Die, Pawn},
};
use crate::scene::{
    Body, Layer, Paint, Ring, Shape, Stage, drop_height, ease_in_out, ease_out, grain,
    palette::{
        self, ACCENT_HOVER, BOARD, COAL, GOOD, IVORY, SQUARE_DARK, SQUARE_LIGHT, TABLE, TEXT,
        WARNING,
    },
    pose,
};

// Maße in Einheiten der Welt, also in Feldern.

/// Markierungen liegen knapp über den Feldern, sonst flimmern beide ineinander.
const DECAL_LIFT: f32 = 0.012;
/// Die Schichten des Bretts liegen je um so viel übereinander.
const LAYER: f32 = 0.004;
/// Halbmesser der Felder und ihres dunklen Rands.
const FIELD: f32 = 0.4;
const RIM: f32 = 0.46;
/// Halbmesser der Fläche eines Hofs.
const YARD: f32 = 1.52;
/// Ecken je Feld.
const SEGMENTS: u16 = 24;

/// Dauer eines Sprungs von Feld zu Feld und seine Höhe.
const HOP_SECONDS: f32 = 0.15;
const HOP_ARC: f32 = 0.42;
/// Der Sprung aus dem Hof aufs Startfeld ist weiter.
const LEAP_SECONDS: f32 = 0.36;
const LEAP_ARC: f32 = 1.0;
/// Flug einer geschlagenen Figur zurück in ihren Hof.
const FLIGHT_SECONDS: f32 = 0.6;
const FLIGHT_ARC: f32 = 2.4;
/// So hoch schwebt die Figur, deren Zug gerade gezeigt wird.
const LIFT: f32 = 0.16;

/// Dauer eines Wurfs, bis der Würfel liegt.
const CAST_SECONDS: f32 = 0.78;
/// So lange rollt er dabei, aus dieser Entfernung und Höhe.
const ROLL_SECONDS: f32 = 0.62;
const ROLL_REACH: f32 = 1.7;
const ROLL_DROP: f32 = 1.15;
const ROLL_TURNS: f32 = 1.75;

/// Ton des Felds, von dem die zuletzt gezogene Figur kam, und des Felds, auf dem sie
/// steht.
const TRAIL: Tone = Tone::new(1.0, 0.86, 0.45, 1.0);

/// Farbe eines Platzes: zu zweit dieselben wie in den anderen Brettspielen.
pub(super) fn tone(seat: Seat) -> Tone {
    palette::seat(match seat {
        Seat::One => 1,
        Seat::Two => 0,
        Seat::Three => 3,
        Seat::Four => 2,
    })
}

/// Der Platz, der in einer Ecke sitzt; Umkehrung von [`layout::corner`].
fn seat_in(corner: usize, bottom: Seat) -> Seat {
    Seat::from_index((corner + bottom.index()) % Seat::ALL.len()).unwrap_or(bottom)
}

/// Ein Zug, der gerade über das Brett läuft. Die Partie steht schon danach.
#[derive(Debug, Clone, Copy)]
pub(super) struct Travel {
    pub played: LegalMove,
    pub since: f64,
}

impl Travel {
    fn hop_seconds(&self) -> f32 {
        if self.played.leaves_yard() { LEAP_SECONDS } else { HOP_SECONDS }
    }

    /// Dauer, bis die Figur steht.
    pub(super) fn seconds(&self) -> f32 {
        self.played.path().count() as f32 * self.hop_seconds()
    }

    pub(super) fn is_over(&self, time: f64) -> bool {
        (time - self.since) as f32 >= self.seconds()
    }

    /// Wo die Figur gerade ist: Sie springt von Feld zu Feld.
    fn at(&self, time: f64, bottom: Seat) -> Vec3 {
        let LegalMove { seat, token, from, .. } = self.played;
        let hops = (time - self.since).max(0.0) as f32 / self.hop_seconds();
        let done = hops.floor() as usize;
        let mut stops = std::iter::once(from).chain(self.played.path()).skip(done);
        let spot = |place| layout::spot(seat, token, place, bottom);
        match (stops.next(), stops.next()) {
            (Some(start), Some(end)) => {
                let arc = if self.played.leaves_yard() { LEAP_ARC } else { HOP_ARC };
                glide(spot(start), spot(end), hops.fract(), arc)
            }
            _ => spot(self.played.to),
        }
    }
}

/// Eine geschlagene Figur: Sie bleibt stehen, bis die schlagende sie trifft, und
/// fliegt dann in ihren Hof.
#[derive(Debug, Clone, Copy)]
pub(super) struct Flight {
    pub seat: Seat,
    pub token: u8,
    /// Feld, auf dem sie geschlagen wurde.
    pub from: Place,
    /// Wann sie getroffen wird.
    pub start: f64,
    /// Ob sie schon getroffen wurde.
    pub struck: bool,
}

impl Flight {
    pub(super) fn is_over(&self, time: f64) -> bool {
        (time - self.start) as f32 >= FLIGHT_SECONDS
    }

    fn at(&self, time: f64, bottom: Seat) -> Vec3 {
        let from = layout::spot(self.seat, self.token, self.from, bottom);
        let to = layout::spot(self.seat, self.token, Place::Yard, bottom);
        glide(from, to, (time - self.start) as f32 / FLIGHT_SECONDS, FLIGHT_ARC)
    }
}

fn glide(from: Vec3, to: Vec3, progress: f32, arc: f32) -> Vec3 {
    let eased = ease_in_out(progress);
    from.lerp(to, eased) + Vec3::Y * arc * (PI * eased).sin()
}

/// Der Würfel: bei wem er liegt, was er zeigt und wie er dorthin gekommen ist.
#[derive(Debug, Clone, Copy)]
pub(super) struct Dice {
    /// Platz, bei dem der Würfel liegt.
    pub holder: Seat,
    pub value: u8,
    /// Wann er zuletzt geworfen wurde.
    cast: f64,
    /// Von welchem Platz er herüberkommt und seit wann.
    handed: Option<(Seat, f64)>,
    /// Unterscheidet die Würfe: Jeder bleibt etwas anders gedreht liegen.
    turn: usize,
}

impl Dice {
    /// Der Würfel liegt still bei einem Platz.
    pub(super) fn resting(holder: Seat, value: u8) -> Self {
        Self { holder, value, cast: f64::MIN, handed: None, turn: 0 }
    }

    /// Der Platz wirft ihn bei sich.
    pub(super) fn throw(&mut self, seat: Seat, value: u8, turn: usize, time: f64) {
        *self = Self { holder: seat, value, cast: time, handed: None, turn };
    }

    /// Er wandert zu dem Platz, der als Nächster würfelt.
    pub(super) fn hand(&mut self, to: Seat, time: f64) {
        if self.holder != to {
            self.handed = Some((self.holder, time));
            self.holder = to;
        }
    }

    fn hand_seconds(from: Vec3, to: Vec3) -> f32 {
        0.3 + 0.022 * from.distance(to)
    }

    /// Ob er gerade rollt oder unterwegs ist.
    pub(super) fn is_moving(&self, time: f64, bottom: Seat) -> bool {
        let to = layout::die_spot(self.holder, bottom);
        let handing = self.handed.is_some_and(|(from, since)| {
            let seconds = Self::hand_seconds(layout::die_spot(from, bottom), to);
            (time - since) as f32 <= seconds
        });
        handing || (time - self.cast) as f32 <= CAST_SECONDS
    }

    /// Punkt auf dem Tisch, über dem er gerade ist, seine Höhe darüber und seine Drehung.
    fn pose(&self, time: f64, bottom: Seat) -> (Vec3, f32, Mat4) {
        let to = layout::die_spot(self.holder, bottom);
        let rest =
            Mat4::from_rotation_y((grain(self.turn, 0) - 0.5) * 0.9) * pieces::showing(self.value);
        if let Some((from, since)) = self.handed {
            let from = layout::die_spot(from, bottom);
            let progress = (time - since) as f32 / Self::hand_seconds(from, to);
            if progress < 1.0 {
                let eased = ease_in_out(progress);
                let height = (0.5 + 0.09 * from.distance(to)) * (PI * eased).sin();
                return (from.lerp(to, eased), height, rest);
            }
        }
        let seconds = (time - self.cast) as f32;
        if seconds >= CAST_SECONDS {
            return (to, 0.0, rest);
        }
        // Er rollt von außen auf seinen Platz zu und dreht sich dabei um die Achse quer dazu.
        let outside = vec3(to.x.signum(), 0.0, 0.25).normalize();
        let rolled = ease_out(seconds / ROLL_SECONDS);
        let spin = Mat4::from_axis_angle(outside.cross(Vec3::Y), (1.0 - rolled) * ROLL_TURNS * TAU);
        let height = drop_height(seconds, ROLL_DROP, 26.0, 0.45);
        (to + outside * ROLL_REACH * (1.0 - rolled), height, spin * rest)
    }

    /// Wo er liegt, wenn er zur Ruhe gekommen ist.
    pub(super) fn spot(&self, bottom: Seat) -> Vec3 {
        layout::die_spot(self.holder, bottom)
    }
}

/// Ob der Würfel darauf wartet, dass der Spieler ihn wirft.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Offer {
    #[default]
    No,
    Waiting,
    /// Der Zeiger steht auf ihm.
    Hovered,
}

/// Was in einem Bild zu sehen ist.
pub(super) struct Shot<'a> {
    /// `None`, solange sich die Mitspieler sammeln: Dann liegt das Brett leer da.
    pub game: Option<&'a Ludo>,
    /// Platz, der unten sitzt.
    pub bottom: Seat,
    pub time: f64,
    /// Züge, zwischen denen der Spieler wählt: Die Felder ihrer Figuren sind getönt.
    /// Sonst sähe man einer Figur nicht an, dass sie feststeht.
    pub movable: &'a [LegalMove],
    /// Zug, auf dem Zeiger oder Tastatur stehen: Sein Weg und sein Ziel sind zu sehen.
    pub chosen: Option<LegalMove>,
    /// Ob die Tastatur die Figur des gewählten Zugs einrahmt.
    pub cursor: bool,
    pub travel: Option<&'a Travel>,
    pub flight: Option<&'a Flight>,
    pub dice: Option<&'a Dice>,
    pub offer: Offer,
    /// „Einfache Grafik“: ohne Lichthöfe.
    pub simple: bool,
}

/// Was zu einer Ecke gehört, je Ton ein Körper.
#[derive(Default)]
struct Corner {
    /// Startfeld, Zielreihe und der Keil in der Mitte.
    fields: Shape,
    /// Fläche des Hofs und die Bahn unter der Zielreihe.
    ground: Shape,
    /// Plätze im Hof: hell wie der Rundweg, damit die Figuren sich abheben.
    places: Shape,
}

pub(super) struct Scenery {
    pawn: Pawn,
    die: Die,
    /// Der Sockel samt Rahmen, die dunkle Fuge um die Fläche und die Fläche selbst.
    slab: Shape,
    joint: Shape,
    face: Shape,
    /// Die Bahn, die die Felder des Rundwegs verbindet.
    track: Shape,
    /// Dunkle Ränder unter allen Feldern.
    rims: Shape,
    /// Die Felder des Rundwegs außer den Startfeldern, und der Knopf in der Mitte.
    fields: Shape,
    corners: [Corner; 4],
    /// Flacher Ring um ein Feld.
    ring: Shape,
}

impl Default for Scenery {
    fn default() -> Self {
        let up = vec2(0.0, 1.0);
        let level = |layer: f32| Vec3::Y * (layer - 5.0) * LAYER;
        let reach = 2.0 * (HALF + FRAME);
        // Die Fläche liegt eine Spur höher als der Rahmen, wie eingelegt.
        let height = TOP - 0.03;
        let mut slab = Shape::default();
        let block = Shape::block(vec3(reach, height, reach), 0.07);
        slab.append(&block, Mat4::from_translation(Vec3::Y * height / 2.0));
        let (mut joint, mut face) = (Shape::default(), Shape::default());
        patch(&mut joint, Vec3::Y * TOP + level(0.0), HALF + 0.06);
        patch(&mut face, Vec3::Y * TOP + level(1.0), HALF);

        let (mut track, mut rims, mut fields) =
            (Shape::default(), Shape::default(), Shape::default());
        let mut corners: [Corner; 4] = Default::default();
        let disc = |shape: &mut Shape, at: Vec3, radius: f32, layer: f32| {
            shape.append(&Shape::disc(radius, SEGMENTS), Mat4::from_translation(at + level(layer)));
        };
        for index in 0..RING {
            let (here, next) =
                (layout::ring_from_corner(index), layout::ring_from_corner(index + 1));
            strip(&mut track, here + level(3.0), next + level(3.0), 0.085);
            disc(&mut rims, here, RIM, 4.0);
            let quarter = RING / 4;
            match corners.get_mut(usize::from(index / quarter)) {
                Some(corner) if index.is_multiple_of(quarter) => {
                    disc(&mut corner.fields, here, FIELD + 0.02, 5.0);
                }
                _ => disc(&mut fields, here, FIELD, 5.0),
            }
        }
        for (number, corner) in corners.iter_mut().enumerate() {
            let entry = layout::ring_from_corner(RING - 1 + (RING / 4) * number as u8);
            let hub = Vec3::Y * TOP;
            strip(&mut corner.ground, entry + level(3.0), hub.lerp(entry, 0.12) + level(3.0), 0.13);
            for index in 0..HOME {
                let at = layout::home_in_corner(number, index);
                disc(&mut rims, at, RIM - 0.02, 4.0);
                disc(&mut corner.fields, at, FIELD - 0.03, 5.0);
            }
            disc(&mut corner.ground, layout::yard_center(number), YARD, 2.0);
            for token in 0..TOKENS as u8 {
                let at = layout::yard_in_corner(number, token);
                disc(&mut rims, at, RIM, 4.0);
                disc(&mut corner.places, at, FIELD, 5.0);
            }
            wedge(&mut corner.fields, hub + level(5.0), 0.52, number);
        }
        // Die Mitte: ein dunkler Teller unter den vier Keilen und ein heller Knopf darauf.
        disc(&mut rims, Vec3::Y * TOP, 0.6, 4.0);
        disc(&mut fields, Vec3::Y * TOP, 0.17, 6.0);
        Self {
            pawn: Pawn::new(),
            die: Die::new(),
            slab,
            joint,
            face,
            track,
            rims,
            fields,
            corners,
            ring: Shape::lathe(&[Ring::new(0.4, 0.0, up), Ring::new(0.5, 0.0, up)], 28),
        }
    }
}

/// Waagerechtes Quadrat um `middle`, von oben sichtbar.
fn patch(shape: &mut Shape, middle: Vec3, half: f32) {
    let [a, b, c, d] = [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)]
        .map(|(x, z)| shape.point(middle + vec3(x * half, 0.0, z * half), Vec3::Y));
    shape.quad(a, b, c, d);
}

/// Waagerechtes Band von `from` nach `to`, von oben sichtbar.
fn strip(shape: &mut Shape, from: Vec3, to: Vec3, half: f32) {
    let across = (to - from).cross(Vec3::Y).normalize_or_zero() * half;
    let [a, b, c, d] = [from - across, from + across, to + across, to - across]
        .map(|corner| shape.point(corner, Vec3::Y));
    shape.quad(a, b, c, d);
}

/// Viertel einer Scheibe um `middle`, das auf die Zielreihe einer Ecke zeigt.
fn wedge(shape: &mut Shape, middle: Vec3, radius: f32, corner: usize) {
    const STEPS: u16 = 8;
    let center = shape.point(middle, Vec3::Y);
    let rim: Vec<u16> = (0..=STEPS)
        .map(|step| {
            let angle = -FRAC_PI_4 + 2.0 * FRAC_PI_4 * f32::from(step) / f32::from(STEPS);
            let outward = layout::turned(vec2(angle.sin(), angle.cos()), corner) * radius;
            shape.point(middle + vec3(outward.x, 0.0, outward.y), Vec3::Y)
        })
        .collect();
    for pair in rim.windows(2) {
        if let &[from, to] = pair {
            shape.triangle(center, from, to);
        }
    }
}

impl Scenery {
    /// Erlaubter Zug, dessen Figur der Zeiger trifft: zuerst die Figur selbst, die
    /// nächste vorn, sonst die, auf deren Feld er zeigt.
    pub(super) fn aimed(&self, ray: Ray, moves: &[LegalMove], bottom: Seat) -> Option<LegalMove> {
        let foot = |legal: &LegalMove| layout::spot(legal.seat, legal.token, legal.from, bottom);
        let struck = moves.iter().filter_map(|legal| {
            let start = ray.on_board - foot(legal);
            Some((legal, self.pawn.struck(start.xz(), ray.per_height.xz())?))
        });
        let nearest = struck.max_by(|(_, a), (_, b)| a.total_cmp(b)).map(|(legal, _)| *legal);
        let beneath = || moves.iter().find(|legal| ray.on_board.distance(foot(legal)) <= RIM);
        nearest.or_else(|| beneath().copied())
    }

    pub(super) fn draw(&self, stage: &mut Stage, shot: &Shot) {
        self.draw_board(stage, shot);
        self.draw_marks(stage, shot);
        self.draw_tokens(stage, shot);
        self.draw_die(stage, shot);
    }

    fn draw_board(&self, stage: &mut Stage, shot: &Shot) {
        let ground = |color| Paint { color, glow: 0.0, layer: Layer::Ground };
        stage.floor(Vec3::ZERO, Vec2::splat(80.0), TABLE);
        // Schatten nur rings um das Brett: Unter ihm lägen sie auch auf den Feldern,
        // denn Markierungen kennen keine Tiefe. Das Licht kommt von links vorn, also
        // fallen sie rechts und hinten breiter aus.
        let reach = HALF + FRAME;
        stage.shadow(vec3(reach + 0.3, 0.0, -0.35), vec2(1.1, reach + 1.1), 0.55);
        stage.shadow(vec3(0.35, 0.0, -reach - 0.25), vec2(reach + 1.1, 1.0), 0.45);
        stage.shadow(vec3(-reach, 0.0, 0.0), vec2(0.65, reach + 0.7), 0.36);
        stage.shadow(vec3(0.0, 0.0, reach), vec2(reach + 0.7, 0.65), 0.36);
        // Dieselbe Farbe wie die anderen Bretter: Alles gehört in dieselbe Schachtel.
        let face = palette::shade(SQUARE_DARK, 0.7);
        stage.shape(&self.slab, Mat4::IDENTITY, ground(palette::shade(BOARD, 0.86)));
        stage.shape(&self.joint, Mat4::IDENTITY, ground(palette::shade(COAL, 1.3)));
        stage.shape(&self.face, Mat4::IDENTITY, ground(face));
        stage.shape(&self.track, Mat4::IDENTITY, ground(palette::mix(face, SQUARE_LIGHT, 0.3)));
        stage.shape(&self.rims, Mat4::IDENTITY, ground(palette::shade(face, 0.52)));
        stage.shape(&self.fields, Mat4::IDENTITY, ground(SQUARE_LIGHT));
        for (number, corner) in self.corners.iter().enumerate() {
            let seat = seat_in(number, shot.bottom);
            let color = tone(seat);
            // Wer nicht mitspielt, dessen Ecke verblasst.
            let playing = shot.game.is_none_or(|game| {
                matches!(game.state(seat), SeatState::Playing | SeatState::Finished)
            });
            let (fields, base, places) = if playing {
                let pastel = palette::mix(color, SQUARE_LIGHT, 0.3);
                (pastel, palette::mix(color, face, 0.38), SQUARE_LIGHT)
            } else {
                let faint = palette::mix(face, SQUARE_LIGHT, 0.4);
                (faint, palette::mix(face, SQUARE_LIGHT, 0.12), faint)
            };
            stage.shape(&corner.ground, Mat4::IDENTITY, ground(base));
            stage.shape(&corner.fields, Mat4::IDENTITY, ground(fields));
            stage.shape(&corner.places, Mat4::IDENTITY, ground(places));
        }
    }

    /// Getönte Felder: der letzte Zug, die Figuren, die ziehen können, und Weg und Ziel
    /// des gewählten Zugs.
    fn draw_marks(&self, stage: &mut Stage, shot: &Shot) {
        let Some(game) = shot.game else { return };
        let bottom = shot.bottom;
        let lifted = |at: Vec3| at + Vec3::Y * DECAL_LIFT;
        let tint = |stage: &mut Stage, at: Vec3, radius: f32, color, opacity| {
            let paint = Paint::decal(color, opacity);
            stage.body(Body::Disc, pose(lifted(at), Vec3::splat(2.0 * radius)), paint);
        };
        let foot = |legal: &LegalMove, place| layout::spot(legal.seat, legal.token, place, bottom);
        // Der Platz ist vielleicht inzwischen ausgestiegen: Dann gibt es nichts zu zeigen.
        let last = game.last_move().filter(|last| game.tokens(last.seat).is_some());
        if let Some(last) = last.filter(|_| shot.movable.is_empty()) {
            if !last.leaves_yard() {
                tint(stage, foot(&last, last.from), RIM, TRAIL, 0.4);
            }
            tint(stage, foot(&last, last.to), RIM, TRAIL, 0.6);
        }
        for legal in shot.movable {
            tint(stage, foot(legal, legal.from), RIM + 0.04, GOOD, 0.62);
        }
        let Some(chosen) = shot.chosen else { return };
        tint(stage, foot(&chosen, chosen.from), RIM + 0.04, ACCENT_HOVER, 0.8);
        let mut path = chosen.path().peekable();
        while let Some(place) = path.next() {
            let at = foot(&chosen, place);
            if path.peek().is_some() {
                tint(stage, at, 0.1, TEXT, 0.85);
            } else if chosen.is_capture() {
                let paint = Paint::decal(WARNING, 0.95);
                stage.shape(&self.ring, pose(lifted(at) + Vec3::Y * DECAL_LIFT, Vec3::ONE), paint);
            } else {
                tint(stage, at, RIM + 0.04, GOOD, 0.75);
            }
        }
        if shot.cursor {
            let at = lifted(foot(&chosen, chosen.from)) + Vec3::Y * DECAL_LIFT;
            stage.shape(&self.ring, pose(at, Vec3::splat(1.16)), Paint::decal(TEXT, 0.95));
        }
    }

    fn draw_tokens(&self, stage: &mut Stage, shot: &Shot) {
        let Some(game) = shot.game else { return };
        let (bottom, time) = (shot.bottom, shot.time);
        for seat in game.seats() {
            let Some(tokens) = game.tokens(seat) else { continue };
            for (token, place) in (0u8..).zip(tokens) {
                let is = |other: Seat, number: u8| other == seat && number == token;
                let mut foot = layout::spot(seat, token, place, bottom);
                let travel =
                    shot.travel.filter(|travel| is(travel.played.seat, travel.played.token));
                let flight = shot.flight.filter(|flight| is(flight.seat, flight.token));
                let chosen = shot.chosen.filter(|chosen| is(chosen.seat, chosen.token));
                if let Some(travel) = travel {
                    foot = travel.at(time, bottom);
                } else if let Some(flight) = flight {
                    foot = flight.at(time, bottom);
                } else if chosen.is_some() {
                    foot.y += LIFT;
                }
                self.stand(stage, seat, foot, 1.0);
            }
        }
        // Wohin der gewählte Zug führt: die Figur noch einmal, durchscheinend.
        if let Some(chosen) = shot.chosen {
            let at = layout::spot(chosen.seat, chosen.token, chosen.to, bottom);
            let color = tone(chosen.seat);
            stage.shape(&self.pawn.body, pose(at, Vec3::ONE), Paint::ghost(color, 0.5));
        }
    }

    fn stand(&self, stage: &mut Stage, seat: Seat, foot: Vec3, scale: f32) {
        let radius = Pawn::RADIUS * scale;
        // Je höher die Figur schwebt, desto weiter wandert ihr Schatten und verblasst.
        let above = (foot.y - TOP).max(0.0);
        let shadow =
            vec3(foot.x + 0.05 + 0.2 * above, TOP + DECAL_LIFT, foot.z - 0.05 - 0.2 * above);
        stage.shadow(shadow, Vec2::splat(radius * 1.35), 0.5 / (1.0 + 1.5 * above));
        let place = pose(foot, Vec3::splat(scale));
        let color = tone(seat);
        stage.shape(&self.pawn.body, place, color);
        stage.shape(&self.pawn.trim, place, palette::mix(color, WHITE, 0.55));
    }

    fn draw_die(&self, stage: &mut Stage, shot: &Shot) {
        let Some(dice) = shot.dice else { return };
        let (ground, height, turn) = dice.pose(shot.time, shot.bottom);
        // Über dem Brett fällt sein Schatten auf dessen Fläche.
        let over_board = ground.x.abs().max(ground.z.abs()) < HALF + FRAME;
        let floor = if over_board { TOP } else { 0.0 };
        let hovered = shot.offer == Offer::Hovered;
        let lift = height + if hovered { 0.12 } else { 0.0 };
        let shadow =
            vec3(ground.x + 0.08 + 0.2 * lift, floor + DECAL_LIFT, ground.z - 0.08 - 0.2 * lift);
        stage.shadow(shadow, Vec2::splat(DIE_SIZE * 0.86), 0.5 / (1.0 + lift));
        if shot.offer != Offer::No {
            // Ein heller Kranz auf dem Tisch: Dieser Würfel wartet auf einen Klick.
            let at = vec3(ground.x, DECAL_LIFT, ground.z);
            let strength = if hovered { 0.5 } else { 0.3 };
            stage.body(Body::Disc, pose(at, Vec3::splat(2.6)), Paint::decal(GOOD, strength));
            if !shot.simple {
                // Hoch genug, dass der Tisch den Schein nicht abschneidet.
                stage.halo(at + Vec3::Y * 1.0, 1.5, GOOD, 0.2);
            }
        }
        let center = ground + Vec3::Y * (floor + DIE_SIZE / 2.0 + lift);
        let place = Mat4::from_translation(center) * turn;
        stage.shape(&self.die.body, place, IVORY);
        stage.shape(&self.die.pips, place, palette::shade(COAL, 1.25));
    }
}
