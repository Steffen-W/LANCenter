//! Was ein Aufprall kostet und wem er etwas bringt.

use super::{TICK_RATE, World};
use crate::{
    Body, EventKind, FULL_PATIENCE, Phase, PlayerId, Position, Side, Spot, WRECK_POINTS,
    contact::{Crash, Touch, Vector, side_towards},
};

/// Langsamer ist es Schieben und kostet nichts (Kacheln pro Sekunde).
pub(super) const NUDGE: f32 = 3.0;
/// Schaden je Kachel pro Sekunde darüber, bei gleich schweren Autos und voll in die Seite.
const DAMAGE_PER_SPEED: f32 = 3.3;
/// Mehr kostet auch der schlimmste Treffer nicht.
const MAX_DAMAGE: f32 = 40.0;
/// So lange nach einem Treffer zählt derselbe Gegner nicht noch einmal (0,35 s).
const PAIR_TICKS: u8 = 21;

/// Ab diesem Aufpralltempo hebt es Getroffene von den Rädern; wen es von der Seite erwischt, der
/// kann sich überschlagen.
const UPSETTING: f32 = 9.0;

/// Erst ab diesem Tempo leidet ein Auto an Rand, Pfeilern und Wracks.
pub(super) const HARD_CRASH: f32 = 7.0;
const CRASH_DAMAGE: f32 = 0.9;
const CRASH_TICKS: u8 = 20;

/// Sperre nach einem Stoß, damit Reiben und Nachfedern nicht mehrmals zählen. Einen deutlich
/// härteren Stoß hält sie nicht auf, sonst schützte ein Schubser vor dem Treffer danach.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Echo {
    ticks: u8,
    speed: f32,
}

impl Echo {
    /// Nach einem Aufprall auf etwas Festes.
    pub(super) fn of_crash(speed: f32) -> Self {
        Self { ticks: CRASH_TICKS, speed }
    }

    pub(super) fn covers(self, speed: f32) -> bool {
        self.ticks > 0 && speed < self.speed + NUDGE
    }

    pub(super) fn fade(&mut self) {
        self.ticks = self.ticks.saturating_sub(1);
    }

    pub(super) fn is_over(self) -> bool {
        self.ticks == 0
    }
}

/// Wer weniger zum Aufprall beiträgt, wurde gerammt und bekommt dafür nichts.
const OWN_SHARE: f32 = 0.3;
/// So lange bekommt der letzte Verursacher den Abschuss, etwa wenn sein Opfer danach in ein
/// Fass schlittert (3 s).
pub(super) const BLAME_TICKS: u16 = 3 * TICK_RATE as u16;

/// Nitro je Prozent Schaden an anderen und für einen Abschuss.
const NITRO_PER_DAMAGE: f32 = 0.8;
const WRECK_NITRO: f32 = 30.0;

/// Verbeulung je Prozent Schaden: Nach zwei guten Treffern ist eine Seite hinüber.
const DENT_PER_DAMAGE: u8 = 5;

/// Anteil des Schadens, den eine getroffene Seite abbekommt.
fn taken(side: Side) -> f32 {
    match side {
        Side::Front => 0.18,
        Side::Back => 0.85,
        Side::Left | Side::Right => 1.0,
    }
}

/// Anteil des Schadens, den eine Seite austeilt.
fn dealt(side: Side) -> f32 {
    match side {
        Side::Front => 1.0,
        Side::Back => 0.75,
        Side::Left | Side::Right => 0.6,
    }
}

/// Stärke eines Remplers fürs Ohr.
pub(super) fn strength(speed: f32) -> u8 {
    (speed * 16.0) as u8
}

/// Ein Beteiligter eines Zusammenstoßes.
#[derive(Debug, Clone, Copy)]
struct Party {
    id: PlayerId,
    side: Side,
    /// Tempo auf den anderen zu.
    approach: f32,
}

/// Zwei Autos sind aufeinander getroffen.
#[derive(Debug)]
pub(super) struct Hit {
    a: Party,
    b: Party,
    at: Position,
    /// Von A nach B, Länge 1.
    normal: Vector,
}

impl Hit {
    /// Je Auto Platz, Körper vor dem Stoß und Tempo auf den anderen zu.
    pub(super) fn new(a: (PlayerId, &Body, f32), b: (PlayerId, &Body, f32), touch: &Touch) -> Self {
        let (x, y) = touch.normal;
        Self {
            a: Party { id: a.0, side: side_towards(a.1, (x, y)), approach: a.2 },
            b: Party { id: b.0, side: side_towards(b.1, (-x, -y)), approach: b.2 },
            at: touch.at,
            normal: touch.normal,
        }
    }
}

impl World {
    /// Wertet einen Zusammenstoß zweier Autos. Beide können sich zugleich schaden.
    pub(super) fn strike(&mut self, hit: &Hit) {
        let speed = hit.a.approach + hit.b.approach;
        let pair = (hit.a.id, hit.b.id);
        if speed < NUDGE || self.settled.get(&pair).is_some_and(|echo| echo.covers(speed)) {
            return;
        }
        self.settled.insert(pair, Echo { ticks: PAIR_TICKS, speed });
        let car = |id| self.players.get(&id).map(|player| (player.mass(), player.car.drives()));
        let (Some((mass_a, drives_a)), Some((mass_b, drives_b))) = (car(hit.a.id), car(hit.b.id))
        else {
            return;
        };
        if !(drives_a && drives_b) {
            // Ein Wrack ist ein Hindernis wie jedes andere.
            for party in [hit.a, hit.b] {
                self.crash(party.id, &Crash { speed, at: hit.at, side: party.side });
            }
            return;
        }
        let base = ((speed - NUDGE) * DAMAGE_PER_SPEED).min(MAX_DAMAGE);
        let cost = |victim: Party, other: Party, own: f32, foreign: f32| {
            base * taken(victim.side) * dealt(other.side) * (2.0 * foreign / (own + foreign)).sqrt()
        };
        let (x, y) = hit.normal;
        let blows = [
            (hit.a, hit.b, cost(hit.a, hit.b, mass_a, mass_b), ((-x, -y), mass_b / mass_a)),
            (hit.b, hit.a, cost(hit.b, hit.a, mass_b, mass_a), ((x, y), mass_a / mass_b)),
        ];
        let mut noticed = false;
        for (victim, other, cost, (towards, weight)) in blows {
            let force = (speed - UPSETTING).max(0.0) * weight.sqrt();
            if let Some(player) = self.players.get_mut(&victim.id)
                && victim.side != Side::Front
            {
                player.car.body.upset(towards, force);
            }
            let by = (other.approach >= OWN_SHARE * speed).then_some(other.id);
            let damage = self.hurt(victim.id, victim.side, cost, by);
            if let Some(by) = by.filter(|_| damage > 0) {
                let at = Spot::new(hit.at);
                self.log.push(EventKind::Hit {
                    by,
                    victim: victim.id,
                    side: victim.side,
                    damage,
                    at,
                });
                noticed = true;
            }
        }
        if !noticed {
            self.log.push(EventKind::Bump { at: Spot::new(hit.at), strength: strength(speed) });
        }
        self.bury(hit.a.id);
        self.bury(hit.b.id);
    }

    /// Wertet einen Aufprall auf Rand, Pfeiler oder Wrack.
    pub(super) fn crash(&mut self, id: PlayerId, crash: &Crash) {
        let Some(player) = self.players.get_mut(&id).filter(|player| player.car.drives()) else {
            return;
        };
        if crash.speed < NUDGE || player.echo.covers(crash.speed) {
            return;
        }
        player.echo = Echo::of_crash(crash.speed);
        let kind = EventKind::Bump { at: Spot::new(crash.at), strength: strength(crash.speed) };
        self.log.push(kind);
        let cost = (crash.speed - HARD_CRASH).max(0.0) * CRASH_DAMAGE;
        self.hurt(id, crash.side, cost, None);
        self.bury(id);
    }

    /// Zieht einem Auto Zustand ab und schreibt ihn dem Verursacher gut. Liefert den Schaden
    /// nach Abzug der Panzerung. Ob das Auto hinüber ist, prüft danach [`Self::bury`].
    pub(super) fn hurt(
        &mut self,
        victim: PlayerId,
        side: Side,
        cost: f32,
        by: Option<PlayerId>,
    ) -> u8 {
        let by = by.filter(|&by| by != victim);
        let Some(player) = self.players.get_mut(&victim).filter(|player| player.car.drives())
        else {
            return 0;
        };
        let damage = (cost / player.car.class.tuning().armor).round() as u8;
        let damage = damage.min(player.car.health);
        if damage == 0 {
            return 0;
        }
        player.car.health -= damage;
        let dent = player.car.dents.on_mut(side);
        *dent = dent.saturating_add(damage.saturating_mul(DENT_PER_DAMAGE));
        if let Some(by) = by {
            player.blame = Some((by, BLAME_TICKS));
            self.reward(by, u16::from(damage), f32::from(damage) * NITRO_PER_DAMAGE);
        }
        damage
    }

    /// Macht aus einem Auto ohne Zustand ein Wrack. Der Abschuss gehört dem, der es zuletzt
    /// beschädigt hat, auch wenn ihm erst danach ein Fass oder die Wand den Rest gab.
    pub(super) fn bury(&mut self, id: PlayerId) {
        let Some(player) = self.players.get_mut(&id).filter(|player| player.car.present) else {
            return;
        };
        // Wer schon ein Wrack ist, wurde bereits gezählt.
        if player.car.health > 0 || player.wrecked {
            return;
        }
        player.wrecked = true;
        player.car.boosting = false;
        player.repair = super::race::REPAIR_TICKS;
        let by = player.blame.take().map(|(by, _)| by).filter(|by| self.players.contains_key(by));
        self.rest = super::flow::RESTART_TICKS;
        self.log.push(EventKind::Wrecked { victim: id, by });
        if let Some(by) = by {
            self.reward(by, WRECK_POINTS, WRECK_NITRO);
            let counts = self.counts();
            if let Some(player) = self.players.get_mut(&by).filter(|_| counts) {
                player.car.wrecks = player.car.wrecks.saturating_add(1);
            }
        }
    }

    fn counts(&self) -> bool {
        matches!(self.phase, Phase::Playing { .. })
    }

    /// Lohn für einen Treffer. Punkte gibt es nur, solange die Runde läuft.
    fn reward(&mut self, id: PlayerId, points: u16, nitro: f32) {
        let counts = self.counts();
        if let Some(player) = self.players.get_mut(&id) {
            if counts {
                player.car.points = player.car.points.saturating_add(points);
                player.car.patience = FULL_PATIENCE;
            }
            if player.car.drives() {
                player.fuel(nitro);
            }
        }
    }
}
