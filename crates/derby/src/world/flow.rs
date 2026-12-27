//! Ablauf der Runden: Start, Ende, Untätigkeit, Kommen und Gehen.

use std::iter;

use super::{Item, Player, TICK_RATE, World};
use crate::{
    Body, COUNTDOWN_TICKS, CarState, EventKind, FULL_PATIENCE, Layout, MAX_PLAYERS, PAUSE_TICKS,
    Phase, PlayerId, ROUND_TICKS, SURVIVOR_POINTS, contact::car_touches_round,
};

/// Pause, bis ein Spieler allein nach einem Totalschaden weiterfährt (2 s).
pub(super) const RESTART_TICKS: u16 = 2 * TICK_RATE as u16;
/// Schritte je Zehntelsekunde Geduld.
const PATIENCE_TICKS: u16 = TICK_RATE as u16 / 10;
/// Schritte je Prozent Zustand, das Untätigkeit kostet, also 5 je Sekunde.
const IDLE_TICKS: u16 = TICK_RATE as u16 / 5;

impl World {
    /// Lässt den Abschnitt weiterlaufen und wechselt ihn.
    pub(super) fn referee(&mut self) {
        match self.phase {
            Phase::Free => {
                // Allein beginnt nach einem Totalschaden alles von vorn, auch die Hindernisse.
                if !self.players.is_empty() && self.driving() == 0 {
                    self.rest = self.rest.saturating_sub(1);
                    if self.rest == 0 {
                        self.start_round();
                    }
                }
            }
            Phase::Countdown { ticks_left } => {
                self.phase = if ticks_left <= 1 {
                    Phase::Playing { ticks_left: ROUND_TICKS }
                } else {
                    Phase::Countdown { ticks_left: ticks_left - 1 }
                };
            }
            Phase::Playing { ticks_left } => {
                self.punish_idleness(ticks_left);
                if self.driving() < 2 {
                    self.reward_survivor();
                    self.finish();
                } else if ticks_left <= 1 {
                    self.finish();
                } else {
                    self.phase = Phase::Playing { ticks_left: ticks_left - 1 };
                }
            }
            Phase::Over { winner, ticks_left } => {
                if ticks_left <= 1 {
                    self.start_round();
                } else {
                    self.phase = Phase::Over { winner, ticks_left: ticks_left - 1 };
                }
            }
        }
    }

    fn driving(&self) -> usize {
        self.players.values().filter(|player| player.car.drives()).count()
    }

    /// Wer zu lange niemanden trifft, verliert Zustand. Daran verdient niemand, auch nicht der
    /// letzte Verursacher.
    fn punish_idleness(&mut self, ticks_left: u16) {
        let mut stalled = Vec::new();
        for player in self.players.values_mut().filter(|player| player.car.drives()) {
            if player.car.patience > 0 {
                if ticks_left.is_multiple_of(PATIENCE_TICKS) {
                    player.car.patience -= 1;
                }
            } else if ticks_left.is_multiple_of(IDLE_TICKS) {
                player.car.health -= 1;
                if player.car.health == 0 {
                    player.blame = None;
                    stalled.push(player.car.id);
                }
            }
        }
        for id in stalled {
            self.bury(id);
        }
    }

    fn reward_survivor(&mut self) {
        if let Some(last) = self.players.values_mut().find(|player| player.car.drives()) {
            last.car.points = last.car.points.saturating_add(SURVIVOR_POINTS);
        }
    }

    /// Beendet die Runde. Es gewinnt, wer allein die meisten Punkte hat.
    fn finish(&mut self) {
        let best = self.players.values().map(|player| player.car.points).max().unwrap_or(0);
        let mut leaders = self.players.values_mut().filter(|player| player.car.points == best);
        let winner = match (leaders.next(), leaders.next()) {
            (Some(winner), None) if best > 0 => {
                winner.car.wins = winner.car.wins.saturating_add(1);
                Some(winner.car.id)
            }
            _ => None,
        };
        self.phase = Phase::Over { winner, ticks_left: PAUSE_TICKS };
    }

    /// Führt das Spiel weiter, nachdem jemand gegangen ist.
    pub(super) fn close_gap(&mut self, gone: &CarState) {
        match self.phase {
            // Eine verlassene Runde zu gewinnen wäre geschenkt. Der Letzte fährt frei weiter.
            Phase::Countdown { .. } | Phase::Playing { .. } if self.players.len() < 2 => {
                self.phase = Phase::Free;
                for Player { car, .. } in self.players.values_mut() {
                    (car.points, car.wrecks, car.patience) = (0, 0, FULL_PATIENCE);
                }
            }
            Phase::Playing { .. } if gone.drives() && self.driving() < 2 => {
                // Den Bonus für den Letzten gibt es nicht, verdiente Punkte zählen. War sonst
                // niemand mehr in der Runde, hat auch niemand sie gewonnen.
                if self.players.values().filter(|player| player.car.present).count() < 2 {
                    self.phase = Phase::Over { winner: None, ticks_left: PAUSE_TICKS };
                } else {
                    self.finish();
                }
            }
            // Sonst stünde dort der Name dessen, der den Platz als Nächster bekommt.
            Phase::Over { winner: Some(winner), ticks_left } if winner == gone.id => {
                self.phase = Phase::Over { winner: None, ticks_left };
            }
            _ => {}
        }
    }

    /// Streicht, was noch auf jemanden verweist, der geht. Sonst erbte sein Nachfolger am Platz
    /// Punkte und Abschüsse.
    pub(super) fn forget(&mut self, id: PlayerId) {
        self.settled.retain(|&(a, b), _| a != id && b != id);
        for player in self.players.values_mut() {
            player.blame = player.blame.filter(|&(by, _)| by != id);
        }
        self.disown_items(id);
        let names = |kind: &EventKind| match *kind {
            EventKind::Hit { by, victim, .. } => by == id || victim == id,
            EventKind::Wrecked { victim, by } => victim == id || by == Some(id),
            _ => false,
        };
        self.log.entries.retain(|(event, _)| !names(&event.kind));
    }

    /// Stellt einem Spieler das gewählte Auto an den Start, während alles andere bleibt, wie es
    /// ist. Liegt auf seinem Platz etwas, bekommt er den nächsten freien.
    pub(super) fn swap_car(&mut self, id: PlayerId) {
        let Some(player) = self.players.get_mut(&id) else { return };
        player.restart();
        let blocks = |body: &Body, item: &Item| {
            car_touches_round(body, item.body.position, item.kind.radius()).is_some()
        };
        let own = player.car.body;
        let free = (0..MAX_PLAYERS)
            .map(Layout::start)
            .map(|(position, heading)| Body::resting(position, heading));
        let body = iter::once(own)
            .chain(free)
            .find(|body| !self.items.iter().any(|item| blocks(body, item)))
            .unwrap_or(own);
        player.car.body = body;
        // Nur falls wirklich jeder Platz belegt ist.
        self.items.retain(|item| !blocks(&body, item));
    }

    /// Wechselt die Arena, stellt neue Hindernisse auf und alle an den Start.
    pub(super) fn start_round(&mut self) {
        let next = usize::from(self.round) % Layout::ALL.len();
        self.layout = Layout::ALL.get(next).copied().unwrap_or_default();
        self.round = self.round.wrapping_add(1);
        self.settled.clear();
        self.players.values_mut().for_each(Player::restart);
        self.set_up_items();
        self.phase = if self.players.len() > 1 {
            Phase::Countdown { ticks_left: COUNTDOWN_TICKS }
        } else {
            Phase::Free
        };
    }
}
