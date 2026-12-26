//! Darstellung und Bedienung von „Vier gewinnt“: ein stehendes Brett auf dem Tisch.

use std::f32::consts::{FRAC_PI_2, TAU};

use lancenter_games::{COLUMNS, ConnectFour, Move, ROWS, Side, Status};
use lancenter_net::{Group, GroupView, MatchInfo, Presence, Seat};
use macroquad::prelude::*;

use crate::{
    scene::{
        Burst, Paint, Ring, Shape, Spring, Stage, View, drop_height, drop_time,
        palette::{
            self, BOARD, BOARD_LIGHT, COAL, GOOD, MUTED, SIDE_ONE, SIDE_TWO, TABLE, TEXT, WARNING,
        },
        pose, pulse,
    },
    sound::Sound,
    ui::{Align, Ui},
};

// Maße in Einheiten der Welt: Ein Feld ist 1 breit und hoch, das Brett steht mittig
// über dem Ursprung und blickt nach vorn.

/// Unterkante der untersten Reihe über dem Tisch; darunter liegt die Fußleiste.
const GRID_BOTTOM: f32 = 0.62;
const GRID_TOP: f32 = GRID_BOTTOM + ROWS as f32;
/// Dicke der Platte mit den Löchern.
const THICKNESS: f32 = 0.44;
const HOLE_RADIUS: f32 = 0.39;
/// Breite des gebrochenen Rands der Löcher.
const HOLE_BEVEL: f32 = 0.035;
/// Etwas größer als die Löcher: Der Rand eines Steins steckt wie beim echten Spiel
/// in der Platte.
const DISC_RADIUS: f32 = 0.43;
const DISC_THICKNESS: f32 = 0.2;
/// Hier schwebt der Stein, der als Nächstes eingeworfen wird.
const HOVER: f32 = GRID_TOP + 0.62;
/// Ecken je Loch und Stein; durch 8 teilbar, damit die Ecken der Felder getroffen werden.
const SEGMENTS: u16 = 24;

/// Fallbeschleunigung der Steine. Kräftiger als in echt, damit der nächste Zug nicht
/// warten muss: Bis ganz unten dauert es gut 0,4 Sekunden.
const GRAVITY: f32 = 70.0;
/// Anteil der Geschwindigkeit, mit dem ein Stein nach dem Aufprall zurückspringt.
const BOUNCE: f32 = 0.28;
/// So lange pulsiert die Gewinnreihe, danach leuchtet sie ruhig weiter.
const CELEBRATION_SECONDS: f64 = 6.0;

const VIEW: View = View {
    target: Vec3::new(0.0, 3.75, 0.0),
    distance: 26.0,
    pitch: 0.24,
    yaw: 0.0,
    fov: 0.42,
    fade: (5.5, 10.5),
    shift: Vec2::ZERO,
};
/// Dieselbe Kamera ohne Auslaufen in der Ferne, für die Steine auf den Spielerkarten.
const CARD_VIEW: View = View { fade: (100.0, 101.0), ..VIEW };

const COLUMN_KEYS: [KeyCode; COLUMNS as usize] = [
    KeyCode::Key1,
    KeyCode::Key2,
    KeyCode::Key3,
    KeyCode::Key4,
    KeyCode::Key5,
    KeyCode::Key6,
    KeyCode::Key7,
];

pub(crate) struct ConnectFourScreen {
    /// Zuletzt gefallener Stein und seit wann er fällt.
    last: Option<(u8, u8)>,
    since: f64,
    /// Ob er schon aufgeschlagen ist.
    landed: bool,
    /// Seit wann die Gewinnreihe leuchtet und ob sie schon Funken gesprüht hat.
    won_since: Option<f64>,
    sparked: bool,
    /// Mit der Tastatur gewählte Spalte.
    column: u8,
    /// Wo der schwebende Stein gerade ist; er gleitet der gewählten Spalte nach.
    hover: Option<Spring>,
    /// Eine Spalte der Lochplatte, der Rahmen und ein Stein.
    plate: Shape,
    frame: Shape,
    disc: Shape,
}

impl Default for ConnectFourScreen {
    fn default() -> Self {
        Self {
            last: None,
            since: 0.0,
            landed: true,
            won_since: None,
            sparked: false,
            column: COLUMNS / 2,
            hover: None,
            plate: plate(),
            frame: frame(),
            disc: disc(),
        }
    }
}

impl ConnectFourScreen {
    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        group: &Group,
        view: &GroupView,
        info: &MatchInfo,
        (game, status): (&ConnectFour, Status),
    ) {
        let now = get_time();
        if game.last() != self.last {
            self.last = game.last();
            self.since = now;
            // Auf einem leeren Brett fällt nichts.
            self.landed = self.last.is_none();
            ui.animate();
        }
        let mine = info.side(view.me);
        let ready = info.is_full();
        let my_turn = ready && matches!(status, Status::Turn(side) if Some(side) == mine);
        let over = !matches!(status, Status::Turn(_));

        let mut stage = ui.stage();
        stage.begin(&VIEW);
        // Auch beim Warten angemeldet, damit der Fokus nicht auf „Zurück“ springt.
        let (selected, chosen) =
            if mine.is_some() && !over { self.choose(ui, &stage) } else { (None, false) };
        let fall = self.last.map_or(0.0, |(_, row)| drop_time(HOVER - center(0, row).y, GRAVITY));
        let settled = now - self.since > f64::from(fall);
        if settled && !std::mem::replace(&mut self.landed, true) {
            stage.shake(0.3);
            ui.speaker().play(Sound::DiscLanded, 1.0);
            match status {
                Status::Won(side) => ui.speaker().play(Sound::outcome(Some(side), mine), 1.0),
                Status::Draw => ui.speaker().play(Sound::Drawn, 1.0),
                Status::Turn(_) => {}
            }
        }
        let playable =
            selected.filter(|&column| my_turn && settled && game.landing_row(column).is_some());
        self.celebrate(ui, &mut stage, game, f64::from(fall));
        self.draw_board(ui, &mut stage, game, playable.zip(mine));
        stage.end();

        headline(ui, view, info, status);
        for side in [Side::One, Side::Two] {
            player(ui, view, info, side, ready && status == Status::Turn(side));
        }
        // Die Steine auf den Karten liegen über der Oberfläche, daher ein zweiter Durchgang.
        stage.begin(&CARD_VIEW);
        for side in [Side::One, Side::Two] {
            let tilt = Quat::from_rotation_x(FRAC_PI_2 - VIEW.pitch - 0.3);
            let place =
                stage.pick_plane(vec2(card(side).center().x, 338.0), Vec3::Z * 2.0, Vec3::Z);
            if let Some(place) = place {
                let pose = Mat4::from_scale_rotation_translation(Vec3::splat(0.7), tilt, place);
                stage.shape(&self.disc, pose, color(side));
            }
        }
        stage.end();
        if mine.is_some() && !over && ui.by_keyboard() {
            draw_column_numbers(ui, &stage, self.column);
        }
        drop(stage);

        if let Some(column) = playable
            && chosen
        {
            group.play(Move::ConnectFour { column });
        }
        if ready
            && mine.is_some()
            && over
            && ui.button(Rect::new(540.0, 648.0, 200.0, 46.0), "Nochmal", true)
        {
            group.rematch();
        }
    }

    /// Gewählte Spalte und ob dort ein Stein hinein soll. Mit der Tastatur geht das
    /// über Pfeiltasten und Eingabe oder direkt mit den Ziffern.
    fn choose(&mut self, ui: &Ui, stage: &Stage) -> (Option<u8>, bool) {
        let corners = [vec3(-4.0, 0.0, 0.0), vec3(4.0, HOVER + 0.6, 0.0)];
        let [low, high] = corners.map(|corner| stage.project(corner).unwrap_or_default());
        let area = Rect::new(low.x, high.y, high.x - low.x, low.y - high.y);
        let board = ui.canvas("Spielbrett", area);
        if let Some((column, _)) = (0..COLUMNS).zip(COLUMN_KEYS).find(|&(_, k)| is_key_pressed(k)) {
            self.column = column;
            return (Some(column), true);
        }
        if ui.by_keyboard() {
            if board.focused && is_key_pressed(KeyCode::Left) {
                self.column = self.column.saturating_sub(1);
            }
            if board.focused && is_key_pressed(KeyCode::Right) {
                self.column = (self.column + 1).min(COLUMNS - 1);
            }
            return (board.focused.then_some(self.column), board.activated);
        }
        // Der Zeiger wählt die Spalte, auf deren Vorderseite er zeigt.
        let front = Vec3::Z * THICKNESS / 2.0;
        let hovered = stage
            .pick_plane(ui.pointer(), front, Vec3::Z)
            .filter(|point| (0.0..HOVER + 0.6).contains(&point.y))
            .map(|point| (point.x + f32::from(COLUMNS) / 2.0).floor())
            .filter(|column| (0.0..f32::from(COLUMNS)).contains(column))
            .map(|column| column as u8);
        (hovered, hovered.is_some() && is_mouse_button_pressed(MouseButton::Left))
    }

    /// Lässt die Gewinnreihe Funken sprühen, sobald ihr letzter Stein liegt.
    fn celebrate(&mut self, ui: &Ui, stage: &mut Stage, game: &ConnectFour, fall: f64) {
        let Some(line) = game.winning_line() else {
            self.won_since = None;
            self.sparked = false;
            return;
        };
        let since = *self.won_since.get_or_insert(self.since + fall);
        let now = get_time();
        if now < since + CELEBRATION_SECONDS {
            ui.animate();
        }
        if now < since || !self.landed || std::mem::replace(&mut self.sparked, true) {
            return;
        }
        for (column, row) in line {
            let side = game.disc(column, row).unwrap_or(Side::One);
            let position = center(column, row) + Vec3::Z * THICKNESS;
            let sparks = Burst::sparks(position, palette::mix(color(side), WHITE, 0.3));
            stage.burst(&Burst { count: 12, speed: 3.8, size: 0.24, ..sparks });
        }
    }

    fn draw_board(
        &mut self,
        ui: &Ui,
        stage: &mut Stage,
        game: &ConnectFour,
        preview: Option<(u8, Side)>,
    ) {
        let now = get_time();
        stage.floor(Vec3::ZERO, Vec2::splat(40.0), TABLE);
        // Das Licht kommt von links vorn, also liegen die Schatten rechts hinten.
        // Der lange hinter dem Brett liegt auf dem Stück Tisch, das durch die unteren
        // Löcher zu sehen ist: Dunkel dahinter lässt leere Löcher leer aussehen.
        stage.shadow(vec3(0.9, 0.0, -4.6), vec2(6.4, 5.0), 0.66);
        stage.shadow(vec3(0.3, 0.0, -0.5), vec2(4.6, 1.3), 0.5);
        for side in [-1.0, 1.0] {
            stage.shadow(vec3(side * 3.65 + 0.12, 0.0, 0.1), vec2(0.62, 1.75), 0.4);
        }
        stage.shape(&self.frame, Mat4::IDENTITY, palette::shade(BOARD, 0.86));
        for column in 0..COLUMNS {
            let x = center(column, 0).x;
            let lit = preview.is_some_and(|(chosen, _)| chosen == column);
            let tone = if lit { BOARD_LIGHT } else { BOARD };
            stage.shape(&self.plate, pose(vec3(x, GRID_BOTTOM, 0.0), Vec3::ONE), tone);
            // Der Schlitz, in den die Steine fallen.
            stage.block(vec3(x, GRID_TOP, 0.0), vec3(0.88, 0.012, 0.25), 0.0, COAL);
        }

        let winning = game.winning_line();
        // Wie weit die Gewinnreihe schon hervorgehoben ist, und ihr Pulsieren.
        let shown =
            self.won_since.map_or(0.0, |since| ((now - since) / 0.4).clamp(0.0, 1.0)) as f32;
        let calm = self
            .won_since
            .map_or(0.0, |since| ((now - since) / CELEBRATION_SECONDS).clamp(0.0, 1.0))
            as f32;
        let beat = 0.5 + (pulse(now - self.won_since.unwrap_or(now), 1.1) - 0.5) * (1.0 - calm);
        let upright = Quat::from_rotation_x(FRAC_PI_2);
        let disc = |position: Vec3| Mat4::from_rotation_translation(upright, position);
        for (column, row) in (0..COLUMNS).flat_map(|column| (0..ROWS).map(move |row| (column, row)))
        {
            let Some(side) = game.disc(column, row) else { continue };
            let mut position = center(column, row);
            if self.last == Some((column, row)) {
                let seconds = (now - self.since) as f32;
                position.y += drop_height(seconds, HOVER - position.y, GRAVITY, BOUNCE);
            }
            let won = winning.is_some_and(|line| line.contains(&(column, row)));
            let paint = if won {
                let bright = palette::mix(color(side), WHITE, 0.12 * beat * shown);
                stage.halo(
                    position + Vec3::Z * (THICKNESS / 2.0 + 0.05),
                    0.78,
                    color(side),
                    (0.16 + 0.26 * beat) * shown,
                );
                Paint::glowing(bright, (0.1 + 0.22 * beat) * shown)
            } else {
                // Alle anderen treten zurück, damit die Reihe ins Auge fällt.
                Paint::solid(palette::shade(color(side), 1.0 - 0.42 * shown))
            };
            stage.shape(&self.disc, disc(position), paint);
        }

        let Some((column, side)) = preview else {
            self.hover = None;
            return;
        };
        let target = center(column, 0).x;
        let hover = self.hover.get_or_insert(Spring::at(target));
        hover.update(target, 320.0, 26.0, get_frame_time());
        if !hover.rests_at(target) {
            ui.animate();
        }
        // Er neigt sich in die Richtung, in die er gleitet, und wippt dabei sacht.
        let lean = Quat::from_rotation_z((-hover.velocity * 0.035).clamp(-0.5, 0.5));
        let bob = 0.05 * (now * 2.6).sin() as f32;
        let place = vec3(hover.value, HOVER + bob, 0.0);
        stage.shape(
            &self.disc,
            Mat4::from_rotation_translation(lean * upright, place),
            color(side),
        );
        if let Some(row) = game.landing_row(column) {
            stage.shape(&self.disc, disc(center(column, row)), Paint::ghost(color(side), 0.42));
        }
    }
}

/// Die Ziffern, mit denen sich ein Stein direkt einwerfen lässt, auf der Fußleiste.
fn draw_column_numbers(ui: &Ui, stage: &Stage, selected: u8) {
    for column in 0..COLUMNS {
        let on_rail = vec3(center(column, 0).x, GRID_BOTTOM / 2.0 + 0.1, THICKNESS / 2.0 + 0.06);
        let Some(place) = stage.project(on_rail) else { continue };
        let color = if column == selected { TEXT } else { palette::with_alpha(TEXT, 0.55) };
        ui.text(&(column + 1).to_string(), place.x, place.y + 6.0, 16.0, color, Align::Center);
    }
}

fn headline(ui: &Ui, view: &GroupView, info: &MatchInfo, status: Status) {
    let mine = info.side(view.me);
    let name = |side| info.player(side).map_or("?", |seat| seat.name.as_str());
    let away = |side| {
        let member = info.player(side).and_then(Seat::member).and_then(|id| view.member(id));
        member.is_some_and(|member| !matches!(member.presence, Presence::Me | Presence::Online(_)))
    };
    let absent = [Side::One, Side::Two].into_iter().find(|&side| away(side));
    let (text, color) = match status {
        _ if !info.is_full() => ("Warte auf jemanden, der mitspielt …".into(), MUTED),
        Status::Won(side) if Some(side) == mine => ("Du hast gewonnen!".into(), GOOD),
        Status::Won(side) => (format!("{} hat gewonnen", name(side)), TEXT),
        Status::Draw => ("Unentschieden".into(), TEXT),
        Status::Turn(_) if absent.is_some() => {
            let name = absent.map_or("?", name);
            (format!("Verbindung zu {name} unterbrochen, einen Moment …"), WARNING)
        }
        Status::Turn(side) if Some(side) == mine => ("Du bist am Zug".into(), GOOD),
        Status::Turn(side) => (format!("{} ist am Zug", name(side)), TEXT),
    };
    ui.text(&text, 640.0, 64.0, 28.0, color, Align::Center);
}

/// Karte eines Spielers links oder rechts neben dem Brett.
fn card(side: Side) -> Rect {
    let x = match side {
        Side::One => 40.0,
        Side::Two => 990.0,
    };
    Rect::new(x, 300.0, 250.0, 120.0)
}

/// Spieler links und rechts neben dem Brett. Den Stein dazu zeichnet die Bühne.
fn player(ui: &Ui, view: &GroupView, info: &MatchInfo, side: Side, active: bool) {
    let area = card(side);
    ui.card(area);
    if active {
        ui.outline(area, color(side));
    }
    let middle = area.center().x;
    let seat = info.player(side);
    let name = seat.map_or("noch frei", |seat| seat.name.as_str());
    ui.text(name, middle, 386.0, 18.0, if seat.is_some() { TEXT } else { MUTED }, Align::Center);
    if seat.and_then(Seat::member) == Some(view.me) {
        ui.text("du", middle, 407.0, 14.0, MUTED, Align::Center);
    }
}

/// Mittelpunkt eines Felds in der Welt; Reihe 0 liegt unten.
fn center(column: u8, row: u8) -> Vec3 {
    vec3(
        f32::from(column) + 0.5 - f32::from(COLUMNS) / 2.0,
        GRID_BOTTOM + f32::from(row) + 0.5,
        0.0,
    )
}

fn color(side: Side) -> Color {
    match side {
        Side::One => SIDE_ONE,
        Side::Two => SIDE_TWO,
    }
}

/// Eine Spalte der Lochplatte, mit der Unterkante im Ursprung. Jedes Feld ist ein Ring
/// zwischen seinem quadratischen Rand und dem runden Loch; die Lochwand führt durch
/// die Platte. Eine Rückseite gibt es nicht: Die Kamera sieht sie nie.
fn plate() -> Shape {
    const FRONT: f32 = THICKNESS / 2.0;
    let mut shape = Shape::default();
    for row in 0..ROWS {
        let middle = vec3(0.0, f32::from(row) + 0.5, 0.0);
        let mut ring = |point: fn(Vec2) -> (Vec3, Vec3)| {
            let start = shape.points().len() as u16;
            for segment in 0..SEGMENTS {
                let outward = Vec2::from_angle(TAU * f32::from(segment) / f32::from(SEGMENTS));
                let (offset, normal) = point(outward);
                shape.point(middle + offset, normal);
            }
            start
        };
        let rings = [
            // Rand des Felds: der Kreis, auf das Quadrat hinausgeschoben.
            ring(|out| ((out / out.abs().max_element() / 2.0).extend(FRONT), Vec3::Z)),
            ring(|out| ((out * (HOLE_RADIUS + HOLE_BEVEL)).extend(FRONT), Vec3::Z)),
            ring(|out| ((out * HOLE_RADIUS).extend(FRONT - HOLE_BEVEL), -out.extend(0.0))),
            ring(|out| ((out * HOLE_RADIUS).extend(-FRONT), -out.extend(0.0))),
        ];
        for pair in rings.windows(2) {
            let &[outer, inner] = pair else { continue };
            for segment in 0..SEGMENTS {
                let next = (segment + 1) % SEGMENTS;
                shape.quad(outer + segment, outer + next, inner + next, inner + segment);
            }
        }
    }
    let top = [(-0.5, FRONT), (0.5, FRONT), (0.5, -FRONT), (-0.5, -FRONT)]
        .map(|(x, z)| shape.point(vec3(x, f32::from(ROWS), z), Vec3::Y));
    let [a, b, c, d] = top;
    shape.quad(a, b, c, d);
    shape
}

/// Alles um die Lochplatte herum: Fußleiste, Pfosten und Füße.
fn frame() -> Shape {
    const POST: f32 = 0.3;
    const FOOT: f32 = 0.2;
    let depth = THICKNESS + 0.12;
    let width = f32::from(COLUMNS) + 2.0 * POST;
    let mut shape = Shape::default();
    let mut add = |middle: Vec3, size: Vec3| {
        shape.append(&Shape::block(size, 0.05), Mat4::from_translation(middle));
    };
    add(
        vec3(0.0, f32::midpoint(FOOT, GRID_BOTTOM), 0.0),
        vec3(width, GRID_BOTTOM - FOOT + 0.04, depth),
    );
    for side in [-1.0, 1.0] {
        let x = side * (width - POST) / 2.0;
        let top = GRID_TOP + 0.14;
        add(vec3(x, f32::midpoint(FOOT, top), 0.0), vec3(POST, top - FOOT, depth));
        add(vec3(x, FOOT / 2.0 + 0.01, 0.0), vec3(POST + 0.26, FOOT + 0.02, 2.7));
    }
    shape
}

/// Ein Stein, liegend um den Ursprung: flacher Zylinder mit gebrochenem Rand und
/// einer leicht vertieften Mitte, in der sich das Licht fängt.
fn disc() -> Shape {
    const BEVEL: f32 = 0.03;
    const DIP: f32 = 0.028;
    let top = DISC_THICKNESS / 2.0;
    let (up, out) = (vec2(0.0, 1.0), vec2(1.0, 0.0));
    let slope = vec2(-0.6, 0.8);
    Shape::lathe(
        &[
            Ring::new(0.0, top - DIP, up),
            Ring::new(0.26, top - DIP, up),
            Ring::new(0.27, top - DIP, slope),
            Ring::new(0.30, top, slope),
            Ring::new(0.31, top, up),
            Ring::new(DISC_RADIUS - BEVEL, top, up),
            Ring::new(DISC_RADIUS, top - BEVEL, out),
            Ring::new(DISC_RADIUS, BEVEL - top, out),
            Ring::new(DISC_RADIUS - BEVEL, -top, -up),
            Ring::new(0.0, -top, -up),
        ],
        SEGMENTS + 8,
    )
}
