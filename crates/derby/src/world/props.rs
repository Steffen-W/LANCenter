//! Bewegliche Hindernisse: Aufstellung, Rollen, Zerbrechen und Explosionen.

use std::f32::consts::TAU;

use lancenter_realtime::Rng;

use super::{
    BODYWORK, Player, World,
    damage::{BLAME_TICKS, Echo, HARD_CRASH, NUDGE, strength},
    ruin,
};
use crate::{
    ARENA_HEIGHT, ARENA_WIDTH, BARRIER_RADIUS, Body, EventKind, Layout, MAX_PLAYERS, MAX_PROPS,
    PlayerId, Position, Prop, PropKind, Spot, TICK_SECONDS, WATER_LEVEL,
    body::GRAVITY,
    contact::{
        Ease, between, clearance, collide, confine_round, level, moved, nearest_point,
        rounds_touch, separate, shove, side_towards,
    },
};

/// Freier Platz um jede Startstelle und zwischen Hindernis und Rand oder Pfeiler. Durch die
/// Lücke passt ein Auto.
const START_SPACE: f32 = 2.6;
const EDGE_SPACE: f32 = 1.3;
/// Abstand zu Häusern und Zerstörbarem.
const SITE_SPACE: f32 = 0.7;
/// So weit stehen Fässer von der Mitte weg: Dort treffen sich nach dem Start alle auf einmal.
const CENTER_SPACE: f32 = 5.0;
/// So oft wird ein neuer Ort für eine Gruppe gesucht, bevor sie entfällt.
const TRIES: usize = 150;

/// Aufpralltempo, bei dem Kisten zerbrechen und Fässer hochgehen.
const BREAKING: f32 = 3.0;
const BURSTING: f32 = 5.5;
/// Ab diesem Tempo ist ein Reifenstapel zu hören.
const AUDIBLE: f32 = 3.5;
const CRATE_NITRO: f32 = 5.0;

/// Explosion: voll bis zum ersten, wirkungslos ab dem zweiten Abstand.
const BLAST_CORE: f32 = 0.8;
const BLAST_RADIUS: f32 = 3.0;
const BLAST_DAMAGE: f32 = 26.0;
/// Anteil, den jede weitere Explosion kurz nach der ersten noch kostet (1 s). Sonst wäre eine
/// Kette ein Totalschaden für alle in der Nähe und entschiede die Runde.
const REPEATED_BLAST: f32 = 0.25;
const SINGED_TICKS: u8 = 60;
const BLAST_PUSH: f32 = 8.0;
/// Wucht, mit der sie Autos hochwirft, siehe [`Body::upset`], und wie weit nach oben sie reicht.
const BLAST_UPSET: f32 = 9.0;
const BLAST_HEIGHT: f32 = 1.5;
/// Hindernisse sind leicht und fliegen trotzdem nicht weiter als Autos.
const BLAST_THROW: f32 = 7.0;
/// Schritte, bis ein getroffenes Fass der Kette folgt. So läuft sie sichtbar weiter.
const CHAIN_TICKS: u8 = 6;
const CHAIN_SPREAD: u32 = 6;
/// Wer so kurz vorher gerammt wurde, ist nicht selbst in das Fass gefahren (0,75 s).
const SHOVED_TICKS: u16 = 45;

/// Hindernis mit allem, was Mitspieler nicht wissen müssen.
#[derive(Debug, Clone, Copy)]
pub(super) struct Item {
    pub id: u8,
    pub kind: PropKind,
    pub body: Body,
    /// Zerbrochen, platt oder dabei hochzugehen; stößt mit nichts mehr zusammen.
    pub spent: bool,
    /// Schritte bis zur Explosion.
    fuse: Option<u8>,
    /// Wer es zuletzt angestoßen hat.
    pub by: Option<PlayerId>,
}

impl Item {
    pub(super) fn new(id: u8, kind: PropKind, position: Position) -> Self {
        let body = Body::resting(position, 0.0);
        Self { id, kind, body, spent: false, fuse: None, by: None }
    }

    pub(super) fn prop(&self) -> Prop {
        Prop::new(self.id, self.kind, Spot::new(self.body.position), self.body.height)
    }

    pub(super) fn ease(&self) -> Ease {
        Ease::round(match self.kind {
            PropKind::Tyres => 0.4,
            PropKind::Crate => 0.25,
            PropKind::Barrel => 0.2,
        })
    }

    /// Ob es und ein Auto oder anderes Hindernis in dieser Höhe sich treffen können.
    pub(super) fn is_level_with(&self, height: f32) -> bool {
        level(self.body.height, height)
    }

    /// Wie schnell es zur Ruhe kommt, in Kacheln pro Sekunde².
    fn friction(&self) -> f32 {
        match self.kind {
            PropKind::Tyres => 9.0,
            PropKind::Crate => 8.0,
            PropKind::Barrel => 2.0,
        }
    }

    pub(super) fn is_ruined_by(&self, speed: f32) -> bool {
        match self.kind {
            PropKind::Tyres => false,
            PropKind::Crate => speed > BREAKING,
            PropKind::Barrel => speed > BURSTING,
        }
    }
}

/// Ein Auto ist auf ein Hindernis getroffen.
#[derive(Debug)]
pub(super) struct Knock {
    pub car: PlayerId,
    pub item: u8,
    pub speed: f32,
    pub at: Position,
}

/// Gruppen je Aufbau: Art, Anzahl der Gruppen und Größe jeder Gruppe.
fn groups(layout: Layout) -> [(PropKind, u8, u8); 3] {
    use PropKind::{Barrel, Crate, Tyres};
    match layout {
        // Auf der offenen Fläche teilen Reifen das Feld auf.
        Layout::Pit => [(Tyres, 4, 4), (Crate, 3, 3), (Barrel, 4, 2)],
        Layout::Pillars => [(Barrel, 4, 2), (Crate, 4, 4), (Tyres, 3, 3)],
        // Dort steht schon viel.
        Layout::Station | Layout::Market => [(Tyres, 4, 2), (Barrel, 4, 1), (Crate, 4, 2)],
        // Strecken stellt `set_up_track` auf.
        _ => [(Crate, 5, 3), (Barrel, 6, 1), (Tyres, 5, 2)],
    }
}

/// Ob an dieser Stelle nie ein Auto startet, der Boden eben und nichts Festes zu nah ist.
pub(super) fn is_open(layout: Layout, at: Position, radius: f32) -> bool {
    let barriers = layout.track().map_or(&[][..], |track| &track.barriers);
    let highest = layout.floor(at, f32::MAX).height;
    let is_built = layout.site().is_some_and(|site| !site.is_clear(at, radius + SITE_SPACE));
    clearance(layout, at) > radius + EDGE_SPACE
        && highest.abs() < 1e-3
        && !is_built
        && !layout.ramps().iter().any(|ramp| ramp.needs(at))
        && (0..MAX_PLAYERS)
            .all(|slot| layout.start(slot).position.distance(at) > START_SPACE + radius)
        && layout
            .pillars()
            .iter()
            .all(|pillar| pillar.position.distance(at) > pillar.radius + radius + EDGE_SPACE)
        && barriers.iter().all(|barrier| barrier.nearest(at).distance(at) > BARRIER_RADIUS + radius)
}

/// Reifen, Kisten und Fässer schwimmen, statt auf den Grund zu sinken.
fn floats(ground: f32) -> f32 {
    ground.max(WATER_LEVEL - 0.25)
}

/// Lässt ein Hindernis fallen oder hält es auf dem Boden.
fn fall(body: &mut Body, layout: Layout) {
    let ground = floats(layout.floor(body.position, body.height).height);
    let climb = body.climb - GRAVITY * TICK_SECONDS;
    let height = body.height + climb * TICK_SECONDS;
    (body.height, body.climb) = if height > ground { (height, climb) } else { (ground, 0.0) };
}

/// Eine Explosion; `power` 1 hat ein Fass.
#[derive(Debug, Clone, Copy)]
pub(super) struct Blast {
    pub center: Position,
    pub height: f32,
    pub power: f32,
    /// Wer sie ausgelöst hat.
    pub by: Option<PlayerId>,
}

impl Blast {
    /// Richtung und Wucht an einer Stelle; im Zentrum selbst irgendwohin.
    pub(super) fn at(&self, at: Position) -> ((f32, f32), f32) {
        let (offset, distance) = (between(self.center, at), self.center.distance(at));
        let (core, radius) = (BLAST_CORE * self.power, BLAST_RADIUS * self.power);
        let force = ((radius - distance) / (radius - core)).clamp(0.0, 1.0);
        let direction =
            if distance > 1e-3 { (offset.0 / distance, offset.1 / distance) } else { (1.0, 0.0) };
        (direction, force)
    }
}

impl Player {
    /// Wer schuld ist, wenn dieser hier etwas trifft: Wer eben erst hineingestoßen wurde, kann
    /// nichts dafür.
    pub(super) fn culprit(&self) -> PlayerId {
        let shoved = self.blame.filter(|&(_, ticks)| ticks + SHOVED_TICKS > BLAME_TICKS);
        shoved.map_or(self.car.id, |(by, _)| by)
    }
}

/// Schritte, bis Getroffenes einer Kette folgt.
pub(super) fn chain_delay(rng: &mut Rng) -> u8 {
    CHAIN_TICKS + (rng.draw() % CHAIN_SPREAD) as u8
}

impl World {
    /// Stellt alle Hindernisse in einer Arena auf.
    pub(super) fn set_up_items(&mut self) {
        for (kind, count, size) in groups(self.layout) {
            for _ in 0..count {
                self.set_up_group(kind, size);
            }
        }
    }

    /// Zufällige Zahl von 0 bis `size`.
    pub(super) fn any(&mut self, size: f32) -> f32 {
        self.rng.draw() as f32 / u32::MAX as f32 * size
    }

    fn set_up_group(&mut self, kind: PropKind, size: u8) {
        let radius = kind.radius();
        let center = Position { x: f32::from(ARENA_WIDTH) / 2.0, y: f32::from(ARENA_HEIGHT) / 2.0 };
        let mut start = None;
        for _ in 0..TRIES {
            let x = self.any(f32::from(ARENA_WIDTH));
            let at = Position { x, y: self.any(f32::from(ARENA_HEIGHT)) };
            // Etwas Abstand zu anderen Gruppen, sonst entstünden Mauern.
            let apart = self.items.iter().all(|item| item.body.position.distance(at) > 2.5);
            let calm = kind != PropKind::Barrel || at.distance(center) > CENTER_SPACE;
            if apart && calm && is_open(self.layout, at, radius) {
                start = Some(at);
                break;
            }
        }
        let Some(start) = start else { return };
        let (dy, dx) = self.any(TAU).sin_cos();
        let gap = radius * 2.0 + 0.04;
        for index in 0..size {
            // Reifen stehen in einer Reihe, alles andere zu zweit nebeneinander.
            let (along, across) = match kind {
                PropKind::Tyres => (index, 0),
                PropKind::Crate | PropKind::Barrel => (index / 2, index % 2),
            };
            let (along, across) = (f32::from(along) * gap, f32::from(across) * gap);
            let at = moved(start, (dx * along - dy * across, dy * along + dx * across), 1.0);
            let free = self
                .items
                .iter()
                .all(|item| item.body.position.distance(at) > item.kind.radius() + radius);
            if free && is_open(self.layout, at, radius) && self.items.len() < MAX_PROPS {
                self.items.push(Item::new(self.items.len() as u8, kind, at));
            }
        }
    }

    /// Bewegt die Hindernisse; Reibung bringt sie zur Ruhe.
    pub(super) fn roll_items(&mut self) {
        let layout = self.layout;
        let mut thrown = Vec::new();
        for item in &mut self.items {
            let speed = item.body.speed();
            let ground = floats(layout.floor(item.body.position, item.body.height).height);
            let flies = item.body.height > ground;
            if speed == 0.0 && !flies {
                continue;
            }
            let friction = if flies { 0.0 } else { item.friction() };
            let kept = (speed - friction * TICK_SECONDS).max(0.0) / speed.max(f32::MIN_POSITIVE);
            item.body.velocity = (item.body.velocity.0 * kept, item.body.velocity.1 * kept);
            item.body = item.body.coasting(1.0);
            let impact = confine_round(&mut item.body, item.kind.radius(), layout);
            let (broken, thud) = ruin::hurl(item, layout, &mut self.ruins);
            thrown.extend(broken.map(|number| (number, item.by)));
            fall(&mut item.body, layout);
            if item.is_ruined_by(impact.max(thud)) {
                item.spent = true;
            }
        }
        for (number, by) in thrown {
            self.light(number, 0, by);
        }
    }

    /// Ein Durchgang aller Berührungen der Hindernisse untereinander und mit dem Rand.
    pub(super) fn collide_items(&mut self) {
        for index in 1..self.items.len() {
            let (before, others) = self.items.split_at_mut(index);
            let Some(a) = before.last_mut().filter(|item| !item.spent) else { continue };
            for b in others.iter_mut().filter(|item| !item.spent) {
                if !a.is_level_with(b.body.height) {
                    continue;
                }
                let (place_a, place_b) = (a.body.position, b.body.position);
                let round_b = (place_b, b.kind.radius());
                let Some(touch) = rounds_touch((place_a, a.kind.radius()), round_b) else {
                    continue;
                };
                let (ease_a, ease_b) = (a.ease(), b.ease());
                let speed = collide((&mut a.body, ease_a), (&mut b.body, ease_b), &touch, BODYWORK);
                let (Body { position: at_a, .. }, Body { position: at_b, .. }) =
                    (&mut a.body, &mut b.body);
                separate((at_a, ease_a), (at_b, ease_b), &touch);
                // Wer das eine anstößt, ist auch schuld am anderen.
                if speed > 0.0 {
                    let by = a.by.or(b.by);
                    (a.by, b.by) = (a.by.or(by), b.by.or(by));
                }
                a.spent |= a.is_ruined_by(speed);
                b.spent |= b.is_ruined_by(speed);
                if a.spent {
                    break;
                }
            }
        }
        for item in &mut self.items {
            confine_round(&mut item.body, item.kind.radius(), self.layout);
        }
    }

    /// Wertet den Stoß eines Autos gegen ein Hindernis.
    pub(super) fn bowl(&mut self, knock: &Knock) {
        let Some(player) = self.players.get_mut(&knock.car) else { return };
        let Some(item) = self.items.iter_mut().find(|item| item.id == knock.item) else { return };
        item.by = Some(player.culprit());
        let is_loud = knock.speed > AUDIBLE && !player.echo.covers(knock.speed);
        if item.kind == PropKind::Crate && item.spent {
            player.fuel(CRATE_NITRO);
        } else if item.kind == PropKind::Tyres && is_loud {
            // Reifen federn ab; vor der Wand dahinter schützen sie nicht.
            player.echo = Echo::of_crash(knock.speed.min(HARD_CRASH - NUDGE));
            let strength = strength(knock.speed / 2.0);
            self.log.push(EventKind::Bump { at: Spot::new(knock.at), strength });
        }
    }

    /// Räumt Zerbrochenes ab und lässt Fässer hochgehen, die an der Reihe sind.
    pub(super) fn burn_fuses(&mut self) {
        let mut due = Vec::new();
        self.items.retain_mut(|item| {
            let burnt = item.fuse == Some(0);
            item.fuse = item.fuse.map(|ticks| ticks.saturating_sub(1));
            let gone = item.spent || burnt;
            if gone {
                due.push(*item);
            }
            !gone
        });
        for item in due {
            let at = Spot::new(item.body.position);
            match item.kind {
                PropKind::Barrel => self.explode(&Blast {
                    center: item.body.position,
                    height: item.body.height,
                    power: 1.0,
                    by: item.by,
                }),
                PropKind::Crate => self.log.push(EventKind::Broken { at }),
                PropKind::Tyres => {}
            }
        }
    }

    /// Eine Explosion schleudert alles fort, zerbricht Kisten und zündet weitere Fässer. Der
    /// Schaden an anderen gehört dem, der sie ausgelöst hat.
    pub(super) fn explode(&mut self, blast: &Blast) {
        let near = |body: &Body| (body.height - blast.height).abs() < BLAST_HEIGHT;
        self.log.push(EventKind::Explosion { at: Spot::new(blast.center) });
        let mut burnt = Vec::new();
        for player in self.players.values_mut() {
            if !(player.car.present && near(&player.car.body)) {
                continue;
            }
            let ease = player.ease();
            let body = &mut player.car.body;
            let at = nearest_point(body, blast.center);
            let ((x, y), force) = blast.at(at);
            if force > 0.0 {
                let side = side_towards(body, (-x, -y));
                shove(body, ease, at, (x * BLAST_PUSH * force, y * BLAST_PUSH * force));
                body.upset((x, y), BLAST_UPSET * force * ease.lightness());
                *body = body.limited();
                let share = if player.singed > 0 { REPEATED_BLAST } else { 1.0 };
                player.singed = SINGED_TICKS;
                burnt.push((player.car.id, side, BLAST_DAMAGE * blast.power * force * share));
            }
        }
        for item in &mut self.items {
            let ((x, y), force) = blast.at(item.body.position);
            if force <= 0.0 || !near(&item.body) {
                continue;
            }
            item.body.velocity.0 += x * BLAST_THROW * force;
            item.body.velocity.1 += y * BLAST_THROW * force;
            item.by = blast.by;
            match item.kind {
                PropKind::Crate => item.spent = true,
                PropKind::Barrel => {
                    let delay = chain_delay(&mut self.rng);
                    item.fuse = Some(item.fuse.map_or(delay, |fuse| fuse.min(delay)));
                }
                PropKind::Tyres => {}
            }
        }
        self.shatter(blast);
        for &(id, side, cost) in &burnt {
            self.hurt(id, side, cost, blast.by);
        }
        for (id, ..) in burnt {
            self.bury(id);
        }
    }

    /// Vergisst, dass jemand Hindernisse angestoßen hat.
    pub(super) fn disown_items(&mut self, id: PlayerId) {
        for item in &mut self.items {
            item.by = item.by.filter(|&by| by != id);
        }
        for wick in &mut self.wicks {
            wick.by = wick.by.filter(|&by| by != id);
        }
    }
}
