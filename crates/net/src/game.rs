//! Verbindliche Simulation beim Host.
//!
//! Ein einzelner Task besitzt den gesamten Spielzustand. Verbindungen sprechen
//! nur über Kanäle mit ihm und können ihn dadurch nicht blockieren.

use std::{collections::BTreeMap, time::Duration};

use iroh::EndpointId;
use lancenter_core::{
    InputPacket, InputQueue, PlayerId, Snapshot, TICK_RATE, TICKS_PER_SNAPSHOT, World,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use crate::protocol::{PlayerInfo, PlayerName, Roster};

/// Platz eines Spielers in der laufenden Simulation.
pub(crate) struct Seat {
    pub id: PlayerId,
    pub inputs: mpsc::Sender<InputPacket>,
    /// Endet, wenn der Spieler ersetzt wurde oder die Runde vorbei ist.
    pub snapshots: mpsc::Receiver<Snapshot>,
    pub roster: watch::Receiver<Roster>,
}

struct JoinRequest {
    name: PlayerName,
    /// `None` für den Spieler am Host-Rechner.
    remote: Option<EndpointId>,
    reply: oneshot::Sender<Option<Seat>>,
}

#[derive(Clone)]
pub(crate) struct GameHandle {
    joins: mpsc::Sender<JoinRequest>,
}

impl GameHandle {
    /// Belegt einen Platz; `None`, wenn die Runde voll oder beendet ist. Der
    /// Platz wird frei, sobald der [`Seat`] verworfen wird.
    pub(crate) async fn join(&self, name: PlayerName, remote: Option<EndpointId>) -> Option<Seat> {
        let (reply, seat) = oneshot::channel();
        self.joins.send(JoinRequest { name, remote, reply }).await.ok()?;
        seat.await.ok()?
    }
}

struct Player {
    name: PlayerName,
    remote: Option<EndpointId>,
    queue: InputQueue,
    inputs: mpsc::Receiver<InputPacket>,
    snapshots: mpsc::Sender<Snapshot>,
}

struct Game {
    world: World,
    players: BTreeMap<PlayerId, Player>,
    roster: watch::Sender<Roster>,
    tick: u32,
}

pub(crate) fn channel() -> (GameHandle, impl Future<Output = ()> + Send, CancellationToken) {
    let (joins, requests) = mpsc::channel(16);
    let cancel = CancellationToken::new();
    (GameHandle { joins }, run(requests, cancel.clone()), cancel)
}

async fn run(mut requests: mpsc::Receiver<JoinRequest>, cancel: CancellationToken) {
    /// Nach längeren Aussetzern (z. B. Standby) wird nicht alles nachgeholt.
    const MAX_LAG: Duration = Duration::from_millis(250);

    let mut game = Game {
        world: World::default(),
        players: BTreeMap::new(),
        roster: watch::Sender::default(),
        tick: 0,
    };
    let mut interval = tokio::time::interval(Duration::from_secs(1) / TICK_RATE);
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            Some(request) = requests.recv() => game.join(request),
            due = interval.tick() => {
                if Instant::now().duration_since(due) > MAX_LAG {
                    interval.reset();
                }
                game.advance();
            }
        }
    }
}

impl Game {
    fn join(&mut self, request: JoinRequest) {
        // Verbindet sich ein Spieler neu, bevor der Abbruch bemerkt wurde,
        // übernimmt er seinen bisherigen Platz.
        let previous = self
            .players
            .iter()
            .find(|(_, player)| request.remote.is_some() && player.remote == request.remote)
            .map(|(&id, _)| id);
        let Some(id) = previous.or_else(|| self.world.spawn()) else {
            request.reply.send(None).ok();
            return;
        };

        let (inputs_tx, inputs) = mpsc::channel(16);
        let (snapshots, snapshots_rx) = mpsc::channel(4);
        self.players.insert(
            id,
            Player {
                name: request.name,
                remote: request.remote,
                queue: InputQueue::default(),
                inputs,
                snapshots,
            },
        );
        self.publish_roster();
        let seat = Seat {
            id,
            inputs: inputs_tx,
            snapshots: snapshots_rx,
            roster: self.roster.subscribe(),
        };
        // Schlägt das Senden fehl, räumt der nächste Schritt den Platz wieder auf.
        request.reply.send(Some(seat)).ok();
    }

    fn advance(&mut self) {
        self.remove_departed();
        self.tick = self.tick.wrapping_add(1);

        for (&id, player) in &mut self.players {
            // Begrenzt, damit ein Spieler mit vielen Paketen niemanden aufhält.
            for _ in 0..16 {
                let Ok(packet) = player.inputs.try_recv() else { break };
                player.queue.push(&packet);
            }
            for input in player.queue.take_for_tick() {
                self.world.apply(id, input);
            }
        }

        if self.tick.is_multiple_of(TICKS_PER_SNAPSHOT) {
            let players = self.world.players();
            for player in self.players.values() {
                // Kommt ein Empfänger nicht nach, entfällt der Zustand für ihn.
                player
                    .snapshots
                    .try_send(Snapshot {
                        tick: self.tick,
                        acknowledged_input: player.queue.last_applied(),
                        players: players.clone(),
                    })
                    .ok();
            }
        }
    }

    fn remove_departed(&mut self) {
        let departed: Vec<_> = self
            .players
            .iter()
            .filter(|(_, player)| player.snapshots.is_closed())
            .map(|(&id, _)| id)
            .collect();
        for id in &departed {
            self.players.remove(id);
            self.world.remove(*id);
        }
        if !departed.is_empty() {
            self.publish_roster();
        }
    }

    fn publish_roster(&self) {
        let players = self
            .players
            .iter()
            .map(|(&id, player)| PlayerInfo { id, name: player.name.clone() })
            .collect();
        self.roster.send_replace(Roster(players));
    }
}
