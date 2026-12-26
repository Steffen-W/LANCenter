//! Bewegung über ein Feld aus Kacheln.

use serde::{Deserialize, Serialize};

use crate::PLAYER_SIZE;

/// Mittelpunkt einer Figur auf einem Feld aus `W` × `H` Kacheln.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position<const W: u8, const H: u8> {
    pub x: f32,
    pub y: f32,
}

impl<const W: u8, const H: u8> Position<W, H> {
    /// Verschiebt den Punkt ins Spielfeld. NaN wird zur Mitte der ersten Kachel, damit
    /// auch ungültige Werte aus dem Netz keinen Schaden anrichten.
    pub fn clamped(self) -> Self {
        let clamp = |value: f32, size: u8| {
            let half = PLAYER_SIZE / 2.0;
            if value.is_nan() { 0.5 } else { value.clamp(half, f32::from(size) - half) }
        };
        Self { x: clamp(self.x, W), y: clamp(self.y, H) }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self { x: self.x + (other.x - self.x) * t, y: self.y + (other.y - self.y) * t }
    }

    pub fn distance(self, other: Self) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// Weiter kommt eine Figur in einem Schritt nie. Mehr als eine halbe Kachel würde
/// Hindernisse überspringen.
const MAX_STEP: f32 = 0.4;
/// Ragt eine Figur höchstens so weit vor ein Hindernis, rutscht sie daran vorbei.
const CORNER_ASSIST: f32 = 0.45;
/// Fängt Rundungsfehler ab, wenn eine Figur genau an einer Kachelgrenze anliegt.
const EPSILON: f32 = 1e-4;

/// Ob eine Figur an der Stelle `body` in die Kachel um `center` ragt.
pub fn touches<const W: u8, const H: u8>(body: Position<W, H>, center: Position<W, H>) -> bool {
    let reach = 0.5 + PLAYER_SIZE / 2.0 - EPSILON;
    (body.x - center.x).abs() < reach && (body.y - center.y).abs() < reach
}

/// Verschiebt eine Figur um `(dx, dy)` Kacheln, nacheinander entlang beider Achsen und
/// bis vor das nächste Hindernis. `blocked(x, y, body)` sagt, ob die Kachel für eine
/// Figur an der Stelle `body` gesperrt ist, auch außerhalb des Felds.
///
/// Das Ergebnis hängt nur von den Argumenten ab und liegt immer im Feld, auch bei
/// ungültigen Werten. Stößt die Figur mit einer Ecke an und bewegt sich nur entlang einer
/// Achse, weicht sie seitlich in den freien Gang aus, statt hängen zu bleiben.
pub fn slide<const W: u8, const H: u8>(
    position: Position<W, H>,
    (dx, dy): (f32, f32),
    blocked: impl Fn(i32, i32, Position<W, H>) -> bool,
) -> Position<W, H> {
    let limited = |d: f32| if d.is_nan() { 0.0 } else { d.clamp(-MAX_STEP, MAX_STEP) };
    let (dx, dy) = (limited(dx), limited(dy));
    let position = slide_axis(position.clamped(), Axis::X, dx, dy == 0.0, &blocked);
    slide_axis(position, Axis::Y, dy, dx == 0.0, &blocked).clamped()
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

impl Axis {
    /// Koordinate in Bewegungsrichtung und die quer dazu.
    fn split<const W: u8, const H: u8>(self, position: Position<W, H>) -> (f32, f32) {
        match self {
            Self::X => (position.x, position.y),
            Self::Y => (position.y, position.x),
        }
    }

    fn join<T>(self, along: T, across: T) -> (T, T) {
        match self {
            Self::X => (along, across),
            Self::Y => (across, along),
        }
    }
}

/// Erste und letzte Kachelreihe, die eine Strecke wirklich überdeckt.
fn first_tile(from: f32) -> i32 {
    (from + EPSILON).floor() as i32
}

fn last_tile(to: f32) -> i32 {
    (to - EPSILON).ceil() as i32 - 1
}

/// Bewegt die Figur entlang einer Achse bis vor das nächste Hindernis.
fn slide_axis<const W: u8, const H: u8>(
    position: Position<W, H>,
    axis: Axis,
    delta: f32,
    assist: bool,
    blocked: impl Fn(i32, i32, Position<W, H>) -> bool,
) -> Position<W, H> {
    if delta == 0.0 {
        return position;
    }
    let half = PLAYER_SIZE / 2.0;
    let (along, across) = axis.split(position);
    let target = along + delta;
    // Kacheln vor der Vorderkante und die Stelle, an der die Figur an ihnen anliegt.
    let (ahead, limit) = if delta > 0.0 {
        let ahead = last_tile(target + half);
        (ahead, ahead as f32 - half)
    } else {
        let ahead = first_tile(target - half);
        (ahead, (ahead + 1) as f32 + half)
    };
    // Schmaler als eine Kachel, also höchstens zwei nebeneinander.
    let (low, high) = (first_tile(across - half), last_tile(across + half));
    let is_blocked = |across| {
        let (x, y) = axis.join(ahead, across);
        blocked(x, y, position)
    };
    let (low_blocked, high_blocked) = (is_blocked(low), is_blocked(high));
    let place = |along, across| {
        let (x, y) = axis.join(along, across);
        Position { x, y }
    };
    if !low_blocked && !high_blocked {
        return place(target, across);
    }
    // Nie rückwärts, auch wenn die Figur durch ungültige Werte im Hindernis steckt.
    let stopped =
        if delta > 0.0 { target.min(limit).max(along) } else { target.max(limit).min(along) };
    if !assist || low_blocked == high_blocked {
        return place(stopped, across);
    }
    // Nur eine der beiden Kacheln ist gesperrt: mit dem Rest des Wegs zur freien hin,
    // bis die Figur gerade nicht mehr vor der gesperrten steht. Dort war sie schon
    // teilweise, im Weg ist also nichts.
    let boundary = high as f32;
    let wanted = if high_blocked { boundary - half - across } else { boundary + half - across };
    if wanted.abs() > CORNER_ASSIST {
        return place(stopped, across);
    }
    let rest = (delta.abs() - (stopped - along).abs()).max(0.0);
    place(stopped, across + wanted.clamp(-rest, rest))
}
