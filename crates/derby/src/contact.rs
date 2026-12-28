//! Zusammenstöße: Autos gegen Autos, Pfeiler, Rand und Hindernisse.
//!
//! Hier steht nur, wer wen wo berührt und wie sich dadurch Tempo und Drehung ändern. Was
//! ein Treffer kostet, entscheidet die Spielwelt.

use std::f32::consts::FRAC_1_SQRT_2;

use crate::{
    BARRIER_RADIUS, Barrier, Body, CAR_HEIGHT, CAR_LENGTH, CAR_WIDTH, CHAMFER, CarClass, Layout,
    Position, Side, track::nearest_between,
};

pub(crate) type Vector = (f32, f32);

/// Trägheitsmoment eines gewöhnlichen Autos je Masse. Etwas mehr als bei einem echten Rechteck, sonst
/// drehte jeder Streifschuss das Auto um.
const INERTIA: f32 = 0.55;
/// Langsamere Stöße federn nicht zurück, sonst zitterte alles, was aneinander lehnt.
const SOFT: f32 = 1.5;
/// So viel Überlappung bleibt stehen, damit sich Ruhendes weiter berührt.
const SLOP: f32 = 0.005;
/// Ecken knapp vor der Kante zählen beim Berührpunkt mit: Zwei flach aneinander liegende
/// Autos berühren sich in der Mitte und nicht abwechselnd an ihren Ecken.
const NEAR: f32 = 0.05;
/// Durchgänge gegen Rand und Pfeiler. Der Rand hat nur stumpfe Winkel, das geht schnell.
const PASSES: usize = 4;

pub(crate) fn dot(a: Vector, b: Vector) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: Vector, b: Vector) -> f32 {
    a.0 * b.1 - a.1 * b.0
}

/// Von `from` nach `to`.
pub(crate) fn between(from: Position, to: Position) -> Vector {
    (to.x - from.x, to.y - from.y)
}

pub(crate) fn moved(position: Position, (x, y): Vector, factor: f32) -> Position {
    Position { x: position.x + x * factor, y: position.y + y * factor }
}

/// Eine Berührung. Die Normale hat die Länge 1 und zeigt vom ersten zum zweiten.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Touch {
    pub normal: Vector,
    pub depth: f32,
    pub at: Position,
}

/// Wie leicht sich etwas verschieben und drehen lässt; 0 heißt gar nicht.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Ease {
    push: f32,
    turn: f32,
}

impl Ease {
    /// Rand und Pfeiler.
    pub(crate) const FIXED: Self = Self { push: 0.0, turn: 0.0 };

    /// Je länger, desto schwerer lässt es sich drehen.
    pub(crate) fn car(mass: f32, class: CarClass) -> Self {
        let square = |(length, width): Vector| length * length + width * width;
        let inertia = INERTIA * square(class.size()) / square((CAR_LENGTH, CAR_WIDTH));
        Self { push: 1.0 / mass, turn: 1.0 / (mass * inertia) }
    }

    /// Kehrwert der Masse.
    pub(crate) fn lightness(self) -> f32 {
        self.push
    }

    /// Rundes dreht sich beim Stoß nicht sichtbar.
    pub(crate) fn round(mass: f32) -> Self {
        Self { push: 1.0 / mass, turn: 0.0 }
    }
}

/// Wie hart und wie rau ein Stoß ist.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Surface {
    /// Anteil des Tempos, mit dem es zurückfedert.
    pub bounce: f32,
    /// Reibung im Verhältnis zum Stoß.
    pub friction: f32,
}

pub(crate) const WALL: Surface = Surface { bounce: 0.3, friction: 0.5 };

/// Tempo eines Punkts am Auto.
pub(crate) fn velocity_at(body: &Body, at: Position) -> Vector {
    let arm = between(body.position, at);
    (body.velocity.0 - body.spin * arm.1, body.velocity.1 + body.spin * arm.0)
}

/// Tempo, mit dem ein Auto auf das zufährt, was es berührt.
pub(crate) fn approach(body: &Body, touch: &Touch) -> f32 {
    dot(velocity_at(body, touch.at), touch.normal)
}

/// Stößt ein Auto an einer Stelle.
pub(crate) fn shove(body: &mut Body, ease: Ease, at: Position, impulse: Vector) {
    body.velocity.0 += impulse.0 * ease.push;
    body.velocity.1 += impulse.1 * ease.push;
    body.spin += cross(between(body.position, at), impulse) * ease.turn;
}

/// Überträgt den Stoß zweier Körper, die sich aufeinander zu bewegen. Liefert das Tempo, mit
/// dem sie vorher aufeinander trafen; negativ, wenn sie sich schon trennen.
pub(crate) fn collide(
    (a, ease_a): (&mut Body, Ease),
    (b, ease_b): (&mut Body, Ease),
    touch: &Touch,
    surface: Surface,
) -> f32 {
    let (normal, at) = (touch.normal, touch.at);
    let (from_a, from_b) = (velocity_at(a, at), velocity_at(b, at));
    let relative = (from_b.0 - from_a.0, from_b.1 - from_a.1);
    let closing = -dot(relative, normal);
    if closing <= 0.0 {
        return closing;
    }
    let (arm_a, arm_b) = (between(a.position, at), between(b.position, at));
    let resistance = |direction| {
        ease_a.push
            + ease_b.push
            + cross(arm_a, direction).powi(2) * ease_a.turn
            + cross(arm_b, direction).powi(2) * ease_b.turn
    };
    let bounce = if closing > SOFT { surface.bounce } else { 0.0 };
    let push = closing * (1.0 + bounce) / resistance(normal).max(f32::MIN_POSITIVE);
    let tangent = (-normal.1, normal.0);
    let limit = push * surface.friction;
    let drag =
        (-dot(relative, tangent) / resistance(tangent).max(f32::MIN_POSITIVE)).clamp(-limit, limit);
    let impulse = (normal.0 * push + tangent.0 * drag, normal.1 * push + tangent.1 * drag);
    shove(a, ease_a, at, (-impulse.0, -impulse.1));
    shove(b, ease_b, at, impulse);
    closing
}

/// Schiebt zwei überlappende Körper auseinander, den leichteren weiter.
pub(crate) fn separate(
    (a, ease_a): (&mut Position, Ease),
    (b, ease_b): (&mut Position, Ease),
    touch: &Touch,
) {
    let share = (touch.depth - SLOP).max(0.0) / (ease_a.push + ease_b.push).max(f32::MIN_POSITIVE);
    *a = moved(*a, touch.normal, -share * ease_a.push);
    *b = moved(*b, touch.normal, share * ease_b.push);
}

/// Halbe Länge und halbe Breite eines Autos.
fn halves(body: &Body) -> Vector {
    let (length, width) = body.class.size();
    (length / 2.0, width / 2.0)
}

/// Alle vier Ecken eines Autos.
pub(crate) fn corners(body: &Body) -> [Position; 4] {
    let (x, y) = body.forward();
    let (length, width) = halves(body);
    let (dx, dy) = (x * length, y * length);
    let (sx, sy) = (-y * width, x * width);
    let Position { x, y } = body.position;
    [
        Position { x: x + dx + sx, y: y + dy + sy },
        Position { x: x + dx - sx, y: y + dy - sy },
        Position { x: x - dx - sx, y: y - dy - sy },
        Position { x: x - dx + sx, y: y - dy + sy },
    ]
}

/// Stelle aus Sicht des Autos: nach vorn und nach rechts.
fn local(body: &Body, at: Position) -> Vector {
    let (forward, offset) = (body.forward(), between(body.position, at));
    (dot(forward, offset), cross(forward, offset))
}

/// Seite, die in diese Richtung zeigt. Schräg gilt noch als Bug oder Heck: Wer mit der
/// vorderen Ecke trifft, hat gerammt.
pub(crate) fn side_towards(body: &Body, direction: Vector) -> Side {
    let forward = body.forward();
    let along = dot(forward, direction);
    if along >= 0.5 {
        Side::Front
    } else if along <= -0.5 {
        Side::Back
    } else if cross(forward, direction) > 0.0 {
        Side::Right
    } else {
        Side::Left
    }
}

/// Mitte mehrerer Stellen; `None`, wenn es keine gibt.
fn middle(points: impl Iterator<Item = Position>) -> Option<Position> {
    let (x, y, count) = points
        .fold((0.0, 0.0, 0.0_f32), |(x, y, count), point| (x + point.x, y + point.y, count + 1.0));
    (count > 0.0).then_some(Position { x: x / count, y: y / count })
}

/// Ob sich zwei Dinge in diesen Höhen treffen können, statt dass eines über das andere fliegt.
pub(crate) fn level(a: f32, b: f32) -> bool {
    (a - b).abs() < CAR_HEIGHT
}

/// Ob und wo sich zwei Autos berühren: Zwei Rechtecke sind getrennt, sobald sie es entlang
/// einer ihrer Kanten sind. Sonst zeigt die flachste Überlappung, wie es auseinander geht.
pub(crate) fn cars_touch(a: &Body, b: &Body) -> Option<Touch> {
    let offset = between(a.position, b.position);
    let is_apart = !level(a.height, b.height);
    let (half_a, half_b) = (halves(a), halves(b));
    if is_apart || offset.0.hypot(offset.1) > half_a.0.hypot(half_a.1) + half_b.0.hypot(half_b.1) {
        return None;
    }
    let (ahead_a, ahead_b) = (a.forward(), b.forward());
    let right = |(x, y): Vector| (-y, x);
    let reach = |ahead: Vector, half: Vector, axis: Vector| {
        dot(ahead, axis).abs() * half.0 + cross(ahead, axis).abs() * half.1
    };
    let mut best: Option<(Vector, f32)> = None;
    for axis in [ahead_a, right(ahead_a), ahead_b, right(ahead_b)] {
        let distance = dot(offset, axis);
        let depth = reach(ahead_a, half_a, axis) + reach(ahead_b, half_b, axis) - distance.abs();
        if depth <= 0.0 {
            return None;
        }
        // Bei fast gleicher Tiefe gilt die erste Kante, damit die Richtung nicht flackert.
        if best.is_none_or(|(_, shallow)| depth < shallow - 1e-3) {
            let sign = if distance < 0.0 { -1.0 } else { 1.0 };
            best = Some(((axis.0 * sign, axis.1 * sign), depth));
        }
    }
    let inside = |body: &Body, at: &Position| {
        let ((along, across), half) = (local(body, *at), halves(body));
        along.abs() <= half.0 + NEAR && across.abs() <= half.1 + NEAR
    };
    let of_a = corners(a).into_iter().filter(|at| inside(b, at));
    let of_b = corners(b).into_iter().filter(|at| inside(a, at));
    // Ohne Ecke im anderen liegen sie über Kreuz.
    let at = middle(of_a.chain(of_b)).unwrap_or_else(|| a.position.lerp(b.position, 0.5));
    best.map(|(normal, depth)| Touch { normal, depth, at })
}

/// Stelle des Autos, die diesem Punkt am nächsten liegt.
pub(crate) fn nearest_point(body: &Body, to: Position) -> Position {
    let ((along, across), half) = (local(body, to), halves(body));
    let (along, across) = (along.clamp(-half.0, half.0), across.clamp(-half.1, half.1));
    let (x, y) = body.forward();
    moved(body.position, (x * along - y * across, y * along + x * across), 1.0)
}

/// Berührung zwischen einem Auto und etwas Rundem.
pub(crate) fn car_touches_round(body: &Body, center: Position, radius: f32) -> Option<Touch> {
    let at = nearest_point(body, center);
    let offset = between(at, center);
    let distance = offset.0.hypot(offset.1);
    if distance > radius {
        return None;
    }
    if distance > 1e-4 {
        let normal = (offset.0 / distance, offset.1 / distance);
        return Some(Touch { normal, depth: radius - distance, at });
    }
    // Die Mitte liegt schon im Auto: über die nächste Kante hinaus.
    let (along, across) = local(body, center);
    let (x, y) = body.forward();
    let half = halves(body);
    let (ahead, aside) = (half.0 - along.abs(), half.1 - across.abs());
    let (axis, sign, depth) =
        if ahead < aside { ((x, y), along, ahead) } else { ((-y, x), across, aside) };
    let sign = if sign < 0.0 { -1.0 } else { 1.0 };
    Some(Touch { normal: (axis.0 * sign, axis.1 * sign), depth: depth + radius, at })
}

/// Berührung zweier runder Dinge mit ihren Mitten und Halbmessern.
pub(crate) fn rounds_touch(a: (Position, f32), b: (Position, f32)) -> Option<Touch> {
    let offset = between(a.0, b.0);
    let distance = offset.0.hypot(offset.1);
    let depth = a.1 + b.1 - distance;
    if depth <= 0.0 {
        return None;
    }
    let normal =
        if distance > 1e-4 { (offset.0 / distance, offset.1 / distance) } else { (1.0, 0.0) };
    Some(Touch { normal, depth, at: moved(a.0, normal, a.1 - depth / 2.0) })
}

/// Der Rand: je Wand die Richtung nach innen und ihr Abstand vom Ursprung in dieser Richtung.
fn walls(layout: Layout) -> [(Vector, f32); 8] {
    const D: f32 = FRAC_1_SQRT_2;
    let (width, height) = layout.size();
    [
        ((1.0, 0.0), 0.0),
        ((-1.0, 0.0), -width),
        ((0.0, 1.0), 0.0),
        ((0.0, -1.0), -height),
        ((D, D), CHAMFER * D),
        ((-D, D), (CHAMFER - width) * D),
        ((D, -D), (CHAMFER - height) * D),
        ((-D, -D), (CHAMFER - width - height) * D),
    ]
}

/// Leitplanken und Flanken von Schanzen im Umkreis einer Stelle, die in dieser Höhe aufhalten.
fn barriers_near(
    layout: Layout,
    (at, height): (Position, f32),
    reach: f32,
) -> impl Iterator<Item = Barrier> {
    let barriers = layout.track().into_iter().flat_map(move |track| track.barriers_near(at));
    let houses = layout.site().into_iter().flat_map(move |site| site.barriers_near(at));
    let ramps = layout.ramps().iter().flat_map(move |ramp| ramp.walls(at, height));
    let reach = reach + BARRIER_RADIUS;
    barriers
        .chain(houses)
        .chain(ramps)
        .filter(move |barrier| barrier.blocks(height) && barrier.nearest(at).distance(at) < reach)
}

/// Abstand eines Punkts zum nächsten Stück Rand; draußen negativ.
pub(crate) fn clearance(layout: Layout, at: Position) -> f32 {
    walls(layout)
        .into_iter()
        .map(|(inward, distance)| dot((at.x, at.y), inward) - distance)
        .fold(f32::INFINITY, f32::min)
}

/// Wo ein Auto gerade an Rand, Leitplanke oder Pfeiler entlangschrammt.
pub fn scrape(body: &Body, layout: Layout) -> Option<Position> {
    const TOUCHING: f32 = 0.05;
    corners(body).into_iter().find(|&corner| {
        clearance(layout, corner) < TOUCHING
            || barriers_near(layout, (corner, body.height), TOUCHING).next().is_some()
            || layout
                .pillars()
                .iter()
                .any(|pillar| pillar.position.distance(corner) < pillar.radius + TOUCHING)
    })
}

/// Berührung eines Autos mit einer Wand. Je tiefer eine Ecke steckt, desto mehr zählt sie.
fn wall_touch(body: &Body, inward: Vector, distance: f32) -> Option<Touch> {
    let (mut depth, mut weight, mut x, mut y) = (0.0_f32, 0.0, 0.0, 0.0);
    for corner in corners(body) {
        let deep = distance - dot((corner.x, corner.y), inward);
        if deep > 0.0 {
            depth = depth.max(deep);
            weight += deep;
            x += corner.x * deep;
            y += corner.y * deep;
        }
    }
    let at = Position { x: x / weight, y: y / weight };
    (weight > 0.0).then_some(Touch { normal: (-inward.0, -inward.1), depth, at })
}

/// Tiefste Berührung eines Autos mit einem geraden Stück mit runden Enden, etwa einer Leitplanke.
/// Am nächsten kommen sich beide immer an einer Ecke des Autos oder an einem Ende des Stücks.
pub(crate) fn car_touches_line(
    body: &Body,
    (from, to): (Position, Position),
    radius: f32,
) -> Option<Touch> {
    let nearest = |at: Position| nearest_between(from, to, at);
    let on = corners(body).map(nearest);
    let ends = [from, to, nearest(body.position)];
    on.into_iter()
        .chain(ends)
        .filter_map(|at| car_touches_round(body, at, radius))
        .max_by(|a, b| a.depth.total_cmp(&b.depth))
}

/// Aufprall auf etwas Festes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Crash {
    /// Tempo auf das Hindernis zu.
    pub speed: f32,
    pub at: Position,
    pub side: Side,
}

/// Hält ein Auto mit allen Ecken im Rand, vor den Pfeilern und zwischen den Leitplanken. Liefert den härtesten Aufprall.
pub(crate) fn confine(body: &mut Body, ease: Ease, layout: Layout) -> Option<Crash> {
    let mut hardest: Option<Crash> = None;
    let walls = walls(layout);
    let (length, _) = body.class.size();
    let mut meet = |body: &mut Body, touch: &Touch| {
        let mut wall = Body::resting(touch.at, 0.0);
        let side = side_towards(body, touch.normal);
        let speed = collide((body, ease), (&mut wall, Ease::FIXED), touch, WALL);
        if speed > hardest.map_or(0.0, |crash| crash.speed) {
            hardest = Some(Crash { speed, at: touch.at, side });
        }
        body.position = moved(body.position, touch.normal, -touch.depth);
    };
    for _ in 0..PASSES {
        let mut free = true;
        for (inward, distance) in walls {
            if let Some(touch) = wall_touch(body, inward, distance) {
                meet(body, &touch);
                // Reste in der Größe von Rundungsfehlern lohnen keinen weiteren Durchgang.
                free &= touch.depth < 1e-4;
            }
        }
        for pillar in layout.pillars() {
            if let Some(touch) = car_touches_round(body, pillar.position, pillar.radius) {
                meet(body, &touch);
                free &= touch.depth < 1e-4;
            }
        }
        for barrier in barriers_near(layout, (body.position, body.height), length) {
            if let Some(touch) = car_touches_line(body, (barrier.from, barrier.to), BARRIER_RADIUS)
            {
                meet(body, &touch);
                free &= touch.depth < 1e-4;
            }
        }
        if free {
            break;
        }
    }
    hardest
}

/// Hält etwas Rundes im Rand, vor Pfeilern und Leitplanken und lässt es abprallen. Liefert das Tempo
/// des Aufpralls, sonst 0.
pub(crate) fn confine_round(body: &mut Body, radius: f32, layout: Layout) -> f32 {
    let Body { position, velocity, height, .. } = body;
    let mut hardest = 0.0_f32;
    let mut meet = |position: &mut Position, inward: Vector, depth: f32| {
        *position = moved(*position, inward, depth);
        let into = -dot(*velocity, inward);
        if into > 0.0 {
            hardest = hardest.max(into);
            let back = if into > SOFT { into * (1.0 + WALL.bounce) } else { into };
            *velocity = (velocity.0 + inward.0 * back, velocity.1 + inward.1 * back);
        }
    };
    for barrier in barriers_near(layout, (*position, *height), radius) {
        let on = barrier.nearest(*position);
        if let Some(touch) = rounds_touch((*position, radius), (on, BARRIER_RADIUS)) {
            meet(position, (-touch.normal.0, -touch.normal.1), touch.depth);
        }
    }
    for pillar in layout.pillars() {
        if let Some(touch) = rounds_touch((*position, radius), (pillar.position, pillar.radius)) {
            meet(position, (-touch.normal.0, -touch.normal.1), touch.depth);
        }
    }
    for (inward, distance) in walls(layout) {
        let depth = distance + radius - dot((position.x, position.y), inward);
        if depth > 0.0 {
            meet(position, inward, depth);
        }
    }
    hardest
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    use lancenter_realtime::Rng;

    use super::*;

    const STEEL: Surface = Surface { bounce: 0.3, friction: 0.3 };

    fn car(x: f32, y: f32, heading: f32) -> Body {
        Body::resting(Position { x, y }, heading)
    }

    fn moving(body: Body, velocity: Vector) -> Body {
        Body { velocity, ..body }
    }

    /// Beliebige Zahl von 0 bis 1.
    fn fraction(rng: &mut Rng) -> f32 {
        rng.draw() as f32 / u32::MAX as f32
    }

    #[test]
    fn rectangles_touch_only_when_they_overlap() {
        let a = car(10.0, 10.0, 0.0);
        assert_eq!(cars_touch(&a, &car(10.0 + CAR_LENGTH + 0.01, 10.0, 0.0)), None);
        assert_eq!(cars_touch(&a, &car(10.0, 10.0 + CAR_WIDTH + 0.01, 0.0)), None);
        // Die Umkreise schneiden sich, die Rechtecke nicht.
        assert_eq!(cars_touch(&a, &car(11.75, 11.15, FRAC_PI_4)), None);

        let ram = cars_touch(&a, &car(11.4, 10.0, FRAC_PI_2)).unwrap();
        assert!((ram.normal.0 - 1.0).abs() < 1e-5 && ram.normal.1.abs() < 1e-5, "{ram:?}");
        assert!((ram.depth - 0.05).abs() < 1e-3, "{ram:?}");
        assert!((ram.at.y - 10.0).abs() < 1e-3 && (ram.at.x - 10.95).abs() < 0.06, "{ram:?}");
    }

    #[test]
    fn separating_ends_every_overlap() {
        let mut rng = Rng::new(3);
        let mut touched = 0;
        for _ in 0..5000 {
            let mut any = |size: f32| fraction(&mut rng) * size;
            let mut a = car(10.0 + any(2.0), 10.0 + any(2.0), any(6.0));
            let mut b = car(10.0 + any(2.0), 10.0 + any(2.0), any(6.0));
            let Some(touch) = cars_touch(&a, &b) else { continue };
            touched += 1;
            assert!((touch.normal.0.hypot(touch.normal.1) - 1.0).abs() < 1e-3);
            let light = Ease::car(0.75, CarClass::Medium);
            separate(
                (&mut a.position, light),
                (&mut b.position, Ease::car(1.45, CarClass::Medium)),
                &touch,
            );
            let rest = cars_touch(&a, &b).map_or(0.0, |touch| touch.depth);
            assert!(rest < SLOP * 2.0, "{touch:?} {rest}");
        }
        assert!(touched > 1000);
    }

    #[test]
    fn impulses_keep_momentum_and_push_the_lighter_one_harder() {
        let mut heavy = moving(car(10.0, 10.0, 0.0), (10.0, 0.0));
        let mut light = car(11.4, 10.3, FRAC_PI_2);
        let touch = cars_touch(&heavy, &light).unwrap();
        let (a, b) = (Ease::car(1.45, CarClass::Medium), Ease::car(0.75, CarClass::Medium));
        let closing = collide((&mut heavy, a), (&mut light, b), &touch, STEEL);
        assert!((closing - 10.0).abs() < 1e-3);
        let momentum = heavy.velocity.0 * 1.45 + light.velocity.0 * 0.75;
        assert!((momentum - 14.5).abs() < 1e-2, "{momentum}");
        assert!(light.velocity.0 > 7.0 && heavy.velocity.0 > 5.0, "{heavy:?} {light:?}");
        assert!(light.spin.abs() > 0.5, "außermittig getroffen dreht es sich");
        // Danach trennen sie sich; ein zweiter Stoß ändert nichts mehr.
        let before = (heavy, light);
        assert!(collide((&mut heavy, a), (&mut light, b), &touch, STEEL) <= 0.0);
        assert_eq!((heavy, light), before);
    }

    #[test]
    fn sides_are_told_apart() {
        let body = car(10.0, 10.0, 0.0);
        let towards = |angle: f32| side_towards(&body, (angle.cos(), angle.sin()));
        assert_eq!(towards(0.0), Side::Front);
        assert_eq!(towards(FRAC_PI_4), Side::Front, "mit der Ecke gerammt");
        assert_eq!(towards(FRAC_PI_2), Side::Right);
        assert_eq!(towards(-FRAC_PI_2), Side::Left);
        assert_eq!(towards(PI), Side::Back);
    }

    #[test]
    fn round_things_touch_edges_corners_and_never_stay_inside() {
        let body = car(10.0, 10.0, 0.0);
        let radius = 0.5;
        let place = |x, y| Position { x, y };
        let front = car_touches_round(&body, place(11.35, 10.0), radius).unwrap();
        assert!((front.normal.0 - 1.0).abs() < 1e-5 && (front.depth - 0.1).abs() < 1e-3);
        assert_eq!(car_touches_round(&body, place(11.35, 10.9), radius), None, "neben der Ecke");
        // Auch von ganz innen führt der Weg hinaus.
        for (x, y) in [(10.0, 10.0), (10.9, 10.1), (9.8, 9.6)] {
            let inside = car_touches_round(&body, place(x, y), radius).unwrap();
            let out = moved(place(x, y), inside.normal, inside.depth + 1e-3);
            assert_eq!(car_touches_round(&body, out, radius), None, "{x} {y}");
        }
    }

    #[test]
    fn wild_bodies_end_up_inside_and_clear_of_pillars() {
        let mut rng = Rng::new(9);
        for round in 0..3000 {
            let mut any = |size: f32| fraction(&mut rng) * size;
            let position = Position { x: any(32.0), y: any(20.0) };
            let velocity = (any(40.0) - 20.0, any(40.0) - 20.0);
            let mut body = moving(car(position.x, position.y, any(6.3)), velocity);
            for layout in Layout::ARENAS {
                confine(&mut body, Ease::car(1.0, CarClass::Medium), layout);
                confine(&mut body, Ease::car(1.0, CarClass::Medium), layout);
                for corner in corners(&body) {
                    assert!(clearance(layout, corner) > -0.01, "{round}: {body:?}");
                }
                for pillar in layout.pillars() {
                    let touch = car_touches_round(&body, pillar.position, pillar.radius);
                    assert!(touch.is_none_or(|touch| touch.depth < 0.01), "{round}: {touch:?}");
                }
            }
        }
    }

    #[test]
    fn round_things_bounce_off_the_edge() {
        let mut body = moving(car(0.4, 10.0, 0.0), (-8.0, 1.0));
        let speed = confine_round(&mut body, 0.5, Layout::Pit);
        assert!((speed - 8.0).abs() < 1e-5 && body.velocity.0 > 1.0, "{body:?}");
        assert!((body.position.x - 0.5).abs() < 1e-5);
        assert!(confine_round(&mut body, 0.5, Layout::Pit) < 1e-6);
    }
}
