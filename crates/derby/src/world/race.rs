//! Rennen: Tore zählen, Autos zurück auf die Strecke setzen, Wracks wegräumen, Zieleinlauf.

use super::{Player, TICK_RATE, World};
use crate::{
    Body, CHASERS_TICKS, Dents, FULL_HEALTH, MAX_PROPS, Phase, PropKind, Track, WATER_LEVEL,
    contact::{car_touches_round, cars_touch},
    world::props::Item,
};

/// So lange liegt ein Wrack auf der Strecke, bevor es verschwindet oder, wenn jemand allein übt,
/// weiterfährt (2 s).
pub(super) const REPAIR_TICKS: u16 = 2 * TICK_RATE as u16;
/// So lange muss die Taste gehalten werden, damit niemand aus Versehen zurückgesetzt wird (0,5 s).
pub(super) const RESET_TICKS: u16 = TICK_RATE as u16 / 2;
/// So lange liegt ein Auto im See, bevor es herausgezogen wird (1,2 s), und so tief muss es dafür
/// eingetaucht sein. Am Ufer kommt es noch von selbst heraus.
const SUNKEN_TICKS: u16 = TICK_RATE as u16 * 6 / 5;
const SUNKEN: f32 = WATER_LEVEL - 0.4;
/// Hindernisse je Strecke: Art, Anzahl der Gruppen und Größe jeder Gruppe.
const GROUPS: [(PropKind, u8, u8); 3] =
    [(PropKind::Tyres, 7, 3), (PropKind::Crate, 4, 2), (PropKind::Barrel, 4, 1)];
/// So weit neben der Fahrbahn stehen sie mindestens und höchstens.
const VERGE: (f32, f32) = (0.7, 2.2);
/// Ab dieser Krümmung (Bogenmaß) ist es eine Kurve, an der Reifen stehen.
const CURVE: f32 = 0.5;
/// Abstand zwischen den Gruppen, damit überall eine Lücke bleibt.
const GROUP_SPACE: f32 = 5.0;
const TRIES: usize = 80;

impl World {
    pub(super) fn track(&self) -> Option<&'static Track> {
        self.layout.track()
    }

    /// Zählt durchfahrene Tore und kümmert sich um Wracks und Zurückgesetzte. Läuft in jedem Abschnitt, damit auch
    /// allein und nach dem Zieleinlauf alles weitergeht.
    pub(super) fn follow_race(&mut self, track: &Track) {
        let racing = matches!(self.phase, Phase::Playing { .. });
        let taken = self.players.values().map(|player| player.car.place).max().unwrap_or(0);
        let mut home = Vec::new();
        for player in self.players.values_mut().filter(|player| player.car.drives()) {
            let now = player.car.body.position;
            let before = std::mem::replace(&mut player.before, now);
            let height = player.car.body.height;
            player.reached = track.reached(player.car.gates, player.reached, &player.car.body);
            let passes =
                |gate: &crate::Gate| gate.is_passed(before, now) && gate.is_level_with(height);
            if !track.next_gate(player.car.gates).is_some_and(passes) {
                continue;
            }
            // Auch nach dem Ziel zählt es weiter, sonst kreisten Bots dort vor der Linie.
            player.car.gates = player.car.gates.saturating_add(1);
            player.reached = None;
            if player.car.place > 0 {
                continue;
            }
            if racing && player.car.gates >= track.goal() {
                // Kommen zwei im selben Schritt an, entscheidet, wer weiter ist.
                let ahead = track.gates.first().map_or(0.0, |gate| gate.depth(now));
                home.push((player.car.id, ahead));
            } else if !racing && track.lap(player.car.gates) > 1 {
                // Allein zählt es endlos, ohne je ans Ziel zu kommen.
                player.car.gates -= track.gates.len() as u8;
            }
        }
        if taken == 0 && !home.is_empty() {
            self.phase = Phase::Playing { ticks_left: CHASERS_TICKS };
        }
        home.sort_by(|a, b| b.1.total_cmp(&a.1));
        for ((id, _), place) in home.into_iter().zip(taken + 1..) {
            if let Some(player) = self.players.get_mut(&id) {
                player.car.place = place;
            }
        }
        self.repair(track);
    }

    /// Ob das Rennen entschieden ist, sonst die verbleibende Zeit.
    pub(super) fn race_on(&self, ticks_left: u16) -> Option<u16> {
        let mut cars = self.players.values().map(|player| &player.car);
        let is_open = cars.any(|car| car.place == 0 && car.drives());
        (is_open && ticks_left > 1).then(|| ticks_left - 1)
    }

    /// Räumt Wracks nach einer Pause weg; nur wer allein übt, fährt danach weiter.
    ///
    /// Er kommt dorthin, wo er zuletzt auf der Fahrbahn war (siehe [`Track::resume`]) und gerade
    /// Platz ist, ebenso wie jeder, der darum bittet oder im See versunken ist. Wer noch durch
    /// kein Tor fuhr, kommt an seinen Startplatz: Auf der Linie zählte das erste Tor nicht mehr,
    /// und davor wäre es ein Vorsprung.
    fn repair(&mut self, track: &Track) {
        let mut due = Vec::new();
        let alone = self.phase == Phase::Free;
        for player in self.players.values_mut() {
            if player.wrecked {
                player.repair = player.repair.saturating_sub(1);
                if player.repair == 0 && !alone {
                    player.car.present = false;
                    continue;
                }
            }
            let asks = player.car.drives() && player.reset == RESET_TICKS;
            let is_sunken = player.car.body.height < SUNKEN;
            player.sunken = if is_sunken { player.sunken.saturating_add(1) } else { 0 };
            let drowns = player.car.drives() && player.sunken >= SUNKEN_TICKS;
            if asks || drowns || player.wrecked && player.repair == 0 {
                due.push((player.car.id, player.car.gates, player.reached, player.car.class));
            }
        }
        for (id, gates, reached, class) in due {
            let Some(gate) = track.resume(gates, reached) else { continue };
            let is_free = |body: &Body| {
                let mut others = self.players.values().filter(|other| other.car.id != id);
                let blocks = |item: &Item| {
                    item.is_level_with(body.height)
                        && car_touches_round(body, item.body.position, item.kind.radius()).is_some()
                };
                !others
                    .any(|other| other.car.present && cars_touch(body, &other.car.body).is_some())
                    && !self.items.iter().any(blocks)
            };
            let places = if gates == 0 {
                vec![self.start(id)]
            } else {
                [0.0, -1.5, 1.5].map(|aside| gate.place(aside)).to_vec()
            };
            let body = places.into_iter().map(|body| body.of(class)).find(is_free);
            // Ist alles belegt, wartet er noch einen Schritt.
            let Some(body) = body else { continue };
            if let Some(player) = self.players.get_mut(&id) {
                if player.wrecked {
                    player.repaired();
                }
                player.put_back(body);
            }
        }
    }

    /// Stellt Hindernisse neben die Fahrbahn: Reifen außen an die Kurven, wo sie auffangen, wer zu
    /// schnell war, der Rest irgendwohin. Auf ihr liegt nur, was jemand dorthin schiebt.
    pub(super) fn set_up_track(&mut self, track: &Track) {
        for (kind, count, size) in GROUPS {
            for _ in 0..count {
                self.set_up_track_group(track, kind, size);
            }
        }
    }

    fn set_up_track_group(&mut self, track: &Track, kind: PropKind, size: u8) {
        let radius = kind.radius();
        for _ in 0..TRIES {
            let share = self.any(1.0);
            let anywhere = self.any(2.0) - 1.0;
            let away = VERGE.0 + self.any(VERGE.1 - VERGE.0);
            let bend = track.bend(share);
            if kind == PropKind::Tyres && bend.abs() < CURVE {
                continue;
            }
            // Außen ist links, wenn es nach rechts geht.
            let outwards = if kind == PropKind::Tyres { -bend } else { anywhere };
            let edge = track.width / 2.0 + radius;
            let aside = (edge + away).copysign(outwards);
            let gap = radius * 2.0 + 0.04;
            let places: Vec<_> =
                (0..size).map(|index| track.beside(share, f32::from(index) * gap, aside)).collect();
            let is_open = places.iter().all(|&at| {
                super::props::is_open(self.layout, at, radius)
                    && track.distance(at) > edge + VERGE.0 / 2.0
                    && self.items.iter().all(|item| item.body.position.distance(at) > GROUP_SPACE)
            });
            if is_open && self.items.len() + places.len() <= MAX_PROPS {
                for at in places {
                    self.items.push(Item::new(self.items.len() as u8, kind, at));
                }
                return;
            }
        }
    }
}

impl Player {
    /// Weiter im selben Auto, ohne Schaden. Was im Rennen zählt, bleibt.
    fn repaired(&mut self) {
        (self.car.health, self.car.dents) = (FULL_HEALTH, Dents::default());
        (self.wrecked, self.blame, self.car.present) = (false, None, true);
    }

    /// Stellt das Auto stehend hierher. Erst wer loslässt, kann erneut darum bitten.
    fn put_back(&mut self, body: Body) {
        (self.car.body, self.before, self.sunken) = (body, body.position, 0);
        if self.reset > 0 {
            self.reset = RESET_TICKS + 1;
        }
    }

    /// Zählt, wie lange die Taste zum Zurücksetzen schon gehalten wird.
    pub(super) fn hold_reset(&mut self, held: bool) {
        self.reset = if held { self.reset.max((self.reset + 1).min(RESET_TICKS)) } else { 0 };
    }
}
