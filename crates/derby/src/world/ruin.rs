//! Was am Schauplatz zu Bruch geht: Scheiben, Buden, Laternen, Zapfsäulen und Tanks.

use super::{
    Mover, World,
    props::{Blast, Item, chain_delay},
};
use crate::{
    Body, Layout, PlayerId, Ruins,
    contact::{Ease, WALL, approach, between, collide, dot, moved},
};

/// Schwächer erreicht eine Explosion nichts mehr, was fest steht.
const SHATTERING: f32 = 0.15;
/// Kisten und Fässer sind leichter als Autos und müssen entsprechend schneller sein.
const THROWN: f32 = 1.6;
/// Mehr Tempo kostet kein einzelnes Hindernis, auch nicht das leichteste Auto.
const MOST_DRAG: f32 = 0.6;

/// Etwas, das gleich explodiert.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wick {
    fixture: usize,
    ticks: u8,
    pub by: Option<PlayerId>,
}

/// Ein Auto hat etwas umgefahren.
#[derive(Debug)]
pub(super) struct Smash {
    car: PlayerId,
    fixture: usize,
}

/// Lässt ein Auto umfahren, wogegen es schnell genug fährt. Alles andere hält es auf.
pub(super) fn smash(
    mover: &mut Mover,
    layout: Layout,
    ruins: &mut Ruins,
    smashes: &mut Vec<Smash>,
) {
    let Some(site) = layout.site() else { return };
    for (number, fixture) in site.fixtures_near(mover.body.position) {
        if ruins.contains(number) {
            continue;
        }
        let Some(touch) = fixture.touch(&mover.body) else { continue };
        mover.touched = true;
        let limit = if mover.body.class.flattens() { 0.5 } else { fixture.kind.toughness() };
        if approach(&mover.body, &touch) > limit {
            ruins.insert(number);
            let drag = (fixture.kind.drag() * mover.ease.lightness()).min(MOST_DRAG);
            let (x, y) = mover.body.velocity;
            mover.body.velocity = (x * (1.0 - drag), y * (1.0 - drag));
            smashes.push(Smash { car: mover.id, fixture: number });
        } else {
            let mut wall = Body::resting(touch.at, 0.0);
            collide((&mut mover.body, mover.ease), (&mut wall, Ease::FIXED), &touch, WALL);
            mover.body.position = moved(mover.body.position, touch.normal, -touch.depth);
        }
    }
}

/// Lässt ein Hindernis gegen Zerstörbares fliegen. Liefert, was dabei zu Bruch ging, und das Tempo
/// des Aufpralls.
pub(super) fn hurl(item: &mut Item, layout: Layout, ruins: &mut Ruins) -> (Option<usize>, f32) {
    let mut result = (None, 0.0);
    let Some(site) = layout.site() else { return result };
    let body = &mut item.body;
    for (number, fixture) in site.fixtures_near(body.position) {
        let on = fixture.nearest(body.position);
        let (gap, distance) = (between(on, body.position), on.distance(body.position));
        let depth = fixture.kind.radius() + item.kind.radius() - distance;
        if ruins.contains(number) || depth <= 0.0 || body.height > fixture.kind.height() {
            continue;
        }
        let away = if distance > 1e-3 { (gap.0 / distance, gap.1 / distance) } else { (1.0, 0.0) };
        let speed = -dot(body.velocity, away);
        result.1 = speed.max(result.1);
        if speed > THROWN * fixture.kind.toughness() && result.0.is_none() {
            ruins.insert(number);
            body.velocity = (body.velocity.0 * 0.6, body.velocity.1 * 0.6);
            result.0 = Some(number);
        } else {
            body.position = moved(body.position, away, depth);
            let back = speed.max(0.0) * (1.0 + WALL.bounce);
            body.velocity = (body.velocity.0 + away.0 * back, body.velocity.1 + away.1 * back);
        }
    }
    result
}

impl World {
    /// Nitro für den Fahrer und die Lunte an allem, was explodiert.
    pub(super) fn clear_away(&mut self, smash: &Smash) {
        let fixture = self.layout.site().and_then(|site| site.fixtures.get(smash.fixture));
        let Some((fixture, player)) = fixture.zip(self.players.get_mut(&smash.car)) else { return };
        let by = player.culprit();
        if player.car.drives() {
            player.fuel(fixture.kind.reward());
        }
        self.light(smash.fixture, 0, Some(by));
    }

    /// Zündet etwas nach so vielen Schritten, falls es explodieren kann.
    pub(super) fn light(&mut self, number: usize, ticks: u8, by: Option<PlayerId>) {
        let fixture = self.layout.site().and_then(|site| site.fixtures.get(number));
        let burns = fixture.is_some_and(|fixture| fixture.kind.blast().is_some());
        if !burns {
            return;
        }
        // Was schon glimmt und jetzt noch angefahren wird, geht sofort hoch.
        if let Some(wick) = self.wicks.iter_mut().find(|wick| wick.fixture == number) {
            wick.ticks = wick.ticks.min(ticks);
        } else {
            self.wicks.push(Wick { fixture: number, ticks, by });
        }
    }

    /// Lässt hochgehen, was an der Reihe ist.
    pub(super) fn burn_wicks(&mut self) {
        let mut due = Vec::new();
        self.wicks.retain_mut(|wick| {
            let burnt = wick.ticks == 0;
            wick.ticks = wick.ticks.saturating_sub(1);
            if burnt {
                due.push(*wick);
            }
            !burnt
        });
        for Wick { fixture: number, by, .. } in due {
            self.ruins.insert(number);
            let fixture = self.layout.site().and_then(|site| site.fixtures.get(number));
            let Some(fixture) = fixture else { continue };
            let Some(power) = fixture.kind.blast() else { continue };
            self.explode(&Blast { center: fixture.middle(), height: 0.0, power, by });
        }
    }

    /// Zerstört alles in der Nähe einer Explosion; weitere Tanks folgen etwas später.
    pub(super) fn shatter(&mut self, blast: &Blast) {
        let Some(site) = self.layout.site() else { return };
        for (number, fixture) in site.fixtures.iter().enumerate() {
            let (_, force) = blast.at(fixture.nearest(blast.center));
            let is_reached = force > SHATTERING && blast.height < fixture.kind.height();
            if !is_reached || self.ruins.contains(number) {
                continue;
            }
            if fixture.kind.blast().is_some() {
                let delay = chain_delay(&mut self.rng);
                self.light(number, delay, blast.by);
            } else {
                self.ruins.insert(number);
            }
        }
    }
}
