//! Verbindliche Spielwelt und ihre Regeln.
//!
//! Hier stehen die Spieler, ihre Fahrt und wer auf wen trifft. Was ein Treffer kostet, steht
//! in [`damage`], Hindernisse in [`props`], was am Schauplatz zu Bruch geht, in [`ruin`], der Ablauf der Runden in [`flow`] und was nur ein
//! Rennen braucht, in [`race`].

mod damage;
mod flow;
mod props;
mod race;
mod ruin;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use lancenter_realtime::Rng;

use crate::{
    Body, COUNTDOWN_TICKS, CarClass, CarState, Dents, Event, EventKind, FULL_HEALTH, FULL_NITRO,
    FULL_PATIENCE, Input, Layout, MAX_EVENTS, MAX_PLAYERS, Phase, PlayerId, Position, PropKind,
    Ruins, Signal, State, TICK_RATE, TICK_SECONDS, TICKS_PER_SNAPSHOT,
    body::{boosts, drive, roll},
    contact::{
        Crash, Ease, Surface, Touch, car_touches_round, cars_touch, collide, confine, dot,
        separate, velocity_at,
    },
};
use damage::{Echo, Hit};
use props::{Item, Knock};
use ruin::Wick;

/// Damit beginnt jeder; mehr will verdient sein.
const START_NITRO: f32 = 40.0;
/// Verbrauch und was ein Drift bringt, je Sekunde.
const NITRO_USE: f32 = 40.0;
const DRIFT_NITRO: f32 = 9.0;
/// Was ein Sprung je Sekunde in der Luft bringt.
const FLIGHT_NITRO: f32 = 18.0;
/// Ab diesem Rutschen und diesem Tempo nach vorn ist es ein Drift.
const DRIFT_SLIP: f32 = 2.5;
const DRIFT_SPEED: f32 = 3.0;

/// Wracks sind schwerer, damit sie im Weg bleiben.
const WRECK_MASS: f32 = 1.6;

/// So viele Schritte steht ein Auto still, wenn Eingaben fehlen, siehe [`World::coast`]. Es
/// sind genau so viele, wie ein späteres Paket noch nachliefern kann.
const MAX_SILENCE: u16 = lancenter_realtime::MAX_INPUTS_PER_PACKET as u16;
/// Danach fährt es noch so lange mit der letzten Eingabe weiter, bevor es ausrollt.
const REPEATED: u16 = TICK_RATE as u16 / 2;

/// Durchgänge je Schritt, in denen sich Stöße durch ein Gedränge fortpflanzen.
const PASSES: usize = 8;
const BODYWORK: Surface = Surface { bounce: 0.35, friction: 0.25 };

/// So viele Schritte steht ein Ereignis im Zustand, also in acht Zuständen hintereinander.
const EVENT_TICKS: u8 = 8 * TICKS_PER_SNAPSHOT as u8;

#[derive(Debug)]
struct Player {
    car: CarState,
    /// Nitro mit Nachkommastellen; im Zustand steht der aufgerundete Wert.
    tank: f32,
    /// Letzte Eingabe und wie viele Schritte seither keine kam.
    input: Input,
    silence: u16,
    /// Wer dieses Auto zuletzt beschädigt hat, und wie lange das noch zählt.
    blame: Option<(PlayerId, u16)>,
    /// Sperre nach dem letzten Aufprall auf Festes.
    echo: Echo,
    /// Schritte, in denen weitere Explosionen kaum schaden.
    singed: u8,
    /// Ob der Totalschaden schon gewertet ist.
    wrecked: bool,
    /// Schritte, bis ein Wrack im Rennen weiterfährt.
    repair: u16,
    /// Schritte, die [`Input::reset`] schon gehalten wird; siehe [`race::RESET_TICKS`].
    reset: u16,
    /// Schritte, die er schon im See liegt.
    sunken: u16,
    /// Ob er seit Beginn der Runde schon einmal nicht bereit war. Sonst zählte eine verspätete
    /// Eingabe von vorher.
    asked: bool,
    /// Stelle beim letzten Blick auf die Tore.
    before: Position,
    /// Bis zu diesem Stück der Strecke kam er auf der Fahrbahn, siehe [`Track::reached`].
    reached: Option<usize>,
}

impl Player {
    fn new(id: PlayerId, body: Body) -> Self {
        let class = CarClass::default();
        let car = CarState {
            id,
            class,
            next_class: class,
            ready: false,
            present: true,
            body,
            health: FULL_HEALTH,
            nitro: START_NITRO as u8,
            boosting: false,
            dents: Dents::default(),
            patience: FULL_PATIENCE,
            points: 0,
            wrecks: 0,
            gates: 0,
            place: 0,
            wins: 0,
        };
        Self {
            car,
            tank: START_NITRO,
            input: Input::default(),
            silence: 0,
            blame: None,
            echo: Echo::default(),
            singed: 0,
            wrecked: false,
            repair: 0,
            reset: 0,
            sunken: 0,
            asked: false,
            before: body.position,
            reached: None,
        }
    }

    /// Zurück an diesen Startplatz, im gewählten Auto. Die gewonnenen Runden bleiben.
    fn restart(&mut self, start: Body) {
        let fresh = Self::new(self.car.id, start);
        let (class, wins) = (self.car.next_class, self.car.wins);
        let body = start.of(class);
        *self = Self {
            car: CarState { class, next_class: class, body, wins, ..fresh.car },
            input: self.input,
            silence: self.silence,
            ..fresh
        };
    }

    fn fuel(&mut self, amount: f32) {
        self.tank = (self.tank + amount).clamp(0.0, f32::from(FULL_NITRO));
        self.car.nitro = self.tank.ceil() as u8;
    }

    fn ease(&self) -> Ease {
        Ease::car(self.mass(), self.car.body.class)
    }

    /// Masse im Verhältnis zum heilen mittleren Auto.
    fn mass(&self) -> f32 {
        self.car.class.tuning().mass * if self.car.drives() { 1.0 } else { WRECK_MASS }
    }
}

/// Verbindlicher Spielzustand beim ausrichtenden Rechner.
#[derive(Debug)]
pub struct World {
    rng: Rng,
    /// Schauplätze, die sich abwechseln.
    venues: &'static [Layout],
    round: u16,
    layout: Layout,
    /// Schauplatz der nächsten Runde.
    next: Layout,
    phase: Phase,
    players: BTreeMap<PlayerId, Player>,
    /// Aufsteigend nach Nummer.
    items: Vec<Item>,
    /// Was am Schauplatz schon zerstört ist und was dort gleich hochgeht.
    ruins: Ruins,
    wicks: Vec<Wick>,
    /// Schritte, bis ein neuer Stoß zwischen zwei Autos wieder zählt.
    settled: BTreeMap<(PlayerId, PlayerId), Echo>,
    /// Schritte, bis ein Spieler allein ein neues Auto bekommt.
    rest: u16,
    log: Log,
}

/// Die jüngsten Ereignisse und wie lange sie noch verschickt werden.
#[derive(Debug, Default)]
struct Log {
    entries: Vec<(Event, u8)>,
    next: u8,
}

impl Log {
    fn push(&mut self, kind: EventKind) {
        if self.entries.len() >= MAX_EVENTS {
            // Wird es eng, fehlen zuerst die Rempler.
            let bump = self
                .entries
                .iter()
                .position(|(event, _)| matches!(event.kind, EventKind::Bump { .. }));
            if bump.is_none() && matches!(kind, EventKind::Bump { .. }) {
                return;
            }
            self.entries.remove(bump.unwrap_or(0));
        }
        self.entries.push((Event { number: self.next, kind }, EVENT_TICKS));
        self.next = self.next.wrapping_add(1);
    }

    fn age(&mut self) {
        self.entries.retain_mut(|(_, ticks)| {
            *ticks = ticks.saturating_sub(1);
            *ticks > 0
        });
    }
}

impl lancenter_realtime::World for World {
    type Input = Input;
    type State = State;
    const TICKS_PER_SNAPSHOT: u32 = TICKS_PER_SNAPSHOT;

    /// Derselbe Startwert ergibt dieselbe Folge von Aufstellungen.
    fn new(seed: u64) -> Self {
        Self::among(&Layout::ARENAS, seed)
    }

    /// Setzt einen neuen Spieler auf den ersten freien Platz. `None`, wenn das Spiel voll ist.
    ///
    /// Der zweite Spieler beginnt die erste Runde. Vor dem Start ist jeder sofort dabei; wer in
    /// eine laufende Runde platzt, sieht zu und fährt ab der nächsten mit; nur in ein Rennen
    /// kann er noch hinten einsteigen.
    fn spawn(&mut self) -> Option<PlayerId> {
        let id = (0..MAX_PLAYERS as u8).map(PlayerId).find(|id| !self.players.contains_key(id))?;
        let mut player = Player::new(id, self.start(id));
        // Ein Rennen dauert lange, und wer hinten anfängt, stört niemanden.
        let is_open = self.track().is_some() && matches!(self.phase, Phase::Playing { .. });
        let waits = matches!(self.phase, Phase::Playing { .. } | Phase::Over { .. });
        player.car.present = is_open || !waits;
        self.players.insert(id, player);
        if self.phase == Phase::Free && self.players.len() > 1 {
            // Auf dem Schauplatz, den der Erste gerade fährt oder gewählt hat.
            self.next = self.layout;
            self.start_round();
        }
        Some(id)
    }

    fn remove(&mut self, id: PlayerId) {
        if let Some(player) = self.players.remove(&id) {
            self.forget(id);
            self.close_gap(&player.car);
        }
    }

    /// Führt eine Eingabe aus. Wracks und Unbekannte bleiben ohne Wirkung, ihre Wahl des
    /// nächsten Autos zählt trotzdem.
    fn apply(&mut self, id: PlayerId, input: Input) {
        let Some(player) = self.players.get_mut(&id) else { return };
        (player.input, player.silence) = (input, 0);
        player.hold_reset(input.signal == Signal::Reset);
        player.car.next_class = input.class;
        match self.phase {
            Phase::Waiting => {
                let ready = input.signal == Signal::Ready;
                player.car.class = input.class;
                player.car.ready = ready && player.asked;
                player.asked |= !ready;
            }
            Phase::Countdown { .. } => player.car.class = input.class,
            // Allein gibt es keinen Start, auf den man warten könnte.
            Phase::Free if player.car.class != input.class => self.swap_car(id),
            Phase::Free | Phase::Playing { .. } | Phase::Over { .. } => {}
        }
        self.drive(id, input);
    }

    /// Lässt die Zeit um einen Simulationsschritt weiterlaufen: Zusammenstöße, Hindernisse,
    /// Explosionen und der Ablauf der Runden.
    fn advance(&mut self) {
        self.log.age();
        self.coast();
        self.roll_items();
        self.resolve();
        self.burn_fuses();
        self.burn_wicks();
        self.wear();
        self.referee();
    }

    /// Zustand für die Mitspieler.
    fn state(&self) -> State {
        State {
            cars: self.players.values().map(|player| player.car).collect(),
            props: self.items.iter().map(Item::prop).collect(),
            events: self.log.entries.iter().map(|&(event, _)| event).collect(),
            ..self.outline()
        }
    }
}

/// Ein Auto, während Zusammenstöße berechnet werden.
struct Mover {
    id: PlayerId,
    body: Body,
    ease: Ease,
    touched: bool,
}

impl World {
    /// Wie [`lancenter_realtime::World::new`], aber mit Rennen statt Derbys.
    pub fn race(seed: u64) -> Self {
        Self::among(&Layout::TRACKS, seed)
    }

    /// Wählt den Schauplatz: vor dem Start und allein sofort, sonst für die nächste Runde.
    /// Danach geht es reihum weiter.
    pub fn choose(&mut self, layout: Layout) {
        if !self.venues.contains(&layout) {
            return;
        }
        self.next = layout;
        if matches!(self.phase, Phase::Free | Phase::Waiting) {
            self.start_round();
        }
    }

    /// Bricht die laufende Runde ohne Sieger ab. Alle stehen wieder auf demselben Schauplatz am
    /// Start und können in Ruhe umstellen, was ihnen nicht gefällt.
    pub fn abort(&mut self) {
        if self.is_running() {
            self.next = self.layout;
            self.start_round();
        }
    }

    /// Siehe [`Phase::is_running`].
    pub fn is_running(&self) -> bool {
        self.phase.is_running()
    }

    /// Wartet nicht länger auf die anderen: Vor dem Start beginnt der Countdown, auch wenn noch
    /// nicht alle bereit sind. Nach dem Zieleinlauf des Ersten endet das Rennen mit dem Stand,
    /// der gerade gilt, siehe [`State::can_end`].
    pub fn begin(&mut self) {
        if self.phase == Phase::Waiting {
            self.phase = Phase::Countdown { ticks_left: COUNTDOWN_TICKS };
        } else if lancenter_realtime::World::state(self).can_end() {
            self.finish();
        }
    }

    fn among(venues: &'static [Layout], seed: u64) -> Self {
        let mut world = Self {
            rng: Rng::new(seed),
            venues,
            round: 0,
            layout: Layout::default(),
            next: venues.first().copied().unwrap_or_default(),
            phase: Phase::Free,
            players: BTreeMap::new(),
            items: Vec::new(),
            ruins: Ruins::default(),
            wicks: Vec::new(),
            settled: BTreeMap::new(),
            rest: 0,
            log: Log::default(),
        };
        world.start_round();
        world
    }

    /// Der Zustand ohne seine Listen: billig genug für jede Eingabe.
    fn outline(&self) -> State {
        State {
            round: self.round,
            layout: self.layout,
            next: self.next,
            phase: self.phase,
            cars: Vec::new(),
            props: Vec::new(),
            ruins: self.ruins,
            events: Vec::new(),
        }
    }

    /// Fährt ein Auto einen Schritt.
    fn drive(&mut self, id: PlayerId, input: Input) {
        let outline = self.outline();
        let Some(player) = self.players.get_mut(&id).filter(|player| player.car.drives()) else {
            return;
        };
        let course = outline.course(&player.car);
        let (body, crash) = drive(player.car.body, input, course);
        player.car.body = body;
        player.car.boosting = boosts(input, course);
        if player.car.boosting {
            player.fuel(-NITRO_USE * TICK_SECONDS);
        } else if body.is_flying(course.layout) {
            player.fuel(FLIGHT_NITRO * TICK_SECONDS);
        } else if body.slip().abs() > DRIFT_SLIP && body.forward_speed() > DRIFT_SPEED {
            player.fuel(DRIFT_NITRO * TICK_SECONDS);
        }
        if let Some(crash) = crash {
            self.crash(id, &crash);
        }
    }

    /// Bewegt, wofür keine Eingabe kam: Wracks immer, Fahrende erst nach einer Weile.
    ///
    /// Eine fehlende Eingabe ist meist nur verspätet und wird nachgeholt. Führe das Auto
    /// schon in der Lücke weiter, käme derselbe Schritt doppelt, und die Vorhersage des
    /// Fahrers läge daneben. Es steht deshalb kurz still, behält aber sein Tempo, und
    /// Zusammenstöße wirken weiter auf es ein. Was nach [`MAX_SILENCE`] Schritten noch fehlt,
    /// kann kein Paket mehr bringen; für jede solche verlorene Eingabe fährt das Auto hier
    /// einen Schritt. Mit der letzten bekannten Eingabe kommt es dem am nächsten, was der
    /// Fahrer bei sich sieht.
    fn coast(&mut self) {
        let mut lost = Vec::new();
        let layout = self.layout;
        for player in self.players.values_mut().filter(|player| player.car.present) {
            if player.car.health == 0 {
                (player.car.body, _) = roll(player.car.body, player.mass(), layout);
                continue;
            }
            if player.silence >= MAX_SILENCE {
                let rolling = player.silence >= MAX_SILENCE + REPEATED;
                let input = if rolling { Input::default() } else { player.input };
                lost.push((player.car.id, input));
            }
            player.silence = player.silence.saturating_add(1);
        }
        for (id, input) in lost {
            self.drive(id, input);
        }
    }

    /// Berechnet alle Zusammenstöße dieses Schritts.
    ///
    /// Jeder Durchgang behandelt jede Berührung einzeln. Mehrere hintereinander geben Stöße
    /// durch eine ganze Reihe von Autos weiter und schieben alle auseinander. Wer nichts
    /// berührt, bleibt auf das Bit genau, wo ihn auch die Vorhersage sieht.
    fn resolve(&mut self) {
        let mut movers: Vec<Mover> = self
            .players
            .values()
            .filter(|player| player.car.present)
            .map(|player| Mover {
                id: player.car.id,
                body: player.car.body,
                ease: player.ease(),
                touched: false,
            })
            .collect();
        let (mut hits, mut knocks, mut crashes) = (Vec::new(), Vec::new(), Vec::new());
        let mut smashes = Vec::new();
        for _ in 0..PASSES {
            for index in 1..movers.len() {
                let (before, rest) = movers.split_at_mut(index);
                let (Some(a), others) = (before.last_mut(), rest) else { continue };
                for b in others {
                    hits.extend(meet(a, b));
                }
            }
            for mover in &mut movers {
                for item in self.items.iter_mut().filter(|item| !item.spent) {
                    knocks.extend(knock(mover, item));
                }
            }
            for mover in &mut movers {
                ruin::smash(mover, self.layout, &mut self.ruins, &mut smashes);
            }
            self.collide_items();
            for mover in movers.iter_mut().filter(|mover| mover.touched) {
                let crash = confine(&mut mover.body, mover.ease, self.layout);
                crashes.extend(crash.map(|crash: Crash| (mover.id, crash)));
            }
        }
        for mover in movers.iter().filter(|mover| mover.touched) {
            if let Some(player) = self.players.get_mut(&mover.id) {
                player.car.body = mover.body.limited();
            }
        }
        for hit in &hits {
            self.strike(hit);
        }
        for knock in &knocks {
            self.bowl(knock);
        }
        for smash in &smashes {
            self.clear_away(smash);
        }
        for (id, crash) in &crashes {
            self.crash(*id, crash);
        }
    }

    /// Was von selbst vergeht: Sperrzeiten und wer woran schuld war.
    fn wear(&mut self) {
        self.settled.retain(|_, echo| {
            echo.fade();
            !echo.is_over()
        });
        for player in self.players.values_mut() {
            player.echo.fade();
            player.singed = player.singed.saturating_sub(1);
            player.blame =
                player.blame.filter(|&(_, ticks)| ticks > 1).map(|(by, ticks)| (by, ticks - 1));
        }
    }
}

/// Lässt zwei Autos zusammenstoßen. Liefert den Treffer, wenn sie sich dabei näher kamen.
fn meet(a: &mut Mover, b: &mut Mover) -> Option<Hit> {
    let touch = cars_touch(&a.body, &b.body)?;
    (a.touched, b.touched) = (true, true);
    let advances = |body: &Body| dot(velocity_at(body, touch.at), touch.normal);
    let approach = (advances(&a.body), -advances(&b.body));
    let hit = Hit::new((a.id, &a.body, approach.0), (b.id, &b.body, approach.1), &touch);
    let closing = collide((&mut a.body, a.ease), (&mut b.body, b.ease), &touch, BODYWORK);
    separate((&mut a.body.position, a.ease), (&mut b.body.position, b.ease), &touch);
    (closing > 0.0).then_some(hit)
}

/// Lässt ein Auto auf ein Hindernis treffen.
fn knock(mover: &mut Mover, item: &mut Item) -> Option<Knock> {
    if !item.is_level_with(mover.body.height) {
        return None;
    }
    let touch: Touch = car_touches_round(&mover.body, item.body.position, item.kind.radius())?;
    if mover.body.class.flattens() && item.kind != PropKind::Barrel {
        let speed = dot(velocity_at(&mover.body, touch.at), touch.normal);
        item.spent = speed > 0.5;
        if item.spent {
            return Some(Knock { car: mover.id, item: item.id, speed, at: touch.at });
        }
    }
    mover.touched = true;
    let ease = item.ease();
    let closing = collide((&mut mover.body, mover.ease), (&mut item.body, ease), &touch, BODYWORK);
    item.spent = item.is_ruined_by(closing);
    if !item.spent {
        separate((&mut mover.body.position, mover.ease), (&mut item.body.position, ease), &touch);
    }
    (closing > 0.0).then_some(Knock { car: mover.id, item: item.id, speed: closing, at: touch.at })
}
